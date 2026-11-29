//! Discovery of relationship assertions attached to an artifact in a Situation.
use super::relationship_history::Withdrawal;
use super::{ArtifactError, ArtifactRelationshipView, RelationshipRow, one_line, scoped};
use crate::epistemic_workbench::public_prominence::calendar_date;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool, Row};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    after: Option<Uuid>,
    limit: Option<u16>,
    known_through: Option<String>,
    direction: Option<Direction>,
    relationship_type: Option<String>,
    representation_id: Option<Uuid>,
    state: Option<State>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Subject,
    Object,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    #[default]
    Active,
    Withdrawn,
    All,
}

#[derive(Serialize)]
struct Record {
    #[serde(flatten)]
    relationship: ArtifactRelationshipView,
    active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    withdrawal: Option<Withdrawal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    available_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaces_relationship_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct Page {
    records: Vec<Record>,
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
        || query
            .known_through
            .as_deref()
            .is_some_and(|day| !calendar_date(day))
        || query
            .relationship_type
            .as_deref()
            .is_some_and(|kind| !one_line(kind, 128))
    {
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

    if let Some(representation) = query.representation_id {
        let represented: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifact_representations
             WHERE (workspace_id,situation_id,artifact_id,representation_id)=($1,$2,$3,$4))",
        )
        .bind(workspace)
        .bind(situation)
        .bind(artifact)
        .bind(representation)
        .fetch_one(&mut *tx)
        .await?;
        if !represented {
            return Err(ArtifactError::Invisible);
        }
    }

    let rows = sqlx::query(
        "SELECT r.relationship_id,r.subject_artifact_id,r.object_artifact_id,
                r.subject_representation_id,r.object_representation_id,r.relationship_type,
                r.qualification,r.recorded_by_principal_id,r.recorded_at::text,
                w.relationship_id IS NULL AS active,
                to_char(w.available_on,'YYYY-MM-DD') AS withdrawn_on,
                w.rationale AS withdrawal_rationale,w.recorded_by AS withdrawal_recorder,
                w.replacement_relationship_id,
                to_char(COALESCE(p.available_on,r.available_on),'YYYY-MM-DD') AS available_on,
                p.relationship_id AS replaces_relationship_id
         FROM niccolo.situation_artifact_relationships r
         LEFT JOIN niccolo.artifact_relationship_withdrawals w
           ON (w.workspace_id,w.situation_id,w.relationship_id) =
              (r.workspace_id,r.situation_id,r.relationship_id)
              AND ($6::text IS NULL OR w.available_on <= $6::text::date)
         LEFT JOIN niccolo.artifact_relationship_withdrawals p
           ON (p.workspace_id,p.situation_id,p.replacement_relationship_id) =
              (r.workspace_id,r.situation_id,r.relationship_id)
         WHERE (r.workspace_id,r.situation_id)=($1,$2)
           AND ((r.subject_artifact_id=$3 AND $7::text IS DISTINCT FROM 'object'
                 AND ($9::uuid IS NULL OR r.subject_representation_id=$9))
             OR (r.object_artifact_id=$3 AND $7::text IS DISTINCT FROM 'subject'
                 AND ($9::uuid IS NULL OR r.object_representation_id=$9)))
           AND ($4::uuid IS NULL OR r.relationship_id > $4)
           AND ($8::text IS NULL OR r.relationship_type=$8)
           AND ($6::text IS NULL
             OR COALESCE(p.available_on,r.available_on) IS NULL
             OR COALESCE(p.available_on,r.available_on) <= $6::text::date)
           AND ($10::boolean IS NULL OR (w.relationship_id IS NULL)=$10)
         ORDER BY r.relationship_id LIMIT $5",
    )
    .bind(workspace)
    .bind(situation)
    .bind(artifact)
    .bind(query.after)
    .bind(i64::from(limit) + 1)
    .bind(query.known_through)
    .bind(query.direction.map(|direction| match direction {
        Direction::Subject => "subject",
        Direction::Object => "object",
    }))
    .bind(query.relationship_type)
    .bind(query.representation_id)
    .bind(match query.state.unwrap_or_default() {
        State::Active => Some(true),
        State::Withdrawn => Some(false),
        State::All => None,
    })
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut records = rows
        .into_iter()
        .map(|row| {
            Ok(Record {
                relationship: RelationshipRow::from_row(&row)?.into(),
                active: row.try_get("active")?,
                available_on: row.try_get("available_on")?,
                replaces_relationship_id: row.try_get("replaces_relationship_id")?,
                withdrawal: match row.try_get::<Option<String>, _>("withdrawn_on")? {
                    Some(available_on) => Some(Withdrawal {
                        available_on,
                        rationale: row.try_get("withdrawal_rationale")?,
                        recorded_by: row.try_get("withdrawal_recorder")?,
                        replacement_relationship_id: row.try_get("replacement_relationship_id")?,
                    }),
                    None => None,
                },
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records
            .last()
            .map(|record| record.relationship.relationship_id)
    } else {
        None
    };
    Ok(Page {
        records,
        next_after,
    })
}
