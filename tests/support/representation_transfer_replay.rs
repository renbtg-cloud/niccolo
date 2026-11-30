use super::{Setup, StatusCode, Uuid, Value, authz, invoke, json, request, setup_with_focus};
use sqlx::postgres::PgPoolOptions;

const TRANSFERS: &str = "artifacts/representation-transfers";

async fn new_situation(parent: &Setup) -> Setup {
    let case = Setup {
        router: parent.router.clone(),
        workspace: parent.workspace,
        situation: Uuid::new_v4(),
        token: parent.token.clone(),
        service: parent.service.clone(),
    };
    let uri = format!(
        "/v1/workspaces/{}/situations/{}",
        case.workspace, case.situation
    );
    let (status, reply) = invoke(
        case.router.clone(),
        request(
            "POST",
            &uri,
            &case.token,
            Some(json!({"focus":"Compare the received passage."})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    case
}

fn representation_input() -> Value {
    json!({
        "representation_type":"HUMAN_TRANSCRIPTION",
        "producer_type":"USER",
        "producer_label":"The reporter",
        "scope_locator":"Page 1",
        "content":"I saw the truck behind the pharmacy.",
        "completeness_status":"PARTIAL"
    })
}

async fn source_representation(case: &Setup) -> (Uuid, Uuid) {
    let (artifact, representation) = (Uuid::new_v4(), Uuid::new_v4());
    case.case_request(
        &format!("artifacts/{artifact}"),
        Some(json!({
            "artifact_type":"DOCUMENT","label":"Witness account"
        })),
    )
    .await;
    case.case_request(
        &format!("artifacts/{artifact}/representations/{representation}"),
        Some(representation_input()),
    )
    .await;
    (artifact, representation)
}

fn handoff_input(source: &Setup, representation: Uuid) -> Value {
    json!({
        "source_situation_id":source.situation,
        "source_representation_id":representation,
        "note":"The investigator requested the recorded passage."
    })
}

fn uri(case: &Setup, path: &str) -> String {
    format!(
        "/v1/workspaces/{}/situations/{}/{path}",
        case.workspace, case.situation
    )
}

#[tokio::test]
async fn outgoing_handoffs_keep_reused_transfer_ids_on_distinct_pages() {
    let source = setup_with_focus("Which Situations received the witness account?").await;
    let (_, representation) = source_representation(&source).await;
    let first = new_situation(&source).await;
    let second = new_situation(&source).await;
    let transfer = Uuid::new_v4();
    for target in [&first, &second] {
        target
            .case_request(
                &format!("{TRANSFERS}/{transfer}"),
                Some(handoff_input(&source, representation)),
            )
            .await;
    }
    let page = source
        .case_request(&format!("{TRANSFERS}?direction=outgoing&limit=1"), None)
        .await;
    let cursor = page["next_after"].as_str().unwrap();
    let next = source
        .case_request(
            &format!("{TRANSFERS}?direction=outgoing&limit=1&after={cursor}"),
            None,
        )
        .await;
    let mut ids = [
        page["records"][0]["target_situation_id"].clone(),
        next["records"][0]["target_situation_id"].clone(),
    ];
    ids.sort_by(|left, right| left.as_str().cmp(&right.as_str()));
    let mut expected = [first.situation, second.situation];
    expected.sort_unstable();
    assert_eq!(json!(ids), json!(expected));
    assert_eq!(page["records"][0]["transfer_id"], json!(transfer));
    assert_eq!(next["records"][0]["transfer_id"], json!(transfer));
    assert_eq!(next["next_after"], Value::Null);
}

#[tokio::test]
async fn handoff_discovery_requires_a_visible_situation_and_workspace_membership() {
    let source = setup_with_focus("Which witness account was handed off?").await;
    let (_, representation) = source_representation(&source).await;
    let target = new_situation(&source).await;
    target
        .case_request(
            &format!("{TRANSFERS}/{}", Uuid::new_v4()),
            Some(handoff_input(&source, representation)),
        )
        .await;
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), source.workspace, true, false, 1)
        .await
        .unwrap();
    let other = setup_with_focus("A separate workspace.").await;
    for (token, expected) in [
        (&reader, StatusCode::OK),
        (&other.token, StatusCode::FORBIDDEN),
    ] {
        let (status, _) = invoke(
            target.router.clone(),
            request("GET", &uri(&target, TRANSFERS), token, None),
        )
        .await;
        assert_eq!(status, expected);
    }
    let missing = format!(
        "/v1/workspaces/{}/situations/{}/{TRANSFERS}",
        source.workspace,
        Uuid::new_v4()
    );
    let (status, _) = invoke(
        target.router.clone(),
        request("GET", &missing, &reader, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn exact_transfer_history_preserves_each_situation_in_the_handoff_chain() {
    let source = setup_with_focus("Trace the supplied witness passage.").await;
    let (artifact, representation) = source_representation(&source).await;
    let intermediate = new_situation(&source).await;
    let target = new_situation(&source).await;
    let first_transfer = Uuid::new_v4();
    let second_transfer = Uuid::new_v4();
    for (from, to, id) in [
        (&source, &intermediate, first_transfer),
        (&intermediate, &target, second_transfer),
    ] {
        to.case_request(
            &format!("{TRANSFERS}/{id}"),
            Some(handoff_input(from, representation)),
        )
        .await;
    }
    let path = format!("artifacts/{artifact}/representations/{representation}/transfer-history");
    let original = source.case_request(&path, None).await;
    assert_eq!(original["received_via"], json!([]));
    let received = target.case_request(&path, None).await;
    let chain = received["received_via"].as_array().unwrap();
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0]["transfer_id"], json!(second_transfer));
    assert_eq!(chain[1]["transfer_id"], json!(first_transfer));
    assert_eq!(chain[1]["source_situation_id"], json!(source.situation));
    assert_eq!(received["truncated"], false);
    let catalog = target
        .case_request(&format!("artifacts/{artifact}/representations"), None)
        .await;
    let loc = format!("artifacts/{artifact}/representations");
    assert_eq!(
        target
            .case_request(&format!("{loc}?origin=received"), None)
            .await,
        catalog
    );
    assert_eq!(
        target
            .case_request(&format!("{loc}?origin=local"), None)
            .await["records"],
        json!([])
    );
    assert_eq!(
        source
            .case_request(&format!("{loc}?origin=local"), None)
            .await["records"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        catalog["records"][0]["transfer_origin"]["transfer_id"],
        json!(second_transfer)
    );
    assert_eq!(
        catalog["records"][0]["transfer_origin"]["source_situation_id"],
        json!(intermediate.situation)
    );
}

#[tokio::test]
async fn direct_recording_and_handoff_have_one_winner_for_the_same_representation_id() {
    let source = setup_with_focus("Preserve the first record of a received witness passage.").await;
    let (artifact, representation) = source_representation(&source).await;
    let target = new_situation(&source).await;
    target
        .case_request(
            &format!("artifacts/{artifact}"),
            Some(json!({
                "artifact_type":"DOCUMENT","label":"Witness account"
            })),
        )
        .await;
    let mut manual = representation_input();
    manual["content"] = json!("An independent transcript with a different phrasing.");
    let view = format!("artifacts/{artifact}/representations/{representation}");
    let manual_request = request("POST", &uri(&target, &view), &target.token, Some(manual));
    let transfer = Uuid::new_v4();
    let transfer_path = format!("{TRANSFERS}/{transfer}");
    let transfer_request = request(
        "POST",
        &uri(&target, &transfer_path),
        &target.token,
        Some(handoff_input(&source, representation)),
    );
    let (direct, copied) = tokio::join!(
        invoke(target.router.clone(), manual_request),
        invoke(target.router.clone(), transfer_request),
    );
    assert!(
        matches!(
            (direct.0, copied.0),
            (StatusCode::CREATED, StatusCode::CONFLICT)
                | (StatusCode::CONFLICT, StatusCode::CREATED)
        ),
        "{direct:?} {copied:?}"
    );
    let history = target
        .case_request(&format!("{view}/transfer-history"), None)
        .await;
    assert_eq!(
        history["received_via"].as_array().unwrap().len(),
        usize::from(copied.0 == StatusCode::CREATED)
    );
}

#[tokio::test]
async fn exact_representation_returns_the_supplied_content_only_under_its_artifact() {
    let case = setup_with_focus("Inspect the transcript of the exact account.").await;
    let (artifact, representation) = source_representation(&case).await;
    let path = format!("artifacts/{artifact}/representations/{representation}");
    let item = case.case_request(&path, None).await;
    assert_eq!(item["content"], representation_input()["content"]);
    assert_eq!(
        item["producer_label"],
        representation_input()["producer_label"]
    );
    assert_eq!(item["artifact_was_parsed"], false);
    let catalog = case
        .case_request(&format!("artifacts/{artifact}/representations"), None)
        .await;
    assert_eq!(catalog["records"].as_array().unwrap().len(), 1);
    let summary = &catalog["records"][0];
    assert_eq!(summary["representation_id"], json!(representation));
    assert_eq!(summary["scope_locator"], item["scope_locator"]);
    assert!(summary.get("content").is_none());
    let bad = format!(
        "artifacts/{}/representations/{representation}",
        Uuid::new_v4()
    );
    let (status, _) = invoke(
        case.router.clone(),
        request("GET", &uri(&case, &bad), &case.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn representation_discovery_filters_by_declared_producer_and_kind() {
    let case = setup_with_focus("Find a human transcript of the account.").await;
    let (artifact, first) = source_representation(&case).await;
    let second = Uuid::new_v4();
    let mut different = representation_input();
    different["representation_type"] = json!("HUMAN_DESCRIPTION");
    different["producer_type"] = json!("THIRD_PARTY_HUMAN");
    different["completeness_status"] = json!("UNKNOWN");
    let catalog = format!("artifacts/{artifact}/representations");
    case.case_request(&format!("{catalog}/{second}"), Some(different))
        .await;
    let first_page = case
        .case_request(
            &format!("{catalog}?representation_type=HUMAN_TRANSCRIPTION"),
            None,
        )
        .await;
    assert_eq!(first_page["records"].as_array().unwrap().len(), 1);
    assert_eq!(first_page["records"][0]["representation_id"], json!(first));
    let other = case
        .case_request(&format!("{catalog}?producer_type=THIRD_PARTY_HUMAN"), None)
        .await;
    assert_eq!(other["records"].as_array().unwrap().len(), 1);
    assert_eq!(other["records"][0]["representation_id"], json!(second));
    let partial = case
        .case_request(&format!("{catalog}?completeness_status=PARTIAL"), None)
        .await;
    assert_eq!(partial["records"], first_page["records"]);
}

#[tokio::test]
async fn representation_pages_can_be_traversed_without_listing_another_artifact() {
    let case = setup_with_focus("Find pages of one document.").await;
    let (artifact, first) = source_representation(&case).await;
    let (_, foreign) = source_representation(&case).await;
    let second = Uuid::new_v4();
    let catalog = format!("artifacts/{artifact}/representations");
    case.case_request(&format!("{catalog}/{second}"), Some(representation_input()))
        .await;
    let left = case.case_request(&format!("{catalog}?limit=1"), None).await;
    let cursor = left["next_after"].as_str().unwrap();
    assert_eq!(left["records"][0]["representation_id"], cursor);
    let right = case
        .case_request(&format!("{catalog}?limit=1&after={cursor}"), None)
        .await;
    assert!(right["next_after"].is_null());
    let mut expected = [first, second];
    expected.sort_unstable();
    assert_eq!(left["records"][0]["representation_id"], json!(expected[0]));
    assert_eq!(right["records"][0]["representation_id"], json!(expected[1]));
    assert_ne!(right["records"][0]["representation_id"], json!(foreign));
}
