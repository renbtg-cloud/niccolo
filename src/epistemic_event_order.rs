//! Investigator-recorded chronology reports between exact event references.
use super::{
    WorkbenchError, detail_exposure::DetailSource, public_prominence::calendar_date, scoped,
    situation_visible, valid_text,
};
use crate::correction_history;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Input {
    Order(StrictOrder),
    SameEvent(SameEvent),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StrictOrder {
    pub earlier: DetailSource,
    pub later: DetailSource,
    pub source: DetailSource,
    pub available_on: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SameEvent {
    pub left: DetailSource,
    pub right: DetailSource,
    pub source: DetailSource,
    pub available_on: String,
    pub same_event_rationale: String,
}

impl Input {
    pub(super) fn anchors(&self) -> (&DetailSource, &DetailSource) {
        match self {
            Self::Order(order) => (&order.earlier, &order.later),
            Self::SameEvent(link) => (&link.left, &link.right),
        }
    }

    pub(super) fn source(&self) -> &DetailSource {
        match self {
            Self::Order(order) => &order.source,
            Self::SameEvent(link) => &link.source,
        }
    }

    fn available_on(&self) -> &str {
        match self {
            Self::Order(order) => &order.available_on,
            Self::SameEvent(link) => &link.available_on,
        }
    }
}

#[derive(Clone, Serialize)]
pub struct Report {
    pub report_id: Uuid,
    #[serde(flatten)]
    pub input: Input,
    pub recorded_by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdrawal: Option<Withdrawal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces_report_id: Option<Uuid>,
}

#[derive(Clone, Serialize)]
pub struct Withdrawal {
    pub available_on: String,
    pub rationale: String,
    pub recorded_by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement_report_id: Option<Uuid>,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    pub known_through: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    pub known_through: String,
    pub available_from: Option<String>,
    pub event_object_id: Option<Uuid>,
    pub event_representation_id: Option<Uuid>,
    pub source_object_id: Option<Uuid>,
    pub source_representation_id: Option<Uuid>,
    pub after: Option<Uuid>,
    pub limit: Option<u16>,
    pub state: Option<ReportState>,
    pub report_kind: Option<ReportKind>,
    pub event_role: Option<EventRole>,
    pub recorded_by: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportState {
    Active,
    Withdrawn,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    StrictOrder,
    SameEvent,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventRole {
    Earlier,
    Later,
}

#[derive(Serialize)]
pub struct Page {
    pub records: Vec<Report>,
    pub next_after: Option<Uuid>,
}

const REPORT_COLUMNS: &str = "
  report_id, earlier_object_id, earlier_representation_id, later_object_id, later_representation_id,
  source_object_id, source_representation_id, to_char(available_on,'YYYY-MM-DD') AS available_on,
  recorded_by, same_event_rationale";

const HISTORY_COLUMNS: &str = "
  to_char(w.available_on,'YYYY-MM-DD') AS withdrawal_on,
  w.rationale AS withdrawal_rationale, w.recorded_by AS withdrawal_author,
  w.replacement_report_id, predecessor.report_id AS replaces_report_id";

const HISTORY_JOINS: &str = "
  LEFT JOIN niccolo.event_order_withdrawals w
    ON (w.workspace_id,w.situation_id,w.report_id)=(r.workspace_id,r.situation_id,r.report_id)
    AND w.available_on <= $3::text::date
  LEFT JOIN niccolo.event_order_withdrawals predecessor
    ON (predecessor.workspace_id,predecessor.situation_id,predecessor.replacement_report_id)
      =(r.workspace_id,r.situation_id,r.report_id)
    AND predecessor.available_on <= $3::text::date";

fn decode(row: PgRow) -> Result<Report, WorkbenchError> {
    let left = DetailSource {
        object_id: row.try_get("earlier_object_id")?,
        representation_id: row.try_get("earlier_representation_id")?,
    };
    let right = DetailSource {
        object_id: row.try_get("later_object_id")?,
        representation_id: row.try_get("later_representation_id")?,
    };
    let source = DetailSource {
        object_id: row.try_get("source_object_id")?,
        representation_id: row.try_get("source_representation_id")?,
    };
    let available_on = row.try_get("available_on")?;
    let input = match row.try_get("same_event_rationale")? {
        Some(same_event_rationale) => Input::SameEvent(SameEvent {
            left,
            right,
            source,
            available_on,
            same_event_rationale,
        }),
        None => Input::Order(StrictOrder {
            earlier: left,
            later: right,
            source,
            available_on,
        }),
    };
    Ok(Report {
        report_id: row.try_get("report_id")?,
        input,
        recorded_by: row.try_get("recorded_by")?,
        withdrawal: None,
        replaces_report_id: None,
    })
}

async fn load(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report: Uuid,
    known_through: Option<&str>,
) -> Result<Option<Report>, WorkbenchError> {
    let sql = format!(
        "SELECT {REPORT_COLUMNS} FROM niccolo.event_order_reports
         WHERE (workspace_id,situation_id,report_id)=($1,$2,$3)
           AND ($4::text IS NULL OR available_on <= $4::text::date)"
    );
    sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(report)
        .bind(known_through)
        .fetch_optional(&mut **tx)
        .await?
        .map(decode)
        .transpose()
}

fn decode_history(row: PgRow) -> Result<Report, WorkbenchError> {
    let available_on: Option<String> = row.try_get("withdrawal_on")?;
    let withdrawal = available_on
        .map(|available_on| -> Result<_, sqlx::Error> {
            Ok(Withdrawal {
                available_on,
                rationale: row.try_get("withdrawal_rationale")?,
                recorded_by: row.try_get("withdrawal_author")?,
                replacement_report_id: row.try_get("replacement_report_id")?,
            })
        })
        .transpose()?;
    let replaces_report_id = row.try_get("replaces_report_id")?;
    let mut report = decode(row)?;
    report.withdrawal = withdrawal;
    report.replaces_report_id = replaces_report_id;
    Ok(report)
}

async fn withdrawal(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report: Uuid,
    known_through: Option<&str>,
) -> Result<Option<Withdrawal>, WorkbenchError> {
    let row: Option<(String, String, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT to_char(available_on,'YYYY-MM-DD') AS available_on, rationale, recorded_by, replacement_report_id
         FROM niccolo.event_order_withdrawals
         WHERE (workspace_id,situation_id,report_id)=($1,$2,$3)
           AND ($4::text IS NULL OR available_on <= $4::text::date)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report)
    .bind(known_through)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(
        |(available_on, rationale, recorded_by, replacement_report_id)| Withdrawal {
            available_on,
            rationale,
            recorded_by,
            replacement_report_id,
        },
    ))
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    report: Uuid,
    known_through: &str,
) -> Result<Report, WorkbenchError> {
    if !calendar_date(known_through) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let mut record = load(&mut tx, workspace, situation, report, Some(known_through))
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    record.withdrawal =
        withdrawal(&mut tx, workspace, situation, report, Some(known_through)).await?;
    record.replaces_report_id = sqlx::query_scalar(
        "SELECT report_id FROM niccolo.event_order_withdrawals
         WHERE (workspace_id,situation_id,replacement_report_id)=($1,$2,$3)
           AND available_on <= $4::text::date",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report)
    .bind(known_through)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(record)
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
    report: Uuid,
    lookup: Lookup,
) -> Result<Lineage, WorkbenchError> {
    if !calendar_date(&lookup.known_through) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let cutoff = Some(lookup.known_through.as_str());
    load(&mut tx, workspace, situation, report, cutoff)
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    let paths = correction_history::paths(
        &mut tx,
        correction_history::Stream::EventOrder,
        workspace,
        situation,
        report,
        cutoff,
    )
    .await?;
    let terminal_withdrawal = if let Some(terminal) = paths.terminal(report) {
        withdrawal(&mut tx, workspace, situation, terminal, cutoff)
            .await?
            .filter(|entry| entry.replacement_report_id.is_none())
            .map(|withdrawal| TerminalWithdrawal {
                report_id: terminal,
                withdrawal,
            })
    } else {
        None
    };
    tx.commit().await?;
    Ok(Lineage {
        report_id: report,
        known_through: lookup.known_through,
        paths,
        terminal_withdrawal,
    })
}

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    filter: List,
) -> Result<Page, WorkbenchError> {
    let limit = filter.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || filter.event_object_id.is_some() != filter.event_representation_id.is_some()
        || (filter.event_role.is_some() && filter.event_object_id.is_none())
        || filter.source_object_id.is_some() != filter.source_representation_id.is_some()
        || filter
            .available_from
            .as_deref()
            .is_some_and(|from| !calendar_date(from) || from > filter.known_through.as_str())
        || !calendar_date(&filter.known_through)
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
         SELECT r.*, {HISTORY_COLUMNS}
         FROM niccolo.event_order_reports r
         {HISTORY_JOINS}
         WHERE r.workspace_id=$1 AND r.situation_id=$2 AND r.available_on <= $3::text::date
           AND ($4::uuid IS NULL OR r.report_id > $4)
           AND ($5::uuid IS NULL OR (
             (($5,$6)=(r.earlier_object_id,r.earlier_representation_id)
               AND $12::boolean IS DISTINCT FROM false)
             OR (($5,$6)=(r.later_object_id,r.later_representation_id)
               AND $12::boolean IS DISTINCT FROM true)
           ))
           AND ($7::uuid IS NULL OR (r.source_object_id,r.source_representation_id)=($7,$8))
           AND ($10::boolean IS NULL OR (w.report_id IS NULL)=$10)
           AND ($11::boolean IS NULL OR (r.same_event_rationale IS NOT NULL)=$11)
           AND ($12::boolean IS NULL OR r.same_event_rationale IS NULL)
           AND ($13::uuid IS NULL OR r.recorded_by=$13)
           AND ($14::text IS NULL OR r.available_on >= $14::text::date)
         ORDER BY r.report_id LIMIT $9
         ) reports ORDER BY report_id"
    );
    let mut records: Vec<Report> = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(&filter.known_through)
        .bind(filter.after)
        .bind(filter.event_object_id)
        .bind(filter.event_representation_id)
        .bind(filter.source_object_id)
        .bind(filter.source_representation_id)
        .bind(i64::from(limit) + 1)
        .bind(filter.state.map(|state| match state {
            ReportState::Active => true,
            ReportState::Withdrawn => false,
        }))
        .bind(filter.report_kind.map(|kind| match kind {
            ReportKind::StrictOrder => false,
            ReportKind::SameEvent => true,
        }))
        .bind(filter.event_role.map(|role| match role {
            EventRole::Earlier => true,
            EventRole::Later => false,
        }))
        .bind(filter.recorded_by)
        .bind(&filter.available_from)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(decode_history)
        .collect::<Result<_, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|record| record.report_id)
    } else {
        None
    };
    Ok(Page {
        records,
        next_after,
    })
}

