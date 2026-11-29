//! Read-only comparison of possible shared exposure behind distinct testimony details.
use super::{
    GroundingRouteRef, WorkbenchError, detail_exposure, object_available_in_situation, scoped,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};
use uuid::Uuid;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    conclusion_object_id: Uuid,
    pub(super) reviews: Vec<detail_exposure::Input>,
    #[serde(default)]
    pub(super) artifact_relationship_ids: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct Comparison {
    conclusion_object_id: Uuid,
    pub(super) reviews: Vec<detail_exposure::Review>,
    pub(super) selected_artifact_relationships: Vec<SelectedRelationship>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) unavailable_artifact_relationship_ids: Vec<Uuid>,
    pub(super) possible_shared_origins: Vec<PossibleOrigin>,
    other_active_supporting_routes: Vec<GroundingRouteRef>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unused_artifact_relationship_ids: Vec<Uuid>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    circular_artifact_relationship_ids: BTreeSet<Uuid>,
}

#[derive(Serialize)]
pub(super) struct SelectedRelationship {
    pub(super) relationship_id: Uuid,
    subject_representation_id: Uuid,
    object_representation_id: Uuid,
    relationship_type: String,
    qualification: Option<String>,
    recorded_by: Uuid,
    recorded_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    available_on: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaces_relationship_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) withdrawal: Option<crate::artifacts::relationship_history::Withdrawal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationshipQuery {
    representation_id: Uuid,
    known_through: Option<String>,
    after: Option<Uuid>,
    limit: Option<u16>,
}

#[derive(Serialize)]
pub struct RelationshipPage {
    records: Vec<SelectedRelationship>,
    next_after: Option<Uuid>,
}

const RELATIONSHIP_COLUMNS: &str = "r.relationship_id,r.subject_representation_id,r.object_representation_id,
    r.relationship_type,r.qualification,r.recorded_by_principal_id AS recorded_by,r.recorded_at::text AS recorded_at,
    to_char(COALESCE(p.available_on,r.available_on),'YYYY-MM-DD') AS available_on,
    p.relationship_id AS replaces_relationship_id";
const RELATIONSHIP_VERSIONS: &str = "FROM niccolo.situation_artifact_relationships r
    LEFT JOIN niccolo.artifact_relationship_withdrawals p
      ON (p.workspace_id,p.situation_id,p.replacement_relationship_id) =
         (r.workspace_id,r.situation_id,r.relationship_id)";
const SCOPED_DERIVATION: &str = "r.relationship_type IN ('DERIVED_FROM','CLAIMED_TO_BE_DERIVED_FROM')
    AND r.subject_representation_id IS NOT NULL AND r.object_representation_id IS NOT NULL";

fn decode_relationship(row: sqlx::postgres::PgRow) -> Result<SelectedRelationship, WorkbenchError> {
    Ok(SelectedRelationship {
        relationship_id: row.try_get("relationship_id")?,
        subject_representation_id: row.try_get("subject_representation_id")?,
        object_representation_id: row.try_get("object_representation_id")?,
        relationship_type: row.try_get("relationship_type")?,
        qualification: row.try_get("qualification")?,
        recorded_by: row.try_get("recorded_by")?,
        recorded_at: row.try_get("recorded_at")?,
        available_on: row.try_get("available_on")?,
        replaces_relationship_id: row.try_get("replaces_relationship_id")?,
        withdrawal: None,
    })
}

