//! Trace an attributed artifact passage through immutable analysis inputs.
use crate::{
    analysis_route_history::archive_cursor,
    epistemic_workbench::{WorkbenchError, scoped},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    limit: Option<u16>,
    before: Option<Uuid>,
}

#[derive(Serialize)]
pub struct HistoryPage {
    artifact_id: Uuid,
    representation_id: Uuid,
    records: Vec<HistoryEntry>,
    next_before: Option<Uuid>,
}

#[derive(Serialize)]
struct HistoryEntry {
    analysis_id: Uuid,
    input_revision: i64,
    frozen_at: String,
}

type HistoryRow = (Uuid, i64, String);

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact_id: Uuid,
    representation_id: Uuid,
    query: HistoryQuery,
) -> Result<HistoryPage, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM niccolo.situation_artifact_representations
            WHERE (workspace_id,situation_id,artifact_id,representation_id)=($1,$2,$3,$4)
         )",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact_id)
    .bind(representation_id)
    .fetch_one(&mut *tx)
    .await?;
    if !visible {
        return Err(WorkbenchError::Invisible);
    }
    let before = archive_cursor(&mut tx, workspace, situation, query.before).await?;
    let mut sql = QueryBuilder::<Postgres>::new(
        "SELECT s.analysis_id,s.input_revision,s.created_at::text
         FROM niccolo.situation_revision_artifact_representations sr
         JOIN niccolo.situation_analysis_snapshots s
           ON (s.workspace_id,s.situation_id,s.input_revision)=(sr.workspace_id,sr.situation_id,sr.revision)
         WHERE sr.workspace_id=",
    );
    sql.push_bind(workspace)
        .push(" AND sr.situation_id=")
        .push_bind(situation)
        .push(" AND sr.artifact_id=")
        .push_bind(artifact_id)
        .push(" AND sr.representation_id=")
        .push_bind(representation_id);
    if let Some((id, time)) = before {
        sql.push(" AND (s.created_at,s.analysis_id)<(")
            .push_bind(time)
            .push("::timestamptz,")
            .push_bind(id)
            .push(")");
    }
    sql.push(" ORDER BY s.created_at DESC,s.analysis_id DESC LIMIT ")
        .push_bind(i64::from(limit) + 1);
    let mut rows = sql
        .build_query_as::<HistoryRow>()
        .fetch_all(&mut *tx)
        .await?;
    let next_before = if rows.len() > usize::from(limit) {
        rows.pop();
        rows.last().map(|row| row.0)
    } else {
        None
    };
    tx.commit().await?;
    let records = rows
        .into_iter()
        .map(|(analysis_id, input_revision, frozen_at)| HistoryEntry {
            analysis_id,
            input_revision,
            frozen_at,
        })
        .collect();
    Ok(HistoryPage {
        artifact_id,
        representation_id,
        records,
        next_before,
    })
}
