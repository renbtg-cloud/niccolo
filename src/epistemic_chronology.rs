//! Reachability under an explicitly chosen set of attributed strict-order reports.
use super::{
    WorkbenchError, detail_exposure::DetailSource, event_order, public_prominence::calendar_date,
    scoped,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use uuid::Uuid;

pub(super) const MAX_REPORTS: usize = 128;
type Anchor = (Uuid, Uuid);
type Adjacency = BTreeMap<Anchor, Vec<(Anchor, usize)>>;

fn key(source: &DetailSource) -> Anchor {
    (source.object_id, source.representation_id)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub left: DetailSource,
    pub right: DetailSource,
    pub report_ids: Vec<Uuid>,
    pub known_through: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Order {
    LeftBeforeRight,
    RightBeforeLeft,
    Conflict,
    Undetermined,
}

#[derive(Serialize)]
pub struct Comparison {
    pub order: Order,
    pub known_through: String,
    pub left: DetailSource,
    pub right: DetailSource,
    pub left_before_right: Vec<event_order::Report>,
    pub right_before_left: Vec<event_order::Report>,
    pub unavailable_report_ids: Vec<Uuid>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub withdrawn_report_ids: Vec<Uuid>,
    pub order_is_conditional_on_selected_reports: bool,
}

fn path(outgoing: &Adjacency, from: Anchor, to: Anchor) -> Vec<usize> {
    let mut queue = VecDeque::from([from]);
    let mut visited = BTreeSet::from([from]);
    let mut parents = BTreeMap::new();
    while let Some(current) = queue.pop_front() {
        let Some(edges) = outgoing.get(&current) else {
            continue;
        };
        for &(next, edge) in edges {
            if !visited.insert(next) {
                continue;
            }
            parents.insert(next, (current, edge));
            if next == to {
                let mut chain = Vec::new();
                let mut step = to;
                while let Some(&(parent, link)) = parents.get(&step) {
                    chain.push(link);
                    step = parent;
                }
                chain.reverse();
                return chain;
            }
            queue.push_back(next);
        }
    }
    Vec::new()
}

pub async fn compare(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: Input,
) -> Result<Comparison, WorkbenchError> {
    let mut tx = scoped(pool, workspace, true).await?;
    let comparison = compare_in(&mut tx, workspace, situation, input).await?;
    tx.commit().await?;
    Ok(comparison)
}

pub(super) async fn compare_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    input: Input,
) -> Result<Comparison, WorkbenchError> {
    let requested: BTreeSet<Uuid> = input.report_ids.iter().copied().collect();
    if input.report_ids.len() > MAX_REPORTS
        || requested.len() != input.report_ids.len()
        || requested.contains(&Uuid::nil())
        || input.left.object_id == input.right.object_id
        || !calendar_date(&input.known_through)
    {
        return Err(WorkbenchError::Invalid);
    }
    let exists: bool = sqlx::query_scalar(
        "SELECT count(*)=2 FROM niccolo.workbench_artifact_provenance
         WHERE workspace_id=$1 AND situation_id=$2
           AND (object_id,representation_id) IN (($3,$4),($5,$6))",
    )
    .bind(workspace)
    .bind(situation)
    .bind(input.left.object_id)
    .bind(input.left.representation_id)
    .bind(input.right.object_id)
    .bind(input.right.representation_id)
    .fetch_one(&mut **tx)
    .await?;
    if !exists {
        return Err(WorkbenchError::Invisible);
    }
    let reports = event_order::selected(
        tx,
        workspace,
        situation,
        &input.known_through,
        &input.report_ids,
    )
    .await?;

    let mut outgoing = Adjacency::new();
    let mut unavailable = requested;
    let mut withdrawn_report_ids = Vec::new();
    for (index, (report, withdrawn)) in reports.iter().enumerate() {
        if *withdrawn {
            withdrawn_report_ids.push(report.report_id);
            continue;
        }
        outgoing
            .entry(key(&report.input.earlier))
            .or_default()
            .push((key(&report.input.later), index));
        unavailable.remove(&report.report_id);
    }
    let left = key(&input.left);
    let right = key(&input.right);
    let chain = |from, to| {
        path(&outgoing, from, to)
            .into_iter()
            .map(|index| reports[index].0.clone())
            .collect::<Vec<_>>()
    };
    let left_before_right = chain(left, right);
    let right_before_left = chain(right, left);
    let order = match (left_before_right.is_empty(), right_before_left.is_empty()) {
        (false, true) => Order::LeftBeforeRight,
        (true, false) => Order::RightBeforeLeft,
        (false, false) => Order::Conflict,
        (true, true) => Order::Undetermined,
    };
    Ok(Comparison {
        order,
        known_through: input.known_through,
        left: input.left,
        right: input.right,
        left_before_right,
        right_before_left,
        unavailable_report_ids: unavailable.into_iter().collect(),
        withdrawn_report_ids,
        order_is_conditional_on_selected_reports: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_shortest_paths_across_cycles_without_using_an_unselected_direction() {
        let node = |id| (Uuid::from_u128(id), Uuid::from_u128(10 + id));
        let (a, b, c, d) = (node(1), node(2), node(3), node(4));
        let edges = BTreeMap::from([
            (a, vec![(b, 0), (c, 1)]),
            (b, vec![(a, 2), (d, 3)]),
            (c, vec![(d, 4)]),
        ]);
        assert_eq!(path(&edges, a, d), [0, 3]);
        assert_eq!(path(&edges, b, c), [2, 1]);
        assert!(path(&edges, d, a).is_empty());
    }
}
