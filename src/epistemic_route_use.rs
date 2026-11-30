//! Human decisions about whether to use an authored support route.
use super::object_available_in_situation;
use super::{
    GroundingRouteRef, WorkbenchError, artifact_dependence, detail_exposure, scoped,
    situation_visible, valid_text,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Disposition {
    Use,
    Suspend,
}

impl Disposition {
    fn db_value(self) -> &'static str {
        match self {
            Self::Use => "USE",
            Self::Suspend => "SUSPEND",
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(
    tag = "state",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum ExpectedRouteState {
    NoDecision,
    Decision { event_id: Uuid },
}

impl ExpectedRouteState {
    fn event_id(self) -> Option<Uuid> {
        match self {
            Self::NoDecision => None,
            Self::Decision { event_id } => Some(event_id),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub argument_id: Uuid,
    pub grounding_set_id: Uuid,
    pub disposition: Disposition,
    pub rationale: String,
    pub review: detail_exposure::Input,
    pub expected_review_sha256: Option<String>,
    pub expected_route_state: Option<ExpectedRouteState>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactDependenceInput {
    pub argument_id: Uuid,
    pub grounding_set_id: Uuid,
    pub disposition: Disposition,
    pub rationale: String,
    pub relationship_id: Uuid,
    pub via_relationship_id: Option<Uuid>,
    pub expected_review_sha256: Option<String>,
    pub expected_route_state: Option<ExpectedRouteState>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvestigatorInput {
    pub argument_id: Uuid,
    pub grounding_set_id: Uuid,
    pub disposition: Disposition,
    pub rationale: String,
    pub basis_object_ids: Vec<Uuid>,
    pub expected_route_state: ExpectedRouteState,
}

enum ReviewBasis {
    Investigator(Vec<Uuid>),
    Exposure(detail_exposure::Input),
    ArtifactDependence {
        relationship_id: Uuid,
        via_relationship_id: Option<Uuid>,
    },
}

struct Choice {
    route: GroundingRouteRef,
    disposition: Disposition,
    rationale: String,
    basis: ReviewBasis,
    expected_review_sha256: Option<String>,
    expected_route_state: Option<ExpectedRouteState>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Decision {
    pub event_id: Uuid,
    pub route: GroundingRouteRef,
    pub disposition: Disposition,
    pub rationale: String,
    pub recorded_by: Uuid,
    pub recorded_at: String,
    pub basis: Value,
}

type StoredRouteDecisionRow = (Uuid, Uuid, Uuid, String, String, Uuid, String, String);

async fn load(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    event_id: Option<Uuid>,
) -> Result<Vec<Decision>, WorkbenchError> {
    let rows: Vec<StoredRouteDecisionRow> = sqlx::query_as(
        "SELECT event_id, argument_id, grounding_set_id, disposition, rationale, recorded_by,
                recorded_at::text, basis::text
         FROM niccolo.epistemic_route_use_decisions
         WHERE workspace_id=$1 AND situation_id=$2 AND ($3::uuid IS NULL OR event_id=$3)
         ORDER BY event_no",
    )
    .bind(workspace)
    .bind(situation)
    .bind(event_id)
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter().map(read_decision).collect()
}

fn read_decision(
    (
        event_id,
        argument_id,
        grounding_set_id,
        disposition,
        rationale,
        recorded_by,
        recorded_at,
        basis,
    ): StoredRouteDecisionRow,
) -> Result<Decision, WorkbenchError> {
    Ok(Decision {
        event_id,
        route: GroundingRouteRef {
            argument_id,
            grounding_set_id,
        },
        disposition: match disposition.as_str() {
            "USE" => Disposition::Use,
            "SUSPEND" => Disposition::Suspend,
            _ => return Err(WorkbenchError::Invalid),
        },
        rationale,
        recorded_by,
        recorded_at,
        basis: serde_json::from_str(&basis).map_err(|_| WorkbenchError::Invalid)?,
    })
}

#[derive(Serialize)]
pub struct DecisionRecord {
    pub decision: Decision,
    pub previous_event_id: Option<Uuid>,
    pub next_event_id: Option<Uuid>,
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    event_id: Uuid,
) -> Result<DecisionRecord, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let decision = load(&mut tx, workspace, situation, Some(event_id))
        .await?
        .pop()
        .ok_or(WorkbenchError::Invisible)?;
    let (previous_event_id, next_event_id) = sqlx::query_as(
        "SELECT
           (SELECT previous.event_id FROM niccolo.epistemic_route_use_decisions previous
            WHERE (previous.workspace_id,previous.situation_id,previous.argument_id,previous.grounding_set_id)
                  =(selected.workspace_id,selected.situation_id,selected.argument_id,selected.grounding_set_id)
              AND previous.event_no < selected.event_no ORDER BY previous.event_no DESC LIMIT 1),
           (SELECT following.event_id FROM niccolo.epistemic_route_use_decisions following
            WHERE (following.workspace_id,following.situation_id,following.argument_id,following.grounding_set_id)
                  =(selected.workspace_id,selected.situation_id,selected.argument_id,selected.grounding_set_id)
              AND following.event_no > selected.event_no ORDER BY following.event_no LIMIT 1)
         FROM niccolo.epistemic_route_use_decisions selected
         WHERE selected.workspace_id=$1 AND selected.situation_id=$2 AND selected.event_id=$3",
    )
    .bind(workspace)
    .bind(situation)
    .bind(event_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(DecisionRecord {
        decision,
        previous_event_id,
        next_event_id,
    })
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BasisKind {
    DetailExposure,
    ArtifactDependence,
    Investigator,
}

impl BasisKind {
    fn identity_key(self) -> &'static str {
        match self {
            Self::DetailExposure => "exposure_record_id",
            Self::ArtifactDependence => "relationship_id",
            Self::Investigator => "basis_object_ids",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListQuery {
    pub limit: Option<u16>,
    pub before: Option<Uuid>,
    pub as_of_event_id: Option<Uuid>,
    pub argument_id: Option<Uuid>,
    pub grounding_set_id: Option<Uuid>,
    pub disposition: Option<Disposition>,
    pub recorded_by: Option<Uuid>,
    pub basis_kind: Option<BasisKind>,
    pub basis_id: Option<Uuid>,
    #[serde(default)]
    pub latest_only: bool,
    pub include_basis: Option<bool>,
}

#[derive(Serialize)]
pub struct DecisionPage {
    records: Vec<Decision>,
    next_before: Option<Uuid>,
}

async fn event_number(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    event: Option<Uuid>,
) -> Result<Option<i64>, WorkbenchError> {
    let Some(event) = event else {
        return Ok(None);
    };
    let number = sqlx::query_scalar(
        "SELECT event_no FROM niccolo.epistemic_route_use_decisions
         WHERE workspace_id=$1 AND situation_id=$2 AND event_id=$3",
    )
    .bind(workspace)
    .bind(situation)
    .bind(event)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(WorkbenchError::Invisible)?;
    Ok(Some(number))
}

pub async fn list(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: ListQuery,
) -> Result<DecisionPage, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || query.grounding_set_id.is_some() && query.argument_id.is_none()
        || query.basis_id.is_some() && query.basis_kind.is_none()
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    if !situation_visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    let before = event_number(&mut tx, workspace, situation, query.before).await?;
    let as_of = event_number(&mut tx, workspace, situation, query.as_of_event_id).await?;
    let rows: Vec<StoredRouteDecisionRow> = sqlx::query_as(
        "SELECT event_id, argument_id, grounding_set_id, disposition, rationale, recorded_by,
                recorded_at::text, CASE WHEN $13 THEN basis::text ELSE 'null' END
         FROM niccolo.epistemic_route_use_decisions selected
         WHERE workspace_id=$1 AND situation_id=$2 AND ($4::bigint IS NULL OR event_no < $4)
           AND ($11::bigint IS NULL OR selected.event_no <= $11)
           AND (NOT $10 OR NOT EXISTS (
             SELECT 1 FROM niccolo.epistemic_route_use_decisions newer
             WHERE (newer.workspace_id,newer.situation_id,newer.argument_id,newer.grounding_set_id)
                   =(selected.workspace_id,selected.situation_id,selected.argument_id,selected.grounding_set_id)
               AND newer.event_no > selected.event_no
               AND ($11::bigint IS NULL OR newer.event_no <= $11)
           ))
           AND ($5::uuid IS NULL OR argument_id=$5)
           AND ($6::uuid IS NULL OR grounding_set_id=$6)
           AND ($7::text IS NULL OR disposition=$7)
           AND ($8::uuid IS NULL OR recorded_by=$8)
           AND ($9::text IS NULL OR (basis->'input') ? $9)
           AND ($12::text IS NULL OR (basis->'input'->>$9)=$12
                OR ($9='basis_object_ids' AND (basis->'input'->$9) ? $12))
         ORDER BY event_no DESC LIMIT $3",
    )
    .bind(workspace)
    .bind(situation)
    .bind(i64::from(limit) + 1)
    .bind(before)
    .bind(query.argument_id)
    .bind(query.grounding_set_id)
    .bind(query.disposition.map(Disposition::db_value))
    .bind(query.recorded_by)
    .bind(query.basis_kind.map(BasisKind::identity_key))
    .bind(query.latest_only)
    .bind(as_of)
    .bind(query.basis_id.map(|id| id.to_string()))
    .bind(query.include_basis.unwrap_or(true))
    .fetch_all(&mut *tx)
    .await?;
    let mut records = rows
        .into_iter()
        .map(read_decision)
        .collect::<Result<Vec<_>, _>>()?;
    let next_before = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|decision| decision.event_id)
    } else {
        None
    };
    tx.commit().await?;
    Ok(DecisionPage {
        records,
        next_before,
    })
}

pub(super) async fn history(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
) -> Result<Vec<Decision>, WorkbenchError> {
    load(tx, workspace, situation, None).await
}

#[derive(Serialize)]
pub(super) struct ReconsiderableSuspension {
    #[serde(flatten)]
    pub route: GroundingRouteRef,
    pub suspension_event_id: Uuid,
}

pub(super) async fn reconsiderable_suspensions(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    comparison: &Value,
    withdrawal_cutoff: Option<&str>,
) -> Result<Vec<ReconsiderableSuspension>, WorkbenchError> {
    // A newer use or suspension on a different basis takes precedence over an
    // earlier suspension attributed to the selected sequence.
    let rows: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT argument_id, grounding_set_id, event_id
         FROM (
           SELECT DISTINCT ON (argument_id, grounding_set_id)
             argument_id, grounding_set_id, event_id, disposition, basis
           FROM niccolo.epistemic_route_use_decisions
           WHERE workspace_id=$1 AND situation_id=$2
           ORDER BY argument_id, grounding_set_id, event_no DESC
         ) latest
         WHERE disposition='SUSPEND' AND (basis->'input') @> $3::text::jsonb
           AND ($4::text IS NULL OR EXISTS (
             SELECT 1 FROM niccolo.public_prominence_withdrawals w
             WHERE w.workspace_id=$1 AND w.situation_id=$2
               AND w.record_id=(basis->'input'->>'exposure_record_id')::uuid
               AND w.available_on <= $4::text::date
           ) OR EXISTS (
             SELECT 1 FROM jsonb_array_elements(COALESCE(basis->'result'->'order_reports','[]')) original
             JOIN niccolo.exposure_order_report_withdrawals w
               ON w.workspace_id=$1 AND w.situation_id=$2
               AND w.report_id=(original->>'report_id')::uuid
             WHERE w.available_on <= $4::text::date
           ) OR EXISTS (
             SELECT 1 FROM jsonb_array_elements(COALESCE(basis->'result'->'chronology'->'left_before_right','[]')) original
             JOIN niccolo.event_order_withdrawals w
               ON w.workspace_id=$1 AND w.situation_id=$2
               AND w.report_id=(original->>'report_id')::uuid
             WHERE w.available_on <= $4::text::date
           ))
         ORDER BY argument_id, grounding_set_id",
    )
    .bind(workspace)
    .bind(situation)
    .bind(comparison.to_string())
    .bind(withdrawal_cutoff)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(argument_id, grounding_set_id, suspension_event_id)| ReconsiderableSuspension {
                route: GroundingRouteRef {
                    argument_id,
                    grounding_set_id,
                },
                suspension_event_id,
            },
        )
        .collect())
}

pub async fn record(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    event_id: Uuid,
    author: Uuid,
    input: Input,
) -> Result<(Decision, bool), WorkbenchError> {
    record_choice(
        pool,
        workspace,
        situation,
        event_id,
        author,
        Choice {
            route: GroundingRouteRef {
                argument_id: input.argument_id,
                grounding_set_id: input.grounding_set_id,
            },
            disposition: input.disposition,
            rationale: input.rationale,
            basis: ReviewBasis::Exposure(input.review),
            expected_review_sha256: input.expected_review_sha256,
            expected_route_state: input.expected_route_state,
        },
    )
    .await
}

pub async fn record_investigator(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    event_id: Uuid,
    author: Uuid,
    mut input: InvestigatorInput,
) -> Result<(Decision, bool), WorkbenchError> {
    if !(1..=16).contains(&input.basis_object_ids.len()) {
        return Err(WorkbenchError::Invalid);
    }
    input.basis_object_ids.sort_unstable();
    if input.basis_object_ids[0].is_nil()
        || input
            .basis_object_ids
            .windows(2)
            .any(|pair| pair[0] == pair[1])
    {
        return Err(WorkbenchError::Invalid);
    }
    record_choice(
        pool,
        workspace,
        situation,
        event_id,
        author,
        Choice {
            route: GroundingRouteRef {
                argument_id: input.argument_id,
                grounding_set_id: input.grounding_set_id,
            },
            disposition: input.disposition,
            rationale: input.rationale,
            basis: ReviewBasis::Investigator(input.basis_object_ids),
            expected_review_sha256: None,
            expected_route_state: Some(input.expected_route_state),
        },
    )
    .await
}

async fn investigator_basis(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    objects: &[Uuid],
) -> Result<Value, WorkbenchError> {
    let mut materials = Vec::with_capacity(objects.len());
    for &object in objects {
        let kind = object_available_in_situation(tx, workspace, situation, object)
            .await?
            .ok_or(WorkbenchError::Invisible)?;
        let mut representations: Vec<Uuid> = sqlx::query_scalar(
            "SELECT representation_id FROM niccolo.workbench_artifact_provenance
             WHERE (workspace_id,situation_id,object_id)=($1,$2,$3)
             ORDER BY representation_id LIMIT 17",
        )
        .bind(workspace)
        .bind(situation)
        .bind(object)
        .fetch_all(&mut **tx)
        .await?;
        let truncated = representations.len() > 16;
        representations.truncate(16);
        materials.push(json!({"object_id":object, "kind":kind,
            "representation_ids":representations,"representations_truncated":truncated}));
    }
    Ok(json!({"kind":"INVESTIGATOR_REVIEW","materials":materials}))
}

pub async fn record_artifact_dependence(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    event_id: Uuid,
    author: Uuid,
    input: ArtifactDependenceInput,
) -> Result<(Decision, bool), WorkbenchError> {
    record_choice(
        pool,
        workspace,
        situation,
        event_id,
        author,
        Choice {
            route: GroundingRouteRef {
                argument_id: input.argument_id,
                grounding_set_id: input.grounding_set_id,
            },
            disposition: input.disposition,
            rationale: input.rationale,
            basis: ReviewBasis::ArtifactDependence {
                relationship_id: input.relationship_id,
                via_relationship_id: input.via_relationship_id,
            },
            expected_review_sha256: input.expected_review_sha256,
            expected_route_state: input.expected_route_state,
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependenceReconsiderationQuery {
    relationship_id: Uuid,
    via_relationship_id: Option<Uuid>,
    after_argument_id: Option<Uuid>,
    after_grounding_set_id: Option<Uuid>,
    limit: Option<u16>,
}

pub async fn reconsiderable_dependence(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: DependenceReconsiderationQuery,
) -> Result<Value, WorkbenchError> {
    let limit = query.limit.unwrap_or(100);
    if !(1..=100).contains(&limit)
        || query.after_argument_id.is_some() != query.after_grounding_set_id.is_some()
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    if !situation_visible(&mut tx, workspace, situation).await? {
        return Err(WorkbenchError::Invisible);
    }
    let identity = dependence_identity(query.relationship_id, query.via_relationship_id);
    let rows: Vec<(Uuid,Uuid,Uuid)> = sqlx::query_as(
        "SELECT argument_id,grounding_set_id,event_id FROM (
          SELECT DISTINCT ON(argument_id,grounding_set_id) argument_id,grounding_set_id,event_id,disposition,basis
          FROM niccolo.epistemic_route_use_decisions
          WHERE workspace_id=$1 AND situation_id=$2
          ORDER BY argument_id,grounding_set_id,event_no DESC
        ) latest
        WHERE disposition='SUSPEND' AND basis->'input'=$3::text::jsonb
          AND EXISTS (
            SELECT 1 FROM niccolo.artifact_relationship_withdrawals w
            WHERE (w.workspace_id,w.situation_id)=($1,$2)
              AND w.relationship_id IN ($4,$5)
          )
          AND ($6::uuid IS NULL OR (argument_id,grounding_set_id)>($6,$7))
        ORDER BY argument_id,grounding_set_id LIMIT $8",
    ).bind(workspace).bind(situation).bind(identity.to_string())
     .bind(query.relationship_id).bind(query.via_relationship_id)
     .bind(query.after_argument_id).bind(query.after_grounding_set_id).bind(i64::from(limit)+1)
     .fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let truncated = rows.len() > usize::from(limit);
    let records: Vec<_> = rows
        .into_iter()
        .take(usize::from(limit))
        .map(
            |(argument_id, grounding_set_id, suspension_event_id)| ReconsiderableSuspension {
                route: GroundingRouteRef {
                    argument_id,
                    grounding_set_id,
                },
                suspension_event_id,
            },
        )
        .collect();
    let next_after = records
        .last()
        .filter(|_| truncated)
        .map(|record| record.route);
    Ok(json!({"records":records,"truncated":truncated,"next_after":next_after}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencePreviewQuery {
    argument_id: Uuid,
    grounding_set_id: Uuid,
    relationship_id: Uuid,
    via_relationship_id: Option<Uuid>,
}

pub async fn preview_dependence(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: DependencePreviewQuery,
) -> Result<Value, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let route = GroundingRouteRef {
        argument_id: query.argument_id,
        grounding_set_id: query.grounding_set_id,
    };
    let basis = active_dependence_basis(
        &mut tx,
        workspace,
        situation,
        query.relationship_id,
        query.via_relationship_id,
        &route,
    )
    .await?;
    let (basis, allowed_dispositions) = if let Some(active) = basis {
        (active, &[Disposition::Use, Disposition::Suspend][..])
    } else {
        let identity = dependence_identity(query.relationship_id, query.via_relationship_id);
        let withdrawn =
            withdrawn_dependence_basis(&mut tx, workspace, situation, &route, &identity)
                .await?
                .ok_or(WorkbenchError::Invisible)?;
        (withdrawn, &[Disposition::Use][..])
    };
    let latest_event_id = current_event(&mut tx, workspace, situation, &route).await?;
    let expected_route_state = latest_event_id.map_or(ExpectedRouteState::NoDecision, |event_id| {
        ExpectedRouteState::Decision { event_id }
    });
    tx.commit().await?;
    let review_sha256 = basis_digest(&basis)?;
    Ok(
        json!({"route": route, "basis": basis, "review_sha256": review_sha256,
                "expected_route_state": expected_route_state, "allowed_dispositions": allowed_dispositions}),
    )
}

fn dependence_identity(relationship_id: Uuid, via_relationship_id: Option<Uuid>) -> Value {
    let mut identity = json!({"relationship_id":relationship_id});
    if let Some(via) = via_relationship_id {
        identity["via_relationship_id"] = json!(via);
    }
    identity
}

fn basis_digest(basis: &Value) -> Result<String, WorkbenchError> {
    let bytes = serde_json::to_vec(basis).map_err(|_| WorkbenchError::Invalid)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

async fn active_dependence_basis(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    relationship_id: Uuid,
    via_relationship_id: Option<Uuid>,
    route: &GroundingRouteRef,
) -> Result<Option<Value>, WorkbenchError> {
    let reviews = artifact_dependence::reviews_in(
        tx,
        workspace,
        situation,
        Some(relationship_id),
        via_relationship_id,
    )
    .await?;
    let matching = reviews
        .reviews
        .into_iter()
        .flat_map(|(conclusion, reviews)| {
            reviews.into_iter().map(move |review| (conclusion, review))
        })
        .find(|(_, review)| {
            review.routes_to_review.contains(route) || review.suspended_routes.contains(route)
        });
    Ok(matching
        .map(|(conclusion, review)| json!({"conclusion_object_id":conclusion, "review":review})))
}

async fn withdrawn_dependence_basis(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    route: &GroundingRouteRef,
    review_input: &Value,
) -> Result<Option<Value>, WorkbenchError> {
    let row: Option<(Uuid,String)> = sqlx::query_as(
        "SELECT latest.event_id, jsonb_agg(jsonb_build_object(
           'relationship_id',w.relationship_id,'available_on',to_char(w.available_on,'YYYY-MM-DD'),
           'rationale',w.rationale,'recorded_by',w.recorded_by,
           'replacement_relationship_id',w.replacement_relationship_id) ORDER BY w.relationship_id)::text
         FROM (
           SELECT event_id, disposition, basis FROM niccolo.epistemic_route_use_decisions
           WHERE workspace_id=$1 AND situation_id=$2 AND argument_id=$3 AND grounding_set_id=$4
           ORDER BY event_no DESC LIMIT 1
         ) latest
         JOIN niccolo.artifact_relationship_withdrawals w ON w.workspace_id=$1 AND w.situation_id=$2
           AND w.relationship_id IN (
             (latest.basis->'input'->>'relationship_id')::uuid,
             (latest.basis->'input'->>'via_relationship_id')::uuid
           )
         WHERE latest.disposition='SUSPEND' AND latest.basis->'input'=$5::text::jsonb
         GROUP BY latest.event_id",
    ).bind(workspace).bind(situation).bind(route.argument_id).bind(route.grounding_set_id)
      .bind(review_input.to_string()).fetch_optional(&mut **tx).await?;
    row.map(|(event_id, withdrawals)| {
        let withdrawals: Value = serde_json::from_str(&withdrawals)
            .map_err(|error| sqlx::Error::Decode(error.into()))?;
        Ok(json!({"prior_suspension_event_id":event_id,"withdrawn_relationships":withdrawals}))
    })
    .transpose()
}

async fn current_event(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    route: &GroundingRouteRef,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT event_id FROM niccolo.epistemic_route_use_decisions
         WHERE workspace_id=$1 AND situation_id=$2 AND argument_id=$3 AND grounding_set_id=$4
         ORDER BY event_no DESC LIMIT 1",
    )
    .bind(workspace)
    .bind(situation)
    .bind(route.argument_id)
    .bind(route.grounding_set_id)
    .fetch_optional(&mut **tx)
    .await
}

async fn record_choice(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    event_id: Uuid,
    author: Uuid,
    choice: Choice,
) -> Result<(Decision, bool), WorkbenchError> {
    if event_id.is_nil()
        || !valid_text(&choice.rationale, 4096)
        || choice.expected_review_sha256.as_ref().is_some_and(|sha| {
            sha.len() != 64
                || !sha
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        })
    {
        return Err(WorkbenchError::Invalid);
    }
    let rationale = choice.rationale.trim();
    let review_input = match &choice.basis {
        ReviewBasis::Investigator(objects) => json!({"basis_object_ids":objects}),
        ReviewBasis::Exposure(input) => {
            serde_json::to_value(input).map_err(|_| WorkbenchError::Invalid)?
        }
        ReviewBasis::ArtifactDependence {
            relationship_id,
            via_relationship_id,
        } => dependence_identity(*relationship_id, *via_relationship_id),
    };
    let mut tx = scoped(pool, workspace, false).await?;
    // Serialize decisions within a Situation so a later commit cannot fill in
    // an earlier position of its route-use history.
    let key = format!("niccolo:route-use:{workspace}:{situation}");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(key)
        .execute(&mut *tx)
        .await?;
    let mut stored = load(&mut tx, workspace, situation, Some(event_id))
        .await?
        .pop();
    let created = if stored.is_none() {
        if let Some(expected) = choice.expected_route_state
            && current_event(&mut tx, workspace, situation, &choice.route).await?
                != expected.event_id()
        {
            return Err(WorkbenchError::RouteDecisionChanged);
        }
        let result = match &choice.basis {
            ReviewBasis::Investigator(objects) => {
                investigator_basis(&mut tx, workspace, situation, objects).await?
            }
            ReviewBasis::Exposure(input) => {
                let result =
                    detail_exposure::review_in(&mut tx, workspace, situation, input).await?;
                let snapshot = result.with_sha256()?;
                if let Some(expected) = &choice.expected_review_sha256
                    && snapshot["review_sha256"].as_str() != Some(expected.as_str())
                {
                    return Err(WorkbenchError::ExposureReviewChanged);
                }
                let flagged =
                    result.flags_route(choice.route.argument_id, choice.route.grounding_set_id);
                let restoring =
                    choice.disposition == Disposition::Use && result.can_restore(&choice.route);
                if !flagged && !restoring {
                    return Err(WorkbenchError::Invalid);
                }
                snapshot
            }
            ReviewBasis::ArtifactDependence {
                relationship_id,
                via_relationship_id,
            } => {
                let matching = active_dependence_basis(
                    &mut tx,
                    workspace,
                    situation,
                    *relationship_id,
                    *via_relationship_id,
                    &choice.route,
                )
                .await?;
                let result = match matching {
                    Some(review) => review,
                    None if choice.disposition == Disposition::Use => withdrawn_dependence_basis(
                        &mut tx,
                        workspace,
                        situation,
                        &choice.route,
                        &review_input,
                    )
                    .await?
                    .ok_or(WorkbenchError::Invalid)?,
                    None => return Err(WorkbenchError::Invalid),
                };
                if let Some(expected) = &choice.expected_review_sha256
                    && basis_digest(&result)? != *expected
                {
                    return Err(WorkbenchError::ArtifactDependenceReviewChanged);
                }
                result
            }
        };
        let mut basis = json!({"input": review_input, "result": result});
        if let Some(expected) = &choice.expected_review_sha256 {
            basis["expected_review_sha256"] = json!(expected);
        }
        if let Some(expected) = choice.expected_route_state {
            basis["expected_route_state"] = json!(expected);
        }
        let created = sqlx::query(
            "INSERT INTO niccolo.epistemic_route_use_decisions
               (workspace_id,situation_id,event_id,argument_id,grounding_set_id,
                disposition,rationale,basis,recorded_by)
             SELECT $1,$2,$3,$4,$5,$6,$7,$8::text::jsonb,$9
             WHERE EXISTS (
                SELECT 1 FROM niccolo.epistemic_grounding_sets g
                JOIN niccolo.epistemic_arguments a USING(workspace_id,argument_id)
                WHERE a.workspace_id=$1 AND a.situation_id=$2 AND a.argument_id=$4
                  AND g.grounding_set_id=$5 AND g.effect='SUPPORTS'
             )
             ON CONFLICT (workspace_id,situation_id,event_id) DO NOTHING",
        )
        .bind(workspace)
        .bind(situation)
        .bind(event_id)
        .bind(choice.route.argument_id)
        .bind(choice.route.grounding_set_id)
        .bind(choice.disposition.db_value())
        .bind(rationale)
        .bind(basis.to_string())
        .bind(author)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        stored = load(&mut tx, workspace, situation, Some(event_id))
            .await?
            .pop();
        created
    } else {
        false
    };
    let decision = stored.ok_or(WorkbenchError::Invisible)?;
    if decision.route != choice.route
        || decision.disposition != choice.disposition
        || decision.rationale != rationale
        || decision.recorded_by != author
        || decision.basis["input"] != review_input
        || decision.basis["expected_review_sha256"] != json!(choice.expected_review_sha256)
        || decision.basis["expected_route_state"] != json!(choice.expected_route_state)
    {
        return Err(WorkbenchError::Conflict);
    }
    tx.commit().await?;
    Ok((decision, created))
}
