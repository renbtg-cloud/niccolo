//! v1.701-v1.800: explain what is recorded as changed across a direct reanalysis.
//! Input deltas and claim lineage are facts about records; they do not prove causal reason or truth.
use crate::{
    analysis_compare,
    analysis_output::workbench_links_in,
    analysis_structure::AnalysisScope,
    analysis_workbench_support::{
        self, Basis, FrozenSharedOrigin, Route, RouteCoverage, RouteDisposition,
    },
    epistemic_workbench::GroundingRouteRef,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;
#[derive(Debug, thiserror::Error)]
pub enum RevisionError {
    #[error("database unavailable: {0}")]
    Database(#[from] sqlx::Error),
    #[error("comparison unavailable: {0}")]
    Compare(#[from] analysis_compare::AnalysisCompareError),
    #[error("analysis pair not visible")]
    Invisible,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionExplanation {
    pub prior_analysis_id: Uuid,
    pub new_analysis_id: Uuid,
    pub prior_input_revision: i64,
    pub new_input_revision: i64,
    pub focus_changed: bool,
    pub added_source_count: i64,
    pub removed_source_count: i64,
    pub added_context_count: i64,
    pub removed_context_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_origin_changes: Option<SharedOriginChanges>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbench_route_coverage: Option<ArchivedRouteCoverage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workbench_route_changes: Vec<ArchivedRouteChange>,
    pub retained: i64,
    pub refined: i64,
    pub reversed: i64,
    pub dropped: i64,
    pub split: i64,
    pub merged: i64,
    pub unlinked_prior_claims: Vec<Uuid>,
    pub unlinked_new_claims: Vec<Uuid>,
    pub unlinked_claims_are_inferred_change: bool,
    pub input_change_proves_causal_reason_for_output_change: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedOriginChanges {
    pub added: Vec<FrozenSharedOrigin>,
    pub removed: Vec<FrozenSharedOrigin>,
    pub changed: Vec<FrozenSharedOrigin>,
    pub comparison_is_partial: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedRouteCoverage {
    pub prior: RouteCoverage,
    pub current: RouteCoverage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroundRepresentation {
    pub ground_object_id: Uuid,
    pub representation_id: Uuid,
}

fn ground_representations(route: &Route) -> Option<BTreeSet<GroundRepresentation>> {
    if route.suspended_by_decision_id.is_some() || route.provenance_was_limited() {
        return None;
    }
    let mut links = BTreeSet::new();
    for ground in &route.grounds {
        let representations = ground["artifact_representation_ids"].as_array()?;
        for id in representations {
            links.insert(GroundRepresentation {
                ground_object_id: ground["object_id"].as_str()?.parse().ok()?,
                representation_id: id.as_str()?.parse().ok()?,
            });
        }
    }
    Some(links)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedRouteChange {
    #[serde(flatten)]
    pub route: GroundingRouteRef,
    pub conclusion_object_id: Uuid,
    pub prior: Option<ArchivedRouteState>,
    pub current: Option<ArchivedRouteState>,
    pub ground_representations_changed: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_ground_representations: Vec<GroundRepresentation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_ground_representations: Vec<GroundRepresentation>,
    #[serde(default)]
    pub prior_cited_claim_ids: Vec<Uuid>,
    #[serde(default)]
    pub current_cited_claim_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedRouteState {
    pub disposition: RouteDisposition,
    pub grounds_truncated: bool,
    pub decision_event_id: Option<Uuid>,
}

impl From<&Route> for ArchivedRouteState {
    fn from(route: &Route) -> Self {
        Self {
            disposition: RouteDisposition::from_suspension(
                route.suspended_by_decision_id.is_some(),
            ),
            grounds_truncated: route.grounds_truncated,
            decision_event_id: route.suspended_by_decision_id.or(route.use_decision_id),
        }
    }
}

fn index_routes(basis: Option<&Basis>) -> BTreeMap<GroundingRouteRef, &Route> {
    basis
        .into_iter()
        .flat_map(|basis| &basis.routes)
        .map(|route| {
            (
                GroundingRouteRef {
                    argument_id: route.argument_id,
                    grounding_set_id: route.grounding_set_id,
                },
                route,
            )
        })
        .collect()
}

fn route_changes(prior: Option<&Basis>, current: Option<&Basis>) -> Vec<ArchivedRouteChange> {
    let before = index_routes(prior);
    let after = index_routes(current);
    before
        .keys()
        .chain(after.keys())
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|route| {
            let prior_route = before.get(&route).copied();
            let current_route = after.get(&route).copied();
            let prior = prior_route.map(ArchivedRouteState::from);
            let current = current_route.map(ArchivedRouteState::from);
            let representations = prior_route
                .and_then(ground_representations)
                .zip(current_route.and_then(ground_representations));
            let ground_representations_changed = representations
                .as_ref()
                .map(|(prior, current)| prior != current);
            let changed = match (&prior, &current) {
                (Some(prior), Some(current)) => {
                    prior.disposition != current.disposition
                        || prior.grounds_truncated != current.grounds_truncated
                        || prior
                            .decision_event_id
                            .zip(current.decision_event_id)
                            .is_some_and(|(before, after)| before != after)
                }
                _ => true,
            };
            if !changed && ground_representations_changed != Some(true) {
                return None;
            }
            let (added_ground_representations, removed_ground_representations) = representations
                .map(|(prior, current)| {
                    (
                        current.difference(&prior).copied().collect(),
                        prior.difference(&current).copied().collect(),
                    )
                })
                .unwrap_or_default();
            let conclusion_object_id = prior_route.or(current_route)?.conclusion_object_id;
            Some(ArchivedRouteChange {
                route,
                conclusion_object_id,
                prior,
                current,
                ground_representations_changed,
                added_ground_representations,
                removed_ground_representations,
                prior_cited_claim_ids: Vec::new(),
                current_cited_claim_ids: Vec::new(),
            })
        })
        .collect()
}

fn origin_changes(prior: Option<Basis>, current: Option<Basis>) -> Option<SharedOriginChanges> {
    let comparison_is_partial = prior
        .iter()
        .chain(current.iter())
        .any(Basis::shared_origins_are_partial);
    let indexed = |basis: Option<Basis>| {
        basis
            .into_iter()
            .flat_map(|basis| basis.shared_artifact_origins)
            .map(|origin| {
                (
                    (origin.conclusion_object_id, origin.source_representation_id),
                    origin,
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let mut prior = indexed(prior);
    let mut added = Vec::new();
    let mut changed = Vec::new();
    for (key, origin) in indexed(current) {
        match prior.remove(&key) {
            None => added.push(origin),
            Some(previous) if previous != origin => changed.push(origin),
            Some(_) => {}
        }
    }
    let removed = prior.into_values().collect::<Vec<_>>();
    (comparison_is_partial || !added.is_empty() || !removed.is_empty() || !changed.is_empty())
        .then_some(SharedOriginChanges {
            added,
            removed,
            changed,
            comparison_is_partial,
        })
}

async fn scoped(pool: &PgPool, w: Uuid) -> Result<Transaction<'_, Postgres>, RevisionError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let _: String = sqlx::query_scalar("SELECT set_config('niccolo.workspace_id',$1,true)")
        .bind(w.to_string())
        .fetch_one(&mut *tx)
        .await?;
    crate::authz::bind_auth_digest(&mut tx).await?;
    Ok(tx)
}
pub async fn explain(
    pool: &PgPool,
    scope: AnalysisScope,
) -> Result<RevisionExplanation, RevisionError> {
    let mut tx = scoped(pool, scope.workspace).await?;
    let pair:Option<(Uuid,i64,i64,String,String)>=sqlx::query_as("SELECT n.reanalysis_of,p.input_revision,n.input_revision,pr.focus,nr.focus FROM niccolo.situation_analysis_snapshots n JOIN niccolo.situation_analysis_snapshots p ON p.workspace_id=n.workspace_id AND p.situation_id=n.situation_id AND p.analysis_id=n.reanalysis_of JOIN niccolo.situation_revisions pr ON pr.workspace_id=p.workspace_id AND pr.situation_id=p.situation_id AND pr.revision=p.input_revision JOIN niccolo.situation_revisions nr ON nr.workspace_id=n.workspace_id AND nr.situation_id=n.situation_id AND nr.revision=n.input_revision WHERE n.workspace_id=$1 AND n.situation_id=$2 AND n.analysis_id=$3").bind(scope.workspace).bind(scope.situation).bind(scope.analysis).fetch_optional(&mut *tx).await?;
    let Some((prior, prev_rev, new_rev, prev_focus, new_focus)) = pair else {
        return Err(RevisionError::Invisible);
    };
    let added_source_count:i64=sqlx::query_scalar("SELECT count(*) FROM(SELECT document_id FROM niccolo.situation_revision_sources WHERE workspace_id=$1 AND situation_id=$2 AND revision=$4 EXCEPT SELECT document_id FROM niccolo.situation_revision_sources WHERE workspace_id=$1 AND situation_id=$2 AND revision=$3)x").bind(scope.workspace).bind(scope.situation).bind(prev_rev).bind(new_rev).fetch_one(&mut *tx).await?;
    let removed_source_count:i64=sqlx::query_scalar("SELECT count(*) FROM(SELECT document_id FROM niccolo.situation_revision_sources WHERE workspace_id=$1 AND situation_id=$2 AND revision=$3 EXCEPT SELECT document_id FROM niccolo.situation_revision_sources WHERE workspace_id=$1 AND situation_id=$2 AND revision=$4)x").bind(scope.workspace).bind(scope.situation).bind(prev_rev).bind(new_rev).fetch_one(&mut *tx).await?;
    let added_context_count:i64=sqlx::query_scalar("SELECT count(*) FROM(SELECT contribution_id FROM niccolo.situation_revision_contributions WHERE workspace_id=$1 AND situation_id=$2 AND revision=$4 EXCEPT SELECT contribution_id FROM niccolo.situation_revision_contributions WHERE workspace_id=$1 AND situation_id=$2 AND revision=$3)x").bind(scope.workspace).bind(scope.situation).bind(prev_rev).bind(new_rev).fetch_one(&mut *tx).await?;
    let removed_context_count:i64=sqlx::query_scalar("SELECT count(*) FROM(SELECT contribution_id FROM niccolo.situation_revision_contributions WHERE workspace_id=$1 AND situation_id=$2 AND revision=$3 EXCEPT SELECT contribution_id FROM niccolo.situation_revision_contributions WHERE workspace_id=$1 AND situation_id=$2 AND revision=$4)x").bind(scope.workspace).bind(scope.situation).bind(prev_rev).bind(new_rev).fetch_one(&mut *tx).await?;
    let(retained,refined,reversed,dropped,split,merged):(i64,i64,i64,i64,i64,i64)=sqlx::query_as("SELECT count(*) FILTER(WHERE relation='RETAINED'),count(*) FILTER(WHERE relation='REFINED'),count(*) FILTER(WHERE relation='REVERSED'),count(*) FILTER(WHERE relation='DROPPED'),count(*) FILTER(WHERE relation='SPLIT'),count(*) FILTER(WHERE relation='MERGED') FROM niccolo.situation_analysis_claim_lineage WHERE workspace_id=$1 AND situation_id=$2 AND prior_analysis_id=$3 AND new_analysis_id=$4").bind(scope.workspace).bind(scope.situation).bind(prior).bind(scope.analysis).fetch_one(&mut *tx).await?;
    let prior_basis = analysis_workbench_support::read_in(
        &mut tx,
        AnalysisScope {
            analysis: prior,
            ..scope
        },
    )
    .await?;
    let current_basis = analysis_workbench_support::read_in(&mut tx, scope).await?;
    let mut workbench_route_changes = route_changes(prior_basis.as_ref(), current_basis.as_ref());
    if !workbench_route_changes.is_empty() {
        let prior_links = workbench_links_in(
            &mut tx,
            AnalysisScope {
                analysis: prior,
                ..scope
            },
        )
        .await?
        .unwrap_or_default();
        let current_links = workbench_links_in(&mut tx, scope)
            .await?
            .unwrap_or_default();
        for change in &mut workbench_route_changes {
            let selected = |links: &[analysis_workbench_support::SupportLink]| {
                links
                    .iter()
                    .filter(|link| {
                        (link.argument_id, link.grounding_set_id)
                            == (change.route.argument_id, change.route.grounding_set_id)
                    })
                    .map(|link| link.claim_id)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            };
            change.prior_cited_claim_ids = selected(&prior_links);
            change.current_cited_claim_ids = selected(&current_links);
        }
    }
    tx.commit().await?;
    let c = analysis_compare::compare_direct_reanalysis(
        pool,
        scope.workspace,
        scope.situation,
        prior,
        scope.analysis,
    )
    .await?;
    Ok(RevisionExplanation {
        prior_analysis_id: prior,
        new_analysis_id: scope.analysis,
        prior_input_revision: prev_rev,
        new_input_revision: new_rev,
        focus_changed: prev_focus != new_focus,
        added_source_count,
        removed_source_count,
        added_context_count,
        removed_context_count,
        workbench_route_coverage: (prior_basis.is_some() || current_basis.is_some()).then(|| {
            ArchivedRouteCoverage {
                prior: analysis_workbench_support::route_coverage(prior_basis.as_ref()),
                current: analysis_workbench_support::route_coverage(current_basis.as_ref()),
            }
        }),
        workbench_route_changes,
        shared_origin_changes: origin_changes(prior_basis, current_basis),
        retained,
        refined,
        reversed,
        dropped,
        split,
        merged,
        unlinked_prior_claims: c.prior_claims_without_lineage,
        unlinked_new_claims: c.new_claims_without_lineage,
        unlinked_claims_are_inferred_change: false,
        input_change_proves_causal_reason_for_output_change: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        analysis_workbench_support::FrozenOriginDerivation, epistemic_workbench::GroundingRouteRef,
    };

    fn route_basis(representation: u128) -> Basis {
        let id = Uuid::from_u128;
        Basis {
            routes: vec![Route {
                argument_id: id(1),
                grounding_set_id: id(2),
                conclusion_object_id: id(3),
                conclusion_text: None,
                adequacy: "SUFFICIENT".into(),
                grounds: vec![serde_json::json!({
                    "object_id":id(4),"artifact_representation_ids":[id(representation)]
                })],
                grounds_truncated: false,
                suspended_by_decision_id: None,
                suspension_rationale: None,
                use_decision_id: None,
            }],
            truncated: false,
            shared_artifact_origins: vec![],
            shared_artifact_origins_truncated: false,
        }
    }

    #[test]
    fn compares_frozen_links_for_an_unchanged_authored_ground() {
        let before = route_basis(5);
        let after = route_basis(6);
        let changes = route_changes(Some(&before), Some(&after));
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.prior, change.current);
        assert_eq!(change.ground_representations_changed, Some(true));
        assert_eq!(
            change.added_ground_representations,
            vec![GroundRepresentation {
                ground_object_id: Uuid::from_u128(4),
                representation_id: Uuid::from_u128(6)
            }]
        );
        assert_eq!(
            change.removed_ground_representations,
            vec![GroundRepresentation {
                ground_object_id: Uuid::from_u128(4),
                representation_id: Uuid::from_u128(5)
            }]
        );
    }

    #[test]
    fn preserved_legacy_routes_dont_invent_decisions_or_missing_provenance() {
        let legacy = route_basis(5);
        let mut subsequent = legacy.clone();
        subsequent.routes[0].use_decision_id = Some(Uuid::from_u128(10));
        assert!(route_changes(Some(&legacy), Some(&subsequent)).is_empty());

        subsequent.routes[0].grounds_truncated = true;
        subsequent.routes[0].grounds.clear();
        let changes = route_changes(Some(&legacy), Some(&subsequent));
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].ground_representations_changed, None);
        assert!(changes[0].removed_ground_representations.is_empty());
    }

    #[test]
    fn compares_origin_keys_and_reports_incomplete_frozen_support() {
        let origin = |source, route| FrozenSharedOrigin {
            conclusion_object_id: Uuid::from_u128(1),
            source_artifact_id: Uuid::from_u128(2),
            source_representation_id: Uuid::from_u128(source),
            source_artifact_label: "Interview".into(),
            source_scope_locator: "Answer".into(),
            derivations: vec![FrozenOriginDerivation {
                relationship_id: Uuid::from_u128(3),
                via_relationship_id: None,
                routes: vec![GroundingRouteRef {
                    argument_id: Uuid::from_u128(4),
                    grounding_set_id: Uuid::from_u128(route),
                }],
            }],
        };
        let basis = |origins, truncated| {
            Some(Basis {
                routes: Vec::new(),
                truncated,
                shared_artifact_origins: origins,
                shared_artifact_origins_truncated: false,
            })
        };
        let unchanged = origin(5, 6);
        let prior = basis(vec![unchanged.clone(), origin(7, 8), origin(9, 10)], false);
        let current = basis(vec![unchanged, origin(7, 11), origin(12, 13)], true);
        let changes = origin_changes(prior, current).unwrap();
        assert_eq!(changes.added, vec![origin(12, 13)]);
        assert_eq!(changes.removed, vec![origin(9, 10)]);
        assert_eq!(changes.changed, vec![origin(7, 11)]);
        assert!(changes.comparison_is_partial);
        assert!(origin_changes(None, None).is_none());
    }
}
