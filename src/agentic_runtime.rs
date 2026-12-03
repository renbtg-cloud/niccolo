//! v0.291-v0.300: bounded execution loop over the durable agentic DAG.
//! The runtime may execute reasoning steps, but human-required steps always hand control back.
use crate::bff_operations::OperationScope;
use crate::{
    adversarial_challenge, agentic_controller, agentic_policy, agentic_response, analysis_coverage,
    analysis_quality, bff_operations, model_adapter, model_artifacts, observation_query_ledger,
    observation_retrieval, operation_budget, reasoning_handoff, reasoning_packet,
    reasoning_proposals, reasoning_updates,
};
use model_adapter::{InvocationPolicy, InvocationScope, ModelRequest, ReasoningModel};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("controller unavailable: {0}")]
    Controller(#[from] agentic_controller::ControllerError),
    #[error("operation unavailable: {0}")]
    Operation(#[from] bff_operations::BffOperationError),
    #[error("model unavailable: {0}")]
    Model(#[from] model_adapter::ModelError),
    #[error("policy unavailable: {0}")]
    Policy(#[from] agentic_policy::PolicyError),
    #[error("reasoning packet unavailable: {0}")]
    Packet(#[from] reasoning_packet::PacketError),
    #[error("model artifact invalid: {0}")]
    Artifact(#[from] model_artifacts::ArtifactError),
    #[error("reasoning update invalid: {0}")]
    Update(#[from] reasoning_updates::UpdateError),
    #[error("reasoning proposal invalid: {0}")]
    Proposal(#[from] reasoning_proposals::ProposalError),
    #[error("analysis quality unavailable: {0}")]
    Quality(#[from] analysis_quality::QualityError),
    #[error("adversarial challenge invalid: {0}")]
    Challenge(#[from] adversarial_challenge::ChallengeError),
    #[error("operation budget unavailable: {0}")]
    Budget(#[from] operation_budget::BudgetError),
    #[error("analysis coverage unavailable: {0}")]
    Coverage(#[from] analysis_coverage::AnalysisCoverageError),
    #[error("reasoning handoff unavailable: {0}")]
    Handoff(#[from] reasoning_handoff::HandoffError),
    #[error("observation search unavailable: {0}")]
    ObservationSearch(#[from] observation_retrieval::ObservationSearchError),
    #[error("observation query audit unavailable: {0}")]
    ObservationLedger(#[from] observation_query_ledger::QueryLedgerError),
    #[error("agentic operation closed while the model was running")]
    OperationClosed,
    #[error("agentic operation requires an analysis")]
    MissingAnalysis,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOutcome {
    pub state: String,
    pub completed_steps: usize,
    pub waiting_for_human: bool,
    pub terminal: bool,
}

pub async fn ensure_default_plan(
    pool: &PgPool,
    scope: OperationScope,
    actor: Uuid,
) -> Result<agentic_controller::ControllerView, RuntimeError> {
    let (view, _) = ensure_default_plan_with_status(pool, scope, actor).await?;
    Ok(view)
}

pub(crate) async fn ensure_default_plan_with_status(
    pool: &PgPool,
    scope: OperationScope,
    actor: Uuid,
) -> Result<(agentic_controller::ControllerView, bool), RuntimeError> {
    match agentic_controller::view(pool, scope).await {
        Ok(view) => Ok((view, false)),
        Err(agentic_controller::ControllerError::Invisible) => {
            let op = bff_operations::get(pool, scope).await?;
            let analysis = op.target_analysis_id.ok_or(RuntimeError::MissingAnalysis)?;
            let input = bff_operations::input(pool, scope).await?;
            let intent = agentic_policy::intent_from_operation_input(&input);
            let steps = agentic_policy::plan_for_intent(
                pool,
                scope.workspace,
                scope.situation,
                analysis,
                intent,
            )
            .await?;
            Ok(agentic_controller::ensure_plan(pool, scope, actor, &steps).await?)
        }
        Err(e) => Err(e.into()),
    }
}

async fn execute_step<M: ReasoningModel + ?Sized>(
    pool: &PgPool,
    scope: OperationScope,
    actor: Uuid,
    model: &M,
    step: &agentic_controller::StepView,
    plan_revision: i64,
) -> Result<(), RuntimeError> {
    // Once STARTED is persisted, every error path must leave a terminal step.
    // Model/artifact failures are handled here alongside pre-invocation errors.
    agentic_controller::start_step_at_revision(pool, scope, step.step_id, actor, plan_revision)
        .await?;
    let result: Result<(), RuntimeError> = async {
        if step.requires_human || step.kind == "REQUEST_HUMAN_DECISION" {
            agentic_controller::finish_step(
                pool,
                scope,
                step.step_id,
                actor,
                "WAITING_FOR_HUMAN",
                "explicit human decision required",
            )
            .await?;
            return Ok(());
        }
        let op = bff_operations::get(pool, scope).await?;
        let analysis = op.target_analysis_id.ok_or(RuntimeError::MissingAnalysis)?;
        let analysis_scope = crate::analysis_structure::AnalysisScope {
            workspace: scope.workspace,
            situation: scope.situation,
            analysis,
        };
        if step.kind == "CHECK_STOP_CONDITIONS" {
            let signals =
                agentic_policy::signals(pool, scope.workspace, scope.situation, analysis).await?;
            agentic_controller::finish_step(
                pool,
                scope,
                step.step_id,
                actor,
                "SUCCEEDED",
                &format!(
                    "deterministic stop-condition check: {} triggered",
                    signals.triggered_stop_conditions
                ),
            )
            .await?;
            return Ok(());
        }
        if step.kind == "PREPARE_HANDOFF" {
            let handoff = reasoning_handoff::bundle(pool, analysis_scope).await?;
            let handoff_sha = reasoning_handoff::sha256(&handoff)?;
            agentic_controller::finish_step(
                pool,
                scope,
                step.step_id,
                actor,
                "SUCCEEDED",
                &format!("deterministic handoff prepared: {handoff_sha}"),
            )
            .await?;
            return Ok(());
        }
        let mut packet = reasoning_packet::build(pool, analysis_scope).await?;
        if step.kind == "SYNTHESIZE" || agentic_response::is_update(&step.kind) {
            reasoning_packet::attach_citation_context(&mut packet.frozen_input)?;
        }
        let packet_sha = reasoning_packet::sha256(&packet)?;
        let packet_evidence_ids = packet
            .frozen_input
            .source_fragments
            .iter()
            .map(|fragment| fragment.evidence_id)
            .collect::<Vec<_>>();
        let representation_refs = if step.kind == "SYNTHESIZE" {
            agentic_response::representation_refs(&packet.frozen_input)
        } else {
            Default::default()
        };
        let mut input = json!({"operation_id":scope.operation,"analysis_id":analysis,"label":step.label,"plan_revision":plan_revision,"reasoning_packet_sha256":packet_sha,"reasoning_packet":packet});
        if !representation_refs.is_empty() {
            input["representation_refs"] = json!(representation_refs);
        }
        let request = ModelRequest {
            purpose: step.kind.clone(),
            input,
            output_contract: agentic_response::contract(&step.kind, &packet.frozen_input),
        };
        let budget = operation_budget::require_available(pool, scope).await?;
        let mut policy = InvocationPolicy {
            timeout_ms: model.invocation_timeout_ms(),
            max_total_tokens: Some(budget.remaining_total_tokens),
            ..InvocationPolicy::default()
        };
        if let Some(remaining_ms) = budget.remaining_deadline_ms {
            policy.timeout_ms = policy.timeout_ms.min(remaining_ms as u64);
        }
        let invocation = model_adapter::invoke_recorded_with_policy(
            pool,
            InvocationScope {
                operation: scope,
                plan_revision,
                step_id: step.step_id,
            },
            actor,
            model,
            &request,
            policy,
        )
        .await;
        if bff_operations::get(pool, scope).await?.terminal {
            return Err(RuntimeError::OperationClosed);
        }
        match invocation {
            Ok(v) => {
                // Transport success does not establish that the provider returned
                // a valid Niccolò artifact. Keep failed post-processing from
                // stranding a durable step in STARTED indefinitely.
                let applied: Result<(), RuntimeError> = async {
                    let response = v
                        .response
                        .as_ref()
                        .expect("successful invocation has response");
                    let mut response =
                        agentic_response::resolve_local_ids(&step.kind, response, v.invocation_id);
                    if step.kind == "INSPECT_SOURCES" {
                        analysis_coverage::record_many(
                            pool,
                            scope.workspace,
                            actor,
                            scope.situation,
                            analysis,
                            &packet_evidence_ids,
                        )
                        .await?;
                    }
                    if step.kind == "SYNTHESIZE" {
                        agentic_response::resolve_representation_refs(&mut response, &representation_refs);
                        let mut artifact = model_artifacts::parse(&response)?
                            .ok_or(model_artifacts::ArtifactError::Invalid)?;
                        model_artifacts::validate_restricted_mvp_authorship(&artifact)?;
                        model_artifacts::validate_presented_references(&artifact, &packet.frozen_input)?;
                        for gap in &mut artifact.evidence_gaps {
                            if let Some(target) = gap.source_target {
                                gap.source_target = Some(target.resolve(&packet.frozen_input)
                                    .ok_or(model_artifacts::ArtifactError::Invalid)?);
                            }
                        }
                        artifact.evidence_gaps.sort_by_key(|gap| gap.claim_id.is_none());
                        crate::human_agency::retain_novel_gaps(
                            &mut artifact.evidence_gaps, &packet.evidence_gaps,
                            |gap| (gap.gap_id, &gap.description, gap.requested_source_kind.as_deref(), gap.source_target),
                        );
                        model_artifacts::apply(
                            pool,
                            crate::analysis_structure::AnalysisScope {
                                workspace: scope.workspace,
                                situation: scope.situation,
                                analysis,
                            },
                            actor,
                            &artifact,
                        )
                        .await?;
                    } else if agentic_response::is_update(&step.kind) {
                        let mut update = reasoning_updates::parse(&response)?
                            .ok_or(reasoning_updates::UpdateError::Invalid)?;
                        reasoning_updates::validate_restricted_mvp_authorship(&update)?;
                        if step.kind != "CHECK_ALTERNATIVES" && !update.source_queries.is_empty() {
                            return Err(reasoning_updates::UpdateError::Invalid.into());
                        }
                        for gap in &mut update.evidence_gaps {
                            if let Some(target) = gap.source_target {
                                gap.source_target = Some(target.resolve(&packet.frozen_input)
                                    .ok_or(reasoning_updates::UpdateError::Invalid)?);
                            }
                        }
                        crate::human_agency::retain_novel_gaps(
                            &mut update.evidence_gaps, &packet.evidence_gaps,
                            |gap| (gap.gap_id, &gap.description, gap.requested_source_kind.as_deref(), gap.source_target),
                        );
                        reasoning_proposals::stage(
                            pool,
                            analysis_scope,
                            actor,
                            step.step_id,
                            &step.kind,
                            &update,
                        )
                        .await?;
                        reasoning_updates::apply(pool, analysis_scope, actor, &update).await?;
                        reasoning_proposals::mark_all_promoted(
                            pool,
                            analysis_scope,
                            actor,
                            step.step_id,
                        )
                        .await?;
                        if step.kind == "CHECK_ALTERNATIVES" {
                            // Model intents stay bounded by this operation's
                            // frozen analysis and the workspace's RLS boundary.
                            for query in &update.source_queries {
                                let found =
                                    observation_retrieval::search(pool, analysis_scope, &query.query, 5)
                                        .await?;
                                observation_query_ledger::record_hits(
                                    pool,
                                    analysis_scope,
                                    query.query_id,
                                    actor,
                                    &found.results,
                                )
                                .await?;
                            }
                        }
                    } else if step.kind == "CHALLENGE_SYNTHESIS" {
                        let artifact = adversarial_challenge::parse(&response)?
                            .ok_or(adversarial_challenge::ChallengeError::Invalid)?;
                        adversarial_challenge::apply(
                            pool,
                            crate::analysis_structure::AnalysisScope {
                                workspace: scope.workspace,
                                situation: scope.situation,
                                analysis,
                            },
                            actor,
                            &artifact,
                        )
                        .await?;
                    }
                    Ok(())
                }
                .await;
                match applied {
                    Ok(()) => {
                        agentic_controller::finish_step(
                            pool,
                            scope,
                            step.step_id,
                            actor,
                            "SUCCEEDED",
                            &format!("model invocation {} succeeded", v.invocation_id),
                        )
                        .await?;
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            Err(e) => Err(e.into()),
        }
    }
    .await;
    if let Err(error) = &result
        && !matches!(
            error,
            RuntimeError::OperationClosed
                | RuntimeError::Model(model_adapter::ModelError::InvocationNoLongerActive)
        )
    {
        let reason = match error {
            RuntimeError::Budget(operation_budget::BudgetError::Invalid) => {
                "operation model budget is invalid"
            }
            RuntimeError::Budget(operation_budget::BudgetError::Deadline)
            | RuntimeError::Model(model_adapter::ModelError::Deadline) => {
                "operation deadline elapsed before model invocation"
            }
            RuntimeError::Budget(operation_budget::BudgetError::Invocations) => {
                "operation model invocation allowance exhausted"
            }
            RuntimeError::Budget(operation_budget::BudgetError::Tokens) => {
                "operation model token allowance exhausted"
            }
            RuntimeError::Model(model_adapter::ModelError::Budget) => {
                "model reported usage above the remaining operation token allowance"
            }
            RuntimeError::Model(model_adapter::ModelError::Timeout) => "model invocation timed out",
            RuntimeError::Model(_) => "model invocation failed",
            RuntimeError::Artifact(model_artifacts::ArtifactError::WorkbenchSupportUnavailable) => {
                "synthesis cited a route outside the frozen usable Workbench support"
            }
            RuntimeError::Artifact(_) | RuntimeError::Update(_) | RuntimeError::Challenge(_) => {
                "model artifact failed validation or application"
            }
            _ => "agentic step could not complete",
        };
        // A SQL failure may prevent this update too, but never suppress the
        // original error. The enclosing BFF independently fails its operation.
        let _ = agentic_controller::finish_step(pool, scope, step.step_id, actor, "FAILED", reason)
            .await;
    }
    result
}

fn terminal_outcome(op: bff_operations::OperationView, completed_steps: usize) -> RunOutcome {
    RunOutcome {
        state: op.state,
        completed_steps,
        waiting_for_human: false,
        terminal: true,
    }
}

pub async fn run_until_boundary<M: ReasoningModel + ?Sized>(
    pool: &PgPool,
    scope: OperationScope,
    actor: Uuid,
    model: &M,
) -> Result<RunOutcome, RuntimeError> {
    let mut op = bff_operations::get(pool, scope).await?;
    if op.terminal {
        return Ok(terminal_outcome(op, 0));
    }
    ensure_default_plan(pool, scope, actor).await?;
    let _ = agentic_controller::recover_stale_started(pool, scope, actor, 120).await?;
    const MAX_PLAN_RESELECTIONS: usize = 8;
    let mut completed = 0usize;
    let mut reselections = 0;
    loop {
        op = bff_operations::get(pool, scope).await?;
        if op.terminal {
            return Ok(terminal_outcome(op, completed));
        }
        let view = agentic_controller::view(pool, scope).await?;
        if view.waiting_for_human {
            return Ok(RunOutcome {
                state: "WAITING_FOR_HUMAN".into(),
                completed_steps: completed,
                waiting_for_human: true,
                terminal: false,
            });
        }
        if view.complete {
            let analysis = op.target_analysis_id.ok_or(RuntimeError::MissingAnalysis)?;
            let quality = analysis_quality::report(
                pool,
                crate::analysis_structure::AnalysisScope {
                    workspace: scope.workspace,
                    situation: scope.situation,
                    analysis,
                },
            )
            .await?;
            let already_had_human_review = view
                .steps
                .iter()
                .any(|s| s.kind == "REQUEST_HUMAN_DECISION");
            if quality.human_attention_recommended && !already_had_human_review {
                let reason = format!(
                    "{} open evidence gap(s), {} clarification(s), {} material adversarial challenge(s)",
                    quality.open_evidence_gap_count,
                    quality.clarification_count,
                    quality.open_material_challenge_count
                );
                let followup = agentic_policy::human_attention_plan(&reason)?;
                agentic_controller::append_followup_plan(
                    pool,
                    scope,
                    actor,
                    &followup,
                    view.plan_revision,
                )
                .await?;
                continue;
            }
            let handoff = reasoning_handoff::bundle(
                pool,
                crate::analysis_structure::AnalysisScope {
                    workspace: scope.workspace,
                    situation: scope.situation,
                    analysis,
                },
            )
            .await?;
            let handoff_sha256 = reasoning_handoff::sha256(&handoff)?;
            let result = json!({"agentic":true,"plan_revision":view.plan_revision,"plan_sha256":view.plan_sha256,"budget_used":view.budget_used,"steps":view.steps.len(),"quality":quality,"explicit_human_review_occurred":already_had_human_review,"handoff":handoff,"handoff_sha256":handoff_sha256});
            if op.state == "RUNNING"
                && !agentic_controller::complete_plan(
                    pool,
                    scope,
                    actor,
                    view.plan_revision,
                    &result,
                )
                .await?
            {
                continue;
            }
            let final_view = bff_operations::get(pool, scope).await?;
            return Ok(RunOutcome {
                state: final_view.state,
                completed_steps: completed,
                waiting_for_human: false,
                terminal: final_view.terminal,
            });
        }
        if view.blocked {
            return Ok(RunOutcome {
                state: "BLOCKED".into(),
                completed_steps: completed,
                waiting_for_human: false,
                terminal: false,
            });
        }
        let Some(id) = view.ready_step_ids.first().copied() else {
            return Ok(RunOutcome {
                state: "IDLE".into(),
                completed_steps: completed,
                waiting_for_human: false,
                terminal: false,
            });
        };
        let step = view
            .steps
            .iter()
            .find(|s| s.step_id == id)
            .expect("ready step exists")
            .clone();
        match execute_step(pool, scope, actor, model, &step, view.plan_revision).await {
            Err(RuntimeError::OperationClosed) => continue,
            Err(RuntimeError::Controller(agentic_controller::ControllerError::PlanChanged))
                if reselections < MAX_PLAN_RESELECTIONS =>
            {
                reselections += 1;
            }
            result => {
                result?;
                completed += 1;
                reselections = 0;
            }
        }
    }
}
