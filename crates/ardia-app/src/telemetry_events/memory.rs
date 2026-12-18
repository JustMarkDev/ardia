use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ardia_telemetry::{Consent, still_valid};
use serde_json::{Map, Value, json};

use super::{
    HANGS, HOUR_MS, MAIN_WORK, STARTED_AT, coordinator, now_ms, platform, process_cpu_fields,
};
use crate::coordinator::AppCoordinator;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub kind: String,
    pub memory: f64,
    pub cpu: f64,
    pub pid: Option<i64>,
    pub id: i64,
}

pub fn tasks_of(reply: &Value) -> Vec<Task> {
    let list = reply
        .as_array()
        .or_else(|| reply["tasks"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    list.iter()
        .map(|task| Task {
            kind: task["type"].as_str().unwrap_or("unknown").to_owned(),
            memory: task["memory"].as_f64().unwrap_or(0.0),
            cpu: task["cpu"].as_f64().unwrap_or(0.0),
            pid: task["pid"].as_i64(),
            id: task["id"].as_i64().unwrap_or(0),
        })
        .collect()
}

fn mb(bytes: f64) -> i64 {
    (bytes / 1_048_576.0).round() as i64
}

pub fn memory_fields(tasks: &[Task]) -> Option<Map<String, Value>> {
    let (mut total, mut browser, mut gpu, mut renderers) = (0.0, 0.0, 0.0, 0);
    let mut count = |kind: &str, memory: f64| {
        total += memory;
        match kind {
            "browser" => browser += memory,
            "gpu" => gpu += memory,
            "renderer" => renderers += 1,
            _ => {}
        }
    };
    let mut processes = HashMap::with_capacity(tasks.len());
    for task in tasks {
        let memory = task.memory.max(0.0);
        if let Some(pid) = task.pid.filter(|pid| *pid > 0) {
            let (_, peak) = processes.entry(pid).or_insert((task.kind.as_str(), memory));
            *peak = peak.max(memory);
        } else {
            count(&task.kind, memory);
        }
    }
    for (kind, memory) in processes.into_values() {
        count(kind, memory);
    }
    if total <= 0.0 {
        return None;
    }
    let mut props = process_cpu_fields(tasks);
    props.insert("total_mb".into(), json!(mb(total)));
    props.insert("browser_mb".into(), json!(mb(browser)));
    props.insert("gpu_mb".into(), json!(mb(gpu)));
    props.insert("renderer_processes".into(), json!(renderers));
    Some(props)
}

fn main_process_work(now: i64) -> Map<String, Value> {
    let Some((cpu_ms, wakeups)) = platform::cpu_and_wakeups() else {
        return Map::new();
    };
    let before = MAIN_WORK.lock().replace((now, cpu_ms, wakeups));
    let Some((at, cpu_before, wakeups_before)) = before else {
        return Map::new();
    };
    let seconds = (now - at) as f64 / 1000.0;
    if seconds < 60.0 || cpu_ms < cpu_before {
        return Map::new();
    }
    Map::from_iter([
        (
            "browser_cpu_pct".to_owned(),
            json!((((cpu_ms - cpu_before) / (seconds * 1000.0)) * 1000.0).round() / 10.0),
        ),
        (
            "browser_wakeups_per_s".to_owned(),
            json!((((wakeups - wakeups_before) / seconds) * 10.0).round() / 10.0),
        ),
    ])
}

pub(super) fn take_hangs(consent: Option<&Consent>) -> Map<String, Value> {
    let taken = HANGS.lock().taken.take(consent).unwrap_or_default();
    if taken.is_empty() {
        return Map::new();
    }
    let mut props = Map::new();
    for field in [
        "renderer_unresponsive",
        "renderer_unresponsive_exited",
        "renderer_unresponsive_under_5s",
        "renderer_unresponsive_5_30s",
        "renderer_unresponsive_30s_2m",
        "renderer_unresponsive_over_2m",
    ] {
        props.insert(field.into(), json!(taken.get(field).copied().unwrap_or(0)));
    }
    props
}

pub fn sample_memory() {
    let consent = crate::counted::token();
    if !still_valid(consent.as_ref()) {
        return;
    }
    let Some(coordinator) = coordinator() else {
        return;
    };
    coordinator.post(move |coordinator| list_tasks(coordinator, consent, true));
}

fn list_tasks(coordinator: &AppCoordinator, consent: Option<Consent>, warm_up: bool) {
    let Some(engine) = coordinator.engine() else {
        return;
    };
    let reply = engine.call_service("ac_tasks_list", "", "{}");
    let tabs = coordinator.store().snapshot().tabs.len();
    let me = coordinator.weak();
    coordinator.spawn(async move {
        let tasks = reply
            .await
            .map(|reply| tasks_of(&reply))
            .unwrap_or_default();
        if warm_up {
            crate::counted::schedule_under("memory-sample", Duration::from_secs(2), move || {
                if let Some(coordinator) = me.upgrade() {
                    coordinator.post(move |coordinator| list_tasks(coordinator, consent, false));
                }
            });
            return;
        }
        send_memory(&tasks, tabs, consent.as_ref());
    });
}

fn send_memory(tasks: &[Task], tabs: usize, consent: Option<&Consent>) {
    if !still_valid(consent) {
        return;
    }
    if let Some(props) = memory_event_props(tasks, tabs, consent) {
        ardia_telemetry::capture_for("perf_memory", props, consent);
    }
}

pub(super) fn memory_event_props(
    tasks: &[Task],
    tabs: usize,
    consent: Option<&Consent>,
) -> Option<Map<String, Value>> {
    let mut props = memory_fields(tasks)?;
    props.extend(main_process_work(now_ms()));
    props.extend(take_hangs(consent));
    props.insert(
        "stop_breathing_s".into(),
        json!(ardia_ui::content::stop_breathing::take_stop_breathing_s()),
    );
    props.insert("tabs".into(), json!(tabs));
    let started = STARTED_AT.load(Ordering::Relaxed);
    props.insert(
        "uptime_hours".into(),
        json!(((now_ms() - started) as f64 / HOUR_MS as f64).round() as i64),
    );
    Some(props)
}
