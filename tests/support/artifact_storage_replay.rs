use super::{Setup, StatusCode, Uuid, authz, invoke, json, request, setup_with_focus};
use sqlx::postgres::PgPoolOptions;

async fn storage_case() -> (Setup, Uuid) {
    let case = setup_with_focus("Where can the investigator look for the external document?").await;
    let artifact = Uuid::new_v4();
    case.case_request(
        &format!("artifacts/{artifact}"),
        Some(json!({
            "artifact_type":"DOCUMENT","label":"External report"
        })),
    )
    .await;
    (case, artifact)
}

async fn add_reference(case: &Setup, artifact: Uuid, access_status: &str) -> (Uuid, Uuid) {
    let reference = Uuid::new_v4();
    let event = Uuid::new_v4();
    case.case_request(
        &format!("artifacts/{artifact}/storage-references/{reference}"),
        Some(json!({
            "access_event_id":event,"storage_type":"LOCAL_FILE",
            "locator":format!("records/{reference}.txt"),"access_status":access_status,
                "provider":"Archive operator"
        })),
    )
    .await;
    (reference, event)
}

fn uri(case: &Setup, path: &str) -> String {
    format!(
        "/v1/workspaces/{}/situations/{}/{path}",
        case.workspace, case.situation
    )
}

#[tokio::test]
async fn exact_storage_reference_is_scoped_to_the_artifact_and_never_dereferenced() {
    let (case, artifact) = storage_case().await;
    let (reference, _) = add_reference(&case, artifact, "UNVERIFIED").await;
    let item = case
        .case_request(
            &format!("artifacts/{artifact}/storage-references/{reference}"),
            None,
        )
        .await;
    assert_eq!(item["locator"], format!("records/{reference}.txt"));
    assert_eq!(item["access_status"], "UNVERIFIED");
    assert_eq!(item["locator_was_dereferenced"], false);
    let wrong = format!(
        "artifacts/{}/storage-references/{reference}",
        Uuid::new_v4()
    );
    let (status, _) = invoke(
        case.router.clone(),
        request("GET", &uri(&case, &wrong), &case.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn storage_reference_discovery_pages_the_artifacts_declared_locations() {
    let (case, artifact) = storage_case().await;
    let (first, _) = add_reference(&case, artifact, "AVAILABLE").await;
    let (second, _) = add_reference(&case, artifact, "ACCESS_DENIED").await;
    let path = format!("artifacts/{artifact}/storage-references");
    let available = case
        .case_request(&format!("{path}?access_status=AVAILABLE"), None)
        .await;
    assert_eq!(available["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        available["records"][0]["storage_reference_id"],
        json!(first)
    );
    let selected = case
        .case_request(
            &format!("{path}?storage_type=LOCAL_FILE&provider=Archive%20operator"),
            None,
        )
        .await;
    assert_eq!(selected["records"].as_array().unwrap().len(), 2);
    let missing = case
        .case_request(&format!("{path}?storage_type=S3"), None)
        .await;
    assert_eq!(missing["records"], json!([]));
    let page = case.case_request(&format!("{path}?limit=1"), None).await;
    let cursor = page["next_after"].as_str().unwrap();
    let final_page = case
        .case_request(&format!("{path}?limit=1&after={cursor}"), None)
        .await;
    assert!(final_page["next_after"].is_null());
    let mut ids = [first, second];
    ids.sort_unstable();
    assert_eq!(page["records"][0]["storage_reference_id"], json!(ids[0]));
    assert_eq!(
        final_page["records"][0]["storage_reference_id"],
        json!(ids[1])
    );
}

#[tokio::test]
async fn access_updates_record_an_attributed_declaration_without_replacing_location_metadata() {
    let (case, artifact) = storage_case().await;
    let (reference, initial_event) = add_reference(&case, artifact, "AVAILABLE").await;
    let location = format!("artifacts/{artifact}/storage-references/{reference}");
    let prior = case.case_request(&location, None).await;
    let event = Uuid::new_v4();
    let path = uri(&case, &format!("{location}/access-events/{event}"));
    let send = |status| {
        invoke(
            case.router.clone(),
            request(
                "POST",
                &path,
                &case.token,
                Some(json!({
                    "access_status":status,"note":"The archive administrator reported an access change."
                })),
            ),
        )
    };
    let invalid = invoke(
        case.router.clone(),
        request(
            "POST",
            &path,
            &case.token,
            Some(json!({"access_status":"AVAILABLE","note":"archive\0note"})),
        ),
    )
    .await;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST);
    assert_eq!(send("ACCESS_DENIED").await.0, StatusCode::CREATED);
    assert_eq!(send("ACCESS_DENIED").await.0, StatusCode::OK);
    assert_eq!(send("AVAILABLE").await.0, StatusCode::CONFLICT);
    let current = case.case_request(&location, None).await;
    assert_eq!(current["locator"], prior["locator"]);
    assert_eq!(current["access_status"], "ACCESS_DENIED");
    assert_eq!(current["access_status_basis"], "HUMAN_DECLARATION");
    let history = format!("{location}/access-events");
    let latest = case.case_request(&format!("{history}?limit=1"), None).await;
    assert_eq!(latest["records"][0]["access_event_id"], json!(event));
    assert_eq!(latest["records"][0]["recorded_by"], prior["recorded_by"]);
    assert!(
        latest["records"][0]["recorded_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    let cursor = latest["next_before"].as_str().unwrap();
    let next = case
        .case_request(&format!("{history}?limit=1&before={cursor}"), None)
        .await;
    assert_eq!(next["records"][0]["access_event_id"], json!(initial_event));
    assert_eq!(next["records"][0]["access_status"], "AVAILABLE");
    assert!(next["next_before"].is_null());
    let denied = case
        .case_request(&format!("{history}?access_status=ACCESS_DENIED"), None)
        .await;
    assert_eq!(denied["records"], latest["records"]);
    assert!(denied["next_before"].is_null());
    assert_eq!(
        case.case_request(&format!("{history}/{initial_event}"), None)
            .await,
        next["records"][0]
    );
    let (another, _) = add_reference(&case, artifact, "AVAILABLE").await;
    let wrong = uri(
        &case,
        &format!("artifacts/{artifact}/storage-references/{another}/access-events/{initial_event}"),
    );
    let (status, _) = invoke(
        case.router.clone(),
        request("GET", &wrong, &case.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn storage_access_revision_preserves_the_declaration_seen_by_an_earlier_analysis() {
    let (case, artifact) = storage_case().await;
    let (reference, _) = add_reference(&case, artifact, "AVAILABLE").await;
    let before = super::cross_case_freeze(&case, None).await;
    case.case_request(
        &format!(
            "artifacts/{artifact}/storage-references/{reference}/access-events/{}",
            Uuid::new_v4()
        ),
        Some(json!({"access_status":"NOT_FOUND","note":"The registrar reported a move."})),
    )
    .await;
    let after = super::cross_case_freeze(&case, Some(before)).await;
    for (revision, status) in [(before, "AVAILABLE"), (after, "NOT_FOUND")] {
        let packet = super::cross_case_packet(&case, revision).await;
        let refs = packet.frozen_input.artifact_storage_references;
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].storage_reference_id, reference);
        assert_eq!(refs[0].access_status, status);
        assert_eq!(refs[0].access_status_basis, "HUMAN_DECLARATION");
    }
}

#[tokio::test]
async fn a_second_investigator_can_record_their_access_declaration_with_their_own_attribution() {
    let (case, artifact) = storage_case().await;
    let (reference, _) = add_reference(&case, artifact, "AVAILABLE").await;
    let principal = Uuid::new_v4();
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    let writer = authz::provision_token(&admin, principal, case.workspace, true, true, 1)
        .await
        .unwrap();
    let path = format!(
        "artifacts/{artifact}/storage-references/{reference}/access-events/{}",
        Uuid::new_v4()
    );
    let uri = uri(&case, &path);
    let declared = json!({"access_status":"UNVERIFIED"});
    let send = |token| {
        invoke(
            case.router.clone(),
            request("POST", &uri, token, Some(declared.clone())),
        )
    };
    assert_eq!(send(&reader).await.0, StatusCode::FORBIDDEN);
    assert_eq!(send(&writer).await.0, StatusCode::CREATED);
    assert_eq!(send(&case.token).await.0, StatusCode::CONFLICT);
    let event = case.case_request(&path, None).await;
    assert_eq!(event["recorded_by"], json!(principal));
    assert_eq!(event["status_basis"], "HUMAN_DECLARATION");
}
