//! Bounded discovery of supplied representations belonging to an exact artifact.
use super::{ArtifactError, one_line, scoped};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    after: Option<Uuid>,
    limit: Option<u16>,
    representation_type: Option<String>,
    producer_type: Option<String>,
    completeness_status: Option<Completeness>,
    origin: Option<Origin>,
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Completeness {
    Complete,
    Partial,
    Unknown,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Origin {
    Local,
    Received,
}

#[derive(Serialize)]
struct Summary {
    representation_id: Uuid,
    representation_type: String,
    producer_type: String,
    producer_label: Option<String>,
    scope_locator: String,
    completeness_status: String,
    recorded_by: Uuid,
    recorded_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    transfer_origin: Option<TransferOrigin>,
}

#[derive(Serialize)]
struct TransferOrigin {
    transfer_id: Uuid,
    source_situation_id: Uuid,
}

#[derive(Serialize)]
pub struct Page {
    records: Vec<Summary>,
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
    if !(1..=100).contains(&limit)
        || [&query.representation_type, &query.producer_type]
            .into_iter()
            .flatten()
            .any(|entry| !one_line(entry, 128))
    {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let attached: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM niccolo.situation_artifacts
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
    let mut records = sqlx::query(
        "SELECT r.representation_id,r.representation_type,r.producer_type,r.producer_label,r.scope_locator,
                r.completeness_status,r.recorded_by_principal_id,r.recorded_at::text,
                t.transfer_id,t.source_situation_id
         FROM niccolo.situation_artifact_representations r
         LEFT JOIN niccolo.artifact_representation_transfers t
           ON (t.workspace_id,t.target_situation_id,t.artifact_id,t.representation_id)
             =(r.workspace_id,r.situation_id,r.artifact_id,r.representation_id)
         WHERE (r.workspace_id,r.situation_id,r.artifact_id)=($1,$2,$3)
           AND ($4::uuid IS NULL OR r.representation_id>$4)
           AND ($6::text IS NULL OR r.representation_type=$6)
           AND ($7::text IS NULL OR r.producer_type=$7)
           AND ($8::text IS NULL OR r.completeness_status=$8)
           AND ($9::boolean IS NULL OR (t.transfer_id IS NOT NULL)=$9)
         ORDER BY r.representation_id LIMIT $5",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(query.after)
    .bind(i64::from(limit) + 1)
    .bind(query.representation_type)
    .bind(query.producer_type)
    .bind(query.completeness_status.map(|status| match status {
        Completeness::Complete => "COMPLETE",
        Completeness::Partial => "PARTIAL",
        Completeness::Unknown => "UNKNOWN",
    }))
    .bind(query.origin.map(|origin| matches!(origin, Origin::Received)))
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|row| -> Result<_, sqlx::Error> {
        Ok(Summary {
            representation_id: row.try_get("representation_id")?,
            representation_type: row.try_get("representation_type")?,
            producer_type: row.try_get("producer_type")?,
            producer_label: row.try_get("producer_label")?,
            scope_locator: row.try_get("scope_locator")?,
            completeness_status: row.try_get("completeness_status")?,
            recorded_by: row.try_get("recorded_by_principal_id")?,
            recorded_at: row.try_get("recorded_at")?,
            transfer_origin: row.try_get::<Option<Uuid>, _>("transfer_id")?
                .map(|transfer_id| -> Result<_, sqlx::Error> {
                    Ok(TransferOrigin {
                        transfer_id,
                        source_situation_id: row.try_get("source_situation_id")?,
                    })
                }).transpose()?,
        })
    })
    .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|entry| entry.representation_id)
    } else {
        None
    };
    Ok(Page {
        records,
        next_after,
    })
}