pub async fn relationships(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    query: RelationshipQuery,
) -> Result<RelationshipPage, WorkbenchError> {
    let limit = query.limit.unwrap_or(25);
    if !(1..=100).contains(&limit)
        || query
            .known_through
            .as_deref()
            .is_some_and(|day| !super::public_prominence::calendar_date(day))
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM niccolo.situation_artifact_representations
         WHERE (workspace_id,situation_id,representation_id)=($1,$2,$3))",
    )
    .bind(workspace)
    .bind(situation)
    .bind(query.representation_id)
    .fetch_one(&mut *tx)
    .await?;
    if !visible {
        return Err(WorkbenchError::Invisible);
    }
    let sql = format!(
        "SELECT {RELATIONSHIP_COLUMNS} {RELATIONSHIP_VERSIONS}
        WHERE r.workspace_id=$1 AND r.situation_id=$2 AND {SCOPED_DERIVATION}
          AND $3 IN (subject_representation_id,object_representation_id)
          AND ($4::uuid IS NULL OR r.relationship_id > $4)
          AND ($6::text IS NULL OR COALESCE(p.available_on,r.available_on) IS NULL
               OR COALESCE(p.available_on,r.available_on) <= $6::text::date)
          AND NOT EXISTS (
            SELECT 1 FROM niccolo.artifact_relationship_withdrawals w
            WHERE (w.workspace_id,w.situation_id,w.relationship_id)=(r.workspace_id,r.situation_id,r.relationship_id)
              AND ($6::text IS NULL OR w.available_on <= $6::text::date)
          )
        ORDER BY r.relationship_id LIMIT $5"
    );
    let mut records = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(query.representation_id)
        .bind(query.after)
        .bind(i64::from(limit) + 1)
        .bind(query.known_through)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(decode_relationship)
        .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    let next_after = if records.len() > usize::from(limit) {
        records.pop();
        records.last().map(|record| record.relationship_id)
    } else {
        None
    };
    Ok(RelationshipPage {
        records,
        next_after,
    })
}

#[derive(Serialize)]
pub(super) struct PossibleOrigin {
    subject_actor_id: Uuid,
    pub(super) source_representation_id: Uuid,
    pub(super) participants: Vec<Participant>,
}

#[derive(Serialize)]
pub(super) struct Participant {
    pub(super) witness_actor_id: Uuid,
    testimony_detail: detail_exposure::DetailSource,
    encountered_representation_id: Uuid,
    derivation_relationship_ids: Vec<Uuid>,
    supporting_routes: Vec<GroundingRouteRef>,
}

async fn chosen_relationships(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    ids: &[Uuid],
    known_through: &str,
) -> Result<(Vec<SelectedRelationship>, Vec<Uuid>), WorkbenchError> {
    if ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let sql = format!(
        "SELECT {RELATIONSHIP_COLUMNS} {RELATIONSHIP_VERSIONS}
         WHERE r.workspace_id=$1 AND r.situation_id=$2 AND r.relationship_id=ANY($3::uuid[])
           AND {SCOPED_DERIVATION} ORDER BY r.relationship_id",
    );
    let rows = sqlx::query(&sql)
        .bind(workspace)
        .bind(situation)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await?;
    if rows.len() != ids.len() {
        return Err(WorkbenchError::Invisible);
    }
    let mut records = rows
        .into_iter()
        .map(decode_relationship)
        .collect::<Result<Vec<_>, _>>()?;
    let withdrawals: Vec<(Uuid, String, String, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT relationship_id,to_char(available_on,'YYYY-MM-DD'),rationale,recorded_by,replacement_relationship_id
         FROM niccolo.artifact_relationship_withdrawals
         WHERE workspace_id=$1 AND situation_id=$2 AND relationship_id=ANY($3::uuid[])
           AND available_on <= $4::text::date",
    )
    .bind(workspace)
    .bind(situation)
    .bind(ids)
    .bind(known_through)
    .fetch_all(&mut **tx)
    .await?;
    let mut by_id: BTreeMap<_, _> = withdrawals
        .into_iter()
        .map(
            |(id, available_on, rationale, recorded_by, replacement_relationship_id)| {
                (
                    id,
                    crate::artifacts::relationship_history::Withdrawal {
                        available_on,
                        rationale,
                        recorded_by,
                        replacement_relationship_id,
                    },
                )
            },
        )
        .collect();
    for record in &mut records {
        record.withdrawal = by_id.remove(&record.relationship_id);
    }
    let unavailable: Vec<Uuid> = sqlx::query_scalar(
        "SELECT replacement_relationship_id AS relationship_id
         FROM niccolo.artifact_relationship_withdrawals
         WHERE workspace_id=$1 AND situation_id=$2 AND replacement_relationship_id=ANY($3::uuid[])
           AND available_on > $4::text::date
         UNION
         SELECT relationship_id FROM niccolo.situation_artifact_relationships
         WHERE workspace_id=$1 AND situation_id=$2 AND relationship_id=ANY($3::uuid[])
           AND available_on > $4::text::date
         ORDER BY relationship_id",
    )
    .bind(workspace)
    .bind(situation)
    .bind(ids)
    .bind(known_through)
    .fetch_all(&mut **tx)
    .await?;
    records.retain(|record| unavailable.binary_search(&record.relationship_id).is_err());
    Ok((records, unavailable))
}