pub(super) async fn selected(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    known_through: &str,
    report_ids: &[Uuid],
) -> Result<Vec<Report>, WorkbenchError> {
    let sql = format!(
        "SELECT {REPORT_COLUMNS}, withdrawal_on, withdrawal_rationale, withdrawal_author,
                replacement_report_id, replaces_report_id
         FROM (
         SELECT r.*, {HISTORY_COLUMNS}
         FROM niccolo.event_order_reports r
         {HISTORY_JOINS}
         WHERE r.workspace_id=$1 AND r.situation_id=$2 AND r.available_on <= $3::text::date
           AND r.report_id=ANY($4::uuid[])
         ) selected ORDER BY report_id"
    );
    sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(known_through)
        .bind(report_ids)
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .map(decode_history)
        .collect()
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    report: Uuid,
    input: Input,
) -> Result<bool, WorkbenchError> {
    let mut tx = scoped(pool, workspace, false).await?;
    let created = record_in(&mut tx, workspace, situation, author, report, &input).await?;
    tx.commit().await?;
    Ok(created)
}

async fn record_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    report: Uuid,
    input: &Input,
) -> Result<bool, WorkbenchError> {
    let (left, right) = input.anchors();
    let source = input.source();
    let same_event_rationale = match input {
        Input::Order(_) if left.object_id != right.object_id => None,
        Input::SameEvent(link) if left != right && valid_text(&link.same_event_rationale, 4096) => {
            Some(link.same_event_rationale.as_str())
        }
        _ => return Err(WorkbenchError::Invalid),
    };
    if report.is_nil() || !calendar_date(input.available_on()) {
        return Err(WorkbenchError::Invalid);
    }
    let created = sqlx::query(
        "INSERT INTO niccolo.event_order_reports
           (workspace_id,situation_id,report_id,earlier_object_id,earlier_representation_id,
            later_object_id,later_representation_id,source_object_id,source_representation_id,
            available_on,recorded_by,same_event_rationale)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10::text::date,$11,$12
         WHERE NOT EXISTS (
           SELECT 1 FROM (VALUES ($4::uuid,$5::uuid),($6,$7),($8,$9)) AS anchor(object_id,representation_id)
           WHERE NOT EXISTS (
             SELECT 1 FROM niccolo.workbench_artifact_provenance p
             WHERE (p.workspace_id,p.situation_id,p.object_id,p.representation_id)
               =($1,$2,anchor.object_id,anchor.representation_id)
           )
         )
         ON CONFLICT (workspace_id,situation_id,report_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report)
    .bind(left.object_id)
    .bind(left.representation_id)
    .bind(right.object_id)
    .bind(right.representation_id)
    .bind(source.object_id)
    .bind(source.representation_id)
    .bind(input.available_on())
    .bind(author)
    .bind(same_event_rationale)
    .execute(&mut **tx)
    .await?
    .rows_affected() == 1;
    if !created {
        let previous = load(tx, workspace, situation, report, None)
            .await?
            .ok_or(WorkbenchError::Invisible)?;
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
    validate_withdrawal(&mut tx, workspace, situation, report_id, &withdrawal).await?;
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
    let replacement = input.replacement_report_id;
    if report_id == replacement {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    let withdrawal = Withdrawal {
        available_on: input.replacement.available_on().to_owned(),
        rationale: input.rationale,
        recorded_by: author,
        replacement_report_id: Some(replacement),
    };
    validate_withdrawal(&mut tx, workspace, situation, report_id, &withdrawal).await?;
    let recorded = record_in(
        &mut tx,
        workspace,
        situation,
        author,
        replacement,
        &input.replacement,
    )
    .await?;
    if !recorded {
        verify_withdrawal_replay(&mut tx, workspace, situation, report_id, &withdrawal).await?;
        tx.commit().await?;
        return Ok(false);
    }
    if !withdraw_in(&mut tx, workspace, situation, report_id, &withdrawal).await? {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok(true)
}

async fn validate_withdrawal(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    input: &Withdrawal,
) -> Result<(), WorkbenchError> {
    let rationale = input.rationale.trim();
    if !calendar_date(&input.available_on) || !valid_text(rationale, 4096) {
        return Err(WorkbenchError::Invalid);
    }
    let report = load(tx, workspace, situation, report_id, None)
        .await?
        .filter(|report| report.recorded_by == input.recorded_by)
        .ok_or(WorkbenchError::Invisible)?;
    if input.available_on.as_str() < report.input.available_on() {
        return Err(WorkbenchError::Invalid);
    }
    Ok(())
}

async fn withdraw_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    input: &Withdrawal,
) -> Result<bool, WorkbenchError> {
    let created = sqlx::query(
        "INSERT INTO niccolo.event_order_withdrawals
           (workspace_id,situation_id,report_id,available_on,rationale,recorded_by,replacement_report_id)
         VALUES ($1,$2,$3,$4::text::date,$5,$6,$7)
         ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(report_id)
    .bind(&input.available_on)
    .bind(input.rationale.trim())
    .bind(input.recorded_by)
    .bind(input.replacement_report_id)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !created {
        verify_withdrawal_replay(tx, workspace, situation, report_id, input).await?;
    }
    Ok(created)
}

async fn verify_withdrawal_replay(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    report_id: Uuid,
    input: &Withdrawal,
) -> Result<(), WorkbenchError> {
    let prior = withdrawal(tx, workspace, situation, report_id, None)
        .await?
        .ok_or(WorkbenchError::Conflict)?;
    if prior.available_on != input.available_on
        || prior.rationale != input.rationale.trim()
        || prior.recorded_by != input.recorded_by
        || prior.replacement_report_id != input.replacement_report_id
    {
        return Err(WorkbenchError::Conflict);
    }
    Ok(())
}
