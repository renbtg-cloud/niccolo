//! Continuous replay of Alder Bend through the authorized HTTP API.
use super::*;
use niccolo_evidence::{
    epistemic_workbench::GroundingRouteRef,
    model_adapter::{DeterministicModel, ModelFuture, ModelRequest, ModelResponse, ReasoningModel},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[path = "alder_bend_later.rs"]
mod later;

const POLICE_GOAL: &str = "What can the disappearance inquiry support at this point?";
const AUDIT_GOAL: &str =
    "What can the audit establish about the quarry invoice and access to unit 07?";

/// Project the available, human-authored routes in the packet. The fixture
/// derives its response from the packet and does not receive the round number.
#[derive(Default)]
struct ReplayModel {
    seen_representations: Mutex<BTreeMap<Uuid, Vec<Value>>>,
}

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
            let received = input["artifact_representations"]
                .as_array()
                .unwrap()
                .clone();
            self.seen_representations
                .lock()
                .unwrap()
                .insert(id(&request.input["analysis_id"]), received);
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
    model: Arc<ReplayModel>,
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

    async fn expect_missing(&self, path: &str) {
        let (status, result) = invoke(
            self.setup.router.clone(),
            request(
                "GET",
                &format!("{}/{path}", self.base()),
                &self.setup.token,
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {result}");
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
        self.record_passage(
            object,
            "MANUAL_RECORD",
            label,
            json!({
                "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"THIRD_PARTY_HUMAN",
                "producer_label":attributed_to,"scope_locator":"Supplied passage","content":excerpt,
                "completeness_status":"PARTIAL",
                "epistemic_qualification":"Attributed material supplied by the investigator"
            }),
        )
        .await
    }

    async fn record_passage(
        &self,
        object: Uuid,
        artifact_type: &str,
        label: &str,
        representation: Value,
    ) -> Passage {
        let passage = Passage {
            object,
            artifact: Uuid::new_v4(),
            representation: Uuid::new_v4(),
        };
        self.create(
            &format!("artifacts/{}", passage.artifact),
            json!({"artifact_type":artifact_type,"label":label}),
        )
        .await;
        self.create(&passage.path(), representation).await;
        self.attach(object, passage.representation).await;
        passage
    }

    async fn supersede(&self, prior: Uuid, correction: Uuid, rationale: &str) -> Uuid {
        let relation = Uuid::new_v4();
        self.create(
            &format!("epistemic/relations/{relation}"),
            json!({"family":"GENEALOGY","kind":"SUPERSEDES","left_object_id":correction,
                "right_object_id":prior,"rationale":rationale}),
        )
        .await;
        relation
    }

    async fn decide(
        &self,
        route: GroundingRouteRef,
        disposition: &str,
        prior: Option<Uuid>,
        basis_objects: &[Uuid],
        rationale: &str,
    ) -> Uuid {
        let event = Uuid::new_v4();
        let input = decision_input(route, disposition, prior, basis_objects, rationale);
        let saved = self
            .create(&format!("epistemic/route-use-decisions/{event}"), input)
            .await;
        assert_eq!(saved["decision"]["event_id"], json!(event));
        assert_eq!(saved["decision"]["route"], json!(route));
        assert_eq!(saved["decision"]["disposition"], disposition);
        event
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
        let received = self
            .model
            .seen_representations
            .lock()
            .unwrap()
            .get(&analysis)
            .cloned()
            .unwrap();
        Analysis {
            id: analysis,
            received,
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
    fn path(self) -> String {
        format!(
            "artifacts/{}/representations/{}",
            self.artifact, self.representation
        )
    }

    fn anchor(self) -> Value {
        json!({"object_id":self.object,"representation_id":self.representation})
    }
}

struct Analysis {
    id: Uuid,
    support: Value,
    received: Vec<Value>,
    output: Value,
}

impl Analysis {
    fn received(&self, passage: Passage) -> Option<&Value> {
        self.received.iter().find(|representation| {
            representation["representation_id"] == json!(passage.representation)
        })
    }

    async fn check_archive(&self, case: &Case) {
        let input = case
            .get(&format!(
                "analysis-snapshots/{}/bff/reasoning-input",
                self.id
            ))
            .await;
        assert_eq!(input["input_revision"], self.output["input_revision"]);
        assert_eq!(input["workbench_support"], self.support);
        let output = case
            .get(&format!("analysis-snapshots/{}/output", self.id))
            .await;
        for key in [
            "input_revision",
            "input_fingerprint",
            "answer_text",
            "coverage_note",
            "workbench_support_links",
        ] {
            assert_eq!(
                output[key], self.output[key],
                "{key} changed for {}",
                self.id
            );
        }
    }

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

    fn check_added_routes(&self, prior: &Analysis, added: &[GroundingRouteRef]) {
        let current = self.support["routes"].as_array().unwrap();
        let previous = prior.support["routes"].as_array().unwrap();
        assert_eq!(current.len(), previous.len() + added.len());
        assert!(previous.iter().all(|route| current.contains(route)));
        for &route in added {
            self.check_route(route, None);
        }
    }
}

fn decision_input(
    route: GroundingRouteRef,
    disposition: &str,
    prior: Option<Uuid>,
    basis_objects: &[Uuid],
    rationale: &str,
) -> Value {
    let expected = prior.map_or(
        json!({"state":"NO_DECISION"}),
        |event| json!({"state":"DECISION","event_id":event}),
    );
    json!({
        "argument_id":route.argument_id,"grounding_set_id":route.grounding_set_id,
        "disposition":disposition,"expected_route_state":expected,
        "basis_object_ids":basis_objects,"rationale":rationale,
    })
}

fn id(value: &Value) -> Uuid {
    value.as_str().unwrap().parse().unwrap()
}

async fn police_case() -> Case {
    let mut setup = setup_with_focus(POLICE_GOAL).await;
    let model = Arc::new(ReplayModel::default());
    setup.router = api::router_with_model(
        PgPoolOptions::new()
            .connect(&std::env::var("NICCOLO_PG_SECURE_URL").unwrap())
            .await
            .unwrap(),
        model.clone(),
    );
    Case {
        setup,
        goal: POLICE_GOAL,
        model,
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
        model: police.model.clone(),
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
    invoice: Uuid,
    initial_sighting: Uuid,
    initial_reading: Uuid,
    old_sighting_route: GroundingRouteRef,
    call_route: GroundingRouteRef,
    exclusive_access: Uuid,
    exclusive_route: GroundingRouteRef,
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
    let mismatch = audit.node("HYPOTHESIS",AUDIT_CONFLICT,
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

    let exclusive_access = audit
        .node(
            "PROPOSITION",
            "Frank says only he had access to the keys.",
            "The current record attributes this statement to Frank.",
        )
        .await;
    audit
        .source(
            exclusive_access,
            "Frank's initial statement about keys",
            "Frank Vale",
            "Only I had access to the keys to the unit.",
        )
        .await;
    let exclusivity = audit
        .node(
            "HYPOTHESIS",
            "Access to the unit's keys may have been exclusive to Frank.",
            "Exclusivity is an issue for the contract audit.",
        )
        .await;
    let exclusive_route = audit
        .support(
            exclusivity,
            &[exclusive_access],
            "This account relies on Frank's own statement.",
        )
        .await;
    let baseline = audit.analyze(None).await;
    for route in [
        old_sighting_route,
        call_route,
        billed_route,
        exclusive_route,
    ] {
        baseline.check_route(route, None);
    }
    Audit {
        case: audit,
        baseline,
        invoice,
        initial_sighting,
        initial_reading,
        old_sighting_route,
        call_route,
        exclusive_access,
        exclusive_route,
        billed_route,
        execution_gap,
    }
}

const AUDIT_CONFLICT: &str = "Unit 07 may have been assigned incompatible locations at 20:00.";

fn assert_affected(workbench: &Value, relation: Uuid, route: GroundingRouteRef) {
    let matching: Vec<_> = workbench["reassessment_impacts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|impact| impact["trigger_relation_id"] == json!(relation))
        .collect();
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0]["argument_id"], json!(route.argument_id));
    assert_eq!(
        matching[0]["grounding_set_id"],
        json!(route.grounding_set_id)
    );
}

struct AuditCorrection {
    declaration: Passage,
    clock_record: Passage,
    analysis: Analysis,
    suspension: Uuid,
}

async fn correct_the_audit_sighting(audit: &Audit, police: &Case) -> AuditCorrection {
    let case = &audit.case;
    let estimate = case
        .node(
            "PROPOSITION",
            "Claire now reports seeing unit 07 at roughly 21:20.",
            "Claire supplies an approximate time and the location from which she observed.",
        )
        .await;
    let declaration = case.source(estimate,"Claire's corrected declaration","Claire Mercer",
        "I saw unit 07 from Adam's apartment around 21:20, after hanging up. I did not see who was driving.").await;
    let call_end = case
        .node(
            "PROPOSITION",
            "Claire's phone log records a call ending at 21:18.",
            "The call anchors the time estimate. The log concerns the call itself.",
        )
        .await;
    let clock_record = case
        .source(
            call_end,
            "Claire's phone-log excerpt",
            "Claire Mercer",
            "Call ended at 21:18.",
        )
        .await;
    let correction = case
        .supersede(
            audit.initial_sighting,
            estimate,
            "Claire separates her closing time from her later visual observation.",
        )
        .await;
    assert_affected(
        &case.get("epistemic/workbench").await,
        correction,
        audit.old_sighting_route,
    );
    police.expect_missing(&declaration.path()).await;

    let suspension = case
        .decide(
            audit.old_sighting_route,
            "SUSPEND",
            None,
            &[estimate, call_end],
            "Set aside the 20:00 sighting route following the revised time estimate.",
        )
        .await;
    let dashboard = case
        .get(&format!(
            "analysis-snapshots/{}/bff/dashboard",
            audit.baseline.id
        ))
        .await;
    assert_eq!(dashboard["reanalysis"]["recommended"], true);
    assert_eq!(dashboard["reanalysis"]["human_approval_required"], true);
    assert_eq!(
        dashboard["reanalysis"]["recommendation_starts_analysis"],
        false
    );
    let analysis = case.analyze(Some(audit.baseline.id)).await;
    analysis.check_route(audit.old_sighting_route, Some(suspension));
    analysis.check_route(audit.call_route, None);
    analysis.check_route(audit.billed_route, None);
    AuditCorrection {
        declaration,
        clock_record,
        analysis,
        suspension,
    }
}

async fn interpret_dispatch_field(audit: &Audit, correction: &AuditCorrection) -> Analysis {
    let case = &audit.case;
    let column = case
        .node(
            "PROPOSITION",
            "The source form defines Time as the opening of the dispatch call.",
            "The field definition supplies the meaning of the ambiguous column.",
        )
        .await;
    case.source(
        column,
        "Dispatch form definition",
        "Dispatch office",
        "Time records when the call was opened. Separate fields record arrival and completion.",
    )
    .await;
    let clarification = case.supersede(audit.initial_reading,column,
        "Replace the unconfirmed reading of the dispatch extract with the documented definition.").await;
    assert_affected(
        &case.get("epistemic/workbench").await,
        clarification,
        audit.call_route,
    );

    let registration = case
        .node(
            "PROPOSITION",
            "Eli recalls the order being entered the next morning at 08:14.",
            "Eli was at the counter on Wednesday and describes the act of registration.",
        )
        .await;
    case.source(
        registration,
        "Eli's registration statement",
        "Eli Boone",
        "I saw the order entered at 08:14 Wednesday. I was at the counter that morning.",
    )
    .await;
    let office_entry = case
        .node(
            "FINDING",
            "The dossier records when the pharmacy order was entered.",
            "The registration time concerns the order entry.",
        )
        .await;
    let registration_route = case
        .support(
            office_entry,
            &[registration],
            "The statement addresses the order's entry into the system.",
        )
        .await;

    let call_suspension = case.decide(audit.call_route,"SUSPEND",None,&[column],
        "The 20:00 call opening supplies no basis for placing the unit at the pharmacy at 20:00.").await;
    let analysis = case.analyze(Some(correction.analysis.id)).await;
    analysis.check_route(audit.old_sighting_route, Some(correction.suspension));
    analysis.check_route(audit.call_route, Some(call_suspension));
    analysis.check_route(audit.billed_route, None);
    analysis.check_route(registration_route, None);
    let view = case
        .get(&format!("analysis-snapshots/{}/bff/epistemic", analysis.id))
        .await;
    assert!(
        view["claims"]
            .as_array()
            .unwrap()
            .iter()
            .any(|claim| claim["kind"] == "UNCERTAINTY"
                && claim["text"] == format!("No active route for {AUDIT_CONFLICT}"))
    );
    assert_eq!(
        case_row(
            &case.get("epistemic/workbench").await,
            "nodes",
            "object_id",
            audit.execution_gap
        )["kind"],
        "INFORMATION_GAP"
    );
    analysis
}

async fn distinguish_authorization_from_key_use(audit: &Audit, parent: Uuid) -> Analysis {
    let case = &audit.case;
    let acknowledgement = case
        .node(
            "PROPOSITION",
            "Frank acknowledges Caleb could still borrow unit 07 with permission.",
            "The acknowledgement concerns access arrangements.",
        )
        .await;
    case.source(acknowledgement,"Frank's follow-up about keys","Frank Vale",
        "Caleb could still borrow a unit with my permission. I cannot tell you whether he took it that Tuesday.").await;
    let revision = case
        .supersede(
            audit.exclusive_access,
            acknowledgement,
            "Correct the earlier exclusive-access statement.",
        )
        .await;
    assert_affected(
        &case.get("epistemic/workbench").await,
        revision,
        audit.exclusive_route,
    );
    let suspension = case
        .decide(
            audit.exclusive_route,
            "SUSPEND",
            None,
            &[acknowledgement],
            "Set aside exclusive access as a basis for identifying the person who used the unit.",
        )
        .await;
    let access = case
        .node(
            "FINDING",
            "Caleb retained permission to borrow the unit.",
            "This is an attributed account of the arrangement.",
        )
        .await;
    let access_route = case
        .support(
            access,
            &[acknowledgement],
            "The follow-up concerns permission to borrow.",
        )
        .await;
    let actual_use = case
        .node(
            "INFORMATION_GAP",
            "Did Caleb take the keys on Tuesday?",
            "Actual access on the night is still a question for the audit.",
        )
        .await;
    let analysis = case.analyze(Some(parent)).await;
    analysis.check_route(audit.exclusive_route, Some(suspension));
    analysis.check_route(access_route, None);
    assert_eq!(
        case_row(
            &case.get("epistemic/workbench").await,
            "nodes",
            "object_id",
            actual_use
        )["kind"],
        "INFORMATION_GAP"
    );
    analysis
}

struct PoliceHandoff {
    original_route: GroundingRouteRef,
    original_decision: Uuid,
    approximate_route: GroundingRouteRef,
}

async fn receive_claires_correction(
    police: &Case,
    audit: &Audit,
    revised: &AuditCorrection,
    initial_statement: Uuid,
    early_route: GroundingRouteRef,
) -> PoliceHandoff {
    police.expect_missing(&revised.declaration.path()).await;
    let transfer = police
        .transfer(
            &audit.case,
            revised.declaration,
            "Owen enters the declaration Ruth forwarded from the audit.",
        )
        .await;
    assert_eq!(
        transfer["source_situation_id"],
        json!(audit.case.setup.situation)
    );
    assert_eq!(
        transfer["representation_id"],
        json!(revised.declaration.representation)
    );
    assert_eq!(transfer["artifact_id"], json!(revised.declaration.artifact));

    let passed_on = police
        .node(
            "PROPOSITION",
            "Claire's correction places her estimated sighting around 21:20.",
            "Ruth forwarded Claire's declaration from the separate audit.",
        )
        .await;
    police
        .attach(passed_on, revised.declaration.representation)
        .await;
    let review = police
        .supersede(
            initial_statement,
            passed_on,
            "Use the time window reported in Claire's received declaration.",
        )
        .await;
    assert_affected(
        &police.get("epistemic/workbench").await,
        review,
        early_route,
    );
    police.expect_missing(&revised.clock_record.path()).await;

    let original_decision = police
        .decide(
            early_route,
            "SUSPEND",
            None,
            &[passed_on],
            "The original 20:00 time attribution no longer supports this timeline route.",
        )
        .await;
    let approx = police
        .node(
            "FINDING",
            "Claire supplies a sighting lead around 21:20.",
            "The approximate time and sighting share a single witness.",
        )
        .await;
    let approximate_route = police
        .support(
            approx,
            &[passed_on],
            "One route from one forwarded declaration by Claire.",
        )
        .await;
    PoliceHandoff {
        original_route: early_route,
        original_decision,
        approximate_route,
    }
}

async fn review_maras_hat(
    police: &Case,
    mara: Uuid,
    interview: Passage,
    route: GroundingRouteRef,
) -> Uuid {
    let frank = police.actor("Frank Vale").await;
    let described = police
        .node(
            "PROPOSITION",
            "June describes the archive photo as Frank at the wheel wearing a red hat.",
            "The investigator supplies June's attributed description of the archive photo.",
        )
        .await;
    let photo = Passage {
        object: described,
        artifact: Uuid::new_v4(),
        representation: Uuid::new_v4(),
    };
    police
        .create(
            &format!("artifacts/{}", photo.artifact),
            json!({"artifact_type":"IMAGE","label":"Alder Bend newspaper archive photo"}),
        )
        .await;
    police.create(&photo.path(),json!({"representation_type":"HUMAN_DESCRIPTION",
        "producer_type":"THIRD_PARTY_HUMAN","producer_label":"June Reddick",
        "scope_locator":"Archived edition caption and picture","content":"The archive picture shows Frank Vale wearing a red hat at the wheel.",
        "completeness_status":"PARTIAL"})).await;
    police.attach(described, photo.representation).await;

    let viewing = police.node("PROPOSITION","Mara reports seeing and forwarding the illustrated story.",
        "June reconstructed the sequence from the supplied group-message and interview records.").await;
    let viewing = police
        .source(
            viewing,
            "Mara's follow-up about the newspaper",
            "Mara Ellis",
            "I saw the red-hat picture and shared the story with my class. I spoke to Owen later.",
        )
        .await;
    let timing = police
        .node(
            "PROPOSITION",
            "June records that the story reached Mara before Mara's first interview.",
            "The original caption and group forwarding sequence support relative order.",
        )
        .await;
    let timing = police.source(timing,"June's review of the publication sequence","June Reddick",
        "Mara forwarded the illustrated story before her interview with Owen. The two events have no precise shared clock time.").await;
    let exposure = Uuid::new_v4();
    police.create(&format!("epistemic/public-prominence/{exposure}"), json!({
        "subject_actor_id":frank,"audience_actor_id":mara,"cue":"FACE",
        "observation":"EXPOSURE_REPORTED","audience_scope":"Mara only","available_on":"2026-11-20",
        "claim_object_id":viewing.object,"representation_id":viewing.representation,"encountered_source":photo.anchor(),
    })).await;
    let order = Uuid::new_v4();
    police.create(&format!("epistemic/chronology/order-reports/{order}"),json!({
        "earlier":viewing.anchor(),"later":interview.anchor(),"source":timing.anchor(),"available_on":"2026-11-20"
    })).await;

    const REVIEW: &str = "epistemic/detail-exposure-review";
    let mut input = json!({"witness_actor_id":mara,"testimony_detail":interview.anchor(),
        "candidate_source":photo.anchor(),"exposure_record_id":exposure,
        "known_through":"2026-11-19","chronology_report_ids":[order]});
    let before = police.post(REVIEW, input.clone(), StatusCode::OK).await;
    assert_eq!(before["disposition"], "EXPOSURE_NOT_AVAILABLE_AT_CUTOFF");
    assert_eq!(before["affected_routes"], json!([]));
    input["known_through"] = json!("2026-11-20");
    let eligible = police.post(REVIEW, input.clone(), StatusCode::OK).await;
    assert_eq!(eligible["disposition"], "REVIEW_CANDIDATE");
    assert_eq!(eligible["chronology"]["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(eligible["affected_routes"].as_array().unwrap().len(), 1);
    assert_eq!(
        eligible["affected_routes"][0]["grounding_set_id"],
        json!(route.grounding_set_id)
    );
    let event = Uuid::new_v4();
    let recorded = police.create(&format!("{REVIEW}/route-use/{event}"),json!({
        "argument_id":route.argument_id,"grounding_set_id":route.grounding_set_id,
        "disposition":"SUSPEND","rationale":"Set aside the hat as an identification basis after reviewing the prior exposure.",
        "review":input,"expected_review_sha256":eligible["review_sha256"],
        "expected_route_state":{"state":"NO_DECISION"}
    })).await;
    assert_eq!(
        recorded["decision"]["basis"]["result"]["review_sha256"],
        eligible["review_sha256"]
    );
    event
}

async fn trace_the_newspaper_report(
    police: &Case,
    conclusion: Uuid,
    mae_statement: Passage,
) -> (GroundingRouteRef, Uuid) {
    let report = police
        .node(
            "PROPOSITION",
            "Owen's report records a tow truck near the exit.",
            "The report summarizes Mae's original interview.",
        )
        .await;
    let report = police
        .source(
            report,
            "Owen's vehicle report",
            "Owen Pike",
            "Mae reported seeing a tow truck with the Vale logo near the exit.",
        )
        .await;
    let article = police
        .node(
            "PROPOSITION",
            "The newspaper repeats that a tow truck was near the exit.",
            "June attributes the vehicle detail to Owen's report.",
        )
        .await;
    let article = police
        .source(
            article,
            "Tuesday disappearance story",
            "June Reddick",
            "According to Owen's report, a Vale tow truck was seen near the exit.",
        )
        .await;
    let publication = Uuid::new_v4();
    let interview = Uuid::new_v4();
    for (relationship, derived, origin) in [
        (publication, article, report),
        (interview, report, mae_statement),
    ] {
        police.create(&format!("artifact-relationships/{relationship}"),json!({
            "subject_artifact_id":derived.artifact,"subject_representation_id":derived.representation,
            "object_artifact_id":origin.artifact,"object_representation_id":origin.representation,
            "relationship_type":"DERIVED_FROM","qualification":"The passage attributes its vehicle detail to this source.",
            "available_on":"2026-11-18",
        })).await;
    }
    let route = police
        .support(
            conclusion,
            &[article.object],
            "This apparent second account is subject to checking its publication source.",
        )
        .await;
    let review = police.get(&format!(
        "epistemic/artifact-dependence-review/route-use-preview?argument_id={}&grounding_set_id={}&relationship_id={publication}&via_relationship_id={interview}",
        route.argument_id,route.grounding_set_id)).await;
    assert_eq!(
        review["basis"]["review"]["source_representation_id"],
        json!(mae_statement.representation)
    );
    let event = Uuid::new_v4();
    police.create(&format!("epistemic/artifact-dependence-review/route-use/{event}"),json!({
        "argument_id":route.argument_id,"grounding_set_id":route.grounding_set_id,
        "disposition":"SUSPEND","rationale":"The publication carries Mae's observation through Owen's report.",
        "relationship_id":publication,"via_relationship_id":interview,
        "expected_review_sha256":review["review_sha256"],"expected_route_state":review["expected_route_state"]
    })).await;
    (route, event)
}

const WAVE: &str = "Daniel's gesture was directed to the tow truck driver.";

struct CrossingReview {
    analysis: Analysis,
    nina_crossing: GroundingRouteRef,
    nina_wave: GroundingRouteRef,
    jules_crossing: GroundingRouteRef,
    wave_suspension: Uuid,
}

async fn review_ninas_statement(police: &Case, parent: Uuid) -> CrossingReview {
    let crossing = police.node("FINDING","Daniel crossed toward the side exit.",
        "His path through the lot can be considered separately from any contact with the driver.").await;
    let directed_wave = police
        .node(
            "HYPOTHESIS",
            WAVE,
            "An authored interpretation of the gesture, with a potentially limited sightline.",
        )
        .await;
    let nina_cross = police
        .node(
            "PROPOSITION",
            "Nina says she saw Daniel cross the parking lot.",
            "Keep the observed movement distinct from the interpretation of his gesture.",
        )
        .await;
    let nina_gesture = police
        .node(
            "PROPOSITION",
            "Nina says Daniel made a gesture toward the truck.",
            "This records her account, including her interpretation.",
        )
        .await;
    let claimed_position = police
        .node(
            "PROPOSITION",
            "Nina first says she stood at the college entrance.",
            "Her original account of where she stood.",
        )
        .await;
    let nina_interview = police
        .source(
            nina_cross,
            "Nina's initial statement",
            "Nina Shah",
            "I was by the entrance. I saw Daniel cross and wave toward the tow truck driver.",
        )
        .await;
    for detail in [nina_gesture, claimed_position] {
        police.attach(detail, nina_interview.representation).await;
    }
    let nina_crossing = police
        .support(
            crossing,
            &[nina_cross],
            "The crossing is a distinct part of Nina's account.",
        )
        .await;
    let nina_wave = police
        .support(
            directed_wave,
            &[nina_gesture, claimed_position],
            "Interpreting the gesture toward a driver relies on the claimed sightline.",
        )
        .await;

    let jules = police
        .node(
            "PROPOSITION",
            "Jules independently recalls Daniel crossing toward the side exit.",
            "Owen asked Jules what else he saw after the original truck question.",
        )
        .await;
    let jules_interview = police
        .source(
            jules,
            "Jules's follow-up interview",
            "Jules Navarro",
            "I saw Daniel cross toward the side exit while I was waiting for my ride.",
        )
        .await;
    let jules_crossing = police
        .support(
            crossing,
            &[jules],
            "Jules's follow-up supplies a second route for the crossing.",
        )
        .await;
    let with_nina = police.analyze(Some(parent)).await;
    for route in [nina_crossing, nina_wave, jules_crossing] {
        with_nina.check_route(route, None);
    }

    let actual_position = police
        .node(
            "PROPOSITION",
            "Nina corrects her location to Sam's passenger seat.",
            "Her new statement changes the location from which she observed the lot.",
        )
        .await;
    let corrected = police
        .source(
            actual_position,
            "Nina's corrected statement",
            "Nina Shah",
            "I was in Sam's passenger seat near the pillar. I did not stand at the entrance.",
        )
        .await;
    police
        .supersede(
            claimed_position,
            actual_position,
            "Nina's later statement corrects where she observed the lot.",
        )
        .await;
    let checked_position = police.node("PROPOSITION","The investigator's location check indicates a view of the crossing with the cab obscured.",
        "The investigator records the two sightlines separately.").await;
    let location_check = police.source(checked_position,"Recorded check of Sam's parking position","Owen Pike",
        "From the passenger position the path across the lot is visible; a pillar blocks the cab.").await;
    assert_ne!(corrected.representation, location_check.representation);

    let crossing_suspension = police
        .decide(
            nina_crossing,
            "SUSPEND",
            None,
            &[actual_position],
            "Temporarily set aside Nina's passages pending separate review of the sightlines.",
        )
        .await;
    let wave_suspension = police.decide(nina_wave,"SUSPEND",None,&[actual_position],
        "Temporarily set aside Nina's passages while her stated observation position is in question.").await;
    let suspended = police.analyze(Some(with_nina.id)).await;
    suspended.check_route(nina_crossing, Some(crossing_suspension));
    suspended.check_route(nina_wave, Some(wave_suspension));
    suspended.check_route(jules_crossing, None);

    let resumed = police
        .decide(
            nina_crossing,
            "USE",
            Some(crossing_suspension),
            &[checked_position, jules_interview.object],
            "Use Nina's account of the crossing given the view from the checked location.",
        )
        .await;
    let analysis = police.analyze(Some(suspended.id)).await;
    analysis.check_route(nina_crossing, None);
    analysis.check_route(nina_wave, Some(wave_suspension));
    analysis.check_route(jules_crossing, None);
    assert_eq!(
        case_row(
            &analysis.support,
            "routes",
            "grounding_set_id",
            nina_crossing.grounding_set_id
        )["use_decision_id"],
        json!(resumed)
    );
    let epistemic = police
        .get(&format!("analysis-snapshots/{}/bff/epistemic", analysis.id))
        .await;
    assert!(
        epistemic["claims"]
            .as_array()
            .unwrap()
            .iter()
            .any(|claim| claim["kind"] == "UNCERTAINTY"
                && claim["text"] == format!("No active route for {WAVE}"))
    );
    let list = police
        .get(&format!(
            "epistemic/route-use-decisions?basis_kind=INVESTIGATOR&basis_id={actual_position}"
        ))
        .await;
    assert_eq!(list["records"].as_array().unwrap().len(), 2);
    let recorded = police
        .get(&format!(
            "epistemic/route-use-decisions/{crossing_suspension}"
        ))
        .await;
    assert_eq!(recorded["next_event_id"], json!(resumed));
    assert_eq!(
        recorded["decision"]["basis"]["result"]["materials"][0]["representation_ids"],
        json!([corrected.representation])
    );
    CrossingReview {
        analysis,
        nina_crossing,
        nina_wave,
        jules_crossing,
        wave_suspension,
    }
}

async fn record_friday_review(audit: &Case, analysis: Uuid) {
    let root = format!("analysis-snapshots/{analysis}");
    let decision = Uuid::new_v4();
    let path = format!("{root}/decision-points/{decision}");
    audit.create(&path,json!({
        "question":"What can the audit bring to Friday's contract review?",
        "context_note":"The renewal vote is scheduled for Friday. The invoice and access arrangements remain distinct questions."
    })).await;
    let defer = Uuid::new_v4();
    audit.create(&format!("{path}/options/{defer}"),json!({
        "ordinal":1,"text":"Refer the unresolved quarry charge for a documented follow-up.",
        "tradeoff_note":"The charge remains open while the reviewer seeks a record of completion."
    })).await;
    audit.create(&format!("{path}/options/{}",Uuid::new_v4()),json!({
        "ordinal":2,"text":"Proceed with the contract review while disclosing the unresolved charge.",
        "tradeoff_note":"The deadline remains, and the decision maker must weigh that outstanding issue."
    })).await;
    let readiness = audit.create(&format!("{path}/readiness/{}",Uuid::new_v4()),json!({
        "subject_label":"Quarry charge","readiness":"NOT_READY",
        "rationale":"The invoice and dispatch chronology leave actual completion unresolved.",
        "unresolved_unknowns":"Whether the quarry removal took place and whether Caleb took the keys.",
        "reversal_conditions":[{"condition_id":Uuid::new_v4(),"condition_text":"An independent contemporaneous record establishing actual completion.",
            "impact":"MAY_REVERSE"}]
    })).await;
    assert_eq!(readiness["readiness"], "NOT_READY");
    assert_eq!(readiness["human_owns_decision"], true);
    let selection = audit.create(&format!("{path}/selections/{}",Uuid::new_v4()),json!({
        "kind":"SELECTED","option_id":defer,"note":"Ruth records a bounded follow-up for Friday's review."
    })).await;
    assert_eq!(selection["selection_means_executed"], false);
    let package = audit.get(&format!("{root}/decision-points")).await;
    assert_eq!(package["package_executes_actions"], false);
    let item = case_row(&package, "decisions", "decision_id", decision);
    assert_eq!(item["selected_option_id"], json!(defer));
    assert_eq!(item["options"].as_array().unwrap().len(), 2);
    assert_eq!(item["selection_means_system_recommendation"], false);
}

async fn replay_pickup_message(
    police: &Case,
    friday: &Analysis,
    jules: GroundingRouteRef,
) -> (Analysis, Uuid) {
    const FRIDAY_REVIEW: &str = "2026-11-20";
    const RECEIPT_DATE: &str = "2026-11-27";
    const MESSAGE: &str = "Caleb said he could give me a lift. I'm heading to the side exit.";
    const METHOD: &str = "Owen transcribed the message that its recipient voluntarily showed him on their phone after the appeal about rides.";

    let sent = police
        .node(
            "PROPOSITION",
            "Daniel sent the message on the evening of November 17.",
            "Owen records the date displayed alongside the message.",
        )
        .await;
    let dm = police
        .record_passage(
            sent,
            "CHAT_THREAD",
            "Daniel's direct message to recipient DM-01",
            json!({
                "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"USER",
                "producer_label":"Owen Pike","production_method":METHOD,
                "scope_locator":"Single message attributed to Daniel in the conversation with DM-01",
                "content":MESSAGE,"completeness_status":"PARTIAL",
                "limitations":"Owen viewed the displayed excerpt. The rest of the conversation and the device contents were outside the scope of what he received."
            }),
        )
        .await;
    let received = police
        .node(
            "PROPOSITION",
            "Recipient DM-01 showed Owen the message on November 27.",
            "Owen records the voluntary disclosure after his appeal for information on rides.",
        )
        .await;
    let receipt = police
        .source(
            received,
            "Owen's intake note",
            "Owen Pike",
            "On November 27, after the appeal about rides, recipient DM-01 voluntarily displayed Daniel's November 17 message on their own phone. I transcribed that excerpt.",
        )
        .await;

    let order = Uuid::new_v4();
    police.create(&format!("epistemic/chronology/order-reports/{order}"), json!({
        "earlier":dm.anchor(),"later":receipt.anchor(),"source":receipt.anchor(),"available_on":RECEIPT_DATE
    })).await;
    let comparison = |cutoff| {
        json!({
            "left":dm.anchor(),"right":receipt.anchor(),"report_ids":[order],"known_through":cutoff,
        })
    };
    let compare = "epistemic/chronology/compare";
    let before = police
        .post(compare, comparison(FRIDAY_REVIEW), StatusCode::OK)
        .await;
    assert_eq!(before["order"], "UNDETERMINED");
    assert_eq!(before["unavailable_report_ids"], json!([order]));
    let after = police
        .post(compare, comparison(RECEIPT_DATE), StatusCode::OK)
        .await;
    assert_eq!(after["order"], "LEFT_BEFORE_RIGHT");
    assert_eq!(after["left_before_right"][0]["source"], receipt.anchor());

    let intended_exit = police
        .node(
            "FINDING",
            "Daniel said he was heading to the side exit.",
            "This is Daniel's stated destination. Jules supplies the separate observation of his crossing.",
        )
        .await;
    let attributed_offer = police
        .node(
            "FINDING",
            "Daniel attributed an offer of a ride to Caleb.",
            "Daniel's wording supplies an attribution about the offer.",
        )
        .await;
    let intended_exit_route = police
        .support(intended_exit, &[sent], "Daniel names the exit in the DM.")
        .await;
    let offer_route = police
        .support(attributed_offer, &[sent], "Daniel names Caleb in the DM.")
        .await;
    let gap = police
        .node(
            "INFORMATION_GAP",
            "Whether Daniel was picked up, and who and what vehicle were involved.",
            "The available observations reach only as far as Daniel's crossing.",
        )
        .await;
    let question = police
        .node(
            "QUESTION",
            "Did anyone pick Daniel up at the side exit, and if so, who and in what vehicle?",
            "The stated plan supplies a specific place to ask about.",
        )
        .await;
    police
        .create(
            &format!("epistemic/relations/{}", Uuid::new_v4()),
            json!({
                "family":"CONTEXTUAL","kind":"ADDRESSES_GAP","left_object_id":question,
                "right_object_id":gap,"rationale":"Establish what happened after the crossing."
            }),
        )
        .await;

    let analysis = police.analyze(Some(friday.id)).await;
    for route in [jules, intended_exit_route, offer_route] {
        analysis.check_route(route, None);
    }
    let excerpt = analysis.received(dm).unwrap();
    assert_eq!(excerpt["content"], MESSAGE);
    for (route, finding) in [
        (intended_exit_route, intended_exit),
        (offer_route, attributed_offer),
    ] {
        let row = case_row(
            &analysis.support,
            "routes",
            "grounding_set_id",
            route.grounding_set_id,
        );
        assert_eq!(row["conclusion_object_id"], json!(finding));
        assert_eq!(row["grounds"].as_array().unwrap().len(), 1);
        assert_eq!(row["grounds"][0]["object_id"], json!(sent));
    }
    assert_eq!(
        analysis.support["routes"].as_array().unwrap().len(),
        friday.support["routes"].as_array().unwrap().len() + 2
    );
    assert!(friday.received(dm).is_none());
    friday.check_route(jules, None);
    friday.check_archive(police).await;
    let history = police.get(&format!("{}/analysis-history", dm.path())).await;
    assert_eq!(history["records"].as_array().unwrap().len(), 1);
    assert_eq!(history["records"][0]["analysis_id"], json!(analysis.id));

    let before_selection = police.get("epistemic/workbench").await;
    assert_eq!(before_selection["question_decisions"], json!([]));
    let assessment = Uuid::new_v4();
    let relevance = police.create(&format!("epistemic/assessments/{assessment}"), json!({
        "target":{"kind":"OBJECT","object_id":question},
        "dimension":"RELEVANCE","result":"RELEVANT","confidence":"HIGH",
        "criterion":"Potential to clarify what happened after the crossing",
        "context":"Owen's disappearance inquiry after the new intake",
        "rationale":"The message identifies a specific departure point and a possible arrangement to check.",
        "grounds":[{"kind":"OBJECT","object_id":sent}],
    })).await;
    let decision = Uuid::new_v4();
    let selected = police
        .create(
            &format!("epistemic/question-decisions/{decision}"),
            json!({
                "question_id":question,"considered_question_ids":[question],
                "assessment_event_ids":[assessment],"disposition":"PURSUE_NEXT",
                "rationale":"Owen will seek accounts or records of what happened at the side exit."
            }),
        )
        .await["decision"]
        .clone();
    assert_eq!(selected["decision_id"], json!(decision));
    assert_eq!(selected["input"]["disposition"], "PURSUE_NEXT");
    let workbench = police.get("epistemic/workbench").await;
    let saved = case_row(&workbench, "question_decisions", "decision_id", decision);
    assert_eq!(saved["input"]["assessment_event_ids"], json!([assessment]));
    assert_eq!(saved["recorded_by"], selected["recorded_by"]);
    assert_eq!(saved["recorded_by"], relevance["assessment"]["recorded_by"]);
    let inquiry = case_row(
        &workbench,
        "question_inquiries",
        "question_object_id",
        question,
    );
    assert_eq!(inquiry["addressed_gaps"][0]["target_object_id"], json!(gap));
    assert_eq!(
        case_row(&workbench, "nodes", "object_id", gap)["kind"],
        "INFORMATION_GAP"
    );
    assert_eq!(workbench["arguments"], before_selection["arguments"]);
    (analysis, gap)
}

async fn replay_pickup_group(police: &Case, dm_analysis: &Analysis, pickup_gap: Uuid) -> Analysis {
    const CROP_DATE: &str = "2026-11-30";
    const DISCLOSURE_DATE: &str = "2026-12-01";
    const DECLINE: &str = "Caleb: I can't make it.";
    const REQUEST: &str = "Caleb: I asked someone else to pick Daniel up.";
    let expanded_text = format!("{DECLINE}\n{REQUEST}");
    let caleb = police.actor("Caleb").await;
    let owen = police.actor("Owen Pike").await;

    let crop_report = police
        .node(
            "PROPOSITION",
            "Caleb showed Owen a cropped screenshot from the rides group.",
            "The screenshot displays one line attributed to Caleb.",
        )
        .await;
    let crop = police
        .record_passage(
            crop_report,
            "SCREENSHOT",
            "Rides group screenshot shown by Caleb",
            json!({
                "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"USER",
                "producer_label":"Owen Pike","content":DECLINE,"completeness_status":"PARTIAL",
                "production_method":"Owen transcribed the cropped screenshot Caleb voluntarily showed him.",
                "scope_locator":"One visible line by Caleb in the rides group",
                "limitations":"The adjacent messages were outside the displayed crop."
            }),
        )
        .await;
    let decline = police
        .node(
            "FINDING",
            "In the rides group, Caleb wrote that he could not make it.",
            "The excerpt supports the attributed statement about his own availability.",
        )
        .await;
    let cropped_decline = police
        .support(
            decline,
            &[crop_report],
            "Owen transcribed the visible line.",
        )
        .await;
    let crop_analysis = police.analyze(Some(dm_analysis.id)).await;
    assert!(dm_analysis.received(crop).is_none());
    assert_eq!(crop_analysis.received(crop).unwrap()["content"], DECLINE);
    crop_analysis.check_route(cropped_decline, None);
    assert_eq!(
        crop_analysis.support["routes"].as_array().unwrap().len(),
        dm_analysis.support["routes"].as_array().unwrap().len() + 1
    );

    let group_report = police
        .node(
            "PROPOSITION",
            "A rides group member showed Owen two adjacent lines by Caleb in the group.",
            "Member RG-01 showed the passage from their own copy of the conversation.",
        )
        .await;
    let expanded = police
        .record_passage(
            group_report,
            "CHAT_THREAD",
            "Rides group passage shown by member RG-01",
            json!({
                "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"USER",
                "producer_label":"Owen Pike","content":expanded_text,"completeness_status":"PARTIAL",
                "production_method":"Owen transcribed the lines member RG-01 voluntarily showed from their own phone.",
                "scope_locator":"The matching line by Caleb and his immediately following line in the rides group",
                "limitations":"The member showed only this portion of the thread."
            }),
        )
        .await;
    let relation_id = Uuid::new_v4();
    let relation_path = format!("artifact-relationships/{relation_id}");
    let relationship = police
        .create(
            &relation_path,
            json!({
                "subject_artifact_id":crop.artifact,"subject_representation_id":crop.representation,
                "object_artifact_id":expanded.artifact,"object_representation_id":expanded.representation,
                "relationship_type":"CLAIMED_TO_BE_DERIVED_FROM","available_on":DISCLOSURE_DATE,
                "qualification":"Owen matched the group, author and visible line. The two acquisitions show the same original group statement."
            }),
        )
        .await;
    assert_eq!(relationship["relationship_is_verified"], false);
    police
        .expect_missing(&format!("{relation_path}?known_through={CROP_DATE}"))
        .await;

    let expanded_decline = police
        .support(
            decline,
            &[group_report],
            "The wider passage repeats Caleb's first line.",
        )
        .await;
    let attributed_request = police
        .node(
            "FINDING",
            "Caleb wrote that he asked someone else to pick Daniel up.",
            "This is Caleb's account of a request.",
        )
        .await;
    let request_route = police
        .support(
            attributed_request,
            &[group_report],
            "The next line attributes the request to Caleb.",
        )
        .await;
    let omission = police
        .node(
            "FINDING",
            "The crop leaves out Caleb's next line about asking someone else.",
            "Owen compared the matching first line and the next line shown by RG-01.",
        )
        .await;
    let omission_route = police
        .support(
            omission,
            &[crop_report, group_report],
            "Compare the scope and text of the two passages.",
        )
        .await;
    let omission_event = Uuid::new_v4();
    police
        .create(
            &format!("epistemic/actor-states/{omission_event}"),
            json!({
                "subject_actor_id":caleb,"counterparty_actor_id":owen,"target_object_id":omission,
                "dimension":"NARRATIVE_OMISSION","judgment":"INDICATED",
                "context":"Caleb's disclosure of the cropped rides group screenshot to Owen",
                "temporal_scope":"Between the screenshot disclosure and the comparison with the wider passage",
                "rationale":"The visible line matches. The line about Caleb's reported request is outside the crop."
            }),
        )
        .await;

    let workbench = police.get("epistemic/workbench").await;
    let diagnostic = case_row(
        &workbench,
        "reasoning_diagnostics",
        "conclusion_object_id",
        decline,
    );
    let dependence = case_row(
        diagnostic,
        "artifact_dependence_reviews",
        "relationship_id",
        relation_id,
    );
    assert_eq!(dependence["routes_to_review"], json!([cropped_decline]));
    assert_eq!(dependence["source_routes"], json!([expanded_decline]));
    let caleb_states: Vec<_> = workbench["actor_epistemic_states"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|state| state["input"]["subject_actor_id"] == json!(caleb))
        .collect();
    assert_eq!(caleb_states.len(), 1);
    assert_eq!(caleb_states[0]["event_id"], json!(omission_event));
    assert_eq!(caleb_states[0]["input"]["dimension"], "NARRATIVE_OMISSION");
    assert_eq!(
        case_row(&workbench, "nodes", "object_id", pickup_gap)["kind"],
        "INFORMATION_GAP"
    );

    let analysis = police.analyze(Some(crop_analysis.id)).await;
    for (route, passages) in [
        (cropped_decline, &[crop][..]),
        (expanded_decline, &[expanded][..]),
        (request_route, &[expanded][..]),
        (omission_route, &[crop, expanded][..]),
    ] {
        analysis.check_route(route, None);
        let row = case_row(
            &analysis.support,
            "routes",
            "grounding_set_id",
            route.grounding_set_id,
        );
        assert_eq!(row["grounds"].as_array().unwrap().len(), passages.len());
        for passage in passages {
            let ground = case_row(row, "grounds", "object_id", passage.object);
            assert_eq!(
                ground["artifact_representation_ids"],
                json!([passage.representation])
            );
        }
    }
    let routes = analysis.support["routes"].as_array().unwrap();
    let previous_routes = crop_analysis.support["routes"].as_array().unwrap();
    assert_eq!(routes.len(), previous_routes.len() + 3);
    assert!(previous_routes.iter().all(|route| routes.contains(route)));
    assert_eq!(
        analysis.received(crop).unwrap(),
        crop_analysis.received(crop).unwrap()
    );
    assert_eq!(
        analysis.received(expanded).unwrap()["content"],
        expanded_text
    );
    assert!(crop_analysis.received(expanded).is_none());
    assert!(dm_analysis.received(expanded).is_none());

    for prior in [dm_analysis, &crop_analysis] {
        prior.check_archive(police).await;
        let frozen = cross_case_packet(&police.setup, prior.id)
            .await
            .frozen_input;
        assert!(
            frozen
                .artifact_relationships
                .iter()
                .all(|row| row.relationship_id != relation_id)
        );
    }
    let frozen = cross_case_packet(&police.setup, analysis.id)
        .await
        .frozen_input;
    let origin = frozen
        .artifact_relationships
        .iter()
        .find(|row| row.relationship_id == relation_id)
        .unwrap();
    assert_eq!(origin.subject_representation_id, Some(crop.representation));
    assert_eq!(
        origin.object_representation_id,
        Some(expanded.representation)
    );
    assert!(!origin.relationship_is_verified);
    let history = police
        .get(&format!("{}/analysis-history", expanded.path()))
        .await;
    assert_eq!(history["records"].as_array().unwrap().len(), 1);
    assert_eq!(history["records"][0]["analysis_id"], json!(analysis.id));
    analysis
}

async fn replay_pickup_request(police: &Case, group: &Analysis, pickup_gap: Uuid) -> Analysis {
    const REQUEST: &str = "Caleb: Can you pick Daniel up at the side exit tonight?";
    const REPLY: &str = "Sam: I can try.";
    let named = police
        .node(
            "PROPOSITION",
            "Caleb told Owen that he asked Sam Holt by direct message on the night Daniel disappeared.",
            "Caleb identifies the person and channel when Owen follows up about the group message.",
        )
        .await;
    police.source(named, "Caleb's follow-up interview", "Caleb Ward",
        "I sent Sam Holt a direct message that evening and asked him to pick Daniel up at the side exit.").await;
    let named_finding = police
        .node(
            "FINDING",
            "Caleb identified Sam Holt as the person he says he asked.",
            "The identification is Caleb's account in his follow-up interview.",
        )
        .await;
    let named_route = police
        .support(
            named_finding,
            &[named],
            "Attribute the identification to Caleb.",
        )
        .await;
    let interview = police.analyze(Some(group.id)).await;
    interview.check_added_routes(group, &[named_route]);

    let request = police
        .node("PROPOSITION", "The message shown by Sam contains Caleb's request that Sam pick up Daniel.",
            "Owen separately interviewed Sam and transcribed the two lines Sam offered to show him.")
        .await;
    let reply = police
        .node(
            "PROPOSITION",
            "In the displayed exchange, Sam replied that he could try.",
            "The reply is scoped to the same displayed exchange.",
        )
        .await;
    let exchange = format!("{REQUEST}\n{REPLY}");
    let dm = police.record_passage(
        request,
        "CHAT_THREAD",
        "Caleb and Sam's direct messages shown by Sam",
        json!({
            "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"USER",
            "producer_label":"Owen Pike","content":exchange,"completeness_status":"PARTIAL",
            "production_method":"Owen transcribed two lines that Sam voluntarily displayed on his own phone during a separate interview.",
            "scope_locator":"The request and its immediate reply in the direct conversation between Caleb and Sam, displayed as November 17",
            "limitations":"Only these two messages were displayed."
        }),
    ).await;
    police.attach(reply, dm.representation).await;

    let requested = police
        .node(
            "FINDING",
            "Caleb asked Sam to pick Daniel up at the side exit.",
            "The request is present in the exchange shown by its recipient.",
        )
        .await;
    let tentative = police
        .node(
            "FINDING",
            "Sam replied that he could try to pick Daniel up.",
            "The wording leaves a definite commitment and actual pickup unestablished.",
        )
        .await;
    let request_route = police
        .support(
            requested,
            &[request],
            "Read the request as displayed by Sam.",
        )
        .await;
    let reply_route = police
        .support(
            tentative,
            &[reply],
            "Preserve the qualified wording of Sam's reply.",
        )
        .await;
    let workbench = police.get("epistemic/workbench").await;
    assert_eq!(
        case_row(&workbench, "nodes", "object_id", pickup_gap)["kind"],
        "INFORMATION_GAP"
    );
    let analysis = police.analyze(Some(interview.id)).await;
    analysis.check_added_routes(&interview, &[request_route, reply_route]);
    assert_eq!(analysis.received(dm).unwrap()["content"], exchange);
    for (route, object) in [(request_route, request), (reply_route, reply)] {
        let row = case_row(
            &analysis.support,
            "routes",
            "grounding_set_id",
            route.grounding_set_id,
        );
        let ground = case_row(row, "grounds", "object_id", object);
        assert_eq!(
            ground["artifact_representation_ids"],
            json!([dm.representation])
        );
    }
    for prior in [group, &interview] {
        assert!(prior.received(dm).is_none());
        prior.check_archive(police).await;
    }
    let history = police.get(&format!("{}/analysis-history", dm.path())).await;
    assert_eq!(history["records"].as_array().unwrap().len(), 1);
    assert_eq!(history["records"][0]["analysis_id"], json!(analysis.id));
    analysis
}

async fn close_pickup_review(police: &Case, exchange: &Analysis, gap: Uuid) -> Analysis {
    let sam = police
        .node(
            "PROPOSITION",
            "Sam says he waited by the side exit and left alone.",
            "His follow-up account describes what he did after replying to Caleb.",
        )
        .await;
    police.source(sam, "Sam's follow-up about the side exit", "Sam Holt",
        "I went over to the side exit and waited. Daniel never came up to me. I left by myself.").await;
    let attendant = police
        .node(
            "PROPOSITION",
            "Inez saw Sam by his car near the side exit during her closing round.",
            "Her own observation covers the brief time she passed the car.",
        )
        .await;
    police.source(attendant, "Parking attendant's observation", "Inez Vidal",
        "I recognized Sam beside his car when I went to close the parking desk. I went inside to finish the log. I didn't see his car leave.").await;
    let presence = police
        .node(
            "FINDING",
            "Inez independently placed Sam by his car near the side exit.",
            "Her observation supplies presence during her round.",
        )
        .await;
    let account = police
        .node(
            "FINDING",
            "Sam reported waiting at the exit and leaving alone.",
            "What happened when he departed is supplied by Sam's account.",
        )
        .await;
    let presence_route = police
        .support(
            presence,
            &[attendant],
            "Limit Inez's account to her observation window.",
        )
        .await;
    let account_route = police
        .support(account, &[sam], "Attribute the departure account to Sam.")
        .await;
    let analysis = police.analyze(Some(exchange.id)).await;
    analysis.check_added_routes(exchange, &[presence_route, account_route]);
    exchange.check_archive(police).await;

    let workbench = police.get("epistemic/workbench").await;
    assert_eq!(
        case_row(&workbench, "nodes", "object_id", gap)["kind"],
        "INFORMATION_GAP"
    );
    let decision = Uuid::new_v4();
    let path = format!(
        "analysis-snapshots/{}/decision-points/{decision}",
        analysis.id
    );
    police.create(&path, json!({
        "question":"What can Owen conclude at the end of the rides follow-up?",
        "context_note":"The request and Sam's presence have evidence. The observation window does not cover his departure."
    })).await;
    let hold = Uuid::new_v4();
    police.create(&format!("{path}/options/{hold}"), json!({
        "ordinal":1,"text":"Close this review and keep the pickup question open for fresh evidence.",
        "tradeoff_note":"The current material locates Sam and leaves any encounter with Daniel unresolved."
    })).await;
    let readiness = police.create(&format!("{path}/readiness/{}", Uuid::new_v4()), json!({
        "subject_label":"Pickup at the side exit","readiness":"NOT_READY",
        "rationale":"Inez observed Sam for only part of the time he says he was near the exit.",
        "unresolved_unknowns":"What happened after Daniel crossed and whether anyone picked him up.",
        "reversal_conditions":[{"condition_id":Uuid::new_v4(),"condition_text":"An independent account or contemporaneous record covering the departure or an encounter with Daniel.",
            "impact":"MAY_REVERSE"}]
    })).await;
    assert_eq!(readiness["readiness"], "NOT_READY");
    assert_eq!(readiness["human_owns_decision"], true);
    let selection = police.create(&format!("{path}/selections/{}", Uuid::new_v4()), json!({
        "kind":"SELECTED","option_id":hold,"note":"Owen closes the current follow-up with the event and the disappearance still open."
    })).await;
    assert_eq!(selection["selection_means_executed"], false);
    let package = police
        .get(&format!(
            "analysis-snapshots/{}/decision-points",
            analysis.id
        ))
        .await;
    let review = case_row(&package, "decisions", "decision_id", decision);
    assert_eq!(review["selected_option_id"], json!(hold));
    analysis
}

#[tokio::test]
async fn alder_bend_replays_the_disappearance_and_renewal_review() {
    let police = police_case().await;
    let mara = police.actor("Mara Ellis").await;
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
    let mae_statement = police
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

    let jules_first = police
        .node(
            "PROPOSITION",
            "Jules first reports seeing a tow truck reverse.",
            "The initial interview asks about the truck and records that answer.",
        )
        .await;
    let jules_passage = police
        .source(
            jules_first,
            "Jules's initial vehicle interview",
            "Jules Navarro",
            "I saw a tow truck reverse in the lot while I waited for my ride.",
        )
        .await;
    let jules_vehicle_route = police
        .support(
            truck,
            &[jules_first],
            "Jules reports a vehicle independently of Mae's logo identification.",
        )
        .await;
    let (press_route, press_suspension) =
        trace_the_newspaper_report(&police, truck, mae_statement).await;
    let original = police.analyze(None).await;
    for route in [mae_route, mara_truck_route, hat_route, leon_route] {
        original.check_route(route, None);
    }
    original.check_route(jules_vehicle_route, None);
    original.check_route(press_route, Some(press_suspension));
    assert!(original.received(jules_passage).is_some());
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
    let correction = correct_the_audit_sighting(&audit, &police).await;
    let crossing = review_ninas_statement(&police, police_second.id).await;
    crossing.analysis.check_route(early_route, None);
    let audit_final = interpret_dispatch_field(&audit, &correction).await;
    let audited_keys = distinguish_authorization_from_key_use(&audit, audit_final.id).await;
    audited_keys.check_route(audit.billed_route, None);
    let received =
        receive_claires_correction(&police, &audit, &correction, police_sighting, early_route)
            .await;
    let police_after_receipt = police.analyze(Some(crossing.analysis.id)).await;
    police_after_receipt.check_route(received.original_route, Some(received.original_decision));
    police_after_receipt.check_route(received.approximate_route, None);
    assert!(audit.baseline.received(correction.declaration).is_none());
    assert!(crossing.analysis.received(correction.declaration).is_none());
    assert!(
        correction
            .analysis
            .received(correction.clock_record)
            .is_some()
    );
    assert!(
        police_after_receipt
            .received(correction.clock_record)
            .is_none()
    );
    let forwarded = police_after_receipt
        .received(correction.declaration)
        .unwrap();
    assert_eq!(forwarded["producer_label"], "Claire Mercer");
    assert_eq!(
        forwarded["transfer_origin"]["source_situation_id"],
        json!(audit.case.setup.situation)
    );
    assert_eq!(
        police_after_receipt
            .received
            .iter()
            .filter(|representation| representation["representation_id"]
                == json!(correction.declaration.representation))
            .count(),
        1
    );
    let archive = police
        .get(&format!(
            "{}/analysis-history",
            correction.declaration.path()
        ))
        .await;
    assert_eq!(archive["records"].as_array().unwrap().len(), 1);
    assert_eq!(
        archive["records"][0]["analysis_id"],
        json!(police_after_receipt.id)
    );
    let hat_suspension = review_maras_hat(&police, mara, mara_interview, hat_route).await;
    let police_after_photo = police.analyze(Some(police_after_receipt.id)).await;
    police_after_photo.check_route(hat_route, Some(hat_suspension));
    police_after_photo.check_route(mara_truck_route, None);
    police_after_photo.check_route(mae_route, None);
    police_after_photo.check_route(crossing.nina_crossing, None);
    police_after_photo.check_route(crossing.nina_wave, Some(crossing.wave_suspension));
    police_after_photo.check_route(crossing.jules_crossing, None);
    police_after_photo.check_route(leon_route, None);
    let withdrew = police
        .node(
            "PROPOSITION",
            "Leon says he could not see the cab.",
            "His follow-up withdraws his earlier identification.",
        )
        .await;
    police
        .source(
            withdrew,
            "Leon's follow-up interview",
            "Leon Pratt",
            "I couldn't see the cab. I had heard people saying Frank was driving.",
        )
        .await;
    let revision = police
        .supersede(
            leon,
            withdrew,
            "Record Leon's correction separately from Mara's exposure.",
        )
        .await;
    assert_affected(
        &police.get("epistemic/workbench").await,
        revision,
        leon_route,
    );
    let leon_suspension = police
        .decide(
            leon_route,
            "SUSPEND",
            None,
            &[withdrew],
            "Leon's corrected account supplies no direct view of the driver.",
        )
        .await;
    let police_final = police.analyze(Some(police_after_photo.id)).await;
    police_final.check_route(leon_route, Some(leon_suspension));
    police_final.check_route(hat_route, Some(hat_suspension));
    police_final.check_route(mara_truck_route, None);
    police_final.check_route(mae_route, None);
    police_final.check_route(crossing.jules_crossing, None);
    police_final.check_route(jules_vehicle_route, None);
    police_final.check_route(press_route, Some(press_suspension));
    police_final.check_route(received.approximate_route, None);
    let final_claims = police
        .get(&format!(
            "analysis-snapshots/{}/bff/epistemic",
            police_final.id
        ))
        .await;
    assert!(
        final_claims["claims"]
            .as_array()
            .unwrap()
            .iter()
            .any(|claim| claim["kind"] == "UNCERTAINTY"
                && claim["text"] == "No active route for Frank Vale was driving the tow truck.")
    );
    assert_eq!(
        case_row(
            &police.get("epistemic/workbench").await,
            "nodes",
            "object_id",
            whereabouts
        )["kind"],
        "INFORMATION_GAP"
    );
    record_friday_review(&audit.case, audited_keys.id).await;
    for archived in [
        &original,
        &police_second,
        &crossing.analysis,
        &police_after_receipt,
    ] {
        archived.check_archive(&police).await;
    }
    for archived in [&audit.baseline, &correction.analysis, &audit_final] {
        archived.check_archive(&audit.case).await;
    }
    let audit_delta = audit
        .case
        .get(&format!("analysis-snapshots/{}/delta", audit.baseline.id))
        .await;
    assert_eq!(audit_delta["changed_workbench_route_use_count"], 3);
    let audit_revision = audit
        .case
        .get(&format!(
            "analysis-snapshots/{}/reanalysis-revision",
            audit_final.id
        ))
        .await;
    assert_eq!(
        audit_revision["prior_analysis_id"],
        json!(correction.analysis.id)
    );
    let changed = &audit_revision["workbench_route_changes"];
    assert_eq!(
        changed
            .as_array()
            .unwrap()
            .iter()
            .filter(
                |route| route["grounding_set_id"] == json!(audit.call_route.grounding_set_id)
                    && route["prior"]["disposition"] == "USE"
                    && route["current"]["disposition"] == "SUSPEND"
            )
            .count(),
        1
    );
    assert_eq!(
        case_row(
            &audit.case.get("epistemic/workbench").await,
            "nodes",
            "object_id",
            audit.execution_gap
        )["kind"],
        "INFORMATION_GAP"
    );
    let (dm_analysis, pickup_gap) =
        replay_pickup_message(&police, &police_final, crossing.jules_crossing).await;
    let group = replay_pickup_group(&police, &dm_analysis, pickup_gap).await;
    let exchange = replay_pickup_request(&police, &group, pickup_gap).await;
    let pickup_review = close_pickup_review(&police, &exchange, pickup_gap).await;
    let renewal =
        later::replay_renewal_summary(&audit, &audited_keys, &police, &pickup_review).await;
    let camera_review = later::replay_parking_camera(&police, &pickup_review).await;
    let eligible = later::replay_excluded_tip(&police, &camera_review).await;
    let welfare = later::replay_driver_and_welfare_check(&police, &eligible).await;
    let quarry = later::replay_quarry_completion(&audit, &renewal, &police, &welfare).await;
    later::replay_final_decisions(&police, &welfare, &audit.case, &quarry).await;
}

#[tokio::test]
async fn alder_bend_route_review_enforces_scoped_material_and_current_human_authority() {
    let police = police_case().await;
    let audit = audit_case(&police).await;
    let conclusion = police
        .node(
            "FINDING",
            "The investigator is reviewing a reported sighting.",
            "A fictional claim.",
        )
        .await;
    let statement = police
        .node(
            "PROPOSITION",
            "A witness reported seeing the vehicle.",
            "The original report.",
        )
        .await;
    let route = police
        .support(
            conclusion,
            &[statement],
            "This route relies on the reported sighting.",
        )
        .await;
    let foreign = audit
        .node(
            "PROPOSITION",
            "This account was recorded only in a different Situation.",
            "The disappearance inquiry has received no copy.",
        )
        .await;
    let event = Uuid::new_v4();
    let path = format!("epistemic/route-use-decisions/{event}");
    let rationale = "Set aside the route while the account is checked.";
    let valid = decision_input(route, "SUSPEND", None, &[statement], rationale);
    let unread = decision_input(route, "SUSPEND", None, &[foreign], rationale);
    police.post(&path, unread, StatusCode::NOT_FOUND).await;
    let duplicate = decision_input(route, "SUSPEND", None, &[statement, statement], rationale);
    police.post(&path, duplicate, StatusCode::BAD_REQUEST).await;
    police.expect_missing(&path).await;

    let admin = PgPoolOptions::new()
        .connect(&std::env::var("NICCOLO_PG_ADMIN_URL").unwrap())
        .await
        .unwrap();
    let reader = authz::provision_token(
        &admin,
        Uuid::new_v4(),
        police.setup.workspace,
        true,
        false,
        1,
    )
    .await
    .unwrap();
    let (status, _) = invoke(
        police.setup.router.clone(),
        request(
            "POST",
            &format!("{}/{path}", police.base()),
            &reader,
            Some(valid.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    police.expect_missing(&path).await;
    let first = police.create(&path, valid.clone()).await;

    let new_event = Uuid::new_v4();
    let renewal = format!("epistemic/route-use-decisions/{new_event}");
    let stale = decision_input(route, "USE", None, &[statement], "Review complete.");
    police.post(&renewal, stale, StatusCode::CONFLICT).await;
    let current = decision_input(route, "USE", Some(event), &[statement], "Review complete.");
    police.create(&renewal, current).await;
    let repeated = police.post(&path, valid, StatusCode::OK).await;
    assert_eq!(repeated["replayed"], true);
    assert_eq!(repeated["decision"], first["decision"]);
    assert_eq!(
        police.get(&renewal).await["previous_event_id"],
        json!(event)
    );
}
