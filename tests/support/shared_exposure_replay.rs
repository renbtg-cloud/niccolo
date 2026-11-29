use super::{
    Setup, StatusCode, Uuid, Value, authz, case_row, invoke, json, request, setup_with_focus,
};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

async fn report(case: &Setup, witness: &str, text: &str) -> (Uuid, Uuid) {
    let claim = case
        .case_node("PROPOSITION", text, "Attributed report.")
        .await;
    let representation = case.case_source(claim, "Interview", witness, text).await;
    (claim, representation)
}

#[tokio::test]
async fn alder_bend_flags_two_identifications_with_one_possible_public_origin() {
    let mut case = setup_with_focus("What supports the identification of the driver?").await;
    case.router = super::api::router(
        PgPoolOptions::new()
            .connect(&std::env::var("NICCOLO_PG_SECURE_URL").unwrap())
            .await
            .unwrap(),
    );
    let (frank, mara, nina) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    for (id, name) in [
        (frank, "Frank Vale"),
        (mara, "Mara Ellis"),
        (nina, "Nina Ward"),
    ] {
        let uri = format!("/v1/workspaces/{}/actors/{id}", case.workspace);
        let (status, body) = invoke(
            case.router.clone(),
            request(
                "POST",
                &uri,
                &case.token,
                Some(json!({"display_label": name})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let mut portraits = Vec::new();
    for label in [
        "Newspaper portrait",
        "Portrait forwarded in the neighborhood group",
    ] {
        let object = case
            .case_node(
                "PROPOSITION",
                label,
                "Description supplied by the investigator.",
            )
            .await;
        let representation = case
            .case_representation(
                object,
                "IMAGE",
                label,
                "Portrait",
                "HUMAN_DESCRIPTION",
                "The portrait shows a face captioned Frank Vale.",
            )
            .await;
        portraits.push((object, representation));
    }
    let [(paper, paper_rep), (forward, forward_rep)] = portraits.as_slice() else {
        unreachable!("two portraits were created")
    };
    let artifacts = case.case_request("artifacts", None).await;
    let paper_artifact = &case_row(
        &artifacts,
        "representations",
        "representation_id",
        *paper_rep,
    )["artifact_id"];
    let forward_artifact = &case_row(
        &artifacts,
        "representations",
        "representation_id",
        *forward_rep,
    )["artifact_id"];
    let background_rep = Uuid::new_v4();
    case.case_request(&format!("artifacts/{}/representations/{background_rep}", forward_artifact.as_str().unwrap()),
        Some(json!({
            "representation_type":"HUMAN_DESCRIPTION","producer_type":"USER","scope_locator":"Background only",
            "content":"The background of the forwarded image.","completeness_status":"PARTIAL",
        }))).await;
    let origin_link = Uuid::new_v4();
    let wrong_scope = Uuid::new_v4();
    for (id, from) in [(wrong_scope, background_rep), (origin_link, *forward_rep)] {
        case.case_request(&format!("artifact-relationships/{id}"), Some(json!({
            "subject_artifact_id":forward_artifact,"subject_representation_id":from,
            "object_artifact_id":paper_artifact,"object_representation_id":paper_rep,
            "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
            "qualification":"An attributed comparison of the indicated areas in the two publications.",
        }))).await;
    }

    let driver = case
        .case_node(
            "HYPOTHESIS",
            "Frank may have been driving.",
            "Compare how each witness supplies the identification.",
        )
        .await;
    let argument = case
        .case_argument(
            driver,
            "Compare three routes to the identity of the driver.",
        )
        .await;
    let witnesses = [
        (
            mara,
            "Mara Ellis",
            paper,
            paper_rep,
            "2026-11-23",
            "I saw the portrait in the newspaper.",
            "After I saw the portrait, I thought it was Frank at the wheel.",
        ),
        (
            nina,
            "Nina Ward",
            forward,
            forward_rep,
            "2026-11-24",
            "I saw the portrait someone forwarded to the group.",
            "The image in the group made me think Frank was driving.",
        ),
    ];
    let mut reviews = Vec::new();
    let mut portrait_routes = Vec::new();
    for (witness, name, material, material_rep, available_on, what_seen, identification) in
        witnesses
    {
        let (claim, representation) = report(&case, name, what_seen).await;
        let (detail, detail_rep) = report(&case, name, identification).await;
        let candidate = json!({"object_id":material,"representation_id":material_rep});
        let exposure = Uuid::new_v4();
        case.case_request(&format!("epistemic/public-prominence/{exposure}"), Some(json!({
            "subject_actor_id":frank,"audience_actor_id":witness,"cue":"FACE",
            "observation":"EXPOSURE_REPORTED","audience_scope":name,
            "effective_from":"2026-11-19","effective_through":"2026-11-19","available_on":available_on,
            "claim_object_id":claim,"representation_id":representation,"encountered_source":candidate,
        }))).await;
        portrait_routes.push(
            case.case_ground(argument, &[detail], "Witness's reported identification.")
                .await,
        );
        reviews.push(json!({
            "witness_actor_id":witness, "testimony_detail":{"object_id":detail,"representation_id":detail_rep},
            "candidate_source":candidate,"exposure_record_id":exposure,
            "testimony_from":"2026-11-20","testimony_through":"2026-11-20","known_through":"2026-11-24",
        }));
    }
    let (direct_observation, _) = report(
        &case,
        "Jules Navarro",
        "I spoke with Frank at the open driver's window and watched him put the truck in reverse.",
    )
    .await;
    let eyewitness_route = case
        .case_ground(
            argument,
            &[direct_observation],
            "Jules reports a conversation and an observed maneuver.",
        )
        .await;
    let route_ref = |id| json!({"argument_id":argument,"grounding_set_id":id});
    let review_path = "epistemic/detail-exposure-review";
    let path = format!(
        "/v1/workspaces/{}/situations/{}/{review_path}/shared-origins",
        case.workspace, case.situation
    );
    let compare = |reviews: &[Value], ids: &[Uuid]| {
        invoke(
            case.router.clone(),
            request(
                "POST",
                &path,
                &case.token,
                Some(json!({
                    "conclusion_object_id":driver,"reviews":reviews,"artifact_relationship_ids":ids,
                })),
            ),
        )
    };
    let relationships = format!("{review_path}/shared-origins/relationships");
    let forward_links = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}"),
            None,
        )
        .await;
    assert_eq!(forward_links["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        forward_links["records"][0]["relationship_id"],
        json!(origin_link)
    );
    let page = case
        .case_request(
            &format!("{relationships}?representation_id={paper_rep}&limit=1"),
            None,
        )
        .await;
    let after = page["next_after"].as_str().unwrap();
    let final_page = case
        .case_request(
            &format!("{relationships}?representation_id={paper_rep}&limit=1&after={after}"),
            None,
        )
        .await;
    assert_eq!(final_page["next_after"], Value::Null);
    assert_ne!(
        page["records"][0]["relationship_id"],
        final_page["records"][0]["relationship_id"]
    );
    let (status, unrelated) = compare(&reviews, &[wrong_scope]).await;
    assert_eq!(status, StatusCode::OK, "{unrelated}");
    assert_eq!(unrelated["possible_shared_origins"], json!([]));
    assert_eq!(
        unrelated["unused_artifact_relationship_ids"],
        json!([wrong_scope])
    );
    assert_eq!(
        unrelated["other_active_supporting_routes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let no_links = compare(&reviews, &[]).await.1;
    assert_eq!(no_links["possible_shared_origins"], json!([]));
    assert_eq!(
        compare(&reviews, &[Uuid::new_v4()]).await.0,
        StatusCode::NOT_FOUND
    );
    let mut earlier = reviews.clone();
    for input in &mut earlier {
        input["known_through"] = json!("2026-11-23");
    }
    let partial = compare(&earlier, &[origin_link]).await.1;
    assert_eq!(
        partial["reviews"][1]["disposition"],
        "EXPOSURE_NOT_AVAILABLE_AT_CUTOFF"
    );
    assert_eq!(partial["possible_shared_origins"], json!([]));
    let mut later_exposure = reviews.clone();
    later_exposure[1]["testimony_from"] = json!("2026-11-18");
    later_exposure[1]["testimony_through"] = json!("2026-11-18");
    let too_late = compare(&later_exposure, &[origin_link]).await.1;
    assert_eq!(
        too_late["reviews"][1]["disposition"],
        "EXPOSURE_AFTER_TESTIMONY"
    );
    assert_eq!(too_late["possible_shared_origins"], json!([]));

    let (status, shared) = compare(&reviews, &[origin_link]).await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    assert_eq!(
        shared["possible_shared_origins"].as_array().unwrap().len(),
        1
    );
    let group = &shared["possible_shared_origins"][0];
    assert_eq!(group["subject_actor_id"], json!(frank));
    assert_eq!(group["source_representation_id"], json!(paper_rep));
    let participants = group["participants"].as_array().unwrap();
    assert_eq!(participants.len(), 2);
    assert!(shared.get("unused_artifact_relationship_ids").is_none());
    for (index, (witness, encountered, via)) in [
        (mara, paper_rep, json!([])),
        (nina, forward_rep, json!([origin_link])),
    ]
    .into_iter()
    .enumerate()
    {
        let participant = &participants[index];
        assert_eq!(participant["witness_actor_id"], json!(witness));
        assert_eq!(
            participant["encountered_representation_id"],
            json!(encountered)
        );
        assert_eq!(participant["derivation_relationship_ids"], via);
        assert_eq!(
            participant["testimony_detail"],
            reviews[index]["testimony_detail"]
        );
        assert_eq!(
            participant["supporting_routes"],
            json!([route_ref(portrait_routes[index])])
        );
    }
    assert_eq!(
        shared["selected_artifact_relationships"][0]["relationship_id"],
        json!(origin_link)
    );
    assert!(
        shared["selected_artifact_relationships"][0]["recorded_by"]
            .as_str()
            .is_some()
    );
    assert_eq!(
        shared["other_active_supporting_routes"],
        json!([route_ref(eyewitness_route)])
    );
    let alternatives_path = format!("{path}/compare-alternatives");
    let alternative_id = Uuid::new_v4();
    let (status, alternatives) = invoke(case.router.clone(), request("POST", &alternatives_path, &case.token, Some(json!({
        "comparison":{"conclusion_object_id":driver,"reviews":reviews,"artifact_relationship_ids":[origin_link]},
        "selections":[{"selection_id":alternative_id,"artifact_relationship_ids":[wrong_scope]}],
    })))).await;
    assert_eq!(status, StatusCode::OK, "{alternatives}");
    assert_eq!(alternatives["baseline"], shared);
    assert_eq!(
        alternatives["alternatives"][0]["selection_id"],
        json!(alternative_id)
    );
    assert_eq!(alternatives["alternatives"][0]["result"], unrelated);
    let cutoff_path = format!("{path}/compare-cutoffs");
    let (status, cutoffs) = invoke(case.router.clone(), request("POST", &cutoff_path, &case.token, Some(json!({
        "comparison":{"conclusion_object_id":driver,"reviews":earlier,"artifact_relationship_ids":[origin_link]},
        "later_known_through":"2026-11-24",
    })))).await;
    assert_eq!(status, StatusCode::OK, "{cutoffs}");
    assert_eq!(cutoffs["earlier"], partial);
    assert_eq!(cutoffs["later"], shared);
    let witness_changes = cutoffs["changes"]["witness_review_changes"]
        .as_array()
        .unwrap();
    assert_eq!(witness_changes.len(), 1);
    assert_eq!(witness_changes[0]["witness_actor_id"], json!(nina));
    assert!(witness_changes[0]["prior"].get("exposure").is_none());
    assert_eq!(
        witness_changes[0]["current"]["exposure"]["record_id"],
        reviews[1]["exposure_record_id"]
    );
    assert_eq!(
        witness_changes[0]["prior"]["disposition"],
        "EXPOSURE_NOT_AVAILABLE_AT_CUTOFF"
    );
    assert_eq!(
        witness_changes[0]["current"]["disposition"],
        "REVIEW_CANDIDATE"
    );
    assert_eq!(
        cutoffs["changes"]["origins_added"],
        json!([{"subject_actor_id":frank,"source_representation_id":paper_rep}])
    );
    let omission_path = format!("{path}/compare-omissions");
    let (status, omissions) = invoke(case.router.clone(), request("POST", &omission_path, &case.token, Some(json!({
        "comparison":{"conclusion_object_id":driver,"reviews":reviews,"artifact_relationship_ids":[origin_link,wrong_scope]},
        "omit_relationship_ids":[wrong_scope,origin_link],
    })))).await;
    assert_eq!(status, StatusCode::OK, "{omissions}");
    assert_eq!(
        omissions["omissions"][0]["changes"]["origins_removed"],
        json!([])
    );
    assert_eq!(
        omissions["omissions"][1]["changes"]["origins_removed"],
        cutoffs["changes"]["origins_added"]
    );
    let next_path = format!("{path}/next-checks");
    let next = |selection: &[Value]| {
        invoke(
            case.router.clone(),
            request(
                "POST",
                &next_path,
                &case.token,
                Some(json!({
                    "conclusion_object_id":driver,"reviews":selection,"artifact_relationship_ids":[origin_link],
                })),
            ),
        )
    };
    let (status, checks) = next(&reviews).await;
    assert_eq!(status, StatusCode::OK, "{checks}");
    assert_eq!(
        checks["checks"],
        json!([{
            "kind":"CHECK_INDEPENDENT_BASIS","source_representation_id":paper_rep,"witness_actor_ids":[mara,nina],
        }])
    );
    assert_eq!(
        next(&earlier).await.1["checks"],
        json!([{
            "kind":"LOCATE_EXPOSURE_REPORT_AT_CUTOFF","witness_actor_id":nina,
        }])
    );
    let without_witness = format!("{path}/compare-witness-review-omissions");
    let (status, omissions)=invoke(case.router.clone(),request("POST",&without_witness,&case.token,Some(json!({
        "comparison":{"conclusion_object_id":driver,"reviews":reviews,"artifact_relationship_ids":[origin_link]},
        "omit_witness_actor_ids":[nina,mara],
    })))).await;
    assert_eq!(status, StatusCode::OK, "{omissions}");
    assert_eq!(omissions["baseline"], shared);
    let omitted = &omissions["omissions"][0];
    assert_eq!(omitted["omitted_witness_actor_id"], json!(nina));
    assert_eq!(
        omitted["changes"]["origins_removed"],
        cutoffs["changes"]["origins_added"]
    );
    assert_eq!(
        omitted["changes"]["witness_review_changes"][0]["current"],
        Value::Null
    );
    assert_eq!(omitted["changes"]["other_active_routes_removed"], json!([]));
    let workbench = case.case_request("epistemic/workbench", None).await;
    let claim = case_row(
        &workbench,
        "reasoning_diagnostics",
        "conclusion_object_id",
        driver,
    );
    assert_eq!(
        claim["non_suspended_supporting_routes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(workbench["route_use_history"], json!([]));
    let relation_withdrawal = json!({"available_on":"2026-11-26","rationale":"The first image comparison used the wrong page."});
    case.case_request(
        &format!("artifact-relationships/{origin_link}/withdraw"),
        Some(relation_withdrawal),
    )
    .await;
    let later_inputs: Vec<_> = reviews
        .iter()
        .cloned()
        .map(|mut review| {
            review["known_through"] = json!("2026-11-26");
            review
        })
        .collect();
    let (status, after_derivation_withdrawal) = compare(&later_inputs, &[origin_link]).await;
    assert_eq!(status, StatusCode::OK, "{after_derivation_withdrawal}");
    assert_eq!(
        after_derivation_withdrawal["possible_shared_origins"],
        json!([])
    );
    assert_eq!(
        after_derivation_withdrawal["selected_artifact_relationships"][0]["withdrawal"]["available_on"],
        "2026-11-26"
    );
    assert_eq!(compare(&reviews, &[origin_link]).await.1, shared);
    let follow_ups = next(&later_inputs).await.1;
    assert!(follow_ups["checks"].as_array().unwrap().contains(&json!({
        "kind":"CHECK_WITHDRAWN_DERIVATION","relationship_id":origin_link,
    })));
    let historical_links = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}&known_through=2026-11-25"),
            None,
        )
        .await;
    assert_eq!(historical_links["records"].as_array().unwrap().len(), 1);
    let current_links = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}&known_through=2026-11-26"),
            None,
        )
        .await;
    assert_eq!(current_links["records"], json!([]));
    let live_links = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}"),
            None,
        )
        .await;
    assert_eq!(live_links["records"], json!([]));

    let saved_id = Uuid::new_v4();
    let backward_link = Uuid::new_v4();
    case.case_request(
        &format!("artifact-relationships/{backward_link}"),
        Some(json!({
            "subject_artifact_id":paper_artifact,"subject_representation_id":*paper_rep,
            "object_artifact_id":forward_artifact,"object_representation_id":*forward_rep,
            "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
        })),
    )
    .await;
    let cyclic = compare(&reviews, &[origin_link, backward_link]).await.1;
    let mut cycle = [origin_link, backward_link];
    cycle.sort_unstable();
    assert_eq!(cyclic["circular_artifact_relationship_ids"], json!(cycle));
    assert_eq!(cyclic["possible_shared_origins"], json!([]));
    assert_eq!(
        cyclic["other_active_supporting_routes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let (status, cycle_checks) = invoke(
        case.router.clone(),
        request(
            "POST",
            &next_path,
            &case.token,
            Some(json!({
                "conclusion_object_id": driver, "reviews": reviews,
                "artifact_relationship_ids": [origin_link, backward_link]
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cycle_checks}");
    assert!(cycle_checks["checks"].as_array().unwrap().contains(&json!({
        "kind":"CHECK_CIRCULAR_DERIVATION", "relationship_ids":cycle,
    })));
    let cyclic_omission = invoke(
        case.router.clone(),
        request(
            "POST",
            &omission_path,
            &case.token,
            Some(json!({
                "comparison":{"conclusion_object_id":driver,"reviews":reviews,
                    "artifact_relationship_ids":[origin_link,backward_link]},
                "omit_relationship_ids":[backward_link]
            })),
        ),
    )
    .await;
    assert_eq!(cyclic_omission.0, StatusCode::OK, "{}", cyclic_omission.1);
    assert_eq!(
        cyclic_omission.1["omissions"][0]["changes"]["circular_relationships_removed"],
        json!(cycle)
    );
    let pre_correction_id = Uuid::new_v4();
    let replacement_id = Uuid::new_v4();
    let relation_input = json!({
        "subject_artifact_id":forward_artifact,"subject_representation_id":*forward_rep,
        "object_artifact_id":paper_artifact,"object_representation_id":*paper_rep,
        "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
    });
    case.case_request(
        &format!("artifact-relationships/{pre_correction_id}"),
        Some(relation_input.clone()),
    )
    .await;
    case.case_request(&format!("artifact-relationships/{pre_correction_id}/correct"),Some(json!({
        "replacement_relationship_id":replacement_id,"replacement":relation_input,
        "withdrawal":{"available_on":"2026-11-25","rationale":"The description was corrected after checking the archive."},
    }))).await;
    let (status, unavailable) = compare(&reviews, &[replacement_id]).await;
    assert_eq!(status, StatusCode::OK, "{unavailable}");
    assert_eq!(
        unavailable["unavailable_artifact_relationship_ids"],
        json!([replacement_id])
    );
    assert_eq!(unavailable["selected_artifact_relationships"], json!([]));
    assert_eq!(unavailable["possible_shared_origins"], json!([]));
    let before_correction = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}&known_through=2026-11-24"),
            None,
        )
        .await;
    let at_correction = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}&known_through=2026-11-25"),
            None,
        )
        .await;
    let ids = |page: &Value| {
        page["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["relationship_id"].clone())
            .collect::<Vec<_>>()
    };
    assert!(ids(&before_correction).contains(&json!(pre_correction_id)));
    assert!(!ids(&before_correction).contains(&json!(replacement_id)));
    assert!(ids(&at_correction).contains(&json!(replacement_id)));
    let corrected_relationship =
        case_row(&at_correction, "records", "relationship_id", replacement_id);
    assert_eq!(corrected_relationship["available_on"], "2026-11-25");
    assert_eq!(
        corrected_relationship["replaces_relationship_id"],
        json!(pre_correction_id)
    );
    assert!(!ids(&at_correction).contains(&json!(pre_correction_id)));
    let mut before_reviews = reviews.clone();
    for review in &mut before_reviews {
        review["known_through"] = json!("2026-11-24");
    }
    let (status, correction_delta) = invoke(
        case.router.clone(),
        request(
            "POST",
            &cutoff_path,
            &case.token,
            Some(json!({
                "comparison":{"conclusion_object_id":driver,"reviews":before_reviews,
                    "artifact_relationship_ids":[pre_correction_id]},
                "later_known_through":"2026-11-25"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{correction_delta}");
    assert_eq!(
        correction_delta["changes"]["recorded_derivation_replacements"],
        json!([{
            "withdrawn_relationship_id":pre_correction_id,"replacement_relationship_id":replacement_id
        }])
    );
    let dated = Uuid::new_v4();
    let mut dated_input = relation_input.clone();
    dated_input["available_on"] = json!("2026-11-26");
    case.case_request(
        &format!("artifact-relationships/{dated}"),
        Some(dated_input),
    )
    .await;
    let (status, before_assertion) = compare(&reviews, &[dated]).await;
    assert_eq!(status, StatusCode::OK, "{before_assertion}");
    assert_eq!(
        before_assertion["unavailable_artifact_relationship_ids"],
        json!([dated])
    );
    assert_eq!(
        before_assertion["selected_artifact_relationships"],
        json!([])
    );
    let (status, at_assertion) = compare(&later_inputs, &[dated]).await;
    assert_eq!(status, StatusCode::OK, "{at_assertion}");
    assert_eq!(
        at_assertion["selected_artifact_relationships"][0]["relationship_id"],
        json!(dated)
    );
    assert_eq!(
        at_assertion["selected_artifact_relationships"][0]["available_on"],
        "2026-11-26"
    );
    let before_assertion_discovery = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}&known_through=2026-11-25"),
            None,
        )
        .await;
    assert!(!ids(&before_assertion_discovery).contains(&json!(dated)));
    let at_assertion_discovery = case
        .case_request(
            &format!("{relationships}?representation_id={forward_rep}&known_through=2026-11-26"),
            None,
        )
        .await;
    assert!(ids(&at_assertion_discovery).contains(&json!(dated)));
    let snapshot_path = format!("{path}/snapshots/{saved_id}");
    let snapshot_suffix = format!("{review_path}/shared-origins/snapshots/{saved_id}");
    let archive_input = json!({"conclusion_object_id":driver,"reviews":reviews,"artifact_relationship_ids":[origin_link]});
    let preview = case
        .router
        .clone()
        .oneshot(request(
            "POST",
            &path,
            &case.token,
            Some(archive_input.clone()),
        ))
        .await
        .unwrap();
    let digest = preview.headers()["x-niccolo-result-sha256"].clone();
    let saved = case
        .case_request(&snapshot_suffix, Some(archive_input.clone()))
        .await["snapshot"]
        .clone();
    assert_eq!(saved["result"], shared);
    assert_eq!(saved["input"], archive_input);
    assert_eq!(
        saved["result_sha256"].as_str().unwrap(),
        digest.to_str().unwrap()
    );
    assert!(saved["recorded_at"].as_str().unwrap().ends_with('Z'));
    let changed_input = json!({"conclusion_object_id":driver,"reviews":reviews});
    assert_eq!(
        invoke(
            case.router.clone(),
            request("POST", &snapshot_path, &case.token, Some(changed_input))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    case.case_request(
        &format!("{review_path}/route-use/{}", Uuid::new_v4()),
        Some(json!({
            "argument_id":argument,"grounding_set_id":portrait_routes[0],"disposition":"SUSPEND",
            "rationale":"Recheck Mara's identification separately.","review":reviews[0],
        })),
    )
    .await;
    let after = compare(&reviews, &[origin_link]).await.1;
    let stale_path = format!("{path}/snapshots/{}", Uuid::new_v4());
    let mut conditional = request(
        "POST",
        &stale_path,
        &case.token,
        Some(archive_input.clone()),
    );
    conditional
        .headers_mut()
        .insert("x-niccolo-expected-result-sha256", digest);
    assert_eq!(
        invoke(case.router.clone(), conditional).await.0,
        StatusCode::PRECONDITION_FAILED
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &stale_path, &case.token, None)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(after["possible_shared_origins"], json!([]));
    let remaining = after["other_active_supporting_routes"].as_array().unwrap();
    assert_eq!(remaining.len(), 2);
    assert!(remaining.contains(&route_ref(eyewitness_route)));
    assert!(remaining.contains(&route_ref(portrait_routes[1])));
    assert_eq!(
        case.case_request(&snapshot_suffix, None).await["snapshot"],
        saved
    );
    let (status, replay) = invoke(
        case.router.clone(),
        request("POST", &snapshot_path, &case.token, Some(archive_input)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["snapshot"], saved);
    let second = Uuid::new_v4();
    let snapshots = format!("{review_path}/shared-origins/snapshots");
    case.case_request(&format!("{snapshots}/{second}"), Some(json!({
        "conclusion_object_id":driver,"reviews":reviews,"artifact_relationship_ids":[origin_link],
    }))).await;
    let first_page = case
        .case_request(
            &format!("{snapshots}?conclusion_object_id={driver}&limit=1"),
            None,
        )
        .await;
    let cursor = first_page["next_after"].as_str().unwrap();
    let next_page = case
        .case_request(
            &format!("{snapshots}?conclusion_object_id={driver}&limit=1&after={cursor}"),
            None,
        )
        .await;
    assert_ne!(
        first_page["records"][0]["snapshot_id"],
        next_page["records"][0]["snapshot_id"]
    );
    assert_eq!(next_page["next_after"], Value::Null);
    let origin_page = case
        .case_request(
            &format!("{snapshots}?source_representation_id={paper_rep}"),
            None,
        )
        .await;
    assert_eq!(origin_page["records"].as_array().unwrap().len(), 1);
    assert_eq!(origin_page["records"][0]["snapshot_id"], json!(saved_id));
    assert_eq!(origin_page["records"][0]["possible_origin_count"], 1);
    let delta = case
        .case_request(
            &format!("{snapshots}/{second}/difference?prior_snapshot_id={saved_id}"),
            None,
        )
        .await;
    assert_eq!(delta["prior"], saved);
    assert_eq!(delta["current"]["result"], after);
    assert_eq!(
        delta["changes"]["origins_removed"],
        json!([{
            "subject_actor_id":frank,"source_representation_id":paper_rep,
        }])
    );
    assert_eq!(
        delta["changes"]["other_active_routes_added"],
        json!([route_ref(portrait_routes[1])])
    );
    assert_eq!(delta["changes"]["other_active_routes_removed"], json!([]));
    let rechecked = case
        .case_request(&format!("{snapshot_suffix}/recheck"), None)
        .await;
    assert_eq!(rechecked["saved"], saved);
    assert_eq!(rechecked["current"], after);
    assert_eq!(rechecked["changes"], delta["changes"]);
    let later = case
        .case_request(
            &format!("{snapshot_suffix}/recheck?known_through=2026-11-26"),
            None,
        )
        .await;
    assert_eq!(
        later["current"]["reviews"][1]["known_through"],
        "2026-11-26"
    );
    let backwards = format!("{snapshot_path}/recheck?known_through=2026-11-23");
    assert_eq!(
        later["changes"]["relationship_status_changes"],
        json!([{
            "relationship_id":origin_link,"prior":"ACTIVE","current":"WITHDRAWN",
        }])
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &backwards, &case.token, None)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let nina_exposure = reviews[1]["exposure_record_id"].as_str().unwrap();
    let selected = case
        .case_request(
            &format!("{snapshots}?artifact_relationship_id={origin_link}"),
            None,
        )
        .await;
    assert_eq!(selected["records"].as_array().unwrap().len(), 2);
    let not_selected = case
        .case_request(
            &format!("{snapshots}?artifact_relationship_id={wrong_scope}"),
            None,
        )
        .await;
    assert_eq!(not_selected["records"], json!([]));
    let affected = case
        .case_request(
            &format!("{snapshots}?exposure_record_id={nina_exposure}"),
            None,
        )
        .await;
    assert_eq!(affected["records"].as_array().unwrap().len(), 2);
    let unrelated = case
        .case_request(
            &format!("{snapshots}?exposure_record_id={}", Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(unrelated["records"], json!([]));
    let exposure_item = format!("epistemic/public-prominence/{nina_exposure}");
    let withdrawal =
        json!({"available_on":"2026-11-25","rationale":"The selected message was never opened."});
    case.case_request(
        &format!("{exposure_item}/withdraw"),
        Some(withdrawal.clone()),
    )
    .await;
    let scope = format!(
        "/v1/workspaces/{}/situations/{}",
        case.workspace, case.situation
    );
    let withdrawal_uri = format!("{scope}/{exposure_item}/withdraw");
    let (status, retried) = invoke(
        case.router.clone(),
        request(
            "POST",
            &withdrawal_uri,
            &case.token,
            Some(withdrawal.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{retried}");
    let prior_record = case
        .case_request(&format!("{exposure_item}?known_through=2026-11-24"), None)
        .await;
    assert!(prior_record.get("withdrawal").is_none());
    let withdrawn = case
        .case_request(&format!("{exposure_item}?known_through=2026-11-25"), None)
        .await;
    assert_eq!(
        withdrawn["withdrawal"]["available_on"],
        withdrawal["available_on"]
    );
    assert_eq!(
        withdrawn["withdrawal"]["rationale"],
        withdrawal["rationale"]
    );
    assert_eq!(
        withdrawn["withdrawal"]["recorded_by"],
        withdrawn["recorded_by"]
    );
    let review_after_withdrawal = case
        .case_request(
            &format!("{snapshot_suffix}/recheck?known_through=2026-11-25"),
            None,
        )
        .await;
    assert_eq!(
        review_after_withdrawal["current"]["reviews"][1]["disposition"],
        "EXPOSURE_WITHDRAWN_AT_CUTOFF"
    );
    assert_eq!(
        review_after_withdrawal["current"]["reviews"][1]["exposure_withdrawal"],
        withdrawn["withdrawal"]
    );
    assert_eq!(
        review_after_withdrawal["current"]["reviews"][1]["affected_routes"],
        json!([])
    );
    assert_eq!(review_after_withdrawal["saved"], saved);
    let changed_witness = &review_after_withdrawal["changes"]["witness_review_changes"][0];
    assert_eq!(changed_witness["witness_actor_id"], json!(nina));
    assert_eq!(
        changed_witness["current"]["disposition"],
        "EXPOSURE_WITHDRAWN_AT_CUTOFF"
    );
    assert_eq!(
        review_after_withdrawal["current"]["other_active_supporting_routes"],
        after["other_active_supporting_routes"]
    );
    let original_id = Uuid::new_v4();
    let corrected_id = Uuid::new_v4();
    let original_path = format!("epistemic/public-prominence/{original_id}");
    let mut original_body = prior_record.clone();
    let fields = original_body.as_object_mut().unwrap();
    fields.remove("record_id");
    fields.remove("recorded_by");
    case.case_request(&original_path, Some(original_body.clone()))
        .await;
    let mut replacement = original_body;
    replacement["available_on"] = json!("2026-11-26");
    replacement["encountered_source"] = json!({"object_id":paper,"representation_id":paper_rep});
    let correction = json!({"replacement_record_id":corrected_id,"rationale":"The witness named the newspaper rather than the forwarded copy.","replacement":replacement});
    let correction_uri = format!(
        "/v1/workspaces/{}/situations/{}/{original_path}/correct",
        case.workspace, case.situation
    );
    let unrelated_record = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/public-prominence/{unrelated_record}"),
        Some(replacement.clone()),
    )
    .await;
    let mut attempted_reuse = correction.clone();
    attempted_reuse["replacement_record_id"] = json!(unrelated_record);
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &correction_uri, &case.token, Some(attempted_reuse)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let untouched = case
        .case_request(&format!("{original_path}?known_through=2026-11-26"), None)
        .await;
    assert!(untouched.get("withdrawal").is_none());
    case.case_request(
        &format!("epistemic/public-prominence/{unrelated_record}/withdraw"),
        Some(json!({
            "available_on":"2026-11-26", "rationale":"The separate duplicate report was withdrawn."
        })),
    )
    .await;
    case.case_request(
        &format!("{original_path}/correct"),
        Some(correction.clone()),
    )
    .await;
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let other = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, true, 1)
        .await
        .unwrap();
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &correction_uri, &other, Some(correction.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let before_correction = case
        .case_request(&format!("{original_path}?known_through=2026-11-25"), None)
        .await;
    assert!(before_correction.get("withdrawal").is_none());
    let old = case
        .case_request(&format!("{original_path}?known_through=2026-11-26"), None)
        .await;
    assert_eq!(
        old["withdrawal"]["replacement_record_id"],
        json!(corrected_id)
    );
    let corrected_path = format!("epistemic/public-prominence/{corrected_id}");
    let new = case
        .case_request(&format!("{corrected_path}?known_through=2026-11-26"), None)
        .await;
    assert_eq!(new["replaces_record_id"], json!(original_id));
    assert_eq!(new["encountered_source"], replacement["encountered_source"]);
    let history = case
        .case_request(
            &format!("{corrected_path}/correction-history?known_through=2026-11-26"),
            None,
        )
        .await;
    assert_eq!(
        history["predecessors"][0]["prior_version_id"],
        json!(original_id)
    );
    assert_eq!(
        history["predecessors"][0]["rationale"],
        correction["rationale"]
    );
    assert_eq!(history["successors"], json!([]));
    let before = case
        .case_request(
            &format!("{original_path}/correction-history?known_through=2026-11-25"),
            None,
        )
        .await;
    assert_eq!(before["successors"], json!([]));
    let terminal = case
        .case_request(
            &format!("{exposure_item}/correction-history?known_through=2026-11-25"),
            None,
        )
        .await;
    assert_eq!(
        terminal["terminal_withdrawal"]["rationale"],
        withdrawal["rationale"]
    );
    let mut selected_old_exposure = later_inputs.clone();
    selected_old_exposure[1]["exposure_record_id"] = json!(original_id);
    let (status, suggestions) = next(&selected_old_exposure).await;
    assert_eq!(status, StatusCode::OK, "{suggestions}");
    assert!(suggestions["checks"].as_array().unwrap().contains(&json!({
        "kind":"CHECK_REPLACEMENT_EXPOSURE",
        "witness_actor_id":nina,
        "replacement_record_id":corrected_id,
    })));
    let audience = format!(
        "epistemic/public-prominence?subject_actor_id={frank}&audience_actor_id={nina}&cue=FACE&on=2026-11-19"
    );
    let older_audience = case
        .case_request(&format!("{audience}&known_through=2026-11-25"), None)
        .await;
    assert_eq!(older_audience["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        older_audience["records"][0]["record_id"],
        json!(original_id)
    );
    let newer_audience = case
        .case_request(&format!("{audience}&known_through=2026-11-26"), None)
        .await;
    assert_eq!(newer_audience["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        newer_audience["records"][0]["record_id"],
        json!(corrected_id)
    );
    let encounters = format!(
        "epistemic/public-prominence/exposures?source_object_id={forward}&source_representation_id={forward_rep}"
    );
    let encountered_old = case
        .case_request(&format!("{encounters}&known_through=2026-11-25"), None)
        .await;
    assert_eq!(encountered_old["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        encountered_old["records"][0]["record_id"],
        json!(original_id)
    );
    let encountered_current = case
        .case_request(&format!("{encounters}&known_through=2026-11-26"), None)
        .await;
    assert_eq!(encountered_current["records"], json!([]));
    let paper_exposures = format!(
        "epistemic/public-prominence/exposures?source_object_id={paper}&source_representation_id={paper_rep}&known_through=2026-11-26"
    );
    let paper_all = case.case_request(&paper_exposures, None).await;
    assert_eq!(paper_all["records"].as_array().unwrap().len(), 2);
    let nina_only = case
        .case_request(
            &format!("{paper_exposures}&subject_actor_id={frank}&audience_actor_id={nina}"),
            None,
        )
        .await;
    assert_eq!(nina_only["records"].as_array().unwrap().len(), 1);
    assert_eq!(nina_only["records"][0]["record_id"], json!(corrected_id));
    let no_matching_subject = case
        .case_request(&format!("{paper_exposures}&subject_actor_id={nina}"), None)
        .await;
    assert_eq!(no_matching_subject["records"], json!([]));
    let suspension_id = Uuid::new_v4();
    case.case_request(
        &format!("{review_path}/route-use/{suspension_id}"),
        Some(json!({
            "argument_id":argument,"grounding_set_id":portrait_routes[1],"disposition":"SUSPEND",
            "rationale":"Recheck the basis for the identification.","review":reviews[1],
        })),
    )
    .await;
    let mut reconsider = reviews[1].clone();
    reconsider["known_through"] = json!("2026-11-25");
    let review_uri = format!("{scope}/{review_path}");
    let (status, reconsidered) = invoke(
        case.router.clone(),
        request("POST", &review_uri, &case.token, Some(reconsider.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reconsidered}");
    assert_eq!(
        reconsidered["reconsiderable_suspensions"][0]["suspension_event_id"],
        json!(suspension_id)
    );
    let still_suspended = case
        .case_request(
            &format!("{snapshot_suffix}/recheck?known_through=2026-11-25"),
            None,
        )
        .await;
    assert_eq!(
        still_suspended["current"]["other_active_supporting_routes"],
        json!([route_ref(eyewitness_route)])
    );
    let restored=case.case_request(&format!("{review_path}/route-use/{}",Uuid::new_v4()),Some(json!({
        "argument_id":argument,"grounding_set_id":portrait_routes[1],"disposition":"USE",
        "rationale":"Restore the route after the exposure attribution was withdrawn.","review":reconsider,
        "expected_review_sha256":reconsidered["review_sha256"],
    }))).await;
    assert_eq!(restored["decision"]["disposition"], "USE");
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "POST",
            &format!("{scope}/{original_path}/correct"),
            &case.token,
            Some(correction.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let competing_id = Uuid::new_v4();
    let mut competing = correction;
    competing["replacement_record_id"] = json!(competing_id);
    assert_eq!(
        invoke(
            case.router.clone(),
            request(
                "POST",
                &format!("{scope}/{original_path}/correct"),
                &case.token,
                Some(competing)
            )
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request(
                "GET",
                &format!(
                    "{scope}/epistemic/public-prominence/{competing_id}?known_through=2026-11-26"
                ),
                &case.token,
                None
            )
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}
