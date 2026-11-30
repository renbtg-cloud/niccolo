//! Continuous replay of the four-round Alder Bend case through the authorized HTTP API.
use super::*;
use niccolo_evidence::{
    epistemic_workbench::GroundingRouteRef,
    model_adapter::{DeterministicModel, ModelFuture, ModelRequest, ModelResponse, ReasoningModel},
};
use std::{collections::BTreeMap, sync::Arc};

const POLICE_GOAL: &str = "What can the disappearance inquiry support at this point?";
const AUDIT_GOAL: &str =
    "What can the audit establish about the quarry invoice and access to unit 07?";

/// Project the available, human-authored routes in the packet. The fixture
/// derives its response from the packet and does not receive the round number.
struct ReplayModel;

impl ReasoningModel for ReplayModel {
    fn provider(&self) -> &str {
        "alder-bend-fixture"
    }

    fn model(&self) -> &str {
        "frozen-support-projection"
    }

    fn invoke<'a>(&'a self, request: &'a ModelRequest) -> ModelFuture<'a> {
        Box::pin(async move {
            if request.purpose != "SYNTHESIZE" {
                return DeterministicModel::new(self.provider(), self.model())?
                    .invoke(request)
                    .await;
            }
            let input = &request.input["reasoning_packet"]["frozen_input"];
            let basis = &input["workbench_support"];
            assert_eq!(basis["truncated"], false);
            let mut grouped = BTreeMap::<Uuid, Vec<&Value>>::new();
            for route in basis["routes"].as_array().unwrap() {
                grouped
                    .entry(id(&route["conclusion_object_id"]))
                    .or_default()
                    .push(route);
            }
            let mut claims = Vec::new();
            let mut links = Vec::new();
            for (index, routes) in grouped.values().enumerate() {
                let claim_id = Uuid::new_v4();
                let statement = routes[0]["conclusion_text"].as_str().unwrap();
                let active: Vec<_> = routes
                    .iter()
                    .filter(|route| route["suspended_by_decision_id"].is_null())
                    .collect();
                let (kind, text) = if active.is_empty() {
                    ("UNCERTAINTY", format!("No active route for {statement}"))
                } else {
                    ("INFERENCE", format!("Available route for {statement}"))
                };
                claims.push(json!({
                    "claim_id":claim_id,"ordinal":index+1,"kind":kind,"text":text
                }));
                for route in active {
                    assert_eq!(route["grounds_truncated"], false);
                    links.push(json!({"claim_id":claim_id,
                        "argument_id":route["argument_id"], "grounding_set_id":route["grounding_set_id"]}));
                }
            }
            Ok(ModelResponse {
                value: json!({
                    "purpose":"SYNTHESIZE","status":"ok","niccolo_artifact":{
                        "answer_text":"Review the attributed routes and open questions.",
                        "coverage_note":"Deterministic projection of the frozen Workbench support.",
                        "claims":claims,"workbench_support_links":links
                    }
                }),
                prompt_tokens: Some(8),
                completion_tokens: Some(5),
                effective_provider: None,
                effective_model: None,
                fallback_used: false,
            })
        })
    }
}

struct Case {
    setup: Setup,
    goal: &'static str,
}

impl Case {
    fn base(&self) -> String {
        format!(
            "/v1/workspaces/{}/situations/{}",
            self.setup.workspace, self.setup.situation
        )
    }

    async fn get(&self, path: &str) -> Value {
        self.setup.case_request(path, None).await
    }

    async fn create(&self, path: &str, input: Value) -> Value {
        self.setup.case_request(path, Some(input)).await
    }

    async fn post(&self, path: &str, input: Value, expected: StatusCode) -> Value {
        let (status, result) = invoke(
            self.setup.router.clone(),
            request(
                "POST",
                &format!("{}/{path}", self.base()),
                &self.setup.token,
                Some(input),
            ),
        )
        .await;
        assert_eq!(status, expected, "{path}: {result}");
        result
    }

    async fn node(&self, kind: &str, text: &str, rationale: &str) -> Uuid {
        self.setup.case_node(kind, text, rationale).await
    }

