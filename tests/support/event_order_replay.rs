use super::{Setup, StatusCode, Uuid, Value, authz, invoke, json, request, setup_with_focus};
use sqlx::postgres::PgPoolOptions;

const PATH: &str = "epistemic/chronology/order-reports";

async fn linked_passage(case: &Setup, claim: &str, passage: &str) -> Value {
    let object = case
        .case_node(
            "PROPOSITION",
            claim,
            "Attributed event in the investigation.",
        )
        .await;
    let representation = case
        .case_source(object, claim, "Alder Bend investigator", passage)
        .await;
    json!({"object_id":object,"representation_id":representation})
}

async fn secure_case() -> Setup {
    let mut case = setup_with_focus("Reconstruct the sequence around the first interview").await;
    case.router = super::api::router(
        PgPoolOptions::new()
            .connect(&std::env::var("NICCOLO_PG_SECURE_URL").unwrap())
            .await
            .unwrap(),
    );
    case
}

fn uri(case: &Setup, suffix: &str) -> String {
    format!(
        "/v1/workspaces/{}/situations/{}/{}",
        case.workspace, case.situation, suffix
    )
}

#[tokio::test]
async fn alder_bend_records_strict_event_order_with_an_attributed_source() {
    let case = secure_case().await;
    let photo = linked_passage(
        &case,
        "Mara viewed the archive photo.",
        "Mara recalls looking at the archive photograph.",
    )
    .await;
    let interview = linked_passage(
        &case,
        "Mara gave her original testimony.",
        "I saw a red hat during the incident.",
    )
    .await;
    let first = linked_passage(
        &case,
        "Mara places the viewing before her interview.",
        "I saw the photo, then I went to give my statement.",
    )
    .await;
    let report_id = Uuid::new_v4();
    let endpoint = uri(&case, &format!("{PATH}/{report_id}"));
    let body = json!({
        "earlier":photo, "later":interview, "source":first, "available_on":"2026-11-25",
    });
    let write = |body: Value, token: &str| {
        invoke(
            case.router.clone(),
            request("POST", &endpoint, token, Some(body)),
        )
    };
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    assert_eq!(write(body.clone(), &reader).await.0, StatusCode::FORBIDDEN);
    let mut bad_anchor = body.clone();
    bad_anchor["earlier"]["representation_id"] = interview["representation_id"].clone();
    assert_eq!(
        write(bad_anchor, &case.token).await.0,
        StatusCode::NOT_FOUND
    );
    let mut self_reference = body.clone();
    self_reference["later"] = photo;
    assert_eq!(
        write(self_reference, &case.token).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        write(body.clone(), &case.token).await.0,
        StatusCode::CREATED
    );
    assert_eq!(write(body.clone(), &case.token).await.0, StatusCode::OK);
    let mut changed = body.clone();
    changed["available_on"] = json!("2026-11-26");
    assert_eq!(write(changed, &case.token).await.0, StatusCode::CONFLICT);
    let read = |cutoff: &str| {
        let url = format!("{endpoint}?known_through={cutoff}");
        invoke(case.router.clone(), request("GET", &url, &reader, None))
    };
    assert_eq!(read("2026-11-24").await.0, StatusCode::NOT_FOUND);
    let (status, value) = read("2026-11-25").await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["report_id"], json!(report_id));
    assert_eq!(value["earlier"], body["earlier"]);
    assert_eq!(value["later"], body["later"]);
    assert_eq!(value["source"], body["source"]);
    assert_eq!(value["available_on"], body["available_on"]);
    assert!(
        value["recorded_by"]
            .as_str()
            .unwrap()
            .parse::<Uuid>()
            .is_ok()
    );
}

async fn order_report(
    case: &Setup,
    earlier: &Value,
    later: &Value,
    source: &Value,
    date: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    case.case_request(
        &format!("{PATH}/{id}"),
        Some(json!({
            "earlier":earlier, "later":later, "source":source, "available_on":date,
        })),
    )
    .await;
    id
}

async fn same_event_report(
    case: &Setup,
    left: &Value,
    right: &Value,
    source: &Value,
    date: &str,
) -> (Uuid, Value) {
    let id = Uuid::new_v4();
    let body = json!({
        "left": left, "right": right, "source": source, "available_on": date,
        "same_event_rationale": "Both accounts refer to the arrival logged at the station.",
    });
    case.case_request(&format!("{PATH}/{id}"), Some(body.clone()))
        .await;
    (id, body)
}

