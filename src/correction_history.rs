//! Bounded traversal of append-only correction chains.
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(crate) enum Stream {
    ArtifactRelationship,
    EventOrder,
    ExposureOrder,
    PublicProminence,
}

impl Stream {
    fn columns(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::ExposureOrder => (
                "exposure_order_report_withdrawals",
                "report_id",
                "replacement_report_id",
            ),
            Self::EventOrder => (
                "event_order_withdrawals",
                "report_id",
                "replacement_report_id",
            ),
            Self::PublicProminence => (
                "public_prominence_withdrawals",
                "record_id",
                "replacement_record_id",
            ),
            Self::ArtifactRelationship => (
                "artifact_relationship_withdrawals",
                "relationship_id",
                "replacement_relationship_id",
            ),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Transition {
    #[serde(rename = "prior_version_id")]
    pub(crate) prior: Uuid,
    #[serde(rename = "next_version_id")]
    pub(crate) next: Uuid,
    pub(crate) available_on: String,
    pub(crate) rationale: String,
    pub(crate) recorded_by: Uuid,
}

#[derive(Default, Serialize)]
pub(crate) struct Paths {
    pub(crate) predecessors: Vec<Transition>,
    pub(crate) successors: Vec<Transition>,
    pub(crate) predecessors_truncated: bool,
    pub(crate) successors_truncated: bool,
}

impl Paths {
    pub(crate) fn terminal(&self, start: Uuid) -> Option<Uuid> {
        if self.successors_truncated {
            None
        } else {
            Some(self.successors.last().map_or(start, |step| step.next))
        }
    }
}

type PathRow = (bool, i32, Uuid, Uuid, String, String, Uuid);

pub(crate) async fn paths(
    tx: &mut Transaction<'_, Postgres>,
    stream: Stream,
    workspace: Uuid,
    situation: Uuid,
    start: Uuid,
    known_through: Option<&str>,
) -> Result<Paths, sqlx::Error> {
    const MAX_DEPTH: i32 = 32;
    let availability = if matches!(stream, Stream::ExposureOrder) {
        "AND NOT EXISTS (
           SELECT 1 FROM niccolo.exposure_order_reports r
           JOIN niccolo.public_prominence_records e
             ON (e.workspace_id,e.situation_id,e.record_id)=(r.workspace_id,r.situation_id,r.exposure_record_id)
           WHERE (r.workspace_id,r.situation_id)=($1,$2)
             AND r.report_id IN (w.report_id,w.replacement_report_id)
             AND GREATEST(r.available_on,e.available_on)>$4::text::date
         )"
    } else {
        ""
    };
    let (table, id, replacement) = stream.columns();
    let sql = format!(
        "WITH RECURSIVE chain(backward,depth,cursor,visited,prior_id,next_id,available_on,rationale,recorded_by) AS (
           SELECT backward,0,$3::uuid,ARRAY[$3::uuid],NULL::uuid,NULL::uuid,NULL::date,NULL::text,NULL::uuid
           FROM (VALUES (false),(true)) directions(backward)
           UNION ALL
           SELECT c.backward,c.depth+1,
                  CASE WHEN c.backward THEN w.{id} ELSE w.{replacement} END,
                  c.visited || CASE WHEN c.backward THEN w.{id} ELSE w.{replacement} END,
                  w.{id},w.{replacement},w.available_on,w.rationale,w.recorded_by
           FROM chain c
           JOIN niccolo.{table} w ON (w.workspace_id,w.situation_id)=($1,$2)
             AND ((c.backward AND w.{replacement}=c.cursor) OR (NOT c.backward AND w.{id}=c.cursor))
           WHERE c.depth<$5 AND w.{replacement} IS NOT NULL
             AND ($4::text IS NULL OR w.available_on <= $4::text::date)
             {availability}
             AND NOT (CASE WHEN c.backward THEN w.{id} ELSE w.{replacement} END = ANY(c.visited))
         )
         SELECT backward,depth,prior_id,next_id,to_char(available_on,'YYYY-MM-DD'),rationale,recorded_by
         FROM chain WHERE depth>0 ORDER BY backward,depth",
    );
    let rows: Vec<PathRow> = sqlx::query_as(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(start)
        .bind(known_through)
        .bind(MAX_DEPTH + 1)
        .fetch_all(&mut **tx)
        .await?;
    let mut paths = Paths::default();
    for (backward, depth, prior, next, available_on, rationale, recorded_by) in rows {
        let (transitions, truncated) = if backward {
            (&mut paths.predecessors, &mut paths.predecessors_truncated)
        } else {
            (&mut paths.successors, &mut paths.successors_truncated)
        };
        if depth > MAX_DEPTH {
            *truncated = true;
        } else {
            transitions.push(Transition {
                prior,
                next,
                available_on,
                rationale,
                recorded_by,
            });
        }
    }
    Ok(paths)
}