async fn active_supporting_routes(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    conclusion: Uuid,
) -> Result<BTreeSet<GroundingRouteRef>, WorkbenchError> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT a.argument_id,g.grounding_set_id
         FROM niccolo.epistemic_arguments a
         JOIN niccolo.epistemic_grounding_sets g USING (workspace_id,argument_id)
         LEFT JOIN LATERAL (
           SELECT disposition FROM niccolo.epistemic_route_use_decisions d
           WHERE (d.workspace_id,d.situation_id,d.argument_id,d.grounding_set_id) =
                 (a.workspace_id,a.situation_id,a.argument_id,g.grounding_set_id)
           ORDER BY d.event_no DESC LIMIT 1
         ) latest ON true
         WHERE a.workspace_id=$1 AND a.situation_id=$2 AND a.conclusion_object_id=$3
           AND g.effect='SUPPORTS' AND latest.disposition IS DISTINCT FROM 'SUSPEND'
           AND EXISTS (
             SELECT 1 FROM niccolo.epistemic_grounding_members m
             WHERE (m.workspace_id,m.argument_id,m.grounding_set_id) =
                   (a.workspace_id,a.argument_id,g.grounding_set_id)
               AND m.member_role<>'CONTEXT'
           )",
    )
    .bind(workspace)
    .bind(situation)
    .bind(conclusion)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(argument_id, grounding_set_id)| GroundingRouteRef {
            argument_id,
            grounding_set_id,
        })
        .collect())
}

fn origins_of(
    links: &BTreeMap<Uuid, Vec<&SelectedRelationship>>,
    encountered: Uuid,
) -> BTreeMap<Uuid, Vec<Uuid>> {
    let mut paths = BTreeMap::from([(encountered, Vec::new())]);
    let mut pending = VecDeque::from([(encountered, Vec::new())]);
    while let Some((current, path)) = pending.pop_front() {
        for link in links.get(&current).into_iter().flatten() {
            if let Entry::Vacant(entry) = paths.entry(link.object_representation_id) {
                let mut next = path.clone();
                next.push(link.relationship_id);
                entry.insert(next.clone());
                pending.push_back((link.object_representation_id, next));
            }
        }
    }
    paths
}

pub async fn review(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: Input,
) -> Result<Comparison, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let comparison = review_in(&mut tx, workspace, situation, &input).await?;
    tx.commit().await?;
    Ok(comparison)
}

pub(super) async fn review_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    input: &Input,
) -> Result<Comparison, WorkbenchError> {
    evaluate_in(tx, workspace, situation, input, 2).await
}

