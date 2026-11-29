//! Immutable investigator-selected comparisons of reported exposure.
use super::{
    WorkbenchError, chronology_snapshot::result_sha256, scoped, shared_exposure, situation_visible,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Serialize)]
pub struct Snapshot {
    pub snapshot_id: Uuid,
    pub input: Value,
    pub result: Value,
    pub result_sha256: String,
    pub recorded_by: Uuid,
    pub recorded_at: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListQuery {
    conclusion_object_id: Option<Uuid>,
    source_representation_id: Option<Uuid>,
    exposure_record_id: Option<Uuid>,
    artifact_relationship_id: Option<Uuid>,
    after: Option<Uuid>,
    limit: Option<u16>,
}

#[derive(Serialize)]
struct Summary {
    snapshot_id: Uuid,
    conclusion_object_id: Uuid,
    known_through: String,
    possible_origin_count: i32,
    result_sha256: String,
    recorded_by: Uuid,
    recorded_at: String,
}

#[derive(Serialize)]
pub struct Page {
    records: Vec<Summary>,
    next_after: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DifferenceQuery {
    pub prior_snapshot_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecheckQuery {
    known_through: Option<String>,
}

#[derive(Serialize)]
pub struct Recheck {
    saved: Snapshot,
    current: Value,
    current_result_sha256: String,
    changes: Changes,
}

pub async fn recheck(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    snapshot: Uuid,
    query: RecheckQuery,
) -> Result<Recheck, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let saved = load(&mut tx, workspace, situation, snapshot)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    let mut input: shared_exposure::Input =
        serde_json::from_value(saved.input.clone()).map_err(json_error)?;
    if let Some(known_through) = query.known_through {
        if input
            .reviews
            .iter()
            .any(|review| review.known_through > known_through)
        {
            return Err(WorkbenchError::Invalid);
        }
        for review in &mut input.reviews {
            review.known_through.clone_from(&known_through);
        }
    }
    let comparison = shared_exposure::review_in(&mut tx, workspace, situation, &input).await?;
    tx.commit().await?;
    let current = serde_json::to_value(comparison).map_err(json_error)?;
    Ok(Recheck {
        changes: changes(&saved.result, &current)?,
        saved,
        current_result_sha256: result_sha256(&current)?,
        current,
    })
}

#[derive(Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
struct Origin {
    subject_actor_id: Uuid,
    source_representation_id: Uuid,
}

#[derive(Serialize)]
pub struct Changes {
    origins_added: Vec<Origin>,
    origins_removed: Vec<Origin>,
    origins_changed: Vec<Origin>,
    other_active_routes_added: Vec<super::GroundingRouteRef>,
    other_active_routes_removed: Vec<super::GroundingRouteRef>,
    witness_review_changes: Vec<WitnessReviewChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    relationship_status_changes: Vec<RelationshipChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    circular_relationships_added: Vec<Uuid>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    circular_relationships_removed: Vec<Uuid>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recorded_derivation_replacements: Vec<DerivationReplacement>,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RelationshipStatus {
    Active,
    Withdrawn,
    Unavailable,
}

#[derive(Serialize)]
struct RelationshipChange {
    relationship_id: Uuid,
    prior: Option<RelationshipStatus>,
    current: Option<RelationshipStatus>,
}

#[derive(Deserialize)]
struct SelectedRelationship {
    relationship_id: Uuid,
    withdrawal: Option<RecordedWithdrawal>,
}

#[derive(Deserialize)]
struct RecordedWithdrawal {
    replacement_relationship_id: Option<Uuid>,
}

#[derive(Serialize)]
struct DerivationReplacement {
    withdrawn_relationship_id: Uuid,
    replacement_relationship_id: Uuid,
}

fn selected_relationships(result: &Value) -> Result<Vec<SelectedRelationship>, WorkbenchError> {
    serde_json::from_value(result["selected_artifact_relationships"].clone()).map_err(json_error)
}

fn relationship_statuses(
    result: &Value,
) -> Result<BTreeMap<Uuid, RelationshipStatus>, WorkbenchError> {
    let links = selected_relationships(result)?;
    let mut statuses: BTreeMap<_, _> = links
        .into_iter()
        .map(|link| {
            (
                link.relationship_id,
                if link.withdrawal.is_some() {
                    RelationshipStatus::Withdrawn
                } else {
                    RelationshipStatus::Active
                },
            )
        })
        .collect();
    if let Some(value) = result.get("unavailable_artifact_relationship_ids") {
        let unavailable: Vec<Uuid> = serde_json::from_value(value.clone()).map_err(json_error)?;
        statuses.extend(
            unavailable
                .into_iter()
                .map(|id| (id, RelationshipStatus::Unavailable)),
        );
    }
    Ok(statuses)
}

#[derive(Deserialize, PartialEq, Serialize)]
struct ExposureBasis {
    record_id: Uuid,
}

#[derive(Deserialize, PartialEq, Serialize)]
struct WitnessBasis {
    witness_actor_id: Uuid,
    testimony_detail: super::detail_exposure::DetailSource,
    disposition: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    exposure: Option<ExposureBasis>,
}

#[derive(Serialize)]
struct WitnessReviewChange {
    witness_actor_id: Uuid,
    prior: Option<WitnessBasis>,
    current: Option<WitnessBasis>,
}

#[derive(Serialize)]
pub struct Difference {
    prior: Snapshot,
    current: Snapshot,
    changes: Changes,
}

pub(super) fn changes(prior: &Value, current: &Value) -> Result<Changes, WorkbenchError> {
    fn origins(result: &Value) -> Result<BTreeMap<Origin, Value>, WorkbenchError> {
        let list: Vec<Value> = serde_json::from_value(result["possible_shared_origins"].clone())
            .map_err(json_error)?;
        list.into_iter()
            .map(|mut origin| {
                let key = serde_json::from_value(origin.clone()).map_err(json_error)?;
                if let Some(participants) =
                    origin.get_mut("participants").and_then(Value::as_array_mut)
                {
                    participants.sort_by(|a, b| {
                        a["witness_actor_id"]
                            .as_str()
                            .cmp(&b["witness_actor_id"].as_str())
                    });
                }
                Ok((key, origin))
            })
            .collect()
    }
    let earlier = origins(prior)?;
    let later = origins(current)?;
    let old_routes: BTreeSet<super::GroundingRouteRef> =
        serde_json::from_value(prior["other_active_supporting_routes"].clone())
            .map_err(json_error)?;
    let new_routes: BTreeSet<super::GroundingRouteRef> =
        serde_json::from_value(current["other_active_supporting_routes"].clone())
            .map_err(json_error)?;
    let mut origins_added = Vec::new();
    let mut origins_changed = Vec::new();
    let origins_removed = earlier
        .keys()
        .filter(|origin| !later.contains_key(*origin))
        .map(|origin| Origin {
            subject_actor_id: origin.subject_actor_id,
            source_representation_id: origin.source_representation_id,
        })
        .collect();
    for (origin, value) in later {
        match earlier.get(&origin) {
            None => origins_added.push(origin),
            Some(old) if old != &value => origins_changed.push(origin),
            Some(_) => (),
        }
    }
    let witness_basis = |result: &Value| -> Result<BTreeMap<Uuid, WitnessBasis>, WorkbenchError> {
        let reviews: Vec<WitnessBasis> =
            serde_json::from_value(result["reviews"].clone()).map_err(json_error)?;
        Ok(reviews
            .into_iter()
            .map(|review| (review.witness_actor_id, review))
            .collect())
    };
    let mut prior_witnesses = witness_basis(prior)?;
    let mut current_witnesses = witness_basis(current)?;
    let witness_ids: BTreeSet<_> = prior_witnesses
        .keys()
        .chain(current_witnesses.keys())
        .copied()
        .collect();
    let witness_review_changes = witness_ids
        .into_iter()
        .filter_map(|witness_actor_id| {
            let prior = prior_witnesses.remove(&witness_actor_id);
            let current = current_witnesses.remove(&witness_actor_id);
            (prior != current).then_some(WitnessReviewChange {
                witness_actor_id,
                prior,
                current,
            })
        })
        .collect();
    let old_links = relationship_statuses(prior)?;
    let new_links = relationship_statuses(current)?;
    let link_ids: BTreeSet<_> = old_links.keys().chain(new_links.keys()).copied().collect();
    let relationship_status_changes = link_ids
        .into_iter()
        .filter_map(|relationship_id| {
            let prior = old_links.get(&relationship_id).copied();
            let current = new_links.get(&relationship_id).copied();
            (prior != current).then_some(RelationshipChange {
                relationship_id,
                prior,
                current,
            })
        })
        .collect();
    let recorded_derivation_replacements = selected_relationships(current)?
        .into_iter()
        .filter(|link| old_links.get(&link.relationship_id) != Some(&RelationshipStatus::Withdrawn))
        .filter_map(|link| {
            Some(DerivationReplacement {
                withdrawn_relationship_id: link.relationship_id,
                replacement_relationship_id: link.withdrawal?.replacement_relationship_id?,
            })
        })
        .collect();
    let circular_ids = |result: &Value| -> Result<BTreeSet<Uuid>, WorkbenchError> {
        result
            .get("circular_artifact_relationship_ids")
            .map(|ids| serde_json::from_value(ids.clone()).map_err(json_error))
            .transpose()
            .map(Option::unwrap_or_default)
    };
    let prior_circular = circular_ids(prior)?;
    let current_circular = circular_ids(current)?;
    Ok(Changes {
        origins_added,
        origins_removed,
        origins_changed,
        other_active_routes_added: new_routes.difference(&old_routes).copied().collect(),
        other_active_routes_removed: old_routes.difference(&new_routes).copied().collect(),
        witness_review_changes,
        relationship_status_changes,
        recorded_derivation_replacements,
        circular_relationships_added: current_circular
            .difference(&prior_circular)
            .copied()
            .collect(),
        circular_relationships_removed: prior_circular
            .difference(&current_circular)
            .copied()
            .collect(),
    })
}

pub async fn difference(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    prior: Uuid,
    current: Uuid,
) -> Result<Difference, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let prior = load(&mut tx, workspace, situation, prior)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    let current = load(&mut tx, workspace, situation, current)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    tx.commit().await?;
    if prior.input["conclusion_object_id"] != current.input["conclusion_object_id"] {
        return Err(WorkbenchError::Invalid);
    }
    Ok(Difference {
        changes: changes(&prior.result, &current.result)?,
        prior,
        current,
    })
}

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: ListQuery,
) -> Result<Page, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    if !situation_visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    let rows: Vec<(Uuid,Uuid,String,i32,String,Uuid,String)> = sqlx::query_as(
        "SELECT snapshot_id,(input->>'conclusion_object_id')::uuid,input#>>'{reviews,0,known_through}',
                jsonb_array_length(result->'possible_shared_origins'),result_sha256,recorded_by,
                to_char(recorded_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM niccolo.shared_exposure_snapshots
         WHERE (workspace_id,situation_id)=($1,$2)
           AND ($3::uuid IS NULL OR input->>'conclusion_object_id'=$3::uuid::text)
           AND ($4::uuid IS NULL OR result->'possible_shared_origins' @>
                jsonb_build_array(jsonb_build_object('source_representation_id',$4::uuid)))
           AND ($5::uuid IS NULL OR snapshot_id > $5)
           AND ($6::uuid IS NULL OR input->'reviews' @>
                jsonb_build_array(jsonb_build_object('exposure_record_id',$6::uuid)))
           AND ($7::uuid IS NULL OR input->'artifact_relationship_ids' ? $7::uuid::text)
         ORDER BY snapshot_id LIMIT $8",
    ).bind(workspace).bind(situation).bind(query.conclusion_object_id)
        .bind(query.source_representation_id).bind(query.after).bind(query.exposure_record_id)
        .bind(query.artifact_relationship_id).bind(i64::from(limit)+1)
        .fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let mut records: Vec<_> = rows
        .into_iter()
        .map(
            |(
                snapshot_id,
                conclusion_object_id,
                known_through,
                possible_origin_count,
                result_sha256,
                recorded_by,
                recorded_at,
            )| Summary {
                snapshot_id,
                conclusion_object_id,
                known_through,
                possible_origin_count,
                result_sha256,
                recorded_by,
                recorded_at,
            },
        )
        .collect();
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|record| record.snapshot_id)
    } else {
        None
    };
    Ok(Page {
        records,
        next_after,
    })
}

