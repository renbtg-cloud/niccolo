//! Bound, explicit HTTP boundary. Not a public Internet deployment template.
//! AuthN/AuthZ decision precedes EVERY workspace read and write. The client
//! may select a workspace but can never authorize itself by merely naming it.
use crate::actors::{self, ActorError};
use crate::analysis_context_summary::{self, AnalysisContextSummaryError};
use crate::analysis_context_usage::{self, AnalysisContextUsageError};
use crate::analysis_coverage::{self, AnalysisCoverageError};
use crate::analysis_delta::{self, AnalysisDeltaError};
use crate::analysis_output::{self, AnalysisOutputError};
use crate::analysis_representation_history;
use crate::analysis_review::{self, AnalysisReviewError};
use crate::analysis_route_history;
use crate::analysis_snapshot::{self, AnalysisSnapshotError};
use crate::artifacts::{
    self, ArtifactError, ArtifactInput, ArtifactRelationshipInput, RepresentationInput,
    StorageReferenceInput,
};
use crate::authz::{self, AuthError, Capability};
use crate::bff_intent::{self, IntentError, IntentRequest};
use crate::bff_operations::{self, BffOperationError, NewOperation, OperationScope};
use crate::clarification::{self, ClarificationError};
use crate::clarification_answer::{self, ClarificationAnswerError};
use crate::collection_provenance::{self, CollectionEventInput, CollectionProvenanceError};
use crate::decision_points::{self, DecisionError, DecisionOption, SelectionEvent};
use crate::decision_readiness::{
    self, DecisionReadinessError, DecisionReadinessInput, ReversalConditionInput,
};
use crate::discovery;
use crate::epistemic_input_draft;
use crate::epistemic_policy_store::{self, NewPolicy, PolicyStoreError};
use crate::epistemic_weights::{self, WeightPolicy, WeightedObservation};
use crate::epistemic_workbench::{self, WorkbenchError};
use crate::epistemic_workbench::{
    chronology, chronology_probe, chronology_snapshot, detail_exposure, event_order,
    exposure_order, public_prominence, route_use, shared_exposure, shared_exposure_queries,
    shared_exposure_snapshot,
};
use crate::epistemic_workbench_prose;
use crate::grounded_claim_weights::{self, DeclaredEvidenceStrength, GroundedWeightError};
use crate::human_credence::{self, CredenceError, NewHumanCredence};
use crate::human_feedback::{self, FeedbackError, HumanResponse};
use crate::human_handoff::{self, HandoffError, SourceRequestEvent};
use crate::hypotheses::{self, HypothesisError};
use crate::hypothesis_portfolio::{self, HypothesisPortfolioError};
use crate::identity::{self, IdentityAction, IdentityError};
use crate::integrity_scope::{self, IntegrityAssessmentInput, IntegrityScopeError};
use crate::model_adapter::{ModelRequest, ModelResponse, ReasoningModel, UnavailableModel};
use crate::observation_retrieval::{self, ObservationSearchError};
use crate::operation_budget::{self, BudgetError};
use crate::postgres_repository::{self, RepositoryError};
use crate::presentation_package::{self, PresentationError};
use crate::purpose_history::{self, NewPurpose, PurposeError};
use crate::question_refs::{self, ReferenceError};
use crate::reanalysis_revision;
use crate::review_governance::{self, HandoffReceipt, ReviewGovernanceError};
use crate::situation_store::{self, ContributionKind, SituationStoreError};
use crate::source_catalog;
use crate::source_scope::{self, SourceScopeError, SourceScopeInput};
use crate::temporal_state::{self, TemporalAssertionInput, TemporalStateError};
use crate::{
    adversarial_dossier, agentic_controller, agentic_runtime, bff_dashboard, bff_epistemic,
    bff_executor, reasoning_handoff, reasoning_packet,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub model: Arc<dyn ReasoningModel>,
}

/// Reject ambiguous authorization headers before either middleware or handler
/// can use one of several possible values. Edge proxies may otherwise choose
/// different credentials from the backend.
fn unique_bearer(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let first = values.next()?;
    if values.next().is_some() {
        return None;
    }
    first.to_str().ok()?.strip_prefix("Bearer ")
}

/// Bind a validated token digest only for the lifetime of the downstream HTTP
/// future. All SQLx workspace transactions apply the digest with SET LOCAL.
async fn request_digest_context(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let raw = unique_bearer(req.headers());
    if let Some(digest) = raw.and_then(|token| authz::credential_digest(token).ok()) {
        return authz::with_auth_digest(digest, next.run(req)).await;
    }
    next.run(req).await
}

/// All responses are privacy-sensitive by default, including framework-level
/// rejections (404/405/413/415), before the request reaches an application handler.
async fn response_security_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert("referrer-policy", "no-referrer".parse().unwrap());
    headers.insert("x-frame-options", "DENY".parse().unwrap());
    headers.insert(
        "content-security-policy",
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
            .parse()
            .unwrap(),
    );
    response
}

async fn frontend_index() -> Html<&'static str> {
    Html(include_str!("../frontend/dist/index.html"))
}

pub fn router(pool: PgPool) -> Router {
    router_with_model(pool, Arc::new(UnavailableModel))
}

pub fn router_with_model(pool: PgPool, model: Arc<dyn ReasoningModel>) -> Router {
    Router::new()
        .route(
            "/",
            get(frontend_index),
        )
        .route("/workbench", get(frontend_index))
        .route("/analysis", get(frontend_index))
        .route("/reasoning", get(frontend_index))
        .route("/feedback", get(frontend_index))
        .route("/identities", get(frontend_index))
        .route("/operations", get(frontend_index))
        .route("/review", get(frontend_index))
        .route("/inspector", get(frontend_index))
        .route(
            "/assets/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../frontend/dist/assets/app.js"),
                )
            }),
        )
        .route(
            "/assets/app.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../frontend/dist/assets/app.css"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../web/app.js"),
                )
            }),
        )
        .route(
            "/api.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../web/api.js"),
                )
            }),
        )
        .route(
            "/state.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../web/state.js"),
                )
            }),
        )
        .route(
            "/styles.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../web/styles.css"),
                )
            }),
        )
        .route("/healthz", get(|| async { Json(json!({"status":"ok"})) }))
        .route("/readyz", get(readiness))
        .route(
            "/v1/workspaces/{workspace}/actors",
            get(list_actors),
        )
        .route(
            "/v1/workspaces/{workspace}/actors/{actor_id}",
            post(create_actor),
        )
        .route(
            "/v1/workspaces/{workspace}/actors/{actor_id}/kind-events/{event}",
            post(record_actor_kind),
        )
        .route(
            "/v1/workspaces/{workspace}/sources/{document}/actor-bindings/{event}",
            post(record_actor_binding),
        )
        .route(
            "/v1/workspaces/{workspace}/identities",
            get(list_identity_subjects),
        )
        .route(
            "/v1/workspaces/{workspace}/identities/{person}",
            post(create_identity),
        )
        .route(
            "/v1/workspaces/{workspace}/identity-events/{event}",
            post(record_identity_event),
        )
        .route(
            "/v1/workspaces/{workspace}/documents/{document}/identities",
            get(effective_identities),
        )
        .route(
            "/v1/workspaces/{workspace}/documents/{document}/identity-history",
            get(identity_history),
        )
        .route(
            "/v1/workspaces/{workspace}/hypotheses",
            get(list_hypotheses),
        )
        .route(
            "/v1/workspaces/{workspace}/hypotheses/{hypothesis}",
            post(record_hypothesis),
        )
        .route("/v1/workspaces/{workspace}/questions", get(list_questions))
        .route(
            "/v1/workspaces/{workspace}/questions/{question}",
            post(create_question),
        )
        .route(
            "/v1/workspaces/{workspace}/questions/{question}/feedback/{event}",
            post(record_feedback),
        )
        .route(
            "/v1/workspaces/{workspace}/questions/{question}/feedback",
            get(feedback_history),
        )
        .route(
            "/v1/workspaces/{workspace}/questions/{question}/positions",
            get(question_positions),
        )
        .route(
            "/v1/workspaces/{workspace}/questions/{question}/references",
            get(list_question_refs),
        )
        .route(
            "/v1/workspaces/{workspace}/questions/{question}/references/{reference}",
            post(attach_question_ref),
        )
        .route("/v1/workspaces/{workspace}/graph", get(graph))
        .route("/v1/workspaces/{workspace}/assess", post(assess))
        .route("/v1/workspaces/{workspace}/epistemic/preview", post(preview_epistemic_balance))
        .route("/v1/workspaces/{workspace}/epistemic/compare", post(compare_epistemic_policies))
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/claims/{claim}/epistemic/evaluate",
            post(evaluate_grounded_claim_weights),
        )
        .route("/v1/workspaces/{workspace}/epistemic/policy", get(get_effective_epistemic_policy))
        .route("/v1/workspaces/{workspace}/epistemic/policies/{policy}", post(record_epistemic_policy))
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/workbench",
            get(get_expert_epistemic_workbench),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/public-prominence",
            get(lookup_public_prominence),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/public-prominence/records",
            get(list_public_prominence_records),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/public-prominence/exposures",
            get(list_prominence_encounters),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/public-prominence/{record}",
            get(get_public_prominence).post(record_public_prominence),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/public-prominence/{record}/withdraw",
            post(withdraw_public_prominence),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/public-prominence/{record}/correct",
            post(correct_public_prominence),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/public-prominence/{record}/correction-history",
            get(get_public_prominence_lineage),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/compare",
            post(compare_chronology),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/compare-cutoffs",
            post(compare_chronology_cutoffs),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/compare-alternatives",
            post(compare_chronology_alternatives),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/compare-source-omissions",
            post(compare_chronology_source_omissions),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/next-check",
            post(chronology_next_check),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/snapshots",
            get(list_chronology_snapshots),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/snapshots/{snapshot}",
            get(get_chronology_snapshot).post(record_chronology_snapshot),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/snapshots/{snapshot}/difference",
            get(compare_chronology_snapshots),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/snapshots/{snapshot}/recheck",
            get(recheck_chronology_snapshot),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/order-reports",
            get(list_event_order),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/order-reports/{report}",
            get(get_event_order).post(record_event_order),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/order-reports/{report}/withdraw",
            post(withdraw_event_order),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/order-reports/{report}/correct",
            post(correct_event_order),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/chronology/order-reports/{report}/correction-history",
            get(get_event_order_lineage),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review",
            post(review_detail_exposure),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins",
            post(review_shared_exposure),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/relationships",
            get(list_shared_exposure_relationships),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/next-checks",
            post(next_shared_exposure_checks),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/compare-alternatives",
            post(compare_shared_exposure_alternatives),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/compare-cutoffs",
            post(compare_shared_exposure_cutoffs),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/compare-omissions",
            post(compare_shared_exposure_omissions),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/compare-witness-review-omissions",
            post(compare_shared_exposure_witness_omissions),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/snapshots",
            get(list_shared_exposure_snapshots),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/snapshots/{snapshot}",
            get(get_shared_exposure_snapshot).post(record_shared_exposure_snapshot),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/snapshots/{snapshot}/difference",
            get(compare_shared_exposure_snapshots),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/shared-origins/snapshots/{snapshot}/recheck",
            get(recheck_shared_exposure_snapshot),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/order-reports",
            get(list_exposure_order_reports),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/order-reports/{report}",
            get(get_exposure_order).post(record_exposure_order),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/order-reports/{report}/withdraw",
            post(withdraw_exposure_order),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/order-reports/{report}/correct",
            post(correct_exposure_order),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/order-reports/{report}/correction-history",
            get(get_exposure_order_lineage),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/route-use-decisions",
            get(list_route_use_decisions),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/route-use-decisions/{event}",
            get(get_route_use_decision).post(record_investigator_route_use),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/detail-exposure-review/route-use/{event}",
            post(record_detail_route_use),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/artifact-dependence-review/route-use/{event}",
            post(record_artifact_dependence_route_use),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/artifact-dependence-review/route-use-preview",
            get(preview_artifact_dependence_route_use),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/artifact-dependence-review/reconsiderable-suspensions",
            get(list_artifact_dependence_reconsiderations),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/workbench/input-draft",
            post(propose_expert_input_draft),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/workbench/input-draft/{draft}",
            get(get_expert_input_draft).post(adopt_expert_input_draft),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/workbench/prose",
            post(describe_expert_workbench_selection),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/workbench/investigation-suggestions",
            post(suggest_expert_workbench_investigation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/workbench/evidence/search",
            get(search_expert_workbench_evidence),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/assessments/{event}",
            post(record_expert_assessment),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/questions/{question}/responses/{response}",
            post(record_expert_question_response),
        )
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/question-decisions/{decision}",post(record_expert_question_decision))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/question-decisions/{decision}/reviews/{event}",post(record_expert_decision_review))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/action-recommendations/{recommendation}",post(record_expert_action_recommendation))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/action-decisions/{decision}",post(record_expert_action_decision))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/intervention-records/{record}",post(record_expert_intervention))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/intervention-causal-assessments/{assessment}",post(record_expert_intervention_assessment))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/intervention-causal-reviews/{review}",post(record_expert_intervention_review))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/actor-states/{event}",post(record_expert_actor_state))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/normative-assessments/{event}",post(record_expert_normative_assessment))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/actor-acts/{event}",post(record_expert_actor_act))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/utterances/{utterance}/interpretations/{interpretation}/revisions/{revision}",post(record_expert_response_interpretation))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/utterances/{utterance}/interpretations/{interpretation}/revisions/{revision}/confirmations/{event}",post(confirm_expert_response_interpretation))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/interpretation-dependencies/{dependency}",post(record_expert_interpretation_dependency))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/interpretation-dependencies/{dependency}/reviews/{event}",post(review_expert_interpretation_dependency))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/assessment-dependencies/{dependency}", post(record_expert_assessment_dependency))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/assessment-dependencies/{dependency}/reviews/{event}", post(record_expert_assessment_dependency_review))
        .route("/v1/workspaces/{workspace}/situations/{situation}/epistemic/assessment-dependencies/{dependency}/downstream-reviews/{event}", post(record_expert_assessment_downstream_review))
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/objects/{object}",
            post(create_expert_epistemic_node),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/objects/{object}/artifact-provenance/{representation}",
            post(link_expert_artifact_provenance),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/relations/{relation}",
            post(create_expert_epistemic_relation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/arguments/{argument}",
            post(create_expert_epistemic_argument),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/arguments/{argument}/grounding/{grounding}",
            post(create_expert_grounding_set),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/arguments/{argument}/grounding/{grounding}/analysis-history",
            get(list_route_analysis_history),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/arguments/{argument}/grounding/{grounding}/applicability/{event}",
            post(record_expert_route_applicability),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/epistemic/reassessment/{relation}/arguments/{argument}/reviews/{event}",
            post(record_expert_reassessment_review),
        )
        .route("/v1/workspaces/{workspace}/leads", post(propose_leads))
        .route("/v1/workspaces/{workspace}/sources", get(list_sources))
        .route(
            "/v1/workspaces/{workspace}/sources/{document}/speakers",
            get(list_source_speakers),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}",
            get(get_situation).post(create_situation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts",
            get(list_situation_artifacts),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}",
            post(record_situation_artifact),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/storage-references",
            get(list_artifact_storage_references),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/storage-references/{reference}",
            get(get_artifact_storage_reference).post(record_artifact_storage_reference),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/storage-references/{reference}/access-events",
            get(list_artifact_storage_access),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/storage-references/{reference}/access-events/{event}",
            get(get_artifact_storage_access).post(record_artifact_storage_access),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/representations",
            get(list_artifact_representations),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/representations/{representation}",
            get(get_artifact_representation).post(record_artifact_representation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/representations/{representation}/analysis-history",
            get(get_representation_analysis_history),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/representations/{representation}/transfer-history",
            get(get_representation_transfer_history),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/representation-transfers",
            get(list_representation_transfers),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/representation-transfers/{transfer}",
            get(get_representation_transfer).post(record_representation_transfer),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifacts/{artifact}/relationships",
            get(list_artifact_relationships),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifact-relationships/{relationship}",
            get(get_artifact_relationship).post(record_artifact_relationship),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifact-relationships/{relationship}/withdraw",
            post(withdraw_artifact_relationship),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifact-relationships/{relationship}/correct",
            post(correct_artifact_relationship),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/artifact-relationships/{relationship}/correction-history",
            get(get_artifact_relationship_lineage),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/focus",
            post(set_situation_focus),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/purpose",
            get(list_purpose_history),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/purpose/{event}",
            post(record_purpose),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/contributions/{contribution}",
            post(add_situation_contribution),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/contributions/{contribution}/corrections/{replacement}",
            post(correct_situation_contribution),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/contributions/{contribution}/retract",
            post(retract_situation_contribution),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/revisions",
            get(list_situation_revisions),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/revisions/{revision}",
            get(get_situation_revision),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-history",
            get(list_analysis_history),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/intents/{operation}/sync",
            post(bff_intent_sync),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/intents/{operation}/async",
            post(bff_intent_async),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/sync",
            post(bff_operation_sync),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/async",
            post(bff_operation_async),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}",
            get(get_bff_operation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/budget",
            get(get_bff_operation_budget),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/events",
            get(get_bff_operation_events),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/wait",
            get(wait_bff_operation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/observe",
            get(observe_bff_operation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/agentic",
            get(get_agentic_operation).post(plan_agentic_operation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/agentic/steps/{step}/human-response",
            post(resolve_agentic_human_boundary),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/bff/operations/{operation}/cancel",
            post(cancel_bff_operation),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}",
            get(get_analysis_snapshot).post(begin_analysis_snapshot),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/presentation-package",
            get(get_presentation_package),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/adversarial-dossier",
            get(get_adversarial_dossier),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/bff/dashboard",
            get(get_bff_dashboard),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/source-requests",
            get(list_source_requests),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/source-requests/{request}/events/{event}",
            post(record_source_request_event),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/bff/epistemic",
            get(get_bff_epistemic),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/claims/{claim}/credence",
            get(list_human_credence),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/claims/{claim}/credence/{credence}",
            post(record_human_credence),
        )

        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/bff/reasoning-input",
            get(get_reasoning_input_summary),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/bff/handoff",
            get(get_reasoning_handoff),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/bff/handoff/receipts",
            get(list_reasoning_handoff_receipts),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/bff/handoff/receipts/{receipt}",
            post(record_reasoning_handoff_receipt),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/observations/search",
            get(search_frozen_observations),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/input",
            get(get_analysis_input),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/output",
            get(get_analysis_output).post(publish_analysis_output),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/examined-fragments",
            get(list_examined_fragments),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/coverage",
            get(analysis_coverage_summary),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/used-contributions",
            get(list_used_contributions),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/context-usage",
            get(analysis_context_summary),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/delta",
            get(analysis_delta),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/review",
            get(analysis_review),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/reanalysis-revision",
            get(get_reanalysis_revision),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/used-contributions/{contribution}",
            post(record_used_contribution),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/decision-points",
            get(list_decision_points),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/decision-points/{decision}",
            post(create_decision_point),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/decision-points/{decision}/options/{option}",
            post(add_decision_option),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/decision-points/{decision}/selections/{event}",
            post(record_decision_selection),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/decision-readiness",
            get(list_decision_readiness),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/decision-points/{decision}/readiness/{assessment}",
            post(record_decision_readiness),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/integrity-scope",
            get(list_integrity_scope),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/integrity-scope/{document}/{assessment}",
            post(record_integrity_scope),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/collection-provenance",
            get(list_collection_provenance),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/collection-provenance/{event}",
            post(record_collection_provenance),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/source-scope",
            get(list_source_scope),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/source-scope/{scope_id}",
            post(record_source_scope),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/temporal-state",
            get(list_temporal_state),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/temporal-state/{assertion}",
            post(record_temporal_state),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/hypothesis-portfolio",
            get(get_hypothesis_portfolio),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/hypothesis-portfolio/{interpretation}/events/{event}",
            post(record_hypothesis_portfolio_event),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/clarifications",
            get(list_analysis_clarifications),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/clarifications/{question}",
            post(propose_analysis_clarification),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/clarifications/{question}/answers",
            get(list_clarification_answers),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/clarifications/{question}/answers/{answer}",
            post(answer_clarification),
        )
        .route(
            "/v1/workspaces/{workspace}/situations/{situation}/analysis-snapshots/{analysis}/examined-fragments/{evidence}",
            post(record_examined_fragment),
        )
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .with_state(AppState { pool, model })
        .layer(axum::middleware::from_fn(request_digest_context))
        .layer(axum::middleware::from_fn(response_security_headers))
}

