//! Attributed revisions to declared relationships between externally held materials.
use super::{ArtifactError, scoped};
use crate::epistemic_workbench::public_prominence::calendar_date;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    known_through: Option<String>,
}

#[derive(Serialize)]
pub struct History {
    relationship_id: Uuid,
    subject_artifact_id: Uuid,
    object_artifact_id: Uuid,
    subject_representation_id: Option<Uuid>,
    object_representation_id: Option<Uuid>,
    relationship_type: String,
    qualification: Option<String>,
    recorded_by: Uuid,
    recorded_at: String,
    active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    withdrawal: Option<Withdrawal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaces_relationship_id: Option<Uuid>,
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    query: Lookup,
) -> Result<History, ArtifactError> {
    if query
        .known_through
        .as_deref()
        .is_some_and(|date| !calendar_date(date))
    {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let row: Option<super::RelationshipRow> = sqlx::query_as(
        "SELECT relationship_id,subject_artifact_id,object_artifact_id,
                subject_representation_id,object_representation_id,relationship_type,
                qualification,recorded_by_principal_id,
                to_char(recorded_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM niccolo.situation_artifact_relationships
         WHERE (workspace_id,situation_id,relationship_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .fetch_optional(&mut *tx)
    .await?;
    let (
        relationship_id,
        subject_artifact_id,
        object_artifact_id,
        subject_representation_id,
        object_representation_id,
        relationship_type,
        qualification,
        recorded_by,
        recorded_at,
    ) = row.ok_or(ArtifactError::Invisible)?;
    let withdrawal = load_withdrawal(&mut tx, workspace, situation, relationship)
        .await?
        .filter(|entry| {
            query
                .known_through
                .as_ref()
                .is_none_or(|cutoff| entry.available_on <= *cutoff)
        });
    let predecessor: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT relationship_id,to_char(available_on,'YYYY-MM-DD')
         FROM niccolo.artifact_relationship_withdrawals
         WHERE (workspace_id,situation_id,replacement_relationship_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .fetch_optional(&mut *tx)
    .await?;
    let replaces_relationship_id = if let Some((id, available_on)) = predecessor {
        if query
            .known_through
            .as_ref()
            .is_some_and(|cutoff| available_on > *cutoff)
        {
            return Err(ArtifactError::Invisible);
        }
        Some(id)
    } else {
        None
    };
    tx.commit().await?;
    Ok(History {
        relationship_id,
        subject_artifact_id,
        object_artifact_id,
        subject_representation_id,
        object_representation_id,
        relationship_type,
        qualification,
        recorded_by,
        recorded_at,
        active: withdrawal.is_none(),
        withdrawal,
        replaces_relationship_id,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithdrawalInput {
    available_on: String,
    rationale: String,
}

#[derive(Serialize)]
pub struct Withdrawal {
    pub available_on: String,
    pub rationale: String,
    pub recorded_by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement_relationship_id: Option<Uuid>,
}

async fn load_withdrawal(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
) -> Result<Option<Withdrawal>, ArtifactError> {
    let row: Option<(String, String, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT to_char(available_on,'YYYY-MM-DD'),rationale,recorded_by,replacement_relationship_id
         FROM niccolo.artifact_relationship_withdrawals
         WHERE (workspace_id,situation_id,relationship_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(
        |(available_on, rationale, recorded_by, replacement_relationship_id)| Withdrawal {
            available_on,
            rationale,
            recorded_by,
            replacement_relationship_id,
        },
    ))
}

pub async fn withdraw(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    author: Uuid,
    input: WithdrawalInput,
) -> Result<bool, ArtifactError> {
    let mut tx = scoped(pool, workspace, false).await?;
    let created = withdraw_in(
        &mut tx,
        workspace,
        situation,
        relationship,
        author,
        &input,
        None,
    )
    .await?;
    if created {
        super::checkpoint(
            &mut tx,
            workspace,
            situation,
            author,
            "ARTIFACT_RELATIONSHIP_WITHDRAWN",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(created)
}

async fn withdraw_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    author: Uuid,
    input: &WithdrawalInput,
    replacement: Option<Uuid>,
) -> Result<bool, ArtifactError> {
    let rationale = input.rationale.trim();
    if !calendar_date(&input.available_on)
        || rationale.is_empty()
        || rationale.len() > 4096
        || rationale.contains('\0')
    {
        return Err(ArtifactError::Invalid);
    }
    let inserted = sqlx::query(
        "INSERT INTO niccolo.artifact_relationship_withdrawals
          (workspace_id,situation_id,relationship_id,available_on,rationale,recorded_by,replacement_relationship_id)
         SELECT $1,$2,$3,$4::text::date,$5,$6,$7
         WHERE EXISTS(SELECT 1 FROM niccolo.situation_artifact_relationships
           WHERE (workspace_id,situation_id,relationship_id,recorded_by_principal_id)=($1,$2,$3,$6))
         ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .bind(&input.available_on)
    .bind(rationale)
    .bind(author).bind(replacement)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        let prior = load_withdrawal(tx, workspace, situation, relationship)
            .await?
            .filter(|entry| entry.recorded_by == author)
            .ok_or(ArtifactError::Invisible)?;
        if prior.available_on != input.available_on
            || prior.rationale != rationale
            || prior.replacement_relationship_id != replacement
        {
            return Err(ArtifactError::Conflict);
        }
    }
    Ok(inserted)
}

pub async fn correct(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    replacement: super::ArtifactRelationshipInput,
    scope: super::ArtifactRelationshipScope,
    withdrawal: WithdrawalInput,
) -> Result<bool, ArtifactError> {
    let author = replacement.recorded_by;
    let replacement_id = replacement.relationship_id;
    if relationship == replacement_id || replacement_id.is_nil() {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    let created =
        super::record_scoped_relationship_in(&mut tx, workspace, situation, &replacement, scope)
            .await?;
    let withdrew = withdraw_in(
        &mut tx,
        workspace,
        situation,
        relationship,
        author,
        &withdrawal,
        Some(replacement_id),
    )
    .await?;
    if withdrew != created {
        return Err(ArtifactError::Conflict);
    }
    if created {
        super::checkpoint(
            &mut tx,
            workspace,
            situation,
            author,
            "ARTIFACT_RELATIONSHIP_CORRECTED",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(created)
}
