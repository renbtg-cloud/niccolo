//! Locate frozen analyses that recorded a particular authored support route.
use crate::{
    analysis_workbench_support::RouteDisposition,
    epistemic_workbench::{GroundingRouteRef, WorkbenchError, scoped},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    limit: Option<u16>,
    before: Option<Uuid>,
    cited: Option<bool>,
    suspended: Option<bool>,
    decision_event_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct HistoryPage {
    pub route: GroundingRouteRef,
    pub records: Vec<HistoryEntry>,
    pub next_before: Option<Uuid>,
}

#[derive(Serialize)]
pub struct HistoryEntry {
    pub analysis_id: Uuid,
    pub input_revision: i64,
    pub frozen_at: String,
    pub disposition: RouteDisposition,
    pub frozen_decision_event_id: Option<Uuid>,
    pub grounds_truncated: bool,
    pub has_published_output: bool,
    pub cited_claim_ids: Vec<Uuid>,
}

type HistoryRow = (
    Uuid,
    i64,
    String,
    Option<Uuid>,
    Option<Uuid>,
    bool,
    bool,
    Vec<Uuid>,
);

pub(crate) async fn archive_cursor(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    cursor: Option<Uuid>,
) -> Result<Option<(Uuid, String)>, WorkbenchError> {
    let Some(id) = cursor else {
        return Ok(None);
    };
    let time = sqlx::query_scalar(
        "SELECT created_at::text FROM niccolo.situation_analysis_snapshots
         WHERE (workspace_id,situation_id,analysis_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(WorkbenchError::Invisible)?;
    Ok(Some((id, time)))
}

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    route: GroundingRouteRef,
    query: HistoryQuery,
) -> Result<HistoryPage, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS (
           SELECT 1 FROM niccolo.epistemic_arguments a
           JOIN niccolo.epistemic_grounding_sets g USING (workspace_id,argument_id)
           WHERE (a.workspace_id,a.situation_id,a.argument_id,g.grounding_set_id)=($1,$2,$3,$4)
             AND g.effect='SUPPORTS'
         )",
    )
    .bind(workspace)
    .bind(situation)
    .bind(route.argument_id)
    .bind(route.grounding_set_id)
    .fetch_one(&mut *tx)
    .await?;
    if !visible {
        return Err(WorkbenchError::Invisible);
    }
    let before = archive_cursor(&mut tx, workspace, situation, query.before).await?;
    let key = json!({"routes":[route]}).to_string();
    let mut sql = QueryBuilder::<Postgres>::new(
        "SELECT s.analysis_id,s.input_revision,s.created_at::text,r.suspended_by_decision_id,r.use_decision_id,r.grounds_truncated,
                o.analysis_id IS NOT NULL, ARRAY(
                  SELECT DISTINCT link.claim_id
                  FROM jsonb_to_recordset(o.workbench_support_links)
                    AS link(claim_id uuid,argument_id uuid,grounding_set_id uuid)
                  WHERE (link.argument_id,link.grounding_set_id)=(r.argument_id,r.grounding_set_id)
                  ORDER BY link.claim_id)
         FROM niccolo.situation_analysis_snapshots s
         LEFT JOIN niccolo.situation_analysis_outputs o USING (workspace_id,situation_id,analysis_id)
         CROSS JOIN LATERAL jsonb_to_recordset(s.workbench_support_basis->'routes') AS r(
           argument_id uuid,grounding_set_id uuid,suspended_by_decision_id uuid,
           use_decision_id uuid,grounds_truncated boolean)
         WHERE s.workspace_id=",
    );
    sql.push_bind(workspace)
        .push(" AND s.situation_id=")
        .push_bind(situation)
        .push(" AND s.workbench_support_basis IS NOT NULL AND s.workbench_support_basis @> ")
        .push_bind(key)
        .push("::jsonb")
        .push(" AND r.argument_id=")
        .push_bind(route.argument_id)
        .push(" AND r.grounding_set_id=")
        .push_bind(route.grounding_set_id);
    if let Some(cited) = query.cited {
        let citation = json!([route]).to_string();
        sql.push(" AND COALESCE(o.workbench_support_links @> ")
            .push_bind(citation)
            .push("::jsonb,false)=")
            .push_bind(cited);
    }
    if let Some(suspended) = query.suspended {
        sql.push(" AND (r.suspended_by_decision_id IS NOT NULL)=")
            .push_bind(suspended);
    }
    if let Some(decision) = query.decision_event_id {
        sql.push(" AND COALESCE(r.suspended_by_decision_id,r.use_decision_id)=")
            .push_bind(decision);
    }
    if let Some((cursor, before)) = before {
        sql.push(" AND (s.created_at,s.analysis_id)<(")
            .push_bind(before)
            .push("::timestamptz,")
            .push_bind(cursor)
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
        .map(
            |(
                analysis_id,
                input_revision,
                frozen_at,
                suspension,
                use_decision,
                grounds_truncated,
                has_published_output,
                cited_claim_ids,
            )| HistoryEntry {
                analysis_id,
                input_revision,
                frozen_at,
                frozen_decision_event_id: suspension.or(use_decision),
                grounds_truncated,
                has_published_output,
                cited_claim_ids,
                disposition: RouteDisposition::from_suspension(suspension.is_some()),
            },
        )
        .collect();
    Ok(HistoryPage {
        route,
        records,
        next_before,
    })
}
