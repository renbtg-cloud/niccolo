//! Read-only follow-up questions about a selected chronology.
use super::{WorkbenchError, chronology, detail_exposure::DetailSource};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Probe {
    VerifyOpposingOrders {
        source_report_id: Uuid,
        opposing_report_ids: Vec<Uuid>,
    },
    CheckSelectedReports {
        unavailable_report_ids: Vec<Uuid>,
        withdrawn_report_ids: Vec<Uuid>,
    },
    CheckReplacementReports {
        replacements: Vec<Replacement>,
    },
    FindSourceForOrder {
        left: DetailSource,
        right: DetailSource,
    },
}

#[derive(Serialize)]
pub struct Replacement {
    withdrawn_report_id: Uuid,
    replacement_report_id: Uuid,
}

#[derive(Serialize)]
pub struct ResultView {
    pub comparison: chronology::Comparison,
    pub follow_up: Option<Probe>,
}

pub async fn examine(
    pool: &PgPool,
    workspace: Uuid,
    situation: Uuid,
    input: chronology::Input,
) -> Result<ResultView, WorkbenchError> {
    let selected = input.report_ids.clone();
    let comparison = chronology::compare(pool, workspace, situation, input).await?;
    let replacements: Vec<_> = comparison
        .selected_withdrawals
        .iter()
        .filter_map(|report| {
            let replacement_report_id = report.withdrawal.as_ref()?.replacement_report_id?;
            (!selected.contains(&replacement_report_id)).then_some(Replacement {
                withdrawn_report_id: report.report_id,
                replacement_report_id,
            })
        })
        .collect();
    let follow_up = if let Some(step) = comparison.conflicted_steps.first() {
        Some(Probe::VerifyOpposingOrders {
            source_report_id: step.report_id,
            opposing_report_ids: step.opposing_report_ids.clone(),
        })
    } else if comparison.order == chronology::Order::Undetermined && !replacements.is_empty() {
        Some(Probe::CheckReplacementReports { replacements })
    } else if comparison.unavailable_report_ids.len() > comparison.withdrawn_report_ids.len() {
        Some(Probe::CheckSelectedReports {
            unavailable_report_ids: comparison.unavailable_report_ids.clone(),
            withdrawn_report_ids: comparison.withdrawn_report_ids.clone(),
        })
    } else if comparison.order == chronology::Order::Undetermined {
        Some(Probe::FindSourceForOrder {
            left: comparison.left.clone(),
            right: comparison.right.clone(),
        })
    } else {
        None
    };
    Ok(ResultView {
        comparison,
        follow_up,
    })
}
