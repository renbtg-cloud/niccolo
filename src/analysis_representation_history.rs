//! Trace an attributed artifact passage through immutable analysis inputs.
use crate::epistemic_workbench::GroundingRouteRef;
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
    grounded: Option<bool>,
    common_origin: Option<bool>,
    cited: Option<bool>,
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
    ground_routes: Vec<GroundRoute>,
    has_published_output: bool,
    common_origin_conclusion_ids: Vec<Uuid>,
}

#[derive(Deserialize, Serialize)]
struct GroundRoute {
    #[serde(flatten)]
    route: GroundingRouteRef,
    conclusion_object_id: Uuid,
    ground_object_ids: Vec<Uuid>,
    cited_claim_ids: Vec<Uuid>,
}

type HistoryRow = (Uuid, i64, String, String, bool, Vec<Uuid>);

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
        "SELECT s.analysis_id,s.input_revision,s.created_at::text,ground.routes::text,o.analysis_id IS NOT NULL,origin.conclusion_ids
         FROM niccolo.situation_revision_artifact_representations sr
         JOIN niccolo.situation_analysis_snapshots s
           ON (s.workspace_id,s.situation_id,s.input_revision)=(sr.workspace_id,sr.situation_id,sr.revision)
         LEFT JOIN niccolo.situation_analysis_outputs o
           ON (o.workspace_id,o.situation_id,o.analysis_id)=(s.workspace_id,s.situation_id,s.analysis_id)
         LEFT JOIN LATERAL (
           SELECT COALESCE(jsonb_agg(jsonb_build_object(
             'argument_id',r.argument_id,'grounding_set_id',r.grounding_set_id,
             'conclusion_object_id',r.conclusion_object_id,'ground_object_ids',members.object_ids,
             'cited_claim_ids',ARRAY(SELECT DISTINCT link.claim_id
               FROM jsonb_to_recordset(o.workbench_support_links) AS link(claim_id uuid,argument_id uuid,grounding_set_id uuid)
               WHERE (link.argument_id,link.grounding_set_id)=(r.argument_id,r.grounding_set_id)
               ORDER BY link.claim_id)
           ) ORDER BY r.argument_id,r.grounding_set_id),'[]'::jsonb) AS routes
           FROM jsonb_to_recordset(s.workbench_support_basis->'routes') AS r(
             argument_id uuid,grounding_set_id uuid,conclusion_object_id uuid,grounds jsonb)
           CROSS JOIN LATERAL (
             SELECT ARRAY(SELECT DISTINCT g.object_id
               FROM jsonb_to_recordset(r.grounds) AS g(object_id uuid,artifact_representation_ids jsonb)
               WHERE g.object_id IS NOT NULL AND g.artifact_representation_ids @> jsonb_build_array(sr.representation_id)
               ORDER BY g.object_id) AS object_ids
           ) members
           WHERE cardinality(members.object_ids)>0
         ) ground ON true
         LEFT JOIN LATERAL (
           SELECT ARRAY(SELECT DISTINCT shared.conclusion_object_id
             FROM jsonb_to_recordset(s.workbench_support_basis->'shared_artifact_origins') AS shared(
               conclusion_object_id uuid,source_artifact_id uuid,source_representation_id uuid)
             WHERE (shared.source_artifact_id,shared.source_representation_id)=(sr.artifact_id,sr.representation_id)
             ORDER BY shared.conclusion_object_id) AS conclusion_ids
         ) origin ON true
         WHERE sr.workspace_id=",
    );
    sql.push_bind(workspace)
        .push(" AND sr.situation_id=")
        .push_bind(situation)
        .push(" AND sr.artifact_id=")
        .push_bind(artifact_id)
        .push(" AND sr.representation_id=")
        .push_bind(representation_id);
    if let Some(grounded) = query.grounded {
        sql.push(" AND (jsonb_array_length(ground.routes)>0)=")
            .push_bind(grounded);
    }
    if let Some(origin) = query.common_origin {
        sql.push(" AND (cardinality(origin.conclusion_ids)>0)=")
            .push_bind(origin);
    }
    if let Some(cited) = query.cited {
        sql.push(
            " AND EXISTS (SELECT 1 FROM jsonb_array_elements(ground.routes) r
                                WHERE jsonb_array_length(r->'cited_claim_ids')>0)=",
        )
        .push_bind(cited);
    }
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
        .map(
            |(
                analysis_id,
                input_revision,
                frozen_at,
                grounds,
                has_published_output,
                common_origin_conclusion_ids,
            )| {
                Ok::<_, sqlx::Error>(HistoryEntry {
                    analysis_id,
                    input_revision,
                    frozen_at,
                    has_published_output,
                    common_origin_conclusion_ids,
                    ground_routes: serde_json::from_str(&grounds)
                        .map_err(|e| sqlx::Error::Decode(e.into()))?,
                })
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    Ok(HistoryPage {
        artifact_id,
        representation_id,
        records,
        next_before,
    })
}