    async fn actor(&self, name: &str) -> Uuid {
        let actor = Uuid::new_v4();
        let path = format!("/v1/workspaces/{}/actors/{actor}", self.setup.workspace);
        let (status, result) = invoke(
            self.setup.router.clone(),
            request(
                "POST",
                &path,
                &self.setup.token,
                Some(json!({"display_label":name})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{result}");
        actor
    }

    async fn support(
        &self,
        conclusion: Uuid,
        premises: &[Uuid],
        reason: &str,
    ) -> GroundingRouteRef {
        let argument_id = self.setup.case_argument(conclusion, reason).await;
        let grounding_set_id = self.setup.case_ground(argument_id, premises, reason).await;
        GroundingRouteRef {
            argument_id,
            grounding_set_id,
        }
    }

    async fn attach(&self, object: Uuid, representation: Uuid) {
        self.create(
            &format!("epistemic/objects/{object}/artifact-provenance/{representation}"),
            json!({"rationale":"The passage contains this attributed material."}),
        )
        .await;
    }

    async fn source(
        &self,
        object: Uuid,
        label: &str,
        attributed_to: &str,
        excerpt: &str,
    ) -> Passage {
        let passage = Passage {
            object,
            artifact: Uuid::new_v4(),
            representation: Uuid::new_v4(),
        };
        self.create(
            &format!("artifacts/{}", passage.artifact),
            json!({"artifact_type":"MANUAL_RECORD","label":label}),
        )
        .await;
        self.create(
            &format!(
                "artifacts/{}/representations/{}",
                passage.artifact, passage.representation
            ),
            json!({
                "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"THIRD_PARTY_HUMAN",
                "producer_label":attributed_to,"scope_locator":"Supplied passage","content":excerpt,
                "completeness_status":"PARTIAL",
                "epistemic_qualification":"Attributed material supplied by the investigator"
            }),
        )
        .await;
        self.attach(object, passage.representation).await;
        passage
    }

    async fn analyze(&self, parent: Option<Uuid>) -> Analysis {
        let analysis = Uuid::new_v4();
        let (status, _, result) =
            alder_analysis(&self.setup, &self.base(), analysis, parent, self.goal).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["operation"]["state"], "SUCCEEDED", "{result}");
        Analysis {
            id: analysis,
            support: self
                .get(&format!(
                    "analysis-snapshots/{analysis}/bff/reasoning-input"
                ))
                .await["workbench_support"]
                .clone(),
            output: self
                .get(&format!("analysis-snapshots/{analysis}/output"))
                .await,
        }
    }
}

#[derive(Clone, Copy)]
struct Passage {
    object: Uuid,
    artifact: Uuid,
    representation: Uuid,
}

impl Passage {
    fn anchor(self) -> Value {
        json!({"object_id":self.object,"representation_id":self.representation})
    }
}

struct Analysis {
    id: Uuid,
    support: Value,
    output: Value,
}

impl Analysis {
    fn check_route(&self, route: GroundingRouteRef, suspended_by: Option<Uuid>) {
        let row = case_row(
            &self.support,
            "routes",
            "grounding_set_id",
            route.grounding_set_id,
        );
        assert_eq!(row["argument_id"], json!(route.argument_id));
        assert_eq!(row["suspended_by_decision_id"], json!(suspended_by));
        assert_eq!(
            row["grounds"].as_array().unwrap().is_empty(),
            suspended_by.is_some()
        );
        let cited = self.output["workbench_support_links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|link| {
                link["argument_id"] == json!(route.argument_id)
                    && link["grounding_set_id"] == json!(route.grounding_set_id)
            });
        assert_eq!(cited, suspended_by.is_none());
    }
}

fn id(value: &Value) -> Uuid {
    value.as_str().unwrap().parse().unwrap()
}

async fn police_case() -> Case {
    let mut setup = setup_with_focus(POLICE_GOAL).await;
    setup.router = api::router_with_model(
        PgPoolOptions::new()
            .connect(&std::env::var("NICCOLO_PG_SECURE_URL").unwrap())
            .await
            .unwrap(),
        Arc::new(ReplayModel),
    );
    Case {
        setup,
        goal: POLICE_GOAL,
    }
}

#[tokio::test]
async fn alder_bend_replays_the_four_round_investigation() {
    let police = police_case().await;
    let mare = police.actor("Mara Ellis").await;
    let truck = police
        .node(
            "FINDING",
            "A tow truck was near the college at the relevant time.",
            "Vehicle presence is an open line of inquiry.",
        )
        .await;
    let driver = police
        .node(
            "HYPOTHESIS",
            "Frank Vale was driving the tow truck.",
            "An investigator-authored possibility.",
        )
        .await;
    let whereabouts = police
        .node(
            "INFORMATION_GAP",
            "Where did Daniel Price go after leaving the college?",
            "The first interviews leave this open.",
        )
        .await;

    let mae_logo = police
        .node(
            "PROPOSITION",
            "Mae reports seeing the Vale logo near the exit.",
            "Mae was too far away to identify the driver.",
        )
        .await;
    police
        .source(
            mae_logo,
            "Mae's original interview",
            "Mae Dorsey",
            "I could see the Vale logo. I was too far away to see the driver.",
        )
        .await;
    let mae_route = police
        .support(
            truck,
            &[mae_logo],
            "The logo supplies an attributed vehicle observation.",
        )
        .await;

    let mara_truck = police
        .node(
            "PROPOSITION",
            "Mara reports seeing a tow truck at the college.",
            "The vehicle detail is separate from her report about the hat.",
        )
        .await;
    let hat = police
        .node(
            "PROPOSITION",
            "Mara reports seeing a red hat in the cab.",
            "The hat is offered as a tentative lead about the driver.",
        )
        .await;
    let mara_interview = police
        .source(
            hat,
            "Mara's first interview",
            "Mara Ellis",
            "I saw a tow truck. I remember a red hat in the cab.",
        )
        .await;
    police
        .attach(mara_truck, mara_interview.representation)
        .await;
    let mara_truck_route = police
        .support(
            truck,
            &[mara_truck],
            "Vehicle observation in Mara's interview.",
        )
        .await;
    let hat_route = police
        .support(
            driver,
            &[hat],
            "This possibility relies on the red-hat detail.",
        )
        .await;

    let leon = police
        .node(
            "PROPOSITION",
            "Leon says he recognized Frank by the hat.",
            "This records Leon's reported identification.",
        )
        .await;
    police
        .source(
            leon,
            "Leon's first interview",
            "Leon Pratt",
            "I recognized Frank by the red hat.",
        )
        .await;
    let leon_route = police
        .support(
            driver,
            &[leon],
            "This possibility relies on Leon's reported identification.",
        )
        .await;

    let original = police.analyze(None).await;
    for route in [mae_route, mara_truck_route, hat_route, leon_route] {
        original.check_route(route, None);
    }
    let snapshot = police.get("epistemic/workbench").await;
    assert_eq!(
        case_row(&snapshot, "nodes", "object_id", whereabouts)["kind"],
        "INFORMATION_GAP"
    );
    // The next rounds use this same Situation and the published analysis as their parent.
    assert_eq!(mara_interview.anchor()["object_id"], json!(hat));
    assert_ne!(mare, Uuid::nil());
    assert_ne!(police.goal, AUDIT_GOAL);
}