#[derive(Debug)]
struct ApiError(StatusCode, &'static str);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut resp = (self.0, Json(json!({"error":self.1}))).into_response();
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
        resp.headers_mut()
            .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
        resp
    }
}
impl From<RepositoryError> for ApiError {
    fn from(e: RepositoryError) -> Self {
        match e {
            RepositoryError::InvisibleReport(_) => Self(StatusCode::NOT_FOUND, "unknown report"),
            RepositoryError::LimitExceeded { .. } => {
                Self(StatusCode::UNPROCESSABLE_ENTITY, "graph budget exceeded")
            }
            RepositoryError::Trace(_) => {
                Self(StatusCode::UNPROCESSABLE_ENTITY, "untraceable evidence")
            }
            _ => Self(StatusCode::INTERNAL_SERVER_ERROR, "graph unavailable"),
        }
    }
}
impl From<ArtifactError> for ApiError {
    fn from(error: ArtifactError) -> Self {
        match error {
            ArtifactError::Invalid => Self(StatusCode::BAD_REQUEST, "invalid artifact metadata"),
            ArtifactError::Conflict => Self(StatusCode::CONFLICT, "artifact identity conflict"),
            ArtifactError::Invisible => Self(StatusCode::NOT_FOUND, "artifact unavailable"),
            ArtifactError::Limit => Self(
                StatusCode::UNPROCESSABLE_ENTITY,
                "artifact view exceeds MVP limit",
            ),
            ArtifactError::Privileged | ArtifactError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "artifact registry unavailable",
            ),
        }
    }
}
fn bearer(headers: &HeaderMap) -> Result<&str, ApiError> {
    unique_bearer(headers).ok_or(ApiError(StatusCode::UNAUTHORIZED, "invalid bearer token"))
}

async fn guard(
    state: &AppState,
    headers: &HeaderMap,
    workspace: Uuid,
    capability: Capability,
) -> Result<Uuid, ApiError> {
    let token = bearer(headers)?;
    match authz::authorized_principal(&state.pool, token, workspace, capability).await {
        Ok(Some(principal)) => Ok(principal),
        Ok(None) => Err(ApiError(StatusCode::FORBIDDEN, "workspace access denied")),
        Err(AuthError::InvalidCredential) => {
            Err(ApiError(StatusCode::UNAUTHORIZED, "invalid bearer token"))
        }
        Err(_) => Err(ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "authorization unavailable",
        )),
    }
}

