//! Attributed access declarations for external artifact locations.
use super::{
    AccessEventInput, ArtifactError, checkpoint, lock_situation, record_storage_access_event_in,
    scoped, valid_access_status, valid_optional,
};
use serde::Deserialize;
use sqlx::{PgPool, Postgres, Transaction};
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
