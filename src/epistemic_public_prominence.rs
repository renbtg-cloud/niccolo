//! Attributed recognizability reports scoped by audience and two distinct dates.
use super::{WorkbenchError, detail_exposure::DetailSource, scoped, situation_visible, valid_text};
use crate::correction_history;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Cue {
    Name,
    Face,
    PublicRole,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Observation {
    RecognitionReported,
    NonRecognitionReported,
    ExposureReported,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub subject_actor_id: Uuid,
    pub audience_actor_id: Uuid,
    pub cue: Cue,
    pub observation: Observation,
    pub audience_scope: String,
    pub effective_from: Option<String>,
    pub effective_through: Option<String>,
    pub available_on: String,
    pub claim_object_id: Uuid,
    pub representation_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encountered_source: Option<DetailSource>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    pub subject_actor_id: Uuid,
    pub audience_actor_id: Uuid,
    pub cue: Option<Cue>,
    pub on: Option<String>,
    pub known_through: String,
}

#[derive(Serialize)]
pub struct Record {
    pub record_id: Uuid,
    #[serde(flatten)]
    pub input: Input,
    pub recorded_by: Uuid,
}

#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Coverage {
    RecordedReports,
    NoRecordedReports,
}

#[derive(Serialize)]
pub struct LookupResult {
    pub query: Lookup,
    coverage: Coverage,
    records: Vec<Record>,
    truncated: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EncountersQuery {
    pub source_object_id: Uuid,
    pub source_representation_id: Uuid,
    pub subject_actor_id: Option<Uuid>,
    pub audience_actor_id: Option<Uuid>,
    pub known_through: String,
    pub after: Option<Uuid>,
    pub limit: Option<u16>,
}

#[derive(Serialize)]
pub struct EncountersPage {
    pub records: Vec<Record>,
    pub next_after: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordQuery {
    pub known_through: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithdrawalInput {
    pub available_on: String,
    pub rationale: String,
}

#[derive(Serialize)]
pub struct Withdrawal {
    pub available_on: String,
    pub rationale: String,
    pub recorded_by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement_record_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct RecordHistory {
    #[serde(flatten)]
    record: Record,
    #[serde(skip_serializing_if = "Option::is_none")]
    withdrawal: Option<Withdrawal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaces_record_id: Option<Uuid>,
}

pub(super) async fn withdrawal_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    record: Uuid,
    known_through: Option<&str>,
) -> Result<Option<Withdrawal>, WorkbenchError> {
    let row: Option<(String, String, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT to_char(available_on,'YYYY-MM-DD'),rationale,recorded_by,replacement_record_id
         FROM niccolo.public_prominence_withdrawals
         WHERE (workspace_id,situation_id,record_id)=($1,$2,$3)
           AND ($4::text IS NULL OR available_on <= $4::text::date)",
    )
    .bind(workspace)
    .bind(situation)
    .bind(record)
    .bind(known_through)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(
        |(available_on, rationale, recorded_by, replacement_record_id)| Withdrawal {
            available_on,
            rationale,
            recorded_by,
            replacement_record_id,
        },
    ))
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    record: Uuid,
    query: RecordQuery,
) -> Result<RecordHistory, WorkbenchError> {
    if !calendar_date(&query.known_through) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let visible = find_record(&mut tx, workspace, situation, record)
        .await?
        .filter(|entry| entry.input.available_on <= query.known_through)
        .ok_or(WorkbenchError::Invisible)?;
    let withdrawal = withdrawal_in(
        &mut tx,
        workspace,
        situation,
        record,
        Some(&query.known_through),
    )
    .await?;
    let replaces_record_id = sqlx::query_scalar(
        "SELECT record_id FROM niccolo.public_prominence_withdrawals
         WHERE (workspace_id,situation_id,replacement_record_id)=($1,$2,$3)
           AND available_on <= $4::text::date",
    )
    .bind(workspace)
    .bind(situation)
    .bind(record)
    .bind(&query.known_through)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(RecordHistory {
        record: visible,
        withdrawal,
        replaces_record_id,
    })
}

#[derive(Serialize)]
pub struct Lineage {
    record_id: Uuid,
    known_through: String,
    #[serde(flatten)]
    paths: correction_history::Paths,
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal_withdrawal: Option<TerminalWithdrawal>,
}

#[derive(Serialize)]
struct TerminalWithdrawal {
    record_id: Uuid,
    #[serde(flatten)]
    withdrawal: Withdrawal,
}

pub async fn lineage(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    record: Uuid,
    query: RecordQuery,
) -> Result<Lineage, WorkbenchError> {
    if !calendar_date(&query.known_through) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    find_record(&mut tx, workspace, situation, record)
        .await?
        .filter(|entry| entry.input.available_on <= query.known_through)
        .ok_or(WorkbenchError::Invisible)?;
    let cutoff = Some(query.known_through.as_str());
    let paths = correction_history::paths(
        &mut tx,
        correction_history::Stream::PublicProminence,
        workspace,
        situation,
        record,
        cutoff,
    )
    .await?;
    let terminal_withdrawal = if let Some(terminal) = paths.terminal(record) {
        withdrawal_in(&mut tx, workspace, situation, terminal, cutoff)
            .await?
            .filter(|entry| entry.replacement_record_id.is_none())
            .map(|withdrawal| TerminalWithdrawal {
                record_id: terminal,
                withdrawal,
            })
    } else {
        None
    };
    tx.commit().await?;
    Ok(Lineage {
        record_id: record,
        known_through: query.known_through,
        paths,
        terminal_withdrawal,
    })
}

pub async fn withdraw(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    record: Uuid,
    input: WithdrawalInput,
) -> Result<bool, WorkbenchError> {
    let mut tx = scoped(pool, workspace, false).await?;
    validate_withdrawal(&mut tx, workspace, situation, author, record, &input).await?;
    let created = withdraw_in(&mut tx, workspace, situation, author, record, &input, None).await?;
    tx.commit().await?;
    Ok(created)
}

async fn validate_withdrawal(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    record: Uuid,
    input: &WithdrawalInput,
) -> Result<(), WorkbenchError> {
    let rationale = input.rationale.trim();
    if !calendar_date(&input.available_on) || !valid_text(rationale, 4096) {
        return Err(WorkbenchError::Invalid);
    }
    let original = find_record(tx, workspace, situation, record)
        .await?
        .filter(|entry| entry.recorded_by == author)
        .ok_or(WorkbenchError::Invisible)?;
    if input.available_on < original.input.available_on {
        return Err(WorkbenchError::Invalid);
    }
    Ok(())
}

async fn withdraw_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    record: Uuid,
    input: &WithdrawalInput,
    replacement: Option<Uuid>,
) -> Result<bool, WorkbenchError> {
    let created = sqlx::query(
        "INSERT INTO niccolo.public_prominence_withdrawals
          (workspace_id,situation_id,record_id,available_on,rationale,recorded_by,replacement_record_id)
         VALUES ($1,$2,$3,$4::text::date,$5,$6,$7) ON CONFLICT DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(record)
    .bind(&input.available_on)
    .bind(input.rationale.trim())
    .bind(author)
    .bind(replacement)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 1;
    if !created {
        verify_withdrawal_replay(tx, workspace, situation, author, record, input, replacement)
            .await?;
    }
    Ok(created)
}

async fn verify_withdrawal_replay(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    record: Uuid,
    input: &WithdrawalInput,
    replacement: Option<Uuid>,
) -> Result<(), WorkbenchError> {
    let previous = withdrawal_in(tx, workspace, situation, record, None)
        .await?
        .ok_or(WorkbenchError::Conflict)?;
    if previous.available_on != input.available_on
        || previous.rationale != input.rationale.trim()
        || previous.recorded_by != author
        || previous.replacement_record_id != replacement
    {
        return Err(WorkbenchError::Conflict);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrectionInput {
    pub replacement_record_id: Uuid,
    pub rationale: String,
    pub replacement: Input,
}

pub async fn correct(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    record: Uuid,
    input: CorrectionInput,
) -> Result<bool, WorkbenchError> {
    let replacement = input.replacement_record_id;
    if replacement == record {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    let withdrawal = WithdrawalInput {
        available_on: input.replacement.available_on.clone(),
        rationale: input.rationale,
    };
    validate_withdrawal(&mut tx, workspace, situation, author, record, &withdrawal).await?;
    let created = record_in(
        &mut tx,
        workspace,
        situation,
        author,
        replacement,
        &input.replacement,
    )
    .await?;
    if !created {
        verify_withdrawal_replay(
            &mut tx,
            workspace,
            situation,
            author,
            record,
            &withdrawal,
            Some(replacement),
        )
        .await?;
        tx.commit().await?;
        return Ok(false);
    }
    if !withdraw_in(
        &mut tx,
        workspace,
        situation,
        author,
        record,
        &withdrawal,
        Some(replacement),
    )
    .await?
    {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok(true)
}

const LOOKUP_LIMIT: i64 = 100;
const RECORD_COLUMNS: &str = "
    record_id, subject_actor_id, audience_actor_id, cue, observation, audience_scope,
    to_char(effective_from, 'YYYY-MM-DD') AS effective_from,
    to_char(effective_through, 'YYYY-MM-DD') AS effective_through,
    to_char(available_on, 'YYYY-MM-DD') AS available_on,
    claim_object_id, representation_id, encountered_object_id, encountered_representation_id,
    recorded_by";

pub(crate) fn calendar_date(value: &str) -> bool {
    let b = value.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b[..4]
            .iter()
            .chain(&b[5..7])
            .chain(&b[8..])
            .all(u8::is_ascii_digit)
    {
        return false;
    }
    let year: u16 = value[..4].parse().unwrap();
    let month: u8 = value[5..7].parse().unwrap();
    let day: u8 = value[8..].parse().unwrap();
    let days = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    year != 0 && (1..=days).contains(&day)
}

pub(super) fn calendar_range(from: &str, through: &str) -> bool {
    calendar_date(from) && calendar_date(through) && from <= through
}

fn encode(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}

fn decode<T: DeserializeOwned>(row: &PgRow, column: &str) -> Result<T, WorkbenchError> {
    serde_json::from_value(serde_json::Value::String(row.try_get(column)?))
        .map_err(|_| WorkbenchError::Invalid)
}

fn record_from_row(row: PgRow) -> Result<Record, WorkbenchError> {
    let encountered_object: Option<Uuid> = row.try_get("encountered_object_id")?;
    let encountered_representation: Option<Uuid> = row.try_get("encountered_representation_id")?;
    Ok(Record {
        record_id: row.try_get("record_id")?,
        input: Input {
            subject_actor_id: row.try_get("subject_actor_id")?,
            audience_actor_id: row.try_get("audience_actor_id")?,
            cue: decode(&row, "cue")?,
            observation: decode(&row, "observation")?,
            audience_scope: row.try_get("audience_scope")?,
            effective_from: row.try_get("effective_from")?,
            effective_through: row.try_get("effective_through")?,
            available_on: row.try_get("available_on")?,
            claim_object_id: row.try_get("claim_object_id")?,
            representation_id: row.try_get("representation_id")?,
            encountered_source: encountered_object.zip(encountered_representation).map(
                |(object_id, representation_id)| DetailSource {
                    object_id,
                    representation_id,
                },
            ),
        },
        recorded_by: row.try_get("recorded_by")?,
    })
}

pub(super) async fn find_record(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    record_id: Uuid,
) -> Result<Option<Record>, WorkbenchError> {
    let sql = format!(
        "SELECT {RECORD_COLUMNS} FROM niccolo.public_prominence_records
         WHERE workspace_id=$1 AND situation_id=$2 AND record_id=$3"
    );
    sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(record_id)
        .fetch_optional(&mut **tx)
        .await?
        .map(record_from_row)
        .transpose()
}

async fn ensure_scope(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    subject: Uuid,
    audience: Uuid,
) -> Result<(), WorkbenchError> {
    if subject == audience {
        return Err(WorkbenchError::Invalid);
    }
    let actors_visible: bool = sqlx::query_scalar(
        "SELECT count(*) = 2 FROM niccolo.actors
         WHERE workspace_id=$1 AND actor_id IN ($2, $3)",
    )
    .bind(workspace)
    .bind(subject)
    .bind(audience)
    .fetch_one(&mut **tx)
    .await?;
    if actors_visible && situation_visible(tx, workspace, situation).await? {
        return Ok(());
    }
    Err(WorkbenchError::Invisible)
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    record_id: Uuid,
    input: Input,
) -> Result<bool, WorkbenchError> {
    let mut tx = scoped(pool, workspace, false).await?;
    let created = record_in(&mut tx, workspace, situation, author, record_id, &input).await?;
    tx.commit().await?;
    Ok(created)
}

async fn record_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    author: Uuid,
    record_id: Uuid,
    input: &Input,
) -> Result<bool, WorkbenchError> {
    if record_id.is_nil() {
        return Err(WorkbenchError::Invalid);
    }
    let dates_valid = match (
        input.effective_from.as_deref(),
        input.effective_through.as_deref(),
    ) {
        (Some(from), Some(through)) => calendar_range(from, through),
        (None, None) => input.observation == Observation::ExposureReported,
        _ => false,
    };
    if !valid_text(&input.audience_scope, 2048)
        || !calendar_date(&input.available_on)
        || !dates_valid
        || (input.encountered_source.is_some()
            && input.observation != Observation::ExposureReported)
    {
        return Err(WorkbenchError::Invalid);
    }
    ensure_scope(
        tx,
        workspace,
        situation,
        input.subject_actor_id,
        input.audience_actor_id,
    )
    .await?;
    let written = sqlx::query(
        "INSERT INTO niccolo.public_prominence_records
           (workspace_id, situation_id, record_id, subject_actor_id, audience_actor_id, cue,
            observation, audience_scope, effective_from, effective_through, available_on,
            claim_object_id, representation_id, recorded_by,
            encountered_object_id, encountered_representation_id)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9::text::date,$10::text::date,$11::text::date,$12,$13,$14,$15,$16
         WHERE EXISTS (
           SELECT 1 FROM niccolo.workbench_artifact_provenance p
           JOIN niccolo.epistemic_situation_propositions m ON
             (m.workspace_id,m.situation_id,m.proposition_id) = (p.workspace_id,p.situation_id,p.object_id)
           WHERE (p.workspace_id,p.situation_id,p.object_id,p.representation_id) = ($1,$2,$12,$13)
         ) AND ($15::uuid IS NULL OR EXISTS (
           SELECT 1 FROM niccolo.workbench_artifact_provenance p
           WHERE (p.workspace_id,p.situation_id,p.object_id,p.representation_id) = ($1,$2,$15,$16)
         ))
         ON CONFLICT (workspace_id, situation_id, record_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(situation)
    .bind(record_id)
    .bind(input.subject_actor_id)
    .bind(input.audience_actor_id)
    .bind(encode(input.cue))
    .bind(encode(input.observation))
    .bind(&input.audience_scope)
    .bind(&input.effective_from)
    .bind(&input.effective_through)
    .bind(&input.available_on)
    .bind(input.claim_object_id)
    .bind(input.representation_id)
    .bind(author)
    .bind(input.encountered_source.as_ref().map(|source| source.object_id))
    .bind(input.encountered_source.as_ref().map(|source| source.representation_id))
    .execute(&mut **tx)
    .await?
    .rows_affected() == 1;
    if !written {
        let stored = find_record(tx, workspace, situation, record_id)
            .await?
            .ok_or(WorkbenchError::Invisible)?;
        if &stored.input != input || stored.recorded_by != author {
            return Err(WorkbenchError::Conflict);
        }
    }
    Ok(written)
}

pub async fn lookup(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: Lookup,
) -> Result<LookupResult, WorkbenchError> {
    if query.on.as_deref().is_some_and(|date| !calendar_date(date))
        || !calendar_date(&query.known_through)
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    ensure_scope(
        &mut tx,
        workspace,
        situation,
        query.subject_actor_id,
        query.audience_actor_id,
    )
    .await?;
    let sql = format!(
        "SELECT {RECORD_COLUMNS} FROM niccolo.public_prominence_records p
         WHERE workspace_id=$1 AND situation_id=$2 AND subject_actor_id=$3 AND audience_actor_id=$4
           AND (($5::text IS NULL AND effective_from IS NULL)
                OR $5::text::date BETWEEN effective_from AND effective_through)
           AND available_on <= $6::text::date AND ($7::text IS NULL OR cue=$7)
           AND NOT EXISTS (
             SELECT 1 FROM niccolo.public_prominence_withdrawals w
             WHERE (w.workspace_id,w.situation_id,w.record_id)=(p.workspace_id,p.situation_id,p.record_id)
               AND w.available_on <= $6::text::date
           )
         ORDER BY available_on, recorded_at, record_id LIMIT $8"
    );
    let mut records = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(query.subject_actor_id)
        .bind(query.audience_actor_id)
        .bind(&query.on)
        .bind(&query.known_through)
        .bind(query.cue.map(encode))
        .bind(LOOKUP_LIMIT + 1)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(record_from_row)
        .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let truncated = records.len() > LOOKUP_LIMIT as usize;
    records.truncate(LOOKUP_LIMIT as usize);
    let coverage = if records.is_empty() {
        Coverage::NoRecordedReports
    } else {
        Coverage::RecordedReports
    };
    Ok(LookupResult {
        query,
        coverage,
        records,
        truncated,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogQuery {
    known_through: String,
    on: Option<String>,
    encountered_object_id: Option<Uuid>,
    encountered_representation_id: Option<Uuid>,
    recorded_by: Option<Uuid>,
    state: Option<CatalogState>,
    claim_object_id: Option<Uuid>,
    representation_id: Option<Uuid>,
    cue: Option<Cue>,
    observation: Option<Observation>,
    subject_actor_id: Option<Uuid>,
    audience_actor_id: Option<Uuid>,
    after: Option<Uuid>,
    limit: Option<u16>,
}

#[derive(Serialize)]
pub struct CatalogPage {
    records: Vec<RecordHistory>,
    next_after: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum CatalogState {
    Active,
    Withdrawn,
}

pub async fn catalog(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: CatalogQuery,
) -> Result<CatalogPage, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || !calendar_date(&query.known_through)
        || query.claim_object_id.is_some() != query.representation_id.is_some()
        || query.encountered_object_id.is_some() != query.encountered_representation_id.is_some()
        || query.on.as_deref().is_some_and(|on| !calendar_date(on))
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    if !situation_visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    let sql = format!(
        "SELECT {RECORD_COLUMNS}, withdrawal_on, withdrawal_rationale, withdrawal_author,
                replacement_record_id, replaces_record_id
         FROM (
            SELECT p.*, to_char(w.available_on,'YYYY-MM-DD') AS withdrawal_on,
                   w.rationale AS withdrawal_rationale, w.recorded_by AS withdrawal_author,
                   w.replacement_record_id AS replacement_record_id, prior.record_id AS replaces_record_id
            FROM niccolo.public_prominence_records p
            LEFT JOIN niccolo.public_prominence_withdrawals w
              ON (w.workspace_id,w.situation_id,w.record_id)=(p.workspace_id,p.situation_id,p.record_id)
             AND w.available_on <= $3::text::date
            LEFT JOIN niccolo.public_prominence_withdrawals prior
              ON (prior.workspace_id,prior.situation_id,prior.replacement_record_id)=(p.workspace_id,p.situation_id,p.record_id)
             AND prior.available_on <= $3::text::date
            WHERE (p.workspace_id,p.situation_id)=($1,$2) AND p.available_on <= $3::text::date
              AND ($4::uuid IS NULL OR p.record_id > $4)
              AND ($6::uuid IS NULL OR p.subject_actor_id=$6)
              AND ($7::uuid IS NULL OR p.audience_actor_id=$7)
              AND ($8::text IS NULL OR p.cue=$8)
              AND ($9::text IS NULL OR p.observation=$9)
              AND ($10::uuid IS NULL OR (p.claim_object_id,p.representation_id)=($10,$11))
              AND ($12::boolean IS NULL OR (w.record_id IS NULL)=$12)
              AND ($13::uuid IS NULL OR p.recorded_by=$13)
              AND ($14::text IS NULL OR $14::text::date BETWEEN p.effective_from AND p.effective_through)
              AND ($15::uuid IS NULL OR (p.encountered_object_id,p.encountered_representation_id)=($15,$16))
            ORDER BY p.record_id LIMIT $5
         ) catalog ORDER BY record_id"
    );
    let mut records = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(&query.known_through)
        .bind(query.after)
        .bind(i64::from(limit) + 1)
        .bind(query.subject_actor_id)
        .bind(query.audience_actor_id)
        .bind(query.cue.map(encode))
        .bind(query.observation.map(encode))
        .bind(query.claim_object_id)
        .bind(query.representation_id)
        .bind(
            query
                .state
                .map(|state| matches!(state, CatalogState::Active)),
        )
        .bind(query.recorded_by)
        .bind(&query.on)
        .bind(query.encountered_object_id)
        .bind(query.encountered_representation_id)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(history_from_row)
        .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|entry| entry.record.record_id)
    } else {
        None
    };
    Ok(CatalogPage {
        records,
        next_after,
    })
}

fn history_from_row(row: PgRow) -> Result<RecordHistory, WorkbenchError> {
    let available_on: Option<String> = row.try_get("withdrawal_on")?;
    let withdrawal = available_on
        .map(|available_on| {
            Ok::<_, sqlx::Error>(Withdrawal {
                available_on,
                rationale: row.try_get("withdrawal_rationale")?,
                recorded_by: row.try_get("withdrawal_author")?,
                replacement_record_id: row.try_get("replacement_record_id")?,
            })
        })
        .transpose()?;
    Ok(RecordHistory {
        replaces_record_id: row.try_get("replaces_record_id")?,
        record: record_from_row(row)?,
        withdrawal,
    })
}

pub async fn encounters(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: EncountersQuery,
) -> Result<EncountersPage, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) || !calendar_date(&query.known_through) {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    if !situation_visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    let sql = format!(
        "SELECT {RECORD_COLUMNS} FROM niccolo.public_prominence_records p
         WHERE (workspace_id,situation_id,encountered_object_id,encountered_representation_id)
             = ($1,$2,$3,$4)
           AND available_on <= $5::text::date AND ($6::uuid IS NULL OR record_id > $6)
           AND NOT EXISTS (
             SELECT 1 FROM niccolo.public_prominence_withdrawals w
             WHERE (w.workspace_id,w.situation_id,w.record_id)=(p.workspace_id,p.situation_id,p.record_id)
               AND w.available_on <= $5::text::date
           )
           AND ($7::uuid IS NULL OR subject_actor_id=$7)
           AND ($8::uuid IS NULL OR audience_actor_id=$8)
         ORDER BY record_id LIMIT $9"
    );
    let mut records = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(query.source_object_id)
        .bind(query.source_representation_id)
        .bind(query.known_through)
        .bind(query.after)
        .bind(query.subject_actor_id)
        .bind(query.audience_actor_id)
        .bind(i64::from(limit) + 1)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(record_from_row)
        .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|record| record.record_id)
    } else {
        None
    };
    Ok(EncountersPage {
        records,
        next_after,
    })
}
