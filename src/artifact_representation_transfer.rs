//! An attributed, within-workspace handoff of already recorded material.
use super::{ArtifactError, checkpoint, lock_situation, scoped, valid_text};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    source_situation_id: Uuid,
    source_representation_id: Uuid,
    note: String,
}

#[derive(Serialize)]
pub struct Transfer {
    transfer_id: Uuid,
    source_situation_id: Uuid,
    target_situation_id: Uuid,
    representation_id: Uuid,
    artifact_id: Uuid,
    note: String,
    recorded_by: Uuid,
    recorded_at: String,
}

fn decode_transfer(row: &sqlx::postgres::PgRow) -> Result<Transfer, sqlx::Error> {
    Ok(Transfer {
        transfer_id: row.try_get("transfer_id")?,
        source_situation_id: row.try_get("source_situation_id")?,
        target_situation_id: row.try_get("target_situation_id")?,
        representation_id: row.try_get("representation_id")?,
        artifact_id: row.try_get("artifact_id")?,
        note: row.try_get("note")?,
        recorded_by: row.try_get("recorded_by")?,
        recorded_at: row.try_get("recorded_at")?,
    })
}

async fn find(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    target: Uuid,
    transfer: Uuid,
) -> Result<Option<Transfer>, ArtifactError> {
    sqlx::query(
        "SELECT transfer_id,source_situation_id,target_situation_id,representation_id,
                artifact_id,note,recorded_by,recorded_at::text
         FROM niccolo.artifact_representation_transfers
         WHERE (workspace_id,target_situation_id,transfer_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(target)
    .bind(transfer)
    .fetch_optional(&mut **tx)
    .await?
    .as_ref()
    .map(decode_transfer)
    .transpose()
    .map_err(ArtifactError::from)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferQuery {
    direction: Option<Direction>,
    representation_id: Option<Uuid>,
    artifact_id: Option<Uuid>,
    related_situation_id: Option<Uuid>,
    recorded_by: Option<Uuid>,
    after: Option<String>,
    limit: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Serialize)]
pub struct TransferPage {
    records: Vec<Transfer>,
    next_after: Option<String>,
}

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: TransferQuery,
) -> Result<TransferPage, ArtifactError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) {
        return Err(ArtifactError::Invalid);
    }
    let (after_target, after_transfer) = if let Some(cursor) = query.after.as_deref() {
        let (target, transfer) = cursor.split_once('.').ok_or(ArtifactError::Invalid)?;
        (
            Some(Uuid::parse_str(target).map_err(|_| ArtifactError::Invalid)?),
            Some(Uuid::parse_str(transfer).map_err(|_| ArtifactError::Invalid)?),
        )
    } else {
        (None, None)
    };
    let mut tx = scoped(pool, workspace, true).await?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situations
         WHERE (workspace_id,situation_id)=($1,$2))",
    )
    .bind(workspace)
    .bind(situation)
    .fetch_one(&mut *tx)
    .await?;
    if !visible {
        return Err(ArtifactError::Invisible);
    }
    let mut records = sqlx::query(
        "SELECT transfer_id,source_situation_id,target_situation_id,representation_id,
                artifact_id,note,recorded_by,recorded_at::text
         FROM niccolo.artifact_representation_transfers
         WHERE workspace_id=$1
           AND (($6::boolean AND target_situation_id=$2)
             OR (NOT $6::boolean AND source_situation_id=$2))
           AND ($3::uuid IS NULL OR (target_situation_id,transfer_id)>($3,$4))
           AND ($7::uuid IS NULL OR representation_id=$7)
           AND ($8::uuid IS NULL OR artifact_id=$8)
           AND ($9::uuid IS NULL OR CASE WHEN $6::boolean
                THEN source_situation_id=$9 ELSE target_situation_id=$9 END)
           AND ($10::uuid IS NULL OR recorded_by=$10)
         ORDER BY target_situation_id,transfer_id LIMIT $5",
    )
    .bind(workspace)
    .bind(situation)
    .bind(after_target)
    .bind(after_transfer)
    .bind(i64::from(limit) + 1)
    .bind(!matches!(query.direction, Some(Direction::Outgoing)))
    .bind(query.representation_id)
    .bind(query.artifact_id)
    .bind(query.related_situation_id)
    .bind(query.recorded_by)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(decode_transfer)
    .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records
            .last()
            .map(|entry| format!("{}.{}", entry.target_situation_id, entry.transfer_id))
    } else {
        None
    };
    Ok(TransferPage {
        records,
        next_after,
    })
}

#[derive(Serialize)]
pub struct TransferHistory {
    artifact_id: Uuid,
    representation_id: Uuid,
    situation_id: Uuid,
    received_via: Vec<Transfer>,
    truncated: bool,
}

