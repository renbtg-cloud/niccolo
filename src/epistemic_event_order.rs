//! Investigator-recorded strict precedence between exact event references.
use super::{
    WorkbenchError, detail_exposure::DetailSource, public_prominence::calendar_date, scoped,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub earlier: DetailSource,
    pub later: DetailSource,
    pub source: DetailSource,
    pub available_on: String,
}

#[derive(Clone, Serialize)]
pub struct Report {
    pub report_id: Uuid,
    #[serde(flatten)]
    pub input: Input,
    pub recorded_by: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    pub known_through: String,
}

const REPORT_COLUMNS: &str = "
  report_id, earlier_object_id, earlier_representation_id, later_object_id, later_representation_id,
  source_object_id, source_representation_id, to_char(available_on,'YYYY-MM-DD') AS available_on,
  recorded_by";

fn decode(row: PgRow) -> Result<Report, WorkbenchError> {
    Ok(Report {
        report_id: row.try_get("report_id")?,
        input: Input {
            earlier: DetailSource {
                object_id: row.try_get("earlier_object_id")?,
                representation_id: row.try_get("earlier_representation_id")?,
            },
            later: DetailSource {
                object_id: row.try_get("later_object_id")?,
                representation_id: row.try_get("later_representation_id")?,
            },
            source: DetailSource {
                object_id: row.try_get("source_object_id")?,
                representation_id: row.try_get("source_representation_id")?,
            },
            available_on: row.try_get("available_on")?,
        },
        recorded_by: row.try_get("recorded_by")?,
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
    let record = load(&mut tx, workspace, situation, report, Some(known_through))
        .await?
        .ok_or(WorkbenchError::Invisible)?;
    tx.commit().await?;
    Ok(record)
}

pub(super) async fn selected(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    known_through: &str,
    report_ids: &[Uuid],
) -> Result<Vec<Report>, WorkbenchError> {
    let sql = format!(
        "SELECT {REPORT_COLUMNS} FROM niccolo.event_order_reports
         WHERE workspace_id=$1 AND situation_id=$2 AND available_on <= $3::text::date
           AND report_id=ANY($4::uuid[]) ORDER BY report_id"
    );
    sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(known_through)
        .bind(report_ids)
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .map(decode)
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
    if report.is_nil()
        || input.earlier.object_id == input.later.object_id
        || !calendar_date(&input.available_on)
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, false).await?;
    let created = sqlx::query(
        "INSERT INTO niccolo.event_order_reports
           (workspace_id,situation_id,report_id,earlier_object_id,earlier_representation_id,
            later_object_id,later_representation_id,source_object_id,source_representation_id,
            available_on,recorded_by)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10::text::date,$11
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
    .bind(input.earlier.object_id)
    .bind(input.earlier.representation_id)
    .bind(input.later.object_id)
    .bind(input.later.representation_id)
    .bind(input.source.object_id)
    .bind(input.source.representation_id)
    .bind(&input.available_on)
    .bind(author)
    .execute(&mut *tx)
    .await?
    .rows_affected() == 1;
    if !created {
        let previous = load(&mut tx, workspace, situation, report, None)
            .await?
            .ok_or(WorkbenchError::Invisible)?;
        if previous.input != input || previous.recorded_by != author {
            return Err(WorkbenchError::Conflict);
        }
    }
    tx.commit().await?;
    Ok(created)
}
