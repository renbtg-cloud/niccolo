//! Discovery of relationship assertions attached to an artifact in a Situation.
use super::{ArtifactError, ArtifactRelationshipView, RelationshipRow, scoped};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    after: Option<Uuid>,
    limit: Option<u16>,
}

#[derive(Serialize)]
pub struct Page {
    records: Vec<ArtifactRelationshipView>,
    next_after: Option<Uuid>,
}

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    artifact: Uuid,
    query: Query,
) -> Result<Page, ArtifactError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let attached: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifacts
         WHERE (workspace_id,situation_id,artifact_id)=($1,$2,$3))",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .fetch_one(&mut *tx)
    .await?;
    if !attached {
        return Err(ArtifactError::Invisible);
    }

    let rows: Vec<RelationshipRow> = sqlx::query_as(
        "SELECT r.relationship_id,r.subject_artifact_id,r.object_artifact_id,
                r.subject_representation_id,r.object_representation_id,r.relationship_type,
                r.qualification,r.recorded_by_principal_id,r.recorded_at::text
         FROM niccolo.situation_artifact_relationships r
         WHERE (r.workspace_id,r.situation_id)=($1,$2)
           AND $3 IN (r.subject_artifact_id,r.object_artifact_id)
           AND ($4::uuid IS NULL OR r.relationship_id > $4)
           AND NOT EXISTS (
             SELECT 1 FROM niccolo.artifact_relationship_withdrawals w
             WHERE (w.workspace_id,w.situation_id,w.relationship_id) =
                   (r.workspace_id,r.situation_id,r.relationship_id)
           )
         ORDER BY r.relationship_id LIMIT $5",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(query.after)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut records = rows
        .into_iter()
        .map(ArtifactRelationshipView::from)
        .collect::<Vec<_>>();
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|record| record.relationship_id)
    } else {
        None
    };
    Ok(Page { records, next_after })
}
