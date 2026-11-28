//! Immutable chronology comparisons saved by an investigator.
use super::{WorkbenchError, chronology, scoped};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Serialize)]
pub struct Snapshot {
    pub snapshot_id: Uuid,
    pub input: Value,
    pub result: Value,
    pub result_sha256: String,
    pub recorded_by: Uuid,
}

fn json_error(error: serde_json::Error) -> WorkbenchError {
    sqlx::Error::Decode(error.into()).into()
}

async fn load(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    snapshot_id: Uuid,
) -> Result<Option<Snapshot>, WorkbenchError> {
    let stored: Option<(String, String, String, Uuid)> = sqlx::query_as(
        "SELECT input::text,result::text,result_sha256,recorded_by
         FROM niccolo.chronology_comparison_snapshots
         WHERE (workspace_id,situation_id,snapshot_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(snapshot_id)
    .fetch_optional(&mut **tx)
    .await?;
    stored
        .map(|(input, result, result_sha256, recorded_by)| {
            Ok(Snapshot {
                snapshot_id,
                input: serde_json::from_str(&input).map_err(json_error)?,
                result: serde_json::from_str(&result).map_err(json_error)?,
                result_sha256,
                recorded_by,
            })
        })
        .transpose()
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    snapshot_id: Uuid,
) -> Result<Snapshot, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let result = load(&mut tx, workspace, situation, snapshot_id)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    tx.commit().await?;
    Ok(result)
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    snapshot_id: Uuid,
    mut input: chronology::Input,
) -> Result<(Snapshot, bool), WorkbenchError> {
    if snapshot_id.is_nil() {
        return Err(WorkbenchError::Invalid);
    }
    input.report_ids.sort_unstable();
    let request = serde_json::to_value(&input).map_err(json_error)?;
    let mut tx = scoped(pool, workspace, false).await?;
    if let Some(previous) = load(&mut tx, workspace, situation, snapshot_id).await? {
        if previous.recorded_by != author || previous.input != request {
            return Err(WorkbenchError::Conflict);
        }
        tx.commit().await?;
        return Ok((previous, false));
    }
    let comparison = chronology::compare_in(&mut tx, workspace, situation, input).await?;
    let result = serde_json::to_value(comparison).map_err(json_error)?;
    let bytes = serde_json::to_vec(&result).map_err(json_error)?;
    let digest = format!("{:x}", Sha256::digest(bytes));
    let created = sqlx::query(
        "INSERT INTO niccolo.chronology_comparison_snapshots
           (workspace_id,situation_id,snapshot_id,input,result,result_sha256,recorded_by)
         VALUES ($1,$2,$3,$4::text::jsonb,$5::text::jsonb,$6,$7)
         ON CONFLICT (workspace_id,situation_id,snapshot_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(snapshot_id)
    .bind(request.to_string())
    .bind(result.to_string())
    .bind(digest)
    .bind(author)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    let saved = load(&mut tx, workspace, situation, snapshot_id)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    if saved.recorded_by != author || saved.input != request {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok((saved, created))
}
