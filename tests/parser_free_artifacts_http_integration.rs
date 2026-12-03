#![cfg(feature = "pg-integration")]
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use niccolo_evidence::{analysis_structure::AnalysisScope, api, authz, reasoning_packet};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

struct Setup {
    router: Router,
    workspace: Uuid,
    situation: Uuid,
    token: String,
    service: PgPool,
}

async fn setup() -> Setup {
    setup_with_focus("Compare explicitly supplied descriptions").await
}

async fn setup_with_focus(focus: &str) -> Setup {
    let admin = PgPoolOptions::new()
        .max_connections(4)
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let service = PgPoolOptions::new()
        .max_connections(8)
        .connect(&std::env::var("NICCOLO_PG_SERVICE_URL").unwrap())
        .await
        .unwrap();
    let workspace = Uuid::new_v4();
    let situation = Uuid::new_v4();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO niccolo.workspaces(workspace_id,label) VALUES($1,'artifact-http')")
        .bind(workspace)
        .execute(&admin)
        .await
        .unwrap();
    let token = authz::provision_token(&admin, principal, workspace, true, true, 1)
        .await
        .unwrap();
    let router = api::router(service.clone());
    let (status, _) = invoke(
        router.clone(),
        request(
            "POST",
            &format!("/v1/workspaces/{workspace}/situations/{situation}"),
            &token,
            Some(json!({"focus": focus})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    Setup {
        router,
        workspace,
        situation,
        token,
        service,
    }
}

fn request(method: &str, uri: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let bytes = body.map_or_else(Vec::new, |value| serde_json::to_vec(&value).unwrap());
    if !bytes.is_empty() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder.body(Body::from(bytes)).unwrap()
}

async fn invoke(router: Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, value)
}

#[tokio::test]
async fn synthesis_publishes_exact_artifact_passages_and_reuses_an_existing_gap() {
    use niccolo_evidence::model_adapter::{
        ModelFuture, ModelRequest, ModelResponse, ReasoningModel,
    };
    use std::sync::Arc;

    const EXCERPT: &str = "Ruth: Withhold my recommendation\nuntil the completion record arrives.";
    const QUOTE: &str = "Withhold my recommendation\nuntil the completion record arrives.";
    const SINGLE_LINE: &str = "Withhold my recommendation until the completion record arrives.";
    const UNMATCHED: &str = "The audit endorses renewal.";
    const GAP: &str = "Obtain the full email.";
    struct PassageModel(Option<&'static str>, &'static str);
    impl ReasoningModel for PassageModel {
        fn provider(&self) -> &str {
            "fixture"
        }
        fn model(&self) -> &str {
            "exact-passages"
        }
        fn invoke<'a>(&'a self, request: &'a ModelRequest) -> ModelFuture<'a> {
            Box::pin(async move {
                let source = &request.input["reasoning_packet"]["frozen_input"]["artifact_representations"]
                    [0];
                let source_target =
                    json!({"representation_id":source["representation_id"],"citation_index":null});
                let value = match request.purpose.as_str() {
                    "ASSESS_CONTEXT" | "CHECK_ASSUMPTIONS" | "CHECK_ALTERNATIVES" => {
                        json!({"niccolo_update":{"evidence_gaps":[{"gap_id":"gap_1","description":GAP,"source_target":source_target}]}})
                    }
                    "SYNTHESIZE" => {
                        assert_eq!(
                            request.input["representation_refs"]["source_1"],
                            source["representation_id"]
                        );
                        let mut artifact = json!({
                            "answer_text":"Ruth withholds her recommendation pending a completion record.",
                            "coverage_note":"An excerpt of the email.",
                            "claims":[{"claim_id":"claim_1","ordinal":1,"kind":"OBSERVATION","text":"In the email, Ruth withholds her recommendation pending a completion record."}],
                            "evidence_gaps":[{"gap_id":"gap_1","claim_id":"claim_1","description":"The rest of the original message would clarify the context.","source_target":source_target}]
                        });
                        if let Some(quote) = self.0 {
                            artifact["representation_links"] = json!([{
                                "claim_id":"claim_1","representation_id":self.1,
                                "excerpt":quote,"relation":"SUPPORTS_AS_USED"
                            }]);
                        }
                        json!({"niccolo_artifact":artifact})
                    }
                    "CHALLENGE_SYNTHESIS" => json!({"niccolo_challenge":{"challenges":[]}}),
                    _ => json!({"status":"ok"}),
                };
                Ok(ModelResponse {
                    value,
                    prompt_tokens: Some(30),
                    completion_tokens: Some(10),
                    effective_provider: None,
                    effective_model: None,
                    fallback_used: false,
                })
            })
        }
    }

    let case = setup().await;
    let artifact = Uuid::new_v4();
    let representation = Uuid::new_v4();
    let path = format!("artifacts/{artifact}");
    case.case_request(
        &path,
        Some(json!({"artifact_type":"EMAIL","label":"Ruth's email"})),
    )
    .await;
    case.case_request(
        &format!("{path}/representations/{representation}"),
        Some(json!({
            "representation_type":"HUMAN_TRANSCRIPTION",
            "producer_type":"USER",
            "scope_locator":"Supplied paragraph",
            "completeness_status":"PARTIAL",
            "content":EXCERPT
        })),
    )
    .await;
    let base = format!(
        "/v1/workspaces/{}/situations/{}",
        case.workspace, case.situation
    );
    for (quote, reference, expected) in [
        (Some(QUOTE), "source_1", StatusCode::OK),
        (Some(SINGLE_LINE), "source_1", StatusCode::OK),
        (Some(UNMATCHED), "source_1", StatusCode::OK),
        (Some(QUOTE), "source_99", StatusCode::INTERNAL_SERVER_ERROR),
        (None, "source_1", StatusCode::INTERNAL_SERVER_ERROR),
    ] {
        let router = api::router_with_model(
            case.service.clone(),
            Arc::new(PassageModel(quote, reference)),
        );
        let (analysis, operation) = (Uuid::new_v4(), Uuid::new_v4());
        let (status, reply) = invoke(router.clone(), request("POST", &format!("{base}/bff/intents/{operation}/sync"), &case.token, Some(json!({
            "analysis_id":analysis, "intent":"UNDERSTAND", "goal":"What does the supplied email say?",
            "step_budget":32, "context":{}
        })))).await;
        assert_eq!(status, expected, "{reply}");
        if expected == StatusCode::OK {
            let (status, view) = invoke(
                router.clone(),
                request(
                    "GET",
                    &format!("{base}/analysis-snapshots/{analysis}/bff/epistemic"),
                    &case.token,
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{view}");
            let (status, output) = invoke(
                router,
                request(
                    "GET",
                    &format!("{base}/analysis-snapshots/{analysis}/output"),
                    &case.token,
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{output}");
            let claim = &view["claims"][0];
            if quote == Some(UNMATCHED) {
                assert!(claim.get("representation_provenance").is_none());
                let pending = &claim["pending_representation_provenance"][0];
                assert_eq!(pending["pending_reason"], "NO_MATCH");
                assert_eq!(pending["excerpt"], UNMATCHED);
                assert!(pending.get("start_byte").is_none());
                assert!(pending.get("end_byte").is_none());
                assert_eq!(output["pending_representation_passage_count"], 1);
            } else {
                assert!(claim.get("pending_representation_provenance").is_none());
                let passage = &claim["representation_provenance"][0];
                assert_eq!(passage["artifact_id"], json!(artifact));
                assert_eq!(passage["representation_id"], json!(representation));
                assert_eq!(passage["source_label"], "Ruth's email");
                assert_eq!(passage["excerpt"], QUOTE);
                let (start, end) = (
                    passage["start_byte"].as_u64().unwrap(),
                    passage["end_byte"].as_u64().unwrap(),
                );
                assert_eq!(&EXCERPT[start as usize..end as usize], QUOTE);
                assert_eq!(output["pending_representation_passage_count"], 0);
            }
            let gaps = view["unlinked_evidence_gaps"].as_array().unwrap();
            assert_eq!(gaps.len(), 1, "{view}");
            assert_eq!(gaps[0]["description"], GAP);
            assert_eq!(
                gaps[0]["source_target"]["representation_id"],
                json!(representation)
            );
            assert!(
                view["claims"][0]["evidence_gaps"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        } else {
            let (status, view) = invoke(
                router,
                request(
                    "GET",
                    &format!("{base}/analysis-snapshots/{analysis}/output"),
                    &case.token,
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{view}");
        }
    }
}

impl Setup {
    async fn case_request(&self, path: &str, body: Option<Value>) -> Value {
        let (method, expected) = if body.is_some() {
            ("POST", StatusCode::CREATED)
        } else {
            ("GET", StatusCode::OK)
        };
        let uri = format!(
            "/v1/workspaces/{}/situations/{}/{}",
            self.workspace, self.situation, path
        );
        let (status, result) = invoke(
            self.router.clone(),
            request(method, &uri, &self.token, body),
        )
        .await;
        assert_eq!(status, expected, "{method} {path}: {result}");
        result
    }

    async fn case_node(&self, kind: &str, text: &str, rationale: &str) -> Uuid {
        let object = Uuid::new_v4();
        self.case_request(
            &format!("epistemic/objects/{object}"),
            Some(json!({"kind":kind, "text":text, "rationale":rationale})),
        )
        .await;
        object
    }

    async fn case_source(&self, object: Uuid, label: &str, speaker: &str, excerpt: &str) -> Uuid {
        self.case_representation(
            object,
            "TRANSCRIPT_FILE",
            label,
            speaker,
            "HUMAN_TRANSCRIPTION",
            excerpt,
        )
        .await
    }

    async fn case_representation(
        &self,
        object: Uuid,
        artifact_type: &str,
        label: &str,
        scope: &str,
        representation_type: &str,
        excerpt: &str,
    ) -> Uuid {
        let artifact = Uuid::new_v4();
        self.case_request(
            &format!("artifacts/{artifact}"),
            Some(json!({"artifact_type":artifact_type, "label":label})),
        )
        .await;
        let representation = Uuid::new_v4();
        self.case_request(
            &format!("artifacts/{artifact}/representations/{representation}"),
            Some(json!({
                "representation_type":representation_type, "producer_type":"USER",
                "producer_label":"Owen Pike", "production_method":"Manually supplied excerpt",
                "scope_locator":scope, "content":excerpt, "completeness_status":"PARTIAL",
                "epistemic_qualification":"Attributed description", "limitations":"Excerpt only"
            })),
        )
        .await;
        self.case_request(
            &format!("epistemic/objects/{object}/artifact-provenance/{representation}"),
            Some(json!({"rationale":"This excerpt contains the attributed statement."})),
        )
        .await;
        representation
    }

    async fn case_argument(&self, conclusion: Uuid, rationale: &str) -> Uuid {
        let argument = Uuid::new_v4();
        self.case_request(
            &format!("epistemic/arguments/{argument}"),
            Some(json!({"conclusion_object_id":conclusion, "mode":"INDUCTIVE", "rationale":rationale})),
        )
        .await;
        argument
    }

    async fn case_ground(&self, argument: Uuid, premises: &[Uuid], rationale: &str) -> Uuid {
        let grounding = Uuid::new_v4();
        let members: Vec<_> = premises
            .iter()
            .map(|object| {
                json!({
                    "member_id":Uuid::new_v4(), "role":"PREMISE", "ground_object_id":object,
                    "evidence_id":null, "rationale":rationale
                })
            })
            .collect();
        self.case_request(
            &format!("epistemic/arguments/{argument}/grounding/{grounding}"),
            Some(json!({"effect":"SUPPORTS", "adequacy":"PARTIAL", "rationale":rationale, "members":members})),
        )
        .await;
        grounding
    }
}

fn case_row<'a>(snapshot: &'a Value, collection: &str, key: &str, id: Uuid) -> &'a Value {
    let id = json!(id);
    snapshot[collection]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row[key] == id)
        .unwrap_or_else(|| panic!("missing {collection} row with {key}={id}"))
}

#[tokio::test]
async fn alder_bend_distinguishes_prominence_from_driver_identification() {
    let case =
        setup_with_focus("Why did Alder Bend collect more reports about the Vale truck?").await;
    let vale = case
        .case_node(
            "FINDING",
            "The Vale truck passed the college at 21:10.",
            "Physical passage only.",
        )
        .await;
    let driver = case
        .case_node(
            "HYPOTHESIS",
            "Frank Vale was driving the Vale truck.",
            "Investigator-authored driver hypothesis.",
        )
        .await;
    let vale_argument = case
        .case_argument(vale, "Assess the passage of the Vale truck.")
        .await;
    let driver_argument = case
        .case_argument(driver, "Assess the driver's identity.")
        .await;

    let mae = case
        .case_node(
            "PROPOSITION",
            "Mae reported seeing the Vale logo at 21:10.",
            "Separately collected observation of the truck.",
        )
        .await;
    let jules = case
        .case_node(
            "PROPOSITION",
            "Jules reported seeing the Vale logo at 21:10.",
            "Separately collected observation of the truck.",
        )
        .await;
    let mae_source = case
        .case_source(
            mae,
            "Mae interview",
            "Mae Dorsey",
            "I saw the logo. I guessed Frank because it is his company.",
        )
        .await;
    let jules_source = case
        .case_source(
            jules,
            "Jules interview",
            "Jules Navarro",
            "The sign said Vale. The first person I thought of was Frank.",
        )
        .await;
    assert_ne!(mae_source, jules_source);
    let mae_route = case
        .case_ground(vale_argument, &[mae], "Mae reported the logo.")
        .await;
    let jules_route = case
        .case_ground(vale_argument, &[jules], "Jules reported the logo.")
        .await;

    let prominence = case
        .case_node(
            "PROPOSITION",
            "Mae and Jules know Frank as the owner of Vale Salvage.",
            "Scope: these two people when initially interviewed.",
        )
        .await;
    for (speaker, source) in [("Mae", mae_source), ("Jules", jules_source)] {
        let inference = case
            .case_node(
                "PROPOSITION",
                &format!("{speaker} guessed Frank was driving."),
                "Attributed inference from the familiar owner, without seeing the driver.",
            )
            .await;
        case.case_request(
            &format!("epistemic/objects/{inference}/artifact-provenance/{source}"),
            Some(
                json!({"rationale":"The same excerpt separately records the speaker's inference."}),
            ),
        )
        .await;
        case.case_request(&format!("epistemic/relations/{}", Uuid::new_v4()), Some(json!({
            "family":"CONTEXTUAL", "kind":"RELEVANT_TO", "left_object_id":prominence,
            "right_object_id":inference, "rationale":"Shared association explains the inference, not visual identification."
        }))).await;
    }

    let leon = case
        .case_node(
            "PROPOSITION",
            "Leon claimed he saw Frank at the wheel.",
            "Initially presented as an identification.",
        )
        .await;
    let leon_source = case
        .case_source(
            leon,
            "Leon initial interview",
            "Leon Pratt",
            "I saw Frank Vale at the wheel.",
        )
        .await;
    let leon_route = case
        .case_ground(
            driver_argument,
            &[leon],
            "Only claimed visual identification.",
        )
        .await;
    let request_scope = case
        .case_node(
            "PROPOSITION",
            "Owen's first appeal requested reports about the Vale truck.",
            "Scope of the initial collection.",
        )
        .await;
    let appeal_source = case.case_source(request_scope, "Initial police appeal", "Text of the appeal",
        "Anyone who saw a Vale Salvage tow truck near the college should contact the investigator.").await;
    let before = case.case_request("epistemic/workbench", None).await;
    let initial_driver = case_row(
        &before,
        "reasoning_diagnostics",
        "conclusion_object_id",
        driver,
    );
    assert_eq!(initial_driver["routes"].as_array().unwrap().len(), 1);
    assert_eq!(
        initial_driver["routes"][0]["grounding_set_id"],
        json!(leon_route)
    );
    assert!(
        before["reassessment_impacts"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let correction = case
        .case_node(
            "PROPOSITION",
            "Leon now says he did not see the cab.",
            "Withdraws the identification in his own earlier statement.",
        )
        .await;
    let correction_source = case
        .case_source(
            correction,
            "Leon follow-up",
            "Leon Pratt",
            "I never saw the cab. The table went quiet when I mentioned Frank.",
        )
        .await;
    let reward = case
        .case_node(
            "PROPOSITION",
            "Leon says people at the cafe stopped to listen when he named Frank.",
            "An attributed report about the audience's reaction.",
        )
        .await;
    case.case_request(
        &format!("epistemic/objects/{reward}/artifact-provenance/{correction_source}"),
        Some(
            json!({"rationale":"Leon describes the audience reaction in the follow-up interview."}),
        ),
    )
    .await;
    let motive = case.case_node("HYPOTHESIS", "Leon may have overstated his account to attract attention.",
        "Investigator-authored possible explanation; audience reaction does not establish motive.").await;
    let motive_argument = case
        .case_argument(motive, "Assess the possible incentive.")
        .await;
    case.case_ground(
        motive_argument,
        &[reward],
        "The claimed social reaction is suggestive only.",
    )
    .await;
    let retraction = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/relations/{retraction}"),
        Some(json!({
            "family":"GENEALOGY", "kind":"RETRACTS", "left_object_id":correction,
            "right_object_id":leon, "rationale":"Leon retracts the purported identification."
        })),
    )
    .await;

    let pine = case
        .case_node(
            "FINDING",
            "A Pine Towing truck passed the college at 21:13.",
            "Physical passage only.",
        )
        .await;
    let mara = case
        .case_node(
            "PROPOSITION",
            "Mara reported seeing the Pine logo at 21:13.",
            "Collected after Owen broadened the appeal.",
        )
        .await;
    let mara_source = case
        .case_source(
            mara,
            "Mara interview after broadened appeal",
            "Mara Ellis",
            "I saw Pine Towing at 21:13. I thought the police only wanted the Vale truck.",
        )
        .await;
    let pine_argument = case
        .case_argument(pine, "Assess the passage of the Pine truck.")
        .await;
    let pine_route = case
        .case_ground(pine_argument, &[mara], "Mara reported the Pine logo.")
        .await;
    let camera = case.case_node("PROPOSITION", "Owen reports that the college camera shows Vale at 21:10 and Pine at 21:13, without a view of either cab.",
        "The investigator supplied a description of the external record.").await;
    let camera_source = case
        .case_representation(
            camera,
            "VIDEO",
            "College exterior camera",
            "Tuesday 21:10–21:13",
            "HUMAN_DESCRIPTION",
            "Vale at 21:10 and Pine at 21:13. The framing does not show either cab.",
        )
        .await;
    let vale_camera_route = case
        .case_ground(
            vale_argument,
            &[camera],
            "Description supports Vale's passage.",
        )
        .await;
    let pine_camera_route = case
        .case_ground(
            pine_argument,
            &[camera],
            "Description supports Pine's passage.",
        )
        .await;
    let selection = case
        .case_node(
            "HYPOTHESIS",
            "The initial appeal contributed to reports concentrating on Vale.",
            "Attributable explanation of the collection gap.",
        )
        .await;
    let selection_argument = case
        .case_argument(selection, "Assess the effect of the initial appeal.")
        .await;
    let selection_route = case
        .case_ground(
            selection_argument,
            &[request_scope, mara],
            "Scope of request and Mara's attributed reason for waiting.",
        )
        .await;

    let after = case.case_request("epistemic/workbench", None).await;
    let impacts = after["reassessment_impacts"].as_array().unwrap();
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0]["trigger_relation_id"], json!(retraction));
    assert_eq!(impacts[0]["grounding_set_id"], json!(leon_route));
    assert_eq!(impacts[0]["conclusion_object_id"], json!(driver));
    assert_eq!(impacts[0]["prior_object_id"], json!(leon));
    assert_eq!(impacts[0]["revision_object_id"], json!(correction));
    let revised_driver = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        driver,
    );
    let route = case_row(revised_driver, "routes", "grounding_set_id", leon_route);
    assert_eq!(route["reassessment"]["unreviewed"], 1);
    for conclusion in [vale, pine] {
        let passage = case_row(
            &after,
            "reasoning_diagnostics",
            "conclusion_object_id",
            conclusion,
        );
        assert_eq!(passage["has_supporting_routes"], true);
        for route in passage["routes"].as_array().unwrap() {
            assert_eq!(route["reassessment"]["impacted"], 0);
        }
    }
    for (object, source) in [
        (mae, mae_source),
        (jules, jules_source),
        (leon, leon_source),
        (correction, correction_source),
        (mara, mara_source),
        (request_scope, appeal_source),
        (camera, camera_source),
    ] {
        let link = case_row(&after, "artifact_provenance", "object_id", object);
        assert_eq!(link["representation_id"], json!(source));
    }
    for (route, premise) in [
        (mae_route, mae),
        (jules_route, jules),
        (pine_route, mara),
        (vale_camera_route, camera),
        (pine_camera_route, camera),
    ] {
        let stored = case_row(&after, "grounding_sets", "grounding_set_id", route);
        assert_eq!(stored["members"][0]["ground_object_id"], json!(premise));
    }
    let stored = case_row(
        &after,
        "grounding_sets",
        "grounding_set_id",
        selection_route,
    );
    let members = stored["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    for premise in [request_scope, mara] {
        assert!(
            members
                .iter()
                .any(|member| member["ground_object_id"] == json!(premise))
        );
    }
    assert_eq!(
        case_row(&after, "nodes", "object_id", selection)["kind"],
        "HYPOTHESIS"
    );
    assert_eq!(
        case_row(&after, "nodes", "object_id", motive)["kind"],
        "HYPOTHESIS"
    );
    assert!(
        !before["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["object_id"] == json!(pine))
    );
}

#[tokio::test]
async fn alder_bend_queries_recognizability_by_audience_and_two_dates() {
    let mut case = setup_with_focus("What could each audience recognize, and when?").await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        let restricted = PgPoolOptions::new()
            .max_connections(4)
            .connect(&url)
            .await
            .unwrap();
        case.router = api::router(restricted);
    }

    let [frank, residents, students] = std::array::from_fn(|_| Uuid::new_v4());
    for (id, label) in [
        (frank, "Frank Vale"),
        (residents, "Long-time residents of Alder Bend"),
        (students, "Night students at the community college"),
    ] {
        let uri = format!("/v1/workspaces/{}/actors/{id}", case.workspace);
        let (status, body) = invoke(
            case.router.clone(),
            request(
                "POST",
                &uri,
                &case.token,
                Some(json!({"display_label":label})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    let neighborhood = case
        .case_node(
            "PROPOSITION",
            "Mae and Theo report recognizing Frank by face.",
            "Their reports explicitly refer to before the disappearance.",
        )
        .await;
    let neighborhood_source = case
        .case_source(
            neighborhood,
            "Neighborhood interviews",
            "Mae and Theo",
            "Before Daniel went missing, each of us knew Frank by sight.",
        )
        .await;
    let roll_call = case
        .case_node(
            "PROPOSITION",
            "Jules reports knowing Frank's name before the disappearance.",
            "Jules did not identify a face in this interview.",
        )
        .await;
    let name_source = case
        .case_source(
            roll_call,
            "Jules interview",
            "Jules Navarro",
            "I already knew the name Frank Vale.",
        )
        .await;
    let photo = case
        .case_node("PROPOSITION", "Mara reports seeing Frank's labeled photo after the disappearance.",
            "This describes the person and picture she recalls encountering, without a recognition claim.")
        .await;
    let photo_source = case
        .case_source(photo, "Mara interview on newspaper coverage", "Mara Ellis",
            "I opened the story on the 19th. The caption identified Frank. I saw the picture before my interview.")
        .await;

    let create = [
        json!({
            "subject_actor_id":frank, "audience_actor_id":residents,
            "cue":"FACE", "observation":"RECOGNITION_REPORTED", "audience_scope":"Mae and Theo only",
            "effective_from":"2026-11-15", "effective_through":"2026-11-17", "available_on":"2026-11-18",
            "claim_object_id":neighborhood, "representation_id":neighborhood_source
        }),
        json!({
            "subject_actor_id":frank, "audience_actor_id":students,
            "cue":"NAME", "observation":"RECOGNITION_REPORTED", "audience_scope":"Jules only",
            "effective_from":"2026-11-16", "effective_through":"2026-11-17", "available_on":"2026-11-18",
            "claim_object_id":roll_call, "representation_id":name_source
        }),
        json!({
            "subject_actor_id":frank, "audience_actor_id":students,
            "cue":"FACE", "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara only",
            "effective_from":"2026-11-19", "effective_through":"2026-11-19", "available_on":"2026-11-20",
            "claim_object_id":photo, "representation_id":photo_source
        }),
    ];
    let ids: [Uuid; 3] = std::array::from_fn(|_| Uuid::new_v4());
    for (id, input) in ids.into_iter().zip(&create) {
        case.case_request(
            &format!("epistemic/public-prominence/{id}"),
            Some(input.clone()),
        )
        .await;
    }

    let lookup = |audience, cue, on, known_through| {
        format!(
            "epistemic/public-prominence?subject_actor_id={frank}&audience_actor_id={audience}&cue={cue}&on={on}&known_through={known_through}"
        )
    };
    for (audience, cue, on, as_of, expected) in [
        (residents, "FACE", "2026-11-17", "2026-11-17", None),
        (residents, "FACE", "2026-11-17", "2026-11-18", Some(0)),
        (students, "NAME", "2026-11-17", "2026-11-18", Some(1)),
        (students, "FACE", "2026-11-17", "2026-11-20", None),
        (students, "FACE", "2026-11-19", "2026-11-19", None),
        (students, "FACE", "2026-11-19", "2026-11-20", Some(2)),
        (residents, "FACE", "2026-11-19", "2026-11-20", None),
    ] {
        let result = case
            .case_request(&lookup(audience, cue, on, as_of), None)
            .await;
        assert_eq!(result["query"]["on"], on);
        assert_eq!(result["query"]["known_through"], as_of);
        assert_eq!(result["truncated"], false);
        let reports = result["records"].as_array().unwrap();
        match expected {
            Some(i) => {
                assert_eq!(result["coverage"], "RECORDED_REPORTS");
                assert_eq!(reports.len(), 1);
                assert_eq!(reports[0]["record_id"], json!(ids[i]));
                for (key, value) in create[i].as_object().unwrap() {
                    assert_eq!(&reports[0][key], value, "returned field {key}");
                }
            }
            None => {
                assert_eq!(result["coverage"], "NO_RECORDED_REPORTS");
                assert!(reports.is_empty());
            }
        }
    }

    let base = format!(
        "/v1/workspaces/{}/situations/{}/",
        case.workspace, case.situation
    );
    let catalog = "epistemic/public-prominence/records";
    let mut expected: Vec<_> = ids[..2].to_vec();
    expected.sort_unstable();
    let page = case
        .case_request(&format!("{catalog}?known_through=2026-11-18&limit=1"), None)
        .await;
    assert_eq!(page["records"][0]["record_id"], json!(expected[0]));
    assert_eq!(page["next_after"], json!(expected[0]));
    let after = expected[0];
    let page = case
        .case_request(
            &format!("{catalog}?known_through=2026-11-18&limit=1&after={after}"),
            None,
        )
        .await;
    assert_eq!(page["records"][0]["record_id"], json!(expected[1]));
    assert_eq!(page["next_after"], Value::Null);
    let author = page["records"][0]["recorded_by"].as_str().unwrap();
    let one_claim = case.case_request(&format!("{catalog}?known_through=2026-11-20&on=2026-11-17&subject_actor_id={frank}&audience_actor_id={students}&cue=NAME&observation=RECOGNITION_REPORTED&claim_object_id={roll_call}&representation_id={name_source}&recorded_by={author}"), None).await;
    assert_eq!(one_claim["records"].as_array().unwrap().len(), 1);
    assert_eq!(one_claim["records"][0]["record_id"], json!(ids[1]));
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "GET",
            &format!("{base}{catalog}?known_through=2026-11-20&claim_object_id={roll_call}"),
            &case.token,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let mut foreign_basis = create[0].clone();
    foreign_basis["representation_id"] = json!(name_source);
    let mut changed_scope = create[0].clone();
    changed_scope["audience_scope"] = json!("All residents");
    for (id, payload, expected) in [
        (ids[0], create[0].clone(), StatusCode::OK),
        (ids[0], changed_scope, StatusCode::CONFLICT),
        (Uuid::new_v4(), foreign_basis, StatusCode::NOT_FOUND),
    ] {
        let uri = format!("{base}epistemic/public-prominence/{id}");
        let (status, body) = invoke(
            case.router.clone(),
            request("POST", &uri, &case.token, Some(payload)),
        )
        .await;
        assert_eq!(status, expected, "{body}");
    }
    let invalid_calendar = lookup(students, "FACE", "2026-02-29", "2026-11-20");
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "GET",
            &format!("{base}{invalid_calendar}"),
            &case.token,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    let historical = lookup(residents, "FACE", "2026-11-17", "2026-11-18");
    let (status, body) = invoke(
        case.router.clone(),
        request("GET", &format!("{base}{historical}"), &reader, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["records"][0]["record_id"], json!(ids[0]));
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "POST",
            &format!("{base}epistemic/public-prominence/{}", Uuid::new_v4()),
            &reader,
            Some(create[0].clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let exact_material = json!({"object_id":photo,"representation_id":photo_source});
    let undated = Uuid::new_v4();
    let mut report = create[2].clone();
    report["effective_from"] = Value::Null;
    report["effective_through"] = Value::Null;
    report["encountered_source"] = exact_material;
    case.case_request(
        &format!("epistemic/public-prominence/{undated}"),
        Some(report.clone()),
    )
    .await;
    let corrected = Uuid::new_v4();
    report["available_on"] = json!("2026-11-22");
    report["effective_from"] = json!("2026-11-19");
    report["effective_through"] = json!("2026-11-19");
    case.case_request(&format!("epistemic/public-prominence/{undated}/correct"),
        Some(json!({"replacement_record_id":corrected,"rationale":"Mara supplied the date.","replacement":report}))).await;
    let scope =
        format!("encountered_object_id={photo}&encountered_representation_id={photo_source}");
    let before = case
        .case_request(
            &format!("{catalog}?known_through=2026-11-21&{scope}&state=active"),
            None,
        )
        .await;
    assert_eq!(before["records"].as_array().unwrap().len(), 1);
    assert_eq!(before["records"][0]["record_id"], json!(undated));
    assert_eq!(before["records"][0]["effective_from"], Value::Null);
    let historical = case
        .case_request(
            &format!("{catalog}?known_through=2026-11-22&{scope}&state=withdrawn"),
            None,
        )
        .await;
    assert_eq!(historical["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        historical["records"][0]["withdrawal"]["replacement_record_id"],
        json!(corrected)
    );
    let active = case
        .case_request(
            &format!("{catalog}?known_through=2026-11-22&{scope}&state=active&on=2026-11-19"),
            None,
        )
        .await;
    assert_eq!(active["records"].as_array().unwrap().len(), 1);
    assert_eq!(active["records"][0]["record_id"], json!(corrected));
    assert_eq!(active["records"][0]["replaces_record_id"], json!(undated));
}

#[tokio::test]
async fn alder_bend_reviews_only_the_detail_reachable_from_prior_exposure() {
    let mut case =
        setup_with_focus("Could the archive photo account for a detail in Mara's account?").await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        case.router = api::router(PgPoolOptions::new().connect(&url).await.unwrap());
    }
    let frank = Uuid::new_v4();
    let mara = Uuid::new_v4();
    for (actor, label) in [(frank, "Frank Vale"), (mara, "Mara Ellis")] {
        let uri = format!("/v1/workspaces/{}/actors/{actor}", case.workspace);
        let (status, body) = invoke(
            case.router.clone(),
            request(
                "POST",
                &uri,
                &case.token,
                Some(json!({"display_label":label})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let hat = case
        .case_node(
            "PROPOSITION",
            "Mara reports a red hat in the cab.",
            "One detail of the interview.",
        )
        .await;
    let truck = case
        .case_node(
            "PROPOSITION",
            "Mara reports a truck passing the college.",
            "A separate observation in the same interview.",
        )
        .await;
    let interview = case
        .case_source(
            hat,
            "Mara's initial testimony",
            "Mara Ellis",
            "I saw a truck pass the college. I remember a red hat in the cab.",
        )
        .await;
    case.case_request(
        &format!("epistemic/objects/{truck}/artifact-provenance/{interview}"),
        Some(json!({"rationale":"The same testimony also records a distinct observation."})),
    )
    .await;
    let hat_finding = case
        .case_node(
            "FINDING",
            "The testimony describes a red hat in the cab.",
            "Depends on the detail.",
        )
        .await;
    let passage = case
        .case_node(
            "FINDING",
            "A truck passed the college.",
            "Depends on the truck observation.",
        )
        .await;
    let identity = case
        .case_node(
            "HYPOTHESIS",
            "The driver may have been Frank.",
            "Authored investigative hypothesis.",
        )
        .await;
    let hat_argument = case
        .case_argument(hat_finding, "Assess the reported detail.")
        .await;
    let passage_argument = case
        .case_argument(passage, "Assess the truck observation.")
        .await;
    let identity_argument = case
        .case_argument(identity, "Consider what the hat might indicate.")
        .await;
    let hat_route = case
        .case_ground(hat_argument, &[hat], "Uses the hat detail.")
        .await;
    let passage_route = case
        .case_ground(passage_argument, &[truck], "Uses the truck observation.")
        .await;
    let identity_route = case
        .case_ground(
            identity_argument,
            &[hat_finding],
            "Relies on the reported hat finding.",
        )
        .await;

    let photo = case
        .case_node(
            "PROPOSITION",
            "The newspaper archive photo shows Frank in a red hat.",
            "An attributed description of the candidate source.",
        )
        .await;
    let picture = case
        .case_representation(
            photo,
            "IMAGE",
            "Alder Bend newspaper archive photo",
            "Image accompanying the article",
            "HUMAN_DESCRIPTION",
            "Frank wears a red hat in the archive photograph.",
        )
        .await;
    let workbench_before = case.case_request("epistemic/workbench", None).await;

    let uri = format!(
        "/v1/workspaces/{}/situations/{}/epistemic/detail-exposure-review",
        case.workspace, case.situation
    );
    for (from, through, expected) in [
        ("2026-11-19", "2026-11-19", "REVIEW_CANDIDATE"),
        ("2026-11-22", "2026-11-22", "EXPOSURE_AFTER_TESTIMONY"),
        ("2026-11-19", "2026-11-21", "ORDER_UNCERTAIN"),
        ("2026-11-20", "2026-11-20", "ORDER_UNCERTAIN"),
    ] {
        let exposure_claim = case
            .case_node(
                "PROPOSITION",
                &format!("Mara reports seeing the picture between {from} and {through}."),
                "Alternative interval tested against the same interview.",
            )
            .await;
        let basis = case
            .case_source(
                exposure_claim,
                "Mara follow-up on photo exposure",
                "Mara Ellis",
                &format!("I saw the archive photo between {from} and {through}."),
            )
            .await;
        let exposure_id = Uuid::new_v4();
        case.case_request(
            &format!("epistemic/public-prominence/{exposure_id}"),
            Some(json!({
                "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
                "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara only",
                "effective_from":from, "effective_through":through, "available_on":"2026-11-23",
                "claim_object_id":exposure_claim, "representation_id":basis
            })),
        )
        .await;
        let payload = json!({
            "witness_actor_id":mara, "testimony_detail":{"object_id":hat, "representation_id":interview},
            "candidate_source":{"object_id":photo, "representation_id":picture},
            "exposure_record_id":exposure_id, "testimony_from":"2026-11-20",
            "testimony_through":"2026-11-20", "known_through":"2026-11-23"
        });
        let (status, body) = invoke(
            case.router.clone(),
            request("POST", &uri, &case.token, Some(payload.clone())),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["disposition"], expected);
        assert_eq!(body["needs_finer_timing"], expected == "ORDER_UNCERTAIN");
        assert_eq!(body["exposure"]["representation_id"], json!(basis));
        assert_eq!(
            body["candidate_source"]["representation_id"],
            json!(picture)
        );
        let routes = body["affected_routes"].as_array().unwrap();
        let needs_review = expected == "REVIEW_CANDIDATE";
        assert_eq!(body["detail_needs_review"], needs_review);
        if needs_review {
            assert_eq!(routes.len(), 2);
            for (route, conclusion) in [(hat_route, hat_finding), (identity_route, identity)] {
                let affected = case_row(&body, "affected_routes", "grounding_set_id", route);
                assert_eq!(affected["conclusion_object_id"], json!(conclusion));
            }
        } else {
            assert!(routes.is_empty());
        }

        let mut earlier = payload.clone();
        earlier["known_through"] = json!("2026-11-20");
        let (status, historical) = invoke(
            case.router.clone(),
            request("POST", &uri, &case.token, Some(earlier)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{historical}");
        assert_eq!(
            historical["disposition"],
            "EXPOSURE_NOT_AVAILABLE_AT_CUTOFF"
        );
        assert_eq!(historical["exposure"], Value::Null);
        assert_eq!(historical["candidate_source"], Value::Null);
        assert_eq!(historical["affected_routes"], json!([]));

        let mut wrong_witness = payload.clone();
        wrong_witness["witness_actor_id"] = json!(frank);
        let (status, _) = invoke(
            case.router.clone(),
            request("POST", &uri, &case.token, Some(wrong_witness)),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let mut unlinked_source = payload.clone();
        unlinked_source["candidate_source"]["representation_id"] = json!(interview);
        let (status, _) = invoke(
            case.router.clone(),
            request("POST", &uri, &case.token, Some(unlinked_source)),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        if from == "2026-11-20" && through == from {
            assert_undated_exposure_order(&case, &uri, payload.clone(), frank, mara).await;
            assert_same_day_exposure_order(&case, &uri, payload, hat_route, identity_route).await;
        }
    }
    let after = case.case_request("epistemic/workbench", None).await;
    assert_eq!(
        after["reassessment_impacts"],
        workbench_before["reassessment_impacts"]
    );
    assert_eq!(after["grounding_sets"], workbench_before["grounding_sets"]);
    let still_usable = case_row(&after, "grounding_sets", "grounding_set_id", passage_route);
    assert_eq!(still_usable["members"][0]["ground_object_id"], json!(truck));
}

struct AlderSupportModel {
    before: Uuid,
    invalid: Uuid,
    hat: (Uuid, Uuid),
    alternate: (Uuid, Uuid),
    truck: (Uuid, Uuid),
    suspended_by: Uuid,
}

impl niccolo_evidence::model_adapter::ReasoningModel for AlderSupportModel {
    fn provider(&self) -> &str {
        "alder-bend-fixture"
    }

    fn model(&self) -> &str {
        "support-replay"
    }

    fn invoke<'a>(
        &'a self,
        request: &'a niccolo_evidence::model_adapter::ModelRequest,
    ) -> niccolo_evidence::model_adapter::ModelFuture<'a> {
        use niccolo_evidence::model_adapter::{DeterministicModel, ModelResponse};
        Box::pin(async move {
            if request.purpose != "SYNTHESIZE" {
                let fallback = DeterministicModel::new("alder-bend-fixture", "support-replay")?;
                return fallback.invoke(request).await;
            }
            let analysis = &request.input["analysis_id"];
            let initial = analysis == &json!(self.before);
            let invalid = analysis == &json!(self.invalid);
            let frozen = &request.input["reasoning_packet"]["frozen_input"]["workbench_support"];
            let hat = case_row(frozen, "routes", "grounding_set_id", self.hat.1);
            assert_eq!(
                hat["suspended_by_decision_id"],
                if initial {
                    Value::Null
                } else {
                    json!(self.suspended_by)
                }
            );
            assert_eq!(hat["grounds"].as_array().unwrap().is_empty(), !initial);
            for route in [self.alternate, self.truck] {
                let row = case_row(frozen, "routes", "grounding_set_id", route.1);
                assert_eq!(row["argument_id"], json!(route.0));
                assert_eq!(row["suspended_by_decision_id"], Value::Null);
                assert!(!row["grounds"].as_array().unwrap().is_empty());
            }
            let identity_claim = Uuid::new_v4();
            let passage_claim = Uuid::new_v4();
            let mut links = vec![
                json!({"claim_id":identity_claim,"argument_id":self.alternate.0,"grounding_set_id":self.alternate.1}),
                json!({"claim_id":passage_claim,"argument_id":self.truck.0,"grounding_set_id":self.truck.1}),
            ];
            if initial || invalid {
                links.push(json!({"claim_id":identity_claim,"argument_id":self.hat.0,"grounding_set_id":self.hat.1}));
            }
            let answer = if initial {
                "The hat and Jules's account appear on separate support routes."
            } else {
                "Jules's account remains as support. The hat route is suspended."
            };
            Ok(ModelResponse {
                value: json!({"purpose":"SYNTHESIZE","status":"ok","niccolo_artifact":{
                    "answer_text":answer,"coverage_note":"Deterministic Alder Bend replay.",
                    "claims":[
                        {"claim_id":identity_claim,"ordinal":1,"kind":"INFERENCE","text":answer},
                        {"claim_id":passage_claim,"ordinal":2,"kind":"OBSERVATION","text":"Mara also reported a truck passing."}
                    ],
                    "workbench_support_links":links
                }}),
                prompt_tokens: Some(8),
                completion_tokens: Some(5),
                effective_provider: None,
                effective_model: None,
                fallback_used: false,
            })
        })
    }
}

const ALDER_SUPPORT_GOAL: &str = "What supports the hypothesis that Frank drove?";

async fn alder_analysis(
    case: &Setup,
    base: &str,
    analysis: Uuid,
    prior: Option<Uuid>,
    goal: &str,
) -> (StatusCode, Uuid, Value) {
    let operation = Uuid::new_v4();
    let uri = format!("{base}/bff/intents/{operation}/sync");
    let (status, reply) = invoke(
        case.router.clone(),
        request(
            "POST",
            &uri,
            &case.token,
            Some(json!({
                "analysis_id":analysis, "intent":"UNDERSTAND", "goal":goal,
                "reanalysis_of":prior, "step_budget":32, "context":{}
            })),
        ),
    )
    .await;
    (status, operation, reply)
}

async fn assert_same_day_exposure_order(
    case: &Setup,
    uri: &str,
    mut review: Value,
    hat_route: Uuid,
    identity_route: Uuid,
) {
    let order = case
        .case_node(
            "PROPOSITION",
            "Mara reports seeing the photo before giving the initial testimony.",
            "A statement of relative order, without clock times.",
        )
        .await;
    let passage = case
        .case_source(
            order,
            "Follow-up with Mara",
            "Mara Ellis",
            "I saw the archive photo before I gave that first statement.",
        )
        .await;
    let prior = Uuid::new_v4();
    let report_uri = format!("{uri}/order-reports/{prior}");
    let report = json!({
        "exposure_record_id":review["exposure_record_id"],
        "testimony_representation_id":review["testimony_detail"]["representation_id"],
        "candidate_representation_id":review["candidate_source"]["representation_id"],
        "direction":"EXPOSURE_BEFORE_TESTIMONY",
        "source":{"object_id":order,"representation_id":passage},
        "available_on":"2026-11-24"
    });
    for expected in [StatusCode::CREATED, StatusCode::OK] {
        let (status, body) = invoke(
            case.router.clone(),
            request("POST", &report_uri, &case.token, Some(report.clone())),
        )
        .await;
        assert_eq!(status, expected, "{body}");
        assert_eq!(body["report_id"], json!(prior));
        assert_eq!(body["replayed"], expected == StatusCode::OK);
    }
    let mut altered = report.clone();
    altered["direction"] = json!("EXPOSURE_AFTER_TESTIMONY");
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &report_uri, &case.token, Some(altered)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "POST",
            &format!("{uri}/order-reports/{}", Uuid::new_v4()),
            &reader,
            Some(report.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let compare = |payload: Value| async move {
        let (status, response) = invoke(
            case.router.clone(),
            request("POST", uri, &case.token, Some(payload)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        response
    };
    let historical = compare(review.clone()).await;
    assert_eq!(historical["disposition"], "ORDER_UNCERTAIN");
    assert_eq!(historical["order_reports"], json!([]));

    review["known_through"] = json!("2026-11-24");
    let resolved = compare(review.clone()).await;
    assert_eq!(resolved["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(resolved["date_order"], Value::Null);
    assert_eq!(resolved["order_reports"][0]["report_id"], json!(prior));
    assert_eq!(resolved["order_reports"][0]["source"], report["source"]);
    assert_eq!(
        resolved["order_reports"][0]["recorded_by"],
        resolved["exposure"]["recorded_by"]
    );
    assert_eq!(resolved["affected_routes"].as_array().unwrap().len(), 2);
    for route in [hat_route, identity_route] {
        case_row(&resolved, "affected_routes", "grounding_set_id", route);
    }

    let mut conflicting_dates = review.clone();
    conflicting_dates["testimony_from"] = json!("2026-11-19");
    conflicting_dates["testimony_through"] = json!("2026-11-19");
    let conflicting_dates = compare(conflicting_dates).await;
    assert_eq!(conflicting_dates["date_order"], "EXPOSURE_AFTER_TESTIMONY");
    assert_eq!(conflicting_dates["disposition"], "ORDER_CONFLICT");
    assert_eq!(conflicting_dates["affected_routes"], json!([]));

    let alternative = case
        .case_node(
            "PROPOSITION",
            "A different archive image.",
            "Scope control.",
        )
        .await;
    let other_photo = case
        .case_source(
            alternative,
            "Different image",
            "Archivist",
            "A second archive image.",
        )
        .await;
    let mut other_review = review.clone();
    other_review["candidate_source"] =
        json!({"object_id":alternative, "representation_id":other_photo});
    let unrelated = compare(other_review).await;
    assert_eq!(unrelated["disposition"], "ORDER_UNCERTAIN");
    assert_eq!(unrelated["order_reports"], json!([]));

    let old_cutoff = review.clone();
    review["known_through"] = json!("2026-11-25");
    let before_conflict = compare(review.clone()).await;
    assert_eq!(before_conflict["disposition"], "REVIEW_CANDIDATE");
    let route = case_row(
        &before_conflict,
        "affected_routes",
        "grounding_set_id",
        hat_route,
    );
    let decision_path = format!(
        "epistemic/detail-exposure-review/route-use/{}",
        Uuid::new_v4()
    );
    let decision_input = json!({
        "argument_id": route["argument_id"], "grounding_set_id": hat_route,
        "disposition": "SUSPEND", "rationale": "Set the route aside while checking the account.",
        "review": review, "expected_review_sha256": before_conflict["review_sha256"],
    });
    let saved = case
        .case_request(&decision_path, Some(decision_input.clone()))
        .await;
    let saved_basis = &saved["decision"]["basis"];
    assert_eq!(
        saved_basis["expected_review_sha256"],
        before_conflict["review_sha256"]
    );
    assert_eq!(
        saved_basis["result"]["order_reports"][0]["report_id"],
        json!(prior)
    );

    let later = case
        .case_node(
            "PROPOSITION",
            "June places the viewing after the interview.",
            "An incompatible account.",
        )
        .await;
    let later_passage = case
        .case_source(
            later,
            "Interview with June",
            "June",
            "I showed Mara that photo after her first interview.",
        )
        .await;
    let opposite = Uuid::new_v4();
    let mut conflict = report;
    conflict["direction"] = json!("EXPOSURE_AFTER_TESTIMONY");
    conflict["source"] = json!({"object_id":later,"representation_id":later_passage});
    conflict["available_on"] = json!("2026-11-25");
    case.case_request(
        &format!("epistemic/detail-exposure-review/order-reports/{opposite}"),
        Some(conflict),
    )
    .await;
    assert_eq!(compare(old_cutoff).await["disposition"], "REVIEW_CANDIDATE");
    let conflicted = compare(review.clone()).await;
    assert_eq!(conflicted["disposition"], "ORDER_CONFLICT");
    assert_eq!(conflicted["detail_needs_review"], false);
    assert_eq!(conflicted["affected_routes"], json!([]));
    assert_eq!(conflicted["order_reports"].as_array().unwrap().len(), 2);
    for id in [prior, opposite] {
        case_row(&conflicted, "order_reports", "report_id", id);
    }
    let reconsiderable = conflicted["reconsiderable_suspensions"].as_array().unwrap();
    assert_eq!(reconsiderable.len(), 1);
    assert_eq!(reconsiderable[0]["grounding_set_id"], json!(hat_route));
    assert_eq!(
        reconsiderable[0]["suspension_event_id"],
        saved["decision"]["event_id"]
    );
    let (status, stale) = invoke(
        case.router.clone(),
        request(
            "POST",
            &format!("{uri}/route-use/{}", Uuid::new_v4()),
            &case.token,
            Some(decision_input.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        stale["error"]
            .as_str()
            .unwrap()
            .contains("exposure review changed")
    );
    let decision_uri = format!(
        "/v1/workspaces/{}/situations/{}/{decision_path}",
        case.workspace, case.situation
    );
    let (status, replay) = invoke(
        case.router.clone(),
        request("POST", &decision_uri, &case.token, Some(decision_input)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["decision"]["basis"], *saved_basis);

    let mut restore = json!({
        "argument_id": route["argument_id"], "grounding_set_id": hat_route,
        "disposition": "USE", "rationale": "Restore it while keeping the two accounts visible.",
        "review": review, "expected_review_sha256": conflicted["review_sha256"],
    });
    let write_choice = |payload: Value| async move {
        let url = format!("{uri}/route-use/{}", Uuid::new_v4());
        invoke(
            case.router.clone(),
            request("POST", &url, &case.token, Some(payload)),
        )
        .await
    };
    let mut unavailable = restore.clone();
    let other_route = case_row(
        &before_conflict,
        "affected_routes",
        "grounding_set_id",
        identity_route,
    );
    unavailable["argument_id"] = other_route["argument_id"].clone();
    unavailable["grounding_set_id"] = json!(identity_route);
    assert_eq!(write_choice(unavailable).await.0, StatusCode::BAD_REQUEST);
    restore["disposition"] = json!("SUSPEND");
    assert_eq!(
        write_choice(restore.clone()).await.0,
        StatusCode::BAD_REQUEST
    );
    restore["disposition"] = json!("USE");
    let (status, restored) = write_choice(restore).await;
    assert_eq!(status, StatusCode::CREATED, "{restored}");
    let mut stored_review = conflicted.clone();
    stored_review
        .as_object_mut()
        .unwrap()
        .remove("withdrawable_order_report_ids");
    assert_eq!(restored["decision"]["basis"]["result"], stored_review);
    assert_eq!(restored["decision"]["disposition"], "USE");
    let current = compare(review.clone()).await;
    assert_eq!(current["disposition"], "ORDER_CONFLICT");
    assert!(current.get("reconsiderable_suspensions").is_none());

    let co_investigator =
        authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, true, 1)
            .await
            .unwrap();
    let withdraw_uri = format!("{uri}/order-reports/{opposite}/withdraw");
    let withdraw = |token: &str, body| {
        let request = request("POST", &withdraw_uri, token, Some(body));
        invoke(case.router.clone(), request)
    };
    let note = json!({"available_on":"2026-11-26","rationale":"The passage was assigned to the wrong interview."});
    assert_eq!(
        withdraw(&reader, note.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        withdraw(&co_investigator, note.clone()).await.0,
        StatusCode::NOT_FOUND
    );
    let mut early = note.clone();
    early["available_on"] = json!("2026-11-24");
    assert_eq!(
        withdraw(&case.token, early).await.0,
        StatusCode::BAD_REQUEST
    );
    for status in [StatusCode::CREATED, StatusCode::OK] {
        let (actual, body) = withdraw(&case.token, note.clone()).await;
        assert_eq!(actual, status, "{body}");
        assert_eq!(body["replayed"], status == StatusCode::OK);
    }
    let mut edited = note.clone();
    edited["rationale"] = json!("A different rationale");
    assert_eq!(withdraw(&case.token, edited).await.0, StatusCode::CONFLICT);
    assert_eq!(compare(review.clone()).await, current);
    review["known_through"] = json!("2026-11-26");
    let corrected = compare(review.clone()).await;
    assert_eq!(corrected["withdrawable_order_report_ids"], json!([prior]));
    assert_eq!(corrected["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(corrected["order_reports"].as_array().unwrap().len(), 1);
    assert_eq!(corrected["order_reports"][0]["report_id"], json!(prior));
    let withdrawn = case_row(&corrected, "withdrawn_order_reports", "report_id", opposite);
    assert_eq!(withdrawn["direction"], "EXPOSURE_AFTER_TESTIMONY");
    assert_eq!(
        withdrawn["withdrawal"]["available_on"],
        note["available_on"]
    );
    assert_eq!(withdrawn["withdrawal"]["rationale"], note["rationale"]);
    assert_eq!(
        withdrawn["withdrawal"]["recorded_by"],
        withdrawn["recorded_by"]
    );

    let subsequent_suspension = json!({
        "argument_id": route["argument_id"], "grounding_set_id":hat_route,
        "disposition":"SUSPEND", "rationale":"Check the remaining report.",
        "review":review, "expected_review_sha256":corrected["review_sha256"],
    });
    let (status, subsequent) = write_choice(subsequent_suspension.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    case.case_request(
        &format!("epistemic/detail-exposure-review/order-reports/{prior}/withdraw"),
        Some(json!({"available_on":"2026-11-27","rationale":"The remaining report also cites the wrong interview."})),
    ).await;
    review["known_through"] = json!("2026-11-27");
    let undetermined = compare(review.clone()).await;
    assert_eq!(undetermined["disposition"], "ORDER_UNCERTAIN");
    assert_eq!(undetermined["order_reports"], json!([]));
    let suspension = case_row(
        &undetermined,
        "reconsiderable_suspensions",
        "grounding_set_id",
        hat_route,
    );
    assert_eq!(
        suspension["suspension_event_id"],
        subsequent["decision"]["event_id"]
    );
    let mut restore = subsequent_suspension;
    restore["disposition"] = json!("USE");
    restore["rationale"] =
        json!("Resume use after withdrawing the report that prompted the suspension.");
    restore["review"] = review.clone();
    restore["expected_review_sha256"] = undetermined["review_sha256"].clone();
    assert_eq!(write_choice(restore).await.0, StatusCode::CREATED);
    let reopened = compare(review).await;
    assert_eq!(reopened["disposition"], "ORDER_UNCERTAIN");
    assert!(reopened.get("reconsiderable_suspensions").is_none());
}

async fn assert_undated_exposure_order(
    case: &Setup,
    uri: &str,
    mut review: Value,
    subject: Uuid,
    witness: Uuid,
) {
    let claim = case
        .case_node(
            "PROPOSITION",
            "Mara places the photo before her original testimony.",
            "The source supplies a sequence without event dates.",
        )
        .await;
    let passage = case
        .case_source(
            claim,
            "Mara's later statement",
            "Mara Ellis",
            "I saw the photo before giving my original testimony. I cannot place either day.",
        )
        .await;
    let exposure = Uuid::new_v4();
    let body = json!({
        "subject_actor_id":subject, "audience_actor_id":witness, "cue":"FACE",
        "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara only",
        "effective_from":null, "effective_through":null, "available_on":"2026-11-23",
        "claim_object_id":claim, "representation_id":passage,
    });
    case.case_request(
        &format!("epistemic/public-prominence/{exposure}"),
        Some(body.clone()),
    )
    .await;
    let listing_path = format!(
        "epistemic/public-prominence?subject_actor_id={subject}&audience_actor_id={witness}&known_through=2026-11-23"
    );
    let undated = case.case_request(&listing_path, None).await;
    let records = undated["records"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["record_id"], json!(exposure));
    assert_eq!(records[0]["effective_from"], Value::Null);
    assert_eq!(records[0]["effective_through"], Value::Null);
    let dated = case
        .case_request(&format!("{listing_path}&on=2026-11-20"), None)
        .await;
    assert!(
        dated["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|record| record["record_id"] != json!(exposure))
    );
    let registration = format!(
        "/v1/workspaces/{}/situations/{}/epistemic/public-prominence/{}",
        case.workspace,
        case.situation,
        Uuid::new_v4()
    );
    let mut non_exposure = body;
    non_exposure["observation"] = json!("RECOGNITION_REPORTED");
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &registration, &case.token, Some(non_exposure)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    review["exposure_record_id"] = json!(exposure);
    review["testimony_from"] = Value::Null;
    review["testimony_through"] = Value::Null;
    let examine = |payload: Value| async move {
        invoke(
            case.router.clone(),
            request("POST", uri, &case.token, Some(payload)),
        )
        .await
    };
    let (status, unresolved) = examine(review.clone()).await;
    assert_eq!(status, StatusCode::OK, "{unresolved}");
    assert_eq!(unresolved["disposition"], "ORDER_UNCERTAIN");
    let mut partial = review.clone();
    partial["testimony_from"] = json!("2026-11-20");
    assert_eq!(examine(partial).await.0, StatusCode::BAD_REQUEST);

    let order = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/detail-exposure-review/order-reports/{order}"),
        Some(json!({
            "exposure_record_id": exposure,
            "testimony_representation_id":review["testimony_detail"]["representation_id"],
            "candidate_representation_id":review["candidate_source"]["representation_id"],
            "direction":"EXPOSURE_BEFORE_TESTIMONY",
            "source":{"object_id":claim, "representation_id":passage},
            "available_on":"2026-11-23",
        })),
    )
    .await;
    let (status, resolved) = examine(review).await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(resolved["date_order"], Value::Null);
    assert_eq!(resolved["order_reports"][0]["report_id"], json!(order));
    assert_eq!(resolved["affected_routes"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn alder_bend_audits_suspension_and_restoration_of_one_support_route() {
    let mut case = setup_with_focus("Which support should we use after reviewing the hat?").await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        case.router = api::router(PgPoolOptions::new().connect(&url).await.unwrap());
    }
    let frank = Uuid::new_v4();
    let mara = Uuid::new_v4();
    for (actor, label) in [(frank, "Frank Vale"), (mara, "Mara Ellis")] {
        let uri = format!("/v1/workspaces/{}/actors/{actor}", case.workspace);
        let (status, body) = invoke(
            case.router.clone(),
            request(
                "POST",
                &uri,
                &case.token,
                Some(json!({"display_label":label})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    let hat = case
        .case_node(
            "PROPOSITION",
            "Mara reports a red hat in the cab.",
            "A detail under review.",
        )
        .await;
    let truck = case
        .case_node(
            "PROPOSITION",
            "Mara reports seeing a truck.",
            "A separate detail.",
        )
        .await;
    let interview = case
        .case_source(
            hat,
            "Mara testimony",
            "Mara Ellis",
            "I saw the truck. I remember a red hat in the cab.",
        )
        .await;
    case.case_request(
        &format!("epistemic/objects/{truck}/artifact-provenance/{interview}"),
        Some(json!({"rationale":"Separate observation from the same interview."})),
    )
    .await;
    let alternate = case
        .case_node(
            "PROPOSITION",
            "Jules reports seeing Frank by the driver's door.",
            "Independently collected observation.",
        )
        .await;
    case.case_source(
        alternate,
        "Jules testimony",
        "Jules Navarro",
        "Frank was standing by the driver's door.",
    )
    .await;
    let hypothesis = case
        .case_node(
            "HYPOTHESIS",
            "Frank may have been driving.",
            "Investigator-authored hypothesis.",
        )
        .await;
    let passage = case
        .case_node(
            "FINDING",
            "A truck passed the college.",
            "Separate physical observation.",
        )
        .await;
    let identity_argument = case
        .case_argument(hypothesis, "Compare distinct support routes.")
        .await;
    let passage_argument = case
        .case_argument(passage, "Assess the truck observation.")
        .await;
    let hat_route = case
        .case_ground(
            identity_argument,
            &[hat],
            "The red hat is the only ground on this route.",
        )
        .await;
    let alternate_route = case
        .case_ground(identity_argument, &[alternate], "A different observation.")
        .await;
    let passage_route = case
        .case_ground(passage_argument, &[truck], "Uses the truck observation.")
        .await;

    let photo = case
        .case_node(
            "PROPOSITION",
            "Frank wears a red hat in the archive photo.",
            "Attributed description of the selected source.",
        )
        .await;
    let picture = case
        .case_representation(
            photo,
            "IMAGE",
            "Newspaper archive photo",
            "Illustrating image",
            "HUMAN_DESCRIPTION",
            "The archive photo shows Frank wearing a red hat.",
        )
        .await;
    let exposure_claim = case
        .case_node(
            "PROPOSITION",
            "Mara says she saw the archive photo on November 19.",
            "Before the interview.",
        )
        .await;
    let exposure_basis = case
        .case_source(
            exposure_claim,
            "Mara follow-up",
            "Mara Ellis",
            "I saw that photo on November 19.",
        )
        .await;
    let exposure = Uuid::new_v4();
    case.case_request(&format!("epistemic/public-prominence/{exposure}"), Some(json!({
        "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
        "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara only",
        "effective_from":"2026-11-19", "effective_through":"2026-11-19", "available_on":"2026-11-23",
        "claim_object_id":exposure_claim, "representation_id":exposure_basis
    }))).await;
    let review = json!({
        "exposure_record_id":exposure, "witness_actor_id":mara,
        "testimony_detail":{"object_id":hat, "representation_id":interview},
        "candidate_source":{"object_id":photo, "representation_id":picture},
        "testimony_from":"2026-11-20", "testimony_through":"2026-11-20", "known_through":"2026-11-23"
    });
    let before = case.case_request("epistemic/workbench", None).await;
    let route_use = "epistemic/detail-exposure-review/route-use";
    let base = format!(
        "/v1/workspaces/{}/situations/{}",
        case.workspace, case.situation
    );
    let preview_uri = format!("{base}/epistemic/detail-exposure-review");
    let (status, preview) = invoke(
        case.router.clone(),
        request("POST", &preview_uri, &case.token, Some(review.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(preview["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(preview["affected_routes"].as_array().unwrap().len(), 1);
    let keep_id = Uuid::new_v4();
    let payload = json!({
        "argument_id":identity_argument, "grounding_set_id":hat_route, "disposition":"USE",
        "rationale":"Keep the candidate route during the preliminary review.", "review":review
    });
    let kept = case
        .case_request(&format!("{route_use}/{keep_id}"), Some(payload.clone()))
        .await;
    assert_eq!(kept["decision"]["basis"]["result"], preview);

    let first_analysis = Uuid::new_v4();
    let second_analysis = Uuid::new_v4();
    let invalid_analysis = Uuid::new_v4();
    let suspend_id = Uuid::new_v4();
    let analysis_pool = match std::env::var("NICCOLO_PG_SECURE_URL") {
        Ok(url) => PgPoolOptions::new().connect(&url).await.unwrap(),
        Err(_) => case.service.clone(),
    };
    case.router = api::router_with_model(
        analysis_pool,
        std::sync::Arc::new(AlderSupportModel {
            before: first_analysis,
            invalid: invalid_analysis,
            hat: (identity_argument, hat_route),
            alternate: (identity_argument, alternate_route),
            truck: (passage_argument, passage_route),
            suspended_by: suspend_id,
        }),
    );
    let (status, _, initial) =
        alder_analysis(&case, &base, first_analysis, None, ALDER_SUPPORT_GOAL).await;
    assert_eq!(status, StatusCode::OK, "{initial}");
    assert_eq!(initial["operation"]["state"], "SUCCEEDED", "{initial}");
    let first_output = format!("analysis-snapshots/{first_analysis}/output");
    let first_basis = format!("analysis-snapshots/{first_analysis}/bff/reasoning-input");
    let original_output = case.case_request(&first_output, None).await;
    let original_support = case.case_request(&first_basis, None).await["workbench_support"].clone();
    assert_eq!(
        original_output["workbench_support_links"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        case_row(&original_support, "routes", "grounding_set_id", hat_route)["suspended_by_decision_id"],
        Value::Null
    );

    let mut suspend = payload.clone();
    suspend["disposition"] = json!("SUSPEND");
    suspend["rationale"] = json!("Suspend use of the hat until the origin is clarified.");
    let suspended = case
        .case_request(&format!("{route_use}/{suspend_id}"), Some(suspend.clone()))
        .await;
    let suspended = &suspended["decision"];
    assert_eq!(suspended["basis"]["input"], payload["review"]);
    assert_eq!(suspended["basis"]["result"], preview);
    assert_eq!(suspended["recorded_by"], kept["decision"]["recorded_by"]);
    assert!(!suspended["recorded_at"].as_str().unwrap().is_empty());
    let first_delta = format!("analysis-snapshots/{first_analysis}/delta");
    let revision_delta = case.case_request(&first_delta, None).await;
    let cited_hat = case_row(
        &original_output,
        "workbench_support_links",
        "grounding_set_id",
        hat_route,
    );
    assert_eq!(revision_delta["workbench_route_coverage"], "COMPLETE");
    assert_eq!(revision_delta["changed_workbench_route_use_count"], 1);
    assert_eq!(
        revision_delta["workbench_route_use_changes"],
        json!([{
            "argument_id":identity_argument, "grounding_set_id":hat_route,"conclusion_object_id":hypothesis,
            "frozen_disposition":"USE","current_disposition":"SUSPEND",
            "frozen_suspension_event_id":null,"frozen_use_event_id":keep_id,
            "current_decision_event_id":suspend_id,"cited_claim_ids":[cited_hat["claim_id"]]
        }])
    );
    let after = case.case_request("epistemic/workbench", None).await;
    let prior_hypothesis = case_row(
        &before,
        "reasoning_diagnostics",
        "conclusion_object_id",
        hypothesis,
    );
    let current_hypothesis = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        hypothesis,
    );
    assert_eq!(
        prior_hypothesis["non_suspended_supporting_routes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        current_hypothesis["non_suspended_supporting_routes"],
        json!([
            {"argument_id":identity_argument, "grounding_set_id":alternate_route}
        ])
    );
    let suspended_route = case_row(current_hypothesis, "routes", "grounding_set_id", hat_route);
    assert_eq!(
        suspended_route["suspended_by_decision_id"],
        json!(suspend_id)
    );
    let current_passage = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        passage,
    );
    assert_eq!(
        current_passage["non_suspended_supporting_routes"],
        json!([
            {"argument_id":passage_argument, "grounding_set_id":passage_route}
        ])
    );
    assert_eq!(after["nodes"], before["nodes"]);
    assert_eq!(after["grounding_sets"], before["grounding_sets"]);
    assert_eq!(after["artifact_provenance"], before["artifact_provenance"]);
    assert_eq!(
        after["route_use_history"],
        json!([kept["decision"], suspended])
    );

    let freeze_uri = format!("{base}/bff/operations/{}/sync", Uuid::new_v4());
    let (status, freeze) = invoke(
        case.router.clone(),
        request(
            "POST",
            &freeze_uri,
            &case.token,
            Some(json!({
                "kind":"REANALYZE", "target_analysis_id":first_analysis,
                "input":{"new_analysis_id":second_analysis, "goal":ALDER_SUPPORT_GOAL},
                "step_budget":32
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{freeze}");
    assert_eq!(freeze["state"], "SUCCEEDED", "{freeze}");
    assert_eq!(freeze["result"]["new_analysis_id"], json!(second_analysis));
    let (status, _, revised) = alder_analysis(
        &case,
        &base,
        second_analysis,
        Some(first_analysis),
        ALDER_SUPPORT_GOAL,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    assert_eq!(revised["operation"]["state"], "SUCCEEDED", "{revised}");
    assert_eq!(revised["analysis_replayed"], true);
    let second_output = format!("analysis-snapshots/{second_analysis}/output");
    let second_basis = format!("analysis-snapshots/{second_analysis}/bff/reasoning-input");
    let revised_output = case.case_request(&second_output, None).await;
    let links = revised_output["workbench_support_links"]
        .as_array()
        .unwrap();
    assert_eq!(links.len(), 2);
    for route in [alternate_route, passage_route] {
        assert!(
            links
                .iter()
                .any(|link| link["grounding_set_id"] == json!(route))
        );
    }
    let revised_support = case.case_request(&second_basis, None).await["workbench_support"].clone();
    assert_eq!(
        case_row(&revised_support, "routes", "grounding_set_id", hat_route)["suspended_by_decision_id"],
        json!(suspend_id)
    );

    let history_path =
        format!("epistemic/arguments/{identity_argument}/grounding/{hat_route}/analysis-history");
    let newest = case
        .case_request(&format!("{history_path}?limit=1"), None)
        .await;
    assert_eq!(
        newest["route"],
        json!({"argument_id":identity_argument,"grounding_set_id":hat_route})
    );
    assert_eq!(newest["records"][0]["analysis_id"], json!(second_analysis));
    assert_eq!(newest["records"][0]["disposition"], "SUSPEND");
    assert_eq!(
        newest["records"][0]["frozen_decision_event_id"],
        json!(suspend_id)
    );
    assert_eq!(newest["records"][0]["cited_claim_ids"], json!([]));
    assert_eq!(newest["next_before"], json!(second_analysis));
    let older = case
        .case_request(
            &format!("{history_path}?limit=1&before={second_analysis}"),
            None,
        )
        .await;
    assert_eq!(older["records"][0]["analysis_id"], json!(first_analysis));
    assert_eq!(older["records"][0]["has_published_output"], true);
    assert_eq!(
        older["records"][0]["frozen_decision_event_id"],
        json!(keep_id)
    );
    assert_eq!(
        older["records"][0]["cited_claim_ids"],
        json!([cited_hat["claim_id"]])
    );
    assert_eq!(older["next_before"], Value::Null);
    let cited = case
        .case_request(
            &format!("{history_path}?cited=true&suspended=false&decision_event_id={keep_id}"),
            None,
        )
        .await;
    assert_eq!(cited["records"], older["records"]);
    let dormant = case
        .case_request(
            &format!("{history_path}?cited=false&suspended=true&decision_event_id={suspend_id}"),
            None,
        )
        .await;
    assert_eq!(dormant["records"], newest["records"]);
    let missing_decision = case
        .case_request(
            &format!("{history_path}?cited=false&decision_event_id={keep_id}"),
            None,
        )
        .await;
    assert_eq!(missing_decision["records"], json!([]));
    for (case_prefix, suffix, expected) in [
        (base.clone(), "?limit=101".into(), StatusCode::BAD_REQUEST),
        (
            base.clone(),
            format!("?before={}", Uuid::new_v4()),
            StatusCode::NOT_FOUND,
        ),
        (
            format!(
                "/v1/workspaces/{}/situations/{}",
                case.workspace,
                Uuid::new_v4()
            ),
            String::new(),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (status, result) = invoke(
            case.router.clone(),
            request(
                "GET",
                &format!("{case_prefix}/{history_path}{suffix}"),
                &case.token,
                None,
            ),
        )
        .await;
        assert_eq!(status, expected, "{result}");
    }
    let testimony_artifact = case_row(
        &before,
        "artifact_provenance",
        "representation_id",
        interview,
    )["artifact_id"]
        .as_str()
        .unwrap();
    let testimony_history =
        format!("artifacts/{testimony_artifact}/representations/{interview}/analysis-history");
    let cited_passage = case
        .case_request(
            &format!("{testimony_history}?grounded=true&cited=true"),
            None,
        )
        .await;
    assert_eq!(cited_passage["records"].as_array().unwrap().len(), 2);
    let cited_analysis = case_row(&cited_passage, "records", "analysis_id", first_analysis);
    assert_eq!(cited_analysis["has_published_output"], true);
    let from_hat = case_row(
        cited_analysis,
        "ground_routes",
        "grounding_set_id",
        hat_route,
    );
    assert_eq!(
        from_hat,
        &json!({
            "argument_id":identity_argument,"grounding_set_id":hat_route,
            "conclusion_object_id":hypothesis,"ground_object_ids":[hat],"cited_claim_ids":[cited_hat["claim_id"]]
        })
    );
    let revised_analysis = case_row(&cited_passage, "records", "analysis_id", second_analysis);
    let still_cited = case_row(
        &revised_output,
        "workbench_support_links",
        "grounding_set_id",
        passage_route,
    );
    assert_eq!(
        revised_analysis["ground_routes"],
        json!([{
            "argument_id":passage_argument,"grounding_set_id":passage_route,
            "conclusion_object_id":passage,"ground_object_ids":[truck],"cited_claim_ids":[still_cited["claim_id"]]
        }])
    );
    let ungrounded = case
        .case_request(
            &format!("{testimony_history}?cited=false&grounded=false"),
            None,
        )
        .await;
    assert_eq!(ungrounded["records"], json!([]));
    let archived_difference = format!("analysis-snapshots/{second_analysis}/reanalysis-revision");
    let archived = case.case_request(&archived_difference, None).await;
    assert_eq!(
        archived["workbench_route_coverage"],
        json!({"prior":"COMPLETE","current":"COMPLETE"})
    );
    assert_eq!(
        archived["workbench_route_changes"],
        json!([{
            "argument_id":identity_argument,"grounding_set_id":hat_route,"conclusion_object_id":hypothesis,
            "prior":{"disposition":"USE","decision_event_id":keep_id,"grounds_truncated":false},
            "current":{"disposition":"SUSPEND","decision_event_id":suspend_id,"grounds_truncated":false},
            "ground_representations_changed":null,"prior_cited_claim_ids":[cited_hat["claim_id"]],"current_cited_claim_ids":[]
        }])
    );
    let (status, invalid_operation, invalid) = alder_analysis(
        &case,
        &base,
        invalid_analysis,
        Some(first_analysis),
        ALDER_SUPPORT_GOAL,
    )
    .await;
    assert!(
        status.is_server_error() || invalid["operation"]["state"] == "FAILED",
        "{status}: {invalid}"
    );
    let failed = case
        .case_request(&format!("bff/operations/{invalid_operation}"), None)
        .await;
    assert_eq!(failed["state"], "FAILED");
    let plan = case
        .case_request(&format!("bff/operations/{invalid_operation}/agentic"), None)
        .await;
    let synthesis = plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["kind"] == "SYNTHESIZE")
        .unwrap();
    assert_eq!(synthesis["state"], "FAILED");
    let invalid_output = format!("{base}/analysis-snapshots/{invalid_analysis}/output");
    let (status, _) = invoke(
        case.router.clone(),
        request("GET", &invalid_output, &case.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let mut outside = suspend.clone();
    outside["grounding_set_id"] = json!(alternate_route);
    let mut changed = suspend.clone();
    changed["rationale"] = json!("A different rationale is a different decision.");
    for (id, input, expected) in [
        (Uuid::new_v4(), outside, StatusCode::BAD_REQUEST),
        (suspend_id, changed, StatusCode::CONFLICT),
        (suspend_id, suspend, StatusCode::OK),
    ] {
        let uri = format!("{base}/{route_use}/{id}");
        let (status, body) = invoke(
            case.router.clone(),
            request("POST", &uri, &case.token, Some(input)),
        )
        .await;
        assert_eq!(status, expected, "{body}");
    }

    let restore_id = Uuid::new_v4();
    let mut restore = payload;
    restore["rationale"] = json!("Restore this route after accepting its limited value.");
    case.case_request(&format!("{route_use}/{restore_id}"), Some(restore))
        .await;
    assert_eq!(
        case.case_request(&first_delta, None).await["workbench_route_use_changes"],
        json!([])
    );
    let revised_delta = case
        .case_request(&format!("analysis-snapshots/{second_analysis}/delta"), None)
        .await;
    assert_eq!(
        revised_delta["workbench_route_use_changes"],
        json!([{
            "argument_id":identity_argument, "grounding_set_id":hat_route, "conclusion_object_id":hypothesis,
            "frozen_disposition":"SUSPEND","current_disposition":"USE",
            "frozen_suspension_event_id":suspend_id,"frozen_use_event_id":null,
            "current_decision_event_id":restore_id,"cited_claim_ids":[]
        }])
    );
    let restored = case.case_request("epistemic/workbench", None).await;
    let current = case_row(
        &restored,
        "reasoning_diagnostics",
        "conclusion_object_id",
        hypothesis,
    );
    assert_eq!(
        current["non_suspended_supporting_routes"],
        prior_hypothesis["non_suspended_supporting_routes"]
    );
    let history = restored["route_use_history"].as_array().unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[0], kept["decision"]);
    assert_eq!(&history[1], suspended);
    assert_eq!(
        case.case_request(&archived_difference, None).await,
        archived
    );
    assert_eq!(history[2]["event_id"], json!(restore_id));
    assert_eq!(
        case.case_request(&first_output, None).await,
        original_output
    );
    assert_eq!(
        case.case_request(&first_basis, None).await["workbench_support"],
        original_support
    );
    assert_eq!(
        case.case_request(&second_basis, None).await["workbench_support"],
        revised_support
    );
}

#[tokio::test]
async fn alder_bend_replays_claires_correction_across_two_investigations() {
    let mut audit = setup_with_focus("Did the records establish the 20:00 quarry removal?").await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        audit.router = api::router(PgPoolOptions::new().connect(&url).await.unwrap());
    }
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let owen = Uuid::new_v4();
    let police = Setup {
        router: audit.router.clone(),
        workspace: audit.workspace,
        situation: Uuid::new_v4(),
        token: authz::provision_token(&admin, owen, audit.workspace, true, true, 1)
            .await
            .unwrap(),
        service: audit.service.clone(),
    };
    let police_url = format!(
        "/v1/workspaces/{}/situations/{}",
        police.workspace, police.situation
    );
    let (status, _) = invoke(police.router.clone(), request("POST", &police_url, &police.token,
        Some(json!({"focus":"When could truck 07 have been near the missing person's last location?"})))).await;
    assert_eq!(status, StatusCode::CREATED);

    let old_police = police
        .case_node(
            "PROPOSITION",
            "Owen's initial note placed truck 07 at the pharmacy at 20:00.",
            "Owen combined Claire's closing time with the reported sighting.",
        )
        .await;
    let old_source = police
        .case_source(
            old_police,
            "Owen's initial interview note",
            "Claire, initial interview",
            "Claire closed at 20:00 and saw truck 07 behind the pharmacy.",
        )
        .await;
    let transfer_path = "artifacts/representation-transfers";
    audit
        .case_request(
            &format!("{transfer_path}/{}", Uuid::new_v4()),
            Some(json!({
                "source_situation_id":police.situation, "source_representation_id":old_source,
                "note":"Ruth received Owen's initial interview note for the audit."
            })),
        )
        .await;
    let old_audit = audit
        .case_node(
            "PROPOSITION",
            "Owen's initial note placed truck 07 at the pharmacy at 20:00.",
            "The audit uses the received note, with no new witness.",
        )
        .await;
    audit
        .case_request(
            &format!("epistemic/objects/{old_audit}/artifact-provenance/{old_source}"),
            Some(json!({"rationale":"The copy retains the provenance of Owen's note."})),
        )
        .await;

    let invoice = audit
        .case_node(
            "PROPOSITION",
            "The invoice declares truck 07 completed a quarry removal at 20:00.",
            "This records the bill's statement.",
        )
        .await;
    audit
        .case_source(
            invoice,
            "Quarry invoice",
            "Completed-removal line",
            "20:00 — removal completed — quarry — unit 07.",
        )
        .await;
    let call = audit
        .case_node(
            "PROPOSITION",
            "The first reading of the call extract places truck 07 at the pharmacy at 20:00.",
            "The meaning of the time column is unresolved at intake.",
        )
        .await;
    audit
        .case_source(
            call,
            "Pharmacy call extract",
            "Time column",
            "20:00 — pharmacy — unit 07.",
        )
        .await;
    let mismatch = audit
        .case_node(
            "HYPOTHESIS",
            "The claimed quarry removal may conflict with the 20:00 pharmacy sighting.",
            "An authored suspicion about this invoice.",
        )
        .await;
    let audit_argument = audit
        .case_argument(mismatch, "Compare the two apparent 20:00 claims.")
        .await;
    let sighting_route = audit
        .case_ground(
            audit_argument,
            &[old_audit, invoice],
            "Depends on Owen's time attribution.",
        )
        .await;
    let call_route = audit
        .case_ground(
            audit_argument,
            &[call, invoice],
            "Depends on the first reading of the time column.",
        )
        .await;
    let billing = audit
        .case_node(
            "FINDING",
            "Vale invoiced the quarry removal.",
            "The invoice establishes what was billed.",
        )
        .await;
    let billing_argument = audit
        .case_argument(billing, "Record the invoice claim separately.")
        .await;
    let billed = audit
        .case_ground(billing_argument, &[invoice], "Depends only on the invoice.")
        .await;
    let execution_gap = audit
        .case_node(
            "INFORMATION_GAP",
            "Was the billed quarry removal actually performed?",
            "The invoice is a declaration; no independent completion record is available.",
        )
        .await;

    let early_window = police
        .case_node(
            "FINDING",
            "The original lead placed truck 07 behind the pharmacy at 20:00.",
            "An attributed working timeline.",
        )
        .await;
    let early_argument = police
        .case_argument(early_window, "Track the reported sighting time.")
        .await;
    let early_route = police
        .case_ground(
            early_argument,
            &[old_police],
            "Depends on the interview note.",
        )
        .await;
    let driver = police
        .case_node(
            "HYPOTHESIS",
            "Frank could have been driving truck 07.",
            "The reported sighting has not identified the driver.",
        )
        .await;
    let audit_original = cross_case_freeze(&audit, None).await;
    let police_original = cross_case_freeze(&police, None).await;
    let police_before = police.case_request("epistemic/workbench", None).await;

    const CORRECTION: &str = "I saw truck 07 from Adam's apartment around 21:20, just after the phone call ended at 21:18. I did not see the driver.";
    let correction_artifact = Uuid::new_v4();
    let correction = Uuid::new_v4();
    audit
        .case_request(
            &format!("artifacts/{correction_artifact}"),
            Some(json!({
                "artifact_type":"TRANSCRIPT_FILE","label":"Claire Mercer's corrected declaration"
            })),
        )
        .await;
    audit.case_request(&format!("artifacts/{correction_artifact}/representations/{correction}"), Some(json!({
        "representation_type":"HUMAN_TRANSCRIPTION", "producer_type":"THIRD_PARTY_HUMAN",
        "producer_label":"Claire Mercer", "scope_locator":"Corrected declaration", "content":CORRECTION,
        "completeness_status":"PARTIAL", "epistemic_qualification":"Attributed sighting; time estimated"
    }))).await;
    let audit_corrected = audit
        .case_node(
            "PROPOSITION",
            "Claire now reports the sighting at about 21:20.",
            "The phone record anchors the estimate, and Claire reports the sighting.",
        )
        .await;
    audit
        .case_request(
            &format!("epistemic/objects/{audit_corrected}/artifact-provenance/{correction}"),
            Some(json!({"rationale":"This representation gives Claire's corrected timing."})),
        )
        .await;
    audit.case_request(&format!("epistemic/relations/{}", Uuid::new_v4()), Some(json!({
        "family":"GENEALOGY", "kind":"SUPERSEDES", "left_object_id":audit_corrected,
        "right_object_id":old_audit, "rationale":"Claire corrects how the earlier note located her sighting in time."
    }))).await;

    let audit_mid = audit.case_request("epistemic/workbench", None).await;
    let impacts = audit_mid["reassessment_impacts"].as_array().unwrap();
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0]["grounding_set_id"], json!(sighting_route));
    let audit_after_claire = cross_case_freeze(&audit, Some(audit_original)).await;
    assert_eq!(
        police.case_request("epistemic/workbench", None).await,
        police_before
    );
    let police_before_receipt = cross_case_freeze(&police, Some(police_original)).await;
    assert_eq!(
        cross_case_packet(&police, police_original)
            .await
            .frozen_input
            .artifact_representations,
        cross_case_packet(&police, police_before_receipt)
            .await
            .frozen_input
            .artifact_representations
    );

    let field = audit
        .case_node(
            "PROPOSITION",
            "The time column labels when the call was opened.",
            "Ruth checked the original form definition.",
        )
        .await;
    let field_source = audit
        .case_source(
            field,
            "Dispatch form definition",
            "Time field",
            "Time = call opening time, not unit arrival or service completion.",
        )
        .await;
    audit
        .case_request(
            &format!("epistemic/relations/{}", Uuid::new_v4()),
            Some(json!({
                "family":"GENEALOGY", "kind":"SUPERSEDES", "left_object_id":field,
                "right_object_id":call, "rationale":"The original form defines the time field."
            })),
        )
        .await;
    let audit_after = audit.case_request("epistemic/workbench", None).await;
    let impacts = audit_after["reassessment_impacts"].as_array().unwrap();
    assert_eq!(impacts.len(), 2);
    for route in [sighting_route, call_route] {
        let affected = case_row(
            &audit_after,
            "reassessment_impacts",
            "grounding_set_id",
            route,
        );
        assert_eq!(affected["conclusion_object_id"], json!(mismatch));
    }
    let surviving = case_row(
        &audit_after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        billing,
    );
    assert_eq!(
        surviving["non_suspended_supporting_routes"][0]["grounding_set_id"],
        json!(billed)
    );
    assert_eq!(
        case_row(&audit_after, "nodes", "object_id", execution_gap)["kind"],
        "INFORMATION_GAP"
    );
    let audit_later = cross_case_freeze(&audit, Some(audit_after_claire)).await;
    let audit_reps = cross_case_packet(&audit, audit_later)
        .await
        .frozen_input
        .artifact_representations;
    let audit_origin = audit_reps
        .iter()
        .find(|r| r.representation_id == correction)
        .unwrap();
    assert_eq!(audit_origin.content, CORRECTION);
    assert_eq!(
        audit_origin.producer_label.as_deref(),
        Some("Claire Mercer")
    );
    assert!(audit_origin.transfer_origin.is_none());
    let audit_intermediate = cross_case_packet(&audit, audit_after_claire)
        .await
        .frozen_input
        .artifact_representations;
    assert!(
        audit_intermediate
            .iter()
            .any(|r| r.representation_id == correction)
    );
    assert!(
        audit_intermediate
            .iter()
            .all(|r| r.representation_id != field_source)
    );
    assert!(
        cross_case_packet(&audit, audit_original)
            .await
            .frozen_input
            .artifact_representations
            .iter()
            .all(|r| r.representation_id != correction && r.representation_id != field_source)
    );

    let handoff = Uuid::new_v4();
    let handoff_body = json!({
        "source_situation_id":audit.situation, "source_representation_id":correction,
        "note":"Ruth forwarded Claire's correction. Owen recorded receipt in the disappearance case."
    });
    let reader = authz::provision_token(&admin, Uuid::new_v4(), audit.workspace, true, false, 1)
        .await
        .unwrap();
    let uri = format!("{police_url}/{transfer_path}/{handoff}");
    let (status, _) = invoke(
        police.router.clone(),
        request("POST", &uri, &reader, Some(handoff_body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let handoff_result = police
        .case_request(
            &format!("{transfer_path}/{handoff}"),
            Some(handoff_body.clone()),
        )
        .await;
    let recorded = police
        .case_request(&format!("{transfer_path}/{handoff}"), None)
        .await;
    assert_eq!(recorded, handoff_result["transfer"]);
    let incoming = police.case_request(transfer_path, None).await;
    assert!(incoming["records"].as_array().unwrap().contains(&recorded));
    assert_eq!(incoming["next_after"], Value::Null);
    let outgoing = audit
        .case_request(&format!("{transfer_path}?direction=outgoing"), None)
        .await;
    assert!(outgoing["records"].as_array().unwrap().contains(&recorded));
    let scoped = audit
        .case_request(
            &format!(
                "{transfer_path}?direction=outgoing&representation_id={}",
                recorded["representation_id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(scoped["records"], json!([recorded]));
    let filtered = police
        .case_request(
            &format!(
                "{transfer_path}?related_situation_id={}&artifact_id={}",
                audit.situation,
                recorded["artifact_id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(filtered["records"], json!([recorded]));
    let credited = police
        .case_request(&format!("{transfer_path}?recorded_by={owen}"), None)
        .await;
    assert_eq!(credited["records"], json!([recorded]));
    let unrelated = police
        .case_request(
            &format!("{transfer_path}?related_situation_id={}", Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(unrelated["records"], json!([]));
    let police_outgoing = police
        .case_request(&format!("{transfer_path}?direction=outgoing"), None)
        .await;
    assert!(
        !police_outgoing["records"]
            .as_array()
            .unwrap()
            .contains(&recorded)
    );
    assert_eq!(recorded["recorded_by"], json!(owen));
    assert_eq!(recorded["source_situation_id"], json!(audit.situation));
    assert_eq!(recorded["representation_id"], json!(correction));
    assert_eq!(recorded["artifact_id"], json!(correction_artifact));
    let (status, repeat) = invoke(
        police.router.clone(),
        request("POST", &uri, &police.token, Some(handoff_body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{repeat}");
    assert_eq!(repeat["replayed"], true);
    let duplicate_uri = format!("{police_url}/{transfer_path}/{}", Uuid::new_v4());
    let (status, _) = invoke(
        police.router.clone(),
        request("POST", &duplicate_uri, &police.token, Some(handoff_body)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let police_revised = police
        .case_node(
            "PROPOSITION",
            "Claire's corrected sighting behind the pharmacy is around 21:20.",
            "Received explicitly from the audit.",
        )
        .await;
    police
        .case_request(
            &format!("epistemic/objects/{police_revised}/artifact-provenance/{correction}"),
            Some(json!({"rationale":"Received representation of Claire's own correction."})),
        )
        .await;
    police.case_request(&format!("epistemic/relations/{}", Uuid::new_v4()), Some(json!({
        "family":"GENEALOGY", "kind":"SUPERSEDES", "left_object_id":police_revised,
        "right_object_id":old_police, "rationale":"Revise the sighting window after recorded receipt."
    }))).await;
    let later_window = police
        .case_node(
            "FINDING",
            "The corrected lead places truck 07 behind the pharmacy around 21:20.",
            "The revised timing is approximate and attributed to Claire.",
        )
        .await;
    let later_argument = police
        .case_argument(later_window, "Record the revised sighting window.")
        .await;
    let later_route = police
        .case_ground(
            later_argument,
            &[police_revised],
            "Depends on the received correction.",
        )
        .await;
    let police_after = police.case_request("epistemic/workbench", None).await;
    let impacts = police_after["reassessment_impacts"].as_array().unwrap();
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0]["grounding_set_id"], json!(early_route));
    assert_eq!(impacts[0]["conclusion_object_id"], json!(early_window));
    let updated = case_row(
        &police_after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        later_window,
    );
    assert_eq!(
        updated["non_suspended_supporting_routes"][0]["grounding_set_id"],
        json!(later_route)
    );
    assert!(
        police_after["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .all(|argument| argument["conclusion_object_id"] != json!(driver))
    );
    let police_later = cross_case_freeze(&police, Some(police_before_receipt)).await;
    let police_reps = cross_case_packet(&police, police_later)
        .await
        .frozen_input
        .artifact_representations;
    let received = police_reps
        .iter()
        .find(|r| r.representation_id == correction)
        .unwrap();
    assert_eq!(received.artifact_id, audit_origin.artifact_id);
    assert_eq!(received.content, audit_origin.content);
    assert_eq!(received.producer_label, audit_origin.producer_label);
    let origin = received.transfer_origin.as_ref().unwrap();
    assert_eq!(origin.source_situation_id, audit.situation);
    assert_eq!(origin.transfer_id, handoff);
    assert!(
        police_reps
            .iter()
            .all(|r| r.representation_id != field_source)
    );
    assert!(
        cross_case_packet(&police, police_before_receipt)
            .await
            .frozen_input
            .artifact_representations
            .iter()
            .all(|r| r.representation_id != correction)
    );
}

#[tokio::test]
async fn alder_bend_traces_apparent_corroboration_to_its_sources() {
    let case = setup_with_focus("What supports the presence of truck 07 around 21:20?").await;
    let presence = case
        .case_node(
            "FINDING",
            "Truck 07 was behind the pharmacy around 21:20.",
            "Assess the reported time and location separately from the driver.",
        )
        .await;
    let presence_argument = case
        .case_argument(presence, "Trace each basis for the sighting.")
        .await;
    let claire = case
        .case_node(
            "PROPOSITION",
            "Claire reports seeing truck 07 around 21:20.",
            "Claire describes her own observation from a window.",
        )
        .await;
    let claire_route = case
        .case_ground(presence_argument, &[claire], "Claire's direct account.")
        .await;
    let claire_source = case
        .case_source(
            claire,
            "Claire's corrected interview",
            "Claire Mercer",
            "I saw truck 07 behind the pharmacy around 21:20. I could not see the driver.",
        )
        .await;

    let note_entry = case
        .case_node(
            "FINDING",
            "Owen entered the 21:20 lead in the police file.",
            "A fact about police recordkeeping.",
        )
        .await;
    let note_argument = case
        .case_argument(note_entry, "Establish what the police file records.")
        .await;
    let owen = case
        .case_node(
            "PROPOSITION",
            "Owen's note puts truck 07 behind the pharmacy around 21:20.",
            "The note records a lead, with the underlying source to be checked.",
        )
        .await;
    let note_route = case
        .case_ground(note_argument, &[owen], "Owen's note records the entry.")
        .await;
    let first = cross_case_freeze(&case, None).await;

    let owen_source = case
        .case_source(
            owen,
            "Owen's case note",
            "Owen Pike's entry",
            "Truck 07 behind the pharmacy around 21:20, per Claire Mercer's corrected interview.",
        )
        .await;
    let derived_route = case
        .case_ground(
            presence_argument,
            &[owen, claire],
            "Owen's note relays Claire's observation and depends on it for the sighting.",
        )
        .await;
    let camera = case
        .case_node(
            "PROPOSITION",
            "The pharmacy camera description places unit 07 there around 21:20.",
            "The operator describes a separately recorded image sequence; the cab is out of view.",
        )
        .await;
    let camera_source = case.case_representation(camera, "VIDEO", "Pharmacy camera recording",
        "21:19–21:21", "HUMAN_DESCRIPTION",
        "Truck number 07 is visible behind the pharmacy around 21:20. The camera does not show the cab.").await;
    let camera_route = case.case_ground(presence_argument, &[camera],
        "The separately collected camera description provides another basis for the vehicle's presence.").await;
    let unsigned = case
        .case_node(
            "PROPOSITION",
            "An unsigned note also reports unit 07 behind the pharmacy.",
            "Its author and whether it repeats another source are unknown.",
        )
        .await;
    let unsigned_source = case
        .case_source(
            unsigned,
            "Unsigned note",
            "Unsigned entry; author and original source unknown",
            "Unit 07 behind the pharmacy, about 21:20.",
        )
        .await;
    let gap = case
        .case_node(
            "INFORMATION_GAP",
            "Who produced the unsigned note and on what basis?",
            "Trace its origin before treating it as an independent account.",
        )
        .await;
    let gap_question = case
        .case_node(
            "QUESTION",
            "Can we trace the source of the unsigned note?",
            "The note may be a copy or an observation.",
        )
        .await;
    case.case_request(
        &format!("epistemic/relations/{}", Uuid::new_v4()),
        Some(json!({
            "family":"CONTEXTUAL", "kind":"ADDRESSES_GAP", "left_object_id":gap_question,
            "right_object_id":gap, "rationale":"Identify the author and the basis of the entry."
        })),
    )
    .await;
    let driver = case
        .case_node(
            "HYPOTHESIS",
            "Frank Vale was driving truck 07.",
            "The material about the vehicle does not identify its driver.",
        )
        .await;

    let workbench = case.case_request("epistemic/workbench", None).await;
    let owen_artifact = &case_row(
        &workbench,
        "artifact_provenance",
        "representation_id",
        owen_source,
    )["artifact_id"];
    let claire_artifact = &case_row(
        &workbench,
        "artifact_provenance",
        "representation_id",
        claire_source,
    )["artifact_id"];
    let derivation = Uuid::new_v4();
    case.case_request(&format!("artifact-relationships/{derivation}"), Some(json!({
        "subject_artifact_id":owen_artifact, "object_artifact_id":claire_artifact,
        "relationship_type":"DERIVED_FROM", "qualification":"Owen's note explicitly cites Claire's interview."
    }))).await;

    let presence_diagnostic = case_row(
        &workbench,
        "reasoning_diagnostics",
        "conclusion_object_id",
        presence,
    );
    assert_eq!(
        presence_diagnostic["non_suspended_supporting_routes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let shared = &presence_diagnostic["shared_grounds"];
    let claire_shared = case_row(
        presence_diagnostic,
        "shared_grounds",
        "ground_object_id",
        claire,
    );
    let shared_routes = claire_shared["routes"].as_array().unwrap();
    assert_eq!(shared.as_array().unwrap().len(), 1);
    assert_eq!(shared_routes.len(), 2);
    for route in [claire_route, derived_route] {
        assert!(
            shared_routes
                .iter()
                .any(|entry| entry["grounding_set_id"] == json!(route))
        );
    }
    assert_eq!(
        presence_diagnostic["direct_evidence_lineage"]["establishes_independence"],
        false
    );
    assert_eq!(
        case_row(
            &workbench,
            "artifact_provenance",
            "representation_id",
            unsigned_source
        )["object_id"],
        json!(unsigned)
    );
    assert_eq!(
        case_row(&workbench, "nodes", "object_id", gap)["kind"],
        "INFORMATION_GAP"
    );
    assert!(
        workbench["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .all(|argument| argument["conclusion_object_id"] != json!(driver))
    );

    let revised = cross_case_freeze(&case, Some(first)).await;
    let original = cross_case_packet(&case, first).await.frozen_input;
    let current = cross_case_packet(&case, revised).await.frozen_input;
    assert!(original.artifact_relationships.is_empty());
    assert_eq!(current.artifact_relationships.len(), 1);
    let relationship = &current.artifact_relationships[0];
    assert_eq!(relationship.relationship_id, derivation);
    assert_eq!(relationship.relationship_type, "DERIVED_FROM");
    assert_eq!(json!(relationship.subject_artifact_id), *owen_artifact);
    assert_eq!(json!(relationship.object_artifact_id), *claire_artifact);
    assert!(!relationship.relationship_is_verified);
    let camera_representation = current
        .artifact_representations
        .iter()
        .find(|representation| representation.representation_id == camera_source)
        .unwrap();
    assert_eq!(
        camera_representation.representation_type,
        "HUMAN_DESCRIPTION"
    );
    assert!(!camera_representation.artifact_was_parsed);
    assert!(!camera_representation.representation_establishes_truth);
    assert!(
        current
            .artifact_representations
            .iter()
            .any(|representation| representation.representation_id == unsigned_source)
    );

    let initial_support = json!(original.workbench_support.unwrap());
    let support = json!(current.workbench_support.unwrap());
    assert_eq!(initial_support["routes"].as_array().unwrap().len(), 2);
    assert_eq!(support["routes"].as_array().unwrap().len(), 4);
    for (route, conclusion, expected_grounds) in [
        (claire_route, presence, vec![(claire, claire_source)]),
        (
            derived_route,
            presence,
            vec![(owen, owen_source), (claire, claire_source)],
        ),
        (camera_route, presence, vec![(camera, camera_source)]),
        (note_route, note_entry, vec![(owen, owen_source)]),
    ] {
        let row = case_row(&support, "routes", "grounding_set_id", route);
        assert_eq!(row["conclusion_object_id"], json!(conclusion));
        assert_eq!(
            row["grounds"].as_array().unwrap().len(),
            expected_grounds.len()
        );
        for (object, source) in expected_grounds {
            let ground = case_row(row, "grounds", "object_id", object);
            assert_eq!(ground["artifact_representation_ids"], json!([source]));
            assert_eq!(ground["artifact_provenance_truncated"], false);
        }
    }
    let old_note_route = case_row(&initial_support, "routes", "grounding_set_id", note_route);
    assert_eq!(
        case_row(old_note_route, "grounds", "object_id", owen)["artifact_representation_ids"],
        json!([])
    );
    assert_eq!(
        case_row(&initial_support, "routes", "grounding_set_id", claire_route),
        case_row(&support, "routes", "grounding_set_id", claire_route)
    );
}

#[tokio::test]
async fn alder_bend_flags_late_source_dependence_for_the_affected_route() {
    let mut case = setup_with_focus("Review the basis for the 21:20 pharmacy sighting.").await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        case.service = PgPoolOptions::new().connect(&url).await.unwrap();
        case.router = api::router(case.service.clone());
    }
    let sighting = case
        .case_node(
            "FINDING",
            "Truck 07 was behind the pharmacy around 21:20.",
            "Assess the evidence for the reported sighting.",
        )
        .await;
    let claire = case
        .case_node(
            "PROPOSITION",
            "Claire says she saw truck 07 around 21:20.",
            "Claire describes an observation from a window.",
        )
        .await;
    let claire_rep = case
        .case_source(
            claire,
            "Claire's statement",
            "Claire Mercer",
            "I saw truck 07 behind the pharmacy around 21:20.",
        )
        .await;
    let owen = case
        .case_node(
            "PROPOSITION",
            "Owen's case note records the same time and place.",
            "The basis of the entry is still being checked.",
        )
        .await;
    let owen_rep = case
        .case_source(
            owen,
            "Owen's case note",
            "Initial entry",
            "Truck 07 at rear of pharmacy, approximately 21:20.",
        )
        .await;
    let camera = case
        .case_node(
            "PROPOSITION",
            "A separately collected camera description places unit 07 there.",
            "The investigator reports the vehicle visible near 21:20.",
        )
        .await;
    case.case_representation(
        camera,
        "VIDEO",
        "Pharmacy camera",
        "Rear lot",
        "HUMAN_DESCRIPTION",
        "Unit 07 is in view behind the pharmacy around 21:20.",
    )
    .await;
    let witness_argument = case
        .case_argument(sighting, "Claire's direct account.")
        .await;
    let note_argument = case
        .case_argument(sighting, "Provisional reliance on the police note.")
        .await;
    let claire_route = case
        .case_ground(witness_argument, &[claire], "Claire's direct account.")
        .await;
    let owen_route = case
        .case_ground(
            note_argument,
            &[owen],
            "A separate lead with origin pending.",
        )
        .await;
    let camera_route = case
        .case_ground(
            witness_argument,
            &[camera],
            "The camera records the lot separately.",
        )
        .await;
    let combined_route = case
        .case_ground(
            witness_argument,
            &[owen, claire],
            "Compare the police entry and its possible source together.",
        )
        .await;

    let filing = case
        .case_node(
            "FINDING",
            "Owen recorded the lead in the police file.",
            "The police note supports this documentary claim directly.",
        )
        .await;
    let filing_argument = case
        .case_argument(filing, "Establish what the police file records.")
        .await;
    let filing_route = case
        .case_ground(filing_argument, &[owen], "The police entry itself.")
        .await;

    let path = "epistemic/workbench";
    let before = case.case_request(path, None).await;
    let owen_link = case_row(
        &before,
        "artifact_provenance",
        "representation_id",
        owen_rep,
    );
    let claire_link = case_row(
        &before,
        "artifact_provenance",
        "representation_id",
        claire_rep,
    );
    let earlier = cross_case_freeze(&case, None).await;
    let initial_basis = cross_case_packet(&case, earlier).await.frozen_input;
    let before_sighting = case_row(
        &before,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    assert_eq!(before_sighting["artifact_dependence_reviews"], json!([]));
    assert!(initial_basis.artifact_relationships.is_empty());

    let relationship = Uuid::new_v4();
    const QUALIFICATION: &str = "Owen confirmed that his entry summarizes Claire's statement.";
    case.case_request(&format!("artifact-relationships/{relationship}"), Some(json!({
        "subject_artifact_id":owen_link["artifact_id"], "object_artifact_id":claire_link["artifact_id"],
        "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM", "qualification":QUALIFICATION, "available_on":"2026-11-23"
    }))).await;

    let after = case.case_request(path, None).await;
    let after_sighting = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    let review = case_row(
        after_sighting,
        "artifact_dependence_reviews",
        "relationship_id",
        relationship,
    );
    assert_eq!(
        after_sighting["artifact_dependence_reviews"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(review["derived_artifact_id"], owen_link["artifact_id"]);
    assert_eq!(review["source_artifact_id"], claire_link["artifact_id"]);
    assert_eq!(review["qualification"], QUALIFICATION);
    assert_eq!(review["recorded_by"], owen_link["recorded_by"]);
    assert_eq!(
        review["routes_to_review"],
        json!([
            {"argument_id":note_argument, "grounding_set_id":owen_route}
        ])
    );
    let source_routes = review["source_routes"].as_array().unwrap();
    assert_eq!(source_routes.len(), 2);
    for route in [claire_route, combined_route] {
        assert!(
            source_routes
                .contains(&json!({"argument_id":witness_argument, "grounding_set_id":route}))
        );
    }
    let active = &after_sighting["non_suspended_supporting_routes"];
    assert_eq!(*active, before_sighting["non_suspended_supporting_routes"]);
    assert!(
        active
            .as_array()
            .unwrap()
            .contains(&json!({"argument_id":witness_argument, "grounding_set_id":camera_route}))
    );
    let after_filing = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        filing,
    );
    assert_eq!(after_filing["artifact_dependence_reviews"], json!([]));
    assert_eq!(
        after_filing["non_suspended_supporting_routes"],
        json!([
            {"argument_id":filing_argument, "grounding_set_id":filing_route}
        ])
    );
    assert_eq!(after["route_use_history"], before["route_use_history"]);

    let revised = cross_case_freeze(&case, Some(earlier)).await;
    let dashboard_path = format!("analysis-snapshots/{revised}/bff/dashboard");
    assert_eq!(
        case.case_request(&dashboard_path, None).await["reanalysis"]["recommended"],
        false
    );
    let revised_basis = cross_case_packet(&case, revised).await.frozen_input;
    let replayed_basis = cross_case_packet(&case, earlier).await.frozen_input;
    assert_eq!(
        replayed_basis.artifact_relationships,
        initial_basis.artifact_relationships
    );
    assert_eq!(
        replayed_basis.workbench_support,
        initial_basis.workbench_support
    );
    assert_eq!(
        revised_basis.workbench_support,
        initial_basis.workbench_support
    );
    assert_eq!(revised_basis.artifact_relationships.len(), 1);
    let frozen_relationship = &revised_basis.artifact_relationships[0];
    assert_eq!(frozen_relationship.relationship_id, relationship);
    assert!(!frozen_relationship.relationship_is_verified);

    let route_use = "epistemic/artifact-dependence-review/route-use";
    let suspension = Uuid::new_v4();
    let body = json!({
        "argument_id": note_argument, "grounding_set_id": owen_route,
        "relationship_id": relationship, "disposition": "SUSPEND",
        "rationale": "The entry repeats Claire's sighting. Keep the entry in the record."
    });
    let base = format!(
        "/v1/workspaces/{}/situations/{}",
        case.workspace, case.situation
    );
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    let uri = format!("{base}/{route_use}/{suspension}");
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &uri, &reader, Some(body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut camera_body = body.clone();
    camera_body["argument_id"] = json!(witness_argument);
    camera_body["grounding_set_id"] = json!(camera_route);
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(camera_body)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let preview_path = format!(
        "epistemic/artifact-dependence-review/route-use-preview?relationship_id={relationship}&argument_id={note_argument}&grounding_set_id={owen_route}"
    );
    let preview = case.case_request(&preview_path, None).await;
    assert_eq!(preview["basis"]["review"], *review);
    assert_eq!(preview["allowed_dispositions"], json!(["USE", "SUSPEND"]));
    assert_eq!(
        preview["expected_route_state"],
        json!({"state":"NO_DECISION"})
    );
    let mut stale_basis = body.clone();
    stale_basis["expected_review_sha256"] = json!("0".repeat(64));
    let (status, result) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(stale_basis)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .starts_with("artifact dependence review changed")
    );
    let mut body = body;
    body["expected_review_sha256"] = preview["review_sha256"].clone();
    body["expected_route_state"] = preview["expected_route_state"].clone();
    let saved = case
        .case_request(&format!("{route_use}/{suspension}"), Some(body.clone()))
        .await;
    let decision = &saved["decision"];
    assert_eq!(decision["recorded_by"], owen_link["recorded_by"]);
    assert_eq!(decision["disposition"], "SUSPEND");
    assert_eq!(decision["rationale"], body["rationale"]);
    assert_eq!(
        decision["basis"]["input"]["relationship_id"],
        json!(relationship)
    );
    assert_eq!(
        decision["basis"]["result"]["conclusion_object_id"],
        json!(sighting)
    );
    assert_eq!(decision["basis"]["result"]["review"], *review);
    let catalog = "epistemic/route-use-decisions";
    let audit_uri = format!("{base}/{catalog}/{suspension}");
    let response = case
        .router
        .clone()
        .oneshot(request("GET", &audit_uri, &reader, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let audit: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(&audit["decision"], decision);
    assert_eq!(audit["previous_event_id"], Value::Null);
    assert_eq!(audit["next_event_id"], Value::Null);
    let absent = format!(
        "/v1/workspaces/{}/situations/{}/{catalog}/{suspension}",
        case.workspace,
        Uuid::new_v4()
    );
    let (status, _) = invoke(case.router.clone(), request("GET", &absent, &reader, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let advice = &case.case_request(&dashboard_path, None).await["reanalysis"];
    assert_eq!(advice["recommended"], true);
    assert_eq!(advice["input_revision"], advice["current_revision"]);
    assert_eq!(advice["human_approval_required"], true);
    assert_eq!(advice["recommendation_starts_analysis"], false);
    assert_eq!(
        advice["reasons"],
        json!(["Use changed for 1 frozen Workbench route(s)"])
    );
    let (status, repeated) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(repeated, json!({"decision":decision, "replayed":true}));

    let suspended = case.case_request(path, None).await;
    let suspended_sighting = case_row(
        &suspended,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    let suspended_review = case_row(
        suspended_sighting,
        "artifact_dependence_reviews",
        "relationship_id",
        relationship,
    );
    assert_eq!(suspended_review["routes_to_review"], json!([]));
    assert_eq!(
        suspended_review["suspended_routes"],
        review["routes_to_review"]
    );
    assert_eq!(suspended["route_use_history"], json!([decision]));
    assert_eq!(suspended["grounding_sets"], after["grounding_sets"]);
    assert_eq!(
        suspended["artifact_provenance"],
        after["artifact_provenance"]
    );
    assert_eq!(
        case_row(
            &suspended,
            "reasoning_diagnostics",
            "conclusion_object_id",
            filing
        ),
        after_filing
    );

    let usable = [
        (witness_argument, claire_route),
        (witness_argument, camera_route),
        (filing_argument, filing_route),
    ];
    let accepted = Uuid::new_v4();
    let refused = Uuid::new_v4();
    case.router = api::router_with_model(
        case.service.clone(),
        std::sync::Arc::new(DependenceSynthesis {
            usable,
            suspended: (note_argument, owen_route),
            refused,
        }),
    );
    let goal = "Revisit the pharmacy sighting after Owen's review.";
    let (status, _, result) = alder_analysis(&case, &base, accepted, Some(revised), goal).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["operation"]["state"], "SUCCEEDED");
    let output = case
        .case_request(&format!("analysis-snapshots/{accepted}/output"), None)
        .await;
    let links = output["workbench_support_links"].as_array().unwrap();
    assert_eq!(links.len(), usable.len());
    for (argument, route) in usable {
        assert!(
            links
                .iter()
                .any(|link| link["argument_id"] == json!(argument)
                    && link["grounding_set_id"] == json!(route))
        );
    }
    let accepted_packet = cross_case_packet(&case, accepted).await;
    let support = accepted_packet.frozen_input.workbench_support.unwrap();
    let omitted = support
        .routes
        .iter()
        .find(|route| route.grounding_set_id == owen_route)
        .unwrap();
    assert_eq!(omitted.suspended_by_decision_id, Some(suspension));
    assert!(omitted.grounds.is_empty());
    assert_eq!(
        cross_case_packet(&case, earlier)
            .await
            .frozen_input
            .workbench_support,
        initial_basis.workbench_support
    );
    assert_eq!(
        cross_case_packet(&case, revised)
            .await
            .frozen_input
            .workbench_support,
        revised_basis.workbench_support
    );

    let (status, operation, result) =
        alder_analysis(&case, &base, refused, Some(revised), goal).await;
    assert!(
        status.is_server_error() || result["operation"]["state"] == "FAILED",
        "{status}: {result}"
    );
    let step_log = case
        .case_request(&format!("bff/operations/{operation}/agentic"), None)
        .await;
    let synthesis = step_log["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["kind"] == "SYNTHESIZE")
        .unwrap();
    assert_eq!(synthesis["state"], "FAILED");
    let invalid_output = format!("{base}/analysis-snapshots/{refused}/output");
    let (status, _) = invoke(
        case.router.clone(),
        request("GET", &invalid_output, &case.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let restored_id = Uuid::new_v4();
    let mut restore = body.clone();
    restore["disposition"] = json!("USE");
    restore["rationale"] = json!("Revisit the note as a qualified secondary lead.");
    let preview_after = case.case_request(&preview_path, None).await;
    restore["expected_review_sha256"] = preview_after["review_sha256"].clone();
    restore["expected_route_state"] = preview_after["expected_route_state"].clone();
    assert_eq!(
        restore["expected_route_state"],
        json!({"state":"DECISION","event_id":suspension})
    );
    let restored = case
        .case_request(&format!("{route_use}/{restored_id}"), Some(restore))
        .await;
    assert_eq!(
        case.case_request(&dashboard_path, None).await["reanalysis"]["recommended"],
        false
    );
    let after_restore = case
        .case_request(
            &format!("analysis-snapshots/{accepted}/bff/dashboard"),
            None,
        )
        .await;
    assert_eq!(after_restore["reanalysis"]["recommended"], true);
    let final_snapshot = case.case_request(path, None).await;
    let final_sighting = case_row(
        &final_snapshot,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    assert_eq!(
        final_snapshot["route_use_history"],
        json!([decision, restored["decision"]])
    );
    let (status, replay) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, json!({"decision":decision,"replayed":true}));
    let (status, _) = invoke(
        case.router.clone(),
        request(
            "POST",
            &format!("{base}/{route_use}/{}", Uuid::new_v4()),
            &case.token,
            Some(body),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let first = case.case_request(&format!("{catalog}?limit=1"), None).await;
    assert_eq!(first["records"], json!([restored["decision"]]));
    assert_eq!(first["next_before"], json!(restored_id));
    let second = case
        .case_request(&format!("{catalog}?limit=1&before={restored_id}"), None)
        .await;
    assert_eq!(second["records"], json!([decision]));
    assert_eq!(second["next_before"], Value::Null);
    let oldest = case
        .case_request(&format!("{catalog}/{suspension}"), None)
        .await;
    assert_eq!(&oldest["decision"], decision);
    assert_eq!(oldest["next_event_id"], json!(restored_id));
    let latest = case
        .case_request(&format!("{catalog}/{restored_id}"), None)
        .await;
    assert_eq!(latest["previous_event_id"], json!(suspension));
    assert_eq!(latest["next_event_id"], Value::Null);
    let author = decision["recorded_by"].as_str().unwrap();
    let filter = format!(
        "{catalog}?argument_id={note_argument}&grounding_set_id={owen_route}&recorded_by={author}&basis_kind=ARTIFACT_DEPENDENCE&disposition=SUSPEND"
    );
    assert_eq!(
        case.case_request(&filter, None).await["records"],
        json!([decision])
    );
    assert_eq!(
        case.case_request(&format!("{filter}&latest_only=true"), None)
            .await["records"],
        json!([])
    );
    for (suffix, expected) in [
        (
            format!("?grounding_set_id={owen_route}"),
            StatusCode::BAD_REQUEST,
        ),
        (format!("?before={}", Uuid::new_v4()), StatusCode::NOT_FOUND),
        ("?limit=101".into(), StatusCode::BAD_REQUEST),
    ] {
        let (status, _) = invoke(
            case.router.clone(),
            request("GET", &format!("{base}/{catalog}{suffix}"), &reader, None),
        )
        .await;
        assert_eq!(status, expected);
    }
    let old_head = case
        .case_request(
            &format!("{filter}&latest_only=true&as_of_event_id={suspension}"),
            None,
        )
        .await;
    assert_eq!(old_head["records"], json!([decision]));
    let compact = case.case_request(
        &format!("{catalog}?basis_kind=ARTIFACT_DEPENDENCE&basis_id={relationship}&disposition=SUSPEND&include_basis=false"),None).await;
    assert_eq!(compact["records"].as_array().unwrap().len(), 1);
    let mut without_basis = decision.clone();
    without_basis["basis"] = Value::Null;
    assert_eq!(compact["records"][0], without_basis);
    assert_eq!(final_sighting["non_suspended_supporting_routes"], *active);
    assert_eq!(
        final_sighting["artifact_dependence_reviews"],
        after_sighting["artifact_dependence_reviews"]
    );

    let active_preview = case.case_request(&preview_path, None).await;
    let incoming = json!({
        "argument_id":note_argument,"grounding_set_id":owen_route,"relationship_id":relationship,
        "disposition":"SUSPEND","rationale":"Record the review from one investigator session.",
        "expected_review_sha256":active_preview["review_sha256"],
        "expected_route_state":active_preview["expected_route_state"]
    });
    let first_id = Uuid::new_v4();
    let second_id = Uuid::new_v4();
    let first_uri = format!("{base}/{route_use}/{first_id}");
    let second_uri = format!("{base}/{route_use}/{second_id}");
    let (first, second) = tokio::join!(
        invoke(
            case.router.clone(),
            request("POST", &first_uri, &case.token, Some(incoming.clone()))
        ),
        invoke(
            case.router.clone(),
            request("POST", &second_uri, &case.token, Some(incoming.clone()))
        ),
    );
    let mut statuses = [first.0.as_u16(), second.0.as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409], "{first:?} {second:?}");
    assert_eq!(
        case.case_request(&format!("{catalog}?limit=10"), None)
            .await["records"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let latest_suspension = if first.0 == StatusCode::CREATED {
        first_id
    } else {
        second_id
    };
    let while_active = case.case_request(&preview_path, None).await;
    case.case_request(
        &format!("artifact-relationships/{relationship}/withdraw"),
        Some(json!({
            "available_on":"2026-11-24","rationale":"Owen disputes the preliminary attribution."
        })),
    )
    .await;
    let candidates = format!(
        "epistemic/artifact-dependence-review/reconsiderable-suspensions?relationship_id={relationship}&limit=1"
    );
    let result = case.case_request(&candidates, None).await;
    assert_eq!(
        result["records"],
        json!([{"argument_id":note_argument,"grounding_set_id":owen_route,"suspension_event_id":latest_suspension}])
    );
    assert_eq!(result["next_after"], Value::Null);
    let beyond = case
        .case_request(
            &format!(
                "{candidates}&after_argument_id={note_argument}&after_grounding_set_id={owen_route}"
            ),
            None,
        )
        .await;
    assert_eq!(beyond["records"], json!([]));
    let withdrawn = case.case_request(&preview_path, None).await;
    assert_eq!(withdrawn["allowed_dispositions"], json!(["USE"]));
    assert_eq!(
        withdrawn["basis"]["prior_suspension_event_id"],
        json!(latest_suspension)
    );
    assert_eq!(
        withdrawn["basis"]["withdrawn_relationships"][0]["relationship_id"],
        json!(relationship)
    );
    assert_eq!(
        withdrawn["expected_route_state"],
        while_active["expected_route_state"]
    );

    let mut restore = incoming;
    restore["disposition"] = json!("USE");
    restore["expected_route_state"] = withdrawn["expected_route_state"].clone();
    restore["expected_review_sha256"] = while_active["review_sha256"].clone();
    let event = Uuid::new_v4();
    let stale_restore = format!("{base}/{route_use}/{event}");
    let (status, result) = invoke(
        case.router.clone(),
        request("POST", &stale_restore, &case.token, Some(restore.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .starts_with("artifact dependence review changed")
    );
    restore["expected_review_sha256"] = withdrawn["review_sha256"].clone();
    let resumed = case
        .case_request(&format!("{route_use}/{event}"), Some(restore))
        .await;
    assert_eq!(resumed["decision"]["basis"]["result"], withdrawn["basis"]);
    assert_eq!(
        case.case_request(&candidates, None).await["records"],
        json!([])
    );
}

struct DependenceSynthesis {
    usable: [(Uuid, Uuid); 3],
    suspended: (Uuid, Uuid),
    refused: Uuid,
}

impl niccolo_evidence::model_adapter::ReasoningModel for DependenceSynthesis {
    fn provider(&self) -> &str {
        "alder-bend-fixture"
    }
    fn model(&self) -> &str {
        "artifact-dependence-replay"
    }

    fn invoke<'a>(
        &'a self,
        request: &'a niccolo_evidence::model_adapter::ModelRequest,
    ) -> niccolo_evidence::model_adapter::ModelFuture<'a> {
        use niccolo_evidence::model_adapter::{DeterministicModel, ModelResponse};
        Box::pin(async move {
            if request.purpose != "SYNTHESIZE" {
                let fallback = DeterministicModel::new(self.provider(), self.model())?;
                return fallback.invoke(request).await;
            }
            let sighting = Uuid::new_v4();
            let intake = Uuid::new_v4();
            let [
                (claire_arg, claire_route),
                (camera_arg, camera_route),
                (filing_arg, filing_route),
            ] = self.usable;
            let mut links = vec![
                json!({"claim_id":sighting, "argument_id":claire_arg, "grounding_set_id":claire_route}),
                json!({"claim_id":sighting, "argument_id":camera_arg, "grounding_set_id":camera_route}),
                json!({"claim_id":intake, "argument_id":filing_arg, "grounding_set_id":filing_route}),
            ];
            if request.input["analysis_id"] == json!(self.refused) {
                links.push(json!({"claim_id":sighting, "argument_id":self.suspended.0, "grounding_set_id":self.suspended.1}));
            }
            Ok(ModelResponse {
                value: json!({"purpose":"SYNTHESIZE", "status":"ok", "niccolo_artifact":{
                    "answer_text":"Claire and the camera description support the sighting. Owen's note records the lead.",
                    "coverage_note":"Alder Bend source-dependence replay.",
                    "claims":[
                        {"claim_id":sighting, "ordinal":1, "kind":"OBSERVATION", "text":"Claire and the camera description support the sighting."},
                        {"claim_id":intake, "ordinal":2, "kind":"OBSERVATION", "text":"Owen's note records the lead."}
                    ],
                    "workbench_support_links":links
                }}),
                prompt_tokens: Some(8),
                completion_tokens: Some(5),
                effective_provider: None,
                effective_model: None,
                fallback_used: false,
            })
        })
    }
}

async fn cross_case_freeze(case: &Setup, parent: Option<Uuid>) -> Uuid {
    let analysis = Uuid::new_v4();
    case.case_request(
        &format!("analysis-snapshots/{analysis}"),
        Some(json!({
            "goal":"Freeze the sources known to this investigation at this stage.",
            "reanalysis_of":parent
        })),
    )
    .await;
    analysis
}

async fn cross_case_packet(case: &Setup, analysis: Uuid) -> reasoning_packet::ReasoningPacket {
    let digest = authz::credential_digest(&case.token).unwrap();
    authz::with_auth_digest(
        digest,
        reasoning_packet::build(
            &case.service,
            AnalysisScope {
                workspace: case.workspace,
                situation: case.situation,
                analysis,
            },
        ),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn alder_bend_limits_derivation_to_the_passages_about_timing() {
    let mut case =
        setup_with_focus("Distinguish who saw truck 07 from where the time came from.").await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        case.service = PgPoolOptions::new().connect(&url).await.unwrap();
        case.router = api::router(case.service.clone());
    }
    let owen = Uuid::new_v4();
    let claire = Uuid::new_v4();
    for (artifact, label) in [(owen, "Owen's note"), (claire, "Claire's statement")] {
        case.case_request(
            &format!("artifacts/{artifact}"),
            Some(json!({
                "artifact_type":"MANUAL_RECORD", "label":label
            })),
        )
        .await;
    }
    let owen_presence = case
        .case_node(
            "PROPOSITION",
            "Owen says he saw truck 07 behind the pharmacy.",
            "Owen records what he saw himself that evening.",
        )
        .await;
    let owen_time = case
        .case_node(
            "PROPOSITION",
            "Owen's note puts the sighting at about 21:20.",
            "The source of the time is being checked.",
        )
        .await;
    let claire_presence = case
        .case_node(
            "PROPOSITION",
            "Claire says she saw truck 07 behind the pharmacy.",
            "Claire describes her view from a window.",
        )
        .await;
    let claire_time = case
        .case_node(
            "PROPOSITION",
            "Claire estimates seeing truck 07 there around 21:20.",
            "Claire estimates the time of her own sighting.",
        )
        .await;
    let owen_presence_rep = Uuid::new_v4();
    let owen_time_rep = Uuid::new_v4();
    let claire_presence_rep = Uuid::new_v4();
    let claire_time_rep = Uuid::new_v4();
    for (artifact, representation, object, scope, content) in [
        (
            owen,
            owen_presence_rep,
            owen_presence,
            "First paragraph",
            "I saw truck 07 behind the pharmacy during my rounds.",
        ),
        (
            owen,
            owen_time_rep,
            owen_time,
            "Second paragraph",
            "The sighting was around 21:20.",
        ),
        (
            claire,
            claire_presence_rep,
            claire_presence,
            "First answer",
            "From the window I saw truck 07 behind the pharmacy.",
        ),
        (
            claire,
            claire_time_rep,
            claire_time,
            "Second answer",
            "It was around 21:20 when I saw it there.",
        ),
    ] {
        case.case_request(
            &format!("artifacts/{artifact}/representations/{representation}"),
            Some(json!({
                "representation_type":"HUMAN_TRANSCRIPTION", "producer_type":"USER",
                "scope_locator":scope, "content":content, "completeness_status":"PARTIAL"
            })),
        )
        .await;
        case.case_request(
            &format!("epistemic/objects/{object}/artifact-provenance/{representation}"),
            Some(json!({
                "rationale":"This passage supports the attributed proposition."
            })),
        )
        .await;
    }
    let presence = case
        .case_node(
            "FINDING",
            "Truck 07 was behind the pharmacy that evening.",
            "Assess the reported location with the time left open.",
        )
        .await;
    let timing = case
        .case_node(
            "FINDING",
            "Truck 07 was behind the pharmacy around 21:20.",
            "Assess the narrower reported time.",
        )
        .await;
    let presence_argument = case
        .case_argument(presence, "Evaluate each basis for physical presence.")
        .await;
    let timing_argument = case
        .case_argument(timing, "Evaluate each basis for the reported time.")
        .await;
    let owen_location_route = case
        .case_ground(
            presence_argument,
            &[owen_presence],
            "Owen's own observation.",
        )
        .await;
    let claire_location_route = case
        .case_ground(
            presence_argument,
            &[claire_presence],
            "Claire's own observation.",
        )
        .await;
    case.case_ground(
        presence_argument,
        &[claire_time],
        "The timed account also places the truck there.",
    )
    .await;
    let owen_timing_route = case
        .case_ground(
            timing_argument,
            &[owen_time],
            "The time shown in Owen's note.",
        )
        .await;
    let claire_timing_route = case
        .case_ground(
            timing_argument,
            &[claire_time],
            "Claire's own estimate of the time.",
        )
        .await;
    case.case_ground(
        timing_argument,
        &[claire_presence],
        "Presence alone gives partial support to the timed claim.",
    )
    .await;

    let original = cross_case_freeze(&case, None).await;
    let scope = json!({
        "subject_artifact_id":owen, "object_artifact_id":claire,
        "subject_representation_id":owen_time_rep, "object_representation_id":claire_time_rep,
        "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
        "qualification":"Owen confirms that Claire's estimate supplied the time in the second paragraph."
    });
    let relationship = Uuid::new_v4();
    let path = format!("artifact-relationships/{relationship}");
    let base = format!(
        "/v1/workspaces/{}/situations/{}",
        case.workspace, case.situation
    );
    let uri = format!("{base}/{path}");
    let mut wrong_artifact = scope.clone();
    wrong_artifact["subject_representation_id"] = json!(claire_time_rep);
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(wrong_artifact)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    case.case_request(&path, Some(scope.clone())).await;
    let (status, repeated) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(scope)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(repeated["replayed"], true);
    let changed = json!({
        "subject_artifact_id":owen, "object_artifact_id":claire,
        "subject_representation_id":owen_presence_rep, "object_representation_id":claire_time_rep,
        "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
        "qualification":"Owen confirms that Claire's estimate supplied the time in the second paragraph."
    });
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(changed)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let catalog = case.case_request("artifacts", None).await;
    let registered = case_row(&catalog, "relationships", "relationship_id", relationship);
    assert_eq!(
        registered["subject_representation_id"],
        json!(owen_time_rep)
    );
    assert_eq!(
        registered["object_representation_id"],
        json!(claire_time_rep)
    );
    let workbench = case.case_request("epistemic/workbench", None).await;
    let location = case_row(
        &workbench,
        "reasoning_diagnostics",
        "conclusion_object_id",
        presence,
    );
    assert_eq!(location["artifact_dependence_reviews"], json!([]));
    for route in [owen_location_route, claire_location_route] {
        case_row(
            location,
            "non_suspended_supporting_routes",
            "grounding_set_id",
            route,
        );
    }
    let timed = case_row(
        &workbench,
        "reasoning_diagnostics",
        "conclusion_object_id",
        timing,
    );
    let review = case_row(
        timed,
        "artifact_dependence_reviews",
        "relationship_id",
        relationship,
    );
    assert_eq!(review["derived_representation_id"], json!(owen_time_rep));
    assert_eq!(review["source_representation_id"], json!(claire_time_rep));
    assert_eq!(
        review["routes_to_review"],
        json!([{"argument_id":timing_argument, "grounding_set_id":owen_timing_route}])
    );
    assert_eq!(
        review["source_routes"],
        json!([{"argument_id":timing_argument, "grounding_set_id":claire_timing_route}])
    );

    let revised = cross_case_freeze(&case, Some(original)).await;
    assert!(
        cross_case_packet(&case, original)
            .await
            .frozen_input
            .artifact_relationships
            .is_empty()
    );
    let packet = cross_case_packet(&case, revised).await.frozen_input;
    assert_eq!(packet.artifact_relationships.len(), 1);
    let entry = &packet.artifact_relationships[0];
    assert_eq!(entry.relationship_id, relationship);
    assert_eq!(entry.subject_representation_id, Some(owen_time_rep));
    assert_eq!(entry.object_representation_id, Some(claire_time_rep));
    assert!(!entry.relationship_is_verified);

    let decision = Uuid::new_v4();
    let decision_path = format!("epistemic/artifact-dependence-review/route-use/{decision}");
    let mut choice = json!({
        "relationship_id":relationship, "argument_id":presence_argument,
        "grounding_set_id":owen_location_route, "disposition":"SUSPEND",
        "rationale":"Review the route tied to the copied time."
    });
    let decision_uri = format!("{base}/{decision_path}");
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &decision_uri, &case.token, Some(choice.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    choice["argument_id"] = json!(timing_argument);
    choice["grounding_set_id"] = json!(owen_timing_route);
    let result = case.case_request(&decision_path, Some(choice)).await;
    assert_eq!(result["decision"]["basis"]["result"]["review"], *review);
    let after = case.case_request("epistemic/workbench", None).await;
    assert_eq!(
        case_row(
            &after,
            "reasoning_diagnostics",
            "conclusion_object_id",
            presence
        ),
        location
    );
    let after_timing = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        timing,
    );
    assert_eq!(
        case_row(
            after_timing,
            "routes",
            "grounding_set_id",
            owen_timing_route
        )["suspended_by_decision_id"],
        json!(decision)
    );
}

#[tokio::test]
async fn alder_bend_follows_derivation_through_the_same_intermediate_passage() {
    let mut case =
        setup_with_focus("Does the audit summary independently support the sighting time?").await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        case.service = PgPoolOptions::new().connect(&url).await.unwrap();
        case.router = api::router(case.service.clone());
    }
    let claire = Uuid::new_v4();
    let owen = Uuid::new_v4();
    let ruth = Uuid::new_v4();
    for (artifact, label) in [
        (claire, "Claire's statement"),
        (owen, "Owen's note"),
        (ruth, "Ruth's audit summary"),
    ] {
        case.case_request(
            &format!("artifacts/{artifact}"),
            Some(json!({"artifact_type":"MANUAL_RECORD", "label":label})),
        )
        .await;
    }
    let claire_claim = case
        .case_node(
            "PROPOSITION",
            "Claire estimates the sighting at 21:20.",
            "A direct report from Claire.",
        )
        .await;
    let ruth_claim = case
        .case_node(
            "PROPOSITION",
            "Ruth's summary also places the sighting at about 21:20.",
            "Check the origin of the reported time.",
        )
        .await;
    let claire_time = Uuid::new_v4();
    let owen_time = Uuid::new_v4();
    let owen_other = Uuid::new_v4();
    let ruth_time = Uuid::new_v4();
    for (artifact, representation, object, scope, content) in [
        (
            claire,
            claire_time,
            Some(claire_claim),
            "Time estimate",
            "I saw truck 07 around 21:20.",
        ),
        (
            owen,
            owen_time,
            None,
            "Second paragraph",
            "Estimated sighting time from Claire: 21:20.",
        ),
        (
            owen,
            owen_other,
            None,
            "First paragraph",
            "Truck 07 was assigned to the afternoon shift.",
        ),
        (
            ruth,
            ruth_time,
            Some(ruth_claim),
            "Timeline entry",
            "Truck 07 was sighted around 21:20.",
        ),
    ] {
        case.case_request(
            &format!("artifacts/{artifact}/representations/{representation}"),
            Some(json!({
                "representation_type":"HUMAN_TRANSCRIPTION", "producer_type":"USER",
                "scope_locator":scope, "content":content, "completeness_status":"PARTIAL"
            })),
        )
        .await;
        if let Some(object) = object {
            case.case_request(
                &format!("epistemic/objects/{object}/artifact-provenance/{representation}"),
                Some(json!({
                    "rationale":"The cited passage records this attributed statement."
                })),
            )
            .await;
        }
    }
    let sighting = case
        .case_node(
            "FINDING",
            "Truck 07 was seen around 21:20.",
            "Assess the basis for the time.",
        )
        .await;
    let argument = case
        .case_argument(sighting, "Compare the witness statement and audit summary.")
        .await;
    let claire_route = case
        .case_ground(argument, &[claire_claim], "Claire's estimate.")
        .await;
    let ruth_route = case
        .case_ground(argument, &[ruth_claim], "Ruth's timeline entry.")
        .await;

    let earlier_leg = Uuid::new_v4();
    const OWEN_QUALIFICATION: &str = "Owen transcribed the time Claire supplied.";
    case.case_request(
        &format!("artifact-relationships/{earlier_leg}"),
        Some(json!({
            "subject_artifact_id":owen, "subject_representation_id":owen_time,
            "object_artifact_id":claire, "object_representation_id":claire_time,
            "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM", "qualification":OWEN_QUALIFICATION
        })),
    )
    .await;
    let mismatched_leg = Uuid::new_v4();
    let unscoped_leg = Uuid::new_v4();
    for (relationship, scope) in [(mismatched_leg, Some(owen_other)), (unscoped_leg, None)] {
        case.case_request(
            &format!("artifact-relationships/{relationship}"),
            Some(json!({
                "subject_artifact_id":ruth, "subject_representation_id":ruth_time,
                "object_artifact_id":owen, "object_representation_id":scope,
                "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
                "qualification":"Preliminary attribution for comparison."
            })),
        )
        .await;
    }
    let previous = cross_case_freeze(&case, None).await;
    let before = case.case_request("epistemic/workbench", None).await;
    let before_sighting = case_row(
        &before,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    assert_eq!(before_sighting["artifact_dependence_reviews"], json!([]));

    let later_leg = Uuid::new_v4();
    const RUTH_QUALIFICATION: &str =
        "Ruth copied the time from the second paragraph of Owen's note.";
    case.case_request(
        &format!("artifact-relationships/{later_leg}"),
        Some(json!({
            "subject_artifact_id":ruth, "subject_representation_id":ruth_time,
            "object_artifact_id":owen, "object_representation_id":owen_time,
            "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM", "qualification":RUTH_QUALIFICATION
        })),
    )
    .await;
    let after = case.case_request("epistemic/workbench", None).await;
    let after_sighting = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    assert_eq!(
        after_sighting["non_suspended_supporting_routes"],
        before_sighting["non_suspended_supporting_routes"]
    );
    assert_eq!(
        after_sighting["artifact_dependence_reviews"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let review = case_row(
        after_sighting,
        "artifact_dependence_reviews",
        "relationship_id",
        later_leg,
    );
    assert_eq!(review["derived_representation_id"], json!(ruth_time));
    assert_eq!(review["source_representation_id"], json!(claire_time));
    assert_eq!(review["qualification"], RUTH_QUALIFICATION);
    assert_eq!(review["via"]["relationship_id"], json!(earlier_leg));
    assert_eq!(review["via"]["representation_id"], json!(owen_time));
    assert_eq!(review["via"]["artifact_label"], "Owen's note");
    assert_eq!(review["via"]["scope_locator"], "Second paragraph");
    assert_eq!(review["via"]["qualification"], OWEN_QUALIFICATION);
    assert_eq!(
        review["routes_to_review"],
        json!([{"argument_id":argument, "grounding_set_id":ruth_route}])
    );
    assert_eq!(
        review["source_routes"],
        json!([{"argument_id":argument, "grounding_set_id":claire_route}])
    );

    let revised = cross_case_freeze(&case, Some(previous)).await;
    let archived = cross_case_packet(&case, previous)
        .await
        .frozen_input
        .artifact_relationships;
    let current = cross_case_packet(&case, revised)
        .await
        .frozen_input
        .artifact_relationships;
    assert_eq!(archived.len(), 3);
    assert_eq!(current.len(), 4);
    assert!(
        archived
            .iter()
            .all(|link| link.relationship_id != later_leg)
    );
    let origin_link = current
        .iter()
        .find(|link| link.relationship_id == earlier_leg)
        .unwrap();
    let copied_link = current
        .iter()
        .find(|link| link.relationship_id == later_leg)
        .unwrap();
    assert_eq!(
        origin_link.subject_representation_id,
        copied_link.object_representation_id
    );

    let event = Uuid::new_v4();
    let path = format!("epistemic/artifact-dependence-review/route-use/{event}");
    let uri = format!(
        "/v1/workspaces/{}/situations/{}/{path}",
        case.workspace, case.situation
    );
    let mut decision = json!({
        "relationship_id":later_leg, "argument_id":argument, "grounding_set_id":ruth_route,
        "disposition":"SUSPEND", "rationale":"Ruth's copy repeats Claire's reported time through Owen."
    });
    let (status, _) = invoke(
        case.router.clone(),
        request("POST", &uri, &case.token, Some(decision.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    decision["via_relationship_id"] = json!(earlier_leg);
    let saved = case.case_request(&path, Some(decision)).await;
    assert_eq!(
        saved["decision"]["basis"]["input"]["via_relationship_id"],
        json!(earlier_leg)
    );
    assert_eq!(saved["decision"]["basis"]["result"]["review"], *review);
    let reviewed = case.case_request("epistemic/workbench", None).await;
    let reviewed_sighting = case_row(
        &reviewed,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    assert_eq!(
        reviewed_sighting["non_suspended_supporting_routes"],
        review["source_routes"]
    );
}

#[tokio::test]
async fn alder_bend_flags_distinct_copies_of_an_uncited_source_passage() {
    let mut case = setup_with_focus(
        "Do the police and audit reports independently support the sighting time?",
    )
    .await;
    if let Ok(url) = std::env::var("NICCOLO_PG_SECURE_URL") {
        case.service = PgPoolOptions::new().connect(&url).await.unwrap();
        case.router = api::router(case.service.clone());
    }
    let claire = Uuid::new_v4();
    let owen = Uuid::new_v4();
    let ruth = Uuid::new_v4();
    for (artifact, label) in [
        (claire, "Claire's interview"),
        (owen, "Owen's case note"),
        (ruth, "Ruth's audit summary"),
    ] {
        case.case_request(
            &format!("artifacts/{artifact}"),
            Some(json!({"artifact_type":"MANUAL_RECORD", "label":label})),
        )
        .await;
    }
    let owen_report = case
        .case_node(
            "PROPOSITION",
            "Owen's note gives 21:20 as the sighting time.",
            "Police file entry.",
        )
        .await;
    let ruth_report = case
        .case_node(
            "PROPOSITION",
            "Ruth's summary gives 21:20 as the sighting time.",
            "Audit file entry.",
        )
        .await;
    let claire_time = Uuid::new_v4();
    let claire_other = Uuid::new_v4();
    let owen_time = Uuid::new_v4();
    let ruth_time = Uuid::new_v4();
    for (artifact, representation, object, scope, content) in [
        (
            claire,
            claire_time,
            None,
            "Second answer",
            "I saw truck 07 around 21:20.",
        ),
        (
            claire,
            claire_other,
            None,
            "First answer",
            "I was able to see the rear lot from the window.",
        ),
        (
            owen,
            owen_time,
            Some(owen_report),
            "Timeline paragraph",
            "Approximate sighting: 21:20.",
        ),
        (
            ruth,
            ruth_time,
            Some(ruth_report),
            "Sighting row",
            "Truck 07 was seen around 21:20.",
        ),
    ] {
        case.case_request(
            &format!("artifacts/{artifact}/representations/{representation}"),
            Some(json!({
                "representation_type":"HUMAN_TRANSCRIPTION", "producer_type":"USER",
                "scope_locator":scope, "content":content, "completeness_status":"PARTIAL"
            })),
        )
        .await;
        if let Some(object) = object {
            case.case_request(
                &format!("epistemic/objects/{object}/artifact-provenance/{representation}"),
                Some(json!({
                    "rationale":"The passage supplies this attributed statement."
                })),
            )
            .await;
        }
    }
    let sighting = case
        .case_node(
            "FINDING",
            "Truck 07 was seen around 21:20.",
            "The two provisional leads agree on time.",
        )
        .await;
    let argument = case
        .case_argument(sighting, "Compare the two contemporaneous records.")
        .await;
    let owen_route = case
        .case_ground(argument, &[owen_report], "Owen's timeline entry.")
        .await;
    let ruth_route = case
        .case_ground(argument, &[ruth_report], "Ruth's sighting row.")
        .await;
    let combined = case
        .case_node(
            "FINDING",
            "Both files record a sighting around 21:20.",
            "The paired entries jointly support this documentary claim.",
        )
        .await;
    let combined_argument = case
        .case_argument(combined, "Assess what appears across both files.")
        .await;
    case.case_ground(
        combined_argument,
        &[owen_report, ruth_report],
        "The two entries appear together in one route.",
    )
    .await;

    let police_relation = Uuid::new_v4();
    let other_passage = Uuid::new_v4();
    let audit_relation = Uuid::new_v4();
    for (id, artifact, derived, origin, qualification) in [
        (
            police_relation,
            owen,
            owen_time,
            claire_time,
            "Owen copied the time directly from Claire's second answer.",
        ),
        (
            other_passage,
            ruth,
            ruth_time,
            claire_other,
            "The initial audit cross-reference points to Claire's first answer.",
        ),
    ] {
        case.case_request(
            &format!("artifact-relationships/{id}"),
            Some(json!({
                "subject_artifact_id":artifact, "subject_representation_id":derived,
                "object_artifact_id":claire, "object_representation_id":origin,
                "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM", "qualification":qualification
            })),
        )
        .await;
    }
    let previous = cross_case_freeze(&case, None).await;
    let before = case.case_request("epistemic/workbench", None).await;
    let prior = case_row(
        &before,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    assert_eq!(prior["shared_artifact_origins"], json!([]));
    let previous_dashboard = format!("analysis-snapshots/{previous}/bff/dashboard");
    assert_eq!(
        case.case_request(&previous_dashboard, None).await["reanalysis"]["recommended"],
        false
    );

    case.case_request(
        &format!("artifact-relationships/{audit_relation}"),
        Some(json!({
            "subject_artifact_id":ruth, "subject_representation_id":ruth_time,
            "object_artifact_id":claire, "object_representation_id":claire_time,
            "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM",
            "qualification":"Ruth confirms she copied the time from Claire's second answer."
        })),
    )
    .await;
    let after = case.case_request("epistemic/workbench", None).await;
    let current = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        sighting,
    );
    assert_eq!(current["artifact_dependence_reviews"], json!([]));
    assert_eq!(
        current["non_suspended_supporting_routes"],
        prior["non_suspended_supporting_routes"]
    );
    assert_eq!(after["route_use_history"], before["route_use_history"]);
    assert_eq!(
        current["shared_artifact_origins"].as_array().unwrap().len(),
        1
    );
    let origin = case_row(
        current,
        "shared_artifact_origins",
        "source_representation_id",
        claire_time,
    );
    assert_eq!(origin["source_artifact_id"], json!(claire));
    assert_eq!(origin["source_artifact_label"], "Claire's interview");
    assert_eq!(origin["source_scope_locator"], "Second answer");
    assert_eq!(origin["derivations"].as_array().unwrap().len(), 2);
    for (id, representation, route) in [
        (police_relation, owen_time, owen_route),
        (audit_relation, ruth_time, ruth_route),
    ] {
        let copy = case_row(origin, "derivations", "relationship_id", id);
        assert_eq!(copy["derived_representation_id"], json!(representation));
        assert_eq!(
            copy["routes_to_review"],
            json!([{"argument_id":argument, "grounding_set_id":route}])
        );
    }
    let joint = case_row(
        &after,
        "reasoning_diagnostics",
        "conclusion_object_id",
        combined,
    );
    assert_eq!(joint["shared_artifact_origins"], json!([]));

    let advice = case.case_request(&previous_dashboard, None).await;
    let advice = &advice["reanalysis"];
    assert_eq!(advice["recommended"], true);
    assert_eq!(advice["human_approval_required"], true);
    assert_eq!(advice["recommendation_starts_analysis"], false);
    assert_eq!(
        advice["reasons"],
        json!(["Common origins newly recorded for frozen Workbench support (1)"])
    );

    let origin_delta = case
        .case_request(&format!("analysis-snapshots/{previous}/delta"), None)
        .await;
    assert_eq!(origin_delta["shared_origin_comparison_is_partial"], false);
    assert_eq!(origin_delta["newly_recorded_shared_origin_count"], 1);
    let origin = &origin_delta["newly_recorded_shared_origins"][0];
    assert_eq!(origin["source_artifact_id"], json!(claire));
    assert_eq!(origin["source_representation_id"], json!(claire_time));
    let mut expected = [owen_route, ruth_route];
    expected.sort_unstable();
    assert_eq!(
        origin["matching_frozen_routes"],
        json!([
            {"argument_id":argument,"grounding_set_id":expected[0]},
            {"argument_id":argument,"grounding_set_id":expected[1]}
        ])
    );
    let revised = cross_case_freeze(&case, Some(previous)).await;
    assert_eq!(
        case.case_request(&format!("analysis-snapshots/{revised}/bff/dashboard"), None)
            .await["reanalysis"]["recommended"],
        false
    );
    let archived_input = cross_case_packet(&case, previous).await.frozen_input;
    let reconsidered_input = cross_case_packet(&case, revised).await.frozen_input;
    let archived = archived_input.artifact_relationships;
    let reconsidered = reconsidered_input.artifact_relationships;
    assert!(
        archived
            .iter()
            .all(|link| link.relationship_id != audit_relation)
    );
    assert_eq!(
        reconsidered
            .iter()
            .filter(|link| link.object_representation_id == Some(claire_time))
            .count(),
        2
    );
    assert!(
        archived_input
            .workbench_support
            .unwrap()
            .shared_artifact_origins
            .is_empty()
    );
    let basis = reconsidered_input.workbench_support.unwrap();
    assert!(!basis.shared_artifact_origins_truncated);
    assert_eq!(basis.shared_artifact_origins.len(), 1);
    let representation_history =
        format!("artifacts/{claire}/representations/{claire_time}/analysis-history");
    let history = case.case_request(&representation_history, None).await;
    assert_eq!(history["representation_id"], json!(claire_time));
    assert_eq!(history["records"].as_array().unwrap().len(), 2);
    assert_eq!(history["records"][0]["analysis_id"], json!(revised));
    assert_eq!(
        history["records"][0]["common_origin_conclusion_ids"],
        json!([sighting])
    );
    assert_eq!(history["records"][0]["ground_routes"], json!([]));
    assert_eq!(history["records"][1]["analysis_id"], json!(previous));
    assert_eq!(
        history["records"][1]["common_origin_conclusion_ids"],
        json!([])
    );
    let origins = case
        .case_request(
            &format!("{representation_history}?common_origin=true&grounded=false"),
            None,
        )
        .await;
    assert_eq!(origins["records"], json!([history["records"][0]]));
    let paged = case
        .case_request(&format!("{representation_history}?limit=1"), None)
        .await;
    assert_eq!(paged["next_before"], json!(revised));
    assert_eq!(paged["records"], json!([history["records"][0]]));
    let older = case
        .case_request(
            &format!("{representation_history}?limit=1&before={revised}"),
            None,
        )
        .await;
    assert_eq!(older["records"], json!([history["records"][1]]));
    assert_eq!(older["next_before"], Value::Null);
    let wrong = format!(
        "/v1/workspaces/{}/situations/{}/artifacts/{owen}/representations/{claire_time}/analysis-history",
        case.workspace, case.situation
    );
    assert_eq!(
        invoke(
            case.router.clone(),
            request("GET", &wrong, &case.token, None)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let frozen = &basis.shared_artifact_origins[0];
    assert_eq!(frozen.conclusion_object_id, sighting);
    assert_eq!(frozen.source_artifact_id, claire);
    assert_eq!(frozen.source_representation_id, claire_time);
    assert_eq!(frozen.source_scope_locator, "Second answer");
    assert_eq!(frozen.derivations.len(), 2);
    for (id, route) in [(police_relation, owen_route), (audit_relation, ruth_route)] {
        let copy = frozen
            .derivations
            .iter()
            .find(|copy| copy.relationship_id == id)
            .unwrap();
        assert_eq!(
            json!(copy.routes),
            json!([{"argument_id":argument, "grounding_set_id":route}])
        );
        assert!(copy.via_relationship_id.is_none());
    }
    let input = case
        .case_request(
            &format!("analysis-snapshots/{revised}/bff/reasoning-input"),
            None,
        )
        .await;
    assert_eq!(input["workbench_support"], json!(basis));
    assert_eq!(input["source_fragment_count_total"], 0);
    assert_eq!(input["artifact_representation_count_total"], 4);
    assert_eq!(input["artifact_representation_count_included"], 4);
    assert_eq!(
        input["artifact_representation_bytes_included"],
        json!(reconsidered_input.artifact_representation_bytes_included)
    );
    assert_eq!(input["artifact_packet_truncated"], false);
    let difference = case
        .case_request(
            &format!("analysis-snapshots/{revised}/reanalysis-revision"),
            None,
        )
        .await;
    assert_eq!(
        difference["shared_origin_changes"],
        json!({
            "added": basis.shared_artifact_origins, "removed": [], "changed": [], "comparison_is_partial": false
        })
    );
    let original_handoff = case
        .case_request(&format!("analysis-snapshots/{previous}/bff/handoff"), None)
        .await;
    assert!(
        original_handoff["handoff"]
            .get("shared_artifact_origins")
            .is_none()
    );
    let handoff = case
        .case_request(&format!("analysis-snapshots/{revised}/bff/handoff"), None)
        .await;
    assert_eq!(
        handoff["handoff"]["shared_artifact_origins"],
        json!(basis.shared_artifact_origins)
    );
    assert_eq!(handoff["handoff"]["handoff_grants_authority"], false);

    let links = [(argument, owen_route), (argument, ruth_route)];
    case.router = api::router_with_model(
        case.service.clone(),
        std::sync::Arc::new(SharedOriginSynthesis {
            origin: claire_time,
            links,
        }),
    );
    let model_analysis = Uuid::new_v4();
    let base = format!(
        "/v1/workspaces/{}/situations/{}",
        case.workspace, case.situation
    );
    let (status, _, result) = alder_analysis(
        &case,
        &base,
        model_analysis,
        Some(previous),
        "How many recorded origins support the sighting time?",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["operation"]["state"], "SUCCEEDED");
    let output = case
        .case_request(&format!("analysis-snapshots/{model_analysis}/output"), None)
        .await;
    assert_eq!(output["answer_text"], SHARED_ORIGIN_ANSWER);
    let published_links = output["workbench_support_links"].as_array().unwrap();
    assert_eq!(published_links.len(), 2);
    let package = case
        .case_request(
            &format!("analysis-snapshots/{model_analysis}/presentation-package"),
            None,
        )
        .await;
    let files = &package["files"];
    let support_path = "data/workbench_support.json";
    let support_json = files[support_path].as_str().unwrap();
    let exported: Value = serde_json::from_str(support_json).unwrap();
    assert_eq!(exported["analysis_id"], json!(model_analysis));
    assert_eq!(exported["support"]["citations"], json!(published_links));
    assert_eq!(
        exported["support"]["shared_artifact_origins"],
        json!(basis.shared_artifact_origins)
    );
    assert!(exported["support"].get("routes").is_none());
    let checksums: Value =
        serde_json::from_str(files["SHA256SUMS.json"].as_str().unwrap()).unwrap();
    use sha2::{Digest, Sha256};
    assert_eq!(
        checksums[support_path],
        format!("{:x}", Sha256::digest(support_json.as_bytes()))
    );
    for (argument, route) in links {
        assert!(
            published_links
                .iter()
                .any(|link| link["argument_id"] == json!(argument)
                    && link["grounding_set_id"] == json!(route))
        );
    }
    assert_eq!(
        case.case_request(&format!("analysis-snapshots/{revised}/bff/handoff"), None)
            .await["handoff_sha256"],
        handoff["handoff_sha256"]
    );
}

const SHARED_ORIGIN_ANSWER: &str =
    "Owen's note and Ruth's summary both trace the time to Claire's second answer.";

struct SharedOriginSynthesis {
    origin: Uuid,
    links: [(Uuid, Uuid); 2],
}

impl niccolo_evidence::model_adapter::ReasoningModel for SharedOriginSynthesis {
    fn provider(&self) -> &str {
        "alder-bend-fixture"
    }
    fn model(&self) -> &str {
        "shared-origin-replay"
    }

    fn invoke<'a>(
        &'a self,
        request: &'a niccolo_evidence::model_adapter::ModelRequest,
    ) -> niccolo_evidence::model_adapter::ModelFuture<'a> {
        use niccolo_evidence::model_adapter::{DeterministicModel, ModelResponse};
        Box::pin(async move {
            if request.purpose != "SYNTHESIZE" {
                return DeterministicModel::new(self.provider(), self.model())?
                    .invoke(request)
                    .await;
            }
            let basis = &request.input["reasoning_packet"]["frozen_input"]["workbench_support"];
            let origin = case_row(
                basis,
                "shared_artifact_origins",
                "source_representation_id",
                self.origin,
            );
            assert_eq!(origin["derivations"].as_array().unwrap().len(), 2);
            let guidance =
                request.output_contract["niccolo_rules"]["workbench_shared_origin_guidance"]
                    .as_str()
                    .unwrap();
            assert!(guidance.contains("count it once for corroboration"));
            let claim = Uuid::new_v4();
            let links = self.links.map(|(argument, route)| {
                json!({
                    "claim_id":claim, "argument_id":argument, "grounding_set_id":route
                })
            });
            Ok(ModelResponse {
                value: json!({"purpose":"SYNTHESIZE","status":"ok","niccolo_artifact":{
                    "answer_text":SHARED_ORIGIN_ANSWER, "coverage_note":"Recorded derivations point to one origin.",
                    "claims":[{"claim_id":claim,"ordinal":1,"kind":"OBSERVATION","text":SHARED_ORIGIN_ANSWER}],
                    "workbench_support_links":links
                }}),
                prompt_tokens: Some(8),
                completion_tokens: Some(5),
                effective_provider: None,
                effective_model: None,
                fallback_used: false,
            })
        })
    }
}

#[tokio::test]
async fn http_flow_records_human_material_without_accepting_or_reading_artifact_bytes() {
    let setup = setup().await;
    let video = Uuid::new_v4();
    let transcript = Uuid::new_v4();
    let artifact_url = format!(
        "/v1/workspaces/{}/situations/{}/artifacts/{video}",
        setup.workspace, setup.situation
    );
    let artifact_body = json!({
        "artifact_type":"VIDEO",
        "label":"meeting.mp4",
        "declared_mime_type":"video/mp4",
        "declared_byte_length":18000000000_i64,
        "declared_sha256":null
    });
    let (status, created) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &artifact_url,
            &setup.token,
            Some(artifact_body.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["source_bytes_stored"], false);
    assert_eq!(created["artifact_was_inspected"], false);
    assert_eq!(created["parsers_invoked"], false);
    let (status, replay) = invoke(
        setup.router.clone(),
        request("POST", &artifact_url, &setup.token, Some(artifact_body)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["replayed"], true);

    let transcript_url = format!(
        "/v1/workspaces/{}/situations/{}/artifacts/{transcript}",
        setup.workspace, setup.situation
    );
    let (status, _) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &transcript_url,
            &setup.token,
            Some(json!({
                "artifact_type":"TRANSCRIPT_FILE",
                "label":"meeting-transcript.md",
                "declared_mime_type":"text/markdown",
                "declared_byte_length":null,
                "declared_sha256":null
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let reference = Uuid::new_v4();
    let storage_url = format!("{artifact_url}/storage-references/{reference}");
    let (status, storage) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &storage_url,
            &setup.token,
            Some(json!({
                "access_event_id":Uuid::new_v4(),
                "storage_type":"S3",
                "locator":"s3://client-video/meeting.mp4",
                "provider":"AWS",
                "environment_label":"client production",
                "resolver_profile":null,
                "notes":"declared by the user",
                "access_status":"NONE",
                "access_note":"Niccolò has no access"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(storage["locator_was_dereferenced"], false);
    assert_eq!(storage["access_status_is_human_declared"], true);

    let representation = Uuid::new_v4();
    let (status, represented) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &format!("{artifact_url}/representations/{representation}"),
            &setup.token,
            Some(json!({
                "representation_type":"HUMAN_DESCRIPTION",
                "producer_type":"USER",
                "producer_label":"Renato",
                "production_method":"described while watching externally",
                "scope_locator":"00:13:20-00:13:45",
                "content":"João appears to leave the room.",
                "completeness_status":"PARTIAL",
                "epistemic_qualification":"human report",
                "limitations":"bounded interval"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(represented["content_was_explicitly_supplied"], true);
    assert_eq!(represented["artifact_was_parsed"], false);
    assert_eq!(represented["representation_establishes_truth"], false);

    let epistemic = format!(
        "/v1/workspaces/{}/situations/{}/epistemic",
        setup.workspace, setup.situation,
    );
    let object = Uuid::new_v4();
    let object_path = format!("{epistemic}/objects/{object}");
    let (status, _) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &object_path,
            &setup.token,
            Some(json!({
                "kind":"PROPOSITION", "text":"A description suggests that João left the room.",
                "rationale":"Record the attributed statement."
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let link = format!("{object_path}/artifact-provenance/{representation}");
    let rationale = "Scope contains the described departure.";
    for (uri, note, expected) in [
        (link.clone(), rationale, StatusCode::CREATED),
        (link.clone(), rationale, StatusCode::OK),
        (
            link,
            "A different attribution rationale",
            StatusCode::CONFLICT,
        ),
        (
            format!("{object_path}/artifact-provenance/{}", Uuid::new_v4()),
            rationale,
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (status, _) = invoke(
            setup.router.clone(),
            request("POST", &uri, &setup.token, Some(json!({"rationale":note}))),
        )
        .await;
        assert_eq!(status, expected);
    }
    let (status, workbench) = invoke(
        setup.router.clone(),
        request("GET", &format!("{epistemic}/workbench"), &setup.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let provenance = workbench["artifact_provenance"].as_array().unwrap();
    assert_eq!(provenance.len(), 1);
    assert_eq!(provenance[0]["object_id"], object.to_string());
    assert_eq!(provenance[0]["artifact_id"], video.to_string());
    assert_eq!(
        provenance[0]["representation_id"],
        representation.to_string()
    );
    assert_eq!(provenance[0]["scope_locator"], "00:13:20-00:13:45");
    assert_eq!(provenance[0]["qualification"], "human report");
    assert_eq!(provenance[0]["rationale"], rationale);

    let relationship = Uuid::new_v4();
    let (status, related) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &format!(
                "/v1/workspaces/{}/situations/{}/artifact-relationships/{relationship}",
                setup.workspace, setup.situation
            ),
            &setup.token,
            Some(json!({
                "subject_artifact_id":transcript,
                "object_artifact_id":video,
                "relationship_type":"CLAIMED_TO_BE_TRANSCRIPTION_OF",
                "qualification":"declared by the user"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(related["relationship_is_verified"], false);

    let (status, list) = invoke(
        setup.router.clone(),
        request(
            "GET",
            &format!(
                "/v1/workspaces/{}/situations/{}/artifacts",
                setup.workspace, setup.situation
            ),
            &setup.token,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["artifacts"].as_array().unwrap().len(), 2);
    assert_eq!(list["parser_free_mvp"], true);
    assert_eq!(list["source_bytes_accepted"], false);
    assert_eq!(list["locators_dereferenced"], false);
    assert_eq!(list["storage_references"].as_array().unwrap().len(), 1);
    assert_eq!(list["storage_references"][0]["access_status"], "NONE");
    assert_eq!(
        list["storage_references"][0]["locator_was_dereferenced"],
        false
    );
    assert_eq!(list["representations"].as_array().unwrap().len(), 1);
    assert_eq!(
        list["representations"][0]["content_was_explicitly_supplied"],
        true
    );
    assert_eq!(list["representations"][0]["artifact_was_parsed"], false);
    assert_eq!(list["relationships"].as_array().unwrap().len(), 1);
    assert_eq!(list["relationships"][0]["relationship_is_verified"], false);

    let analysis = Uuid::new_v4();
    let (status, frozen) = invoke(
        setup.router,
        request(
            "POST",
            &format!(
                "/v1/workspaces/{}/situations/{}/analysis-snapshots/{analysis}",
                setup.workspace, setup.situation
            ),
            &setup.token,
            Some(json!({"goal":"Compare the human-supplied material"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let digest = authz::credential_digest(&setup.token).unwrap();
    let packet = authz::with_auth_digest(digest, async {
        reasoning_packet::build(
            &setup.service,
            AnalysisScope {
                workspace: setup.workspace,
                situation: setup.situation,
                analysis,
            },
        )
        .await
        .unwrap()
    })
    .await;
    assert_eq!(packet.version, 2);
    assert_eq!(
        packet.frozen_input.revision,
        frozen["input_revision"].as_i64().unwrap()
    );
    assert_eq!(packet.frozen_input.artifacts.len(), 2);
    assert_eq!(packet.frozen_input.artifact_storage_references.len(), 1);
    assert_eq!(packet.frozen_input.artifact_representations.len(), 1);
    assert_eq!(packet.frozen_input.artifact_relationships.len(), 1);
    assert_eq!(packet.frozen_input.artifact_original_bytes_included, 0);
    assert!(!packet.frozen_input.artifact_packet_truncated);
    assert!(
        packet
            .frozen_input
            .artifacts
            .iter()
            .all(|artifact| !artifact.source_bytes_included && !artifact.artifact_was_inspected)
    );
    assert!(
        packet
            .frozen_input
            .artifact_representations
            .iter()
            .all(
                |representation| representation.content_was_explicitly_supplied
                    && !representation.artifact_was_parsed
                    && !representation.representation_establishes_truth
            )
    );
}

#[tokio::test]
async fn source_attribution_distinguishes_writing_transcription_and_citation() {
    let setup = setup().await;
    let artifact = Uuid::new_v4();
    let representation = Uuid::new_v4();
    let base = format!(
        "/v1/workspaces/{}/situations/{}",
        setup.workspace, setup.situation
    );
    let artifact_url = format!("{base}/artifacts/{artifact}");
    let representation_url = format!("{artifact_url}/representations/{representation}");
    let (status, _) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &artifact_url,
            &setup.token,
            Some(json!({"artifact_type":"REPORT","label":"Circulated report"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let roles = json!({
        "written_by":["Procurement office"], "spoken_by":[], "cited_sources":["Taylor's email"]
    });
    let body = json!({
        "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"USER","producer_label":"Owen Pike",
        "scope_locator":"One paragraph","content":"The report cites Taylor's email.",
        "completeness_status":"PARTIAL","source_attribution":roles
    });
    let mut conflict = body.clone();
    conflict["source_attribution"]["written_by"] = json!(["Owen Pike"]);
    for (input, expected) in [
        (body.clone(), StatusCode::CREATED),
        (body, StatusCode::OK),
        (conflict, StatusCode::CONFLICT),
    ] {
        let (status, _) = invoke(
            setup.router.clone(),
            request("POST", &representation_url, &setup.token, Some(input)),
        )
        .await;
        assert_eq!(status, expected);
    }
    let (status, item) = invoke(
        setup.router.clone(),
        request("GET", &representation_url, &setup.token, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(item["source_attribution"], roles);
    assert_eq!(item["producer_label"], "Owen Pike");

    let analysis = Uuid::new_v4();
    let (status, _) = invoke(
        setup.router,
        request(
            "POST",
            &format!("{base}/analysis-snapshots/{analysis}"),
            &setup.token,
            Some(json!({"goal":"Distinguish the report and the email"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let packet = authz::with_auth_digest(authz::credential_digest(&setup.token).unwrap(), async {
        reasoning_packet::build(
            &setup.service,
            AnalysisScope {
                workspace: setup.workspace,
                situation: setup.situation,
                analysis,
            },
        )
        .await
        .unwrap()
    })
    .await;
    let frozen = &packet.frozen_input.artifact_representations[0];
    assert_eq!(
        json!(frozen.source_attribution),
        json!({"source_label":"Circulated report","written_by":["Procurement office"],"spoken_by":[],
            "transcribed_by":"Owen Pike","cited_sources":["Taylor's email"]})
    );
    assert!(!frozen.representation_establishes_truth);
}

#[tokio::test]
async fn durable_presigned_credentials_are_rejected_at_the_http_boundary() {
    let setup = setup().await;
    let artifact = Uuid::new_v4();
    let artifact_url = format!(
        "/v1/workspaces/{}/situations/{}/artifacts/{artifact}",
        setup.workspace, setup.situation
    );
    let (status, _) = invoke(
        setup.router.clone(),
        request(
            "POST",
            &artifact_url,
            &setup.token,
            Some(json!({
                "artifact_type":"DOCUMENT",
                "label":"private.pdf",
                "declared_mime_type":null,
                "declared_byte_length":null,
                "declared_sha256":null
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, error) = invoke(
        setup.router,
        request(
            "POST",
            &format!("{artifact_url}/storage-references/{}", Uuid::new_v4()),
            &setup.token,
            Some(json!({
                "access_event_id":Uuid::new_v4(),
                "storage_type":"HTTPS",
                "locator":"https://example.invalid/private.pdf?X-Amz-Signature=secret",
                "provider":null,
                "environment_label":null,
                "resolver_profile":null,
                "notes":null,
                "access_status":"UNVERIFIED",
                "access_note":null
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"], "invalid artifact metadata");
}

#[tokio::test]
async fn mvp_runtime_has_no_upload_attachment_download_or_parser_routes() {
    let setup = setup().await;
    let document = Uuid::new_v4();
    let workspace_sources = format!("/v1/workspaces/{}/sources", setup.workspace);
    let retired = [
        ("POST", format!("{workspace_sources}/{document}")),
        ("POST", format!("{workspace_sources}/pdf-preview")),
        ("GET", format!("{workspace_sources}/{document}/pdf-preview")),
        ("GET", format!("{workspace_sources}/{document}/original")),
        (
            "POST",
            format!(
                "/v1/workspaces/{}/situations/{}/sources/{document}",
                setup.workspace, setup.situation
            ),
        ),
    ];

    for (method, uri) in retired {
        let request = Request::builder()
            .method(method)
            .uri(&uri)
            .header(header::AUTHORIZATION, format!("Bearer {}", setup.token))
            .header(header::CONTENT_TYPE, "application/pdf")
            .body(Body::from("%PDF bytes that the MVP must never accept"))
            .unwrap();
        let (status, _) = invoke(setup.router.clone(), request).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "retired route remained: {uri}"
        );
    }
}

#[tokio::test]
async fn alder_bend_corrects_order_atomically_and_preserves_chronology_at_each_cutoff() {
    let mut case = setup_with_focus("Correct the order attributed to Mara's interview").await;
    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    case.router = api::router(
        PgPoolOptions::new()
            .connect(&std::env::var("NICCOLO_PG_SECURE_URL").unwrap())
            .await
            .unwrap(),
    );
    let root = format!("/v1/workspaces/{}", case.workspace);
    let frank = Uuid::new_v4();
    let mara = Uuid::new_v4();
    for (actor, label) in [(frank, "Frank Vale"), (mara, "Mara Ellis")] {
        let (status, response) = invoke(
            case.router.clone(),
            request(
                "POST",
                &format!("{root}/actors/{actor}"),
                &case.token,
                Some(json!({"display_label":label})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{response}");
    }
    let hat = case
        .case_node(
            "PROPOSITION",
            "Mara reports seeing a red hat.",
            "Interview detail.",
        )
        .await;
    let interview = case
        .case_source(hat, "Initial interview", "Mara Ellis", "I saw a red hat.")
        .await;
    let photo = case
        .case_node(
            "PROPOSITION",
            "The archive image shows a red hat.",
            "Candidate source.",
        )
        .await;
    let image = case
        .case_source(
            photo,
            "Archive image description",
            "Investigator",
            "A red hat is visible.",
        )
        .await;
    let viewing = case
        .case_node(
            "PROPOSITION",
            "Mara reports seeing the archive photo.",
            "Exposure report.",
        )
        .await;
    let viewing_source = case
        .case_source(
            viewing,
            "Follow-up",
            "Mara Ellis",
            "I saw the photo after my first interview.",
        )
        .await;
    let exposure = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/public-prominence/{exposure}"),
        Some(json!({
            "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
            "observation":"EXPOSURE_REPORTED", "audience_scope":"Mara individually",
            "effective_from":"2026-11-20", "effective_through":"2026-11-20", "available_on":"2026-11-21",
            "claim_object_id":viewing, "representation_id":viewing_source,
        })),
    ).await;
    let original = Uuid::new_v4();
    let comparison = "epistemic/detail-exposure-review";
    let reports = format!("{comparison}/order-reports");
    let original_input = json!({
        "exposure_record_id":exposure, "testimony_representation_id":interview, "candidate_representation_id":image,
        "direction":"EXPOSURE_BEFORE_TESTIMONY",
        "source":{"object_id":viewing,"representation_id":viewing_source},
        "available_on":"2026-11-21",
    });
    case.case_request(
        &format!("{reports}/{original}"),
        Some(original_input.clone()),
    )
    .await;
    let post = |path: String, token: &str, body| {
        let uri = format!("{root}/situations/{}/{path}", case.situation);
        invoke(
            case.router.clone(),
            request("POST", &uri, token, Some(body)),
        )
    };
    let inspect = |cutoff: &str| {
        post(
            comparison.into(),
            &case.token,
            json!({
                "witness_actor_id":mara, "exposure_record_id":exposure,
                "testimony_detail":{"object_id":hat,"representation_id":interview},
                "candidate_source":{"object_id":photo,"representation_id":image},
                "testimony_from":"2026-11-20", "testimony_through":"2026-11-20", "known_through":cutoff,
            }),
        )
    };
    let correction_path = format!("{reports}/{original}/correct");
    let replacement = Uuid::new_v4();
    let mut replacement_input = original_input;
    replacement_input["direction"] = json!("EXPOSURE_AFTER_TESTIMONY");
    replacement_input["available_on"] = json!("2026-11-23");
    let correction = json!({
        "replacement_report_id":replacement, "replacement":replacement_input,
        "rationale":"The source says after the interview. Before was a transcription mistake.",
    });

    let earlier = inspect("2026-11-22").await.1;
    assert_eq!(earlier["disposition"], "REVIEW_CANDIDATE");

    let non_author = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, true, 1)
        .await
        .unwrap();
    let reader = authz::provision_token(&admin, Uuid::new_v4(), case.workspace, true, false, 1)
        .await
        .unwrap();
    for (token, status) in [
        (&non_author, StatusCode::NOT_FOUND),
        (&reader, StatusCode::FORBIDDEN),
    ] {
        assert_eq!(
            post(correction_path.clone(), token, correction.clone())
                .await
                .0,
            status
        );
    }
    let mut missing = correction.clone();
    missing["replacement"]["source"]["representation_id"] = json!(Uuid::new_v4());
    assert_eq!(
        post(correction_path.clone(), &case.token, missing).await.0,
        StatusCode::NOT_FOUND
    );
    let mut early = correction.clone();
    early["replacement"]["available_on"] = json!("2026-11-20");
    assert_eq!(
        post(correction_path.clone(), &case.token, early).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        inspect("2026-11-25").await.1["order_reports"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let later_exposure = Uuid::new_v4();
    case.case_request(
        &format!("epistemic/public-prominence/{later_exposure}"),
        Some(json!({
            "subject_actor_id":frank, "audience_actor_id":mara, "cue":"FACE",
            "observation":"EXPOSURE_REPORTED","audience_scope":"Mara at the archive",
            "available_on":"2026-11-24","claim_object_id":viewing,"representation_id":viewing_source
        })),
    )
    .await;
    let mut impossible = correction.clone();
    impossible["replacement"]["exposure_record_id"] = json!(later_exposure);
    assert_eq!(
        post(correction_path.clone(), &case.token, impossible)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let already_recorded = Uuid::new_v4();
    let mut separate = correction["replacement"].clone();
    separate["available_on"] = json!("2026-11-26");
    case.case_request(
        &format!("{reports}/{already_recorded}"),
        Some(separate.clone()),
    )
    .await;
    let mut collision = correction.clone();
    collision["replacement_report_id"] = json!(already_recorded);
    collision["replacement"] = separate;
    let (status, _) = post(correction_path.clone(), &case.token, collision).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut competing = correction.clone();
    let orphan = Uuid::new_v4();
    competing["replacement_report_id"] = json!(orphan);
    let (first, second) = tokio::join!(
        post(correction_path.clone(), &case.token, correction.clone()),
        post(correction_path.clone(), &case.token, competing),
    );
    let (accepted, rejected) = if first.0 == StatusCode::CREATED {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(accepted.0, StatusCode::CREATED, "{}", accepted.1);
    assert_eq!(rejected.0, StatusCode::CONFLICT, "{}", rejected.1);
    let chosen: Uuid = serde_json::from_value(accepted.1["replacement_report_id"].clone()).unwrap();
    let mut replay = correction;
    replay["replacement_report_id"] = json!(chosen);
    let unauthorized = post(correction_path.clone(), &non_author, replay.clone()).await;
    assert_eq!(unauthorized.0, StatusCode::NOT_FOUND);
    let (status, replayed) = post(correction_path, &case.token, replay).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed["replayed"], true);
    assert_eq!(inspect("2026-11-22").await.1, earlier);
    let current = inspect("2026-11-23").await.1;
    assert_eq!(current["disposition"], "EXPOSURE_AFTER_TESTIMONY");
    assert_eq!(current["order_reports"].as_array().unwrap().len(), 1);
    assert_eq!(current["order_reports"][0]["report_id"], json!(chosen));
    let withdrawn = case_row(&current, "withdrawn_order_reports", "report_id", original);
    assert_eq!(withdrawn["direction"], "EXPOSURE_BEFORE_TESTIMONY");
    assert_eq!(
        withdrawn["withdrawal"]["replacement_report_id"],
        json!(chosen)
    );

    let read = |report: Uuid, cutoff: &str, situation: Uuid, token: &str| {
        let uri =
            format!("{root}/situations/{situation}/{reports}/{report}?known_through={cutoff}");
        invoke(case.router.clone(), request("GET", &uri, token, None))
    };
    let (status, earlier_record) = read(original, "2026-11-22", case.situation, &reader).await;
    assert_eq!(status, StatusCode::OK, "{earlier_record}");
    assert_eq!(earlier_record["report"]["report_id"], json!(original));
    assert_eq!(earlier_record["withdrawal"], Value::Null);
    assert_eq!(
        read(chosen, "2026-11-22", case.situation, &reader).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, original_history) = read(original, "2026-11-23", case.situation, &reader).await;
    assert_eq!(status, StatusCode::OK, "{original_history}");
    assert_eq!(original_history["withdrawal"], withdrawn["withdrawal"]);
    assert_eq!(original_history["replaces_report_id"], Value::Null);
    let (status, replacement_history) = read(chosen, "2026-11-23", case.situation, &reader).await;
    assert_eq!(status, StatusCode::OK, "{replacement_history}");
    assert_eq!(replacement_history["report"], current["order_reports"][0]);
    assert_eq!(replacement_history["replaces_report_id"], json!(original));
    assert_eq!(replacement_history["withdrawal"], Value::Null);
    let path = format!("{reports}/{original}/correction-history");
    let old_lineage = case
        .case_request(&format!("{path}?known_through=2026-11-22"), None)
        .await;
    assert_eq!(old_lineage["successors"], json!([]));
    let lineage = case
        .case_request(&format!("{path}?known_through=2026-11-23"), None)
        .await;
    assert_eq!(
        lineage["successors"][0]["prior_version_id"],
        json!(original)
    );
    assert_eq!(lineage["successors"][0]["next_version_id"], json!(chosen));
    assert_eq!(
        lineage["successors"][0]["rationale"],
        withdrawn["withdrawal"]["rationale"]
    );
    let page = |cutoff: &str, options: &str| {
        let uri = format!(
            "{root}/situations/{}/{reports}?exposure_record_id={exposure}&testimony_representation_id={interview}&candidate_representation_id={image}&known_through={cutoff}{options}",
            case.situation,
        );
        invoke(case.router.clone(), request("GET", &uri, &reader, None))
    };
    let (_, active) = page("2026-11-23", "&state=active").await;
    assert_eq!(active["records"], json!([replacement_history]));
    let (_, archived) = page("2026-11-23", "&state=withdrawn").await;
    assert_eq!(archived["records"], json!([original_history]));
    let (_, previously_active) = page("2026-11-22", "&state=withdrawn").await;
    assert_eq!(previously_active["records"], json!([]));
    let (_, after_testimony) = page("2026-11-23", "&direction=EXPOSURE_AFTER_TESTIMONY").await;
    assert_eq!(after_testimony["records"], json!([replacement_history]));
    let (_, active_before) = page(
        "2026-11-23",
        "&direction=EXPOSURE_BEFORE_TESTIMONY&state=active",
    )
    .await;
    assert_eq!(active_before["records"], json!([]));
    let source = format!("&source_object_id={viewing}&source_representation_id={viewing_source}");
    let (_, cited) = page("2026-11-23", &source).await;
    assert_eq!(cited["records"].as_array().unwrap().len(), 2);
    let absent = format!(
        "&source_object_id={viewing}&source_representation_id={}",
        Uuid::new_v4()
    );
    assert_eq!(page("2026-11-23", &absent).await.1["records"], json!([]));
    assert_eq!(
        page("2026-11-23", &format!("&source_object_id={viewing}"))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let recorder = current["order_reports"][0]["recorded_by"].as_str().unwrap();
    let (_, by_recorder) = page("2026-11-23", &format!("&recorded_by={recorder}")).await;
    assert_eq!(by_recorder["records"].as_array().unwrap().len(), 2);
    let (_, other_recorder) = page("2026-11-23", &format!("&recorded_by={}", Uuid::new_v4())).await;
    assert_eq!(other_recorder["records"], json!([]));
    let (status, first_page) = page("2026-11-23", "&limit=1").await;
    assert_eq!(status, StatusCode::OK, "{first_page}");
    let cursor = first_page["next_after"].as_str().unwrap();
    assert_eq!(
        first_page["records"][0]["report"]["report_id"],
        json!(cursor)
    );
    let (status, second_page) = page("2026-11-23", &format!("&limit=1&after={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{second_page}");
    assert_eq!(second_page["next_after"], Value::Null);
    let by_uuid = if original < chosen {
        [original_history, replacement_history]
    } else {
        [replacement_history, original_history]
    };
    assert_eq!(first_page["records"], json!([by_uuid[0]]));
    assert_eq!(second_page["records"], json!([by_uuid[1]]));
    assert_eq!(
        page("2026-11-22", "&limit=1").await.1,
        json!({"records":[earlier_record],"next_after":null})
    );
    assert_eq!(
        page("2026-11-23", "&limit=101").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        read(chosen, "2026-11-23", Uuid::new_v4(), &reader).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read(chosen, "2026-02-30", case.situation, &reader).await.0,
        StatusCode::BAD_REQUEST
    );
    case.case_request(&format!("{reports}/{chosen}/withdraw"), Some(json!({
        "available_on":"2026-11-24","rationale":"The reporter could no longer place the viewing."
    }))).await;
    let before_terminal = case
        .case_request(&format!("{path}?known_through=2026-11-23"), None)
        .await;
    assert!(before_terminal.get("terminal_withdrawal").is_none());
    let after_terminal = case
        .case_request(&format!("{path}?known_through=2026-11-24"), None)
        .await;
    assert_eq!(
        after_terminal["terminal_withdrawal"]["report_id"],
        json!(chosen)
    );
    assert_eq!(
        after_terminal["terminal_withdrawal"]["available_on"],
        "2026-11-24"
    );
}

#[path = "support/event_order_replay.rs"]
mod event_order_replay;
#[path = "support/relationship_history_replay.rs"]
mod relationship_history_replay;
#[path = "support/shared_exposure_replay.rs"]
mod shared_exposure_replay;

#[path = "support/representation_transfer_replay.rs"]
mod representation_transfer_replay;

#[path = "support/artifact_storage_replay.rs"]
mod artifact_storage_replay;

#[path = "support/alder_bend_acceptance.rs"]
mod alder_bend_acceptance;
