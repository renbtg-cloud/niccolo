//! Immutable investigator-selected comparisons of reported exposure.
use super::{
    WorkbenchError, chronology_snapshot::result_sha256, scoped, shared_exposure, situation_visible,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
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
         ORDER BY snapshot_id LIMIT $6",
    ).bind(workspace).bind(situation).bind(query.conclusion_object_id)
        .bind(query.source_representation_id).bind(query.after).bind(i64::from(limit)+1)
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
