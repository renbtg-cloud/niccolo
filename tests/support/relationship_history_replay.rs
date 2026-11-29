use super::{StatusCode, Uuid, authz, invoke, json, request, setup_with_focus};
use sqlx::postgres::PgPoolOptions;

#[tokio::test]
async fn relationship_withdrawal_preserves_history_and_requires_its_author() {
    let mut case =
        setup_with_focus("Which archive material supplied the forwarded portrait?").await;
    case.router = super::api::router(
        PgPoolOptions::new()
            .connect(&std::env::var("NICCOLO_PG_SECURE_URL").unwrap())
            .await
            .unwrap(),
    );
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let other = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, true, 1)
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    let (derived, original) = (Uuid::new_v4(), Uuid::new_v4());
    for (id, label) in [
        (derived, "Forwarded photograph"),
        (original, "Newspaper portrait"),
    ] {
        case.case_request(
            &format!("artifacts/{id}"),
            Some(json!({"artifact_type":"IMAGE","label":label})),
        )
        .await;
    }
    let relationship = Uuid::new_v4();
    let item = format!("artifact-relationships/{relationship}");
    case.case_request(
        &item,
        Some(json!({
            "subject_artifact_id":derived,"object_artifact_id":original,
            "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
            "qualification":"An initial match proposed by the investigator.",
        })),
    )
    .await;
    let path = format!(
        "/v1/workspaces/{}/situations/{}/{item}/withdraw",
        case.workspace, case.situation
    );
    let withdrawal = json!({"available_on":"2026-11-26","rationale":"The archive supplied the different source."});
    let send = |token: &str, body| {
        invoke(
            case.router.clone(),
            request("POST", &path, token, Some(body)),
        )
    };
    assert_eq!(
        send(&reader, withdrawal.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&other, withdrawal.clone()).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &case.token,
            json!({"available_on":"2026-02-30","rationale":"Incorrect."})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let before = super::cross_case_freeze(&case, None).await;
    let (status, stored) = send(&case.token, withdrawal.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{stored}");
    let after = super::cross_case_freeze(&case, Some(before)).await;
    let historical = super::cross_case_packet(&case, before).await.frozen_input;
    let current = super::cross_case_packet(&case, after).await.frozen_input;
    assert!(
        historical
            .artifact_relationships
            .iter()
            .any(|item| item.relationship_id == relationship)
    );
    assert!(
        !current
            .artifact_relationships
            .iter()
            .any(|item| item.relationship_id == relationship)
    );
    let (status, replay) = send(&case.token, withdrawal).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    let historical = case
        .case_request(&format!("{item}?known_through=2026-11-25"), None)
        .await;
    assert_eq!(historical["active"], true);
    assert!(historical.get("withdrawal").is_none());
    assert!(historical.get("introduced_on").is_none());
    let current = case
        .case_request(&format!("{item}?known_through=2026-11-26"), None)
        .await;
    assert_eq!(current["active"], false);
    assert_eq!(current["withdrawal"]["recorded_by"], current["recorded_by"]);
    assert_eq!(current["withdrawal"]["available_on"], "2026-11-26");
    assert_eq!(current["subject_artifact_id"], json!(derived));
    let withdrawn_chain = case
        .case_request(
            &format!("{item}/correction-history?known_through=2026-11-26"),
            None,
        )
        .await;
    assert_eq!(withdrawn_chain["successors"], json!([]));
    assert_eq!(
        withdrawn_chain["terminal_withdrawal"]["relationship_id"],
        json!(relationship)
    );
    assert_eq!(
        withdrawn_chain["terminal_withdrawal"]["rationale"],
        current["withdrawal"]["rationale"]
    );
    let before_withdrawal = case
        .case_request(
            &format!("{item}/correction-history?known_through=2026-11-25"),
            None,
        )
        .await;
    assert!(before_withdrawal.get("terminal_withdrawal").is_none());
    let alternate = Uuid::new_v4();
    case.case_request(
        &format!("artifacts/{alternate}"),
        Some(json!({
            "artifact_type":"IMAGE","label":"Original station notice",
        })),
    )
    .await;
    let second_original = Uuid::new_v4();
    let second_item = format!("artifact-relationships/{second_original}");
    case.case_request(
        &second_item,
        Some(json!({
            "subject_artifact_id":derived,"object_artifact_id":original,
            "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
        })),
    )
    .await;
    let correction_path = format!(
        "/v1/workspaces/{}/situations/{}/{second_item}/correct",
        case.workspace, case.situation
    );
    let replacement = Uuid::new_v4();
    let pending = |id| {
        json!({
            "replacement_relationship_id":id,
            "replacement":{"subject_artifact_id":derived,"object_artifact_id":alternate,
               "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM","qualification":"The attached archive issue identifies its source."},
            "withdrawal":{"available_on":"2026-11-27","rationale":"The previous attribution identified a different edition."},
        })
    };
    let correct = |token: &str, id| {
        invoke(
            case.router.clone(),
            request("POST", &correction_path, token, Some(pending(id))),
        )
    };
    assert_eq!(correct(&other, replacement).await.0, StatusCode::NOT_FOUND);
    let missing_endpoint_id = Uuid::new_v4();
    let mut missing_endpoint = pending(missing_endpoint_id);
    missing_endpoint["replacement"]["object_artifact_id"] = json!(Uuid::new_v4());
    assert_eq!(
        invoke(
            case.router.clone(),
            request(
                "POST",
                &correction_path,
                &case.token,
                Some(missing_endpoint)
            ),
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(case.case_request(&second_item, None).await["active"], true);
    let existing = Uuid::new_v4();
    case.case_request(
        &format!("artifact-relationships/{existing}"),
        Some(pending(existing)["replacement"].clone()),
    )
    .await;
    assert_eq!(correct(&case.token, existing).await.0, StatusCode::CONFLICT);
    let after_collision = case.case_request(&second_item, None).await;
    assert_eq!(after_collision["active"], true);
    let existing_link = case
        .case_request(&format!("artifact-relationships/{existing}"), None)
        .await;
    assert!(existing_link.get("replaces_relationship_id").is_none());
    let (status, reply) = correct(&case.token, replacement).await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    assert_eq!(correct(&case.token, replacement).await.0, StatusCode::OK);
    assert_eq!(correct(&other, replacement).await.0, StatusCode::NOT_FOUND);
    let rejected = Uuid::new_v4();
    assert_eq!(correct(&case.token, rejected).await.0, StatusCode::CONFLICT);
    let path = format!(
        "/v1/workspaces/{}/situations/{}/artifact-relationships/{rejected}",
        case.workspace, case.situation
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &path, &case.token, None)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let retired = case
        .case_request(&format!("{second_item}?known_through=2026-11-27"), None)
        .await;
    assert_eq!(
        retired["withdrawal"]["replacement_relationship_id"],
        json!(replacement)
    );
    let corrected = case
        .case_request(&format!("artifact-relationships/{replacement}"), None)
        .await;
    assert_eq!(corrected["object_artifact_id"], json!(alternate));
    assert_eq!(
        corrected["replaces_relationship_id"],
        json!(second_original)
    );
    assert_eq!(corrected["introduced_on"], "2026-11-27");
    let newest = Uuid::new_v4();
    let mut final_correction = pending(newest);
    final_correction["withdrawal"]["available_on"] = json!("2026-11-28");
    let middle_item = format!("artifact-relationships/{replacement}");
    case.case_request(&format!("{middle_item}/correct"), Some(final_correction))
        .await;
    let lineage = case
        .case_request(&format!("{middle_item}/correction-history"), None)
        .await;
    assert_eq!(
        lineage["predecessors"][0]["prior_relationship_id"],
        json!(second_original)
    );
    assert_eq!(
        lineage["successors"][0]["next_relationship_id"],
        json!(newest)
    );
    assert_eq!(lineage["successors"][0]["available_on"], "2026-11-28");
    assert_eq!(lineage["truncated"], false);
    assert_eq!(lineage["predecessors_truncated"], false);
    assert_eq!(lineage["successors_truncated"], false);
    let newest_item = format!("artifact-relationships/{newest}");
    let newest_path = format!(
        "/v1/workspaces/{}/situations/{}/{newest_item}",
        case.workspace, case.situation
    );
    let premature = json!({"available_on":"2026-11-27","rationale":"The correction cannot predate its predecessor."});
    assert_eq!(
        invoke(
            case.router.clone(),
            request(
                "POST",
                &format!("{newest_path}/withdraw"),
                &case.token,
                Some(premature.clone())
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let phantom = Uuid::new_v4();
    let mut rejected = pending(phantom);
    rejected["withdrawal"] = premature;
    assert_eq!(
        invoke(
            case.router.clone(),
            request(
                "POST",
                &format!("{newest_path}/correct"),
                &case.token,
                Some(rejected)
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let phantom_path = format!(
        "/v1/workspaces/{}/situations/{}/artifact-relationships/{phantom}",
        case.workspace, case.situation
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &phantom_path, &reader, None)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(case.case_request(&newest_item, None).await["active"], true);
    let earlier = case
        .case_request(
            &format!("{middle_item}/correction-history?known_through=2026-11-27"),
            None,
        )
        .await;
    assert_eq!(earlier["predecessors"], lineage["predecessors"]);
    assert_eq!(earlier["successors"], json!([]));
    let start = case
        .case_request(&format!("{second_item}/correction-history"), None)
        .await;
    assert_eq!(start["successors"].as_array().unwrap().len(), 2);
    assert_eq!(
        start["successors"][1]["next_relationship_id"],
        json!(newest)
    );
    let before_replacement = format!(
        "/v1/workspaces/{}/situations/{}/artifact-relationships/{replacement}?known_through=2026-11-26",
        case.workspace, case.situation
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &before_replacement, &reader, None)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &case.token,
            json!({"available_on":"2026-11-26","rationale":"Changed rationale."})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn withdrawn_shared_provenance_does_not_contribute_to_current_reasoning() {
    let case = setup_with_focus("Do both summaries corroborate the time independently?").await;
    let source = case
        .case_node(
            "PROPOSITION",
            "Claire gives the sighting time.",
            "Attributed interview.",
        )
        .await;
    let source_rep = case
        .case_source(source, "Claire interview", "Claire", "I saw it at 21:20.")
        .await;
    let first = case
        .case_node(
            "PROPOSITION",
            "The officer's report gives 21:20.",
            "Attributed note.",
        )
        .await;
    let first_rep = case
        .case_source(first, "Officer note", "Owen", "The time was 21:20.")
        .await;
    let second = case
        .case_node(
            "PROPOSITION",
            "The audit report gives 21:20.",
            "Attributed audit entry.",
        )
        .await;
    let second_rep = case
        .case_source(second, "Audit report", "Ruth", "The time was 21:20.")
        .await;
    let conclusion = case
        .case_node(
            "HYPOTHESIS",
            "The truck passed at 21:20.",
            "The time is under examination.",
        )
        .await;
    let argument = case
        .case_argument(conclusion, "Compare attributed routes.")
        .await;
    let first_route = case
        .case_ground(argument, &[first], "Officer report.")
        .await;
    case.case_ground(argument, &[second], "Audit report.").await;
    let artifacts = case.case_request("artifacts", None).await;
    let artifact_of = |representation| {
        super::case_row(
            &artifacts,
            "representations",
            "representation_id",
            representation,
        )["artifact_id"]
            .clone()
    };
    let links = [Uuid::new_v4(), Uuid::new_v4()];
    for (link, derived) in links.into_iter().zip([first_rep, second_rep]) {
        case.case_request(
            &format!("artifact-relationships/{link}"),
            Some(json!({
                "subject_artifact_id":artifact_of(derived),"subject_representation_id":derived,
                "object_artifact_id":artifact_of(source_rep),"object_representation_id":source_rep,
                "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
            })),
        )
        .await;
    }
    let read = |body: &super::Value| {
        super::case_row(
            body,
            "reasoning_diagnostics",
            "conclusion_object_id",
            conclusion,
        )
        .clone()
    };
    let before = read(&case.case_request("epistemic/workbench", None).await);
    let origin = super::case_row(
        &before,
        "shared_artifact_origins",
        "source_representation_id",
        source_rep,
    );
    assert_eq!(origin["derivations"].as_array().unwrap().len(), 2);
    case.case_request(
        &format!("artifact-relationships/{}/withdraw", links[0]),
        Some(json!({
            "available_on":"2026-11-26","rationale":"Owen checked a different excerpt.",
        })),
    )
    .await;
    let view = case.case_request("artifacts", None).await;
    let active = view["relationships"].as_array().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["relationship_id"], json!(links[1]));
    let after = read(&case.case_request("epistemic/workbench", None).await);
    assert_eq!(after["shared_artifact_origins"], json!([]));
    assert_eq!(
        after["non_suspended_supporting_routes"],
        before["non_suspended_supporting_routes"]
    );
    assert!(
        after["non_suspended_supporting_routes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|route| route["grounding_set_id"] == json!(first_route))
    );
}

#[tokio::test]
async fn human_can_reconsider_a_route_after_its_derivation_basis_is_withdrawn() {
    let case = setup_with_focus("What independently supports the arrival time?").await;
    let interview = case
        .case_node(
            "PROPOSITION",
            "Claire reported arriving at 21:20.",
            "Attributed interview.",
        )
        .await;
    let interview_rep = case
        .case_source(
            interview,
            "Claire's interview",
            "Claire",
            "I arrived at 21:20.",
        )
        .await;
    let report = case
        .case_node(
            "PROPOSITION",
            "Owen's note gives 21:20.",
            "Attributed report.",
        )
        .await;
    let report_rep = case
        .case_source(report, "Owen's note", "Owen", "Arrival: 21:20.")
        .await;
    let claim = case
        .case_node(
            "HYPOTHESIS",
            "Claire arrived at 21:20.",
            "Timing under review.",
        )
        .await;
    let argument = case
        .case_argument(claim, "Compare the interview and note.")
        .await;
    case.case_ground(argument, &[interview], "Claire's account.")
        .await;
    let route = case.case_ground(argument, &[report], "Owen's note.").await;
    let artifacts = case.case_request("artifacts", None).await;
    let artifact_of = |representation| {
        super::case_row(
            &artifacts,
            "representations",
            "representation_id",
            representation,
        )["artifact_id"]
            .clone()
    };
    let link = Uuid::new_v4();
    case.case_request(&format!("artifact-relationships/{link}"),Some(json!({
        "subject_artifact_id":artifact_of(report_rep),"subject_representation_id":report_rep,
        "object_artifact_id":artifact_of(interview_rep),"object_representation_id":interview_rep,
        "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
    }))).await;
    let suspension = Uuid::new_v4();
    let decisions = "epistemic/artifact-dependence-review/route-use";
    let body = |disposition| {
        json!({
            "argument_id":argument,"grounding_set_id":route,"disposition":disposition,
            "rationale":"Review the cited basis for using the route.","relationship_id":link,
        })
    };
    case.case_request(&format!("{decisions}/{suspension}"), Some(body("SUSPEND")))
        .await;
    let candidates = format!(
        "epistemic/artifact-dependence-review/reconsiderable-suspensions?relationship_id={link}"
    );
    assert_eq!(
        case.case_request(&candidates, None).await["records"],
        json!([])
    );
    case.case_request(&format!("artifact-relationships/{link}/withdraw"),Some(json!({
        "available_on":"2026-11-27","rationale":"The archive established a separate collection.",
    }))).await;
    let pending = case.case_request(&candidates, None).await;
    assert_eq!(
        pending["records"][0]["suspension_event_id"],
        json!(suspension)
    );
    assert_eq!(pending["records"][0]["grounding_set_id"], json!(route));
    let before = case.case_request("epistemic/workbench", None).await;
    let routes = &super::case_row(
        &before,
        "reasoning_diagnostics",
        "conclusion_object_id",
        claim,
    )["non_suspended_supporting_routes"];
    assert_eq!(routes.as_array().unwrap().len(), 1);
    let restored = case
        .case_request(
            &format!("{decisions}/{}", Uuid::new_v4()),
            Some(body("USE")),
        )
        .await;
    assert_eq!(
        restored["decision"]["basis"]["result"]["prior_suspension_event_id"],
        json!(suspension)
    );
    assert_eq!(
        restored["decision"]["basis"]["result"]["withdrawn_relationships"][0]["relationship_id"],
        json!(link)
    );
    assert_eq!(
        case.case_request(&candidates, None).await["records"],
        json!([])
    );
    let after = case.case_request("epistemic/workbench", None).await;
    let routes = &super::case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        claim,
    )["non_suspended_supporting_routes"];
    assert_eq!(routes.as_array().unwrap().len(), 2);
}

async fn recording_relationship() -> (super::Setup, Uuid, serde_json::Value) {
    let case = setup_with_focus("Which recording did the reports rely on?").await;
    let subject = Uuid::new_v4();
    let object = Uuid::new_v4();
    for (id, label) in [(subject, "Edited report"), (object, "Source recording")] {
        case.case_request(
            &format!("artifacts/{id}"),
            Some(json!({"artifact_type":"AUDIO","label":label})),
        )
        .await;
    }
    let original = Uuid::new_v4();
    let link = json!({
        "subject_artifact_id": subject, "object_artifact_id": object,
        "relationship_type": "CLAIMED_TO_BE_DERIVED_FROM",
    });
    case.case_request(
        &format!("artifact-relationships/{original}"),
        Some(link.clone()),
    )
    .await;
    (case, original, link)
}

#[tokio::test]
async fn simultaneous_identical_corrections_create_one_replacement() {
    let (case, original, link) = recording_relationship().await;
    let replacement = Uuid::new_v4();
    let correction = json!({
        "replacement_relationship_id": replacement,
        "replacement": link,
        "withdrawal": {"available_on":"2026-11-29","rationale":"The editor identified the excerpt."}
    });
    let path = format!(
        "/v1/workspaces/{}/situations/{}/artifact-relationships/{original}/correct",
        case.workspace, case.situation
    );
    let send = || {
        invoke(
            case.router.clone(),
            request("POST", &path, &case.token, Some(correction.clone())),
        )
    };
    let (first, second) = tokio::join!(send(), send());
    let statuses = [first.0, second.0];
    assert!(
        statuses.contains(&StatusCode::CREATED),
        "{first:?} {second:?}"
    );
    assert!(statuses.contains(&StatusCode::OK), "{first:?} {second:?}");
    let history = case
        .case_request(
            &format!("artifact-relationships/{original}/correction-history"),
            None,
        )
        .await;
    assert_eq!(history["successors"].as_array().unwrap().len(), 1);
    assert_eq!(
        history["successors"][0]["next_relationship_id"],
        json!(replacement)
    );
}

#[tokio::test]
async fn simultaneous_competing_corrections_leave_no_orphan_replacement() {
    let (case, original, link) = recording_relationship().await;
    let path = format!(
        "/v1/workspaces/{}/situations/{}/artifact-relationships/{original}/correct",
        case.workspace, case.situation
    );
    let send = |id| {
        let correction = json!({
            "replacement_relationship_id": id,
            "replacement": link,
            "withdrawal": {"available_on":"2026-11-29","rationale":"A correction of the earlier link."}
        });
        invoke(
            case.router.clone(),
            request("POST", &path, &case.token, Some(correction)),
        )
    };
    let first_id = Uuid::new_v4();
    let second_id = Uuid::new_v4();
    let (first, second) = tokio::join!(send(first_id), send(second_id));
    let (winner, loser) = match (first.0, second.0) {
        (StatusCode::CREATED, StatusCode::CONFLICT) => (first_id, second_id),
        (StatusCode::CONFLICT, StatusCode::CREATED) => (second_id, first_id),
        _ => panic!("unexpected correction responses: {first:?} {second:?}"),
    };
    let original_view = case
        .case_request(&format!("artifact-relationships/{original}"), None)
        .await;
    assert_eq!(
        original_view["withdrawal"]["replacement_relationship_id"],
        json!(winner)
    );
    let loser_path = format!(
        "/v1/workspaces/{}/situations/{}/artifact-relationships/{loser}",
        case.workspace, case.situation
    );
    let (status, _) = invoke(
        case.router.clone(),
        request("GET", &loser_path, &case.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn correction_history_truncates_only_when_another_visible_transition_exists() {
    let (case, original, link) = recording_relationship().await;
    let mut prior = original;
    for number in 1..=33 {
        let replacement = Uuid::new_v4();
        let date = if number == 33 {
            "2026-11-29"
        } else {
            "2026-11-28"
        };
        case.case_request(
            &format!("artifact-relationships/{prior}/correct"),
            Some(json!({
                "replacement_relationship_id":replacement,
                "replacement":link,
                "withdrawal":{"available_on":date,"rationale":"Updated source attribution."}
            })),
        )
        .await;
        prior = replacement;
    }

    let history = format!("artifact-relationships/{original}/correction-history");
    let as_of = case
        .case_request(&format!("{history}?known_through=2026-11-28"), None)
        .await;
    assert_eq!(as_of["successors"].as_array().unwrap().len(), 32);
    assert_eq!(as_of["truncated"], false);
    let unbounded = case.case_request(&history, None).await;
    assert_eq!(unbounded["successors"], as_of["successors"]);
    assert_eq!(unbounded["successors_truncated"], true);
    assert_eq!(unbounded["predecessors_truncated"], false);

    let from_tail = case
        .case_request(
            &format!("artifact-relationships/{prior}/correction-history"),
            None,
        )
        .await;
    assert_eq!(from_tail["predecessors"].as_array().unwrap().len(), 32);
    assert_eq!(from_tail["predecessors_truncated"], true);
    assert_eq!(from_tail["successors_truncated"], false);
}

#[tokio::test]
async fn dated_assertion_enters_relationship_history_at_its_declared_cutoff() {
    let (case, _, mut input) = recording_relationship().await;
    let relationship = Uuid::new_v4();
    let item = format!("artifact-relationships/{relationship}");
    let base = format!(
        "/v1/workspaces/{}/situations/{}/{item}",
        case.workspace, case.situation
    );
    let send = |method, uri: String, body| {
        invoke(
            case.router.clone(),
            request(method, &uri, &case.token, body),
        )
    };
    input["available_on"] = json!("2026-11-26");
    assert_eq!(
        send("POST", base.clone(), Some(input.clone())).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        send("POST", base.clone(), Some(input.clone())).await.0,
        StatusCode::OK
    );
    input["available_on"] = json!("2026-11-25");
    assert_eq!(
        send("POST", base.clone(), Some(input)).await.0,
        StatusCode::CONFLICT
    );

    for suffix in ["", "/correction-history"] {
        assert_eq!(
            send(
                "GET",
                format!("{base}{suffix}?known_through=2026-11-25"),
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND,
        );
    }
    let visible = case
        .case_request(&format!("{item}?known_through=2026-11-26"), None)
        .await;
    assert_eq!(visible["available_on"], "2026-11-26");
    assert!(visible.get("introduced_on").is_none());
    assert_eq!(visible["active"], true);
    let (status, _) = send(
        "POST",
        format!("{base}/withdraw"),
        Some(json!({
            "available_on":"2026-11-25", "rationale":"This event precedes the assertion."
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn artifact_relationship_catalog_pages_active_assertions_in_both_directions() {
    let (case, first, mut link) = recording_relationship().await;
    let subject = link["subject_artifact_id"].as_str().unwrap().to_owned();
    let object = link["object_artifact_id"].clone();
    let second = Uuid::new_v4();
    let link_object = object.clone();
    link["subject_artifact_id"] = object;
    link["object_artifact_id"] = json!(subject);
    link["relationship_type"] = json!("REFERENCES");
    case.case_request(&format!("artifact-relationships/{second}"), Some(link))
        .await;
    let catalog = format!("artifacts/{subject}/relationships");
    for (direction, id) in [("subject", first), ("object", second)] {
        let page = case
            .case_request(&format!("{catalog}?direction={direction}"), None)
            .await;
        assert_eq!(page["records"].as_array().unwrap().len(), 1);
        assert_eq!(page["records"][0]["relationship_id"], json!(id));
    }
    let references = case
        .case_request(&format!("{catalog}?relationship_type=REFERENCES"), None)
        .await;
    assert_eq!(references["records"].as_array().unwrap().len(), 1);
    assert_eq!(references["records"][0]["relationship_id"], json!(second));
    let page = case.case_request(&format!("{catalog}?limit=1"), None).await;
    let cursor = page["next_after"].as_str().unwrap();
    assert_eq!(page["records"].as_array().unwrap().len(), 1);
    assert_eq!(page["records"][0]["relationship_is_verified"], false);
    let next = case
        .case_request(&format!("{catalog}?limit=1&after={cursor}"), None)
        .await;
    assert_eq!(next["records"].as_array().unwrap().len(), 1);
    assert!(next["next_after"].is_null());
    for id in [first, second] {
        assert!(
            [
                page["records"][0]["relationship_id"].clone(),
                next["records"][0]["relationship_id"].clone()
            ]
            .contains(&json!(id))
        );
    }
    case.case_request(
        &format!("artifact-relationships/{first}/withdraw"),
        Some(json!({"available_on":"2026-11-29","rationale":"The source was misidentified."})),
    )
    .await;
    let current = case.case_request(&catalog, None).await;
    assert_eq!(current["records"].as_array().unwrap().len(), 1);
    assert_eq!(current["records"][0]["relationship_id"], json!(second));
    let past = case
        .case_request(&format!("{catalog}?known_through=2026-11-28"), None)
        .await;
    assert_eq!(past["records"].as_array().unwrap().len(), 2);
    let at_withdrawal = case
        .case_request(&format!("{catalog}?known_through=2026-11-29"), None)
        .await;
    assert_eq!(at_withdrawal, current);
    let all = case
        .case_request(&format!("{catalog}?state=all"), None)
        .await;
    assert_eq!(all["records"].as_array().unwrap().len(), 2);
    let withdrawn = case
        .case_request(&format!("{catalog}?state=withdrawn"), None)
        .await;
    assert_eq!(withdrawn["records"].as_array().unwrap().len(), 1);
    assert_eq!(withdrawn["records"][0]["relationship_id"], json!(first));
    assert_eq!(withdrawn["records"][0]["active"], false);
    assert_eq!(
        withdrawn["records"][0]["withdrawal"]["available_on"],
        "2026-11-29"
    );
    assert_eq!(
        withdrawn["records"][0]["withdrawal"]["rationale"],
        "The source was misidentified."
    );
    assert!(current["records"][0].get("withdrawal").is_none());
    let historical = case
        .case_request(
            &format!("{catalog}?state=withdrawn&known_through=2026-11-28"),
            None,
        )
        .await;
    assert_eq!(historical["records"], json!([]));
    let replacement = Uuid::new_v4();
    case.case_request(
        &format!("artifact-relationships/{second}/correct"),
        Some(json!({
            "replacement_relationship_id":replacement,
            "replacement":{"subject_artifact_id":link_object,"object_artifact_id":subject,
                "relationship_type":"REFERENCES"},
            "withdrawal":{"available_on":"2026-11-30","rationale":"The locator was checked."}
        })),
    )
    .await;
    let history = case
        .case_request(
            &format!("{catalog}?state=all&known_through=2026-11-29"),
            None,
        )
        .await;
    assert!(
        history["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["relationship_id"] != json!(replacement))
    );
    let revised = case
        .case_request(&format!("{catalog}?known_through=2026-11-30"), None)
        .await;
    assert_eq!(revised["records"].as_array().unwrap().len(), 1);
    assert_eq!(revised["records"][0]["relationship_id"], json!(replacement));
    assert_eq!(
        revised["records"][0]["replaces_relationship_id"],
        json!(second)
    );
    assert_eq!(revised["records"][0]["available_on"], "2026-11-30");
}

#[tokio::test]
async fn relationship_catalog_filters_to_the_exact_passage_of_the_addressed_artifact() {
    let (case, _, mut link) = recording_relationship().await;
    let subject = link["subject_artifact_id"].as_str().unwrap().to_owned();
    let object = link["object_artifact_id"].as_str().unwrap().to_owned();
    let subject_passage = Uuid::new_v4();
    let object_passage = Uuid::new_v4();
    for (artifact, passage) in [(&subject, subject_passage), (&object, object_passage)] {
        case.case_request(
            &format!("artifacts/{artifact}/representations/{passage}"),
            Some(json!({
                "representation_type":"HUMAN_TRANSCRIPTION", "producer_type":"USER",
                "scope_locator":"first passage", "content":"The time was mentioned.",
                "completeness_status":"PARTIAL"
            })),
        )
        .await;
    }
    let relationship = Uuid::new_v4();
    link["subject_representation_id"] = json!(subject_passage);
    link["object_representation_id"] = json!(object_passage);
    case.case_request(
        &format!("artifact-relationships/{relationship}"),
        Some(link),
    )
    .await;

    let catalog = format!("artifacts/{subject}/relationships");
    let result = case
        .case_request(
            &format!("{catalog}?representation_id={subject_passage}"),
            None,
        )
        .await;
    assert_eq!(result["records"].as_array().unwrap().len(), 1);
    assert_eq!(result["records"][0]["relationship_id"], json!(relationship));
    let wrong_artifact = format!(
        "/v1/workspaces/{}/situations/{}/{catalog}?representation_id={object_passage}",
        case.workspace, case.situation
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &wrong_artifact, &case.token, None)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn catalog_requires_attachment_to_the_addressed_situation_and_read_permission() {
    let (case, _, link) = recording_relationship().await;
    let artifact = link["subject_artifact_id"].as_str().unwrap();
    let other_situation = Uuid::new_v4();
    let foreign_path = format!(
        "/v1/workspaces/{}/situations/{other_situation}",
        case.workspace
    );
    let (status, reply) = invoke(
        case.router.clone(),
        request(
            "POST",
            &foreign_path,
            &case.token,
            Some(json!({"focus":"Unrelated inquiry"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "GET",
            &format!("{foreign_path}/artifacts/{artifact}/relationships?state=all"),
            &case.token,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let unrelated = setup_with_focus("Another workspace").await;
    let path = format!(
        "/v1/workspaces/{}/situations/{}/artifacts/{artifact}/relationships",
        case.workspace, case.situation
    );
    let (status, _) = invoke(
        case.router.clone(),
        request("GET", &path, &unrelated.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn catalog_rejects_malformed_filters_before_querying_relationships() {
    let (case, _, link) = recording_relationship().await;
    let artifact = link["subject_artifact_id"].as_str().unwrap();
    let path = format!(
        "/v1/workspaces/{}/situations/{}/artifacts/{artifact}/relationships",
        case.workspace, case.situation
    );
    for query in [
        "limit=0",
        "limit=101",
        "known_through=2026-02-29",
        "direction=reverse",
        "state=unknown",
        "representation_id=no-uuid",
        "relationship_type=%20",
        "unrecognized=true",
    ] {
        let response = tower::ServiceExt::oneshot(
            case.router.clone(),
            request("GET", &format!("{path}?{query}"), &case.token, None),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query}");
    }
}
