//! Locate frozen analyses that recorded a particular authored support route.
use crate::{
    analysis_delta::RouteDisposition,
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
}

#[derive(Serialize)]
pub struct HistoryPage {
    pub route: GroundingRouteRef,
    pub records: Vec<HistoryEntry>,
}

#[derive(Serialize)]
pub struct HistoryEntry {
    pub analysis_id: Uuid,
    pub input_revision: i64,
    pub frozen_at: String,
    pub disposition: RouteDisposition,
}

type HistoryRow = (Uuid, i64, String, Option<Uuid>);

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
    let key = json!({"routes":[route]}).to_string();
    let mut sql = QueryBuilder::<Postgres>::new(
        "SELECT s.analysis_id,s.input_revision,s.created_at::text,r.suspended_by_decision_id
         FROM niccolo.situation_analysis_snapshots s
         CROSS JOIN LATERAL jsonb_to_recordset(s.workbench_support_basis->'routes') AS r(
           argument_id uuid,grounding_set_id uuid,suspended_by_decision_id uuid)
         WHERE s.workspace_id=",
    );
    sql.push_bind(workspace)
        .push(" AND s.situation_id=")
        .push_bind(situation)
        .push(" AND s.workbench_support_basis @> ")
        .push_bind(key)
        .push("::jsonb")
        .push(" AND r.argument_id=")
        .push_bind(route.argument_id)
        .push(" AND r.grounding_set_id=")
        .push_bind(route.grounding_set_id);
    sql.push(" ORDER BY s.created_at DESC,s.analysis_id DESC LIMIT ")
        .push_bind(i64::from(limit));
    let rows = sql
        .build_query_as::<HistoryRow>()
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    let records = rows
        .into_iter()
        .map(
            |(analysis_id, input_revision, frozen_at, suspension)| HistoryEntry {
                analysis_id,
                input_revision,
                frozen_at,
                disposition: if suspension.is_some() {
                    RouteDisposition::Suspend
                } else {
                    RouteDisposition::Use
                },
            },
        )
        .collect();
    Ok(HistoryPage { route, records })
}
