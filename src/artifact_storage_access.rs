//! Attributed access declarations for external artifact locations.
use super::{
    AccessEventInput, ArtifactError, checkpoint, lock_situation, record_storage_access_event_in,
    scoped, valid_access_status, valid_optional,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    access_status: String,
    note: Option<String>,
}

async fn require_reference(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    reference: Uuid,
) -> Result<(), ArtifactError> {
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifacts sa
         JOIN niccolo.artifact_storage_references r USING(workspace_id,artifact_id)
         WHERE (sa.workspace_id,sa.situation_id,sa.artifact_id,r.storage_reference_id)=($1,$2,$3,$4))",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(reference)
    .fetch_one(&mut **tx)
    .await?;
    if visible {
        Ok(())
    } else {
        Err(ArtifactError::Invisible)
    }
}

pub struct Scope {
    pub workspace: Uuid,
    pub situation: Uuid,
    pub artifact: Uuid,
    pub reference: Uuid,
}

pub async fn record(
    pool: &PgPool,
    scope: Scope,
    event: Uuid,
    author: Uuid,
    input: Input,
) -> Result<bool, ArtifactError> {
    if event.is_nil()
        || !valid_access_status(&input.access_status)
        || !valid_optional(input.note.as_deref(), 4096, false)
    {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, scope.workspace, false).await?;
    lock_situation(&mut tx, scope.workspace, scope.situation).await?;
    require_reference(
        &mut tx,
        scope.workspace,
        scope.situation,
        scope.artifact,
        scope.reference,
    )
    .await?;
    let created = record_storage_access_event_in(
        &mut tx,
        scope.workspace,
        scope.artifact,
        scope.reference,
        &AccessEventInput {
            id: event,
            status: &input.access_status,
            note: input.note.as_deref(),
            recorded_by: author,
        },
    )
    .await?;
    if created {
        checkpoint(
            &mut tx,
            scope.workspace,
            scope.situation,
            author,
            "ARTIFACT_STORAGE_RECORDED",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(created)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    access_status: Option<String>,
    before: Option<Uuid>,
    limit: Option<u16>,
}

#[derive(Serialize)]
pub struct Event {
    access_event_id: Uuid,
    access_status: String,
    status_basis: String,
    note: Option<String>,
    recorded_by: Uuid,
    recorded_at: String,
}

#[derive(Serialize)]
pub struct Page {
    records: Vec<Event>,
    next_before: Option<Uuid>,
}

fn decode(row: sqlx::postgres::PgRow) -> Result<Event, sqlx::Error> {
    Ok(Event {
        access_event_id: row.try_get("access_event_id")?,
        access_status: row.try_get("access_status")?,
        status_basis: row.try_get("status_basis")?,
        note: row.try_get("note")?,
        recorded_by: row.try_get("recorded_by_principal_id")?,
        recorded_at: row.try_get("recorded_at")?,
    })
}

const COLUMNS: &str = "access_event_id,access_status,status_basis,note,recorded_by_principal_id,
    to_char(recorded_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS recorded_at";

pub async fn get(pool: &PgPool, scope: Scope, event: Uuid) -> Result<Event, ArtifactError> {
    let mut tx = scoped(pool, scope.workspace, true).await?;
    require_reference(
        &mut tx,
        scope.workspace,
        scope.situation,
        scope.artifact,
        scope.reference,
    )
    .await?;
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM niccolo.artifact_storage_access_events
         WHERE (workspace_id,artifact_id,storage_reference_id,access_event_id)=($1,$2,$3,$4)"
    ))
    .bind(scope.workspace)
    .bind(scope.artifact)
    .bind(scope.reference)
    .bind(event)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ArtifactError::Invisible)?;
    tx.commit().await?;
    Ok(decode(row)?)
}

pub async fn list(pool: &PgPool, scope: Scope, query: Query) -> Result<Page, ArtifactError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || query
            .access_status
            .as_deref()
            .is_some_and(|status| !valid_access_status(status))
    {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, scope.workspace, true).await?;
    require_reference(
        &mut tx,
        scope.workspace,
        scope.situation,
        scope.artifact,
        scope.reference,
    )
    .await?;
    let before: Option<i64> = if let Some(event) = query.before {
        Some(
            sqlx::query_scalar(
                "SELECT event_no FROM niccolo.artifact_storage_access_events
             WHERE (workspace_id,artifact_id,storage_reference_id,access_event_id)=($1,$2,$3,$4)",
            )
            .bind(scope.workspace)
            .bind(scope.artifact)
            .bind(scope.reference)
            .bind(event)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ArtifactError::Invisible)?,
        )
    } else {
        None
    };
    let mut records = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM niccolo.artifact_storage_access_events
         WHERE (workspace_id,artifact_id,storage_reference_id)=($1,$2,$3)
           AND ($4::bigint IS NULL OR event_no<$4)
           AND ($6::text IS NULL OR access_status=$6)
         ORDER BY event_no DESC LIMIT $5",
    ))
    .bind(scope.workspace)
    .bind(scope.artifact)
    .bind(scope.reference)
    .bind(before)
    .bind(i64::from(limit) + 1)
    .bind(query.access_status)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(decode)
    .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_before = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|entry| entry.access_event_id)
    } else {
        None
    };
    Ok(Page {
        records,
        next_before,
    })
}
