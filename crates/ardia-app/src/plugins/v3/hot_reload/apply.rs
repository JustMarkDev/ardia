use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::manager::Manager;
use super::plan::Plan;
use super::{BUDGET, NOT_RUNNING};

fn run(manager: &Arc<Manager>, id: &str, plan: &Plan) -> Result<(), String> {
    if plan.restarts_runtime() {
        return manager.reload_locked(id);
    }
    let Some(pillars) = manager.pillars(id) else {
        return if plan.is_empty() {
            Ok(())
        } else if manager.is_running(id) {
            Err(format!("{id}: {NOT_RUNNING}"))
        } else {
            manager.reload_locked(id)
        };
    };
    let assets = if plan.page_assets {
        pillars.reread_page_assets()
    } else {
        Ok(())
    };
    if !plan.extensions.is_empty() {
        pillars.reload_extensions(plan.extensions.clone());
    }
    assets
}

fn record(manager: &Manager, id: &str, took: Duration, outcome: &Result<(), String>) {
    manager.note_reload(id, took);
    ardia_telemetry::counts::count(if outcome.is_ok() {
        "plugins_v3_hot_reloads"
    } else {
        "plugins_v3_hot_reload_failures"
    });
    if took > BUDGET {
        ardia_telemetry::counts::count("plugins_v3_hot_reloads_over_budget");
    }
}

pub fn apply(manager: &Arc<Manager>, id: &str, plan: &Plan) -> Result<(), String> {
    manager
        .apply_hot_reload_if(id, plan, || true)
        .expect("unconditional reload")
}

pub(in super::super) fn apply_locked(
    manager: &Arc<Manager>,
    id: &str,
    plan: &Plan,
) -> Result<(), String> {
    let started = Instant::now();
    let outcome = run(manager, id, plan);
    record(manager, id, started.elapsed(), &outcome);
    outcome
}
