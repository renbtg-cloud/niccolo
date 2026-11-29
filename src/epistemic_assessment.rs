//! Explicit expert-authored epistemic assessments. No aggregation, truth
//! promotion, or inference of independence from the assessor's judgment.
use super::{
    ExpertArgument, GroundingRouteRef, GroundingSetView, ReassessmentDisposition,
    RouteApplicabilityAssessment, WorkbenchError, object_available_in_situation, scoped,
    valid_text,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssessmentDimension {
    Credibility,
    Relevance,
    Reliability,
    Independence,
    DiscriminatoryPower,
    GapResolution,
    AcquisitionCost,
    Accessibility,
    ContaminationRisk,
    Urgency,
    AuthorizationStatus,
    InvestigationCoverage,
    IntegrityInvestigativeIndependence,
    IntegrityEvidenceSelection,
    IntegrityProvenance,
    IntegrityQuestionFraming,
    IntegrityHypothesisCoverage,
    IntegrityReasoningQuality,
    IntegrityCriteriaConsistency,
    IntegrityDissentPreservation,
    IntegrityHistoricalTraceability,
    IntegrityReviewability,
    MaterialCompromise,
    RelianceContainment,
    RecoveryReadiness,
    RecommendationAppropriateness,
    DecisionContemporaneousReasonableness,
    DecisionActualCircumstancesAdequacy,
    DecisionReasonablyObtainableInformation,
    ObjectionNovelty,
    ObjectionMateriality,
    ObjectionReviewCost,
    ObjectionAttentionDisposition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssessmentResult {
    Credible,
    Questionable,
    NotCredible,
    Relevant,
    LimitedRelevance,
    Irrelevant,
    Reliable,
    LimitedReliability,
    Unreliable,
    IndependenceSupported,
    DependenceIndicated,
    Dependent,
    HighPower,
    LimitedPower,
    NoPower,
    Open,
    PartiallyAddressed,
    Supported,
    Unresolved,
    Unresolvable,
    LowCost,
    ModerateCost,
    HighCost,
    Accessible,
    PartiallyAccessible,
    Inaccessible,
    LowRisk,
    ModerateRisk,
    HighRisk,
    Urgent,
    TimeSensitive,
    Deferrable,
    AuthorizationReported,
    AuthorizationRequired,
    AuthorizationDenied,
    Unexamined,
    PartiallyExamined,
    Examined,
    NoConcernIndicated,
    ConcernIndicated,
    CompromiseIndicated,
    PauseIndicated,
    LimitIndicated,
    NoPauseIndicated,
    RecoveryReady,
    RecoveryPartial,
    RecoveryNotReady,
    Adequate,
    Inadequate,
    PartiallyAdequate,
    Novel,
    PartiallyNovel,
    Duplicative,
    Material,
    LimitedMateriality,
    Immaterial,
    ReviewNow,
    DeferReview,
    Monitor,
    NoFurtherReviewIndicated,
    Unknown,
    Contested,
}

impl AssessmentDimension {
    pub const QUESTION_SELECTION_CRITERIA: [Self; 6] = [
        Self::AcquisitionCost,
        Self::Accessibility,
        Self::ContaminationRisk,
        Self::Urgency,
        Self::AuthorizationStatus,
        Self::InvestigationCoverage,
    ];
    pub fn accepts(self, result: AssessmentResult) -> bool {
        use AssessmentResult::*;
        matches!(result, Unknown | Contested)
            || match self {
                Self::Credibility => matches!(result, Credible | Questionable | NotCredible),
                Self::Relevance => matches!(result, Relevant | LimitedRelevance | Irrelevant),
                Self::Reliability => matches!(result, Reliable | LimitedReliability | Unreliable),
                Self::Independence => matches!(
                    result,
                    IndependenceSupported | DependenceIndicated | Dependent
                ),
                Self::DiscriminatoryPower => matches!(result, HighPower | LimitedPower | NoPower),
                Self::GapResolution => matches!(
                    result,
                    Open | PartiallyAddressed | Supported | Unresolved | Unresolvable
                ),
                Self::AcquisitionCost => matches!(result, LowCost | ModerateCost | HighCost),
                Self::Accessibility => {
                    matches!(result, Accessible | PartiallyAccessible | Inaccessible)
                }
                Self::ContaminationRisk => matches!(result, LowRisk | ModerateRisk | HighRisk),
                Self::Urgency => matches!(result, Urgent | TimeSensitive | Deferrable),
                Self::AuthorizationStatus => matches!(
                    result,
                    AuthorizationReported | AuthorizationRequired | AuthorizationDenied
                ),
                Self::InvestigationCoverage => {
                    matches!(result, Unexamined | PartiallyExamined | Examined)
                }
                Self::IntegrityInvestigativeIndependence
                | Self::IntegrityEvidenceSelection
                | Self::IntegrityProvenance
                | Self::IntegrityQuestionFraming
                | Self::IntegrityHypothesisCoverage
                | Self::IntegrityReasoningQuality
                | Self::IntegrityCriteriaConsistency
                | Self::IntegrityDissentPreservation
                | Self::IntegrityHistoricalTraceability
                | Self::IntegrityReviewability
                | Self::MaterialCompromise => matches!(
                    result,
                    NoConcernIndicated | ConcernIndicated | CompromiseIndicated
                ),
                Self::RelianceContainment => {
                    matches!(result, PauseIndicated | LimitIndicated | NoPauseIndicated)
                }
                Self::RecoveryReadiness => {
                    matches!(result, RecoveryReady | RecoveryPartial | RecoveryNotReady)
                }
                Self::RecommendationAppropriateness
                | Self::DecisionContemporaneousReasonableness
                | Self::DecisionActualCircumstancesAdequacy
                | Self::DecisionReasonablyObtainableInformation => {
                    matches!(result, Adequate | Inadequate | PartiallyAdequate)
                }
                Self::ObjectionNovelty => matches!(result, Novel | PartiallyNovel | Duplicative),
                Self::ObjectionMateriality => {
                    matches!(result, Material | LimitedMateriality | Immaterial)
                }
                Self::ObjectionReviewCost => matches!(result, LowCost | ModerateCost | HighCost),
                Self::ObjectionAttentionDisposition => matches!(
                    result,
                    ReviewNow | DeferReview | Monitor | NoFurtherReviewIndicated
                ),
            }
    }

    pub fn is_question_selection_criterion(self) -> bool {
        Self::QUESTION_SELECTION_CRITERIA.contains(&self)
    }

    pub fn is_decision_perspective(self) -> bool {
        matches!(
            self,
            Self::DecisionContemporaneousReasonableness
                | Self::DecisionActualCircumstancesAdequacy
                | Self::DecisionReasonablyObtainableInformation
        )
    }

    fn accepts_action_target(self, target: &AssessmentTarget) -> bool {
        (self == Self::RecommendationAppropriateness)
            == matches!(target, AssessmentTarget::Recommendation { .. })
            && self.is_decision_perspective() == matches!(target, AssessmentTarget::Decision { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssessmentConfidence {
    Low,
    Moderate,
    High,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum AssessmentTarget {
    Object {
        object_id: Uuid,
    },
    Evidence {
        evidence_id: Uuid,
    },
    Relation {
        relation_id: Uuid,
    },
    Route {
        argument_id: Uuid,
        grounding_set_id: Uuid,
    },
    Assessment {
        assessment_event_id: Uuid,
    },
    Recommendation {
        recommendation_id: Uuid,
    },
    Decision {
        decision_id: Uuid,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum AssessmentGround {
    Object { object_id: Uuid },
    Evidence { evidence_id: Uuid },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssessmentInput {
    pub target: AssessmentTarget,
    pub dimension: AssessmentDimension,
    pub result: AssessmentResult,
    pub confidence: AssessmentConfidence,
    pub criterion: String,
    pub context: String,
    pub rationale: String,
    pub grounds: Vec<AssessmentGround>,
    pub revises_event_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssessmentEvent {
    pub event_id: Uuid,
    pub input: AssessmentInput,
    pub recorded_by: Uuid,
    pub recorded_at: String,
    pub replayed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyInput {
    pub argument_id: Uuid,
    pub grounding_set_id: Uuid,
    pub assessment_event_id: Uuid,
    pub rationale: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssessmentDependency {
    pub dependency_id: Uuid,
    pub input: DependencyInput,
    pub recorded_by: Uuid,
    pub replayed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyReviewInput {
    pub reviewed_assessment_event_id: Uuid,
    pub disposition: ReassessmentDisposition,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyReview {
    pub review_event_id: Uuid,
    pub dependency_id: Uuid,
    pub input: DependencyReviewInput,
    pub recorded_by: Uuid,
    pub replayed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssessmentDependencyView {
    pub dependency: AssessmentDependency,
    pub current_assessment_event_id: Uuid,
    pub assessment_revised: bool,
    pub latest_review: Option<DependencyReview>,
    pub review_history: Vec<DependencyReview>,
    pub requires_review: bool,
    pub potential_downstream_routes: Vec<GroundingRouteRef>,
    pub downstream_reviews: Vec<DownstreamReviewView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DownstreamReviewInput {
    pub reviewed_assessment_event_id: Uuid,
    pub argument_id: Uuid,
    pub grounding_set_id: Uuid,
    pub disposition: ReassessmentDisposition,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownstreamReview {
    pub review_event_id: Uuid,
    pub dependency_id: Uuid,
    pub input: DownstreamReviewInput,
    pub recorded_by: Uuid,
    pub replayed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownstreamReviewView {
    pub route: GroundingRouteRef,
    pub latest_review: Option<DownstreamReview>,
    pub review_history: Vec<DownstreamReview>,
    pub requires_review: bool,
}

type DownstreamStored = (Uuid, Uuid, Uuid, Uuid, String, String, Uuid);

pub async fn record_downstream_review(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    actor: Uuid,
    dependency_id: Uuid,
    review_event_id: Uuid,
    mut input: DownstreamReviewInput,
) -> Result<DownstreamReview, WorkbenchError> {
    if review_event_id.is_nil() || !valid_text(&input.note, 4096) {
        return Err(WorkbenchError::Invalid);
    }
    input.note = input.note.trim().to_owned();
    let expected = (
        dependency_id,
        input.reviewed_assessment_event_id,
        input.argument_id,
        input.grounding_set_id,
        input.disposition.db_value().to_owned(),
        input.note.clone(),
        actor,
    );
    let mut tx = scoped(pool, workspace, false).await?;
    let existing: Option<DownstreamStored> = sqlx::query_as("SELECT dependency_id,reviewed_assessment_event_id,argument_id,grounding_set_id,disposition,note,recorded_by_principal_id FROM niccolo.epistemic_assessment_downstream_reviews WHERE workspace_id=$1 AND situation_id=$2 AND review_event_id=$3").bind(workspace).bind(situation).bind(review_event_id).fetch_optional(&mut *tx).await?;
    if let Some(stored) = existing {
        if stored != expected {
            return Err(WorkbenchError::Conflict);
        }
        tx.commit().await?;
        return Ok(DownstreamReview {
            review_event_id,
            dependency_id,
            input,
            recorded_by: actor,
            replayed: true,
        });
    }
    // Validate the exact successor and actual reachable route against the same graph
    // used by the workbench. A later concurrent revision cannot clear its own obligation.
    tx.commit().await?;
    let snapshot = super::snapshot(pool, workspace, situation).await?;
    let view = snapshot
        .assessment_dependencies
        .iter()
        .find(|d| d.dependency.dependency_id == dependency_id)
        .ok_or(WorkbenchError::Invisible)?;
    if !view.assessment_revised
        || view.current_assessment_event_id != input.reviewed_assessment_event_id
    {
        return Err(WorkbenchError::Conflict);
    }
    if !view
        .potential_downstream_routes
        .contains(&GroundingRouteRef {
            argument_id: input.argument_id,
            grounding_set_id: input.grounding_set_id,
        })
    {
        return Err(WorkbenchError::Invisible);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    let inserted = sqlx::query("INSERT INTO niccolo.epistemic_assessment_downstream_reviews(workspace_id,situation_id,review_event_id,dependency_id,reviewed_assessment_event_id,argument_id,grounding_set_id,disposition,note,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT DO NOTHING").bind(workspace).bind(situation).bind(review_event_id).bind(dependency_id).bind(input.reviewed_assessment_event_id).bind(input.argument_id).bind(input.grounding_set_id).bind(input.disposition.db_value()).bind(&input.note).bind(actor).execute(&mut *tx).await?.rows_affected()==1;
    let stored: Option<DownstreamStored> = sqlx::query_as("SELECT dependency_id,reviewed_assessment_event_id,argument_id,grounding_set_id,disposition,note,recorded_by_principal_id FROM niccolo.epistemic_assessment_downstream_reviews WHERE workspace_id=$1 AND situation_id=$2 AND review_event_id=$3").bind(workspace).bind(situation).bind(review_event_id).fetch_optional(&mut *tx).await?;
    if stored != Some(expected) {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok(DownstreamReview {
        review_event_id,
        dependency_id,
        input,
        recorded_by: actor,
        replayed: !inserted,
    })
}

pub async fn record_dependency(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    actor: Uuid,
    dependency_id: Uuid,
    mut input: DependencyInput,
) -> Result<AssessmentDependency, WorkbenchError> {
    if dependency_id.is_nil() || !valid_text(&input.rationale, 4096) {
        return Err(WorkbenchError::Invalid);
    }
    input.rationale = input.rationale.trim().to_owned();
    let mut tx = scoped(pool, workspace, false).await?;
    let route = AssessmentTarget::Route {
        argument_id: input.argument_id,
        grounding_set_id: input.grounding_set_id,
    };
    if !route.visible(&mut tx, workspace, situation).await?
        || list_in_snapshot(
            &mut tx,
            workspace,
            situation,
            Some(input.assessment_event_id),
        )
        .await?
        .is_empty()
    {
        return Err(WorkbenchError::Invisible);
    }
    let inserted = sqlx::query("INSERT INTO niccolo.epistemic_assessment_dependencies(workspace_id,situation_id,dependency_id,argument_id,grounding_set_id,assessment_event_id,rationale,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING")
        .bind(workspace).bind(situation).bind(dependency_id).bind(input.argument_id).bind(input.grounding_set_id).bind(input.assessment_event_id).bind(&input.rationale).bind(actor).execute(&mut *tx).await?.rows_affected()==1;
    let stored: Option<(Uuid,Uuid,Uuid,String,Uuid)> = sqlx::query_as("SELECT argument_id,grounding_set_id,assessment_event_id,rationale,recorded_by_principal_id FROM niccolo.epistemic_assessment_dependencies WHERE workspace_id=$1 AND situation_id=$2 AND dependency_id=$3").bind(workspace).bind(situation).bind(dependency_id).fetch_optional(&mut *tx).await?;
    if stored
        != Some((
            input.argument_id,
            input.grounding_set_id,
            input.assessment_event_id,
            input.rationale.clone(),
            actor,
        ))
    {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok(AssessmentDependency {
        dependency_id,
        input,
        recorded_by: actor,
        replayed: !inserted,
    })
}

fn current_event(original: Uuid, revisions: &BTreeMap<Uuid, Uuid>) -> Uuid {
    let mut current = original;
    let mut seen = BTreeSet::new();
    while seen.insert(current) {
        let Some(next) = revisions.get(&current) else {
            break;
        };
        current = *next;
    }
    current
}

pub async fn record_dependency_review(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    actor: Uuid,
    dependency_id: Uuid,
    review_event_id: Uuid,
    mut input: DependencyReviewInput,
) -> Result<DependencyReview, WorkbenchError> {
    if review_event_id.is_nil() || !valid_text(&input.note, 4096) {
        return Err(WorkbenchError::Invalid);
    }
    input.note = input.note.trim().to_owned();
    let mut tx = scoped(pool, workspace, false).await?;
    let original: Option<Uuid> = sqlx::query_scalar("SELECT assessment_event_id FROM niccolo.epistemic_assessment_dependencies WHERE workspace_id=$1 AND situation_id=$2 AND dependency_id=$3").bind(workspace).bind(situation).bind(dependency_id).fetch_optional(&mut *tx).await?;
    let original = original.ok_or(WorkbenchError::Invisible)?;
    let expected = (
        dependency_id,
        input.reviewed_assessment_event_id,
        input.disposition.db_value().to_owned(),
        input.note.clone(),
        actor,
    );
    let existing: Option<(Uuid,Uuid,String,String,Uuid)> = sqlx::query_as("SELECT dependency_id,reviewed_assessment_event_id,disposition,note,recorded_by_principal_id FROM niccolo.epistemic_assessment_dependency_reviews WHERE workspace_id=$1 AND situation_id=$2 AND review_event_id=$3").bind(workspace).bind(situation).bind(review_event_id).fetch_optional(&mut *tx).await?;
    if let Some(stored) = existing {
        if stored != expected {
            return Err(WorkbenchError::Conflict);
        }
        tx.commit().await?;
        return Ok(DependencyReview {
            review_event_id,
            dependency_id,
            input,
            recorded_by: actor,
            replayed: true,
        });
    }
    let revisions: Vec<(Uuid,Uuid)> = sqlx::query_as("SELECT revises_event_id,event_id FROM niccolo.epistemic_assessment_events WHERE workspace_id=$1 AND situation_id=$2 AND revises_event_id IS NOT NULL").bind(workspace).bind(situation).fetch_all(&mut *tx).await?;
    let current = current_event(original, &revisions.into_iter().collect());
    if current == original || current != input.reviewed_assessment_event_id {
        return Err(WorkbenchError::Conflict);
    }
    let inserted = sqlx::query("INSERT INTO niccolo.epistemic_assessment_dependency_reviews(workspace_id,situation_id,review_event_id,dependency_id,reviewed_assessment_event_id,disposition,note,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING").bind(workspace).bind(situation).bind(review_event_id).bind(dependency_id).bind(current).bind(input.disposition.db_value()).bind(&input.note).bind(actor).execute(&mut *tx).await?.rows_affected()==1;
    let stored: Option<(Uuid,Uuid,String,String,Uuid)> = sqlx::query_as("SELECT dependency_id,reviewed_assessment_event_id,disposition,note,recorded_by_principal_id FROM niccolo.epistemic_assessment_dependency_reviews WHERE workspace_id=$1 AND situation_id=$2 AND review_event_id=$3").bind(workspace).bind(situation).bind(review_event_id).fetch_optional(&mut *tx).await?;
    if stored != Some(expected) {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok(DependencyReview {
        review_event_id,
        dependency_id,
        input,
        recorded_by: actor,
        replayed: !inserted,
    })
}

// Potential downstream routes, not a claim that their inferred conclusions change.
pub(super) fn downstream_routes(
    initial: GroundingRouteRef,
    arguments: &[ExpertArgument],
    sets: &[GroundingSetView],
    applicability: &[RouteApplicabilityAssessment],
) -> Vec<GroundingRouteRef> {
    let conclusions: BTreeMap<_, _> = arguments
        .iter()
        .map(|a| (a.argument_id, a.conclusion_object_id))
        .collect();
    let mut visited = BTreeSet::new();
    let mut routes = BTreeSet::from([initial]);
    let mut pending = std::collections::VecDeque::new();
    if let Some(conclusion) = conclusions.get(&initial.argument_id) {
        pending.push_back(*conclusion);
    }
    while let Some(object) = pending.pop_front() {
        if !visited.insert(object) {
            continue;
        }
        for set in sets.iter().filter(|set| {
            set.members
                .iter()
                .any(|m| m.ground_object_id == Some(object))
                || applicability.iter().any(|c| {
                    c.argument_id == set.argument_id
                        && c.grounding_set_id == set.grounding_set_id
                        && c.condition_object_id == object
                })
        }) {
            let route = GroundingRouteRef {
                argument_id: set.argument_id,
                grounding_set_id: set.grounding_set_id,
            };
            if routes.insert(route)
                && let Some(conclusion) = conclusions.get(&set.argument_id)
            {
                pending.push_back(*conclusion);
            }
        }
    }
    routes.remove(&initial);
    routes.into_iter().collect()
}

pub(super) async fn dependency_views(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    assessments: &[AssessmentEvent],
    arguments: &[ExpertArgument],
    sets: &[GroundingSetView],
    applicability: &[RouteApplicabilityAssessment],
) -> Result<Vec<AssessmentDependencyView>, WorkbenchError> {
    type DownstreamReviewRow = (Uuid, Uuid, Uuid, Uuid, Uuid, String, String, Uuid);
    let rows: Vec<(Uuid,Uuid,Uuid,Uuid,String,Uuid)> = sqlx::query_as("SELECT dependency_id,argument_id,grounding_set_id,assessment_event_id,rationale,recorded_by_principal_id FROM niccolo.epistemic_assessment_dependencies WHERE workspace_id=$1 AND situation_id=$2 ORDER BY created_at,dependency_id").bind(workspace).bind(situation).fetch_all(&mut **tx).await?;
    let review_rows: Vec<(Uuid,Uuid,Uuid,String,String,Uuid)> = sqlx::query_as("SELECT review_event_id,dependency_id,reviewed_assessment_event_id,disposition,note,recorded_by_principal_id FROM niccolo.epistemic_assessment_dependency_reviews WHERE workspace_id=$1 AND situation_id=$2 ORDER BY event_no").bind(workspace).bind(situation).fetch_all(&mut **tx).await?;
    let downstream_rows: Vec<DownstreamReviewRow> = sqlx::query_as("SELECT review_event_id,dependency_id,reviewed_assessment_event_id,argument_id,grounding_set_id,disposition,note,recorded_by_principal_id FROM niccolo.epistemic_assessment_downstream_reviews WHERE workspace_id=$1 AND situation_id=$2 ORDER BY event_no").bind(workspace).bind(situation).fetch_all(&mut **tx).await?;
    let mut downstream_history =
        BTreeMap::<(Uuid, GroundingRouteRef), Vec<DownstreamReview>>::new();
    for (
        review_event_id,
        dependency_id,
        reviewed_assessment_event_id,
        argument_id,
        grounding_set_id,
        disposition,
        note,
        recorded_by,
    ) in downstream_rows
    {
        downstream_history
            .entry((
                dependency_id,
                GroundingRouteRef {
                    argument_id,
                    grounding_set_id,
                },
            ))
            .or_default()
            .push(DownstreamReview {
                review_event_id,
                dependency_id,
                input: DownstreamReviewInput {
                    reviewed_assessment_event_id,
                    argument_id,
                    grounding_set_id,
                    disposition: ReassessmentDisposition::from_db(&disposition)?,
                    note,
                },
                recorded_by,
                replayed: false,
            });
    }
    let revisions = assessments
        .iter()
        .filter_map(|a| {
            a.input
                .revises_event_id
                .map(|previous| (previous, a.event_id))
        })
        .collect();
    let mut reviews = BTreeMap::<Uuid, Vec<DependencyReview>>::new();
    for (
        review_event_id,
        dependency_id,
        reviewed_assessment_event_id,
        disposition,
        note,
        recorded_by,
    ) in review_rows
    {
        reviews
            .entry(dependency_id)
            .or_default()
            .push(DependencyReview {
                review_event_id,
                dependency_id,
                input: DependencyReviewInput {
                    reviewed_assessment_event_id,
                    disposition: ReassessmentDisposition::from_db(&disposition)?,
                    note,
                },
                recorded_by,
                replayed: false,
            });
    }
    Ok(rows
        .into_iter()
        .map(
            |(
                dependency_id,
                argument_id,
                grounding_set_id,
                assessment_event_id,
                rationale,
                recorded_by,
            )| {
                let input = DependencyInput {
                    argument_id,
                    grounding_set_id,
                    assessment_event_id,
                    rationale,
                };
                let current_assessment_event_id = current_event(assessment_event_id, &revisions);
                let assessment_revised = current_assessment_event_id != assessment_event_id;
                let review_history = reviews.remove(&dependency_id).unwrap_or_default();
                let latest_review = review_history
                    .iter()
                    .rev()
                    .find(|r| r.input.reviewed_assessment_event_id == current_assessment_event_id)
                    .cloned();
                let requires_review = assessment_revised
                    && latest_review
                        .as_ref()
                        .is_none_or(|r| r.input.disposition != ReassessmentDisposition::Retained);
                let potential_downstream_routes = if assessment_revised {
                    downstream_routes(
                        GroundingRouteRef {
                            argument_id: input.argument_id,
                            grounding_set_id: input.grounding_set_id,
                        },
                        arguments,
                        sets,
                        applicability,
                    )
                } else {
                    vec![]
                };
                let downstream_reviews = potential_downstream_routes
                    .iter()
                    .map(|route| {
                        let review_history = downstream_history
                            .remove(&(dependency_id, *route))
                            .unwrap_or_default();
                        let latest_review = review_history
                            .iter()
                            .rev()
                            .find(|r| {
                                r.input.reviewed_assessment_event_id == current_assessment_event_id
                            })
                            .cloned();
                        let requires_review = latest_review.as_ref().is_none_or(|r| {
                            r.input.disposition != ReassessmentDisposition::Retained
                        });
                        DownstreamReviewView {
                            route: *route,
                            latest_review,
                            review_history,
                            requires_review,
                        }
                    })
                    .collect();
                AssessmentDependencyView {
                    dependency: AssessmentDependency {
                        dependency_id,
                        input,
                        recorded_by,
                        replayed: false,
                    },
                    current_assessment_event_id,
                    assessment_revised,
                    latest_review,
                    review_history,
                    requires_review,
                    potential_downstream_routes,
                    downstream_reviews,
                }
            },
        )
        .collect())
}

fn code<T: Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .expect("closed enum serialization")
        .as_str()
        .expect("closed enum string")
        .to_owned()
}
fn parse<T: for<'de> Deserialize<'de>>(value: String) -> Result<T, WorkbenchError> {
    serde_json::from_value(serde_json::Value::String(value)).map_err(|_| WorkbenchError::Invalid)
}

pub(super) async fn evidence_visible(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    id: Uuid,
) -> Result<bool, WorkbenchError> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM niccolo.source_fragments f JOIN niccolo.situation_sources s ON s.workspace_id=f.workspace_id AND s.document_id=f.document_id WHERE f.workspace_id=$1 AND s.situation_id=$2 AND f.evidence_id=$3)")
        .bind(workspace).bind(situation).bind(id).fetch_one(&mut **tx).await?)
}

type TargetColumns = [Option<Uuid>; 8];
impl AssessmentTarget {
    fn columns(&self) -> TargetColumns {
        match *self {
            Self::Object { object_id } => {
                [Some(object_id), None, None, None, None, None, None, None]
            }
            Self::Evidence { evidence_id } => {
                [None, Some(evidence_id), None, None, None, None, None, None]
            }
            Self::Relation { relation_id } => {
                [None, None, Some(relation_id), None, None, None, None, None]
            }
            Self::Route {
                argument_id,
                grounding_set_id,
            } => [
                None,
                None,
                None,
                Some(argument_id),
                Some(grounding_set_id),
                None,
                None,
                None,
            ],
            Self::Assessment {
                assessment_event_id,
            } => [
                None,
                None,
                None,
                None,
                None,
                Some(assessment_event_id),
                None,
                None,
            ],
            Self::Recommendation { recommendation_id } => [
                None,
                None,
                None,
                None,
                None,
                None,
                Some(recommendation_id),
                None,
            ],
            Self::Decision { decision_id } => {
                [None, None, None, None, None, None, None, Some(decision_id)]
            }
        }
    }
    fn from_columns(c: TargetColumns) -> Result<Self, WorkbenchError> {
        match c {
            [Some(object_id), None, None, None, None, None, None, None] => {
                Ok(Self::Object { object_id })
            }
            [None, Some(evidence_id), None, None, None, None, None, None] => {
                Ok(Self::Evidence { evidence_id })
            }
            [None, None, Some(relation_id), None, None, None, None, None] => {
                Ok(Self::Relation { relation_id })
            }
            [
                None,
                None,
                None,
                Some(argument_id),
                Some(grounding_set_id),
                None,
                None,
                None,
            ] => Ok(Self::Route {
                argument_id,
                grounding_set_id,
            }),
            [
                None,
                None,
                None,
                None,
                None,
                Some(assessment_event_id),
                None,
                None,
            ] => Ok(Self::Assessment {
                assessment_event_id,
            }),
            [
                None,
                None,
                None,
                None,
                None,
                None,
                Some(recommendation_id),
                None,
            ] => Ok(Self::Recommendation { recommendation_id }),
            [None, None, None, None, None, None, None, Some(decision_id)] => {
                Ok(Self::Decision { decision_id })
            }
            _ => Err(WorkbenchError::Invalid),
        }
    }
    async fn visible(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        workspace: Uuid,
        situation: Uuid,
    ) -> Result<bool, WorkbenchError> {
        Ok(match *self {
            Self::Object {object_id} => object_available_in_situation(tx,workspace,situation,object_id).await?.is_some(),
            Self::Evidence {evidence_id} => evidence_visible(tx,workspace,situation,evidence_id).await?,
            Self::Relation {relation_id} => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM niccolo.epistemic_relations WHERE workspace_id=$1 AND situation_id=$2 AND relation_id=$3)").bind(workspace).bind(situation).bind(relation_id).fetch_one(&mut **tx).await?,
            Self::Route {argument_id,grounding_set_id} => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM niccolo.epistemic_arguments a JOIN niccolo.epistemic_grounding_sets g USING(workspace_id,argument_id) WHERE a.workspace_id=$1 AND a.situation_id=$2 AND a.argument_id=$3 AND g.grounding_set_id=$4)").bind(workspace).bind(situation).bind(argument_id).bind(grounding_set_id).fetch_one(&mut **tx).await?,
            Self::Assessment {assessment_event_id} => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM niccolo.epistemic_assessment_events WHERE workspace_id=$1 AND situation_id=$2 AND event_id=$3)").bind(workspace).bind(situation).bind(assessment_event_id).fetch_one(&mut **tx).await?,
            Self::Recommendation { recommendation_id } => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM niccolo.epistemic_action_recommendations WHERE workspace_id=$1 AND situation_id=$2 AND recommendation_id=$3)").bind(workspace).bind(situation).bind(recommendation_id).fetch_one(&mut **tx).await?,
            Self::Decision { decision_id } => sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM niccolo.epistemic_action_decisions WHERE workspace_id=$1 AND situation_id=$2 AND decision_id=$3)").bind(workspace).bind(situation).bind(decision_id).fetch_one(&mut **tx).await?,
        })
    }
}

type EventRow = (
    Uuid,
    Option<Uuid>,
    Vec<Option<Uuid>>,
    String,
    String,
    String,
    String,
    String,
    String,
    Uuid,
    String,
);

pub(super) async fn list_in_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    only: Option<Uuid>,
) -> Result<Vec<AssessmentEvent>, WorkbenchError> {
    let rows: Vec<EventRow> = sqlx::query_as("SELECT event_id,revises_event_id,ARRAY[target_object_id,target_evidence_id,target_relation_id,target_argument_id,target_grounding_set_id,target_assessment_event_id,target_recommendation_id,target_decision_id],dimension,result,confidence,criterion,context,rationale,recorded_by_principal_id,created_at::text FROM niccolo.epistemic_assessment_events WHERE workspace_id=$1 AND situation_id=$2 AND ($3::uuid IS NULL OR event_id=$3) ORDER BY event_no")
        .bind(workspace).bind(situation).bind(only).fetch_all(&mut **tx).await?;
    let basis: Vec<(Uuid,Option<Uuid>,Option<Uuid>)> = sqlx::query_as("SELECT b.event_id,b.ground_object_id,b.ground_evidence_id FROM niccolo.epistemic_assessment_basis b JOIN niccolo.epistemic_assessment_events e USING(workspace_id,event_id) WHERE b.workspace_id=$1 AND e.situation_id=$2 AND ($3::uuid IS NULL OR b.event_id=$3) ORDER BY b.event_id,b.ordinal")
        .bind(workspace).bind(situation).bind(only).fetch_all(&mut **tx).await?;
    let mut grouped = BTreeMap::<Uuid, Vec<AssessmentGround>>::new();
    for (event_id, obj, evi) in basis {
        let g = match (obj, evi) {
            (Some(object_id), None) => AssessmentGround::Object { object_id },
            (None, Some(evidence_id)) => AssessmentGround::Evidence { evidence_id },
            _ => return Err(WorkbenchError::Invalid),
        };
        grouped.entry(event_id).or_default().push(g);
    }
    rows.into_iter()
        .map(
            |(
                event_id,
                revises_event_id,
                target_columns,
                dimension,
                result,
                confidence,
                criterion,
                context,
                rationale,
                recorded_by,
                recorded_at,
            )| {
                Ok(AssessmentEvent {
                    event_id,
                    input: AssessmentInput {
                        target: AssessmentTarget::from_columns(
                            target_columns
                                .try_into()
                                .map_err(|_| WorkbenchError::Invalid)?,
                        )?,
                        dimension: parse(dimension)?,
                        result: parse(result)?,
                        confidence: parse(confidence)?,
                        criterion,
                        context,
                        rationale,
                        grounds: grouped.remove(&event_id).unwrap_or_default(),
                        revises_event_id,
                    },
                    recorded_by,
                    recorded_at,
                    replayed: false,
                })
            },
        )
        .collect()
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    actor: Uuid,
    event_id: Uuid,
    mut input: AssessmentInput,
) -> Result<AssessmentEvent, WorkbenchError> {
    if event_id.is_nil()
        || matches!(input.target, AssessmentTarget::Assessment {assessment_event_id} if assessment_event_id==event_id)
        || input.revises_event_id == Some(event_id)
        || !input.dimension.accepts(input.result)
        || !input.dimension.accepts_action_target(&input.target)
        || !valid_text(&input.criterion, 2048)
        || !valid_text(&input.context, 2048)
        || !valid_text(&input.rationale, 4096)
        || input.grounds.len() > 64
        || input.grounds.iter().copied().collect::<BTreeSet<_>>().len() != input.grounds.len()
    {
        return Err(WorkbenchError::Invalid);
    }
    input.criterion = input.criterion.trim().to_owned();
    input.context = input.context.trim().to_owned();
    input.rationale = input.rationale.trim().to_owned();
    let mut tx = scoped(pool, workspace, false).await?;
    if !input.target.visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    if input.dimension == AssessmentDimension::GapResolution
        || input.dimension.is_question_selection_criterion()
    {
        let AssessmentTarget::Object { object_id } = input.target else {
            return Err(WorkbenchError::Invalid);
        };
        if object_available_in_situation(&mut tx, workspace, situation, object_id)
            .await?
            .as_deref()
            != Some(if input.dimension == AssessmentDimension::GapResolution {
                "INFORMATION_GAP"
            } else {
                "QUESTION"
            })
        {
            return Err(WorkbenchError::Invalid);
        }
    }
    let mut has_non_question_basis = false;
    for ground in &input.grounds {
        let visible = match *ground {
            AssessmentGround::Object { object_id } => {
                let kind =
                    object_available_in_situation(&mut tx, workspace, situation, object_id).await?;
                has_non_question_basis |= matches!(kind.as_deref(), Some(k) if !matches!(k, "QUESTION" | "INFORMATION_GAP"));
                kind.is_some()
            }
            AssessmentGround::Evidence { evidence_id } => {
                let visible = evidence_visible(&mut tx, workspace, situation, evidence_id).await?;
                has_non_question_basis |= visible;
                visible
            }
        };
        if !visible {
            return Err(WorkbenchError::Invisible);
        }
    }
    if input.dimension == AssessmentDimension::GapResolution
        && matches!(
            input.result,
            AssessmentResult::PartiallyAddressed | AssessmentResult::Supported
        )
        && !has_non_question_basis
    {
        return Err(WorkbenchError::Invalid);
    }
    if let Some(previous) = input.revises_event_id {
        let p = list_in_snapshot(&mut tx, workspace, situation, Some(previous))
            .await?
            .pop()
            .ok_or(WorkbenchError::Invisible)?;
        if p.recorded_by != actor
            || p.input.target != input.target
            || p.input.dimension != input.dimension
            || p.input.criterion != input.criterion
            || p.input.context != input.context
        {
            return Err(WorkbenchError::Invalid);
        }
    }
    let [
        o,
        e,
        r,
        a,
        g,
        target_assessment,
        target_recommendation,
        target_decision,
    ] = input.target.columns();
    let inserted = sqlx::query("INSERT INTO niccolo.epistemic_assessment_events(workspace_id,situation_id,event_id,revises_event_id,target_object_id,target_evidence_id,target_relation_id,target_argument_id,target_grounding_set_id,target_assessment_event_id,target_recommendation_id,target_decision_id,dimension,result,confidence,criterion,context,rationale,recorded_by_principal_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19) ON CONFLICT DO NOTHING")
        .bind(workspace).bind(situation).bind(event_id).bind(input.revises_event_id).bind(o).bind(e).bind(r).bind(a).bind(g).bind(target_assessment).bind(target_recommendation).bind(target_decision).bind(code(input.dimension)).bind(code(input.result)).bind(code(input.confidence)).bind(&input.criterion).bind(&input.context).bind(&input.rationale).bind(actor).execute(&mut *tx).await?.rows_affected()==1;
    if inserted {
        for (i, ground) in input.grounds.iter().enumerate() {
            let (o, e) = match *ground {
                AssessmentGround::Object { object_id } => (Some(object_id), None),
                AssessmentGround::Evidence { evidence_id } => (None, Some(evidence_id)),
            };
            sqlx::query("INSERT INTO niccolo.epistemic_assessment_basis(workspace_id,event_id,ordinal,ground_object_id,ground_evidence_id) VALUES($1,$2,$3,$4,$5)").bind(workspace).bind(event_id).bind(i as i32).bind(o).bind(e).execute(&mut *tx).await?;
        }
    }
    let mut stored = list_in_snapshot(&mut tx, workspace, situation, Some(event_id))
        .await?
        .pop()
        .ok_or(WorkbenchError::Conflict)?;
    if stored.input != input || stored.recorded_by != actor {
        return Err(WorkbenchError::Conflict);
    }
    stored.replayed = !inserted;
    tx.commit().await?;
    Ok(stored)
}
