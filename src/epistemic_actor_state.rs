//! Attributed, independent epistemic-state descriptions. Nothing implies another state.
use super::{
    WorkbenchError, assessment::evidence_visible, object_available_in_situation, scoped, valid_text,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StateDimension {
    Exposure,
    Access,
    Perception,
    Attention,
    Examination,
    Comprehension,
    Recall,
    Suspicion,
    Inclination,
    Doubt,
    Belief,
    SuspendedJudgment,
    ClaimedKnowledge,
    PerceivedKnowledge,
    EvidenceSupportedKnowledge,
    Interest,
    Curiosity,
    Indifference,
    Aversion,
    LimitedInquiry,
    DeniabilityPreservation,
    DelegatedKnowing,
    DocumentationAvoidance,
    TrustCompetence,
    TrustConfidentiality,
    TrustTruthfulness,
    Loyalty,
    EgoProtection,
    IdentityProtection,
    AutonomyDecide,
    AutonomyRefuse,
    AutonomyDisagree,
    AutonomyExit,
    AutonomySeekReview,
    AutonomyAcquireInformation,
    AutonomyReviseCommitments,
    Incentive,
    Pressure,
    CommunicatedThreat,
    AdverseCondition,
    Coercion,
    Constraint,
    Dependency,
    Leverage,
    ThreatCapability,
    ThreatIntent,
    ThreatPerceivedCredibility,
    ThreatOutcome,
    Vulnerability,
    VulnerabilityActual,
    VulnerabilityPotential,
    VulnerabilityPerceived,
    VulnerabilityMisattributed,
    CoercionSusceptibility,
    Compliance,
    Consent,
    Submission,
    InfluenceCapacity,
    InfluenceAct,
    InfluenceIntendedEffect,
    InfluenceActualEffect,
    InfluencePerceivedSuccess,
    EpistemicPower,
    FormalAuthority,
    AsymmetryInformation,
    AsymmetryAccess,
    AsymmetryUnderstanding,
    AsymmetryMetaKnowledge,
    AsymmetryInfluence,
    NarrativeFalseStatement,
    NarrativeSelection,
    NarrativeOmission,
    NarrativeFraming,
    NarrativeOrdering,
    NarrativeTiming,
    NarrativeAggregation,
    NarrativeDecontextualization,
    DeceptionIntention,
    DeceptionAttempt,
    DeceptionIntendedTarget,
    DeceptionIntendedEffect,
    DeceptionActualEffect,
    DeceptionPerceivedSuccess,
    SelfDeception,
    Rationalization,
    SelectiveAttention,
    MotivatedInterpretation,
    ConflictingEvidenceAvoidance,
    ModeledSecrecyExistence,
    ModeledSecrecyContent,
    ModeledSecrecySourceIdentity,
    ModeledSecrecyOrigin,
    ModeledSecrecyRationale,
    ModeledSecrecyConclusions,
    ModeledSecrecyPartialContent,
    ResponseObservedAbsence,
    ResponseActualNonresponse,
    ResponseExpectation,
    ResponseOpportunity,
    ResponseDeliberateNonresponse,
    ResponseInterpretedAssent,
}
impl StateDimension {
    pub fn is_response_silence_facet(self) -> bool {
        matches!(
            self,
            Self::ResponseObservedAbsence
                | Self::ResponseActualNonresponse
                | Self::ResponseExpectation
                | Self::ResponseOpportunity
                | Self::ResponseDeliberateNonresponse
                | Self::ResponseInterpretedAssent
        )
    }
    pub fn is_modeled_secrecy_facet(self) -> bool {
        matches!(
            self,
            Self::ModeledSecrecyExistence
                | Self::ModeledSecrecyContent
                | Self::ModeledSecrecySourceIdentity
                | Self::ModeledSecrecyOrigin
                | Self::ModeledSecrecyRationale
                | Self::ModeledSecrecyConclusions
                | Self::ModeledSecrecyPartialContent
        )
    }
    pub fn is_self_deception_facet(self) -> bool {
        matches!(
            self,
            Self::SelfDeception
                | Self::Rationalization
                | Self::SelectiveAttention
                | Self::MotivatedInterpretation
                | Self::ConflictingEvidenceAvoidance
        )
    }
    pub fn is_deception_facet(self) -> bool {
        matches!(
            self,
            Self::DeceptionIntention
                | Self::DeceptionAttempt
                | Self::DeceptionIntendedTarget
                | Self::DeceptionIntendedEffect
                | Self::DeceptionActualEffect
                | Self::DeceptionPerceivedSuccess
        )
    }
    pub fn requires_deception_audience(self) -> bool {
        matches!(
            self,
            Self::DeceptionIntendedTarget
                | Self::DeceptionIntendedEffect
                | Self::DeceptionActualEffect
        )
    }
    pub fn is_narrative_means(self) -> bool {
        matches!(
            self,
            Self::NarrativeFalseStatement
                | Self::NarrativeSelection
                | Self::NarrativeOmission
                | Self::NarrativeFraming
                | Self::NarrativeOrdering
                | Self::NarrativeTiming
                | Self::NarrativeAggregation
                | Self::NarrativeDecontextualization
        )
    }
    pub fn is_epistemic_asymmetry(self) -> bool {
        matches!(
            self,
            Self::AsymmetryInformation
                | Self::AsymmetryAccess
                | Self::AsymmetryUnderstanding
                | Self::AsymmetryMetaKnowledge
                | Self::AsymmetryInfluence
        )
    }
    pub fn is_epistemic_power(self) -> bool {
        matches!(self, Self::EpistemicPower | Self::FormalAuthority)
            || self.is_epistemic_asymmetry()
    }
    pub fn is_epistemic_influence(self) -> bool {
        matches!(
            self,
            Self::InfluenceCapacity
                | Self::InfluenceAct
                | Self::InfluenceIntendedEffect
                | Self::InfluenceActualEffect
                | Self::InfluencePerceivedSuccess
        )
    }
    pub fn requires_influence_counterparty(self) -> bool {
        matches!(
            self,
            Self::InfluenceCapacity | Self::InfluenceAct | Self::InfluenceIntendedEffect
        )
    }
    pub fn is_contextual_pressure(self) -> bool {
        matches!(
            self,
            Self::Incentive
                | Self::Pressure
                | Self::CommunicatedThreat
                | Self::AdverseCondition
                | Self::Coercion
                | Self::Constraint
                | Self::Dependency
                | Self::Leverage
                | Self::ThreatCapability
                | Self::ThreatIntent
                | Self::ThreatPerceivedCredibility
                | Self::ThreatOutcome
                | Self::Vulnerability
                | Self::VulnerabilityActual
                | Self::VulnerabilityPotential
                | Self::VulnerabilityPerceived
                | Self::VulnerabilityMisattributed
                | Self::CoercionSusceptibility
                | Self::Compliance
                | Self::Consent
                | Self::Submission
        )
    }
    pub fn requires_threat_counterparty(self) -> bool {
        matches!(self, Self::ThreatCapability | Self::ThreatIntent)
    }
    pub fn is_contextual_autonomy(self) -> bool {
        matches!(
            self,
            Self::AutonomyDecide
                | Self::AutonomyRefuse
                | Self::AutonomyDisagree
                | Self::AutonomyExit
                | Self::AutonomySeekReview
                | Self::AutonomyAcquireInformation
                | Self::AutonomyReviseCommitments
        )
    }
    pub fn is_protective_motive(self) -> bool {
        matches!(self, Self::EgoProtection | Self::IdentityProtection)
    }
    pub fn is_trust(self) -> bool {
        matches!(
            self,
            Self::TrustCompetence | Self::TrustConfidentiality | Self::TrustTruthfulness
        )
    }
    pub fn is_orientation(self) -> bool {
        matches!(
            self,
            Self::Interest
                | Self::Curiosity
                | Self::Indifference
                | Self::Aversion
                | Self::LimitedInquiry
                | Self::DeniabilityPreservation
                | Self::DelegatedKnowing
                | Self::DocumentationAvoidance
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrientationScope {
    ImmediateReaction,
    PersistentDisposition,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StateJudgment {
    Indicated,
    NotIndicated,
    Unknown,
    Contested,
    DistrustIndicated,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InfluenceTarget {
    Belief,
    Attention,
    Interest,
    Curiosity,
    Trust,
    Acceptance,
    Interpretation,
    InvestigationPriority,
    WillingnessToExamine,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateInput {
    pub subject_actor_id: Uuid,
    pub target_object_id: Option<Uuid>,
    pub target_state_event_id: Option<Uuid>,
    pub target_actor_id: Option<Uuid>,
    pub counterparty_actor_id: Option<Uuid>,
    pub influence_target: Option<InfluenceTarget>,
    pub dimension: StateDimension,
    pub judgment: StateJudgment,
    pub context: String,
    pub temporal_scope: String,
    pub orientation_scope: Option<OrientationScope>,
    pub orientation_goal: Option<String>,
    pub rationale: String,
    pub basis_evidence_id: Option<Uuid>,
    pub revises_event_id: Option<Uuid>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateEvent {
    pub event_id: Uuid,
    pub input: StateInput,
    pub recorded_by: Uuid,
    pub recorded_at: String,
    pub replayed: bool,
}
fn code<T: Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .expect("closed enum")
        .as_str()
        .expect("enum string")
        .to_owned()
}
fn parse<T: for<'de> Deserialize<'de>>(value: String) -> Result<T, WorkbenchError> {
    serde_json::from_value(serde_json::Value::String(value)).map_err(|_| WorkbenchError::Invalid)
}
async fn list(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    event: Option<Uuid>,
) -> Result<Vec<StateEvent>, WorkbenchError> {
    let rows=sqlx::query("SELECT event_id,subject_actor_id,target_object_id,target_state_event_id,target_actor_id,counterparty_actor_id,influence_target,dimension,judgment,context,temporal_scope,orientation_scope,orientation_goal,rationale,basis_evidence_id,revises_event_id,recorded_by_principal_id,created_at::text AS recorded_at FROM niccolo.actor_epistemic_state_events WHERE workspace_id=$1 AND situation_id=$2 AND ($3::uuid IS NULL OR event_id=$3) ORDER BY event_no").bind(workspace).bind(situation).bind(event).fetch_all(&mut **tx).await?;
    rows.into_iter()
        .map(|row| {
            Ok(StateEvent {
                event_id: row.try_get("event_id")?,
                input: StateInput {
                    subject_actor_id: row.try_get("subject_actor_id")?,
                    target_object_id: row.try_get("target_object_id")?,
                    target_state_event_id: row.try_get("target_state_event_id")?,
                    target_actor_id: row.try_get("target_actor_id")?,
                    counterparty_actor_id: row.try_get("counterparty_actor_id")?,
                    influence_target: row
                        .try_get::<Option<String>, _>("influence_target")?
                        .map(parse)
                        .transpose()?,
                    dimension: parse(row.try_get("dimension")?)?,
                    judgment: parse(row.try_get("judgment")?)?,
                    context: row.try_get("context")?,
                    temporal_scope: row.try_get("temporal_scope")?,
                    orientation_scope: row
                        .try_get::<Option<String>, _>("orientation_scope")?
                        .map(parse)
                        .transpose()?,
                    orientation_goal: row.try_get("orientation_goal")?,
                    rationale: row.try_get("rationale")?,
                    basis_evidence_id: row.try_get("basis_evidence_id")?,
                    revises_event_id: row.try_get("revises_event_id")?,
                },
                recorded_by: row.try_get("recorded_by_principal_id")?,
                recorded_at: row.try_get("recorded_at")?,
                replayed: false,
            })
        })
        .collect()
}
pub(super) async fn list_in_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
) -> Result<Vec<StateEvent>, WorkbenchError> {
    list(tx, workspace, situation, None).await
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    recorder: Uuid,
    event: Uuid,
    mut input: StateInput,
) -> Result<StateEvent, WorkbenchError> {
    if event.is_nil()
        || input.revises_event_id == Some(event)
        || [
            input.target_object_id,
            input.target_state_event_id,
            input.target_actor_id,
        ]
        .into_iter()
        .flatten()
        .count()
            != 1
        || input.target_state_event_id == Some(event)
        || (input.dimension.is_trust() && input.target_actor_id.is_none())
        || (input.dimension.is_protective_motive() && input.target_object_id.is_none())
        || (input.dimension.is_contextual_autonomy() && input.target_object_id.is_none())
        || (input.dimension.is_contextual_pressure() && input.target_object_id.is_none())
        || (input.dimension.is_epistemic_influence() && input.target_object_id.is_none())
        || (input.dimension.is_epistemic_power() && input.target_object_id.is_none())
        || (input.dimension.is_narrative_means() && input.target_object_id.is_none())
        || (input.dimension.is_deception_facet() && input.target_object_id.is_none())
        || ((input.dimension.is_self_deception_facet()
            || input.dimension.is_modeled_secrecy_facet())
            && input.target_object_id.is_none())
        || (input.dimension.is_response_silence_facet() && input.target_object_id.is_none())
        || (input.dimension == StateDimension::ResponseInterpretedAssent
            && input.counterparty_actor_id.is_none())
        || (input.dimension == StateDimension::ResponseObservedAbsence
            && matches!(
                input.judgment,
                StateJudgment::Indicated | StateJudgment::NotIndicated
            )
            && input.basis_evidence_id.is_none())
        || (input.dimension.requires_deception_audience() && input.counterparty_actor_id.is_none())
        || (input.dimension.is_epistemic_asymmetry() && input.counterparty_actor_id.is_none())
        || (input.dimension.is_epistemic_influence() != input.influence_target.is_some())
        || (input.dimension.requires_influence_counterparty()
            && input.counterparty_actor_id.is_none())
        || (input.dimension.requires_threat_counterparty() && input.counterparty_actor_id.is_none())
        || (input.counterparty_actor_id.is_some()
            && (!(input.dimension.is_contextual_pressure()
                || input.dimension.is_epistemic_influence()
                || input.dimension.is_epistemic_power()
                || input.dimension.is_narrative_means()
                || input.dimension.is_deception_facet()
                || input.dimension.is_response_silence_facet())
                || input.counterparty_actor_id == Some(input.subject_actor_id)))
        || (input.dimension == StateDimension::Loyalty && input.target_state_event_id.is_some())
        || (!input.dimension.is_trust()
            && input.dimension != StateDimension::Loyalty
            && input.target_actor_id.is_some())
        || (input.judgment == StateJudgment::DistrustIndicated && !input.dimension.is_trust())
        || !valid_text(&input.context, 2048)
        || !valid_text(&input.temporal_scope, 2048)
        || !valid_text(&input.rationale, 4096)
        || (input.dimension.is_orientation()
            && (input.orientation_scope.is_none()
                || !input
                    .orientation_goal
                    .as_deref()
                    .is_some_and(|goal| valid_text(goal, 2048))))
        || (!input.dimension.is_orientation()
            && (input.orientation_scope.is_some() || input.orientation_goal.is_some()))
        || (input.dimension == StateDimension::EvidenceSupportedKnowledge
            && input.judgment == StateJudgment::Indicated
            && input.basis_evidence_id.is_none())
    {
        return Err(WorkbenchError::Invalid);
    }
    input.context = input.context.trim().to_owned();
    input.temporal_scope = input.temporal_scope.trim().to_owned();
    input.rationale = input.rationale.trim().to_owned();
    input.orientation_goal = input.orientation_goal.map(|goal| goal.trim().to_owned());
    let mut tx = scoped(pool, workspace, false).await?;
    if let Some(mut prior) = list(&mut tx, workspace, situation, Some(event))
        .await?
        .pop()
    {
        if prior.recorded_by != recorder || prior.input != input {
            return Err(WorkbenchError::Conflict);
        }
        prior.replayed = true;
        tx.commit().await?;
        return Ok(prior);
    }
    let actor_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.actors WHERE workspace_id=$1 AND actor_id=$2)",
    )
    .bind(workspace)
    .bind(input.subject_actor_id)
    .fetch_one(&mut *tx)
    .await?;
    let target_visible = if let Some(object_id) = input.target_object_id {
        object_available_in_situation(&mut tx, workspace, situation, object_id)
            .await?
            .as_deref()
            .is_some_and(|t| {
                matches!(
                    t,
                    "PROPOSITION"
                        | "HYPOTHESIS"
                        | "ASSUMPTION"
                        | "QUESTION"
                        | "INFORMATION_GAP"
                        | "FINDING"
                )
            })
    } else if let Some(target_actor) = input.target_actor_id {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM niccolo.actors WHERE workspace_id=$1 AND actor_id=$2)",
        )
        .bind(workspace)
        .bind(target_actor)
        .fetch_one(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM niccolo.actor_epistemic_state_events WHERE workspace_id=$1 AND situation_id=$2 AND event_id=$3)").bind(workspace).bind(situation).bind(input.target_state_event_id).fetch_one(&mut *tx).await?
    };
    if !actor_exists || !target_visible {
        return Err(WorkbenchError::Invisible);
    }
    if let Some(counterparty) = input.counterparty_actor_id {
        let visible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM niccolo.actors WHERE workspace_id=$1 AND actor_id=$2)",
        )
        .bind(workspace)
        .bind(counterparty)
        .fetch_one(&mut *tx)
        .await?;
        if !visible {
            return Err(WorkbenchError::Invisible);
        }
    }
    if let Some(basis) = input.basis_evidence_id
        && !evidence_visible(&mut tx, workspace, situation, basis).await?
    {
        return Err(WorkbenchError::Invisible);
    }
    if let Some(prior_id) = input.revises_event_id {
        let prior = list(&mut tx, workspace, situation, Some(prior_id))
            .await?
            .pop()
            .ok_or(WorkbenchError::Invisible)?;
        if prior.recorded_by != recorder
            || prior.input.subject_actor_id != input.subject_actor_id
            || prior.input.target_object_id != input.target_object_id
            || prior.input.target_state_event_id != input.target_state_event_id
            || prior.input.target_actor_id != input.target_actor_id
            || prior.input.counterparty_actor_id != input.counterparty_actor_id
            || prior.input.influence_target != input.influence_target
            || prior.input.dimension != input.dimension
            || prior.input.context != input.context
            || prior.input.temporal_scope != input.temporal_scope
            || prior.input.orientation_scope != input.orientation_scope
            || prior.input.orientation_goal != input.orientation_goal
        {
            return Err(WorkbenchError::Invalid);
        }
    }
    let inserted=sqlx::query("INSERT INTO niccolo.actor_epistemic_state_events(workspace_id,situation_id,event_id,subject_actor_id,target_object_id,target_state_event_id,target_actor_id,dimension,judgment,context,temporal_scope,rationale,basis_evidence_id,revises_event_id,recorded_by_principal_id,orientation_scope,orientation_goal,counterparty_actor_id,influence_target) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19) ON CONFLICT DO NOTHING").bind(workspace).bind(situation).bind(event).bind(input.subject_actor_id).bind(input.target_object_id).bind(input.target_state_event_id).bind(input.target_actor_id).bind(code(input.dimension)).bind(code(input.judgment)).bind(&input.context).bind(&input.temporal_scope).bind(&input.rationale).bind(input.basis_evidence_id).bind(input.revises_event_id).bind(recorder).bind(input.orientation_scope.map(code)).bind(&input.orientation_goal).bind(input.counterparty_actor_id).bind(input.influence_target.map(code)).execute(&mut *tx).await?.rows_affected()==1;
    let mut result = list(&mut tx, workspace, situation, Some(event))
        .await?
        .pop()
        .ok_or(WorkbenchError::Conflict)?;
    if result.recorded_by != recorder || result.input != input {
        return Err(WorkbenchError::Conflict);
    }
    result.replayed = !inserted;
    tx.commit().await?;
    Ok(result)
}
