//! Explicit operator reconciliation only; never a retry waiver or inferred zero charge.
//! Parent courses module owns registration and the revision DTO.
use super::{runtime, AppState, RevisionRef};
use crate::courses::store::{CostEntry, Usage};
use serde::Deserialize;
use tauri::State;

const ERROR: &str = "Liability request rejected. Stop active jobs, refresh this course revision and exact ledger entry, and verify actual charge, usage, provider request identity and provenance. Unknown charges remain blocking.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostReconcileRequest {
    pub course_id: String,
    pub expected_revision: i64,
    pub expected: CostEntry,
    pub actual_micros: i64,
    pub usage: Usage,
    pub acknowledge_verified_charge: bool,
    pub provenance: String,
}

#[tauri::command]
pub fn course_costs_get(
    state: State<'_, AppState>,
    request: RevisionRef,
) -> Result<Vec<CostEntry>, String> {
    runtime(&state)?
        .store
        .costs_get(&request.course_id, request.expected_revision)
        .map_err(|_| ERROR.into())
}

#[tauri::command]
pub fn course_cost_reconcile(
    state: State<'_, AppState>,
    request: CostReconcileRequest,
) -> Result<CostEntry, String> {
    runtime(&state)?
        .store
        .reconcile_cost(
            &request.course_id,
            request.expected_revision,
            request.expected,
            request.actual_micros,
            request.usage,
            request.acknowledge_verified_charge,
            &request.provenance,
        )
        .map_err(|_| ERROR.into())
}
