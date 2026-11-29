//! Immutable chronology comparisons saved by an investigator.
use super::{WorkbenchError, chronology, detail_exposure::DetailSource, scoped, situation_visible};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Serialize)]
pub struct Snapshot {
    pub snapshot_id: Uuid,
    pub input: Value,
    pub result: Value,
    pub result_sha256: String,
    pub recorded_by: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DifferenceQuery {
    pub prior_snapshot_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecheckQuery {
    pub known_through: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListQuery {
    pub event_object_id: Option<Uuid>,
    pub event_representation_id: Option<Uuid>,
    pub basis_report_id: Option<Uuid>,
    pub selected_report_id: Option<Uuid>,
    pub withdrawn_report_id: Option<Uuid>,
    pub unavailable_report_id: Option<Uuid>,
    pub after: Option<Uuid>,
    pub limit: Option<u16>,
}

#[derive(Serialize)]
pub struct SnapshotSummary {
    pub snapshot_id: Uuid,
    pub left: DetailSource,
    pub right: DetailSource,
    pub known_through: String,
    pub order: String,
    pub result_sha256: String,
    pub recorded_by: Uuid,
    pub recorded_at: String,
}

#[derive(Serialize)]
pub struct ListPage {
    pub records: Vec<SnapshotSummary>,
    pub next_after: Option<Uuid>,
}

#[derive(Serialize)]
pub struct Difference {
    pub prior: Snapshot,
    pub current: Snapshot,
    pub report_selection_added: Vec<Uuid>,
    pub report_selection_removed: Vec<Uuid>,
    pub selected_reports_newly_available: Vec<Uuid>,
    pub selected_reports_no_longer_available: Vec<Uuid>,
    pub selected_reports_newly_withdrawn: Vec<Uuid>,
    pub selected_reports_no_longer_withdrawn: Vec<Uuid>,
    pub selected_report_replacements: Vec<ReportReplacement>,
    pub order_changed: bool,
    pub returned_paths_changed: bool,
}

#[derive(Serialize)]
pub struct Recheck {
    pub saved: Snapshot,
    pub current: Value,
    pub current_result_sha256: String,
    pub newly_available_report_ids: Vec<Uuid>,
    pub newly_withdrawn_report_ids: Vec<Uuid>,
    pub newly_recorded_report_replacements: Vec<ReportReplacement>,
    pub order_changed: bool,
    pub returned_paths_changed: bool,
}

#[derive(Serialize)]
pub struct ReportReplacement {
    withdrawn_report_id: Uuid,
    replacement_report_id: Uuid,
}

#[derive(Deserialize)]
struct SelectedWithdrawal {
    report_id: Uuid,
    withdrawal: RecordedWithdrawal,
}

#[derive(Deserialize)]
struct RecordedWithdrawal {
    replacement_report_id: Option<Uuid>,
}

#[derive(Deserialize)]
struct PathStep {
    report_id: Uuid,
}

#[derive(Deserialize)]
struct ResultBasis {
    order: String,
    left_before_right: Vec<PathStep>,
    right_before_left: Vec<PathStep>,
    #[serde(default)]
    same_event_path: Vec<PathStep>,
    unavailable_report_ids: BTreeSet<Uuid>,
    #[serde(default)]
    withdrawn_report_ids: BTreeSet<Uuid>,
    #[serde(default)]
    selected_withdrawals: Vec<SelectedWithdrawal>,
}

impl ResultBasis {
    fn replacements_for(&self, newly_withdrawn: &[Uuid]) -> Vec<ReportReplacement> {
        self.selected_withdrawals
            .iter()
            .filter_map(|report| {
                let replacement_report_id = report.withdrawal.replacement_report_id?;
                newly_withdrawn
                    .contains(&report.report_id)
                    .then_some(ReportReplacement {
                        withdrawn_report_id: report.report_id,
                        replacement_report_id,
                    })
            })
            .collect()
    }

    fn paths_changed_from(&self, prior: &Self) -> bool {
        let path_matches = |left: &[PathStep], right: &[PathStep]| {
            left.iter()
                .map(|step| step.report_id)
                .eq(right.iter().map(|step| step.report_id))
        };
        !path_matches(&self.left_before_right, &prior.left_before_right)
            || !path_matches(&self.right_before_left, &prior.right_before_left)
            || !path_matches(&self.same_event_path, &prior.same_event_path)
    }
}

fn json_error(error: serde_json::Error) -> WorkbenchError {
    sqlx::Error::Decode(error.into()).into()
}

pub fn result_sha256(result: &Value) -> Result<String, WorkbenchError> {
    let bytes = serde_json::to_vec(result).map_err(json_error)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn check_expected(expected: Option<&str>, actual: &str) -> Result<(), WorkbenchError> {
    if expected.is_some_and(|digest| digest != actual) {
        return Err(WorkbenchError::ChronologyComparisonChanged);
    }
    Ok(())
}

async fn load(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    snapshot_id: Uuid,
) -> Result<Option<Snapshot>, WorkbenchError> {
    let stored: Option<(String, String, String, Uuid)> = sqlx::query_as(
        "SELECT input::text,result::text,result_sha256,recorded_by
         FROM niccolo.chronology_comparison_snapshots
         WHERE (workspace_id,situation_id,snapshot_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(snapshot_id)
    .fetch_optional(&mut **tx)
    .await?;
    stored
        .map(|(input, result, stored_digest, recorded_by)| {
            let result = serde_json::from_str(&result).map_err(json_error)?;
            if result_sha256(&result)? != stored_digest {
                return Err(
                    sqlx::Error::Decode("chronology snapshot checksum mismatch".into()).into(),
                );
            }
            Ok(Snapshot {
                snapshot_id,
                input: serde_json::from_str(&input).map_err(json_error)?,
                result,
                result_sha256: stored_digest,
                recorded_by,
            })
        })
        .transpose()
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    snapshot_id: Uuid,
) -> Result<Snapshot, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let result = load(&mut tx, workspace, situation, snapshot_id)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    tx.commit().await?;
    Ok(result)
}

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: ListQuery,
) -> Result<ListPage, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || query.event_object_id.is_some() != query.event_representation_id.is_some()
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    if !situation_visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    let filter = query
        .event_object_id
        .zip(query.event_representation_id)
        .map(|(object_id, representation_id)| {
            serde_json::json!({"object_id":object_id,"representation_id":representation_id})
                .to_string()
        });
    let mut records = sqlx::query(
        "SELECT snapshot_id,(input->'left')::text AS left_ref,(input->'right')::text AS right_ref,
                input->>'known_through' AS known_through,result->>'order' AS order_value,
                result_sha256,recorded_by,to_char(recorded_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS recorded_at
         FROM niccolo.chronology_comparison_snapshots
         WHERE workspace_id=$1 AND situation_id=$2 AND ($3::uuid IS NULL OR snapshot_id > $3)
           AND ($4::text IS NULL OR input->'left'=$4::text::jsonb OR input->'right'=$4::text::jsonb)
           AND ($5::uuid IS NULL
             OR result @> jsonb_build_object('left_before_right',
                 jsonb_build_array(jsonb_build_object('report_id',$5::uuid)))
             OR result @> jsonb_build_object('right_before_left',
                 jsonb_build_array(jsonb_build_object('report_id',$5::uuid)))
             OR result @> jsonb_build_object('same_event_path',
                 jsonb_build_array(jsonb_build_object('report_id',$5::uuid)))
             OR result @> jsonb_build_object('conflicted_steps', jsonb_build_array(
                 jsonb_build_object('opposing_report_ids',jsonb_build_array($5::uuid)))))
           AND ($7::uuid IS NULL
             OR input @> jsonb_build_object('report_ids',jsonb_build_array($7::uuid)))
           AND ($8::uuid IS NULL OR result @> jsonb_build_object(
               'selected_withdrawals',jsonb_build_array(jsonb_build_object('report_id',$8::uuid))))
           AND ($9::uuid IS NULL OR (
             result @> jsonb_build_object('unavailable_report_ids',jsonb_build_array($9::uuid))
             AND NOT result @> jsonb_build_object('withdrawn_report_ids',jsonb_build_array($9::uuid))
           ))
         ORDER BY snapshot_id LIMIT $6",
    )
    .bind(workspace)
    .bind(situation)
    .bind(query.after)
    .bind(filter)
    .bind(query.basis_report_id)
    .bind(i64::from(limit) + 1)
    .bind(query.selected_report_id)
    .bind(query.withdrawn_report_id)
    .bind(query.unavailable_report_id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|row| -> Result<_, WorkbenchError> {
        Ok(SnapshotSummary {
            snapshot_id: row.try_get("snapshot_id")?,
            left: serde_json::from_str(row.try_get("left_ref")?).map_err(json_error)?,
            right: serde_json::from_str(row.try_get("right_ref")?).map_err(json_error)?,
            known_through: row.try_get("known_through")?,
            order: row.try_get("order_value")?,
            result_sha256: row.try_get("result_sha256")?,
            recorded_by: row.try_get("recorded_by")?,
            recorded_at: row.try_get("recorded_at")?,
        })
    })
    .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|x| x.snapshot_id)
    } else {
        None
    };
    Ok(ListPage {
        records,
        next_after,
    })
}

pub async fn difference(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    prior_id: Uuid,
    current_id: Uuid,
) -> Result<Difference, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let prior = load(&mut tx, workspace, situation, prior_id)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    let current = load(&mut tx, workspace, situation, current_id)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    tx.commit().await?;
    let prior_input: chronology::Input =
        serde_json::from_value(prior.input.clone()).map_err(json_error)?;
    let current_input: chronology::Input =
        serde_json::from_value(current.input.clone()).map_err(json_error)?;
    if prior_input.left != current_input.left || prior_input.right != current_input.right {
        return Err(WorkbenchError::Invalid);
    }
    let prior_result: ResultBasis =
        serde_json::from_value(prior.result.clone()).map_err(json_error)?;
    let current_result: ResultBasis =
        serde_json::from_value(current.result.clone()).map_err(json_error)?;
    let earlier_selection: BTreeSet<Uuid> = prior_input.report_ids.into_iter().collect();
    let later_selection: BTreeSet<Uuid> = current_input.report_ids.into_iter().collect();
    let retained: BTreeSet<Uuid> = earlier_selection
        .intersection(&later_selection)
        .copied()
        .collect();
    let difference_for_retained = |from: &BTreeSet<Uuid>, to: &BTreeSet<Uuid>| -> Vec<Uuid> {
        from.difference(to)
            .filter(|id| retained.contains(id))
            .copied()
            .collect()
    };
    let selected_reports_newly_withdrawn = difference_for_retained(
        &current_result.withdrawn_report_ids,
        &prior_result.withdrawn_report_ids,
    );
    Ok(Difference {
        report_selection_added: later_selection
            .difference(&earlier_selection)
            .copied()
            .collect(),
        report_selection_removed: earlier_selection
            .difference(&later_selection)
            .copied()
            .collect(),
        selected_reports_newly_available: difference_for_retained(
            &prior_result.unavailable_report_ids,
            &current_result.unavailable_report_ids,
        ),
        selected_reports_no_longer_available: difference_for_retained(
            &current_result.unavailable_report_ids,
            &prior_result.unavailable_report_ids,
        ),
        selected_report_replacements: current_result
            .replacements_for(&selected_reports_newly_withdrawn),
        selected_reports_newly_withdrawn,
        selected_reports_no_longer_withdrawn: difference_for_retained(
            &prior_result.withdrawn_report_ids,
            &current_result.withdrawn_report_ids,
        ),
        order_changed: prior_result.order != current_result.order,
        returned_paths_changed: current_result.paths_changed_from(&prior_result),
        prior,
        current,
    })
}

pub async fn recheck(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    snapshot_id: Uuid,
    query: RecheckQuery,
) -> Result<Recheck, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let saved = load(&mut tx, workspace, situation, snapshot_id)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    let mut input: chronology::Input =
        serde_json::from_value(saved.input.clone()).map_err(json_error)?;
    if let Some(known_through) = query.known_through {
        if known_through < input.known_through {
            return Err(WorkbenchError::Invalid);
        }
        input.known_through = known_through;
    }
    let replay = chronology::compare_in(&mut tx, workspace, situation, input).await?;
    tx.commit().await?;
    let current = serde_json::to_value(replay).map_err(json_error)?;
    let prior: ResultBasis = serde_json::from_value(saved.result.clone()).map_err(json_error)?;
    let now: ResultBasis = serde_json::from_value(current.clone()).map_err(json_error)?;
    let newly_withdrawn_report_ids: Vec<_> = now
        .withdrawn_report_ids
        .difference(&prior.withdrawn_report_ids)
        .copied()
        .collect();
    Ok(Recheck {
        saved,
        current_result_sha256: result_sha256(&current)?,
        current,
        newly_available_report_ids: prior
            .unavailable_report_ids
            .difference(&now.unavailable_report_ids)
            .copied()
            .collect(),
        newly_recorded_report_replacements: now.replacements_for(&newly_withdrawn_report_ids),
        newly_withdrawn_report_ids,
        order_changed: now.order != prior.order,
        returned_paths_changed: now.paths_changed_from(&prior),
    })
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    snapshot_id: Uuid,
    mut input: chronology::Input,
    expected: Option<&str>,
) -> Result<(Snapshot, bool), WorkbenchError> {
    if snapshot_id.is_nil()
        || expected.is_some_and(|digest| {
            digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
    {
        return Err(WorkbenchError::Invalid);
    }
    input.report_ids.sort_unstable();
    let request = serde_json::to_value(&input).map_err(json_error)?;
    let mut tx = scoped(pool, workspace, false).await?;
    if let Some(previous) = load(&mut tx, workspace, situation, snapshot_id).await? {
        if previous.recorded_by != author || previous.input != request {
            return Err(WorkbenchError::Conflict);
        }
        check_expected(expected, &previous.result_sha256)?;
        tx.commit().await?;
        return Ok((previous, false));
    }
    let comparison = chronology::compare_in(&mut tx, workspace, situation, input).await?;
    let result = serde_json::to_value(comparison).map_err(json_error)?;
    let digest = result_sha256(&result)?;
    check_expected(expected, &digest)?;
    let created = sqlx::query(
        "INSERT INTO niccolo.chronology_comparison_snapshots
           (workspace_id,situation_id,snapshot_id,input,result,result_sha256,recorded_by)
         VALUES ($1,$2,$3,$4::text::jsonb,$5::text::jsonb,$6,$7)
         ON CONFLICT (workspace_id,situation_id,snapshot_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(snapshot_id)
    .bind(request.to_string())
    .bind(result.to_string())
    .bind(digest)
    .bind(author)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    let saved = load(&mut tx, workspace, situation, snapshot_id)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    if saved.recorded_by != author || saved.input != request {
        return Err(WorkbenchError::Conflict);
    }
    check_expected(expected, &saved.result_sha256)?;
    tx.commit().await?;
    Ok((saved, created))
}
