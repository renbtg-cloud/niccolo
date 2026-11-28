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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub left: DetailSource,
    pub right: DetailSource,
    pub report_ids: Vec<Uuid>,
    pub known_through: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcrossCutoffs {
    pub left: DetailSource,
    pub right: DetailSource,
    pub report_ids: Vec<Uuid>,
    pub earlier_cutoff: String,
    pub later_cutoff: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternatives {
    pub left: DetailSource,
    pub right: DetailSource,
    pub known_through: String,
    pub selections: Vec<Selection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceOmissions {
    pub left: DetailSource,
    pub right: DetailSource,
    pub report_ids: Vec<Uuid>,
    pub known_through: String,
    pub source_representation_ids: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct SourceOmissionComparison {
    pub baseline: Comparison,
    pub omissions: Vec<SourceOmission>,
}

#[derive(Serialize)]
pub struct SourceOmission {
    pub representation_id: Uuid,
    pub omitted_report_ids: Vec<Uuid>,
    pub order_changed: bool,
    pub comparison: Comparison,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub selection_id: Uuid,
    pub report_ids: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct AlternativeComparisons {
    pub comparisons: Vec<SelectedComparison>,
    pub conclusions_differ: bool,
}

#[derive(Serialize)]
pub struct SelectedComparison {
    pub selection_id: Uuid,
    pub comparison: Comparison,
}

#[derive(Serialize)]
pub struct ComparisonChange {
    pub earlier: Comparison,
    pub later: Comparison,
    pub newly_considered_report_ids: Vec<Uuid>,
    pub newly_withdrawn_report_ids: Vec<Uuid>,
    pub order_changed: bool,
    pub returned_paths_changed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Order {
    LeftBeforeRight,
    RightBeforeLeft,
    SameEvent,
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub same_event_path: Vec<event_order::Report>,
    pub unavailable_report_ids: Vec<Uuid>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub withdrawn_report_ids: Vec<Uuid>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selected_withdrawals: Vec<event_order::Report>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicted_steps: Vec<ConflictedStep>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shared_chain_sources: Vec<SharedChainSource>,
    pub order_is_conditional_on_selected_reports: bool,
}

#[derive(Serialize)]
pub struct ConflictedStep {
    pub report_id: Uuid,
    pub opposing_report_ids: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct SharedChainSource {
    pub representation_id: Uuid,
    pub report_ids: BTreeSet<Uuid>,
}

fn path(outgoing: &Adjacency, from: Anchor, to: Anchor) -> Vec<usize> {
    find_path(from, to, |node| {
        outgoing.get(&node).into_iter().flatten().copied()
    })
}

fn strict_path(
    outgoing: &Adjacency,
    same_event: &BTreeSet<usize>,
    from: Anchor,
    to: Anchor,
    excluded: Option<usize>,
) -> Vec<usize> {
    find_path((from, false), (to, true), |(node, strict)| {
        outgoing
            .get(&node)
            .into_iter()
            .flatten()
            .filter(move |&&(_, edge)| excluded != Some(edge))
            .map(move |&(next, edge)| ((next, strict || !same_event.contains(&edge)), edge))
    })
}

fn find_path<N: Copy + Ord, Edges: IntoIterator<Item = (N, usize)>>(
    from: N,
    to: N,
    edges_at: impl Fn(N) -> Edges,
) -> Vec<usize> {
    let mut queue = VecDeque::from([from]);
    let mut visited = BTreeSet::from([from]);
    let mut parents = BTreeMap::new();
    while let Some(current) = queue.pop_front() {
        for (next, edge) in edges_at(current) {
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

pub async fn compare_cutoffs(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: AcrossCutoffs,
) -> Result<ComparisonChange, WorkbenchError> {
    if !calendar_date(&input.earlier_cutoff)
        || !calendar_date(&input.later_cutoff)
        || input.earlier_cutoff > input.later_cutoff
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let lookup = |known_through| Input {
        left: input.left.clone(),
        right: input.right.clone(),
        report_ids: input.report_ids.clone(),
        known_through,
    };
    let earlier = compare_in(&mut tx, workspace, situation, lookup(input.earlier_cutoff)).await?;
    let later = compare_in(&mut tx, workspace, situation, lookup(input.later_cutoff)).await?;
    tx.commit().await?;

    let newly_considered_report_ids = missing_from(
        &earlier.unavailable_report_ids,
        &later.unavailable_report_ids,
    );
    let newly_withdrawn_report_ids =
        missing_from(&later.withdrawn_report_ids, &earlier.withdrawn_report_ids);
    let paths_match = |left: &[event_order::Report], right: &[event_order::Report]| {
        left.iter()
            .map(|r| r.report_id)
            .eq(right.iter().map(|r| r.report_id))
    };
    let returned_paths_changed = !paths_match(&earlier.left_before_right, &later.left_before_right)
        || !paths_match(&earlier.right_before_left, &later.right_before_left)
        || !paths_match(&earlier.same_event_path, &later.same_event_path);
    Ok(ComparisonChange {
        order_changed: earlier.order != later.order,
        earlier,
        later,
        newly_considered_report_ids,
        newly_withdrawn_report_ids,
        returned_paths_changed,
    })
}

pub async fn compare_alternatives(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: Alternatives,
) -> Result<AlternativeComparisons, WorkbenchError> {
    const MAX_SELECTIONS: usize = 8;
    const MAX_TOTAL_SELECTED_REPORTS: usize = 512;
    let mut ids = BTreeSet::new();
    if !(2..=MAX_SELECTIONS).contains(&input.selections.len())
        || input.selections.iter().any(|selection| {
            selection.selection_id.is_nil()
                || !ids.insert(selection.selection_id)
                || selection.report_ids.len() > MAX_REPORTS
        })
        || input
            .selections
            .iter()
            .map(|s| s.report_ids.len())
            .sum::<usize>()
            > MAX_TOTAL_SELECTED_REPORTS
    {
        return Err(WorkbenchError::Invalid);
    }
    let mut tx = scoped(pool, workspace, true).await?;
    let mut comparisons = Vec::with_capacity(input.selections.len());
    for selection in input.selections {
        let comparison = compare_in(
            &mut tx,
            workspace,
            situation,
            Input {
                left: input.left.clone(),
                right: input.right.clone(),
                known_through: input.known_through.clone(),
                report_ids: selection.report_ids,
            },
        )
        .await?;
        comparisons.push(SelectedComparison {
            selection_id: selection.selection_id,
            comparison,
        });
    }
    tx.commit().await?;
    let conclusions_differ = comparisons[1..]
        .iter()
        .any(|item| item.comparison.order != comparisons[0].comparison.order);
    Ok(AlternativeComparisons {
        comparisons,
        conclusions_differ,
    })
}

fn missing_from(sorted: &[Uuid], other: &[Uuid]) -> Vec<Uuid> {
    sorted
        .iter()
        .copied()
        .filter(|id| other.binary_search(id).is_err())
        .collect()
}

pub async fn compare_source_omissions(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    request: SourceOmissions,
) -> Result<SourceOmissionComparison, WorkbenchError> {
    let unique_sources: BTreeSet<_> = request.source_representation_ids.iter().copied().collect();
    if !(1..=8).contains(&request.source_representation_ids.len())
        || unique_sources.len() != request.source_representation_ids.len()
        || unique_sources.contains(&Uuid::nil())
    {
        return Err(WorkbenchError::Invalid);
    }
    let input = Input {
        left: request.left,
        right: request.right,
        report_ids: request.report_ids,
        known_through: request.known_through,
    };
    let mut tx = scoped(pool, workspace, true).await?;
    let reports = load_selected_reports(&mut tx, workspace, situation, &input).await?;
    tx.commit().await?;

    let baseline = evaluate(&input, &reports, None);
    let omissions = request
        .source_representation_ids
        .into_iter()
        .map(|representation_id| {
            let omit = |report: &event_order::Report| {
                report.withdrawal.is_none()
                    && report.input.source().representation_id == representation_id
            };
            let omitted_report_ids: Vec<_> = reports
                .iter()
                .filter(|report| omit(report))
                .map(|report| report.report_id)
                .collect();
            let comparison = evaluate(&input, &reports, Some(representation_id));
            SourceOmission {
                representation_id,
                omitted_report_ids,
                order_changed: baseline.order != comparison.order,
                comparison,
            }
        })
        .collect();
    Ok(SourceOmissionComparison {
        baseline,
        omissions,
    })
}

pub(super) async fn compare_in(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    input: Input,
) -> Result<Comparison, WorkbenchError> {
    let reports = load_selected_reports(tx, workspace, situation, &input).await?;
    Ok(evaluate(&input, &reports, None))
}

async fn load_selected_reports(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    situation: Uuid,
    input: &Input,
) -> Result<Vec<event_order::Report>, WorkbenchError> {
    let requested: BTreeSet<_> = input.report_ids.iter().copied().collect();
    if input.report_ids.len() > MAX_REPORTS
        || requested.len() != input.report_ids.len()
        || requested.contains(&Uuid::nil())
        || input.left == input.right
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
    event_order::selected(
        tx,
        workspace,
        situation,
        &input.known_through,
        &input.report_ids,
    )
    .await
}

fn evaluate(
    input: &Input,
    reports: &[event_order::Report],
    omitted_source: Option<Uuid>,
) -> Comparison {
    let mut outgoing = Adjacency::new();
    let mut equivalences = Adjacency::new();
    let mut same_event = BTreeSet::new();
    let mut unavailable: BTreeSet<_> = input.report_ids.iter().copied().collect();
    let mut withdrawn_report_ids = Vec::new();
    let mut selected_withdrawals = Vec::new();
    for (index, report) in reports.iter().enumerate() {
        if report.withdrawal.is_some() {
            withdrawn_report_ids.push(report.report_id);
            selected_withdrawals.push(report.clone());
            continue;
        }
        unavailable.remove(&report.report_id);
        if omitted_source == Some(report.input.source().representation_id) {
            continue;
        }
        let (source, target) = report.input.anchors();
        let (from, to) = (key(source), key(target));
        outgoing.entry(from).or_default().push((to, index));
        if matches!(report.input, event_order::Input::SameEvent(_)) {
            same_event.insert(index);
            outgoing.entry(to).or_default().push((from, index));
            equivalences.entry(from).or_default().push((to, index));
            equivalences.entry(to).or_default().push((from, index));
        }
    }
    let left = key(&input.left);
    let right = key(&input.right);
    let mut without_conflicts = Adjacency::new();
    let mut opposing_paths = BTreeMap::new();
    for (&from, edges) in &outgoing {
        for &(to, index) in edges {
            let opposing = if same_event.contains(&index) {
                strict_path(&outgoing, &same_event, to, from, Some(index))
            } else {
                path(&outgoing, to, from)
            };
            if opposing.is_empty() {
                without_conflicts.entry(from).or_default().push((to, index));
            } else {
                opposing_paths.entry(index).or_insert(opposing);
            }
        }
    }
    // A contradiction attaches to the report in both traversal directions.
    for edges in without_conflicts.values_mut() {
        edges.retain(|&(_, index)| !opposing_paths.contains_key(&index));
    }
    let equivalent = path(&equivalences, left, right);
    let directional_path = |graph, from, to| {
        if equivalent.is_empty() {
            path(graph, from, to)
        } else {
            strict_path(graph, &same_event, from, to, None)
        }
    };
    let chain = |from, to| {
        let clean = directional_path(&without_conflicts, from, to);
        if clean.is_empty() {
            directional_path(&outgoing, from, to)
        } else {
            clean
        }
    };
    let left_chain = chain(left, right);
    let right_chain = chain(right, left);
    let mut source_uses = BTreeMap::<Uuid, BTreeSet<Uuid>>::new();
    for &index in left_chain.iter().chain(&right_chain).chain(&equivalent) {
        let report = &reports[index];
        source_uses
            .entry(report.input.source().representation_id)
            .or_default()
            .insert(report.report_id);
    }
    let shared_chain_sources = source_uses
        .into_iter()
        .filter(|(_, reports)| reports.len() > 1)
        .map(|(representation_id, report_ids)| SharedChainSource {
            representation_id,
            report_ids,
        })
        .collect();
    let conflicted_steps: Vec<_> = left_chain
        .iter()
        .chain(&right_chain)
        .chain(&equivalent)
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|index| {
            opposing_paths.get(&index).map(|opposing| ConflictedStep {
                report_id: reports[index].report_id,
                opposing_report_ids: opposing
                    .iter()
                    .map(|&edge| reports[edge].report_id)
                    .collect(),
            })
        })
        .collect();
    let order = match (
        left_chain.is_empty(),
        right_chain.is_empty(),
        equivalent.is_empty(),
    ) {
        _ if !conflicted_steps.is_empty() => Order::Conflict,
        (false, false, _) | (false, _, false) | (_, false, false) => Order::Conflict,
        (false, true, true) => Order::LeftBeforeRight,
        (true, false, true) => Order::RightBeforeLeft,
        (true, true, false) => Order::SameEvent,
        (true, true, true) => Order::Undetermined,
    };
    let reported = |chain: Vec<usize>| {
        chain
            .into_iter()
            .map(|index| reports[index].clone())
            .collect()
    };
    Comparison {
        order,
        known_through: input.known_through.clone(),
        left: input.left.clone(),
        right: input.right.clone(),
        left_before_right: reported(left_chain),
        right_before_left: reported(right_chain),
        same_event_path: reported(equivalent),
        unavailable_report_ids: unavailable.into_iter().collect(),
        withdrawn_report_ids,
        selected_withdrawals,
        conflicted_steps,
        shared_chain_sources,
        order_is_conditional_on_selected_reports: true,
    }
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