#[tokio::test]
async fn alder_bend_traces_public_recognition_separately_from_the_reported_act_of_driving() {
    let case = secure_case().await;
    let frank = Uuid::new_v4();
    let mara = Uuid::new_v4();
    for (id, name) in [(frank, "Frank Vale"), (mara, "Mara Ellis")] {
        let path = format!("/v1/workspaces/{}/actors/{id}", case.workspace);
        let (status, reply) = invoke(
            case.router.clone(),
            request(
                "POST",
                &path,
                &case.token,
                Some(json!({"display_label":name})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{reply}");
    }
    let profile_id = case
        .case_node(
            "PROPOSITION",
            "The local paper printed Frank's face beside his name.",
            "Human description of the published portrait.",
        )
        .await;
    let profile_rep = case
        .case_representation(
            profile_id,
            "IMAGE",
            "Local paper's portrait of Frank",
            "Photo and caption",
            "HUMAN_DESCRIPTION",
            "A portrait captioned Frank Vale.",
        )
        .await;
    let portrait = json!({"object_id":profile_id,"representation_id":profile_rep});
    let exposure = linked_passage(
        &case,
        "Mara saw the local paper's portrait after the incident.",
        "On Wednesday I saw the newspaper photograph with Frank's name.",
    )
    .await;
    let familiarity = linked_passage(
        &case,
        "Mara said she recognized Frank from the local paper.",
        "His face was familiar from the paper, which printed his name under the photograph.",
    )
    .await;
    let attribution = linked_passage(
        &case,
        "Mara thought the driver she saw might be Frank.",
        "After looking at the portrait, I thought the driver I had seen might be him.",
    )
    .await;
    let action = linked_passage(
        &case,
        "Mara reported someone steering the tow truck at the college.",
        "I could see someone turn the steering wheel as the tow truck backed up.",
    )
    .await;
    let (exposure_id, recognition_id) = (Uuid::new_v4(), Uuid::new_v4());
    case.case_request(&format!("epistemic/public-prominence/{exposure_id}"), Some(json!({
        "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
        "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara only",
        "effective_from":"2026-11-19", "effective_through":"2026-11-19", "available_on":"2026-11-23",
        "claim_object_id":exposure["object_id"], "representation_id":exposure["representation_id"],
        "encountered_source":portrait,
    }))).await;
    case.case_request(&format!("epistemic/public-prominence/{recognition_id}"), Some(json!({
        "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
        "observation":"RECOGNITION_REPORTED", "audience_scope":"Mara only",
        "effective_from":"2026-11-20", "effective_through":"2026-11-20", "available_on":"2026-11-23",
        "claim_object_id":familiarity["object_id"], "representation_id":familiarity["representation_id"],
    }))).await;
    let recognition_path = format!(
        "epistemic/public-prominence?subject_actor_id={frank}&audience_actor_id={mara}&cue=FACE&on=2026-11-20"
    );
    let early = case
        .case_request(
            &format!("{recognition_path}&known_through=2026-11-22"),
            None,
        )
        .await;
    assert_eq!(early["records"], json!([]));
    let recognition = case
        .case_request(
            &format!("{recognition_path}&known_through=2026-11-23"),
            None,
        )
        .await;
    assert_eq!(
        recognition["records"][0]["record_id"],
        json!(recognition_id)
    );
    assert_eq!(
        recognition["records"][0]["representation_id"],
        familiarity["representation_id"]
    );

    let driver = case
        .case_node(
            "HYPOTHESIS",
            "Frank may have driven the tow truck.",
            "Requires the step that identifies the person behind the wheel.",
        )
        .await;
    let someone_drove = case
        .case_node(
            "FINDING",
            "Mara reported that someone steered the truck.",
            "The act can be examined with the driver's identity unresolved.",
        )
        .await;
    let object_id = |source: &Value| {
        source["object_id"]
            .as_str()
            .unwrap()
            .parse::<Uuid>()
            .unwrap()
    };
    let action_id = object_id(&action);
    let attribution_id = object_id(&attribution);
    let driver_argument = case
        .case_argument(
            driver,
            "Assess whether the report places Frank at the wheel.",
        )
        .await;
    let action_argument = case
        .case_argument(someone_drove, "Assess the reported maneuver.")
        .await;
    let driver_route = case
        .case_ground(
            driver_argument,
            &[attribution_id, action_id],
            "The route depends on both the description of the act and Mara's attribution.",
        )
        .await;
    let action_route = case
        .case_ground(
            action_argument,
            &[action_id],
            "Mara's description of someone steering.",
        )
        .await;
    let endpoint = uri(&case, "epistemic/detail-exposure-review");
    let (status, review) = invoke(case.router.clone(), request("POST", &endpoint, &case.token, Some(json!({
        "witness_actor_id":mara, "testimony_detail":attribution, "candidate_source":portrait,
        "exposure_record_id":exposure_id, "testimony_from":"2026-11-20", "testimony_through":"2026-11-20",
        "known_through":"2026-11-23",
    })))).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert_eq!(review["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(review["exposure"]["encountered_source"], portrait);
    assert_eq!(review["affected_routes"].as_array().unwrap().len(), 1);
    assert_eq!(
        review["affected_routes"][0]["grounding_set_id"],
        json!(driver_route)
    );
    let workbench = case.case_request("epistemic/workbench", None).await;
    let route = super::case_row(
        &workbench,
        "grounding_sets",
        "grounding_set_id",
        action_route,
    );
    assert_eq!(route["members"].as_array().unwrap().len(), 1);
    assert_eq!(route["members"][0]["ground_object_id"], json!(action_id));
    let action_provenance =
        super::case_row(&workbench, "artifact_provenance", "object_id", action_id);
    assert_eq!(
        action_provenance["representation_id"],
        action["representation_id"]
    );
    assert_ne!(
        action_provenance["representation_id"],
        familiarity["representation_id"]
    );
}

#[tokio::test]
async fn alder_bend_joins_order_reports_only_with_an_explicit_same_event_link() {
    let case = secure_case().await;
    let viewing = linked_passage(&case, "Photo viewing", "I saw the archive photo.").await;
    let arrival = linked_passage(&case, "Mara's arrival", "Then I got to the station.").await;
    let june = linked_passage(
        &case,
        "June's account of the arrival",
        "Mara signed in when she arrived.",
    )
    .await;
    let log = linked_passage(&case, "Station register", "Mara Ellis signed in at 16:10.").await;
    let testimony =
        linked_passage(&case, "First interview", "Mara gave her first statement.").await;
    let first = order_report(&case, &viewing, &arrival, &arrival, "2026-11-24").await;
    let second = order_report(&case, &june, &testimony, &june, "2026-11-24").await;
    let (link, body) = same_event_report(&case, &june, &arrival, &log, "2026-11-25").await;
    let item = uri(&case, &format!("{PATH}/{link}"));
    let (status, reply) = invoke(
        case.router.clone(),
        request("POST", &item, &case.token, Some(body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "GET",
            &format!("{item}?known_through=2026-11-24"),
            &case.token,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let posted = case
        .case_request(&format!("{PATH}/{link}?known_through=2026-11-25"), None)
        .await;
    assert_eq!(posted["source"], log);
    assert_eq!(posted["same_event_rationale"], body["same_event_rationale"]);
    assert!(
        posted["recorded_by"]
            .as_str()
            .unwrap()
            .parse::<Uuid>()
            .is_ok()
    );
    assert!(posted.get("earlier").is_none());
    let endpoint = uri(&case, "epistemic/chronology/compare");
    let compare = |left: &Value, right: &Value, ids: &[Uuid], date: &str| {
        invoke(
            case.router.clone(),
            request(
                "POST",
                &endpoint,
                &case.token,
                Some(json!({
                    "left":left,"right":right,"report_ids":ids,"known_through":date,
                })),
            ),
        )
    };
    let early = compare(&viewing, &testimony, &[first, link, second], "2026-11-24")
        .await
        .1;
    assert_eq!(early["order"], "UNDETERMINED");
    assert_eq!(early["unavailable_report_ids"], json!([link]));
    let unselected = compare(&viewing, &testimony, &[first, second], "2026-11-25")
        .await
        .1;
    assert_eq!(unselected["order"], "UNDETERMINED");
    let (status, chain) = compare(&viewing, &testimony, &[first, link, second], "2026-11-25").await;
    assert_eq!(status, StatusCode::OK, "{chain}");
    assert_eq!(chain["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(chain["left_before_right"][1], posted);
    assert_eq!(chain["left_before_right"][0]["report_id"], json!(first));
    assert_eq!(chain["left_before_right"][2]["report_id"], json!(second));
    let equal = compare(&arrival, &june, &[link], "2026-11-25").await.1;
    assert_eq!(equal["order"], "SAME_EVENT");
    assert_eq!(equal["same_event_path"], json!([posted]));
    assert_eq!(equal["left_before_right"], json!([]));
    assert_eq!(equal["right_before_left"], json!([]));
    let conflicting_order = order_report(&case, &arrival, &june, &log, "2026-11-26").await;
    let conflict = compare(
        &viewing,
        &testimony,
        &[first, second, link, conflicting_order],
        "2026-11-26",
    )
    .await
    .1;
    assert_eq!(conflict["order"], "CONFLICT");
    assert!(
        conflict["conflicted_steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| {
                let edge = &step["report_id"];
                let opposing = &step["opposing_report_ids"];
                (edge == &json!(link) && opposing == &json!([conflicting_order]))
                    || (edge == &json!(conflicting_order) && opposing == &json!([link]))
            })
    );
    let same_event_conflict = compare(&arrival, &june, &[link, conflicting_order], "2026-11-26")
        .await
        .1;
    assert_eq!(same_event_conflict["order"], "CONFLICT");
    assert_eq!(same_event_conflict["same_event_path"], json!([posted]));
}

#[tokio::test]
async fn alder_bend_compares_chains_using_only_selected_reports_available_at_the_cutoff() {
    let case = secure_case().await;
    let photo = linked_passage(&case, "Photo viewing", "Mara saw the picture.").await;
    let walk = linked_passage(&case, "Walk to the station", "Mara walked to the station.").await;
    let interview = linked_passage(&case, "Initial interview", "Mara gave her statement.").await;
    let report_mara = linked_passage(
        &case,
        "Mara describes the sequence",
        "I saw the picture and then walked to the station.",
    )
    .await;
    let report_june = linked_passage(
        &case,
        "June describes the station",
        "Mara arrived at the station before the interview.",
    )
    .await;
    let opposing = linked_passage(
        &case,
        "Archive recollection",
        "The viewing only came after the interview.",
    )
    .await;
    let first = order_report(&case, &photo, &walk, &report_mara, "2026-11-24").await;
    let second = order_report(&case, &walk, &interview, &report_june, "2026-11-25").await;
    let reverse = order_report(&case, &interview, &photo, &opposing, "2026-11-26").await;
    let endpoint = uri(&case, "epistemic/chronology/compare");
    let compare = |cutoff: &str, ids: &[Uuid]| {
        let body = json!({
            "left":photo, "right":interview, "known_through":cutoff, "report_ids":ids,
        });
        invoke(
            case.router.clone(),
            request("POST", &endpoint, &case.token, Some(body)),
        )
    };

    let (status, early) = compare("2026-11-24", &[first, second]).await;
    assert_eq!(status, StatusCode::OK, "{early}");
    assert_eq!(early["order"], "UNDETERMINED");
    assert_eq!(early["unavailable_report_ids"], json!([second]));
    let (status, chain) = compare("2026-11-26", &[second, first]).await;
    assert_eq!(status, StatusCode::OK, "{chain}");
    assert_eq!(chain["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(chain["order_is_conditional_on_selected_reports"], true);
    assert_eq!(chain["left_before_right"][0]["report_id"], json!(first));
    assert_eq!(chain["left_before_right"][1]["report_id"], json!(second));
    assert_eq!(chain["left_before_right"][1]["source"], report_june);
    assert_eq!(chain["right_before_left"], json!([]));
    assert!(chain.get("shared_chain_sources").is_none());
    assert_eq!(compare("2026-11-26", &[first, second]).await.1, chain);
    let conflict = compare("2026-11-26", &[first, reverse, second]).await.1;
    assert_eq!(conflict["order"], "CONFLICT");
    assert_eq!(conflict["left_before_right"], chain["left_before_right"]);
    assert_eq!(
        conflict["right_before_left"][0]["report_id"],
        json!(reverse)
    );
    assert_eq!(
        compare("2026-11-26", &[reverse]).await.1["order"],
        "RIGHT_BEFORE_LEFT"
    );
    assert_eq!(compare("2026-11-26", &[]).await.1["order"], "UNDETERMINED");
    assert_eq!(
        compare("2026-11-26", &[first, first]).await.0,
        StatusCode::BAD_REQUEST
    );
    let probe_path = uri(&case, "epistemic/chronology/next-check");
    let next_check = |cutoff: &str, report_ids: &[Uuid]| {
        invoke(
            case.router.clone(),
            request(
                "POST",
                &probe_path,
                &case.token,
                Some(json!({
                    "left":photo,"right":interview,"known_through":cutoff,"report_ids":report_ids,
                })),
            ),
        )
    };
    assert_eq!(
        next_check("2026-11-26", &[first, second]).await.1["follow_up"],
        Value::Null
    );
    let (status, unresolved) = next_check("2026-11-26", &[]).await;
    assert_eq!(status, StatusCode::OK, "{unresolved}");
    assert_eq!(
        unresolved["follow_up"],
        json!({
            "kind":"FIND_SOURCE_FOR_ORDER","left":photo,"right":interview,
        })
    );
    let pending = next_check("2026-11-24", &[first, second]).await.1;
    assert_eq!(pending["follow_up"]["kind"], "CHECK_SELECTED_REPORTS");
    assert_eq!(
        pending["follow_up"]["unavailable_report_ids"],
        json!([second])
    );
    let disputed = next_check("2026-11-26", &[first, second, reverse]).await.1;
    assert_eq!(disputed["comparison"], conflict);
    assert_eq!(disputed["follow_up"]["kind"], "VERIFY_OPPOSING_ORDERS");
    let flagged = &disputed["comparison"]["conflicted_steps"][0];
    assert_eq!(
        disputed["follow_up"]["source_report_id"],
        flagged["report_id"]
    );
    assert_eq!(
        disputed["follow_up"]["opposing_report_ids"],
        flagged["opposing_report_ids"]
    );
    let photo_object = photo["object_id"].as_str().unwrap();
    let alternatives_endpoint = uri(&case, "epistemic/chronology/compare-alternatives");
    let selection_ids = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    let alternatives = json!({
        "left":photo, "right":interview, "known_through":"2026-11-26",
        "selections":[
            {"selection_id":selection_ids[0],"report_ids":[first,second]},
            {"selection_id":selection_ids[1],"report_ids":[reverse]},
            {"selection_id":selection_ids[2],"report_ids":[first,second,reverse]},
        ]
    });
    let compare_sets = |body| {
        invoke(
            case.router.clone(),
            request("POST", &alternatives_endpoint, &case.token, Some(body)),
        )
    };
    let (status, alternatives_result) = compare_sets(alternatives.clone()).await;
    assert_eq!(status, StatusCode::OK, "{alternatives_result}");
    assert_eq!(alternatives_result["conclusions_differ"], true);
    let comparisons = alternatives_result["comparisons"].as_array().unwrap();
    for (record, (id, order)) in comparisons.iter().zip(selection_ids.into_iter().zip([
        "LEFT_BEFORE_RIGHT",
        "RIGHT_BEFORE_LEFT",
        "CONFLICT",
    ])) {
        assert_eq!(record["selection_id"], json!(id));
        assert_eq!(record["comparison"]["order"], order);
    }
    let mut invalid_groups = alternatives;
    invalid_groups["selections"][1]["selection_id"] = json!(selection_ids[0]);
    assert_eq!(
        compare_sets(invalid_groups).await.0,
        StatusCode::BAD_REQUEST
    );
    let photo_representation = photo["representation_id"].as_str().unwrap();
    let filter =
        format!("event_object_id={photo_object}&event_representation_id={photo_representation}");
    let early_page = case
        .case_request(&format!("{PATH}?known_through=2026-11-25&{filter}"), None)
        .await;
    assert_eq!(early_page["records"].as_array().unwrap().len(), 1);
    assert_eq!(early_page["records"][0]["report_id"], json!(first));
    for (role, report) in [("earlier", first), ("later", reverse)] {
        let result = case
            .case_request(
                &format!("{PATH}?known_through=2026-11-26&{filter}&event_role={role}"),
                None,
            )
            .await;
        assert_eq!(result["records"].as_array().unwrap().len(), 1);
        assert_eq!(result["records"][0]["report_id"], json!(report));
    }
    let source_filter = |source: &Value| {
        format!(
            "source_object_id={}&source_representation_id={}",
            source["object_id"].as_str().unwrap(),
            source["representation_id"].as_str().unwrap(),
        )
    };
    let mara_filter = source_filter(&report_mara);
    let june_filter = source_filter(&report_june);
    let attributed = case
        .case_request(
            &format!("{PATH}?known_through=2026-11-25&{june_filter}"),
            None,
        )
        .await;
    assert_eq!(attributed["records"].as_array().unwrap().len(), 1);
    assert_eq!(attributed["records"][0]["report_id"], json!(second));
    let intersections = format!("{PATH}?known_through=2026-11-25&{filter}");
    let matches = case
        .case_request(&format!("{intersections}&{mara_filter}"), None)
        .await;
    assert_eq!(matches, early_page);
    let empty = case
        .case_request(&format!("{intersections}&{june_filter}"), None)
        .await;
    assert_eq!(empty["records"], json!([]));
    let partial_source = uri(
        &case,
        &format!(
            "{PATH}?known_through=2026-11-25&source_object_id={}",
            report_mara["object_id"].as_str().unwrap()
        ),
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &partial_source, &case.token, None)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST,
    );
    let prefix = format!("{PATH}?known_through=2026-11-26&limit=1&{filter}");
    let page = case.case_request(&prefix, None).await;
    let cursor = page["next_after"].as_str().unwrap();
    let tail = case
        .case_request(&format!("{prefix}&after={cursor}"), None)
        .await;
    assert_eq!(tail["next_after"], Value::Null);
    let mut included = vec![
        page["records"][0]["report_id"].clone(),
        tail["records"][0]["report_id"].clone(),
    ];
    included.sort_by_key(|value| value.as_str().unwrap().to_owned());
    let mut expected = [first, reverse];
    expected.sort();
    assert_eq!(included, json!(expected).as_array().unwrap().as_slice());
    let invalid = uri(
        &case,
        &format!("{PATH}?known_through=2026-11-26&event_object_id={photo_object}"),
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &invalid, &case.token, None)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let withdrawal_path = uri(&case, &format!("{PATH}/{reverse}/withdraw"));
    let withdrawal = json!({"available_on":"2026-11-27","rationale":"The report placed a different photograph."});
    let record_withdrawal = |body: Value, token: &str| {
        invoke(
            case.router.clone(),
            request("POST", &withdrawal_path, token, Some(body)),
        )
    };
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let other = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, true, 1)
        .await
        .unwrap();
    assert_eq!(
        record_withdrawal(withdrawal.clone(), &other).await.0,
        StatusCode::NOT_FOUND
    );
    let mut early = withdrawal.clone();
    early["available_on"] = json!("2026-11-25");
    assert_eq!(
        record_withdrawal(early, &case.token).await.0,
        StatusCode::BAD_REQUEST
    );
    for status in [StatusCode::CREATED, StatusCode::OK] {
        assert_eq!(
            record_withdrawal(withdrawal.clone(), &case.token).await.0,
            status
        );
    }
    assert_eq!(
        compare("2026-11-26", &[first, reverse, second]).await.1,
        conflict
    );
    let after = compare("2026-11-27", &[first, reverse, second]).await.1;
    assert_eq!(after["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(after["unavailable_report_ids"], json!([reverse]));
    let historical = case
        .case_request(&format!("{PATH}/{reverse}?known_through=2026-11-26"), None)
        .await;
    assert!(historical.get("withdrawal").is_none());
    let withdrawn = case
        .case_request(&format!("{PATH}/{reverse}?known_through=2026-11-27"), None)
        .await;
    assert_eq!(
        withdrawn["withdrawal"]["rationale"],
        withdrawal["rationale"]
    );
    assert_eq!(
        withdrawn["withdrawal"]["recorded_by"],
        withdrawn["recorded_by"]
    );
    let listed = case
        .case_request(&format!("{PATH}?known_through=2026-11-27&{filter}"), None)
        .await;
    assert_eq!(
        super::case_row(&listed, "records", "report_id", reverse),
        &withdrawn
    );
    let endpoint = uri(&case, "epistemic/chronology/compare-cutoffs");
    let difference = |earlier: &str, later: &str| {
        invoke(
            case.router.clone(),
            request(
                "POST",
                &endpoint,
                &case.token,
                Some(json!({
                    "left":photo, "right":interview, "report_ids":[first,second,reverse],
                    "earlier_cutoff":earlier, "later_cutoff":later,
                })),
            ),
        )
    };
    let (status, changed) = difference("2026-11-24", "2026-11-27").await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["earlier"]["order"], "UNDETERMINED");
    assert_eq!(changed["later"], after);
    assert_eq!(changed["order_changed"], true);
    assert_eq!(changed["returned_paths_changed"], true);
    assert_eq!(changed["newly_considered_report_ids"], json!([second]));
    assert_eq!(changed["newly_withdrawn_report_ids"], json!([reverse]));
    let unchanged = difference("2026-11-27", "2026-11-27").await.1;
    assert_eq!(unchanged["order_changed"], false);
    assert_eq!(unchanged["returned_paths_changed"], false);
    assert_eq!(
        difference("2026-11-27", "2026-11-26").await.0,
        StatusCode::BAD_REQUEST
    );
    let from_same_passage =
        order_report(&case, &walk, &interview, &report_mara, "2026-11-27").await;
    let shared = compare("2026-11-27", &[first, from_same_passage]).await.1;
    assert_eq!(shared["order"], "LEFT_BEFORE_RIGHT");
    let mut source_report_ids = [first, from_same_passage];
    source_report_ids.sort();
    assert_eq!(
        shared["shared_chain_sources"],
        json!([{
            "representation_id":report_mara["representation_id"],
            "report_ids":source_report_ids,
        }])
    );
    let omissions_endpoint = uri(&case, "epistemic/chronology/compare-source-omissions");
    let check = |body| {
        invoke(
            case.router.clone(),
            request("POST", &omissions_endpoint, &case.token, Some(body)),
        )
    };
    let mut request_body = json!({
        "left":photo,"right":interview,"known_through":"2026-11-27",
        "report_ids":[first,from_same_passage,reverse],
        "source_representation_ids":[report_mara["representation_id"],report_june["representation_id"]],
    });
    let (status, sensitivity) = check(request_body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{sensitivity}");
    let baseline = compare("2026-11-27", &[first, from_same_passage, reverse])
        .await
        .1;
    assert_eq!(sensitivity["baseline"], baseline);
    let dependent = &sensitivity["omissions"][0];
    assert_eq!(dependent["omitted_report_ids"], json!(source_report_ids));
    assert_eq!(dependent["order_changed"], true);
    assert_eq!(dependent["comparison"]["order"], "UNDETERMINED");
    assert_eq!(
        dependent["comparison"]["withdrawn_report_ids"],
        json!([reverse])
    );
    let unrelated = &sensitivity["omissions"][1];
    assert_eq!(unrelated["omitted_report_ids"], json!([]));
    assert_eq!(unrelated["order_changed"], false);
    assert_eq!(unrelated["comparison"], baseline);
    request_body["source_representation_ids"][1] = report_mara["representation_id"].clone();
    assert_eq!(check(request_body).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn alder_bend_uses_a_selected_chronology_to_review_the_hat_detail() {
    let case = secure_case().await;
    let frank = Uuid::new_v4();
    let mara = Uuid::new_v4();
    for (id, name) in [(frank, "Frank Vale"), (mara, "Mara Ellis")] {
        let path = format!("/v1/workspaces/{}/actors/{id}", case.workspace);
        let (status, _) = invoke(
            case.router.clone(),
            request(
                "POST",
                &path,
                &case.token,
                Some(json!({"display_label":name})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let photo = linked_passage(
        &case,
        "Description of the red hat photo",
        "Frank wore a red hat in the archive photograph.",
    )
    .await;
    let viewing = linked_passage(
        &case,
        "Mara recalls seeing the archive photo",
        "I saw that photo before I left for the station.",
    )
    .await;
    let walk = linked_passage(
        &case,
        "Mara walks to the station",
        "She arrived with time to spare before giving her statement.",
    )
    .await;
    let hat = linked_passage(
        &case,
        "Mara's red hat testimony",
        "I recall seeing a red hat.",
    )
    .await;
    let truck = linked_passage(&case, "Mara's tow-truck sighting", "I saw a tow truck.").await;
    let identity = case
        .case_node(
            "HYPOTHESIS",
            "Frank might have driven.",
            "A route relies on the hat.",
        )
        .await;
    let sighting = case
        .case_node(
            "FINDING",
            "A tow truck was reported.",
            "An independent route.",
        )
        .await;
    let hat_argument = case
        .case_argument(identity, "Check the driver's identification.")
        .await;
    let truck_argument = case.case_argument(sighting, "Check the sighting.").await;
    let hat_route = case
        .case_ground(
            hat_argument,
            &[hat["object_id"].as_str().unwrap().parse().unwrap()],
            "Relies on the red hat.",
        )
        .await;
    case.case_ground(
        truck_argument,
        &[truck["object_id"].as_str().unwrap().parse().unwrap()],
        "Relies on the tow-truck sighting.",
    )
    .await;
    let exposure = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/public-prominence/{exposure}"),
        Some(json!({
            "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
            "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara only",
            "effective_from":null, "effective_through":null, "available_on":"2026-11-24",
            "claim_object_id":viewing["object_id"],"representation_id":viewing["representation_id"],
            "encountered_source":photo,
        })),
    )
    .await;
    let second_exposure = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/public-prominence/{second_exposure}"),
        Some(json!({
            "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
            "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara only",
            "effective_from":"2026-11-25", "effective_through":"2026-11-25",
            "available_on":"2026-11-26",
            "claim_object_id":viewing["object_id"],"representation_id":viewing["representation_id"],
            "encountered_source":photo,
        })),
    )
    .await;
    let encounters = format!(
        "epistemic/public-prominence/exposures?source_object_id={}&source_representation_id={}",
        photo["object_id"].as_str().unwrap(),
        photo["representation_id"].as_str().unwrap(),
    );
    let premature = case
        .case_request(&format!("{encounters}&known_through=2026-11-23"), None)
        .await;
    assert_eq!(premature["records"], json!([]));
    let historical = case
        .case_request(&format!("{encounters}&known_through=2026-11-24"), None)
        .await;
    assert_eq!(historical["records"].as_array().unwrap().len(), 1);
    assert_eq!(historical["records"][0]["record_id"], json!(exposure));
    let page_url = format!("{encounters}&known_through=2026-11-26&limit=1");
    let head = case.case_request(&page_url, None).await;
    let cursor = head["next_after"].as_str().unwrap();
    let tail = case
        .case_request(&format!("{page_url}&after={cursor}"), None)
        .await;
    assert_eq!(tail["next_after"], Value::Null);
    let listed: std::collections::BTreeSet<_> = [&head, &tail]
        .into_iter()
        .map(|page| {
            page["records"][0]["record_id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap()
        })
        .collect();
    assert_eq!(listed, [exposure, second_exposure].into_iter().collect());
    let first = order_report(&case, &viewing, &walk, &viewing, "2026-11-24").await;
    let second = order_report(&case, &walk, &hat, &walk, "2026-11-25").await;
    let reverse = order_report(&case, &hat, &viewing, &photo, "2026-11-26").await;
    let review_path = "epistemic/detail-exposure-review";
    let endpoint = uri(&case, review_path);
    let input = |date: &str, report_ids: &[Uuid]| {
        json!({
            "witness_actor_id":mara, "testimony_detail":hat, "candidate_source":photo,
            "exposure_record_id":exposure, "testimony_from":null, "testimony_through":null,
            "known_through":date, "chronology_report_ids":report_ids,
        })
    };
    let review = |body| {
        invoke(
            case.router.clone(),
            request("POST", &endpoint, &case.token, Some(body)),
        )
    };
    let historical = review(input("2026-11-23", &[first, second])).await.1;
    assert_eq!(
        historical["disposition"],
        "EXPOSURE_NOT_AVAILABLE_AT_CUTOFF"
    );
    assert!(historical.get("chronology").is_none());
    let mut other_material = input("2026-11-23", &[first, second]);
    other_material["candidate_source"] = walk.clone();
    let (status, historical_other) = review(other_material.clone()).await;
    assert_eq!(status, StatusCode::OK, "{historical_other}");
    assert_eq!(historical_other["disposition"], historical["disposition"]);
    other_material["known_through"] = json!("2026-11-25");
    assert_eq!(review(other_material).await.0, StatusCode::BAD_REQUEST);
    let direct_report = uri(
        &case,
        &format!("{review_path}/order-reports/{}", Uuid::new_v4()),
    );
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &direct_report, &case.token, Some(json!({
            "exposure_record_id":exposure, "testimony_representation_id":hat["representation_id"],
            "candidate_representation_id":walk["representation_id"],
            "direction":"EXPOSURE_BEFORE_TESTIMONY", "source":viewing, "available_on":"2026-11-25",
        }))),
    ).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let incomplete = review(input("2026-11-24", &[first, second])).await.1;
    assert_eq!(incomplete["disposition"], "ORDER_UNCERTAIN");
    assert_eq!(
        incomplete["chronology"]["unavailable_report_ids"],
        json!([second])
    );
    let chain = review(input("2026-11-25", &[first, second])).await.1;
    assert_eq!(chain["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(chain["exposure"]["encountered_source"], photo);
    assert_eq!(
        chain["chronology"]["left_before_right"][0]["report_id"],
        json!(first)
    );
    assert_eq!(
        chain["chronology"]["left_before_right"][1]["report_id"],
        json!(second)
    );
    assert_eq!(chain["affected_routes"].as_array().unwrap().len(), 1);
    assert_eq!(
        chain["affected_routes"][0]["grounding_set_id"],
        json!(hat_route)
    );
    let conflict = review(input("2026-11-26", &[first, second, reverse]))
        .await
        .1;
    assert_eq!(conflict["disposition"], "ORDER_CONFLICT");
    assert_eq!(conflict["affected_routes"], json!([]));

    let disputed_segment = order_report(&case, &hat, &walk, &photo, "2026-11-26").await;
    let intermediate_conflict = review(input("2026-11-26", &[first, second, disputed_segment]))
        .await
        .1;
    assert_eq!(intermediate_conflict["disposition"], "ORDER_CONFLICT");
    assert_eq!(intermediate_conflict["affected_routes"], json!([]));
    assert_eq!(
        intermediate_conflict["chronology"]["right_before_left"],
        json!([])
    );
    assert_eq!(
        intermediate_conflict["chronology"]["conflicted_steps"],
        json!([{"report_id":second,"opposing_report_ids":[disputed_segment]}])
    );

    let review_input = input("2026-11-27", &[first, second]);
    let before_withdrawal = review(review_input.clone()).await.1;
    let suspension = case
        .case_request(
            &format!("{review_path}/route-use/{}", Uuid::new_v4()),
            Some(json!({
                "argument_id":hat_argument, "grounding_set_id":hat_route, "disposition":"SUSPEND",
                "rationale":"Check the chronology behind the hat detail.", "review":review_input,
                "expected_review_sha256":before_withdrawal["review_sha256"],
            })),
        )
        .await;
    assert_eq!(
        suspension["decision"]["basis"]["result"]["chronology"],
        before_withdrawal["chronology"]
    );
    case.case_request(&format!("{PATH}/{first}/withdraw"), Some(json!({
        "available_on":"2026-11-27","rationale":"The report referred to a different visit to the station.",
    }))).await;
    let (status, after) = review(review_input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["disposition"], "ORDER_UNCERTAIN");
    assert_eq!(after["chronology"]["withdrawn_report_ids"], json!([first]));
    assert_eq!(
        after["reconsiderable_suspensions"][0]["suspension_event_id"],
        suspension["decision"]["event_id"]
    );
    let restored = case.case_request(&format!("{review_path}/route-use/{}",Uuid::new_v4()), Some(json!({
        "argument_id":hat_argument, "grounding_set_id":hat_route, "disposition":"USE",
        "rationale":"Restore the route now that its chronological basis was withdrawn.", "review":review_input,
        "expected_review_sha256":after["review_sha256"],
    }))).await;
    assert_eq!(restored["decision"]["disposition"], "USE");

    let separate_account = linked_passage(
        &case,
        "June's description of the station arrival",
        "I put Mara's name in the ledger when she arrived.",
    )
    .await;
    let ledger = linked_passage(
        &case,
        "Station arrival entry for Mara",
        "Mara Ellis, 16:10, signed in.",
    )
    .await;
    let occasion = order_report(&case, &viewing, &walk, &viewing, "2026-11-27").await;
    let interview = order_report(
        &case,
        &separate_account,
        &hat,
        &separate_account,
        "2026-11-27",
    )
    .await;
    let (link, _) = same_event_report(&case, &walk, &separate_account, &ledger, "2026-11-27").await;
    let linked_selection = [occasion, link, interview];
    let unlinked_selection = [occasion, interview];
    let unlinked = review(input("2026-11-27", &unlinked_selection)).await.1;
    assert_eq!(unlinked["disposition"], "ORDER_UNCERTAIN");
    let historical_input = input("2026-11-27", &linked_selection);
    let (status, linked) = review(historical_input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    assert_eq!(linked["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(
        linked["chronology"]["left_before_right"][1]["report_id"],
        json!(link)
    );
    let linked_suspension_id = Uuid::new_v4();
    let linked_suspension = case
        .case_request(
            &format!("{review_path}/route-use/{linked_suspension_id}"),
            Some(json!({
                "argument_id":hat_argument, "grounding_set_id":hat_route, "disposition":"SUSPEND",
                "rationale":"The arrival records appear to refer to the same visit.",
                "review":historical_input, "expected_review_sha256":linked["review_sha256"],
            })),
        )
        .await;
    assert_eq!(
        linked_suspension["decision"]["basis"]["result"]["chronology"],
        linked["chronology"]
    );
    case.case_request(&format!("{PATH}/{link}/withdraw"), Some(json!({
        "available_on":"2026-11-28","rationale":"The recovered full register shows two different visits.",
    }))).await;
    let historical_review = review(input("2026-11-27", &linked_selection)).await.1;
    assert_eq!(historical_review, linked);
    let current = review(input("2026-11-28", &linked_selection)).await.1;
    assert_eq!(current["disposition"], "ORDER_UNCERTAIN");
    assert_eq!(
        current["chronology"]["selected_withdrawals"][0]["report_id"],
        json!(link)
    );
    let without_link = input("2026-11-28", &unlinked_selection);
    let (status, recheck) = review(without_link.clone()).await;
    assert_eq!(status, StatusCode::OK, "{recheck}");
    assert_eq!(recheck["disposition"], "ORDER_UNCERTAIN");
    assert_eq!(
        recheck["reconsiderable_suspensions"][0]["suspension_event_id"],
        json!(linked_suspension_id)
    );
    let resumed = case
        .case_request(
            &format!("{review_path}/route-use/{}", Uuid::new_v4()),
            Some(json!({
                "argument_id":hat_argument, "grounding_set_id":hat_route, "disposition":"USE",
                "rationale":"The reported order relied on joining two different visits.",
                "review":without_link, "expected_review_sha256":recheck["review_sha256"],
            })),
        )
        .await;
    assert_eq!(resumed["decision"]["disposition"], "USE");
}

#[tokio::test]
async fn chronology_prefers_an_available_chain_without_a_disputed_intermediate_step() {
    let case = secure_case().await;
    let viewing = linked_passage(&case, "Photo", "Mara sees the photo.").await;
    let arrival = linked_passage(&case, "Arrival", "Mara arrives at the station.").await;
    let sign_in = linked_passage(&case, "Sign-in", "Mara signs in at the station.").await;
    let interview = linked_passage(&case, "Interview", "Mara gives her statement.").await;
    let day = "2026-11-26";
    let a = order_report(&case, &viewing, &arrival, &viewing, day).await;
    let b = order_report(&case, &arrival, &interview, &arrival, day).await;
    let c = order_report(&case, &interview, &arrival, &interview, day).await;
    let d = order_report(&case, &viewing, &sign_in, &viewing, day).await;
    let e = order_report(&case, &sign_in, &interview, &sign_in, day).await;
    let endpoint = uri(&case, "epistemic/chronology/compare");
    let (status, body) = invoke(
        case.router.clone(),
        request(
            "POST",
            &endpoint,
            &case.token,
            Some(json!({
                "left":viewing, "right":interview, "known_through":day, "report_ids":[a,b,c,d,e],
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(body["left_before_right"][0]["report_id"], json!(d));
    assert_eq!(body["left_before_right"][1]["report_id"], json!(e));
    assert!(body.get("conflicted_steps").is_none());
    let snapshots = "epistemic/chronology/snapshots";
    let clean = Uuid::new_v4();
    let disputed = Uuid::new_v4();
    for (id, report_ids) in [(clean, vec![a, b, c, d, e]), (disputed, vec![a, b, c])] {
        case.case_request(
            &format!("{snapshots}/{id}"),
            Some(json!({
                "left":viewing,"right":interview,"known_through":day,"report_ids":report_ids,
            })),
        )
        .await;
    }
    let basis = case
        .case_request(&format!("{snapshots}?basis_report_id={c}"), None)
        .await;
    assert_eq!(basis["records"].as_array().unwrap().len(), 1);
    assert_eq!(basis["records"][0]["snapshot_id"], json!(disputed));
}

#[tokio::test]
async fn chronology_correction_replaces_a_report_once_and_retains_both_versions() {
    let case = secure_case().await;
    let viewing =
        linked_passage(&case, "Mara views the photo", "Mara saw the archive photo.").await;
    let interview = linked_passage(&case, "Mara makes a statement", "Mara was interviewed.").await;
    let source = linked_passage(
        &case,
        "Reported sequence",
        "The interview came before the viewing.",
    )
    .await;
    let original = order_report(&case, &viewing, &interview, &source, "2026-11-24").await;
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let endpoint = uri(&case, &format!("{PATH}/{original}/correct"));
    let correction = |id| {
        json!({
            "replacement_report_id":id, "rationale":"The investigator transposed the two events.",
            "replacement":{"earlier":interview,"later":viewing,"source":source,"available_on":"2026-11-26"},
        })
    };
    let send = |body| {
        invoke(
            case.router.clone(),
            request("POST", &endpoint, &case.token, Some(body)),
        )
    };
    let separate = order_report(&case, &interview, &viewing, &source, "2026-11-26").await;
    assert_eq!(send(correction(separate)).await.0, StatusCode::CONFLICT);
    let untouched = case
        .case_request(&format!("{PATH}/{original}?known_through=2026-11-26"), None)
        .await;
    assert!(untouched.get("withdrawal").is_none());
    let (left, right) = tokio::join!(send(correction(first)), send(correction(second)));
    let (winner, rejected) = if left.0 == StatusCode::CREATED {
        (left, right)
    } else {
        (right, left)
    };
    assert_eq!(winner.0, StatusCode::CREATED, "{}", winner.1);
    assert_eq!(rejected.0, StatusCode::CONFLICT);
    let chosen: Uuid = winner.1["replacement_report_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let other = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, true, 1)
        .await
        .unwrap();
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &endpoint, &other, Some(correction(chosen))),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(send(correction(chosen)).await.0, StatusCode::OK);
    let old = case
        .case_request(&format!("{PATH}/{original}?known_through=2026-11-25"), None)
        .await;
    assert!(old.get("withdrawal").is_none());
    let page = case
        .case_request(&format!("{PATH}?known_through=2026-11-26"), None)
        .await;
    assert_eq!(page["records"].as_array().unwrap().len(), 3);
    let withdrawn = super::case_row(&page, "records", "report_id", original);
    assert_eq!(
        withdrawn["withdrawal"]["replacement_report_id"],
        json!(chosen)
    );
    let current = super::case_row(&page, "records", "report_id", chosen);
    assert_eq!(current["replaces_report_id"], json!(original));
    assert_eq!(current["earlier"], interview);
    assert_eq!(current["later"], viewing);
    let author = current["recorded_by"].as_str().unwrap();
    let source_id = source["object_id"].as_str().unwrap();
    let source_representation = source["representation_id"].as_str().unwrap();
    let browse = format!(
        "{PATH}?known_through=2026-11-26&available_from=2026-11-26&source_object_id={source_id}&source_representation_id={source_representation}"
    );
    let by_author = case
        .case_request(&format!("{browse}&recorded_by={author}"), None)
        .await;
    let mut retained: Vec<_> = by_author["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["report_id"].as_str().unwrap().parse::<Uuid>().unwrap())
        .collect();
    retained.sort_unstable();
    let mut expected = [chosen, separate];
    expected.sort_unstable();
    assert_eq!(retained, expected);
    let different = case
        .case_request(&format!("{browse}&recorded_by={}", Uuid::new_v4()), None)
        .await;
    assert_eq!(different["records"], json!([]));
    for range in ["2026-11-27", "2026-11-31"] {
        let invalid = uri(
            &case,
            &format!("{PATH}?known_through=2026-11-26&available_from={range}"),
        );
        assert_eq!(
            invoke(
                case.router.clone(),
                request("GET", &invalid, &case.token, None)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let active = case
        .case_request(
            &format!("{PATH}?known_through=2026-11-26&state=active"),
            None,
        )
        .await;
    assert_eq!(active["records"].as_array().unwrap().len(), 2);
    assert!(
        active["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|report| report.get("withdrawal").is_none())
    );
    let withdrawn_page = case
        .case_request(
            &format!("{PATH}?known_through=2026-11-26&state=withdrawn"),
            None,
        )
        .await;
    assert_eq!(withdrawn_page["records"], json!([withdrawn]));
    let old_withdrawals = case
        .case_request(
            &format!("{PATH}?known_through=2026-11-25&state=withdrawn"),
            None,
        )
        .await;
    assert_eq!(old_withdrawals["records"], json!([]));
    let strict = case
        .case_request(
            &format!("{PATH}?known_through=2026-11-26&report_kind=strict_order"),
            None,
        )
        .await;
    assert_eq!(strict, page);
    let identities = case
        .case_request(
            &format!("{PATH}?known_through=2026-11-26&report_kind=same_event"),
            None,
        )
        .await;
    assert_eq!(identities["records"], json!([]));
    let chain = case
        .case_request(
            &format!("{PATH}/{original}/correction-history?known_through=2026-11-26"),
            None,
        )
        .await;
    assert_eq!(chain["successors"][0]["next_version_id"], json!(chosen));
    assert_eq!(chain["successors"][0]["available_on"], "2026-11-26");
    assert_eq!(chain["predecessors"], json!([]));
    let previous = case
        .case_request(
            &format!("{PATH}/{chosen}/correction-history?known_through=2026-11-26"),
            None,
        )
        .await;
    assert_eq!(previous["predecessors"], chain["successors"]);
    let before = case
        .case_request(
            &format!("{PATH}/{original}/correction-history?known_through=2026-11-25"),
            None,
        )
        .await;
    assert_eq!(before["successors"], json!([]));
    let early_replacement = uri(
        &case,
        &format!("{PATH}/{chosen}/correction-history?known_through=2026-11-25"),
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &early_replacement, &case.token, None)
        )
        .await
        .0,
        StatusCode::NOT_FOUND,
    );
    let chronology_endpoint = uri(&case, "epistemic/chronology/compare");
    let chronology = |date, ids: &[Uuid]| {
        invoke(
            case.router.clone(),
            request(
                "POST",
                &chronology_endpoint,
                &case.token,
                Some(json!({
                    "left":viewing,"right":interview,"known_through":date,"report_ids":ids,
                })),
            ),
        )
    };
    let (status, old_comparison) = chronology("2026-11-25", &[original, chosen]).await;
    assert_eq!(status, StatusCode::OK, "{old_comparison}");
    assert_eq!(old_comparison["order"], "LEFT_BEFORE_RIGHT");
    assert!(old_comparison.get("selected_withdrawals").is_none());
    let (status, withdrawn_only) = chronology("2026-11-26", &[original]).await;
    assert_eq!(status, StatusCode::OK, "{withdrawn_only}");
    assert_eq!(withdrawn_only["order"], "UNDETERMINED");
    assert_eq!(withdrawn_only["selected_withdrawals"], json!([withdrawn]));
    let probe_path = uri(&case, "epistemic/chronology/next-check");
    let (status, probe) = invoke(case.router.clone(), request(
        "POST", &probe_path, &case.token, Some(json!({
            "left":viewing,"right":interview,"known_through":"2026-11-26","report_ids":[original]
        })),
    )).await;
    assert_eq!(status, StatusCode::OK, "{probe}");
    assert_eq!(probe["follow_up"]["kind"], "CHECK_REPLACEMENT_REPORTS");
    assert_eq!(
        probe["follow_up"]["replacements"],
        json!([{
            "withdrawn_report_id":original,"replacement_report_id":chosen,
        }])
    );
    assert_eq!(probe["comparison"], withdrawn_only);
    let (status, corrected) = chronology("2026-11-26", &[original, chosen]).await;
    assert_eq!(status, StatusCode::OK, "{corrected}");
    assert_eq!(corrected["order"], "RIGHT_BEFORE_LEFT");
    assert_eq!(corrected["right_before_left"], json!([current]));
    assert_eq!(corrected["selected_withdrawals"], json!([withdrawn]));
    assert_eq!(
        case.case_request(&format!("{PATH}/{chosen}?known_through=2026-11-26"), None)
            .await,
        *current
    );
    let terminal_reason = "The source withdrew the corrected sequence.";
    case.case_request(
        &format!("{PATH}/{chosen}/withdraw"),
        Some(json!({
            "available_on":"2026-11-27","rationale":terminal_reason,
        })),
    )
    .await;
    let chain_path = format!("{PATH}/{original}/correction-history");
    let history_before = case
        .case_request(&format!("{chain_path}?known_through=2026-11-26"), None)
        .await;
    assert!(history_before.get("terminal_withdrawal").is_none());
    let terminal = case
        .case_request(&format!("{chain_path}?known_through=2026-11-27"), None)
        .await;
    assert_eq!(terminal["terminal_withdrawal"]["report_id"], json!(chosen));
    assert_eq!(
        terminal["terminal_withdrawal"]["rationale"],
        terminal_reason
    );
}

#[tokio::test]
async fn saved_chronology_keeps_the_exact_comparison_after_a_source_is_withdrawn() {
    use sha2::{Digest, Sha256};
    use tower::ServiceExt;

    let case = secure_case().await;
    let viewing = linked_passage(&case, "Mara viewed the photo", "I saw the photo.").await;
    let arrival = linked_passage(
        &case,
        "Mara arrived at the station",
        "I walked to the station.",
    )
    .await;
    let interview = linked_passage(&case, "Mara gave a statement", "I gave my statement.").await;
    let step1 = order_report(&case, &viewing, &arrival, &viewing, "2026-11-24").await;
    let step2 = order_report(&case, &arrival, &interview, &arrival, "2026-11-25").await;
    let snapshot = Uuid::new_v4();
    let endpoint = uri(&case, &format!("epistemic/chronology/snapshots/{snapshot}"));
    let input = json!({"left":viewing, "right":interview, "report_ids":[step1,step2], "known_through":"2026-11-27"});
    let record = |body: Value, token: &str| {
        invoke(
            case.router.clone(),
            request("POST", &endpoint, token, Some(body)),
        )
    };
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    assert_eq!(
        record(input.clone(), &reader).await.0,
        StatusCode::FORBIDDEN
    );
    let live = uri(&case, "epistemic/chronology/compare");
    let preview = case
        .router
        .clone()
        .oneshot(request("POST", &live, &reader, Some(input.clone())))
        .await
        .unwrap();
    assert_eq!(preview.status(), StatusCode::OK);
    let digest = preview.headers()["x-niccolo-result-sha256"].clone();
    let conditional = |url: &str| {
        let mut req = request("POST", url, &case.token, Some(input.clone()));
        req.headers_mut()
            .insert("x-niccolo-expected-result-sha256", digest.clone());
        invoke(case.router.clone(), req)
    };
    let (status, body) = conditional(&endpoint).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let stored = &body["snapshot"];
    assert_eq!(stored["snapshot_id"], json!(snapshot));
    assert_eq!(stored["result"]["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(
        stored["result_sha256"],
        json!(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&stored["result"]).unwrap())
        ))
    );

    let replacement = Uuid::new_v4();
    case.case_request(
        &format!("{PATH}/{step2}/correct"),
        Some(json!({
            "replacement_report_id":replacement,
            "replacement":{"earlier":interview,"later":arrival,"source":arrival,"available_on":"2026-11-27"},
            "rationale":"The source referred to a later visit.",
        })),
    )
    .await;
    let (status, changed) = invoke(
        case.router.clone(),
        request("POST", &live, &reader, Some(input.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["order"], "UNDETERMINED");
    let unused = uri(
        &case,
        &format!("epistemic/chronology/snapshots/{}", Uuid::new_v4()),
    );
    assert_eq!(
        conditional(&unused).await.0,
        StatusCode::PRECONDITION_FAILED
    );
    assert_eq!(
        invoke(case.router.clone(), request("GET", &unused, &reader, None))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(conditional(&endpoint).await.0, StatusCode::OK);
    let (status, historical) = invoke(
        case.router.clone(),
        request("GET", &endpoint, &reader, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{historical}");
    assert_eq!(historical["snapshot"], *stored);
    let mut retry = input.clone();
    retry["report_ids"] = json!([step2, step1]);
    let (status, replay) = record(retry, &case.token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["snapshot"], *stored);
    assert_eq!(replay["replayed"], true);
    let recheck = |suffix: &str| {
        let path = format!("{endpoint}/recheck{suffix}");
        invoke(case.router.clone(), request("GET", &path, &reader, None))
    };
    let (status, rechecked) = recheck("").await;
    assert_eq!(status, StatusCode::OK, "{rechecked}");
    assert_eq!(rechecked["saved"], *stored);
    assert_eq!(rechecked["current"], changed);
    assert_eq!(rechecked["newly_withdrawn_report_ids"], json!([step2]));
    let replacement_pair =
        json!([{"withdrawn_report_id":step2,"replacement_report_id":replacement}]);
    assert_eq!(
        rechecked["newly_recorded_report_replacements"],
        replacement_pair
    );
    assert_eq!(rechecked["newly_available_report_ids"], json!([]));
    assert_eq!(rechecked["order_changed"], true);
    assert_eq!(rechecked["returned_paths_changed"], true);
    assert_eq!(
        rechecked["current_result_sha256"],
        json!(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&changed).unwrap())
        ))
    );
    let (status, later) = recheck("?known_through=2026-11-28").await;
    assert_eq!(status, StatusCode::OK, "{later}");
    assert_eq!(later["current"]["known_through"], "2026-11-28");
    assert_eq!(
        recheck("?known_through=2026-11-26").await.0,
        StatusCode::BAD_REQUEST
    );
    let current_id = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/chronology/snapshots/{current_id}"),
        Some(input.clone()),
    )
    .await;
    let diff = |first: Uuid, second: Uuid| {
        let path = uri(
            &case,
            &format!(
                "epistemic/chronology/snapshots/{second}/difference?prior_snapshot_id={first}"
            ),
        );
        invoke(case.router.clone(), request("GET", &path, &reader, None))
    };
    let (status, revised) = diff(snapshot, current_id).await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    assert_eq!(revised["prior"], *stored);
    assert_eq!(revised["current"]["result"], changed);
    assert_eq!(revised["order_changed"], true);
    assert_eq!(revised["returned_paths_changed"], true);
    assert_eq!(
        revised["selected_reports_no_longer_available"],
        json!([step2])
    );
    assert_eq!(revised["selected_reports_newly_withdrawn"], json!([step2]));
    assert_eq!(revised["selected_report_replacements"], replacement_pair);
    assert_eq!(revised["selected_reports_no_longer_withdrawn"], json!([]));
    let reverse_difference = diff(current_id, snapshot).await.1;
    assert_eq!(
        reverse_difference["selected_reports_no_longer_withdrawn"],
        json!([step2])
    );
    assert_eq!(revised["report_selection_removed"], json!([]));
    let reduced_id = Uuid::new_v4();
    let mut reduced = input.clone();
    reduced["report_ids"] = json!([step1]);
    case.case_request(
        &format!("epistemic/chronology/snapshots/{reduced_id}"),
        Some(reduced),
    )
    .await;
    let reduced_diff = diff(current_id, reduced_id).await.1;
    assert_eq!(reduced_diff["report_selection_removed"], json!([step2]));
    assert_eq!(
        reduced_diff["selected_reports_no_longer_available"],
        json!([])
    );
    assert_eq!(
        reduced_diff["selected_reports_no_longer_withdrawn"],
        json!([])
    );
    assert_eq!(reduced_diff["order_changed"], false);
    assert_eq!(
        diff(Uuid::new_v4(), reduced_id).await.0,
        StatusCode::NOT_FOUND
    );
    let snapshots = "epistemic/chronology/snapshots";
    let object = viewing["object_id"].as_str().unwrap();
    let passage = viewing["representation_id"].as_str().unwrap();
    let (status, page) = invoke(
        case.router.clone(),
        request(
            "GET",
            &uri(
                &case,
                &format!(
                    "{snapshots}?limit=2&event_object_id={object}&event_representation_id={passage}"
                ),
            ),
            &reader,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["records"].as_array().unwrap().len(), 2);
    let cursor = page["next_after"].as_str().unwrap();
    let last = case
        .case_request(&format!("{snapshots}?limit=2&after={cursor}"), None)
        .await;
    assert_eq!(last["records"].as_array().unwrap().len(), 1);
    assert_eq!(last["next_after"], Value::Null);
    let entry = page["records"]
        .as_array()
        .unwrap()
        .iter()
        .chain(last["records"].as_array().unwrap())
        .find(|entry| entry["snapshot_id"] == json!(snapshot))
        .unwrap();
    assert_eq!(entry["known_through"], "2026-11-27");
    assert_eq!(entry["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(entry["result_sha256"], stored["result_sha256"]);
    assert!(entry["recorded_at"].as_str().unwrap().ends_with('Z'));
    assert!(entry.get("result").is_none());
    let used = case
        .case_request(&format!("{snapshots}?basis_report_id={step2}"), None)
        .await;
    assert_eq!(used["records"].as_array().unwrap().len(), 1);
    assert_eq!(used["records"][0], *entry);
    let considered = case
        .case_request(&format!("{snapshots}?selected_report_id={step2}"), None)
        .await;
    let selected_in: std::collections::BTreeSet<_> = considered["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row["snapshot_id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap()
        })
        .collect();
    assert_eq!(selected_in, [snapshot, current_id].into_iter().collect());
    let withdrawn_snapshots = case
        .case_request(&format!("{snapshots}?withdrawn_report_id={step2}"), None)
        .await;
    assert_eq!(withdrawn_snapshots["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        withdrawn_snapshots["records"][0]["snapshot_id"],
        json!(current_id)
    );
    let used_for_event = case.case_request(&format!(
        "{snapshots}?basis_report_id={step2}&event_object_id={object}&event_representation_id={passage}"
    ), None).await;
    assert_eq!(used_for_event, used);
    let early_id = Uuid::new_v4();
    let mut early_input = input.clone();
    early_input["known_through"] = json!("2026-11-24");
    case.case_request(&format!("{snapshots}/{early_id}"), Some(early_input))
        .await;
    let unavailable = case
        .case_request(&format!("{snapshots}?unavailable_report_id={step2}"), None)
        .await;
    assert_eq!(unavailable["records"].as_array().unwrap().len(), 1);
    assert_eq!(unavailable["records"][0]["snapshot_id"], json!(early_id));
    let wrong_passage = interview["representation_id"].as_str().unwrap();
    let none = case
        .case_request(
            &format!(
                "{snapshots}?event_object_id={object}&event_representation_id={wrong_passage}"
            ),
            None,
        )
        .await;
    assert_eq!(none["records"], json!([]));
    let mut changed_input = input.clone();
    changed_input["known_through"] = json!("2026-11-28");
    assert_eq!(
        record(changed_input, &case.token).await.0,
        StatusCode::CONFLICT
    );
    let corrupt = sqlx::query(
        "UPDATE niccolo.chronology_comparison_snapshots
         SET result = jsonb_set(result, '{order}', to_jsonb('UNDETERMINED'::text))
         WHERE (workspace_id,situation_id,snapshot_id)=($1,$2,$3)",
    )
    .bind(case.workspace)
    .bind(case.situation)
    .bind(snapshot)
    .execute(&admin)
    .await
    .unwrap();
    assert_eq!(corrupt.rows_affected(), 1);
    let (status, response) = invoke(
        case.router.clone(),
        request("GET", &endpoint, &reader, None),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{response}");
    assert!(response.get("snapshot").is_none());
    assert_eq!(
        record(input, &case.token).await.0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(
        diff(snapshot, current_id).await.0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(recheck("").await.0, StatusCode::INTERNAL_SERVER_ERROR);
}