pub(super) fn json_error(error: serde_json::Error) -> WorkbenchError {
    sqlx::Error::Decode(error.into()).into()
}

async fn load(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    snapshot_id: Uuid,
) -> Result<Option<Snapshot>, WorkbenchError> {
    let stored: Option<(String, String, String, Uuid, String)> = sqlx::query_as(
        "SELECT input::text,result::text,result_sha256,recorded_by,
                to_char(recorded_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM niccolo.shared_exposure_snapshots
         WHERE (workspace_id,situation_id,snapshot_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(snapshot_id)
    .fetch_optional(&mut **tx)
    .await?;
    stored
        .map(|(input, result, digest, recorded_by, recorded_at)| {
            let result = serde_json::from_str(&result).map_err(json_error)?;
            if result_sha256(&result)? != digest {
                return Err(sqlx::Error::Decode(
                    "shared exposure snapshot checksum mismatch".into(),
                )
                .into());
            }
            Ok(Snapshot {
                snapshot_id,
                input: serde_json::from_str(&input).map_err(json_error)?,
                result,
                result_sha256: digest,
                recorded_by,
                recorded_at,
            })
        })
        .transpose()
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    snapshot: Uuid,
) -> Result<Snapshot, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let stored = load(&mut tx, workspace, situation, snapshot)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    tx.commit().await?;
    Ok(stored)
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    snapshot: Uuid,
    input: shared_exposure::Input,
    expected: Option<&str>,
) -> Result<(Snapshot, bool), WorkbenchError> {
    if snapshot.is_nil()
        || expected.is_some_and(|digest| {
            digest.len() != 64
                || !digest
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        })
    {
        return Err(WorkbenchError::Invalid);
    }
    let request = serde_json::to_value(&input).map_err(json_error)?;
    let check_replay = |saved: Snapshot| {
        if saved.recorded_by != author || saved.input != request {
            return Err(WorkbenchError::Conflict);
        }
        check_expected(expected, &saved.result_sha256)?;
        Ok(saved)
    };
    let mut read = scoped(pool, workspace, true).await?;
    if let Some(saved) = load(&mut read, workspace, situation, snapshot).await? {
        read.commit().await?;
        return Ok((check_replay(saved)?, false));
    }
    let comparison = shared_exposure::review_in(&mut read, workspace, situation, &input).await?;
    read.commit().await?;
    let result = serde_json::to_value(comparison).map_err(json_error)?;
    let digest = result_sha256(&result)?;
    check_expected(expected, &digest)?;
    let mut write = scoped(pool, workspace, false).await?;
    let created = sqlx::query(
        "INSERT INTO niccolo.shared_exposure_snapshots
           (workspace_id,situation_id,snapshot_id,input,result,result_sha256,recorded_by)
         VALUES ($1,$2,$3,$4::text::jsonb,$5::text::jsonb,$6,$7)
         ON CONFLICT (workspace_id,situation_id,snapshot_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(snapshot)
    .bind(request.to_string())
    .bind(result.to_string())
    .bind(digest)
    .bind(author)
    .execute(&mut *write)
    .await?
    .rows_affected()
        == 1;
    let saved = load(&mut write, workspace, situation, snapshot)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    let saved = check_replay(saved)?;
    write.commit().await?;
    Ok((saved, created))
}

fn check_expected(expected: Option<&str>, actual: &str) -> Result<(), WorkbenchError> {
    if expected.is_some_and(|digest| digest != actual) {
        return Err(WorkbenchError::SharedExposureComparisonChanged);
    }
    Ok(())
}