fn no_store(value: Value, code: StatusCode) -> Response {
    let mut response = (code, Json(value)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
        .headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response
}
async fn readiness(State(state): State<AppState>) -> Response {
    // A reachable DB is not necessarily a usable or securely configured DB.
    // Fail closed if this pool can bypass RLS, lacks its dedicated API-role
    // membership, or points to an unmigrated schema.
    let check: Result<(bool, bool, bool, bool, bool, bool), sqlx::Error> = sqlx::query_as(
        "SELECT NOT (r.rolsuper OR r.rolbypassrls), \
         pg_has_role(current_user,'niccolo_api','member'), \
         to_regclass('niccolo.workspaces') IS NOT NULL, \
         to_regclass('niccolo.source_documents') IS NOT NULL, \
         to_regprocedure('niccolo_auth.rls_credential_allows(uuid,text)') IS NOT NULL, \
         NOT EXISTS ( \
           SELECT 1 FROM pg_class c \
           JOIN pg_namespace n ON n.oid=c.relnamespace \
           JOIN pg_attribute a ON a.attrelid=c.oid \
           WHERE n.nspname='niccolo' AND c.relkind='r' \
             AND a.attname='workspace_id' AND NOT a.attisdropped \
             AND (NOT c.relrowsecurity OR NOT c.relforcerowsecurity OR \
              (SELECT count(*) FROM pg_policy p \
               WHERE p.polrelid=c.oid AND NOT p.polpermissive \
                 AND p.polname IN ('api_read_gate','api_write_insert_gate', \
                                   'api_write_update_gate','api_write_delete_gate') \
                 AND 'niccolo_api'::regrole::oid=ANY(p.polroles)) <> 4)) \
         FROM pg_roles r WHERE r.rolname=current_user",
    )
    .fetch_one(&state.pool)
    .await;
    if matches!(check, Ok((true, true, true, true, true, true))) {
        no_store(
            json!({
                "status":"ready",
                "model_configured":state.model.provider() != "unconfigured"
            }),
            StatusCode::OK,
        )
    } else {
        no_store(
            json!({"status":"unavailable"}),
            StatusCode::SERVICE_UNAVAILABLE,
        )
    }
}

async fn graph(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let snapshot = postgres_repository::load_workspace_graph(&state.pool, workspace).await?;
    Ok(no_store(
        json!({"workspace_id": workspace, "revision":snapshot.revision(),
        "node_count":snapshot.node_count(), "edge_count":snapshot.edge_count()}),
        StatusCode::OK,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssessmentRequest {
    report_ids: Vec<Uuid>,
}
async fn assess(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<AssessmentRequest>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    if request.report_ids.is_empty() || request.report_ids.len() > 64 {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "report count must be 1..64",
        ));
    }
    if request
        .report_ids
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        != request.report_ids.len()
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "duplicate report identifiers",
        ));
    }
    let snapshot = postgres_repository::load_workspace_graph(&state.pool, workspace).await?;
    let report = snapshot.assess(&request.report_ids)?;
    Ok(no_store(
        json!({
            "revision":snapshot.revision(),"report_count":report.report_count,
            "report_ids":request.report_ids,
            "traceable_roots":report.traceable_roots,
            "roots_per_report":report.roots_per_report,
            "document_ids_per_report":report.document_ids_per_report,
            "shared_source_documents":report.shared_source_documents.iter().map(|x| json!({
                "left_report_index":x.left_report_index,"right_report_index":x.right_report_index,"documents":x.documents
            })).collect::<Vec<_>>(),
            "shared_origins":report.shared_origins.iter().map(|x| json!({
                "left_report_index":x.left_report_index,"right_report_index":x.right_report_index,"origins":x.origins
            })).collect::<Vec<_>>(),
            "independence_established":false
        }),
        StatusCode::OK,
    ))
}
async fn propose_leads(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<AssessmentRequest>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    if request.report_ids.is_empty()
        || request.report_ids.len() > 64
        || request
            .report_ids
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != request.report_ids.len()
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "report identifiers must be 1..64 unique values",
        ));
    }
    let snapshot = postgres_repository::load_workspace_graph(&state.pool, workspace).await?;
    let assessment = snapshot.assess(&request.report_ids)?;
    let leads = discovery::propose(&assessment);
    Ok(no_store(
        json!({
            "revision":snapshot.revision(),
            "report_ids":request.report_ids,
            "proposals":leads,
            "human_review_required":true,
            "generated_from":"deterministic_provenance_heuristics",
            "independence_established":false
        }),
        StatusCode::OK,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceQuery {
    limit: Option<i64>,
    after: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactRequest {
    artifact_type: String,
    label: String,
    declared_mime_type: Option<String>,
    declared_byte_length: Option<i64>,
    declared_sha256: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StorageReferenceRequest {
    access_event_id: Uuid,
    storage_type: String,
    locator: String,
    provider: Option<String>,
    environment_label: Option<String>,
    resolver_profile: Option<String>,
    notes: Option<String>,
    access_status: String,
    access_note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepresentationRequest {
    representation_type: String,
    producer_type: String,
    producer_label: Option<String>,
    production_method: Option<String>,
    scope_locator: String,
    content: String,
    completeness_status: String,
    epistemic_qualification: Option<String>,
    limitations: Option<String>,
    source_attribution: Option<artifacts::SourceAttribution>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactRelationshipRequest {
    subject_artifact_id: Uuid,
    object_artifact_id: Uuid,
    subject_representation_id: Option<Uuid>,
    object_representation_id: Option<Uuid>,
    relationship_type: String,
    qualification: Option<String>,
    available_on: Option<String>,
}

async fn record_situation_artifact(
    State(state): State<AppState>,
    Path((workspace, situation, artifact)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<ArtifactRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let replayed = artifacts::record_for_situation(
        &state.pool,
        workspace,
        situation,
        &ArtifactInput {
            artifact_id: artifact,
            artifact_type: request.artifact_type,
            label: request.label,
            declared_mime_type: request.declared_mime_type,
            declared_byte_length: request.declared_byte_length,
            declared_sha256: request.declared_sha256,
            recorded_by: recorder,
        },
    )
    .await?;
    Ok(no_store(
        json!({
            "artifact_id":artifact,
            "replayed":replayed,
            "source_bytes_stored":false,
            "artifact_was_inspected":false,
            "parsers_invoked":false
        }),
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_situation_artifacts(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = artifacts::situation_view(&state.pool, workspace, situation).await?;
    Ok(no_store(json!(view), StatusCode::OK))
}

async fn list_artifact_storage_references(
    State(state): State<AppState>,
    Path((workspace, situation, artifact)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<artifacts::StorageReferenceQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page =
        artifacts::list_storage_references(&state.pool, workspace, situation, artifact, query)
            .await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_artifact_storage_reference(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, reference)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let reference =
        artifacts::get_storage_reference(&state.pool, workspace, situation, artifact, reference)
            .await?;
    Ok(no_store(json!(reference), StatusCode::OK))
}

async fn list_artifact_storage_access(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, reference)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<artifacts::storage_access::Query>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = artifacts::storage_access::list(
        &state.pool,
        artifacts::storage_access::Scope {
            workspace,
            situation,
            artifact,
            reference,
        },
        query,
    )
    .await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_artifact_storage_access(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, reference, event)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let entry = artifacts::storage_access::get(
        &state.pool,
        artifacts::storage_access::Scope {
            workspace,
            situation,
            artifact,
            reference,
        },
        event,
    )
    .await?;
    Ok(no_store(json!(entry), StatusCode::OK))
}

async fn record_artifact_storage_access(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, reference, event)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<artifacts::storage_access::Input>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let created = artifacts::storage_access::record(
        &state.pool,
        artifacts::storage_access::Scope {
            workspace,
            situation,
            artifact,
            reference,
        },
        event,
        actor,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"access_event_id":event,"replayed":!created,"locator_was_dereferenced":false}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn record_artifact_storage_reference(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, reference)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<StorageReferenceRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let replayed = artifacts::record_storage_reference(
        &state.pool,
        workspace,
        situation,
        artifact,
        &StorageReferenceInput {
            storage_reference_id: reference,
            access_event_id: request.access_event_id,
            storage_type: request.storage_type,
            locator: request.locator,
            provider: request.provider,
            environment_label: request.environment_label,
            resolver_profile: request.resolver_profile,
            notes: request.notes,
            access_status: request.access_status,
            access_note: request.access_note,
            recorded_by: recorder,
        },
    )
    .await?;
    Ok(no_store(
        json!({
            "storage_reference_id":reference,
            "replayed":replayed,
            "locator_was_dereferenced":false,
            "access_status_is_human_declared":true
        }),
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_artifact_representations(
    State(state): State<AppState>,
    Path((workspace, situation, artifact)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<artifacts::representation_catalog::Query>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page =
        artifacts::representation_catalog::list(&state.pool, workspace, situation, artifact, query)
            .await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_representation_analysis_history(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, representation)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<analysis_representation_history::HistoryQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let history = analysis_representation_history::list(
        &state.pool,
        workspace,
        situation,
        artifact,
        representation,
        query,
    )
    .await?;
    Ok(no_store(json!(history), StatusCode::OK))
}

async fn get_artifact_representation(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, representation)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let item =
        artifacts::get_representation(&state.pool, workspace, situation, artifact, representation)
            .await?;
    Ok(no_store(json!(item), StatusCode::OK))
}

async fn record_artifact_representation(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, representation)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<RepresentationRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let replayed = artifacts::record_representation(
        &state.pool,
        workspace,
        situation,
        artifact,
        &RepresentationInput {
            representation_id: representation,
            representation_type: request.representation_type,
            producer_type: request.producer_type,
            producer_label: request.producer_label,
            production_method: request.production_method,
            scope_locator: request.scope_locator,
            content: request.content,
            completeness_status: request.completeness_status,
            epistemic_qualification: request.epistemic_qualification,
            limitations: request.limitations,
            source_attribution: request.source_attribution,
            recorded_by: recorder,
        },
    )
    .await?;
    Ok(no_store(
        json!({
            "representation_id":representation,
            "replayed":replayed,
            "content_was_explicitly_supplied":true,
            "artifact_was_parsed":false,
            "representation_establishes_truth":false
        }),
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_artifact_relationship(
    State(state): State<AppState>,
    Path((workspace, situation, relationship)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<ArtifactRelationshipRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let replayed = artifacts::record_dated_relationship(
        &state.pool,
        workspace,
        situation,
        &ArtifactRelationshipInput {
            relationship_id: relationship,
            subject_artifact_id: request.subject_artifact_id,
            object_artifact_id: request.object_artifact_id,
            relationship_type: request.relationship_type,
            qualification: request.qualification,
            recorded_by: recorder,
        },
        artifacts::ArtifactRelationshipScope {
            subject_representation_id: request.subject_representation_id,
            object_representation_id: request.object_representation_id,
        },
        request.available_on.as_deref(),
    )
    .await?;
    Ok(no_store(
        json!({
            "relationship_id":relationship,
            "replayed":replayed,
            "relationship_is_verified":false
        }),
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_artifact_relationships(
    State(state): State<AppState>,
    Path((workspace, situation, artifact)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<artifacts::relationship_catalog::Query>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page =
        artifacts::relationship_catalog::list(&state.pool, workspace, situation, artifact, query)
            .await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_artifact_relationship_lineage(
    State(state): State<AppState>,
    Path((workspace, situation, relationship)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<artifacts::relationship_history::Lookup>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let history = artifacts::relationship_history::lineage(
        &state.pool,
        workspace,
        situation,
        relationship,
        query,
    )
    .await?;
    Ok(no_store(json!(history), StatusCode::OK))
}

async fn get_artifact_relationship(
    State(state): State<AppState>,
    Path((workspace, situation, relationship)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<artifacts::relationship_history::Lookup>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result = artifacts::relationship_history::get(
        &state.pool,
        workspace,
        situation,
        relationship,
        query,
    )
    .await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn withdraw_artifact_relationship(
    State(state): State<AppState>,
    Path((workspace, situation, relationship)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<artifacts::relationship_history::WithdrawalInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let created = artifacts::relationship_history::withdraw(
        &state.pool,
        workspace,
        situation,
        relationship,
        author,
        input,
    )
    .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(
        json!({"relationship_id":relationship,"replayed":!created}),
        status,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RelationshipCorrection {
    replacement_relationship_id: Uuid,
    replacement: ArtifactRelationshipRequest,
    withdrawal: artifacts::relationship_history::WithdrawalInput,
}

async fn correct_artifact_relationship(
    State(state): State<AppState>,
    Path((workspace, situation, relationship)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<RelationshipCorrection>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let replacement_id = input.replacement_relationship_id;
    let replacement = input.replacement;
    if replacement
        .available_on
        .as_ref()
        .is_some_and(|day| day != input.withdrawal.available_on())
    {
        return Err(ArtifactError::Invalid.into());
    }
    let created = artifacts::relationship_history::correct(
        &state.pool,
        workspace,
        situation,
        relationship,
        ArtifactRelationshipInput {
            relationship_id: replacement_id,
            subject_artifact_id: replacement.subject_artifact_id,
            object_artifact_id: replacement.object_artifact_id,
            relationship_type: replacement.relationship_type,
            qualification: replacement.qualification,
            recorded_by: author,
        },
        artifacts::ArtifactRelationshipScope {
            subject_representation_id: replacement.subject_representation_id,
            object_representation_id: replacement.object_representation_id,
        },
        input.withdrawal,
    )
    .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(
        json!({"relationship_id":relationship,"replacement_relationship_id":replacement_id,"replayed":!created}),
        status,
    ))
}

async fn get_representation_transfer_history(
    State(state): State<AppState>,
    Path((workspace, situation, artifact, representation)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let history = artifacts::representation_transfer::history(
        &state.pool,
        workspace,
        situation,
        artifact,
        representation,
    )
    .await?;
    Ok(no_store(json!(history), StatusCode::OK))
}

async fn list_representation_transfers(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<artifacts::representation_transfer::TransferQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page =
        artifacts::representation_transfer::list(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_representation_transfer(
    State(state): State<AppState>,
    Path((workspace, situation, transfer)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result =
        artifacts::representation_transfer::get(&state.pool, workspace, situation, transfer)
            .await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn record_representation_transfer(
    State(state): State<AppState>,
    Path((workspace, situation, transfer)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<artifacts::representation_transfer::Input>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let (result, created) = artifacts::representation_transfer::record(
        &state.pool,
        workspace,
        situation,
        transfer,
        actor,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"transfer": result, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn list_sources(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    Query(query): Query<SourceQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = source_catalog::list_sources(
        &state.pool,
        workspace,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await
    .map_err(|e| match e {
        source_catalog::CatalogError::InvalidLimit => {
            ApiError(StatusCode::BAD_REQUEST, "invalid page limit")
        }
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "source catalog unavailable",
        ),
    })?;
    Ok(no_store(
        json!({
            "documents":page.documents.iter().map(|d|json!({
                "document_id":d.document_id,"format":d.format,"locator":d.locator,
                "sha256":d.sha256,"byte_length":d.byte_length,"fragment_count":d.fragment_count,
                "original_bytes_available":d.original_bytes_available
            })).collect::<Vec<_>>(),"next_after":page.next_after
        }),
        StatusCode::OK,
    ))
}

async fn list_source_speakers(
    State(state): State<AppState>,
    Path((workspace, document)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let speakers = source_catalog::document_speakers(&state.pool, workspace, document)
        .await
        .map_err(|error| match error {
            source_catalog::CatalogError::InvisibleDocument => {
                ApiError(StatusCode::NOT_FOUND, "source unavailable")
            }
            source_catalog::CatalogError::TooManySpeakers => ApiError(
                StatusCode::UNPROCESSABLE_ENTITY,
                "speaker label limit exceeded",
            ),
            _ => ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "source speakers unavailable",
            ),
        })?;
    Ok(no_store(
        json!({
            "document_id": document,
            "speakers": speakers.iter().map(|speaker| json!({
                "speaker_label": speaker.speaker_label,
                "fragment_count": speaker.fragment_count,
            })).collect::<Vec<_>>(),
            "speaker_labels_are_verified_identities": false,
        }),
        StatusCode::OK,
    ))
}

impl From<FeedbackError> for ApiError {
    fn from(error: FeedbackError) -> Self {
        match error {
            FeedbackError::Invalid => Self(StatusCode::BAD_REQUEST, "invalid feedback input"),
            FeedbackError::Conflict => Self(StatusCode::CONFLICT, "feedback ID conflict"),
            FeedbackError::Invisible => {
                Self(StatusCode::NOT_FOUND, "question or workspace unavailable")
            }
            FeedbackError::Sql(sqlx::Error::Database(ref db))
                if matches!(db.code().as_deref(), Some("23514" | "23503")) =>
            {
                Self(
                    StatusCode::BAD_REQUEST,
                    "question feedback referential validation failed",
                )
            }
            _ => Self(StatusCode::INTERNAL_SERVER_ERROR, "feedback unavailable"),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewQuestion {
    text: String,
}
async fn create_question(
    State(state): State<AppState>,
    Path((workspace, question)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<NewQuestion>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        human_feedback::create_question(&state.pool, workspace, question, &body.text).await?;
    Ok(no_store(
        json!({"question_id":question,"text":body.text,"replayed":!created,
        "status":"PROPOSED","is_evidence":false}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuestionsQuery {
    limit: Option<i64>,
    after: Option<Uuid>,
}
async fn list_questions(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
    Query(query): Query<QuestionsQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (questions, next_after) = human_feedback::list_questions(
        &state.pool,
        workspace,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({"questions":questions.iter().map(|q|json!({
        "question_id":q.question_id,"text":q.text,"status":q.status,"is_evidence":false
    })).collect::<Vec<_>>(),"next_after":next_after}),
        StatusCode::OK,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewFeedback {
    response: String,
    human_reason: String,
}
async fn record_feedback(
    State(state): State<AppState>,
    Path((workspace, question, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<NewFeedback>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let response = HumanResponse::parse(&body.response).ok_or(ApiError(
        StatusCode::BAD_REQUEST,
        "invalid feedback response",
    ))?;
    let event = human_feedback::record_feedback(
        &state.pool,
        workspace,
        actor,
        event,
        question,
        response,
        &body.human_reason,
    )
    .await?;
    Ok(no_store(
        json!({"event_id":event.event_id,"event_no":event.event_no,
        "question_id":question,"response":event.response,"human_reason":event.human_reason,
        "actor_principal_id":event.actor_principal_id,"replayed":event.replayed,
        "is_evidence":false}),
        if event.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedbackQuery {
    after: Option<i64>,
    limit: Option<i64>,
}
async fn feedback_history(
    State(state): State<AppState>,
    Path((workspace, question)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<FeedbackQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (events, next_after) = human_feedback::feedback_history(
        &state.pool,
        workspace,
        question,
        query.after.unwrap_or(0),
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(no_store(
        json!({"question_id":question,"next_after":next_after,
        "events":events.iter().map(|e|json!({"event_id":e.event_id,"event_no":e.event_no,
           "response":e.response,"human_reason":e.human_reason,
           "actor_principal_id":e.actor_principal_id,"is_evidence":false
        })).collect::<Vec<_>>() }),
        StatusCode::OK,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionQuery {
    after: Option<Uuid>,
    limit: Option<i64>,
}
async fn question_positions(
    State(state): State<AppState>,
    Path((workspace, question)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<PositionQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (positions, next_after) = human_feedback::positions(
        &state.pool,
        workspace,
        question,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({"question_id":question,"next_after":next_after,
      "positions":positions.iter().map(|x| json!({"actor_principal_id":x.actor_principal_id,
         "event_id":x.event_id,"event_no":x.event_no,"response":x.response,
         "human_reason":x.human_reason,"is_evidence":false})).collect::<Vec<_>>(),
      "consensus_established":false}),
        StatusCode::OK,
    ))
}
impl From<ReferenceError> for ApiError {
    fn from(e: ReferenceError) -> Self {
        match e {
            ReferenceError::Invalid => Self(StatusCode::BAD_REQUEST, "invalid evidence reference"),
            ReferenceError::Conflict => Self(StatusCode::CONFLICT, "reference ID conflict"),
            ReferenceError::Invisible => {
                Self(StatusCode::NOT_FOUND, "question or evidence unavailable")
            }
            _ => Self(StatusCode::INTERNAL_SERVER_ERROR, "reference unavailable"),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewEvidenceReference {
    evidence_id: Uuid,
    relation: String,
    human_reason: String,
}
async fn attach_question_ref(
    State(state): State<AppState>,
    Path((workspace, question, reference)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<NewEvidenceReference>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let saved = question_refs::attach(
        &state.pool,
        workspace,
        actor,
        reference,
        question,
        input.evidence_id,
        &input.relation,
        &input.human_reason,
    )
    .await?;
    Ok(no_store(
        json!({"reference_id":reference,"question_id":question,"evidence_id":saved.evidence_id,
        "relation":saved.relation,"human_reason":saved.human_reason,"actor_principal_id":saved.actor_principal_id,
        "replayed":saved.replayed,"is_evidence":false,"proof_established":false}),
        if saved.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefQuery {
    limit: Option<i64>,
    after: Option<Uuid>,
}
async fn list_question_refs(
    State(state): State<AppState>,
    Path((workspace, question)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<RefQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (refs, next_after) = question_refs::list(
        &state.pool,
        workspace,
        question,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({"question_id":question,"next_after":next_after,"proof_established":false,
        "references":refs.iter().map(|r|json!({"reference_id":r.reference_id,"evidence_id":r.evidence_id,
            "relation":r.relation,"human_reason":r.human_reason,"actor_principal_id":r.actor_principal_id,
            "is_evidence":false})).collect::<Vec<_>>() }),
        StatusCode::OK,
    ))
}

impl From<AnalysisSnapshotError> for ApiError {
    fn from(error: AnalysisSnapshotError) -> Self {
        match error {
            AnalysisSnapshotError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid analysis snapshot request")
            }
            AnalysisSnapshotError::Conflict => {
                Self(StatusCode::CONFLICT, "analysis identifier conflict")
            }
            AnalysisSnapshotError::Invisible => {
                Self(StatusCode::NOT_FOUND, "analysis snapshot unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "analysis snapshot unavailable",
            ),
        }
    }
}

impl From<AnalysisContextSummaryError> for ApiError {
    fn from(error: AnalysisContextSummaryError) -> Self {
        match error {
            AnalysisContextSummaryError::Invalid => Self(
                StatusCode::BAD_REQUEST,
                "invalid analysis context summary request",
            ),
            AnalysisContextSummaryError::Invisible => {
                Self(StatusCode::NOT_FOUND, "analysis snapshot unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "analysis context summary unavailable",
            ),
        }
    }
}

impl From<AnalysisContextUsageError> for ApiError {
    fn from(error: AnalysisContextUsageError) -> Self {
        match error {
            AnalysisContextUsageError::Invalid => Self(
                StatusCode::BAD_REQUEST,
                "invalid analysis context usage request",
            ),
            AnalysisContextUsageError::Conflict => {
                Self(StatusCode::CONFLICT, "analysis context usage conflict")
            }
            AnalysisContextUsageError::Invisible => {
                Self(StatusCode::NOT_FOUND, "analysis contribution unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "analysis context usage unavailable",
            ),
        }
    }
}

impl From<AnalysisReviewError> for ApiError {
    fn from(error: AnalysisReviewError) -> Self {
        match error {
            AnalysisReviewError::Invisible => {
                Self(StatusCode::NOT_FOUND, "analysis snapshot unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "analysis review unavailable",
            ),
        }
    }
}

impl From<AnalysisDeltaError> for ApiError {
    fn from(error: AnalysisDeltaError) -> Self {
        match error {
            AnalysisDeltaError::Invisible => {
                Self(StatusCode::NOT_FOUND, "analysis snapshot unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "analysis delta unavailable",
            ),
        }
    }
}

impl From<AnalysisCoverageError> for ApiError {
    fn from(error: AnalysisCoverageError) -> Self {
        match error {
            AnalysisCoverageError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid analysis coverage request")
            }
            AnalysisCoverageError::Conflict => {
                Self(StatusCode::CONFLICT, "analysis coverage conflict")
            }
            AnalysisCoverageError::Invisible => {
                Self(StatusCode::NOT_FOUND, "analysis fragment unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "analysis coverage unavailable",
            ),
        }
    }
}

impl From<ClarificationAnswerError> for ApiError {
    fn from(error: ClarificationAnswerError) -> Self {
        match error {
            ClarificationAnswerError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid clarification answer")
            }
            ClarificationAnswerError::Conflict => {
                Self(StatusCode::CONFLICT, "clarification answer conflict")
            }
            ClarificationAnswerError::Invisible => {
                Self(StatusCode::NOT_FOUND, "clarification unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "clarification answer unavailable",
            ),
        }
    }
}

impl From<ClarificationError> for ApiError {
    fn from(error: ClarificationError) -> Self {
        match error {
            ClarificationError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid clarification request")
            }
            ClarificationError::Conflict => {
                Self(StatusCode::CONFLICT, "clarification identifier conflict")
            }
            ClarificationError::Invisible => Self(
                StatusCode::NOT_FOUND,
                "analysis or clarification unavailable",
            ),
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "clarification unavailable",
            ),
        }
    }
}

impl From<AnalysisOutputError> for ApiError {
    fn from(error: AnalysisOutputError) -> Self {
        match error {
            AnalysisOutputError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid analysis output")
            }
            AnalysisOutputError::Conflict => Self(StatusCode::CONFLICT, "analysis output conflict"),
            AnalysisOutputError::Invisible => {
                Self(StatusCode::NOT_FOUND, "analysis output unavailable")
            }
            _ => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "analysis output unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalysisHistoryQuery {
    before: Option<Uuid>,
    limit: Option<i64>,
}

async fn list_analysis_history(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<AnalysisHistoryQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (entries, next_before) = analysis_snapshot::history(
        &state.pool,
        workspace,
        situation,
        query.before,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({
            "situation_id": situation,
            "next_before": next_before,
            "analyses": entries.iter().map(|entry| json!({
                "analysis_id": entry.analysis_id,
                "input_revision": entry.input_revision,
                "input_fingerprint": entry.input_fingerprint,
                "goal": entry.goal,
                "requested_by_principal_id": entry.requested_by,
                "reanalysis_of": entry.reanalysis_of,
                "answer_text": entry.answer_text,
                "coverage_note": entry.coverage_note,
                "published_by_principal_id": entry.published_by,
                "current_situation_revision": entry.current_revision,
                "input_is_current": entry.input_is_current,
                "historical_output_preserved": entry.answer_text.is_some()
            })).collect::<Vec<_>>()
        }),
        StatusCode::OK,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObservationSearchQuery {
    q: String,
    limit: Option<i64>,
}

async fn search_frozen_observations(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    Query(query): Query<ObservationSearchQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let page =
        observation_retrieval::search(&state.pool, scope, &query.q, query.limit.unwrap_or(10))
            .await
            .map_err(|error| match error {
                ObservationSearchError::Invalid => {
                    ApiError(StatusCode::BAD_REQUEST, "invalid observation search")
                }
                ObservationSearchError::Invisible => {
                    ApiError(StatusCode::NOT_FOUND, "analysis snapshot unavailable")
                }
                ObservationSearchError::Privileged | ObservationSearchError::Database(_) => {
                    ApiError(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "observation search unavailable",
                    )
                }
            })?;
    Ok(no_store(json!(page), StatusCode::OK))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalysisSnapshotRequest {
    goal: String,
    reanalysis_of: Option<Uuid>,
}

fn analysis_snapshot_json(snapshot: &analysis_snapshot::AnalysisInputSnapshot) -> Value {
    json!({
        "analysis_id": snapshot.analysis_id,
        "situation_id": snapshot.situation_id,
        "input_revision": snapshot.input_revision,
        "input_fingerprint": snapshot.input_fingerprint,
        "identity_event_no_max": snapshot.identity_event_no_max,
        "actor_kind_event_no_max": snapshot.actor_kind_event_no_max,
        "actor_binding_event_no_max": snapshot.actor_binding_event_no_max,
        "purpose_event_no_max": snapshot.purpose_event_no_max,
        "declared_purpose": snapshot.declared_purpose,
        "goal": snapshot.goal,
        "requested_by_principal_id": snapshot.requested_by,
        "reanalysis_of": snapshot.reanalysis_of,
        "replayed": snapshot.replayed,
        "frozen_input": true,
        "incorporates_future_context": false
    })
}

async fn begin_analysis_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<AnalysisSnapshotRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let snapshot = analysis_snapshot::begin(
        &state.pool,
        workspace,
        actor,
        situation,
        analysis,
        &input.goal,
        input.reanalysis_of,
    )
    .await?;
    Ok(no_store(
        analysis_snapshot_json(&snapshot),
        if snapshot.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn get_analysis_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let snapshot = analysis_snapshot::get(&state.pool, workspace, situation, analysis).await?;
    Ok(no_store(analysis_snapshot_json(&snapshot), StatusCode::OK))
}

async fn get_analysis_input(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let materialized =
        analysis_snapshot::materialize(&state.pool, workspace, situation, analysis).await?;
    Ok(no_store(
        json!({
            "analysis": analysis_snapshot_json(&materialized.analysis),
            "input": situation_json(&materialized.input),
            "current_situation_revision": materialized.current_revision,
            "input_is_current": materialized.input_is_current,
            "future_context_included": false
        }),
        StatusCode::OK,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalysisOutputRequest {
    answer_text: String,
    coverage_note: String,
}

fn analysis_output_json(output: &analysis_output::AnalysisOutput) -> Value {
    json!({
        "analysis_id": output.analysis_id,
        "situation_id": output.situation_id,
        "input_revision": output.input_revision,
        "input_fingerprint": output.input_fingerprint,
        "answer_text": output.answer_text,
        "coverage_note": output.coverage_note,
        "workbench_support_links": output.workbench_support_links,
        "pending_representation_passage_count": output.pending_representation_passage_count,
        "published_by_principal_id": output.published_by,
        "current_situation_revision": output.current_revision,
        "input_is_current": output.input_is_current,
        "replayed": output.replayed,
        "historical_output_preserved": true
    })
}

async fn publish_analysis_output(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<AnalysisOutputRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let output = analysis_output::publish(
        &state.pool,
        workspace,
        actor,
        situation,
        analysis,
        &input.answer_text,
        &input.coverage_note,
    )
    .await?;
    Ok(no_store(
        analysis_output_json(&output),
        if output.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn get_analysis_output(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let output = analysis_output::get(&state.pool, workspace, situation, analysis).await?;
    Ok(no_store(analysis_output_json(&output), StatusCode::OK))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClarificationRequest {
    text: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClarificationQuery {
    after: Option<Uuid>,
    limit: Option<i64>,
}

fn clarification_json(question: &clarification::Clarification) -> Value {
    json!({
        "question_id": question.question_id,
        "text": question.text,
        "reason": question.reason,
        "proposed_by_principal_id": question.proposed_by,
        "input_revision": question.input_revision,
        "current_situation_revision": question.current_revision,
        "input_is_current": question.input_revision == question.current_revision,
        "replayed": question.replayed,
        "is_evidence": false,
        "purpose": "TARGETED_CLARIFICATION"
    })
}

async fn propose_analysis_clarification(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, question)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ClarificationRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let question = clarification::propose(
        &state.pool,
        workspace,
        actor,
        situation,
        analysis,
        question,
        &input.text,
        &input.reason,
    )
    .await?;
    Ok(no_store(
        clarification_json(&question),
        if question.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_analysis_clarifications(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<ClarificationQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (questions, next_after) = clarification::list(
        &state.pool,
        workspace,
        situation,
        analysis,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({
            "analysis_id": analysis,
            "next_after": next_after,
            "clarifications": questions.iter().map(clarification_json).collect::<Vec<_>>(),
            "questions_are_not_evidence": true,
            "later_context_does_not_rewrite_question_origin": true
        }),
        StatusCode::OK,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClarificationAnswerRequest {
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClarificationAnswerQuery {
    after: Option<Uuid>,
    limit: Option<i64>,
}

fn clarification_answer_json(answer: &clarification_answer::ClarificationAnswer) -> Value {
    json!({
        "answer_id": answer.answer_id,
        "question_id": answer.question_id,
        "analysis_id": answer.analysis_id,
        "contribution_id": answer.contribution_id,
        "text": answer.text,
        "answered_by_principal_id": answer.answered_by,
        "question_input_revision": answer.question_input_revision,
        "answer_revision": answer.answer_revision,
        "current_situation_revision": answer.current_revision,
        "answer_is_in_original_analysis_input": answer.answer_revision <= answer.question_input_revision,
        "kind": "USER_REPORTED",
        "is_evidence": false,
        "replayed": answer.replayed
    })
}

async fn answer_clarification(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, question, answer)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ClarificationAnswerRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let answer = clarification_answer::answer(
        &state.pool,
        workspace,
        actor,
        situation,
        analysis,
        question,
        answer,
        &input.text,
    )
    .await?;
    Ok(no_store(
        clarification_answer_json(&answer),
        if answer.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_clarification_answers(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, question)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<ClarificationAnswerQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (answers, next_after) = clarification_answer::list(
        &state.pool,
        workspace,
        situation,
        analysis,
        question,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({
            "analysis_id": analysis,
            "question_id": question,
            "next_after": next_after,
            "answers": answers.iter().map(clarification_answer_json).collect::<Vec<_>>(),
            "answers_are_new_attributed_context": true,
            "answers_do_not_rewrite_frozen_analysis_input": true,
            "answers_are_not_evidence": true
        }),
        StatusCode::OK,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UsedContributionQuery {
    after: Option<Uuid>,
    limit: Option<i64>,
}

fn used_contribution_json(item: &analysis_context_usage::UsedContribution) -> Value {
    json!({
        "contribution_id":item.contribution_id,
        "author_principal_id":item.author,
        "kind":item.kind,
        "text":item.text,
        "scope":item.scope,
        "related_evidence_id":item.related_evidence_id,
        "input_revision":item.input_revision,
        "recorded_by_principal_id":item.recorded_by,
        "replayed":item.replayed,
        "used_does_not_imply_true":true,
        "is_verified_evidence":false
    })
}

async fn record_used_contribution(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, contribution)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let item = analysis_context_usage::record(
        &state.pool,
        workspace,
        actor,
        situation,
        analysis,
        contribution,
    )
    .await?;
    Ok(no_store(
        used_contribution_json(&item),
        if item.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_used_contributions(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<UsedContributionQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (items, next_after) = analysis_context_usage::list(
        &state.pool,
        workspace,
        situation,
        analysis,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({
            "analysis_id":analysis,
            "next_after":next_after,
            "used_contributions":items.iter().map(used_contribution_json).collect::<Vec<_>>(),
            "presence_in_input_does_not_imply_use":true,
            "use_does_not_imply_truth":true
        }),
        StatusCode::OK,
    ))
}

async fn get_reanalysis_revision(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = reanalysis_revision::explain(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await
    .map_err(|error| match error {
        reanalysis_revision::RevisionError::Invisible => {
            ApiError(StatusCode::NOT_FOUND, "reanalysis revision not found")
        }
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reanalysis revision unavailable",
        ),
    })?;
    Ok(no_store(json!(view), StatusCode::OK))
}

async fn analysis_context_summary(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<UsedContributionQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (items, next_after) = analysis_context_summary::list(
        &state.pool,
        workspace,
        situation,
        analysis,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({
            "analysis_id":analysis,
            "input_revision":items.first().map(|item| item.input_revision),
            "next_after":next_after,
            "contributions":items.iter().map(|item| json!({
                "contribution_id":item.contribution_id,
                "author_principal_id":item.author,
                "kind":item.kind,
                "text":item.text,
                "scope":item.scope,
                "related_evidence_id":item.related_evidence_id,
                "present_in_frozen_input":true,
                "used_by_analysis":item.used_by_analysis,
                "use_recorded_by_principal_id":item.use_recorded_by,
                "is_verified_evidence":false
            })).collect::<Vec<_>>(),
            "presence_in_input_does_not_imply_use":true,
            "use_does_not_imply_truth":true
        }),
        StatusCode::OK,
    ))
}

async fn list_route_analysis_history(
    State(state): State<AppState>,
    Path((workspace, situation, argument, grounding_set)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<analysis_route_history::HistoryQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let route = epistemic_workbench::GroundingRouteRef {
        argument_id: argument,
        grounding_set_id: grounding_set,
    };
    let history =
        analysis_route_history::list(&state.pool, workspace, situation, route, query).await?;
    Ok(no_store(json!(history), StatusCode::OK))
}

async fn analysis_delta(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let delta = analysis_delta::get(&state.pool, workspace, situation, analysis).await?;
    Ok(no_store(
        json!({
            "analysis_id":delta.analysis_id,
            "input_revision":delta.input_revision,
            "current_situation_revision":delta.current_revision,
            "input_fingerprint":delta.input_fingerprint,
            "current_fingerprint":delta.current_fingerprint,
            "input_is_current":delta.input_is_current,
            "focus_changed":delta.focus_before!=delta.focus_now,
            "focus_before":delta.focus_before,
            "focus_now":delta.focus_now,
            "added_source_document_ids":delta.added_sources,
            "removed_source_document_ids":delta.removed_sources,
            "changed_workbench_route_use_count":delta.changed_workbench_route_use_count,
            "workbench_route_use_changes":delta.workbench_route_use_changes,
            "workbench_route_coverage":delta.workbench_route_coverage,
            "newly_recorded_shared_origin_count":delta.newly_recorded_shared_origin_count,
            "newly_recorded_shared_origins":delta.newly_recorded_shared_origins,
            "shared_origin_comparison_is_partial":delta.shared_origin_comparison_is_partial,
            "added_contributions":delta.added_contributions.iter().map(|c|json!({
                "contribution_id":c.id,"author_principal_id":c.author,"kind":c.kind,
                "text":c.text,"scope":c.scope,"related_evidence_id":c.related_evidence_id,
                "is_verified_evidence":false
            })).collect::<Vec<_>>(),
            "removed_contributions":delta.removed_contributions.iter().map(|c|json!({
                "contribution_id":c.contribution_id,"kind":c.kind,"text":c.text,
                "current_status":c.current_status,"corrected_by":c.corrected_by,
                "is_verified_evidence":false
            })).collect::<Vec<_>>(),
            "delta_is_not_a_truth_judgement":true,
            "reanalysis_is_not_automatic":true
        }),
        StatusCode::OK,
    ))
}

async fn analysis_review(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let r = analysis_review::get(&state.pool, workspace, situation, analysis).await?;
    Ok(no_store(
        json!({
            "analysis_id":r.analysis_id,"goal":r.goal,"requested_by_principal_id":r.requested_by,
            "reanalysis_of":r.reanalysis_of,"input_revision":r.input_revision,
            "current_situation_revision":r.current_revision,"input_is_current":r.input_is_current,
            "output_present":r.output_present,
            "sources":{"present_in_input":r.input_source_count,"opaque_pdfs":r.input_pdf_count,"catalogued_fragments":r.catalogued_fragment_count,"examined_fragments":r.examined_fragment_count},
            "human_context":{"present_in_input":r.input_context_count,"recorded_as_used":r.used_context_count},
            "clarifications":{"questions":r.clarification_question_count,"answered_questions":r.answered_question_count,"answers":r.clarification_answer_count},
            "delta":{"focus_changed":r.focus_changed,"sources_added":r.added_source_count,"sources_removed":r.removed_source_count,"context_added":r.added_context_count,"context_removed":r.removed_context_count},
            "counts_do_not_establish_completeness_or_truth":true,
            "human_review_required":true
        }),
        StatusCode::OK,
    ))
}

fn examined_fragment_json(fragment: &analysis_coverage::ExaminedFragment) -> Value {
    json!({
        "evidence_id": fragment.evidence_id,
        "document_id": fragment.document_id,
        "ordinal": fragment.ordinal,
        "byte_start": fragment.byte_start,
        "byte_end": fragment.byte_end,
        "speaker_label": fragment.speaker_label,
        "recorded_by_principal_id": fragment.recorded_by,
        "replayed": fragment.replayed,
        "coverage_claim": "EXAMINED_FRAGMENT",
        "proves_full_source_examined": false
    })
}

async fn record_examined_fragment(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, evidence)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let fragment =
        analysis_coverage::record(&state.pool, workspace, actor, situation, analysis, evidence)
            .await?;
    Ok(no_store(
        examined_fragment_json(&fragment),
        if fragment.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalysisCoverageQuery {
    after: Option<Uuid>,
    limit: Option<i64>,
}

async fn analysis_coverage_summary(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<AnalysisCoverageQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (documents, next_after) = analysis_coverage::summarize(
        &state.pool,
        workspace,
        situation,
        analysis,
        query.after,
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(no_store(
        json!({
            "analysis_id": analysis,
            "coverage_scope": "FROZEN_ANALYSIS_INPUT",
            "next_after": next_after,
            "documents": documents.iter().map(|document| json!({
                "document_id": document.document_id,
                "format": document.format,
                "catalogued_fragment_count": document.catalogued_fragment_count,
                "examined_fragment_count": document.examined_fragment_count,
                "all_catalogued_fragments_examined": document.catalogued_fragment_count > 0
                    && document.catalogued_fragment_count == document.examined_fragment_count,
                "proves_full_source_examined": false
            })).collect::<Vec<_>>(),
            "source_present_does_not_mean_examined": true,
            "all_catalogued_fragments_examined_does_not_prove_unsupported_media_examined": true
        }),
        StatusCode::OK,
    ))
}

async fn list_examined_fragments(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<AnalysisCoverageQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (fragments, next_after) = analysis_coverage::list(
        &state.pool,
        workspace,
        situation,
        analysis,
        query.after,
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(no_store(
        json!({
            "analysis_id": analysis,
            "next_after": next_after,
            "fragments": fragments.iter().map(examined_fragment_json).collect::<Vec<_>>(),
            "empty_means_no_examined_fragment_was_recorded": true,
            "empty_does_not_mean_no_source_was_available": true
        }),
        StatusCode::OK,
    ))
}

impl From<SituationStoreError> for ApiError {
    fn from(error: SituationStoreError) -> Self {
        match error {
            SituationStoreError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid situation input")
            }
            SituationStoreError::Conflict => {
                Self(StatusCode::CONFLICT, "situation identifier conflict")
            }
            SituationStoreError::Invisible => {
                Self(StatusCode::NOT_FOUND, "situation or source unavailable")
            }
            SituationStoreError::Inactive => {
                Self(StatusCode::CONFLICT, "contribution is no longer active")
            }
            SituationStoreError::Database(sqlx::Error::Database(ref db))
                if matches!(db.code().as_deref(), Some("23514" | "23503")) =>
            {
                Self(
                    StatusCode::BAD_REQUEST,
                    "situation referential validation failed",
                )
            }
            _ => Self(StatusCode::INTERNAL_SERVER_ERROR, "situation unavailable"),
        }
    }
}

fn situation_json(snapshot: &situation_store::SituationSnapshot) -> Value {
    json!({
        "situation_id": snapshot.situation_id,
        "revision": snapshot.revision,
        "fingerprint": snapshot.fingerprint,
        "focus": snapshot.focus,
        "source_document_ids": snapshot.sources,
        "contributions": snapshot.contributions.iter().map(|c| json!({
            "contribution_id": c.id,
            "author_principal_id": c.author,
            "kind": c.kind,
            "text": c.text,
            "scope": c.scope,
            "related_evidence_id": c.related_evidence_id,
            "status_at_revision": "ACTIVE",
            "is_verified_evidence": false
        })).collect::<Vec<_>>(),
        "snapshot_is_frozen": true
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SituationCreateRequest {
    focus: String,
}

async fn create_situation(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<SituationCreateRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let result =
        situation_store::create(&state.pool, workspace, actor, situation, &input.focus).await?;
    let mut value = situation_json(&result.snapshot);
    value["replayed"] = json!(result.replayed);
    Ok(no_store(
        value,
        if result.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn get_situation(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (snapshot, pdfs) =
        situation_store::current_with_attached_pdfs(&state.pool, workspace, situation).await?;
    let mut value = situation_json(&snapshot);
    value["attached_pdfs"] = json!(pdfs);
    Ok(no_store(value, StatusCode::OK))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SituationFocusRequest {
    focus: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PurposeRequest {
    purpose_text: String,
    reason: String,
    downstream_use: Option<String>,
}

async fn record_purpose(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<PurposeRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let recorded = purpose_history::record(
        &state.pool,
        workspace,
        situation,
        event,
        actor,
        NewPurpose {
            purpose_text: &body.purpose_text,
            reason: &body.reason,
            downstream_use: body.downstream_use.as_deref(),
        },
    )
    .await
    .map_err(|error| match error {
        PurposeError::Invalid => ApiError(StatusCode::BAD_REQUEST, "invalid purpose input"),
        PurposeError::Invisible => ApiError(StatusCode::NOT_FOUND, "situation unavailable"),
        PurposeError::Conflict => ApiError(StatusCode::CONFLICT, "purpose event conflict"),
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "purpose history unavailable",
        ),
    })?;
    Ok(no_store(
        json!({
            "event_id":recorded.event_id,
            "event_no":recorded.event_no,
            "purpose_text":recorded.purpose_text,
            "reason":recorded.reason,
            "downstream_use":recorded.downstream_use,
            "recorded_by_principal_id":recorded.recorded_by,
            "replayed":recorded.replayed,
            "purpose_is_evidence":false
        }),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_purpose_history(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let events = purpose_history::history(&state.pool, workspace, situation)
        .await
        .map_err(|error| match error {
            PurposeError::Invisible => ApiError(StatusCode::NOT_FOUND, "situation unavailable"),
            _ => ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "purpose history unavailable",
            ),
        })?;
    Ok(no_store(
        json!({
            "events":events,
            "purpose_is_evidence":false,
            "purpose_changes_rewrite_history":false
        }),
        StatusCode::OK,
    ))
}

async fn set_situation_focus(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<SituationFocusRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let result =
        situation_store::set_focus(&state.pool, workspace, actor, situation, &input.focus).await?;
    let mut value = situation_json(&result.snapshot);
    value["replayed"] = json!(result.replayed);
    Ok(no_store(value, StatusCode::OK))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SituationContributionRequest {
    kind: String,
    text: String,
    related_evidence_id: Option<Uuid>,
}

async fn add_situation_contribution(
    State(state): State<AppState>,
    Path((workspace, situation, contribution)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<SituationContributionRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let kind = ContributionKind::parse(&input.kind).ok_or(ApiError(
        StatusCode::BAD_REQUEST,
        "invalid contribution kind",
    ))?;
    let result = situation_store::add_contribution(
        &state.pool,
        workspace,
        actor,
        situation,
        contribution,
        kind,
        &input.text,
        input.related_evidence_id,
    )
    .await?;
    let mut value = situation_json(&result.snapshot);
    value["replayed"] = json!(result.replayed);
    Ok(no_store(
        value,
        if result.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SituationCorrectionRequest {
    text: String,
    related_evidence_id: Option<Uuid>,
}

async fn correct_situation_contribution(
    State(state): State<AppState>,
    Path((workspace, situation, contribution, replacement)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<SituationCorrectionRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let result = situation_store::correct_contribution(
        &state.pool,
        workspace,
        actor,
        situation,
        contribution,
        replacement,
        &input.text,
        input.related_evidence_id,
    )
    .await?;
    let mut value = situation_json(&result.snapshot);
    value["replayed"] = json!(result.replayed);
    Ok(no_store(
        value,
        if result.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn retract_situation_contribution(
    State(state): State<AppState>,
    Path((workspace, situation, contribution)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let result = situation_store::retract_contribution(
        &state.pool,
        workspace,
        actor,
        situation,
        contribution,
    )
    .await?;
    let mut value = situation_json(&result.snapshot);
    value["replayed"] = json!(result.replayed);
    Ok(no_store(value, StatusCode::OK))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SituationRevisionQuery {
    after: Option<i64>,
    limit: Option<i64>,
}

async fn list_situation_revisions(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<SituationRevisionQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (revisions, next_after) = situation_store::list_revisions(
        &state.pool,
        workspace,
        situation,
        query.after.unwrap_or(0),
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({
            "situation_id": situation,
            "revisions": revisions.iter().map(|r| json!({
                "revision": r.revision,
                "fingerprint": r.fingerprint,
                "focus": r.focus,
                "actor_principal_id": r.actor,
                "cause": r.cause
            })).collect::<Vec<_>>(),
            "next_after": next_after
        }),
        StatusCode::OK,
    ))
}

async fn get_situation_revision(
    State(state): State<AppState>,
    Path((workspace, situation, revision)): Path<(Uuid, Uuid, i64)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let snapshot =
        situation_store::get_snapshot(&state.pool, workspace, situation, Some(revision)).await?;
    Ok(no_store(situation_json(&snapshot), StatusCode::OK))
}

impl From<IdentityError> for ApiError {
    fn from(e: IdentityError) -> Self {
        match e {
            IdentityError::Sql(sqlx::Error::Database(ref db))
                if matches!(db.code().as_deref(), Some("23514" | "23503")) =>
            {
                Self(
                    StatusCode::BAD_REQUEST,
                    "identity referential validation failed",
                )
            }
            IdentityError::Input => Self(StatusCode::BAD_REQUEST, "invalid identity input"),
            IdentityError::Conflict => Self(StatusCode::CONFLICT, "identity or event ID conflict"),
            IdentityError::Invisible => {
                Self(StatusCode::NOT_FOUND, "document or workspace unavailable")
            }
            _ => Self(StatusCode::INTERNAL_SERVER_ERROR, "identity unavailable"),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityCreate {
    display_label: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HypothesisInput {
    kind: String,
    left_evidence_id: Uuid,
    right_evidence_id: Uuid,
    human_note: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HypothesisPageQuery {
    after: Option<Uuid>,
    limit: Option<i64>,
}
impl From<HypothesisError> for ApiError {
    fn from(err: HypothesisError) -> Self {
        match err {
            HypothesisError::Invalid => Self(StatusCode::BAD_REQUEST, "invalid human hypothesis"),
            HypothesisError::Conflict => Self(StatusCode::CONFLICT, "hypothesis ID conflict"),
            HypothesisError::Invisible => {
                Self(StatusCode::NOT_FOUND, "workspace or evidence unavailable")
            }
            HypothesisError::Database(sqlx::Error::Database(ref db))
                if matches!(db.code().as_deref(), Some("23514" | "23503")) =>
            {
                Self(StatusCode::BAD_REQUEST, "invalid hypothesis reference")
            }
            _ => Self(StatusCode::INTERNAL_SERVER_ERROR, "hypotheses unavailable"),
        }
    }
}
async fn record_hypothesis(
    State(state): State<AppState>,
    Path((workspace, hypothesis)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<HypothesisInput>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let r = hypotheses::record(
        &state.pool,
        workspace,
        actor,
        hypothesis,
        &input.kind,
        input.left_evidence_id,
        input.right_evidence_id,
        &input.human_note,
    )
    .await?;
    Ok(no_store(
        json!({
            "hypothesis_id":r.id,"kind":r.kind,"left_evidence_id":r.left,
            "right_evidence_id":r.right,"human_note":r.human_note,
            "actor_principal_id":r.actor,"replayed":r.replayed,
            "status":"HUMAN_HYPOTHESIS","is_verified_fact":false
        }),
        if r.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}
async fn list_hypotheses(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
    Query(query): Query<HypothesisPageQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (records, next_after) = hypotheses::list(
        &state.pool,
        workspace,
        query.after,
        query.limit.unwrap_or(25),
    )
    .await?;
    Ok(no_store(
        json!({
            "hypotheses":records.iter().map(|r|json!({
                "hypothesis_id":r.id,"kind":r.kind,"left_evidence_id":r.left,
                "right_evidence_id":r.right,"human_note":r.human_note,
                "actor_principal_id":r.actor,"status":"HUMAN_HYPOTHESIS","is_verified_fact":false
            })).collect::<Vec<_>>(),
            "next_after":next_after
        }),
        StatusCode::OK,
    ))
}

impl From<DecisionError> for ApiError {
    fn from(error: DecisionError) -> Self {
        match error {
            DecisionError::Invalid => Self(StatusCode::BAD_REQUEST, "invalid decision input"),
            DecisionError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "decision runtime role unavailable",
            ),
            DecisionError::Database(sqlx::Error::Database(ref db))
                if matches!(db.code().as_deref(), Some("23503" | "23514" | "23505")) =>
            {
                Self(StatusCode::BAD_REQUEST, "invalid decision reference")
            }
            DecisionError::Database(_) => {
                Self(StatusCode::INTERNAL_SERVER_ERROR, "decision unavailable")
            }
        }
    }
}

impl From<DecisionReadinessError> for ApiError {
    fn from(error: DecisionReadinessError) -> Self {
        match error {
            DecisionReadinessError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid decision readiness")
            }
            DecisionReadinessError::Invisible => {
                Self(StatusCode::NOT_FOUND, "decision unavailable")
            }
            DecisionReadinessError::Conflict => {
                Self(StatusCode::CONFLICT, "decision readiness conflict")
            }
            DecisionReadinessError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "decision readiness runtime role unavailable",
            ),
            DecisionReadinessError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "decision readiness unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionPointRequest {
    question: String,
    context_note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionOptionRequest {
    ordinal: i32,
    text: String,
    tradeoff_note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionSelectionRequest {
    kind: String,
    option_id: Option<Uuid>,
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReversalConditionRequest {
    condition_id: Uuid,
    condition_text: String,
    impact: String,
    acquisition_note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionReadinessRequest {
    subject_label: String,
    readiness: String,
    rationale: String,
    unresolved_unknowns: String,
    #[serde(default)]
    reversal_conditions: Vec<ReversalConditionRequest>,
}

async fn create_decision_point(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, decision)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<DecisionPointRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    decision_points::create(
        &state.pool,
        scope,
        decision,
        &input.question,
        input.context_note.as_deref(),
        actor,
    )
    .await?;
    Ok(no_store(
        json!({"decision_id":decision,"human_owns_decision":true}),
        StatusCode::CREATED,
    ))
}

async fn add_decision_option(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, decision, option)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<DecisionOptionRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    decision_points::add_option(
        &state.pool,
        scope,
        decision,
        &DecisionOption {
            option_id: option,
            ordinal: input.ordinal,
            text: input.text,
            tradeoff_note: input.tradeoff_note,
        },
        actor,
    )
    .await?;
    Ok(no_store(
        json!({"decision_id":decision,"option_id":option,"options_are_automatically_ranked":false}),
        StatusCode::CREATED,
    ))
}

async fn record_decision_selection(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, decision, event)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<DecisionSelectionRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    decision_points::append_selection(
        &state.pool,
        scope,
        decision,
        &SelectionEvent {
            event_id: event,
            kind: input.kind,
            option_id: input.option_id,
            note: input.note,
            recorded_by: actor,
        },
    )
    .await?;
    Ok(no_store(
        json!({"decision_id":decision,"event_id":event,"selection_means_executed":false}),
        StatusCode::CREATED,
    ))
}

async fn list_decision_points(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    Ok(no_store(
        json!(decision_points::package(&state.pool, scope).await?),
        StatusCode::OK,
    ))
}

async fn record_decision_readiness(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, decision, assessment)): Path<(
        Uuid,
        Uuid,
        Uuid,
        Uuid,
        Uuid,
    )>,
    headers: HeaderMap,
    Json(input): Json<DecisionReadinessRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let view = decision_readiness::record(
        &state.pool,
        scope,
        actor,
        &DecisionReadinessInput {
            assessment_id: assessment,
            decision_id: decision,
            subject_label: input.subject_label,
            readiness: input.readiness,
            rationale: input.rationale,
            unresolved_unknowns: input.unresolved_unknowns,
            reversal_conditions: input
                .reversal_conditions
                .into_iter()
                .map(|x| ReversalConditionInput {
                    condition_id: x.condition_id,
                    condition_text: x.condition_text,
                    impact: x.impact,
                    acquisition_note: x.acquisition_note,
                })
                .collect(),
        },
    )
    .await?;
    Ok(no_store(
        json!(view),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_decision_readiness(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    Ok(no_store(
        json!({
            "decision_readiness": decision_readiness::latest(&state.pool, scope).await?,
            "readiness_claims_omniscience": false,
            "human_owns_decision": true
        }),
        StatusCode::OK,
    ))
}

impl From<IntegrityScopeError> for ApiError {
    fn from(error: IntegrityScopeError) -> Self {
        match error {
            IntegrityScopeError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid integrity assessment")
            }
            IntegrityScopeError::Invisible => {
                Self(StatusCode::NOT_FOUND, "integrity source unavailable")
            }
            IntegrityScopeError::Conflict => {
                Self(StatusCode::CONFLICT, "integrity assessment conflict")
            }
            IntegrityScopeError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "integrity runtime role unavailable",
            ),
            IntegrityScopeError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "integrity assessment unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IntegrityScopeRequest {
    integrity_scope: String,
    authenticity: String,
    completeness: String,
    rationale: String,
    assertion_kind: String,
}

async fn record_integrity_scope(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, document, assessment)): Path<(
        Uuid,
        Uuid,
        Uuid,
        Uuid,
        Uuid,
    )>,
    headers: HeaderMap,
    Json(input): Json<IntegrityScopeRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let recorded = integrity_scope::record(
        &state.pool,
        scope,
        actor,
        &IntegrityAssessmentInput {
            assessment_id: assessment,
            document_id: document,
            integrity_scope: input.integrity_scope,
            authenticity: input.authenticity,
            completeness: input.completeness,
            rationale: input.rationale,
            assertion_kind: input.assertion_kind,
        },
    )
    .await?;
    Ok(no_store(
        json!(recorded),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_integrity_scope(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    Ok(no_store(
        json!({
            "assessments": integrity_scope::list(&state.pool, scope).await?,
            "byte_continuity_establishes_authenticity": false,
            "byte_continuity_establishes_completeness": false
        }),
        StatusCode::OK,
    ))
}

impl From<CollectionProvenanceError> for ApiError {
    fn from(error: CollectionProvenanceError) -> Self {
        match error {
            CollectionProvenanceError::Invalid => Self(
                StatusCode::BAD_REQUEST,
                "invalid collection provenance event",
            ),
            CollectionProvenanceError::Invisible => Self(
                StatusCode::NOT_FOUND,
                "collection provenance reference unavailable",
            ),
            CollectionProvenanceError::Conflict => {
                Self(StatusCode::CONFLICT, "collection provenance conflict")
            }
            CollectionProvenanceError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "collection provenance runtime role unavailable",
            ),
            CollectionProvenanceError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "collection provenance unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectionProvenanceRequest {
    actor_label: String,
    actor_role: String,
    operation: String,
    input_document_id: Option<Uuid>,
    input_evidence_id: Option<Uuid>,
    output_document_id: Option<Uuid>,
    output_evidence_id: Option<Uuid>,
    occurred_at: Option<String>,
    method: String,
    assertion_kind: String,
    qualification: String,
    note: String,
}

async fn record_collection_provenance(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, event)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<CollectionProvenanceRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let analysis_scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let recorded = collection_provenance::record(
        &state.pool,
        analysis_scope,
        actor,
        &CollectionEventInput {
            event_id: event,
            actor_label: input.actor_label,
            actor_role: input.actor_role,
            operation: input.operation,
            input_document_id: input.input_document_id,
            input_evidence_id: input.input_evidence_id,
            output_document_id: input.output_document_id,
            output_evidence_id: input.output_evidence_id,
            occurred_at: input.occurred_at,
            method: input.method,
            assertion_kind: input.assertion_kind,
            qualification: input.qualification,
            note: input.note,
        },
    )
    .await?;
    Ok(no_store(
        json!(recorded),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_collection_provenance(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let analysis_scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let events = collection_provenance::list(&state.pool, analysis_scope).await?;
    Ok(no_store(
        json!({
            "events": events,
            "collector_is_original_author": false,
            "operator_is_epistemically_privileged": false,
            "collection_metadata_establishes_authenticity": false
        }),
        StatusCode::OK,
    ))
}

impl From<SourceScopeError> for ApiError {
    fn from(error: SourceScopeError) -> Self {
        match error {
            SourceScopeError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid source scope assertion")
            }
            SourceScopeError::Invisible => {
                Self(StatusCode::NOT_FOUND, "source scope reference unavailable")
            }
            SourceScopeError::Conflict => {
                Self(StatusCode::CONFLICT, "source scope assertion conflict")
            }
            SourceScopeError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "source scope runtime role unavailable",
            ),
            SourceScopeError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "source scope unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceScopeRequest {
    source_family: String,
    collection_status: String,
    scope_description: String,
    reason: String,
    collector_label: Option<String>,
    date_scope: Option<String>,
    assertion_kind: String,
    document_id: Option<Uuid>,
    supersedes_scope_id: Option<Uuid>,
}

async fn record_source_scope(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, scope_id)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<SourceScopeRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let analysis_scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let recorded = source_scope::record(
        &state.pool,
        analysis_scope,
        actor,
        &SourceScopeInput {
            scope_id,
            source_family: input.source_family,
            collection_status: input.collection_status,
            scope_description: input.scope_description,
            reason: input.reason,
            collector_label: input.collector_label,
            date_scope: input.date_scope,
            assertion_kind: input.assertion_kind,
            document_id: input.document_id,
            supersedes_scope_id: input.supersedes_scope_id,
        },
    )
    .await?;
    Ok(no_store(
        json!(recorded),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_source_scope(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let analysis_scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let assertions = source_scope::list(&state.pool, analysis_scope).await?;
    Ok(no_store(
        json!({
            "source_scope": assertions,
            "missingness_establishes_misconduct": false,
            "uncollected_means_absent": false,
            "unknown_existence_means_clean_collection": false
        }),
        StatusCode::OK,
    ))
}

impl From<TemporalStateError> for ApiError {
    fn from(error: TemporalStateError) -> Self {
        match error {
            TemporalStateError::Invalid => {
                Self(StatusCode::BAD_REQUEST, "invalid temporal assertion")
            }
            TemporalStateError::Invisible => Self(
                StatusCode::NOT_FOUND,
                "temporal assertion reference unavailable",
            ),
            TemporalStateError::Conflict => {
                Self(StatusCode::CONFLICT, "temporal assertion conflict")
            }
            TemporalStateError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "temporal state runtime role unavailable",
            ),
            TemporalStateError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "temporal state unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemporalAssertionRequest {
    subject_label: String,
    assertion_type: String,
    object_text: String,
    valid_from: Option<String>,
    valid_to: Option<String>,
    epistemic_kind: String,
    qualification: String,
    evidence_id: Option<Uuid>,
    contribution_id: Option<Uuid>,
    rationale: String,
}

async fn record_temporal_state(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, assertion)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<TemporalAssertionRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let recorded = temporal_state::record(
        &state.pool,
        scope,
        actor,
        &TemporalAssertionInput {
            assertion_id: assertion,
            subject_label: input.subject_label,
            assertion_type: input.assertion_type,
            object_text: input.object_text,
            valid_from: input.valid_from,
            valid_to: input.valid_to,
            epistemic_kind: input.epistemic_kind,
            qualification: input.qualification,
            evidence_id: input.evidence_id,
            contribution_id: input.contribution_id,
            rationale: input.rationale,
        },
    )
    .await?;
    Ok(no_store(
        json!(recorded),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_temporal_state(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let assertions = temporal_state::list(&state.pool, scope).await?;
    Ok(no_store(
        json!({
            "assertions": assertions,
            "assertions_establish_truth": false,
            "formal_authority_is_practical_influence": false,
            "inferred_awareness_is_observed_knowledge": false
        }),
        StatusCode::OK,
    ))
}

impl From<HypothesisPortfolioError> for ApiError {
    fn from(error: HypothesisPortfolioError) -> Self {
        match error {
            HypothesisPortfolioError::Invalid => Self(
                StatusCode::BAD_REQUEST,
                "invalid hypothesis portfolio input",
            ),
            HypothesisPortfolioError::Conflict => {
                Self(StatusCode::CONFLICT, "hypothesis portfolio conflict")
            }
            HypothesisPortfolioError::Invisible => {
                Self(StatusCode::NOT_FOUND, "hypothesis portfolio unavailable")
            }
            HypothesisPortfolioError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "hypothesis portfolio runtime role unavailable",
            ),
            HypothesisPortfolioError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "hypothesis portfolio unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HypothesisPortfolioEventRequest {
    event_kind: String,
    note: String,
}

async fn get_hypothesis_portfolio(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let portfolio = hypothesis_portfolio::portfolio(&state.pool, scope).await?;
    Ok(no_store(json!(portfolio), StatusCode::OK))
}

async fn record_hypothesis_portfolio_event(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, interpretation, event)): Path<(
        Uuid,
        Uuid,
        Uuid,
        Uuid,
        Uuid,
    )>,
    headers: HeaderMap,
    Json(input): Json<HypothesisPortfolioEventRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let recorded = hypothesis_portfolio::append_event(
        &state.pool,
        scope,
        actor,
        interpretation,
        event,
        &input.event_kind,
        &input.note,
    )
    .await?;
    Ok(no_store(
        json!(recorded),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

impl From<WorkbenchError> for ApiError {
    fn from(error: WorkbenchError) -> Self {
        match error {
            WorkbenchError::Invalid => Self(
                StatusCode::BAD_REQUEST,
                "invalid epistemic workbench request",
            ),
            WorkbenchError::Invisible => Self(
                StatusCode::NOT_FOUND,
                "epistemic workbench object unavailable",
            ),
            WorkbenchError::Conflict => Self(
                StatusCode::CONFLICT,
                "epistemic workbench identity conflict",
            ),
            WorkbenchError::ExposureReviewChanged => Self(
                StatusCode::CONFLICT,
                "exposure review changed. Check the order again before recording a decision",
            ),
            WorkbenchError::ArtifactDependenceReviewChanged => Self(
                StatusCode::CONFLICT,
                "artifact dependence review changed. Check the basis again before recording a decision",
            ),
            WorkbenchError::RouteDecisionChanged => Self(
                StatusCode::CONFLICT,
                "another decision changed the route. Check its current state before recording a decision",
            ),
            WorkbenchError::ChronologyComparisonChanged => Self(
                StatusCode::PRECONDITION_FAILED,
                "chronology comparison changed before it could be saved",
            ),
            WorkbenchError::SharedExposureComparisonChanged => Self(
                StatusCode::PRECONDITION_FAILED,
                "shared exposure comparison changed before it could be saved",
            ),
            WorkbenchError::Privileged | WorkbenchError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "epistemic workbench unavailable",
            ),
        }
    }
}

impl From<ActorError> for ApiError {
    fn from(error: ActorError) -> Self {
        match error {
            ActorError::Invalid => Self(StatusCode::BAD_REQUEST, "invalid actor input"),
            ActorError::Invisible => Self(StatusCode::NOT_FOUND, "actor or source unavailable"),
            ActorError::Conflict => Self(StatusCode::CONFLICT, "actor replay conflict"),
            ActorError::Privileged => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "actor runtime role unavailable",
            ),
            ActorError::Database(sqlx::Error::Database(ref db))
                if matches!(db.code().as_deref(), Some("23503" | "23514" | "23505")) =>
            {
                Self(StatusCode::BAD_REQUEST, "invalid actor reference")
            }
            ActorError::Database(_) => Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "actor registry unavailable",
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActorCreateRequest {
    display_label: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertNodeRequest {
    kind: epistemic_workbench::ExpertNodeKind,
    text: String,
    rationale: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertRelationRequest {
    family: epistemic_workbench::RelationFamily,
    kind: epistemic_workbench::RelationKind,
    left_object_id: Uuid,
    right_object_id: Uuid,
    rationale: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertArgumentRequest {
    conclusion_object_id: Uuid,
    mode: epistemic_workbench::ArgumentMode,
    rationale: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertGroundingSetRequest {
    effect: epistemic_workbench::GroundingEffect,
    adequacy: epistemic_workbench::GroundingAdequacy,
    rationale: String,
    members: Vec<epistemic_workbench::NewGroundingMember>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertReassessmentReviewRequest {
    grounding_set_id: Option<Uuid>,
    disposition: epistemic_workbench::ReassessmentDisposition,
    note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertRouteApplicabilityRequest {
    condition_object_id: Uuid,
    assessment: epistemic_workbench::ApplicabilityAssessment,
    rationale: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertEvidenceSearchQuery {
    q: String,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpertInputDraftRequest {
    text: Option<String>,
    representation_id: Option<Uuid>,
}

async fn propose_expert_input_draft(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ExpertInputDraftRequest>,
) -> Result<Response, ApiError> {
    let investigator = guard(&state, &headers, workspace, Capability::Write).await?;
    let snapshot = situation_store::get_snapshot(&state.pool, workspace, situation, None).await?;
    let (input_text, source) = match (input.text, input.representation_id) {
        (Some(text), None) => (text, None),
        (None, Some(representation)) => {
            let (source, text) = epistemic_input_draft::load_source(
                &state.pool,
                workspace,
                situation,
                snapshot.revision,
                representation,
            )
            .await
            .map_err(|error| match error {
                epistemic_workbench::WorkbenchError::Invalid => ApiError(
                    StatusCode::BAD_REQUEST,
                    "draft source must be a human transcription with one declared speaker",
                ),
                other => other.into(),
            })?;
            (text, Some(source))
        }
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "supply either text or a representation_id",
            ));
        }
    };
    let request = epistemic_input_draft::request(&input_text).ok_or(ApiError(
        StatusCode::BAD_REQUEST,
        "invalid draft input text",
    ))?;
    let response = invoke_workbench_model(&state, &request).await?;
    let draft =
        epistemic_input_draft::validate(&input_text, response.value, source.as_ref()).ok_or(
            ApiError(StatusCode::BAD_GATEWAY, "model returned an invalid draft"),
        )?;
    let record = epistemic_input_draft::DraftRecord {
        draft_id: Uuid::new_v4(),
        situation_revision: snapshot.revision,
        requested_by: investigator,
        input_text,
        provider: response
            .effective_provider
            .unwrap_or_else(|| state.model.provider().to_owned()),
        model: response
            .effective_model
            .unwrap_or_else(|| state.model.model().to_owned()),
        source,
        draft,
        adoption: None,
    };
    epistemic_input_draft::record(&state.pool, workspace, situation, &record).await?;
    Ok(no_store(json!(record), StatusCode::OK))
}

async fn invoke_workbench_model(
    state: &AppState,
    request: &ModelRequest,
) -> Result<ModelResponse, ApiError> {
    if state.model.provider() == "unconfigured" {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "reasoning model not configured",
        ));
    }
    tokio::time::timeout(
        std::time::Duration::from_secs(120),
        state.model.invoke(request),
    )
    .await
    .map_err(|_| ApiError(StatusCode::GATEWAY_TIMEOUT, "model request timed out"))?
    .map_err(|error| match error {
        crate::model_adapter::ModelError::Timeout => {
            ApiError(StatusCode::GATEWAY_TIMEOUT, "model request timed out")
        }
        _ => ApiError(StatusCode::BAD_GATEWAY, "model request failed"),
    })
}

async fn describe_expert_workbench_selection(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(selection): Json<epistemic_workbench_prose::ProseSelection>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Write).await?;
    let snapshot = epistemic_workbench::snapshot(&state.pool, workspace, situation).await?;
    let (request, references) = epistemic_workbench_prose::prepare(
        &snapshot,
        &selection,
        epistemic_workbench_prose::GraphModelTask::Describe,
    )
    .ok_or(ApiError(
        StatusCode::BAD_REQUEST,
        "invalid or oversized Workbench selection",
    ))?;
    let response = invoke_workbench_model(&state, &request).await?;
    let prose =
        epistemic_workbench_prose::validate(response.value, &references).ok_or(ApiError(
            StatusCode::BAD_GATEWAY,
            "model returned an invalid description",
        ))?;
    Ok(no_store(
        json!({
            "prose":prose,
            "basis":references,
            "provider":response.effective_provider.as_deref().unwrap_or_else(|| state.model.provider()),
            "model":response.effective_model.as_deref().unwrap_or_else(|| state.model.model()),
        }),
        StatusCode::OK,
    ))
}

async fn suggest_expert_workbench_investigation(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(selection): Json<epistemic_workbench_prose::ProseSelection>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Write).await?;
    let snapshot = epistemic_workbench::snapshot(&state.pool, workspace, situation).await?;
    let (request, references) = epistemic_workbench_prose::prepare(
        &snapshot,
        &selection,
        epistemic_workbench_prose::GraphModelTask::SuggestInvestigation,
    )
    .ok_or(ApiError(
        StatusCode::BAD_REQUEST,
        "invalid or oversized Workbench selection",
    ))?;
    let response = invoke_workbench_model(&state, &request).await?;
    let result = epistemic_workbench_prose::validate_suggestions(response.value, &references)
        .ok_or(ApiError(
            StatusCode::BAD_GATEWAY,
            "model returned invalid suggestions",
        ))?;
    Ok(no_store(
        json!({
            "suggestions":result.suggestions,
            "basis":references,
            "provider":response.effective_provider.as_deref().unwrap_or_else(|| state.model.provider()),
            "model":response.effective_model.as_deref().unwrap_or_else(|| state.model.model()),
        }),
        StatusCode::OK,
    ))
}

async fn get_expert_input_draft(
    State(state): State<AppState>,
    Path((workspace, situation, draft)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let investigator = guard(&state, &headers, workspace, Capability::Read).await?;
    let record =
        epistemic_input_draft::read(&state.pool, workspace, situation, draft, investigator).await?;
    Ok(no_store(json!(record), StatusCode::OK))
}

async fn adopt_expert_input_draft(
    State(state): State<AppState>,
    Path((workspace, situation, draft)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(reviewed): Json<epistemic_input_draft::InputDraft>,
) -> Result<Response, ApiError> {
    let investigator = guard(&state, &headers, workspace, Capability::Write).await?;
    let adoption = epistemic_input_draft::adopt(
        &state.pool,
        workspace,
        situation,
        draft,
        investigator,
        reviewed,
    )
    .await?;
    let status = if adoption.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!(adoption), status))
}

async fn search_expert_workbench_evidence(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    Query(input): Query<ExpertEvidenceSearchQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let results = epistemic_workbench::search_evidence(
        &state.pool,
        workspace,
        situation,
        &input.q,
        input.limit.unwrap_or(20),
    )
    .await?;
    Ok(no_store(json!({ "results": results }), StatusCode::OK))
}

async fn get_expert_epistemic_workbench(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let mut snapshot = epistemic_workbench::snapshot(&state.pool, workspace, situation).await?;
    snapshot.investigator_free_text_compiler_enabled = state.model.provider() != "unconfigured";
    Ok(no_store(json!(snapshot), StatusCode::OK))
}

async fn lookup_public_prominence(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<public_prominence::Lookup>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result = public_prominence::lookup(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn list_public_prominence_records(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<public_prominence::CatalogQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = public_prominence::catalog(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn list_prominence_encounters(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<public_prominence::EncountersQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = public_prominence::encounters(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_public_prominence_lineage(
    State(state): State<AppState>,
    Path((workspace, situation, record)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<public_prominence::RecordQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let lineage =
        public_prominence::lineage(&state.pool, workspace, situation, record, query).await?;
    Ok(no_store(json!(lineage), StatusCode::OK))
}

async fn get_public_prominence(
    State(state): State<AppState>,
    Path((workspace, situation, record)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<public_prominence::RecordQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let history = public_prominence::get(&state.pool, workspace, situation, record, query).await?;
    Ok(no_store(json!(history), StatusCode::OK))
}

async fn withdraw_public_prominence(
    State(state): State<AppState>,
    Path((workspace, situation, record)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<public_prominence::WithdrawalInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        public_prominence::withdraw(&state.pool, workspace, situation, author, record, input)
            .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(
        json!({"record_id":record,"replayed":!created}),
        status,
    ))
}

async fn correct_public_prominence(
    State(state): State<AppState>,
    Path((workspace, situation, record)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<public_prominence::CorrectionInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let replacement = input.replacement_record_id;
    let created =
        public_prominence::correct(&state.pool, workspace, situation, author, record, input)
            .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(
        json!({"record_id":record,"replacement_record_id":replacement,"replayed":!created}),
        status,
    ))
}

async fn record_public_prominence(
    State(state): State<AppState>,
    Path((workspace, situation, record)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<public_prominence::Input>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        public_prominence::record(&state.pool, workspace, situation, author, record, input).await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(
        json!({"record_id": record, "replayed": !created}),
        status,
    ))
}

async fn compare_chronology(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<chronology::Input>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let comparison = chronology::compare(&state.pool, workspace, situation, input).await?;
    let body = json!(comparison);
    let hash = chronology_snapshot::result_sha256(&body)?;
    let mut response = no_store(body, StatusCode::OK);
    response
        .headers_mut()
        .insert("x-niccolo-result-sha256", hash.parse().unwrap());
    Ok(response)
}

async fn compare_chronology_cutoffs(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<chronology::AcrossCutoffs>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let difference = chronology::compare_cutoffs(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(difference), StatusCode::OK))
}

async fn compare_chronology_alternatives(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<chronology::Alternatives>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result = chronology::compare_alternatives(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn compare_chronology_source_omissions(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<chronology::SourceOmissions>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let comparisons =
        chronology::compare_source_omissions(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(comparisons), StatusCode::OK))
}

async fn chronology_next_check(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<chronology::Input>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result = chronology_probe::examine(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn list_chronology_snapshots(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<chronology_snapshot::ListQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let archived = chronology_snapshot::list(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(archived), StatusCode::OK))
}

async fn get_chronology_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let stored = chronology_snapshot::get(&state.pool, workspace, situation, snapshot).await?;
    Ok(no_store(json!({"snapshot":stored}), StatusCode::OK))
}

async fn compare_chronology_snapshots(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<chronology_snapshot::DifferenceQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let comparison = chronology_snapshot::difference(
        &state.pool,
        workspace,
        situation,
        query.prior_snapshot_id,
        snapshot,
    )
    .await?;
    Ok(no_store(json!(comparison), StatusCode::OK))
}

async fn recheck_chronology_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<chronology_snapshot::RecheckQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let comparison =
        chronology_snapshot::recheck(&state.pool, workspace, situation, snapshot, query).await?;
    Ok(no_store(json!(comparison), StatusCode::OK))
}

async fn record_chronology_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<chronology::Input>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let mut fingerprints = headers.get_all("x-niccolo-expected-result-sha256").iter();
    let expected = fingerprints
        .next()
        .map(|value| value.to_str())
        .transpose()
        .map_err(|_| {
            ApiError(
                StatusCode::BAD_REQUEST,
                "invalid chronology comparison hash",
            )
        })?;
    if fingerprints.next().is_some() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "multiple chronology comparison hashes",
        ));
    }
    let (stored, created) = chronology_snapshot::record(
        &state.pool,
        workspace,
        situation,
        author,
        snapshot,
        input,
        expected,
    )
    .await?;
    Ok(no_store(
        json!({"snapshot":stored,"replayed":!created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn list_event_order(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(filter): Query<event_order::List>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = event_order::list(&state.pool, workspace, situation, filter).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_event_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(lookup): Query<event_order::Lookup>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let report = event_order::get(
        &state.pool,
        workspace,
        situation,
        report,
        &lookup.known_through,
    )
    .await?;
    Ok(no_store(json!(report), StatusCode::OK))
}

async fn get_event_order_lineage(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(lookup): Query<event_order::Lookup>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let lineage = event_order::lineage(&state.pool, workspace, situation, report, lookup).await?;
    Ok(no_store(json!(lineage), StatusCode::OK))
}

async fn record_event_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<event_order::Input>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        event_order::record(&state.pool, workspace, situation, author, report, input).await?;
    Ok(no_store(
        json!({"report_id": report, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn withdraw_event_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<event_order::WithdrawalInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        event_order::withdraw(&state.pool, workspace, situation, author, report, input).await?;
    Ok(no_store(
        json!({"report_id": report, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn correct_event_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<event_order::CorrectionInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let replacement = input.replacement_report_id;
    let created =
        event_order::correct(&state.pool, workspace, situation, author, report, input).await?;
    Ok(no_store(
        json!({"report_id": report, "replacement_report_id": replacement, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn review_detail_exposure(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<detail_exposure::Input>,
) -> Result<Response, ApiError> {
    let viewer = guard(&state, &headers, workspace, Capability::Read).await?;
    let review = detail_exposure::review(&state.pool, workspace, situation, input).await?;
    let mut body = review.with_sha256()?;
    let own_reports = review.withdrawable_report_ids(viewer);
    if !own_reports.is_empty() {
        body["withdrawable_order_report_ids"] = json!(own_reports);
    }
    Ok(no_store(body, StatusCode::OK))
}

async fn compare_shared_exposure_witness_omissions(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<shared_exposure_queries::WitnessOmissions>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result =
        shared_exposure_queries::witness_omissions(&state.pool, workspace, situation, input)
            .await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn compare_shared_exposure_omissions(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<shared_exposure_queries::Omissions>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result =
        shared_exposure_queries::omissions(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn compare_shared_exposure_cutoffs(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<shared_exposure_queries::Cutoffs>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result = shared_exposure_queries::cutoffs(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn compare_shared_exposure_alternatives(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<shared_exposure_queries::Alternatives>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result =
        shared_exposure_queries::alternatives(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn next_shared_exposure_checks(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<shared_exposure::Input>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result =
        shared_exposure_queries::next_checks(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn list_shared_exposure_relationships(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<shared_exposure::RelationshipQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = shared_exposure::relationships(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn review_shared_exposure(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<shared_exposure::Input>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result = shared_exposure::review(&state.pool, workspace, situation, input).await?;
    let result = json!(result);
    let digest = chronology_snapshot::result_sha256(&result)?;
    let mut response = no_store(result, StatusCode::OK);
    response.headers_mut().insert(
        "x-niccolo-result-sha256",
        digest.parse().expect("hexadecimal checksum"),
    );
    Ok(response)
}

async fn list_shared_exposure_snapshots(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<shared_exposure_snapshot::ListQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = shared_exposure_snapshot::list(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn compare_shared_exposure_snapshots(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<shared_exposure_snapshot::DifferenceQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result = shared_exposure_snapshot::difference(
        &state.pool,
        workspace,
        situation,
        query.prior_snapshot_id,
        snapshot,
    )
    .await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn recheck_shared_exposure_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<shared_exposure_snapshot::RecheckQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let result =
        shared_exposure_snapshot::recheck(&state.pool, workspace, situation, snapshot, query)
            .await?;
    Ok(no_store(json!(result), StatusCode::OK))
}

async fn get_shared_exposure_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let stored = shared_exposure_snapshot::get(&state.pool, workspace, situation, snapshot).await?;
    Ok(no_store(json!({"snapshot":stored}), StatusCode::OK))
}

async fn record_shared_exposure_snapshot(
    State(state): State<AppState>,
    Path((workspace, situation, snapshot)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<shared_exposure::Input>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let mut fingerprints = headers.get_all("x-niccolo-expected-result-sha256").iter();
    let expected = fingerprints
        .next()
        .map(|value| value.to_str())
        .transpose()
        .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid shared exposure hash"))?;
    if fingerprints.next().is_some() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "multiple shared exposure hashes",
        ));
    }
    let (stored, created) = shared_exposure_snapshot::record(
        &state.pool,
        workspace,
        situation,
        author,
        snapshot,
        input,
        expected,
    )
    .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(
        json!({"snapshot":stored,"replayed":!created}),
        status,
    ))
}

async fn get_exposure_order_lineage(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<exposure_order::ReportLookup>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let lineage = exposure_order::lineage(&state.pool, workspace, situation, report, query).await?;
    Ok(no_store(json!(lineage), StatusCode::OK))
}

async fn list_exposure_order_reports(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(input): Query<exposure_order::ListReports>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = exposure_order::list_reports(&state.pool, workspace, situation, input).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_exposure_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(lookup): Query<exposure_order::ReportLookup>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let history =
        exposure_order::report_history(&state.pool, workspace, situation, report, lookup).await?;
    Ok(no_store(json!(history), StatusCode::OK))
}

async fn record_exposure_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<exposure_order::Input>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        exposure_order::record(&state.pool, workspace, situation, author, report, input).await?;
    Ok(no_store(
        json!({"report_id": report, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn withdraw_exposure_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<exposure_order::WithdrawalInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        exposure_order::withdraw(&state.pool, workspace, situation, author, report, input).await?;
    Ok(no_store(
        json!({"report_id": report, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn correct_exposure_order(
    State(state): State<AppState>,
    Path((workspace, situation, report)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<exposure_order::CorrectionInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let replacement = input.replacement_report_id;
    let created =
        exposure_order::correct(&state.pool, workspace, situation, author, report, input).await?;
    Ok(no_store(
        json!({
            "report_id": report,
            "replacement_report_id": replacement,
            "replayed": !created
        }),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn list_route_use_decisions(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<route_use::ListQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = route_use::list(&state.pool, workspace, situation, query).await?;
    Ok(no_store(json!(page), StatusCode::OK))
}

async fn get_route_use_decision(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let record = route_use::get(&state.pool, workspace, situation, event).await?;
    Ok(no_store(json!(record), StatusCode::OK))
}

async fn record_investigator_route_use(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<route_use::InvestigatorInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let (decision, created) =
        route_use::record_investigator(&state.pool, workspace, situation, event, author, input)
            .await?;
    Ok(no_store(
        json!({"decision": decision, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn record_detail_route_use(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<route_use::Input>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let (decision, created) =
        route_use::record(&state.pool, workspace, situation, event, author, input).await?;
    Ok(no_store(
        json!({"decision": decision, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn list_artifact_dependence_reconsiderations(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<route_use::DependenceReconsiderationQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let list =
        route_use::reconsiderable_dependence(&state.pool, workspace, situation, query).await?;
    Ok(no_store(list, StatusCode::OK))
}

async fn preview_artifact_dependence_route_use(
    State(state): State<AppState>,
    Path((workspace, situation)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<route_use::DependencePreviewQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let preview = route_use::preview_dependence(&state.pool, workspace, situation, query).await?;
    Ok(no_store(preview, StatusCode::OK))
}

async fn record_artifact_dependence_route_use(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<route_use::ArtifactDependenceInput>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let (decision, created) = route_use::record_artifact_dependence(
        &state.pool,
        workspace,
        situation,
        event,
        author,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"decision": decision, "replayed": !created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}

async fn create_expert_epistemic_node(
    State(state): State<AppState>,
    Path((workspace, situation, object)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ExpertNodeRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let node = epistemic_workbench::create_node(
        &state.pool,
        workspace,
        situation,
        recorder,
        object,
        input.kind,
        &input.text,
        &input.rationale,
    )
    .await?;
    let status = if node.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"node":node}), status))
}

async fn create_expert_epistemic_relation(
    State(state): State<AppState>,
    Path((workspace, situation, relation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ExpertRelationRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let relation = epistemic_workbench::create_relation(
        &state.pool,
        workspace,
        situation,
        recorder,
        relation,
        input.family,
        input.kind,
        input.left_object_id,
        input.right_object_id,
        &input.rationale,
    )
    .await?;
    let status = if relation.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"relation":relation}), status))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactProvenanceRequest {
    rationale: String,
}

async fn link_expert_artifact_provenance(
    State(state): State<AppState>,
    Path((workspace, situation, object, representation)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ArtifactProvenanceRequest>,
) -> Result<Response, ApiError> {
    let author = guard(&state, &headers, workspace, Capability::Write).await?;
    let inserted = epistemic_workbench::link_artifact_provenance(
        &state.pool,
        workspace,
        situation,
        author,
        object,
        representation,
        &input.rationale,
    )
    .await?;
    let status = if inserted {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(json!({"replayed":!inserted}), status))
}

async fn create_expert_epistemic_argument(
    State(state): State<AppState>,
    Path((workspace, situation, argument)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ExpertArgumentRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let argument = epistemic_workbench::create_argument(
        &state.pool,
        workspace,
        situation,
        recorder,
        argument,
        input.conclusion_object_id,
        input.mode,
        &input.rationale,
    )
    .await?;
    let status = if argument.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"argument":argument}), status))
}

async fn create_expert_grounding_set(
    State(state): State<AppState>,
    Path((workspace, situation, argument, grounding)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ExpertGroundingSetRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let grounding = epistemic_workbench::create_grounding_set(
        &state.pool,
        workspace,
        situation,
        recorder,
        argument,
        grounding,
        input.effect,
        input.adequacy,
        &input.rationale,
        &input.members,
    )
    .await?;
    let status = if grounding.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"grounding":grounding}), status))
}

async fn review_expert_interpretation_dependency(
    State(state): State<AppState>,
    Path((workspace, situation, dependency, event)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::interpretation_dependency::InterpretationReviewInput>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::interpretation_dependency::review(
        &state.pool,
        workspace,
        situation,
        actor,
        dependency,
        event,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"review":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_interpretation_dependency(
    State(state): State<AppState>,
    Path((workspace, situation, dependency)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<
        epistemic_workbench::interpretation_dependency::InterpretationDependencyInput,
    >,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::interpretation_dependency::record(
        &state.pool,
        workspace,
        situation,
        actor,
        dependency,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"dependency":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_response_interpretation(
    State(state): State<AppState>,
    Path((workspace, situation, utterance, interpretation, revision)): Path<(
        Uuid,
        Uuid,
        Uuid,
        Uuid,
        Uuid,
    )>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::inquiry_response::InterpretationInput>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::inquiry_response::record_interpretation(
        &state.pool,
        actor,
        epistemic_workbench::inquiry_response::InterpretationTarget {
            workspace,
            situation,
            utterance,
            interpretation,
            revision,
        },
        input,
    )
    .await?;
    Ok(no_store(
        json!({"interpretation":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn confirm_expert_response_interpretation(
    State(state): State<AppState>,
    Path((workspace, situation, utterance, interpretation, revision, event)): Path<(
        Uuid,
        Uuid,
        Uuid,
        Uuid,
        Uuid,
        Uuid,
    )>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::inquiry_response::ConfirmationInput>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::inquiry_response::confirm_interpretation(
        &state.pool,
        actor,
        epistemic_workbench::inquiry_response::InterpretationTarget {
            workspace,
            situation,
            utterance,
            interpretation,
            revision,
        },
        event,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"interpretation":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_question_decision(
    State(state): State<AppState>,
    Path((workspace, situation, decision)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::inquiry_decision::InquiryDecisionInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::inquiry_decision::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        decision,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"decision":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_decision_review(
    State(state): State<AppState>,
    Path((workspace, situation, decision, event)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::inquiry_decision_review::DecisionBasisReviewInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::inquiry_decision_review::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        decision,
        event,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"review":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_action_recommendation(
    State(state): State<AppState>,
    Path((workspace, situation, recommendation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::action_recommendation::RecommendationInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::action_recommendation::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        recommendation,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"recommendation":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_action_decision(
    State(state): State<AppState>,
    Path((workspace, situation, decision)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::action_decision::DecisionInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::action_decision::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        decision,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"decision":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_intervention(
    State(state): State<AppState>,
    Path((workspace, situation, record)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::intervention::InterventionInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::intervention::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        record,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"record":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_intervention_assessment(
    State(state): State<AppState>,
    Path((workspace, situation, assessment)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::intervention::CausalAssessmentInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::intervention::assess(
        &state.pool,
        workspace,
        situation,
        recorder,
        assessment,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"assessment":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_intervention_review(
    State(state): State<AppState>,
    Path((workspace, situation, review)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::intervention::CausalReviewInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::intervention::review(
        &state.pool,
        workspace,
        situation,
        recorder,
        review,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"review":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_normative_assessment(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::normative_assessment::NormativeInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::normative_assessment::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        event,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"assessment":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_actor_state(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::actor_state::StateInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::actor_state::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        event,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"state":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_actor_act(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::actor_act::ActInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = epistemic_workbench::actor_act::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        event,
        input,
    )
    .await?;
    Ok(no_store(
        json!({"act":view}),
        if view.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_expert_question_response(
    State(state): State<AppState>,
    Path((workspace, situation, question, response)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::inquiry_response::ResponseInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let response = epistemic_workbench::inquiry_response::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        question,
        response,
        input,
    )
    .await?;
    let status = if response.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"response": response}), status))
}

async fn record_expert_assessment(
    State(state): State<AppState>,
    Path((workspace, situation, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::assessment::AssessmentInput>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let assessment = epistemic_workbench::assessment::record(
        &state.pool,
        workspace,
        situation,
        recorder,
        event,
        input,
    )
    .await?;
    let status = if assessment.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"assessment": assessment}), status))
}

async fn record_expert_assessment_dependency(
    State(state): State<AppState>,
    Path((workspace, situation, dependency)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::assessment::DependencyInput>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let dependency = epistemic_workbench::assessment::record_dependency(
        &state.pool,
        workspace,
        situation,
        actor,
        dependency,
        input,
    )
    .await?;
    let status = if dependency.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"dependency":dependency}), status))
}

async fn record_expert_assessment_dependency_review(
    State(state): State<AppState>,
    Path((workspace, situation, dependency, event)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::assessment::DependencyReviewInput>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let review = epistemic_workbench::assessment::record_dependency_review(
        &state.pool,
        workspace,
        situation,
        actor,
        dependency,
        event,
        input,
    )
    .await?;
    let status = if review.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"review":review}), status))
}

async fn record_expert_assessment_downstream_review(
    State(state): State<AppState>,
    Path((workspace, situation, dependency, event)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<epistemic_workbench::assessment::DownstreamReviewInput>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let review = epistemic_workbench::assessment::record_downstream_review(
        &state.pool,
        workspace,
        situation,
        actor,
        dependency,
        event,
        input,
    )
    .await?;
    let status = if review.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"review":review}), status))
}

async fn record_expert_route_applicability(
    State(state): State<AppState>,
    Path((workspace, situation, argument, grounding, event)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ExpertRouteApplicabilityRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let assessment = epistemic_workbench::record_route_applicability(
        &state.pool,
        workspace,
        situation,
        recorder,
        event,
        argument,
        grounding,
        input.condition_object_id,
        input.assessment,
        &input.rationale,
    )
    .await?;
    let status = if assessment.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"assessment": assessment}), status))
}

async fn record_expert_reassessment_review(
    State(state): State<AppState>,
    Path((workspace, situation, relation, argument, event)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ExpertReassessmentReviewRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let review = epistemic_workbench::record_reassessment_review(
        &state.pool,
        workspace,
        situation,
        recorder,
        event,
        relation,
        argument,
        input.grounding_set_id,
        input.disposition,
        &input.note,
    )
    .await?;
    let status = if review.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(no_store(json!({"review":review}), status))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActorKindRequest {
    actor_kind: Option<String>,
    rationale: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActorBindingRequest {
    speaker_label: String,
    actor_id: Option<Uuid>,
    rationale: String,
}

async fn list_actors(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    Ok(no_store(
        json!({
            "actors": actors::list(&state.pool, workspace).await?,
            "actor_kind_is_investigation_gate": false,
            "actor_kind_establishes_mind": false
        }),
        StatusCode::OK,
    ))
}

async fn create_actor(
    State(state): State<AppState>,
    Path((workspace, actor_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ActorCreateRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let (actor, replayed) = actors::create(
        &state.pool,
        workspace,
        recorder,
        actor_id,
        &input.display_label,
    )
    .await?;
    Ok(no_store(
        json!({"actor":actor,"replayed":replayed}),
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_actor_kind(
    State(state): State<AppState>,
    Path((workspace, actor_id, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ActorKindRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let recorded = actors::record_kind(
        &state.pool,
        workspace,
        recorder,
        actor_id,
        event,
        input.actor_kind.as_deref(),
        &input.rationale,
    )
    .await?;
    Ok(no_store(
        json!(recorded),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn record_actor_binding(
    State(state): State<AppState>,
    Path((workspace, document, event)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<ActorBindingRequest>,
) -> Result<Response, ApiError> {
    let recorder = guard(&state, &headers, workspace, Capability::Write).await?;
    let recorded = actors::bind_source_speaker(
        &state.pool,
        workspace,
        recorder,
        document,
        &input.speaker_label,
        event,
        input.actor_id,
        &input.rationale,
    )
    .await?;
    Ok(no_store(
        json!(recorded),
        if recorded.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn list_identity_subjects(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    Query(query): Query<SourceQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = identity::list_identities(
        &state.pool,
        workspace,
        query.after,
        query.limit.unwrap_or(100),
    )
    .await
    .map_err(|error| match error {
        IdentityError::Input => ApiError(StatusCode::BAD_REQUEST, "invalid identity page"),
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "identity catalog unavailable",
        ),
    })?;
    Ok(no_store(
        json!({
            "identities": page.identities.iter().map(|identity| json!({
                "person_id": identity.person_id,
                "display_label": identity.display_label,
            })).collect::<Vec<_>>(),
            "next_after": page.next_after,
            "catalog_is_human_curated": true,
        }),
        StatusCode::OK,
    ))
}

async fn create_identity(
    State(state): State<AppState>,
    Path((workspace, person)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<IdentityCreate>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Write).await?;
    let created =
        identity::create_identity(&state.pool, workspace, person, &input.display_label).await?;
    Ok(no_store(
        json!({"person_id":person,"display_label":input.display_label,"replayed":!created}),
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityEventRequest {
    document_id: Uuid,
    speaker_label: String,
    operation: String,
    person_id: Option<Uuid>,
    human_reason: String,
}
async fn record_identity_event(
    State(state): State<AppState>,
    Path((workspace, event_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(input): Json<IdentityEventRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let operation = match input.operation.as_str() {
        "assign" => IdentityAction::Assign,
        "clear" => IdentityAction::Clear,
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "invalid identity operation",
            ));
        }
    };
    let result = identity::record_event(
        &state.pool,
        workspace,
        actor,
        event_id,
        input.document_id,
        &input.speaker_label,
        operation,
        input.person_id,
        &input.human_reason,
    )
    .await?;
    Ok(no_store(
        json!({"event_id":result.event_id,"event_no":result.event_no,
        "document_id":result.document_id,"speaker_label":result.speaker_label,
        "operation":result.action,"person_id":result.person_id,
        "actor_principal_id":result.actor_principal_id,"human_reason":result.human_reason,
        "replayed":result.replayed}),
        if result.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}
async fn effective_identities(
    State(state): State<AppState>,
    Path((workspace, document)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let bindings = identity::effective_bindings(&state.pool, workspace, document).await?;
    Ok(no_store(
        json!({"document_id":document,"bindings":bindings.iter().map(|b|json!({
       "speaker_label":b.speaker_label,"person_id":b.person_id,"event_id":b.event_id,
       "event_no":b.event_no
    })).collect::<Vec<_>>()}),
        StatusCode::OK,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    after: Option<i64>,
    limit: Option<i64>,
}
async fn identity_history(
    State(state): State<AppState>,
    Path((workspace, document)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Query(query): Query<HistoryQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (events, next_after) = identity::event_history(
        &state.pool,
        workspace,
        document,
        query.after.unwrap_or(0),
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(no_store(
        json!({"document_id":document,"next_after":next_after,
           "events":events.iter().map(|e|json!({"event_id":e.event_id,"event_no":e.event_no,
              "speaker_label":e.speaker_label,"operation":e.action,"person_id":e.person_id,
              "actor_principal_id":e.actor_principal_id,"human_reason":e.human_reason
           })).collect::<Vec<_>>()
        }),
        StatusCode::OK,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    #[test]
    fn strict_bearer_header() {
        let mut h = HeaderMap::new();
        assert!(bearer(&h).is_err());
        h.insert(header::AUTHORIZATION, "basic test".parse().unwrap());
        assert!(bearer(&h).is_err());
        h.insert(header::AUTHORIZATION, "Bearer ncl_test".parse().unwrap());
        assert_eq!(bearer(&h).unwrap(), "ncl_test");
    }
    #[test]
    fn ambiguous_bearer_headers_are_rejected() {
        let mut headers = HeaderMap::new();
        headers.append(header::AUTHORIZATION, "Bearer token_one".parse().unwrap());
        headers.append(header::AUTHORIZATION, "Bearer token_two".parse().unwrap());
        assert!(bearer(&headers).is_err());
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer token_one".parse().unwrap());
        assert_eq!(bearer(&headers).unwrap(), "token_one");
    }
    #[tokio::test]
    async fn all_http_responses_have_privacy_headers() {
        use tower::ServiceExt;
        let router = router(PgPool::connect_lazy("postgres://x@127.0.0.1/test").unwrap());
        for path in ["/", "/app.js", "/styles.css", "/healthz", "/does-not-exist"] {
            let response = router
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(
                response.headers()[header::X_CONTENT_TYPE_OPTIONS],
                "nosniff"
            );
            assert_eq!(response.headers()["referrer-policy"], "no-referrer");
            assert_eq!(response.headers()["x-frame-options"], "DENY");
            assert!(response.headers().contains_key("content-security-policy"));
        }
    }

    #[tokio::test]
    async fn first_party_shell_exposes_all_three_intentions_without_database_access() {
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let router = router(PgPool::connect_lazy("postgres://x@127.0.0.1/test").unwrap());
        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .uri("/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let html = std::str::from_utf8(&body).unwrap();
        assert!(html.contains("I am about to say or do something"));
        assert!(html.contains("I am trying to understand something"));
        assert!(html.contains("Help me figure out what matters"));
        assert!(html.contains("does not upload or claim to analyze them"));
    }
    #[tokio::test]
    async fn framework_generated_errors_keep_privacy_headers() {
        use tower::ServiceExt;
        let router = router(PgPool::connect_lazy("postgres://x@127.0.0.1/test").unwrap());
        let too_big = vec![0_u8; 4 * 1024 * 1024 + 1];
        let attempts = [
            (
                "PUT",
                "/healthz",
                Vec::new(),
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            (
                "POST",
                "/v1/workspaces/00000000-0000-0000-0000-000000000001/situations/00000000-0000-0000-0000-000000000002",
                too_big,
                StatusCode::PAYLOAD_TOO_LARGE,
            ),
        ];
        for (method, path, body, expected) in attempts {
            let response = router
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .method(method)
                        .uri(path)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(response.headers()["referrer-policy"], "no-referrer");
        }
    }
    #[tokio::test]
    async fn health_is_not_a_private_data_endpoint() {
        use tower::ServiceExt;
        let router = router(PgPool::connect_lazy("postgres://x@127.0.0.1/test").unwrap());
        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
}

async fn get_bff_epistemic(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = bff_epistemic::get(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "epistemic view unavailable",
        )
    })?;
    Ok(no_store(json!(view), StatusCode::OK))
}

async fn get_reasoning_handoff(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let handoff = reasoning_handoff::bundle(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning handoff unavailable",
        )
    })?;
    let sha256 = reasoning_handoff::sha256(&handoff).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning handoff unavailable",
        )
    })?;
    Ok(no_store(
        json!({
            "handoff": handoff,
            "handoff_sha256": sha256,
            "read_model_is_authority": false,
            "read_model_executes_actions": false
        }),
        StatusCode::OK,
    ))
}

async fn list_reasoning_handoff_receipts(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let current = reasoning_handoff::bundle(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning handoff unavailable",
        )
    })?;
    let current_sha = reasoning_handoff::sha256(&current).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning handoff unavailable",
        )
    })?;
    let rows = review_governance::handoff_receipts(&state.pool, workspace, situation, analysis)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "handoff receipts unavailable",
            )
        })?;
    Ok(no_store(
        json!({
            "receipts": rows.into_iter().map(|r| {
                let matches_current_handoff = r.handoff_sha256 == current_sha;
                json!({
                    "receipt_id": r.receipt_id,
                    "handoff_sha256": r.handoff_sha256,
                    "kind": r.kind,
                    "note": r.note,
                    "recipient_principal_id": r.recipient,
                    "created_at": r.created_at,
                    "matches_current_handoff": matches_current_handoff,
                    "receipt_means_agreement": r.receipt_means_agreement,
                    "receipt_grants_authority": r.receipt_grants_authority
                })
            }).collect::<Vec<_>>(),
            "current_handoff_sha256": current_sha,
            "receipt_means_agreement": false,
            "receipt_grants_authority": false
        }),
        StatusCode::OK,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandoffReceiptRequest {
    handoff_sha256: String,
    kind: String,
    note: Option<String>,
}

async fn record_reasoning_handoff_receipt(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, receipt)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<HandoffReceiptRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let current = reasoning_handoff::bundle(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning handoff unavailable",
        )
    })?;
    let current_sha = reasoning_handoff::sha256(&current).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning handoff unavailable",
        )
    })?;
    if body.handoff_sha256 != current_sha {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "handoff changed; refresh before recording receipt",
        ));
    }
    let receipt_kind = body.kind.clone();
    let replayed = review_governance::record_handoff_receipt(
        &state.pool,
        workspace,
        situation,
        analysis,
        &HandoffReceipt {
            receipt_id: receipt,
            handoff_sha256: body.handoff_sha256,
            kind: body.kind,
            note: body.note,
            recipient: actor,
        },
    )
    .await
    .map_err(|error| match error {
        ReviewGovernanceError::Invalid => {
            ApiError(StatusCode::BAD_REQUEST, "invalid handoff receipt")
        }
        ReviewGovernanceError::Conflict => {
            ApiError(StatusCode::CONFLICT, "handoff receipt replay conflict")
        }
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "handoff receipt unavailable",
        ),
    })?;
    Ok(no_store(
        json!({
            "receipt_id": receipt,
            "handoff_sha256": current_sha,
            "kind": receipt_kind,
            "recipient_principal_id": actor,
            "replayed": replayed,
            "receipt_means_agreement": false,
            "receipt_grants_authority": false
        }),
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

async fn get_reasoning_input_summary(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let packet = reasoning_packet::build(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning input unavailable",
        )
    })?;
    let sha256 = reasoning_packet::sha256(&packet).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "reasoning input unavailable",
        )
    })?;
    Ok(no_store(
        json!({
            "analysis_id": analysis,
            "input_revision": packet.frozen_input.revision,
            "input_is_current": packet.frozen_input.input_is_current,
            "workbench_support": packet.frozen_input.workbench_support,
            "source_fragment_count_total": packet.frozen_input.source_fragment_count_total,
            "source_fragment_count_included": packet.frozen_input.source_fragment_count_included,
            "source_bytes_included": packet.frozen_input.source_bytes_included,
            "source_packet_truncated": packet.frozen_input.source_packet_truncated,
            "artifact_representation_count_total": packet.frozen_input.artifact_representation_count_total,
            "artifact_representation_count_included": packet.frozen_input.artifact_representation_count_included,
            "artifact_representation_bytes_included": packet.frozen_input.artifact_representation_bytes_included,
            "artifact_packet_truncated": packet.frozen_input.artifact_packet_truncated,
            "identity_event_no_max": packet.frozen_input.identity_event_no_max,
            "identity_binding_count": packet.frozen_input.identity_bindings.len(),
            "identity_bindings_are_human_confirmed": packet.frozen_input.identity_bindings_are_human_confirmed,
            "matching_speaker_labels_imply_same_person": packet.frozen_input.matching_speaker_labels_imply_same_person,
            "reasoning_packet_sha256": sha256,
            "packet_asserts_truth": packet.packet_asserts_truth,
            "summary_is_provider_input_observability": true
        }),
        StatusCode::OK,
    ))
}

#[derive(Deserialize)]
struct BffDashboardQuery {
    operation: Option<Uuid>,
}
async fn get_bff_dashboard(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(q): Query<BffDashboardQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = bff_dashboard::get(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
        q.operation,
    )
    .await
    .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "dashboard unavailable"))?;
    Ok(no_store(json!(view), StatusCode::OK))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceRequestEventRequest {
    kind: String,
    note: String,
}

async fn list_source_requests(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let source_requests = human_handoff::source_requests(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "source requests unavailable",
        )
    })?;
    Ok(no_store(
        json!({
            "analysis_id": analysis,
            "source_requests": source_requests,
            "human_owns_external_action": true,
            "acceptance_fetches_external_material": false
        }),
        StatusCode::OK,
    ))
}

async fn record_source_request_event(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, request, event)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<SourceRequestEventRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let replayed = human_handoff::append_source_request_event(
        &state.pool,
        crate::analysis_structure::AnalysisScope {
            workspace,
            situation,
            analysis,
        },
        request,
        &SourceRequestEvent {
            event_id: event,
            kind: body.kind.clone(),
            note: body.note,
            recorded_by: actor,
        },
    )
    .await
    .map_err(|error| match error {
        HandoffError::Invalid => ApiError(StatusCode::BAD_REQUEST, "invalid source request event"),
        HandoffError::Conflict => {
            ApiError(StatusCode::CONFLICT, "source request event replay conflict")
        }
        HandoffError::Invisible => ApiError(StatusCode::NOT_FOUND, "source request unavailable"),
        HandoffError::StateConflict => ApiError(
            StatusCode::CONFLICT,
            "source request decision conflicts with its current state",
        ),
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "source request event unavailable",
        ),
    })?;
    Ok(no_store(
        json!({
            "request_id": request,
            "event_id": event,
            "kind": body.kind,
            "recorded_by_principal_id": actor,
            "replayed": replayed,
            "accepted_means_fetched": false,
            "completion_establishes_evidence": false,
            "system_fetched_external_material": false
        }),
        if replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BffOperationRequest {
    kind: String,
    target_analysis_id: Option<Uuid>,
    parent_operation_id: Option<Uuid>,
    idempotency_key: Option<String>,
    #[serde(default = "empty_object")]
    input: Value,
    deadline_at: Option<String>,
    step_budget: Option<i32>,
}
fn empty_object() -> Value {
    json!({})
}
#[derive(Deserialize)]
struct BffEventsQuery {
    after: Option<i64>,
    limit: Option<i64>,
}
#[derive(Deserialize)]
struct BffWaitQuery {
    after_version: i64,
    timeout_ms: Option<u64>,
}
#[derive(Deserialize)]
struct BffObserveQuery {
    after_version: i64,
    after_event: Option<i64>,
    timeout_ms: Option<u64>,
    limit: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BffCancelRequest {
    expected_version: i64,
    reason: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgenticHumanResponseRequest {
    response_id: Uuid,
    decision: String,
    response_text: String,
}

fn bff_error(e: BffOperationError) -> ApiError {
    match e {
        BffOperationError::Invalid => {
            ApiError(StatusCode::BAD_REQUEST, "invalid operation request")
        }
        BffOperationError::Invisible => ApiError(StatusCode::NOT_FOUND, "operation not found"),
        BffOperationError::IdempotencyConflict | BffOperationError::StateConflict => {
            ApiError(StatusCode::CONFLICT, "operation conflict")
        }
        BffOperationError::UnsupportedKind => ApiError(
            StatusCode::NOT_IMPLEMENTED,
            "operation kind not executable yet",
        ),
        _ => ApiError(StatusCode::INTERNAL_SERVER_ERROR, "operation unavailable"),
    }
}
fn intent_error(error: IntentError) -> ApiError {
    match error {
        IntentError::Invalid => ApiError(StatusCode::BAD_REQUEST, "invalid human intent request"),
        IntentError::Analysis(error) => error.into(),
        IntentError::Operation(error) => bff_error(error),
    }
}

fn intent_response(
    mut launch: bff_intent::IntentLaunch,
    operation: bff_operations::OperationView,
    status: StatusCode,
) -> Response {
    launch.operation = operation;
    let etag = launch.operation.etag.clone();
    let retry = launch.operation.retry_after_ms;
    let mut response = (status, Json(launch)).into_response();
    response
        .headers_mut()
        .insert(header::ETAG, etag.parse().unwrap());
    if let Some(ms) = retry {
        response
            .headers_mut()
            .insert("x-poll-after-ms", ms.to_string().parse().unwrap());
        response.headers_mut().insert(
            header::RETRY_AFTER,
            ms.div_ceil(1000).to_string().parse().unwrap(),
        );
    }
    response
}

async fn prepare_intent(
    state: &AppState,
    workspace: Uuid,
    situation: Uuid,
    operation: Uuid,
    actor: Uuid,
    request: &IntentRequest,
) -> Result<bff_intent::IntentLaunch, ApiError> {
    bff_intent::submit(&state.pool, workspace, situation, operation, actor, request)
        .await
        .map_err(intent_error)
}

async fn bff_intent_sync(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<IntentRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let launch = prepare_intent(&state, workspace, situation, operation, actor, &request).await?;
    let scope = OperationScope {
        workspace,
        situation,
        operation,
    };
    let view = bff_executor::execute(&state.pool, scope, actor, state.model.as_ref())
        .await
        .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "intent execution failed"))?;
    Ok(intent_response(launch, view, StatusCode::OK))
}

async fn bff_intent_async(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<IntentRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let digest = unique_bearer(&headers)
        .and_then(|token| authz::credential_digest(token).ok())
        .ok_or(ApiError(StatusCode::UNAUTHORIZED, "invalid bearer token"))?;
    let launch = prepare_intent(&state, workspace, situation, operation, actor, &request).await?;
    let view = launch.operation.clone();
    if !view.terminal && view.state != "WAITING_FOR_HUMAN" {
        let pool = state.pool.clone();
        let model = state.model.clone();
        let scope = OperationScope {
            workspace,
            situation,
            operation,
        };
        tokio::spawn(async move {
            authz::with_auth_digest(digest, async move {
                let _ = bff_executor::execute(&pool, scope, actor, model.as_ref()).await;
            })
            .await;
        });
    }
    Ok(intent_response(launch, view, StatusCode::ACCEPTED))
}

fn bff_response(view: bff_operations::OperationView, status: StatusCode) -> Response {
    let etag = view.etag.clone();
    let retry = view.retry_after_ms;
    let mut response = (status, Json(view)).into_response();
    response
        .headers_mut()
        .insert(header::ETAG, etag.parse().unwrap());
    if let Some(ms) = retry {
        response
            .headers_mut()
            .insert("x-poll-after-ms", ms.to_string().parse().unwrap());
        response.headers_mut().insert(
            header::RETRY_AFTER,
            ms.div_ceil(1000).to_string().parse().unwrap(),
        );
    }
    response
}
async fn submit_bff(
    state: &AppState,
    workspace: Uuid,
    situation: Uuid,
    operation: Uuid,
    actor: Uuid,
    request: BffOperationRequest,
) -> Result<bff_operations::OperationView, ApiError> {
    if request.kind == "AGENTIC_ANALYSIS" {
        operation_budget::configured(&request.input)
            .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid operation model budget"))?;
        if request
            .input
            .get("human_intent")
            .is_some_and(|intent| !intent.is_null())
            && crate::agentic_policy::intent_from_operation_input(&request.input).is_none()
        {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "invalid operation human intent",
            ));
        }
    }
    bff_operations::submit(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
        &NewOperation {
            kind: request.kind,
            target_analysis_id: request.target_analysis_id,
            parent_operation_id: request.parent_operation_id,
            idempotency_key: request.idempotency_key,
            input: request.input,
            deadline_at: request.deadline_at,
            step_budget: request.step_budget.unwrap_or(32),
            requested_by: actor,
        },
    )
    .await
    .map_err(|error| match &error {
        BffOperationError::Database(sqlx::Error::Database(database))
            if matches!(
                database.code().as_deref(),
                Some("22007" | "22008" | "22009")
            ) =>
        {
            ApiError(StatusCode::BAD_REQUEST, "invalid operation deadline")
        }
        _ => bff_error(error),
    })
}
async fn bff_operation_sync(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<BffOperationRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    submit_bff(&state, workspace, situation, operation, actor, request).await?;
    let scope = OperationScope {
        workspace,
        situation,
        operation,
    };
    let view = bff_executor::execute(&state.pool, scope, actor, state.model.as_ref())
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "operation execution failed",
            )
        })?;
    Ok(bff_response(view, StatusCode::OK))
}
async fn bff_operation_async(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<BffOperationRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let digest = unique_bearer(&headers)
        .and_then(|token| authz::credential_digest(token).ok())
        .ok_or(ApiError(StatusCode::UNAUTHORIZED, "invalid bearer token"))?;
    let view = submit_bff(&state, workspace, situation, operation, actor, request).await?;
    if !view.terminal && view.state != "WAITING_FOR_HUMAN" {
        let pool = state.pool.clone();
        let model = state.model.clone();
        let scope = OperationScope {
            workspace,
            situation,
            operation,
        };
        tokio::spawn(async move {
            authz::with_auth_digest(digest, async move {
                let _ = bff_executor::execute(&pool, scope, actor, model.as_ref()).await;
            })
            .await;
        });
    }
    Ok(bff_response(view, StatusCode::ACCEPTED))
}
async fn get_bff_operation(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = bff_operations::get(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
    )
    .await
    .map_err(bff_error)?;
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|x| x.to_str().ok())
        == Some(view.etag.as_str())
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response
            .headers_mut()
            .insert(header::ETAG, view.etag.parse().unwrap());
        return Ok(response);
    }
    Ok(bff_response(view, StatusCode::OK))
}
async fn get_bff_operation_events(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(q): Query<BffEventsQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let page = bff_operations::events(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
        q.after.unwrap_or(0),
        q.limit.unwrap_or(50),
    )
    .await
    .map_err(bff_error)?;
    Ok(no_store(json!(page), StatusCode::OK))
}
async fn wait_bff_operation(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(q): Query<BffWaitQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = bff_operations::wait_for_version(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
        q.after_version,
        q.timeout_ms.unwrap_or(5000),
    )
    .await
    .map_err(bff_error)?;
    Ok(bff_response(view, StatusCode::OK))
}

async fn observe_bff_operation(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Query(q): Query<BffObserveQuery>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let observation = bff_operations::observe(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
        q.after_version,
        q.after_event.unwrap_or(0),
        q.timeout_ms.unwrap_or(5000),
        q.limit.unwrap_or(50),
    )
    .await
    .map_err(bff_error)?;
    let etag = observation.operation.etag.clone();
    let mut response = no_store(json!(observation), StatusCode::OK);
    response
        .headers_mut()
        .insert(header::ETAG, etag.parse().unwrap());
    Ok(response)
}

async fn resolve_agentic_human_boundary(
    State(state): State<AppState>,
    Path((workspace, situation, operation, step)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<AgenticHumanResponseRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = OperationScope {
        workspace,
        situation,
        operation,
    };
    let resolved = agentic_controller::resolve_human_boundary(
        &state.pool,
        scope,
        step,
        request.response_id,
        actor,
        &request.decision,
        &request.response_text,
    )
    .await
    .map_err(|e| match e {
        agentic_controller::ControllerError::StateConflict => {
            ApiError(StatusCode::CONFLICT, "agentic human boundary conflict")
        }
        agentic_controller::ControllerError::Invisible => {
            ApiError(StatusCode::NOT_FOUND, "agentic step not found")
        }
        _ => ApiError(StatusCode::BAD_REQUEST, "invalid agentic human response"),
    })?;
    let controller = agentic_controller::view(&state.pool, scope)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "agentic plan unavailable",
            )
        })?;
    Ok(no_store(
        json!({"resolution":resolved,"controller":controller}),
        StatusCode::OK,
    ))
}
async fn get_agentic_operation(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = agentic_controller::view(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
    )
    .await
    .map_err(|_| ApiError(StatusCode::NOT_FOUND, "agentic plan not found"))?;
    Ok(no_store(json!(view), StatusCode::OK))
}
async fn plan_agentic_operation(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = OperationScope {
        workspace,
        situation,
        operation,
    };
    let op = bff_operations::get(&state.pool, scope)
        .await
        .map_err(bff_error)?;
    if op.kind != "AGENTIC_ANALYSIS" {
        return Err(ApiError(StatusCode::CONFLICT, "not an agentic operation"));
    }
    if op.target_analysis_id.is_none() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "agentic operation requires analysis",
        ));
    }
    let (view, created) =
        agentic_runtime::ensure_default_plan_with_status(&state.pool, scope, actor)
            .await
            .map_err(|error| {
                if matches!(
                    error,
                    agentic_runtime::RuntimeError::Controller(
                        agentic_controller::ControllerError::StateConflict
                    )
                ) {
                    return ApiError(StatusCode::CONFLICT, "operation cannot accept a new plan");
                }
                ApiError(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "agentic planning unavailable",
                )
            })?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(no_store(json!(view), status))
}
async fn cancel_bff_operation(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<BffCancelRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let view = bff_operations::cancel(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
        request.expected_version,
        actor,
        &request.reason,
    )
    .await
    .map_err(bff_error)?;
    Ok(bff_response(view, StatusCode::OK))
}

// EPI-004: a human may state a subjective percentage about a specific claim.
// Authentication determines the actor; callers cannot impersonate a principal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HumanCredenceRequest {
    confidence_percent: i16,
    usage_policy: String,
    rationale: String,
}
fn credence_api_error(error: CredenceError) -> ApiError {
    match error {
        CredenceError::Invalid => {
            ApiError(StatusCode::BAD_REQUEST, "invalid subjective confidence")
        }
        CredenceError::Invisible => ApiError(StatusCode::NOT_FOUND, "claim unavailable"),
        CredenceError::Conflict => ApiError(StatusCode::CONFLICT, "credence ID conflict"),
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "human confidence unavailable",
        ),
    }
}
async fn record_human_credence(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, claim, credence)): Path<(Uuid, Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<HumanCredenceRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let submitted = NewHumanCredence {
        credence_id: credence,
        claim_id: claim,
        confidence_percent: body.confidence_percent,
        usage_policy: body.usage_policy,
        rationale: body.rationale,
        recorded_by: actor,
    };
    let inserted = human_credence::record(&state.pool, scope, &submitted)
        .await
        .map_err(credence_api_error)?;
    Ok(no_store(
        json!({
            "credence_id": credence,
            "claim_id": claim,
            "confidence_percent": submitted.confidence_percent,
            "usage_policy": submitted.usage_policy,
            "recorded_by": actor,
            "replayed": !inserted,
            "is_human_declaration": true,
            "is_calibrated_probability": false,
            "is_documentary_evidence": false,
            "makes_claim_a_fact": false
        }),
        if inserted {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}
async fn list_human_credence(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, claim)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let entries = human_credence::list_for_claim(&state.pool, scope, claim)
        .await
        .map_err(credence_api_error)?;
    Ok(no_store(
        json!({
            "claim_id": claim,
            "human_credence": entries,
            "confidence_establishes_truth": false
        }),
        StatusCode::OK,
    ))
}

// EPI-007: deterministic, read-only preview for hypothetical weighting settings.
// Inputs are NOT checked against the evidence database; no persisted judgment,
// source-validation or fact claim is created by this endpoint.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WeightPreviewRequest {
    /// Explicit trial override; omission picks the effective persisted policy.
    policy: Option<WeightPolicy>,
    situation_id: Option<Uuid>,
    human_declared_confidence_percent: Option<u8>,
    observations: Vec<WeightedObservation>,
}
async fn preview_epistemic_balance(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<WeightPreviewRequest>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    // A supplied Situation must be real and visible even for an explicit trial.
    let stored = if request.policy.is_none() || request.situation_id.is_some() {
        Some(
            epistemic_policy_store::effective(&state.pool, workspace, request.situation_id)
                .await
                .map_err(epistemic_policy_error)?,
        )
    } else {
        None
    };
    let (policy, policy_source) = if let Some(override_policy) = request.policy {
        (override_policy, "EXPLICIT_PREVIEW_OVERRIDE".to_string())
    } else {
        let stored = stored.ok_or(ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "epistemic policy unavailable",
        ))?;
        (stored.policy, stored.scope)
    };
    let report = epistemic_weights::evaluate(
        policy,
        request.human_declared_confidence_percent,
        &request.observations,
    )
    .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid preview weights"))?;
    Ok(no_store(
        json!({
            "report": report,
            "policy_used": policy,
            "policy_source": policy_source,
            "mode": "UNVERIFIED_PREVIEW",
            "inputs_checked_against_database": false,
            "changes_any_persisted_state": false,
            "authorizes_real_world_action": false
        }),
        StatusCode::OK,
    ))
}

// EPI-008: a narrow human-configurable policy API.
// All actor identity and workspace permissions come from the bearer token.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyQuery {
    situation_id: Option<Uuid>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewEpistemicPolicyRequest {
    situation_id: Option<Uuid>,
    policy: WeightPolicy,
    rationale: String,
}
fn epistemic_policy_error(error: PolicyStoreError) -> ApiError {
    match error {
        PolicyStoreError::Invalid => ApiError(StatusCode::BAD_REQUEST, "invalid epistemic policy"),
        PolicyStoreError::Conflict => {
            ApiError(StatusCode::CONFLICT, "epistemic policy ID conflict")
        }
        PolicyStoreError::Invisible => ApiError(StatusCode::NOT_FOUND, "situation unavailable"),
        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "epistemic policy unavailable",
        ),
    }
}
async fn record_epistemic_policy(
    State(state): State<AppState>,
    Path((workspace, policy_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<NewEpistemicPolicyRequest>,
) -> Result<Response, ApiError> {
    let actor = guard(&state, &headers, workspace, Capability::Write).await?;
    let policy = NewPolicy {
        policy_id,
        workspace_id: workspace,
        situation_id: body.situation_id,
        policy: body.policy,
        rationale: body.rationale,
        recorded_by: actor,
    };
    let inserted = epistemic_policy_store::record(&state.pool, &policy)
        .await
        .map_err(epistemic_policy_error)?;
    Ok(no_store(
        json!({
            "policy_id":policy_id,"situation_id":policy.situation_id,"policy":policy.policy,
            "rationale":policy.rationale,"recorded_by":actor,"replayed":!inserted,
            "is_probability_model":false,"retroactively_changes_frozen_analysis":false
        }),
        if inserted {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
    ))
}
async fn get_effective_epistemic_policy(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    Query(query): Query<PolicyQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = epistemic_policy_store::effective(&state.pool, workspace, query.situation_id)
        .await
        .map_err(epistemic_policy_error)?;
    Ok(no_store(json!({"effective_policy":view}), StatusCode::OK))
}

// EPI-010: one bounded what-if comparison; still not a full reasoning replay.
// No evidence IDs are verified here, and no historical artifacts are mutated.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EpistemicComparisonRequest {
    situation_id: Option<Uuid>,
    baseline_policy: Option<WeightPolicy>,
    trial_policy: WeightPolicy,
    human_declared_confidence_percent: Option<u8>,
    observations: Vec<WeightedObservation>,
}
async fn compare_epistemic_policies(
    State(state): State<AppState>,
    Path(workspace): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<EpistemicComparisonRequest>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let inherited = if request.baseline_policy.is_none() || request.situation_id.is_some() {
        Some(
            epistemic_policy_store::effective(&state.pool, workspace, request.situation_id)
                .await
                .map_err(epistemic_policy_error)?,
        )
    } else {
        None
    };
    let (baseline_policy, baseline_source) = if let Some(baseline) = request.baseline_policy {
        (baseline, "EXPLICIT_BASELINE".to_string())
    } else {
        let inherited = inherited.ok_or(ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "epistemic policy unavailable",
        ))?;
        (inherited.policy, inherited.scope)
    };
    let baseline = epistemic_weights::evaluate(
        baseline_policy,
        request.human_declared_confidence_percent,
        &request.observations,
    )
    .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid baseline weights"))?;
    let trial = epistemic_weights::evaluate(
        request.trial_policy,
        request.human_declared_confidence_percent,
        &request.observations,
    )
    .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid trial weights"))?;
    Ok(no_store(
        json!({
            "mode": "HEURISTIC_ONLY_COMPARISON",
            "baseline_policy_source": baseline_source,
            "baseline_policy": baseline_policy,
            "trial_policy": request.trial_policy,
            "baseline": baseline,
            "trial": trial,
            "net_points_delta": trial.net_points - baseline.net_points,
            "support_points_delta": trial.support_points - baseline.support_points,
            "counter_points_delta": trial.counter_points - baseline.counter_points,
            "is_full_reasoning_replay": false,
            "inputs_checked_against_database": false,
            "changes_any_persisted_state": false,
            "proves_claim_truth": false,
            "authorizes_real_world_action": false
        }),
        StatusCode::OK,
    ))
}

// EPI-013: source-checked human-declared weights on an existing analysis claim.
// Never infer stance or provenance from the request body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroundedClaimWeightRequest {
    policy: Option<WeightPolicy>,
    human_declared_confidence_percent: Option<u8>,
    evidence: Vec<DeclaredEvidenceStrength>,
}
fn grounded_weight_error(error: GroundedWeightError) -> ApiError {
    match error {
        GroundedWeightError::Invalid | GroundedWeightError::Weight(_) => {
            ApiError(StatusCode::BAD_REQUEST, "invalid claim evidence weights")
        }
        GroundedWeightError::MissingClaim => ApiError(StatusCode::NOT_FOUND, "claim unavailable"),
        GroundedWeightError::UnlinkedEvidence => ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "evidence not linked to this claim",
        ),
        GroundedWeightError::AmbiguousLink => {
            ApiError(StatusCode::CONFLICT, "conflicting claim-to-evidence use")
        }
        GroundedWeightError::Lineage(
            crate::grounded_lineage_store::StoredLineageError::Cluster(
                crate::provenance_clusters::ClusterError::Cycle,
            ),
        ) => ApiError(StatusCode::CONFLICT, "cyclic recorded provenance"),
        GroundedWeightError::Lineage(
            crate::grounded_lineage_store::StoredLineageError::Cluster(
                crate::provenance_clusters::ClusterError::Withdrawn,
            ),
        ) => ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "withdrawn recorded provenance",
        ),
        GroundedWeightError::Lineage(
            crate::grounded_lineage_store::StoredLineageError::Cluster(
                crate::provenance_clusters::ClusterError::Missing,
            ),
        ) => ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "missing recorded ancestor",
        ),
        GroundedWeightError::Lineage(
            crate::grounded_lineage_store::StoredLineageError::Invalid,
        )
        | GroundedWeightError::Lineage(
            crate::grounded_lineage_store::StoredLineageError::Cluster(
                crate::provenance_clusters::ClusterError::Invalid,
            ),
        ) => ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "recorded provenance exceeds validation limits",
        ),

        _ => ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "grounded weighting unavailable",
        ),
    }
}
async fn evaluate_grounded_claim_weights(
    State(state): State<AppState>,
    Path((workspace, situation, analysis, claim)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<GroundedClaimWeightRequest>,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let (policy, policy_source) = if let Some(policy) = request.policy {
        (policy, "EXPLICIT_TRIAL".to_owned())
    } else {
        let selected = epistemic_policy_store::effective(&state.pool, workspace, Some(situation))
            .await
            .map_err(epistemic_policy_error)?;
        (selected.policy, selected.scope)
    };
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let result = grounded_claim_weights::evaluate_claim(
        &state.pool,
        scope,
        claim,
        policy,
        request.human_declared_confidence_percent,
        &request.evidence,
    )
    .await
    .map_err(grounded_weight_error)?;
    Ok(no_store(
        json!({
            "mode": "GROUNDED_CLAIM_HEURISTIC",
            "policy_source": policy_source,
            "policy_used": policy,
            "assessment": result,
            "is_calibrated_probability": false,
            "changes_any_persisted_state": false,
            "needs_human_interpretation": true
        }),
        StatusCode::OK,
    ))
}

async fn get_presentation_package(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let package = presentation_package::build(&state.pool, workspace, situation, analysis)
        .await
        .map_err(|err| match err {
            PresentationError::Manifest(crate::analysis_manifest::ManifestError::Invisible) => {
                ApiError(StatusCode::NOT_FOUND, "published analysis unavailable")
            }
            PresentationError::TooLarge => ApiError(
                StatusCode::PAYLOAD_TOO_LARGE,
                "presentation package too large",
            ),
            _ => ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "presentation package unavailable",
            ),
        })?;
    Ok(no_store(json!(package), StatusCode::OK))
}

async fn get_adversarial_dossier(
    State(state): State<AppState>,
    Path((workspace, situation, analysis)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let scope = crate::analysis_structure::AnalysisScope {
        workspace,
        situation,
        analysis,
    };
    let dossier = adversarial_dossier::build(&state.pool, scope)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "adversarial dossier unavailable",
            )
        })?;
    let dossier_sha256 = adversarial_dossier::sha256(&dossier).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "adversarial dossier unavailable",
        )
    })?;
    Ok(no_store(
        json!({
            "dossier": dossier,
            "dossier_sha256": dossier_sha256,
            "dossier_is_verdict": false,
            "dossier_grants_authority": false,
            "dossier_executes_actions": false
        }),
        StatusCode::OK,
    ))
}

async fn get_bff_operation_budget(
    State(state): State<AppState>,
    Path((workspace, situation, operation)): Path<(Uuid, Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    guard(&state, &headers, workspace, Capability::Read).await?;
    let view = operation_budget::view(
        &state.pool,
        OperationScope {
            workspace,
            situation,
            operation,
        },
    )
    .await
    .map_err(|err| match err {
        BudgetError::Missing => ApiError(StatusCode::NOT_FOUND, "operation unavailable"),
        BudgetError::Invalid => {
            ApiError(StatusCode::UNPROCESSABLE_ENTITY, "invalid operation budget")
        }
        _ => ApiError(StatusCode::INTERNAL_SERVER_ERROR, "budget unavailable"),
    })?;
    Ok(no_store(
        json!({"operation_id":operation,"budget":view}),
        StatusCode::OK,
    ))
}