pub async fn history(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    representation: Uuid,
) -> Result<TransferHistory, ArtifactError> {
    const MAX_TRANSFERS: i32 = 32;
    let mut tx = scoped(pool, workspace, true).await?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifact_representations
         WHERE (workspace_id,situation_id,artifact_id,representation_id)=($1,$2,$3,$4))",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(representation)
    .fetch_one(&mut *tx)
    .await?;
    if !visible {
        return Err(ArtifactError::Invisible);
    }
    let mut received_via = sqlx::query(
        "WITH RECURSIVE chain(situation_id,depth,visited) AS (
           SELECT $2::uuid,0,ARRAY[$2::uuid]
           UNION ALL
           SELECT t.source_situation_id,c.depth+1,c.visited||t.source_situation_id
           FROM chain c JOIN niccolo.artifact_representation_transfers t
             ON (t.workspace_id,t.target_situation_id,t.representation_id,t.artifact_id)
               =($1,c.situation_id,$4,$3)
           WHERE c.depth<$5 AND NOT(t.source_situation_id=ANY(c.visited))
         )
         SELECT t.transfer_id,t.source_situation_id,t.target_situation_id,t.representation_id,
                t.artifact_id,t.note,t.recorded_by,t.recorded_at::text
         FROM chain c JOIN niccolo.artifact_representation_transfers t
           ON (t.workspace_id,t.target_situation_id,t.representation_id,t.artifact_id)
             =($1,c.situation_id,$4,$3)
         WHERE c.depth<$5 AND NOT(t.source_situation_id=ANY(c.visited))
         ORDER BY c.depth",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(representation)
    .bind(MAX_TRANSFERS + 1)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(decode_transfer)
    .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let truncated = received_via.len() > MAX_TRANSFERS as usize;
    received_via.truncate(MAX_TRANSFERS as usize);
    Ok(TransferHistory {
        artifact_id: artifact,
        representation_id: representation,
        situation_id: situation,
        received_via,
        truncated,
    })
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    target: Uuid,
    transfer_id: Uuid,
) -> Result<Transfer, ArtifactError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let transfer = find(&mut tx, workspace, target, transfer_id)
        .await?
        .ok_or(ArtifactError::Invisible)?;
    tx.commit().await?;
    Ok(transfer)
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    target: Uuid,
    transfer_id: Uuid,
    actor: Uuid,
    input: Input,
) -> Result<(Transfer, bool), ArtifactError> {
    let note = input.note.trim();
    let source = input.source_situation_id;
    let representation = input.source_representation_id;
    if target == source || transfer_id.is_nil() || !valid_text(note, 4096) {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    // Serialize receiving the same representation against the target revision.
    lock_situation(&mut tx, workspace, target).await?;
    if let Some(stored) = find(&mut tx, workspace, target, transfer_id).await? {
        if stored.source_situation_id != source
            || stored.representation_id != representation
            || stored.note != note
            || stored.recorded_by != actor
        {
            return Err(ArtifactError::Conflict);
        }
        tx.commit().await?;
        return Ok((stored, false));
    }
    let artifact: Uuid = sqlx::query_scalar(
        "SELECT artifact_id FROM niccolo.situation_artifact_representations
         WHERE workspace_id=$1 AND situation_id=$2 AND representation_id=$3",
    )
    .bind(workspace)
    .bind(source)
    .bind(representation)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ArtifactError::Invisible)?;
    sqlx::query(
        "INSERT INTO niccolo.situation_artifacts
           (workspace_id,situation_id,artifact_id,added_by_principal_id)
         VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(target)
    .bind(artifact)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    let inserted = sqlx::query(
        "INSERT INTO niccolo.situation_artifact_representations
           (workspace_id,situation_id,artifact_id,representation_id,representation_type,
            producer_type,producer_label,production_method,scope_locator,content,
            completeness_status,epistemic_qualification,limitations,source_attribution,recorded_by_principal_id)
         SELECT workspace_id,$2,artifact_id,representation_id,representation_type,
                producer_type,producer_label,production_method,scope_locator,content,
                completeness_status,epistemic_qualification,limitations,source_attribution,$5
         FROM niccolo.situation_artifact_representations
         WHERE workspace_id=$1 AND situation_id=$3 AND representation_id=$4
         ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(target)
    .bind(source)
    .bind(representation)
    .bind(actor)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted != 1 {
        return Err(ArtifactError::Conflict);
    }
    sqlx::query(
        "INSERT INTO niccolo.artifact_representation_transfers
           (workspace_id,target_situation_id,transfer_id,source_situation_id,
            representation_id,artifact_id,note,recorded_by)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(workspace)
    .bind(target)
    .bind(transfer_id)
    .bind(source)
    .bind(representation)
    .bind(artifact)
    .bind(note)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    checkpoint(
        &mut tx,
        workspace,
        target,
        actor,
        "ARTIFACT_REPRESENTATION_ADDED",
    )
    .await?;
    let transfer = find(&mut tx, workspace, target, transfer_id)
        .await?
        .ok_or(ArtifactError::Invisible)?;
    tx.commit().await?;
    Ok((transfer, true))
}
