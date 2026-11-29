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
    #[serde(skip_serializing_if = "Option::is_none")]
    introduced_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    available_on: Option<String>,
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
    let (replaces_relationship_id, available_on): (Option<Uuid>, Option<String>) = sqlx::query_as(
        "SELECT w.relationship_id,to_char(COALESCE(w.available_on,r.available_on),'YYYY-MM-DD')
         FROM niccolo.situation_artifact_relationships r
         LEFT JOIN niccolo.artifact_relationship_withdrawals w
           ON (w.workspace_id,w.situation_id,w.replacement_relationship_id)=
              (r.workspace_id,r.situation_id,r.relationship_id)
         WHERE (r.workspace_id,r.situation_id,r.relationship_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .fetch_one(&mut *tx)
    .await?;
    if query
        .known_through
        .as_ref()
        .zip(available_on.as_ref())
        .is_some_and(|(cutoff, day)| day > cutoff)
    {
        return Err(ArtifactError::Invisible);
    }
    let introduced_on = replaces_relationship_id.and(available_on.clone());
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
        introduced_on,
        available_on,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithdrawalInput {
    available_on: String,
    rationale: String,
}

impl WithdrawalInput {
    pub(crate) fn available_on(&self) -> &str {
        &self.available_on
    }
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
    validate_withdrawal(&mut tx, workspace, situation, relationship, author, &input).await?;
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

async fn validate_withdrawal(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    author: Uuid,
    input: &WithdrawalInput,
) -> Result<(), ArtifactError> {
    let rationale = input.rationale.trim();
    if !calendar_date(&input.available_on)
        || rationale.is_empty()
        || rationale.len() > 4096
        || rationale.contains('\0')
    {
        return Err(ArtifactError::Invalid);
    }
    let introduced: Option<String> = sqlx::query_scalar(
        "SELECT to_char(COALESCE(w.available_on,r.available_on),'YYYY-MM-DD')
         FROM niccolo.situation_artifact_relationships r
         LEFT JOIN niccolo.artifact_relationship_withdrawals w
           ON (w.workspace_id,w.situation_id,w.replacement_relationship_id)=
              (r.workspace_id,r.situation_id,r.relationship_id)
         WHERE (r.workspace_id,r.situation_id,r.relationship_id,r.recorded_by_principal_id)=($1,$2,$3,$4)",
    ).bind(workspace).bind(situation).bind(relationship).bind(author)
      .fetch_optional(&mut **tx).await?.ok_or(ArtifactError::Invisible)?;
    if introduced
        .as_ref()
        .is_some_and(|day| input.available_on < *day)
    {
        return Err(ArtifactError::Invalid);
    }
    Ok(())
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
    let inserted = sqlx::query(
        "INSERT INTO niccolo.artifact_relationship_withdrawals
          (workspace_id,situation_id,relationship_id,available_on,rationale,recorded_by,replacement_relationship_id)
         VALUES ($1,$2,$3,$4::text::date,$5,$6,$7)
         ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .bind(&input.available_on)
    .bind(input.rationale.trim())
    .bind(author).bind(replacement)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !inserted {
        verify_withdrawal_replay(tx, workspace, situation, relationship, author, input, replacement).await?;
    }
    Ok(inserted)
}

async fn verify_withdrawal_replay(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    author: Uuid,
    input: &WithdrawalInput,
    replacement: Option<Uuid>,
) -> Result<(), ArtifactError> {
    let prior = load_withdrawal(tx, workspace, situation, relationship).await?;
    if prior.is_some_and(|prior| {
        prior.recorded_by == author
            && prior.available_on == input.available_on
            && prior.rationale == input.rationale.trim()
            && prior.replacement_relationship_id == replacement
    }) {
        Ok(())
    } else {
        Err(ArtifactError::Conflict)
    }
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
    validate_withdrawal(&mut tx, workspace, situation, relationship, author, &withdrawal).await?;
    let created =
        super::record_scoped_relationship_in(&mut tx, workspace, situation, &replacement, scope, None)
            .await?;
    if !created {
        verify_withdrawal_replay(
            &mut tx, workspace, situation, relationship, author, &withdrawal, Some(replacement_id),
        )
        .await?;
        tx.commit().await?;
        return Ok(false);
    }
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
    if !withdrew {
        return Err(ArtifactError::Conflict);
    }
    super::checkpoint(
        &mut tx,
        workspace,
        situation,
        author,
        "ARTIFACT_RELATIONSHIP_CORRECTED",
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

#[derive(Serialize)]
pub struct Lineage {
    relationship_id: Uuid,
    predecessors: Vec<Transition>,
    successors: Vec<Transition>,
    truncated: bool,
    predecessors_truncated: bool,
    successors_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal_withdrawal: Option<TerminalWithdrawal>,
}

#[derive(Serialize)]
struct TerminalWithdrawal {
    relationship_id: Uuid,
    #[serde(flatten)]
    withdrawal: Withdrawal,
}

#[derive(Serialize)]
struct Transition {
    prior_relationship_id: Uuid,
    next_relationship_id: Uuid,
    available_on: String,
    rationale: String,
    recorded_by: Uuid,
}

pub async fn lineage(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    relationship: Uuid,
    query: Lookup,
) -> Result<Lineage, ArtifactError> {
    if query
        .known_through
        .as_deref()
        .is_some_and(|date| !calendar_date(date))
    {
        return Err(ArtifactError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifact_relationships r
         WHERE (r.workspace_id,r.situation_id,r.relationship_id)=($1,$2,$3)
           AND ($4::text IS NULL OR r.available_on IS NULL OR r.available_on <= $4::text::date)
           AND NOT EXISTS(
             SELECT 1 FROM niccolo.artifact_relationship_withdrawals w
             WHERE (w.workspace_id,w.situation_id,w.replacement_relationship_id)=($1,$2,$3)
               AND $4::text IS NOT NULL AND w.available_on>$4::text::date
           ))",
    )
    .bind(workspace)
    .bind(situation)
    .bind(relationship)
    .bind(&query.known_through)
    .fetch_one(&mut *tx)
    .await?;
    if !visible {
        return Err(ArtifactError::Invisible);
    }
    const MAX_DEPTH: i32 = 32;
    let rows:Vec<(bool,i32,Uuid,Uuid,String,String,Uuid)>=sqlx::query_as(
        "WITH RECURSIVE chain(backward,depth,cursor,visited) AS (
           SELECT backward,0,$3::uuid,ARRAY[$3::uuid] FROM (VALUES (false),(true)) directions(backward)
           UNION ALL
           SELECT c.backward,c.depth+1,
                  CASE WHEN c.backward THEN w.relationship_id ELSE w.replacement_relationship_id END,
                  c.visited || CASE WHEN c.backward THEN w.relationship_id ELSE w.replacement_relationship_id END
           FROM chain c
           JOIN niccolo.artifact_relationship_withdrawals w ON (w.workspace_id,w.situation_id)=($1,$2)
            AND CASE WHEN c.backward THEN w.replacement_relationship_id=c.cursor ELSE w.relationship_id=c.cursor END
           WHERE c.depth<$5 AND w.replacement_relationship_id IS NOT NULL
             AND ($4::text IS NULL OR w.available_on <= $4::text::date)
             AND NOT (CASE WHEN c.backward THEN w.relationship_id ELSE w.replacement_relationship_id END = ANY(c.visited))
         )
         SELECT c.backward,c.depth,w.relationship_id,w.replacement_relationship_id,
                to_char(w.available_on,'YYYY-MM-DD'),w.rationale,w.recorded_by
         FROM chain c JOIN niccolo.artifact_relationship_withdrawals w ON (w.workspace_id,w.situation_id)=($1,$2)
           AND CASE WHEN c.backward THEN w.relationship_id=c.cursor ELSE w.replacement_relationship_id=c.cursor END
         WHERE c.depth>0
         ORDER BY c.backward,c.depth",
    ).bind(workspace).bind(situation).bind(relationship).bind(&query.known_through).bind(MAX_DEPTH+1)
      .fetch_all(&mut *tx).await?;
    let mut predecessors = Vec::new();
    let mut successors = Vec::new();
    let mut predecessors_truncated = false;
    let mut successors_truncated = false;
    for (
        backward,
        depth,
        prior_relationship_id,
        next_relationship_id,
        available_on,
        rationale,
        recorded_by,
    ) in rows
    {
        if depth > MAX_DEPTH {
            if backward {
                predecessors_truncated = true;
            } else {
                successors_truncated = true;
            }
            continue;
        }
        let transitions = if backward {
            &mut predecessors
        } else {
            &mut successors
        };
        transitions.push(Transition {
            prior_relationship_id,
            next_relationship_id,
            available_on,
            rationale,
            recorded_by,
        });
    }
    let terminal_withdrawal = if successors_truncated {
        None
    } else {
        let terminal = successors
            .last()
            .map_or(relationship, |item| item.next_relationship_id);
        load_withdrawal(&mut tx, workspace, situation, terminal)
            .await?
            .filter(|entry| {
                entry.replacement_relationship_id.is_none()
                    && query
                        .known_through
                        .as_ref()
                        .is_none_or(|cutoff| entry.available_on <= *cutoff)
            })
            .map(|withdrawal| TerminalWithdrawal {
                relationship_id: terminal,
                withdrawal,
            })
    };
    tx.commit().await?;
    Ok(Lineage {
        relationship_id: relationship,
        predecessors,
        successors,
        truncated: predecessors_truncated || successors_truncated,
        predecessors_truncated,
        successors_truncated,
        terminal_withdrawal,
    })
}
