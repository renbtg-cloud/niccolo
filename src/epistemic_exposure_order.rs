//! Source-backed assertions about the order of one exposure and one testimony.
use super::{
    WorkbenchError, detail_exposure::DetailSource, public_prominence::calendar_date, scoped,
    situation_visible, valid_text,
};
use crate::correction_history;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Direction {
    ExposureBeforeTestimony,
    ExposureAfterTestimony,
}

impl Direction {
    fn db_value(self) -> &'static str {
        match self {
            Self::ExposureBeforeTestimony => "EXPOSURE_BEFORE_TESTIMONY",
            Self::ExposureAfterTestimony => "EXPOSURE_AFTER_TESTIMONY",
        }
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub exposure_record_id: Uuid,
    pub testimony_representation_id: Uuid,
    pub candidate_representation_id: Uuid,
    pub direction: Direction,
    pub source: DetailSource,
    pub available_on: String,
}

#[derive(Serialize)]
pub struct Report {
    pub report_id: Uuid,
    #[serde(flatten)]
    pub input: Input,
    pub recorded_by: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithdrawalInput {
    pub available_on: String,
    pub rationale: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrectionInput {
    pub replacement_report_id: Uuid,
    pub rationale: String,
    pub replacement: Input,
}

#[derive(Serialize)]
pub struct Withdrawal {
    pub available_on: String,
    pub rationale: String,
    pub recorded_by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement_report_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct WithdrawnReport {
    #[serde(flatten)]
    pub report: Report,
    pub withdrawal: Withdrawal,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportLookup {
    pub known_through: String,
}

#[derive(Serialize)]
pub struct ReportHistory {
    pub report: Report,
    pub known_through: String,
    pub replaces_report_id: Option<Uuid>,
    pub withdrawal: Option<Withdrawal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListReports {
    pub exposure_record_id: Uuid,
    pub testimony_representation_id: Uuid,
    pub candidate_representation_id: Uuid,
    pub known_through: String,
    pub after: Option<Uuid>,
    pub limit: Option<u16>,
    pub state: Option<ReportState>,
    pub direction: Option<Direction>,
    pub source_object_id: Option<Uuid>,
    pub source_representation_id: Option<Uuid>,
    pub recorded_by: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportState {
    Active,
    Withdrawn,
}

#[derive(Serialize)]
pub struct ReportPage {
    pub records: Vec<ReportHistory>,
    pub next_after: Option<Uuid>,
}

#[derive(Default)]
pub(super) struct ReviewReports {
    pub active: Vec<Report>,
    pub withdrawn: Vec<WithdrawnReport>,
    pub truncated: bool,
}

const REPORT_COLUMNS: &str = "
  report_id, exposure_record_id, testimony_representation_id, candidate_representation_id,
  direction, source_object_id, source_representation_id,
  to_char(available_on, 'YYYY-MM-DD') AS available_on, recorded_by";

const HISTORY_COLUMNS: &str = "
  r.*, to_char(w.available_on,'YYYY-MM-DD') AS withdrawal_on,
  w.rationale AS withdrawal_rationale, w.recorded_by AS withdrawal_author,
  CASE WHEN NOT EXISTS (
    SELECT 1 FROM niccolo.exposure_order_reports next_report
    JOIN niccolo.public_prominence_records next_exposure
      ON (next_exposure.workspace_id,next_exposure.situation_id,next_exposure.record_id)
       =(next_report.workspace_id,next_report.situation_id,next_report.exposure_record_id)
    WHERE (next_report.workspace_id,next_report.situation_id,next_report.report_id)
        =(w.workspace_id,w.situation_id,w.replacement_report_id)
      AND GREATEST(next_report.available_on,next_exposure.available_on)>$4::text::date
  ) THEN w.replacement_report_id END AS replacement_report_id,
  older.report_id AS replaces_report_id";

const HISTORY_JOINS: &str = "
  FROM niccolo.exposure_order_reports r
  JOIN niccolo.public_prominence_records e
    ON (e.workspace_id,e.situation_id,e.record_id)=(r.workspace_id,r.situation_id,r.exposure_record_id)
  LEFT JOIN niccolo.exposure_order_report_withdrawals w
    ON (w.workspace_id,w.situation_id,w.report_id)=(r.workspace_id,r.situation_id,r.report_id)
    AND w.available_on <= $4::text::date
  LEFT JOIN niccolo.exposure_order_report_withdrawals older
    ON (older.workspace_id,older.situation_id,older.replacement_report_id)=(r.workspace_id,r.situation_id,r.report_id)
    AND older.available_on <= $4::text::date
  WHERE r.workspace_id=$1 AND r.situation_id=$2
    AND r.available_on <= $4::text::date AND e.available_on <= $4::text::date";

fn read_report(row: PgRow) -> Result<Report, WorkbenchError> {
    let direction = match row.try_get::<&str, _>("direction")? {
        "EXPOSURE_BEFORE_TESTIMONY" => Direction::ExposureBeforeTestimony,
        "EXPOSURE_AFTER_TESTIMONY" => Direction::ExposureAfterTestimony,
        _ => return Err(WorkbenchError::Invalid),
    };
    Ok(Report {
        report_id: row.try_get("report_id")?,
        input: Input {
            exposure_record_id: row.try_get("exposure_record_id")?,
            testimony_representation_id: row.try_get("testimony_representation_id")?,
            candidate_representation_id: row.try_get("candidate_representation_id")?,
            direction,
            source: DetailSource {
                object_id: row.try_get("source_object_id")?,
                representation_id: row.try_get("source_representation_id")?,
            },
            available_on: row.try_get("available_on")?,
        },
        recorded_by: row.try_get("recorded_by")?,
    })
}

fn read_withdrawal(row: &PgRow) -> Result<Option<Withdrawal>, sqlx::Error> {
    let available_on: Option<String> = row.try_get("withdrawal_on")?;
    available_on
        .map(|available_on| {
            Ok(Withdrawal {
                available_on,
                rationale: row.try_get("withdrawal_rationale")?,
                recorded_by: row.try_get("withdrawal_author")?,
                replacement_report_id: row.try_get("replacement_report_id")?,
            })
        })
        .transpose()
}

fn read_history(row: PgRow, known_through: &str) -> Result<ReportHistory, WorkbenchError> {
    Ok(ReportHistory {
        replaces_report_id: row.try_get("replaces_report_id")?,
        withdrawal: read_withdrawal(&row)?,
        report: read_report(row)?,
        known_through: known_through.to_owned(),
    })
}

pub async fn report_history(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    lookup: ReportLookup,
) -> Result<ReportHistory, WorkbenchError> {
    if !calendar_date(&lookup.known_through) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let history = report_history_in(
        &mut tx,
        workspace,
        situation,
        report_id,
        &lookup.known_through,
    )
    .await?;
    tx.commit().await?;
    Ok(history)
}

async fn report_history_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    cutoff: &str,
) -> Result<ReportHistory, WorkbenchError> {
    let sql = format!(
        "SELECT {REPORT_COLUMNS}, withdrawal_on, withdrawal_rationale, withdrawal_author,
                replacement_report_id, replaces_report_id
         FROM (
           SELECT {HISTORY_COLUMNS} {HISTORY_JOINS} AND r.report_id=$3
         ) report"
    );
    let row = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(report_id)
        .bind(cutoff)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    read_history(row, cutoff)
}

#[derive(Serialize)]
pub struct Lineage {
    report_id: Uuid,
    known_through: String,
    #[serde(flatten)]
    paths: correction_history::Paths,
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal_withdrawal: Option<TerminalWithdrawal>,
}

#[derive(Serialize)]
struct TerminalWithdrawal {
    report_id: Uuid,
    #[serde(flatten)]
    withdrawal: Withdrawal,
}

pub async fn lineage(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    lookup: ReportLookup,
) -> Result<Lineage, WorkbenchError> {
    let cutoff = lookup.known_through.as_str();
    if !calendar_date(cutoff) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    report_history_in(&mut tx, workspace, situation, report_id, cutoff).await?;
    let paths = correction_history::paths(
        &mut tx,
        correction_history::Stream::ExposureOrder,
        workspace,
        situation,
        report_id,
        Some(cutoff),
    )
    .await?;
    let terminal_withdrawal = if let Some(terminal) = paths.terminal(report_id) {
        let row: Option<(String, String, Uuid)> = sqlx::query_as(
            "SELECT to_char(available_on,'YYYY-MM-DD'),rationale,recorded_by
             FROM niccolo.exposure_order_report_withdrawals
             WHERE (workspace_id,situation_id,report_id)=($1,$2,$3)
               AND available_on<=$4::text::date AND replacement_report_id IS NULL",
        )
        .bind(workspace)
        .bind(situation)
        .bind(terminal)
        .bind(cutoff)
        .fetch_optional(&mut *tx)
        .await?;
        row.map(
            |(available_on, rationale, recorded_by)| TerminalWithdrawal {
                report_id: terminal,
                withdrawal: Withdrawal {
                    available_on,
                    rationale,
                    recorded_by,
                    replacement_report_id: None,
                },
            },
        )
    } else {
        None
    };
    tx.commit().await?;
    Ok(Lineage {
        report_id,
        known_through: lookup.known_through,
        paths,
        terminal_withdrawal,
    })
}

pub async fn list_reports(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: ListReports,
) -> Result<ReportPage, WorkbenchError> {
    let limit = input.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || !calendar_date(&input.known_through)
        || input.source_object_id.is_some() != input.source_representation_id.is_some()
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    if !situation_visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    let sql = format!(
        "SELECT {REPORT_COLUMNS}, withdrawal_on, withdrawal_rationale, withdrawal_author,
                replacement_report_id, replaces_report_id
         FROM (
           SELECT {HISTORY_COLUMNS} {HISTORY_JOINS}
             AND (r.exposure_record_id,r.testimony_representation_id,r.candidate_representation_id)=($3,$5,$6)
             AND ($7::uuid IS NULL OR r.report_id > $7)
             AND ($9::boolean IS NULL OR (w.report_id IS NULL)=$9)
             AND ($10::text IS NULL OR r.direction=$10)
             AND ($11::uuid IS NULL OR (r.source_object_id,r.source_representation_id)=($11,$12))
             AND ($13::uuid IS NULL OR r.recorded_by=$13)
           ORDER BY r.report_id LIMIT $8
         ) report ORDER BY report_id"
    );
    let mut records = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(input.exposure_record_id)
        .bind(&input.known_through)
        .bind(input.testimony_representation_id)
        .bind(input.candidate_representation_id)
        .bind(input.after)
        .bind(i64::from(limit) + 1)
        .bind(
            input
                .state
                .map(|state| matches!(state, ReportState::Active)),
        )
        .bind(input.direction.map(Direction::db_value))
        .bind(input.source_object_id)
        .bind(input.source_representation_id)
        .bind(input.recorded_by)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|row| read_history(row, &input.known_through))
        .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|record| record.report.report_id)
    } else {
        None
    };
    Ok(ReportPage {
        records,
        next_after,
    })
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    report_id: Uuid,
    input: Input,
) -> Result<bool, WorkbenchError> {
    let mut tx = scoped(pool, workspace, false).await?;
    let created = record_in(&mut tx, workspace, situation, author, report_id, &input).await?;
    tx.commit().await?;
    Ok(created)
}

async fn record_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    report_id: Uuid,
    input: &Input,
) -> Result<bool, WorkbenchError> {
    if report_id.is_nil() || !calendar_date(&input.available_on) {
        return Err(WorkbenchError::Invalid);
    }
    let created = sqlx::query(
        "INSERT INTO niccolo.exposure_order_reports
          (workspace_id, situation_id, report_id, exposure_record_id, testimony_representation_id,
           candidate_representation_id, direction, source_object_id, source_representation_id,
           available_on, recorded_by)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10::text::date,$11
         WHERE EXISTS (
           SELECT 1 FROM niccolo.public_prominence_records
           WHERE (workspace_id,situation_id,record_id)=($1,$2,$4)
             AND observation='EXPOSURE_REPORTED'
             AND (encountered_representation_id IS NULL OR encountered_representation_id=$6)
         ) AND EXISTS (
           SELECT 1 FROM niccolo.situation_artifact_representations
           WHERE (workspace_id,situation_id,representation_id)=($1,$2,$5)
         ) AND EXISTS (
           SELECT 1 FROM niccolo.situation_artifact_representations
           WHERE (workspace_id,situation_id,representation_id)=($1,$2,$6)
         ) AND EXISTS (
           SELECT 1 FROM niccolo.workbench_artifact_provenance
           WHERE (workspace_id,situation_id,object_id,representation_id)=($1,$2,$8,$9)
         )
         ON CONFLICT (workspace_id, situation_id, report_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report_id)
    .bind(input.exposure_record_id)
    .bind(input.testimony_representation_id)
    .bind(input.candidate_representation_id)
    .bind(input.direction.db_value())
    .bind(input.source.object_id)
    .bind(input.source.representation_id)
    .bind(&input.available_on)
    .bind(author)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !created {
        let sql = format!(
            "SELECT {REPORT_COLUMNS} FROM niccolo.exposure_order_reports
             WHERE (workspace_id,situation_id,report_id)=($1,$2,$3)"
        );
        let previous = sqlx::query(&sql)
            .bind(workspace)
            .bind(situation)
            .bind(report_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(WorkbenchError::Invisible)?;
        let previous = read_report(previous)?;
        if &previous.input != input || previous.recorded_by != author {
            return Err(WorkbenchError::Conflict);
        }
    }
    Ok(created)
}

pub async fn withdraw(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    report_id: Uuid,
    input: WithdrawalInput,
) -> Result<bool, WorkbenchError> {
    let mut tx = scoped(pool, workspace, false).await?;
    let withdrawal = Withdrawal {
        available_on: input.available_on,
        rationale: input.rationale,
        recorded_by: author,
        replacement_report_id: None,
    };
    let earliest = withdrawal_floor(&mut tx, workspace, situation, report_id, &withdrawal).await?;
    if withdrawal.available_on < earliest {
        verify_withdrawal_replay(&mut tx, workspace, situation, report_id, &withdrawal)
            .await
            .map_err(|error| match error {
                WorkbenchError::Conflict => WorkbenchError::Invalid,
                other => other,
            })?;
        tx.commit().await?;
        return Ok(false);
    }
    let created = withdraw_in(&mut tx, workspace, situation, report_id, &withdrawal).await?;
    tx.commit().await?;
    Ok(created)
}

pub async fn correct(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    report_id: Uuid,
    input: CorrectionInput,
) -> Result<bool, WorkbenchError> {
    let replacement_id = input.replacement_report_id;
    if report_id == replacement_id {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    let withdrawal = Withdrawal {
        available_on: input.replacement.available_on.clone(),
        rationale: input.rationale,
        recorded_by: author,
        replacement_report_id: Some(replacement_id),
    };
    let earliest = withdrawal_floor(&mut tx, workspace, situation, report_id, &withdrawal).await?;
    let exposure_available: String = sqlx::query_scalar(
        "SELECT to_char(available_on,'YYYY-MM-DD')
         FROM niccolo.public_prominence_records
         WHERE (workspace_id,situation_id,record_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(input.replacement.exposure_record_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(WorkbenchError::Invisible)?;
    let recorded = record_in(
        &mut tx,
        workspace,
        situation,
        author,
        replacement_id,
        &input.replacement,
    )
    .await?;
    if !recorded {
        verify_withdrawal_replay(&mut tx, workspace, situation, report_id, &withdrawal).await?;
        tx.commit().await?;
        return Ok(false);
    }
    if withdrawal.available_on < earliest || withdrawal.available_on < exposure_available {
        return Err(WorkbenchError::Invalid);
    }
    if !withdraw_in(&mut tx, workspace, situation, report_id, &withdrawal).await? {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok(true)
}

async fn withdrawal_floor(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    withdrawal: &Withdrawal,
) -> Result<String, WorkbenchError> {
    let rationale = withdrawal.rationale.trim();
    if !calendar_date(&withdrawal.available_on) || !valid_text(rationale, 4096) {
        return Err(WorkbenchError::Invalid);
    }
    sqlx::query_scalar(
        "SELECT to_char(GREATEST(r.available_on,e.available_on), 'YYYY-MM-DD')
         FROM niccolo.exposure_order_reports r
         JOIN niccolo.public_prominence_records e
           ON (e.workspace_id,e.situation_id,e.record_id)=(r.workspace_id,r.situation_id,r.exposure_record_id)
         WHERE (r.workspace_id,r.situation_id,r.report_id)=($1,$2,$3) AND r.recorded_by=$4",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report_id)
    .bind(withdrawal.recorded_by)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(WorkbenchError::Invisible)
}

async fn withdraw_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    withdrawal: &Withdrawal,
) -> Result<bool, WorkbenchError> {
    let created = sqlx::query(
        "INSERT INTO niccolo.exposure_order_report_withdrawals
          (workspace_id,situation_id,report_id,available_on,rationale,recorded_by,replacement_report_id)
         VALUES ($1,$2,$3,$4::text::date,$5,$6,$7)
         ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report_id)
    .bind(&withdrawal.available_on)
    .bind(withdrawal.rationale.trim())
    .bind(withdrawal.recorded_by)
    .bind(withdrawal.replacement_report_id)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !created {
        verify_withdrawal_replay(tx, workspace, situation, report_id, withdrawal).await?;
    }
    Ok(created)
}

async fn verify_withdrawal_replay(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    withdrawal: &Withdrawal,
) -> Result<(), WorkbenchError> {
    let stored: (String, String, Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT to_char(available_on,'YYYY-MM-DD'),rationale,recorded_by,replacement_report_id
         FROM niccolo.exposure_order_report_withdrawals
         WHERE (workspace_id,situation_id,report_id)=($1,$2,$3)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(WorkbenchError::Conflict)?;
    if stored.0 != withdrawal.available_on
        || stored.1 != withdrawal.rationale.trim()
        || stored.2 != withdrawal.recorded_by
        || stored.3 != withdrawal.replacement_report_id
    {
        return Err(WorkbenchError::Conflict);
    }
    Ok(())
}

const REPORTS_PER_GROUP: usize = 50;

pub(super) async fn for_review(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    input: &super::detail_exposure::Input,
) -> Result<ReviewReports, WorkbenchError> {
    // Bound each direction separately. Withdrawn reports are listed independently
    // so they cannot hide a remaining active report beyond the review's limit.
    let sql = format!(
        "SELECT {REPORT_COLUMNS}, withdrawal_on, withdrawal_rationale, withdrawal_author, replacement_report_id
         FROM (VALUES ('EXPOSURE_BEFORE_TESTIMONY'), ('EXPOSURE_AFTER_TESTIMONY')) AS d(value)
         CROSS JOIN (VALUES (true),(false)) AS state(withdrawn)
         CROSS JOIN LATERAL (
           SELECT r.*, to_char(w.available_on,'YYYY-MM-DD') AS withdrawal_on,
                  w.rationale AS withdrawal_rationale, w.recorded_by AS withdrawal_author,
                  w.replacement_report_id
           FROM niccolo.exposure_order_reports r
           LEFT JOIN niccolo.exposure_order_report_withdrawals w
             ON (w.workspace_id,w.situation_id,w.report_id)=(r.workspace_id,r.situation_id,r.report_id)
             AND w.available_on <= $6::text::date
           WHERE (r.workspace_id,r.situation_id,r.exposure_record_id,
                  r.testimony_representation_id,r.candidate_representation_id)=($1,$2,$3,$4,$5)
             AND r.direction=d.value AND r.available_on <= $6::text::date
             AND (w.report_id IS NOT NULL)=state.withdrawn
           ORDER BY r.available_on,r.report_id LIMIT $7
         ) report
         ORDER BY direction,state.withdrawn,available_on,report_id"
    );
    let rows = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(input.exposure_record_id)
        .bind(input.testimony_detail.representation_id)
        .bind(input.candidate_source.representation_id)
        .bind(&input.known_through)
        .bind((REPORTS_PER_GROUP + 1) as i64)
        .fetch_all(&mut **tx)
        .await?;
    let mut counts = [[0; 2]; 2];
    let mut reports = ReviewReports::default();
    for row in rows {
        let withdrawal = read_withdrawal(&row)?;
        let report = read_report(row)?;
        let direction = usize::from(report.input.direction == Direction::ExposureAfterTestimony);
        let count = &mut counts[direction][usize::from(withdrawal.is_some())];
        *count += 1;
        if *count > REPORTS_PER_GROUP {
            reports.truncated = true;
        } else if let Some(withdrawal) = withdrawal {
            reports
                .withdrawn
                .push(WithdrawnReport { report, withdrawal });
        } else {
            reports.active.push(report);
        }
    }
    Ok(reports)
}
