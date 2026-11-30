//! Deterministic difference between an analysis' frozen Situation input and the
//! Situation as it exists now. A delta is a change log, not a truth judgement.
use crate::epistemic_workbench::GroundingRouteRef;
use crate::{
    analysis_structure::AnalysisScope,
    analysis_workbench_support::{self, Basis, FrozenSharedOrigin},
    situation_store,
};
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum AnalysisDeltaError {
    #[error("database unavailable: {0}")]
    Database(#[from] sqlx::Error),
    #[error("privileged SQL login prohibited")]
    Privileged,
    #[error("analysis snapshot is not visible")]
    Invisible,
    #[error("stored Situation state is inconsistent")]
    Integrity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedContribution {
    pub contribution_id: Uuid,
    pub kind: String,
    pub text: String,
    pub current_status: String,
    pub corrected_by: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RouteUseChange {
    #[serde(flatten)]
    pub route: GroundingRouteRef,
    pub conclusion_object_id: Uuid,
    pub frozen_disposition: RouteDisposition,
    pub current_disposition: RouteDisposition,
    pub frozen_suspension_event_id: Option<Uuid>,
    pub frozen_use_event_id: Option<Uuid>,
    pub current_decision_event_id: Option<Uuid>,
    pub cited_claim_ids: Vec<Uuid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RouteDisposition {
    Use,
    Suspend,
}

impl RouteDisposition {
    fn from_suspension(suspended: bool) -> Self {
        if suspended { Self::Suspend } else { Self::Use }
    }
}

type RouteUseChangeRow = (
    Uuid,
    Uuid,
    Uuid,
    Option<Uuid>,
    Option<Uuid>,
    bool,
    Option<Uuid>,
    Vec<Uuid>,
);

pub(crate) async fn route_use_changes_in(
    tx: &mut Transaction<'_, Postgres>,
    scope: AnalysisScope,
) -> Result<Vec<RouteUseChange>, sqlx::Error> {
    let changes: Vec<RouteUseChangeRow> = sqlx::query_as(
        "SELECT r.argument_id,r.grounding_set_id,r.conclusion_object_id,r.suspended_by_decision_id,r.use_decision_id,
                COALESCE(latest.disposition='SUSPEND',false),latest.event_id,
                ARRAY(SELECT DISTINCT link.claim_id
                      FROM jsonb_to_recordset(output.workbench_support_links)
                        AS link(claim_id uuid, argument_id uuid, grounding_set_id uuid)
                      WHERE (link.argument_id,link.grounding_set_id)=(r.argument_id,r.grounding_set_id)
                      ORDER BY link.claim_id)
         FROM niccolo.situation_analysis_snapshots s
         LEFT JOIN niccolo.situation_analysis_outputs output
           USING (workspace_id,situation_id,analysis_id)
         CROSS JOIN LATERAL jsonb_to_recordset(s.workbench_support_basis->'routes') AS r(
           argument_id uuid,grounding_set_id uuid,conclusion_object_id uuid,
           suspended_by_decision_id uuid,use_decision_id uuid,grounds_truncated boolean)
         LEFT JOIN LATERAL (
           SELECT event_id,disposition FROM niccolo.epistemic_route_use_decisions d
           WHERE (d.workspace_id,d.situation_id,d.argument_id,d.grounding_set_id)=
                 (s.workspace_id,s.situation_id,r.argument_id,r.grounding_set_id)
           ORDER BY event_no DESC LIMIT 1
         ) latest ON true
         WHERE (s.workspace_id,s.situation_id,s.analysis_id)=($1,$2,$3)
           AND NOT r.grounds_truncated
           AND (r.suspended_by_decision_id IS NOT NULL) <> COALESCE(latest.disposition='SUSPEND',false)
         ORDER BY r.argument_id,r.grounding_set_id",
    )
    .bind(scope.workspace).bind(scope.situation).bind(scope.analysis)
    .fetch_all(&mut **tx).await?;
    Ok(changes
        .into_iter()
        .map(
            |(
                argument_id,
                grounding_set_id,
                conclusion_object_id,
                frozen,
                frozen_use,
                current,
                decision,
                cited_claim_ids,
            )| {
                RouteUseChange {
                    route: GroundingRouteRef {
                        argument_id,
                        grounding_set_id,
                    },
                    frozen_disposition: RouteDisposition::from_suspension(frozen.is_some()),
                    conclusion_object_id,
                    frozen_suspension_event_id: frozen,
                    frozen_use_event_id: frozen_use,
                    current_decision_event_id: decision,
                    cited_claim_ids,
                    current_disposition: RouteDisposition::from_suspension(current),
                }
            },
        )
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RouteCoverage {
    NotRecorded,
    Complete,
    Partial,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalysisDelta {
    pub analysis_id: Uuid,
    pub input_revision: i64,
    pub current_revision: i64,
    pub input_fingerprint: String,
    pub current_fingerprint: String,
    pub input_is_current: bool,
    pub focus_before: String,
    pub focus_now: String,
    pub added_sources: Vec<Uuid>,
    pub removed_sources: Vec<Uuid>,
    pub added_contributions: Vec<situation_store::SnapshotContribution>,
    pub removed_contributions: Vec<RemovedContribution>,
    pub changed_workbench_route_use_count: i64,
    pub workbench_route_use_changes: Vec<RouteUseChange>,
    pub workbench_route_coverage: RouteCoverage,
    pub newly_recorded_shared_origin_count: usize,
    pub newly_recorded_shared_origins: Vec<NewlyRecordedOrigin>,
    pub shared_origin_comparison_is_partial: bool,
}

async fn scoped(
    pool: &PgPool,
    workspace: Uuid,
) -> Result<Transaction<'_, Postgres>, AnalysisDeltaError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let privileged: bool = sqlx::query_scalar(
        "SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname=current_user",
    )
    .fetch_one(&mut *tx)
    .await?;
    if privileged {
        return Err(AnalysisDeltaError::Privileged);
    }
    let _: String = sqlx::query_scalar("SELECT set_config('niccolo.workspace_id',$1,true)")
        .bind(workspace.to_string())
        .fetch_one(&mut *tx)
        .await?;
    crate::authz::bind_auth_digest(&mut tx).await?;
    Ok(tx)
}

fn source_delta(before: &[Uuid], now: &[Uuid]) -> (Vec<Uuid>, Vec<Uuid>) {
    let before: BTreeSet<_> = before.iter().copied().collect();
    let now: BTreeSet<_> = now.iter().copied().collect();
    (
        now.difference(&before).copied().collect(),
        before.difference(&now).copied().collect(),
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NewlyRecordedOrigin {
    #[serde(flatten)]
    pub origin: FrozenSharedOrigin,
    pub matching_frozen_routes: Vec<GroundingRouteRef>,
}

async fn newly_recorded_origins(
    tx: &mut Transaction<'_, Postgres>,
    scope: AnalysisScope,
    current_revision: i64,
    basis: Option<&Basis>,
) -> Result<(Vec<NewlyRecordedOrigin>, bool), sqlx::Error> {
    let Some(frozen) = basis else {
        return Ok((Vec::new(), false));
    };
    let cited: BTreeSet<_> = frozen
        .routes
        .iter()
        .filter(|route| route.suspended_by_decision_id.is_none() && !route.grounds_truncated)
        .map(|route| (route.argument_id, route.grounding_set_id))
        .collect();
    if cited.len() < 2 {
        return Ok((Vec::new(), frozen.shared_origins_are_partial()));
    }
    let current = analysis_workbench_support::capture_basis(
        tx,
        scope.workspace,
        scope.situation,
        current_revision,
    )
    .await?;
    let comparison_is_partial = frozen.shared_origins_are_partial()
        || current
            .as_ref()
            .is_some_and(Basis::shared_origins_are_partial);
    Ok((
        select_new_shared_origins(frozen, current, &cited),
        comparison_is_partial,
    ))
}

fn select_new_shared_origins(
    frozen: &Basis,
    current: Option<Basis>,
    cited: &BTreeSet<(Uuid, Uuid)>,
) -> Vec<NewlyRecordedOrigin> {
    let known: BTreeSet<_> = frozen
        .shared_artifact_origins
        .iter()
        .map(|origin| (origin.conclusion_object_id, origin.source_representation_id))
        .collect();
    current
        .into_iter()
        .flat_map(|basis| basis.shared_artifact_origins)
        .filter(|origin| {
            !known.contains(&(origin.conclusion_object_id, origin.source_representation_id))
        })
        .filter_map(|origin| {
            let matching = origin
                .derivations
                .iter()
                .flat_map(|derivation| &derivation.routes)
                .filter(|route| cited.contains(&(route.argument_id, route.grounding_set_id)))
                .copied()
                .collect::<BTreeSet<_>>();
            (matching.len() >= 2).then(|| NewlyRecordedOrigin {
                origin,
                matching_frozen_routes: matching.into_iter().collect(),
            })
        })
        .collect()
}

pub async fn get(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    analysis: Uuid,
) -> Result<AnalysisDelta, AnalysisDeltaError> {
    let mut tx = scoped(pool, workspace).await?;
    let frozen: Option<(i64, String)> = sqlx::query_as(
        "SELECT input_revision,input_fingerprint FROM niccolo.situation_analysis_snapshots \
         WHERE workspace_id=$1 AND situation_id=$2 AND analysis_id=$3",
    )
    .bind(workspace)
    .bind(situation)
    .bind(analysis)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((input_revision, input_fingerprint)) = frozen else {
        return Err(AnalysisDeltaError::Invisible);
    };
    let before = situation_store::snapshot_in_tx(&mut tx, workspace, situation, input_revision)
        .await
        .map_err(|e| match e {
            situation_store::SituationStoreError::Database(e) => AnalysisDeltaError::Database(e),
            situation_store::SituationStoreError::Invisible => AnalysisDeltaError::Invisible,
            _ => AnalysisDeltaError::Integrity,
        })?;
    if before.fingerprint != input_fingerprint {
        return Err(AnalysisDeltaError::Integrity);
    }
    let now = situation_store::current_snapshot_in_tx(&mut tx, workspace, situation)
        .await
        .map_err(|e| match e {
            situation_store::SituationStoreError::Database(e) => AnalysisDeltaError::Database(e),
            situation_store::SituationStoreError::Invisible => AnalysisDeltaError::Invisible,
            _ => AnalysisDeltaError::Integrity,
        })?;
    let (added_sources, removed_sources) = source_delta(&before.sources, &now.sources);
    let before_map: BTreeMap<_, _> = before
        .contributions
        .iter()
        .cloned()
        .map(|c| (c.id, c))
        .collect();
    let now_map: BTreeMap<_, _> = now
        .contributions
        .iter()
        .cloned()
        .map(|c| (c.id, c))
        .collect();
    let added_contributions = now_map
        .iter()
        .filter(|(id, _)| !before_map.contains_key(id))
        .map(|(_, c)| c.clone())
        .collect::<Vec<_>>();
    let removed_ids = before_map
        .keys()
        .filter(|id| !now_map.contains_key(id))
        .copied()
        .collect::<Vec<_>>();
    let mut removed_contributions = Vec::with_capacity(removed_ids.len());
    for id in removed_ids {
        let row: Option<(String, Option<Uuid>)> = sqlx::query_as(
            "SELECT status,corrected_by FROM niccolo.situation_contributions \
             WHERE workspace_id=$1 AND situation_id=$2 AND contribution_id=$3",
        )
        .bind(workspace)
        .bind(situation)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((current_status, corrected_by)) = row else {
            return Err(AnalysisDeltaError::Integrity);
        };
        let old = before_map
            .get(&id)
            .expect("removed id came from frozen snapshot");
        removed_contributions.push(RemovedContribution {
            contribution_id: id,
            kind: old.kind.clone(),
            text: old.text.clone(),
            current_status,
            corrected_by,
        });
    }
    let workbench_route_use_changes = route_use_changes_in(
        &mut tx,
        AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await?;
    let changed_workbench_route_use_count = workbench_route_use_changes.len() as i64;
    let basis = analysis_workbench_support::read_in(
        &mut tx,
        AnalysisScope {
            workspace,
            situation,
            analysis,
        },
    )
    .await?;
    let workbench_route_coverage = match basis.as_ref() {
        None => RouteCoverage::NotRecorded,
        Some(basis)
            if basis.truncated || basis.routes.iter().any(|route| route.grounds_truncated) =>
        {
            RouteCoverage::Partial
        }
        Some(_) => RouteCoverage::Complete,
    };
    let (newly_recorded_shared_origins, shared_origin_comparison_is_partial) =
        newly_recorded_origins(
            &mut tx,
            AnalysisScope {
                workspace,
                situation,
                analysis,
            },
            now.revision,
            basis.as_ref(),
        )
        .await?;
    tx.commit().await?;
    Ok(AnalysisDelta {
        analysis_id: analysis,
        input_revision,
        current_revision: now.revision,
        input_fingerprint,
        current_fingerprint: now.fingerprint.clone(),
        input_is_current: input_revision == now.revision,
        focus_before: before.focus,
        focus_now: now.focus,
        added_sources,
        removed_sources,
        added_contributions,
        removed_contributions,
        changed_workbench_route_use_count,
        workbench_route_use_changes,
        workbench_route_coverage,
        newly_recorded_shared_origin_count: newly_recorded_shared_origins.len(),
        newly_recorded_shared_origins,
        shared_origin_comparison_is_partial,
    })
}
