use super::{Setup, StatusCode, Uuid, invoke, json, request, setup_with_focus};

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
            "locator":format!("records/{reference}.txt"),"access_status":access_status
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
