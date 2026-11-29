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
    let current = case
        .case_request(&format!("{item}?known_through=2026-11-26"), None)
        .await;
    assert_eq!(current["active"], false);
    assert_eq!(current["withdrawal"]["recorded_by"], current["recorded_by"]);
    assert_eq!(current["withdrawal"]["available_on"], "2026-11-26");
    assert_eq!(current["subject_artifact_id"], json!(derived));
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
    let (status, reply) = correct(&case.token, replacement).await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    assert_eq!(correct(&case.token, replacement).await.0, StatusCode::OK);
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
