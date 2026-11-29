//! Attributed revisions to declared relationships between externally held materials.
use super::{ArtifactError, scoped};
use crate::epistemic_workbench::public_prominence::calendar_date;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithdrawalInput {
    available_on: String,
    rationale: String,
}

#[derive(Serialize)]
pub struct Withdrawal {
    pub available_on: String,
    pub rationale: String,
    pub recorded_by: Uuid,
}

async fn load_withdrawal(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
) -> Result<Option<Withdrawal>, ArtifactError> {
    let row: Option<(String, String, Uuid)> = sqlx::query_as(
        "SELECT to_char(available_on,'YYYY-MM-DD'),rationale,recorded_by
         FROM niccolo.artifact_relationship_withdrawals
         WHERE (workspace_id,situation_id,relationship_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(
        row.map(|(available_on, rationale, recorded_by)| Withdrawal {
            available_on,
            rationale,
            recorded_by,
        }),
    )
}

pub async fn withdraw(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    author: Uuid,
    input: WithdrawalInput,
) -> Result<bool, ArtifactError> {
    let mut tx = scoped(pool, workspace, false).await?;
    let created = withdraw_in(&mut tx, workspace, situation, relationship, author, &input).await?;
    tx.commit().await?;
    Ok(created)
}

async fn withdraw_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    author: Uuid,
    input: &WithdrawalInput,
) -> Result<bool, ArtifactError> {
    let rationale = input.rationale.trim();
    if !calendar_date(&input.available_on)
        || rationale.is_empty()
        || rationale.len() > 4096
        || rationale.contains('\0')
    {
        return Err(ArtifactError::Invalid);
    }
    let inserted = sqlx::query(
        "INSERT INTO niccolo.artifact_relationship_withdrawals
          (workspace_id,situation_id,relationship_id,available_on,rationale,recorded_by)
         SELECT $1,$2,$3,$4::text::date,$5,$6
         WHERE EXISTS(SELECT 1 FROM niccolo.situation_artifact_relationships
           WHERE (workspace_id,situation_id,relationship_id,recorded_by_principal_id)=($1,$2,$3,$6))
         ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .bind(&input.available_on)
    .bind(rationale)
    .bind(author)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        let prior = load_withdrawal(tx, workspace, situation, relationship)
            .await?
            .filter(|entry| entry.recorded_by == author)
            .ok_or(ArtifactError::Invisible)?;
        if prior.available_on != input.available_on || prior.rationale != rationale {
            return Err(ArtifactError::Conflict);
        }
    }
    Ok(inserted)
}
