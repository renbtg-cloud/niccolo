//! Side-by-side investigative comparisons with explicit premises.
use super::{WorkbenchError, scoped, shared_exposure};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WitnessOmissions {
    comparison: shared_exposure::Input,
    omit_witness_actor_ids: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct WitnessOmissionResults {
    baseline: shared_exposure::Comparison,
    omissions: Vec<WitnessOmission>,
}

#[derive(Serialize)]
struct WitnessOmission {
    omitted_witness_actor_id: Uuid,
    changes: super::shared_exposure_snapshot::Changes,
}

pub async fn witness_omissions(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: WitnessOmissions,
) -> Result<WitnessOmissionResults, WorkbenchError> {
    let unique: BTreeSet<_> = input.omit_witness_actor_ids.iter().copied().collect();
    if !(1..=4).contains(&unique.len())
        || unique.len() != input.omit_witness_actor_ids.len()
        || !unique.iter().all(|id| {
            input
                .comparison
                .reviews
                .iter()
                .any(|review| review.witness_actor_id == *id)
        })
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let mut comparison = input.comparison;
    let baseline = shared_exposure::review_in(&mut tx, workspace, situation, &comparison).await?;
    let body = serde_json::json!(baseline);
    let reviews = comparison.reviews.clone();
    let mut omissions = Vec::with_capacity(unique.len());
    for omitted_witness_actor_id in input.omit_witness_actor_ids {
        comparison.reviews = reviews
            .iter()
            .filter(|review| review.witness_actor_id != omitted_witness_actor_id)
            .cloned()
            .collect();
        let result =
            shared_exposure::evaluate_in(&mut tx, workspace, situation, &comparison, 1).await?;
        omissions.push(WitnessOmission {
            omitted_witness_actor_id,
            changes: super::shared_exposure_snapshot::changes(&body, &serde_json::json!(result))?,
        });
    }
    tx.commit().await?;
    Ok(WitnessOmissionResults {
        baseline,
        omissions,
    })
}

#[derive(Serialize)]
pub struct NextChecks {
    checks: Vec<FollowUp>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
enum FollowUp {
    CheckWithdrawnDerivation {
        relationship_id: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        replacement_relationship_id: Option<Uuid>,
    },
    CheckCircularDerivation {
        relationship_ids: Vec<Uuid>,
    },
    VerifyDerivationAvailability {
        relationship_id: Uuid,
    },
    VerifyCompetingOrders {
        witness_actor_id: Uuid,
    },
    EstablishOrderOfExposure {
        witness_actor_id: Uuid,
    },
    LocateExposureReportAtCutoff {
        witness_actor_id: Uuid,
    },
    CheckReplacementExposure {
        witness_actor_id: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        replacement_record_id: Option<Uuid>,
    },
    CheckIndependentBasis {
        source_representation_id: Uuid,
        witness_actor_ids: Vec<Uuid>,
    },
}

pub async fn next_checks(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: shared_exposure::Input,
) -> Result<NextChecks, WorkbenchError> {
    use super::detail_exposure::Disposition;
    let comparison = shared_exposure::review(pool, workspace, situation, input).await?;
    let mut checks: Vec<_> = comparison
        .reviews
        .iter()
        .filter_map(|review| {
            let witness_actor_id = review.witness_actor_id;
            match review.disposition {
                Disposition::OrderConflict => {
                    Some(FollowUp::VerifyCompetingOrders { witness_actor_id })
                }
                Disposition::OrderUncertain => {
                    Some(FollowUp::EstablishOrderOfExposure { witness_actor_id })
                }
                Disposition::ExposureNotAvailableAtCutoff => {
                    Some(FollowUp::LocateExposureReportAtCutoff { witness_actor_id })
                }
                Disposition::ExposureWithdrawnAtCutoff => {
                    Some(FollowUp::CheckReplacementExposure {
                        witness_actor_id,
                        replacement_record_id: review
                            .exposure_withdrawal
                            .as_ref()
                            .and_then(|entry| entry.replacement_record_id),
                    })
                }
                Disposition::ReviewCandidate | Disposition::ExposureAfterTestimony => None,
            }
        })
        .collect();
    checks.extend(comparison.possible_shared_origins.iter().map(|origin| {
        FollowUp::CheckIndependentBasis {
            source_representation_id: origin.source_representation_id,
            witness_actor_ids: origin
                .participants
                .iter()
                .map(|participant| participant.witness_actor_id)
                .collect(),
        }
    }));
    checks.extend(
        comparison
            .selected_artifact_relationships
            .iter()
            .filter_map(|link| {
                let withdrawal = link.withdrawal.as_ref()?;
                Some(FollowUp::CheckWithdrawnDerivation {
                    relationship_id: link.relationship_id,
                    replacement_relationship_id: withdrawal.replacement_relationship_id,
                })
            }),
    );
    checks.extend(
        comparison
            .unavailable_artifact_relationship_ids
            .iter()
            .map(|&relationship_id| FollowUp::VerifyDerivationAvailability { relationship_id }),
    );
    if !comparison.circular_artifact_relationship_ids.is_empty() {
        checks.push(FollowUp::CheckCircularDerivation {
            relationship_ids: comparison
                .circular_artifact_relationship_ids
                .into_iter()
                .collect(),
        });
    }
    Ok(NextChecks { checks })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Omissions {
    comparison: shared_exposure::Input,
    omit_relationship_ids: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct OmissionResults {
    baseline: shared_exposure::Comparison,
    omissions: Vec<Omission>,
}

#[derive(Serialize)]
struct Omission {
    omitted_relationship_id: Uuid,
    changes: super::shared_exposure_snapshot::Changes,
}

pub async fn omissions(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: Omissions,
) -> Result<OmissionResults, WorkbenchError> {
    let unique: BTreeSet<_> = input.omit_relationship_ids.iter().copied().collect();
    if !(1..=4).contains(&unique.len())
        || unique.len() != input.omit_relationship_ids.len()
        || !unique
            .iter()
            .all(|id| input.comparison.artifact_relationship_ids.contains(id))
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let mut comparison = input.comparison;
    let baseline = shared_exposure::review_in(&mut tx, workspace, situation, &comparison).await?;
    let original = serde_json::json!(baseline);
    let selected = comparison.artifact_relationship_ids.clone();
    let mut omissions = Vec::with_capacity(unique.len());
    for omitted_relationship_id in input.omit_relationship_ids {
        comparison.artifact_relationship_ids = selected
            .iter()
            .copied()
            .filter(|id| *id != omitted_relationship_id)
            .collect();
        let result = shared_exposure::review_in(&mut tx, workspace, situation, &comparison).await?;
        omissions.push(Omission {
            omitted_relationship_id,
            changes: super::shared_exposure_snapshot::changes(
                &original,
                &serde_json::json!(result),
            )?,
        });
    }
    tx.commit().await?;
    Ok(OmissionResults {
        baseline,
        omissions,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cutoffs {
    comparison: shared_exposure::Input,
    later_known_through: String,
}

#[derive(Serialize)]
pub struct CutoffResults {
    earlier: shared_exposure::Comparison,
    later: shared_exposure::Comparison,
    changes: super::shared_exposure_snapshot::Changes,
}

pub async fn cutoffs(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: Cutoffs,
) -> Result<CutoffResults, WorkbenchError> {
    let mut premises = input.comparison;
    if !super::public_prominence::calendar_date(&input.later_known_through)
        || premises
            .reviews
            .iter()
            .any(|review| review.known_through >= input.later_known_through)
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let earlier = shared_exposure::review_in(&mut tx, workspace, situation, &premises).await?;
    for review in &mut premises.reviews {
        review.known_through.clone_from(&input.later_known_through);
    }
    let later = shared_exposure::review_in(&mut tx, workspace, situation, &premises).await?;
    tx.commit().await?;
    let changes = super::shared_exposure_snapshot::changes(
        &serde_json::json!(earlier),
        &serde_json::json!(later),
    )?;
    Ok(CutoffResults {
        earlier,
        later,
        changes,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternatives {
    comparison: shared_exposure::Input,
    selections: Vec<Selection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    selection_id: Uuid,
    artifact_relationship_ids: Vec<Uuid>,
}

#[derive(Serialize)]
struct Comparison {
    selection_id: Uuid,
    result: shared_exposure::Comparison,
}

#[derive(Serialize)]
pub struct AlternativeResults {
    baseline: shared_exposure::Comparison,
    alternatives: Vec<Comparison>,
}

pub async fn alternatives(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: Alternatives,
) -> Result<AlternativeResults, WorkbenchError> {
    let mut ids = BTreeSet::new();
    if !(1..=4).contains(&input.selections.len())
        || input
            .selections
            .iter()
            .any(|selection| selection.selection_id.is_nil() || !ids.insert(selection.selection_id))
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let mut premises = input.comparison;
    let baseline = shared_exposure::review_in(&mut tx, workspace, situation, &premises).await?;
    let mut alternatives = Vec::with_capacity(input.selections.len());
    for selection in input.selections {
        premises.artifact_relationship_ids = selection.artifact_relationship_ids;
        let result = shared_exposure::review_in(&mut tx, workspace, situation, &premises).await?;
        alternatives.push(Comparison {
            selection_id: selection.selection_id,
            result,
        });
    }
    tx.commit().await?;
    Ok(AlternativeResults {
        baseline,
        alternatives,
    })
}
