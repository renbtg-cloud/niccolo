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

    async fn transfer(&self, from: &Case, passage: Passage, note: &str) -> Value {
        let transfer = Uuid::new_v4();
        self.create(
            &format!("artifacts/representation-transfers/{transfer}"),
            json!({"source_situation_id":from.setup.situation,
                "source_representation_id":passage.representation,"note":note}),
        )
        .await["transfer"]
            .clone()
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

async fn audit_case(police: &Case) -> Case {
    let operator = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let setup = Setup {
        router: police.setup.router.clone(),
        workspace: police.setup.workspace,
        situation: Uuid::new_v4(),
        token: authz::provision_token(
            &operator,
            Uuid::new_v4(),
            police.setup.workspace,
            true,
            true,
            1,
        )
        .await
        .unwrap(),
        service: police.setup.service.clone(),
    };
    let case = Case {
        setup,
        goal: AUDIT_GOAL,
    };
    let (status, result) = invoke(
        case.setup.router.clone(),
        request(
            "POST",
            &case.base(),
            &case.setup.token,
            Some(json!({"focus":AUDIT_GOAL})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{result}");
    case
}

struct Audit {
    case: Case,
    baseline: Analysis,
    initial_sighting: Uuid,
    initial_reading: Uuid,
    old_sighting_route: GroundingRouteRef,
    call_route: GroundingRouteRef,
    billed_route: GroundingRouteRef,
    execution_gap: Uuid,
}

async fn open_audit(police: &Case, police_note: Passage) -> Audit {
    let audit = audit_case(police).await;
    let received = audit
        .transfer(
            police,
            police_note,
            "Ruth received the initial interview note.",
        )
        .await;
    assert_eq!(
        received["representation_id"],
        json!(police_note.representation)
    );
    let initial_sighting = audit
        .node(
            "PROPOSITION",
            "Owen's note places Claire's pharmacy sighting at 20:00.",
            "The received note joins the closing time to the sighting.",
        )
        .await;
    audit
        .attach(initial_sighting, police_note.representation)
        .await;

    let invoice = audit
        .node(
            "PROPOSITION",
            "The quarry invoice says the removal was completed at 20:00.",
            "This proposition describes what was billed.",
        )
        .await;
    audit
        .source(
            invoice,
            "Quarry invoice",
            "Vale Salvage",
            "20:00 — removal completed — quarry — unit 07.",
        )
        .await;
    let initial_reading = audit
        .node(
            "ASSUMPTION",
            "The dispatch extract might place unit 07 at the pharmacy at 20:00.",
            "The heading only says Time. The meaning of that field remains open.",
        )
        .await;
    audit
        .source(
            initial_reading,
            "Dispatch call extract",
            "Dispatch office",
            "Time | Location | Unit\n20:00 | Pharmacy | 07",
        )
        .await;
    let mismatch = audit.node("HYPOTHESIS","Unit 07 may have been assigned incompatible locations at 20:00.",
        "Compare the two separately traceable reasons for thinking the unit may have been at the pharmacy.").await;
    let old_sighting_route = audit
        .support(
            mismatch,
            &[initial_sighting, invoice],
            "This route relies on the reported sighting time.",
        )
        .await;
    let call_route = audit
        .support(
            mismatch,
            &[initial_reading, invoice],
            "This route relies on the assumed meaning of the dispatch field.",
        )
        .await;
    let billed = audit
        .node(
            "FINDING",
            "Vale billed a quarry removal for unit 07.",
            "The invoice establishes the charge.",
        )
        .await;
    let billed_route = audit
        .support(billed, &[invoice], "This route records the billed claim.")
        .await;
    let execution_gap = audit
        .node(
            "INFORMATION_GAP",
            "Was the billed quarry removal actually performed?",
            "The audit still needs independent evidence of completion.",
        )
        .await;

    let baseline = audit.analyze(None).await;
    for route in [old_sighting_route, call_route, billed_route] {
        baseline.check_route(route, None);
    }
    Audit {
        case: audit,
        baseline,
        initial_sighting,
        initial_reading,
        old_sighting_route,
        call_route,
        billed_route,
        execution_gap,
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
    let police_sighting = police
        .node(
            "PROPOSITION",
            "Owen's note places Claire's pharmacy sighting at 20:00.",
            "The investigator's first reading combines Claire's closing time and her sighting.",
        )
        .await;
    let police_note = police
        .source(
            police_sighting,
            "Owen's initial note",
            "Owen Pike",
            "Claire closed the pharmacy at 20:00. I recorded the sighting of truck 07 as 20:00.",
        )
        .await;
    let early_window = police
        .node(
            "FINDING",
            "The first timeline places unit 07 at the pharmacy at 20:00.",
            "A working timeline attributed to the interview note.",
        )
        .await;
    let early_route = police
        .support(
            early_window,
            &[police_sighting],
            "This route uses the original time attribution.",
        )
        .await;
    let police_second = police.analyze(Some(original.id)).await;
    police_second.check_route(early_route, None);

    let audit = open_audit(&police, police_note).await;
    assert_eq!(mara_interview.anchor()["object_id"], json!(hat));
    assert_ne!(mare, Uuid::nil());
    assert_eq!(
        case_row(
            &audit.case.get("epistemic/workbench").await,
            "nodes",
            "object_id",
            audit.execution_gap
        )["kind"],
        "INFORMATION_GAP"
    );
}