pub(super) async fn evaluate_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    input: &Input,
    minimum_reviews: usize,
) -> Result<Comparison, WorkbenchError> {
    if !(minimum_reviews..=8).contains(&input.reviews.len())
        || input.artifact_relationship_ids.len() > 32
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut witnesses = BTreeSet::new();
    let mut details = BTreeSet::new();
    let mut chosen = BTreeSet::new();
    if input.reviews.iter().any(|review| {
        review.known_through != input.reviews[0].known_through
            || !witnesses.insert(review.witness_actor_id)
            || !details.insert(review.testimony_detail.object_id)
    }) || input
        .artifact_relationship_ids
        .iter()
        .any(|id| id.is_nil() || !chosen.insert(*id))
    {
        return Err(WorkbenchError::Invalid);
    }

    let conclusion = input.conclusion_object_id;
    if object_available_in_situation(tx, workspace, situation, conclusion)
        .await?
        .is_none()
    {
        return Err(WorkbenchError::Invisible);
    }
    let (selected_artifact_relationships, unavailable_artifact_relationship_ids) =
        chosen_relationships(
            tx,
            workspace,
            situation,
            &input.artifact_relationship_ids,
            &input.reviews[0].known_through,
        )
        .await?;
    let mut outgoing = BTreeMap::<Uuid, Vec<_>>::new();
    for link in selected_artifact_relationships
        .iter()
        .filter(|link| link.withdrawal.is_none())
    {
        outgoing
            .entry(link.subject_representation_id)
            .or_default()
            .push(link);
    }
    let active = active_supporting_routes(tx, workspace, situation, conclusion).await?;
    let circular_artifact_relationship_ids: BTreeSet<_> = outgoing
        .values()
        .flatten()
        .filter(|link| {
            origins_of(&outgoing, link.object_representation_id)
                .contains_key(&link.subject_representation_id)
        })
        .map(|link| link.relationship_id)
        .collect();
    for links in outgoing.values_mut() {
        links.retain(|link| !circular_artifact_relationship_ids.contains(&link.relationship_id));
    }
    let mut reviews = Vec::with_capacity(input.reviews.len());
    let mut candidates = BTreeMap::<(Uuid, Uuid), Vec<Participant>>::new();
    for selected in &input.reviews {
        let review = detail_exposure::review_in(tx, workspace, situation, selected).await?;
        if let Some((subject, encountered)) = review.possible_origin() {
            let supporting_routes: Vec<_> = review
                .affected_routes_for(conclusion)
                .filter(|route| active.contains(route))
                .collect();
            if !supporting_routes.is_empty() {
                for (origin, path) in origins_of(&outgoing, encountered) {
                    candidates
                        .entry((subject, origin))
                        .or_default()
                        .push(Participant {
                            witness_actor_id: selected.witness_actor_id,
                            testimony_detail: selected.testimony_detail.clone(),
                            encountered_representation_id: encountered,
                            derivation_relationship_ids: path,
                            supporting_routes: supporting_routes.clone(),
                        });
                }
            }
        }
        reviews.push(review);
    }

    let mut grouped_routes = BTreeSet::new();
    let mut possible_shared_origins = Vec::new();
    for ((subject_actor_id, source_representation_id), participants) in candidates {
        let routes: BTreeSet<_> = participants
            .iter()
            .flat_map(|participant| participant.supporting_routes.iter().copied())
            .collect();
        if participants.len() > 1 && routes.len() > 1 {
            grouped_routes.extend(routes);
            possible_shared_origins.push(PossibleOrigin {
                subject_actor_id,
                source_representation_id,
                participants,
            });
        }
    }
    let used: BTreeSet<_> = possible_shared_origins
        .iter()
        .flat_map(|origin| &origin.participants)
        .flat_map(|participant| participant.derivation_relationship_ids.iter().copied())
        .collect();
    let unused_artifact_relationship_ids = selected_artifact_relationships
        .iter()
        .filter(|link| link.withdrawal.is_none() && !used.contains(&link.relationship_id))
        .map(|link| link.relationship_id)
        .collect();
    Ok(Comparison {
        conclusion_object_id: conclusion,
        reviews,
        selected_artifact_relationships,
        unavailable_artifact_relationship_ids,
        possible_shared_origins,
        other_active_supporting_routes: active.difference(&grouped_routes).copied().collect(),
        unused_artifact_relationship_ids,
        circular_artifact_relationship_ids,
    })
}
