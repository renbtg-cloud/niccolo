//! Side-by-side investigative comparisons with explicit premises.
use super::{WorkbenchError, scoped, shared_exposure};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;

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
