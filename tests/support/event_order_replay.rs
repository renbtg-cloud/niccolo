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
