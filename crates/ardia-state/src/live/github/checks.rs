use std::collections::{HashMap, hash_map::Entry};

use serde_json::Value;

use super::{parse_rfc3339, text};
use crate::live::{CheckState, PullRequestCheck};

fn check_state(check: &Value) -> CheckState {
    if text(check, "__typename") == Some("StatusContext") {
        return match text(check, "state") {
            Some("SUCCESS") => CheckState::Success,
            Some("FAILURE" | "ERROR") => CheckState::Failure,
            _ => CheckState::Pending,
        };
    }
    let status = text(check, "status").unwrap_or_default();
    if status != "COMPLETED" {
        return if status == "IN_PROGRESS" {
            CheckState::Pending
        } else {
            CheckState::Queued
        };
    }
    match text(check, "conclusion") {
        Some("SUCCESS") => CheckState::Success,
        Some("NEUTRAL" | "SKIPPED" | "STALE") => CheckState::Neutral,
        _ => CheckState::Failure,
    }
}

fn is_check_run(check: &Value) -> bool {
    text(check, "__typename") == Some("CheckRun")
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum CheckIdentity {
    Run {
        app: String,
        workflow_id: String,
        workflow: String,
        name: String,
    },
    Status {
        context: String,
    },
}

fn check_identity(check: &Value) -> CheckIdentity {
    let owned = |pointer| {
        check
            .pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    if is_check_run(check) {
        CheckIdentity::Run {
            app: owned("/checkSuite/app/slug"),
            workflow_id: owned("/checkSuite/workflowRun/workflow/id"),
            workflow: owned("/checkSuite/workflowRun/workflow/name"),
            name: owned("/name"),
        }
    } else {
        CheckIdentity::Status {
            context: owned("/context"),
        }
    }
}

fn check_recency(check: &Value) -> (i64, i64, i64) {
    let at = |key| text(check, key).and_then(parse_rfc3339);
    if !is_check_run(check) {
        let created = at("createdAt").unwrap_or(i64::MIN);
        return (i64::MIN, created, created);
    }
    let created_order = check
        .get("databaseId")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MIN);
    let unfinished_default = if text(check, "status") == Some("COMPLETED") {
        i64::MIN
    } else {
        i64::MAX
    };
    let completed = at("completedAt");
    (
        created_order,
        at("startedAt").or(completed).unwrap_or(unfinished_default),
        completed.unwrap_or(unfinished_default),
    )
}

pub fn latest_checks(nodes: &[Value]) -> Vec<PullRequestCheck> {
    let mut slots: Vec<(usize, (i64, i64, i64, usize))> = Vec::new();
    let mut slot_of: HashMap<CheckIdentity, usize> = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        let (created_order, started, finished) = check_recency(node);
        let rank = (created_order, started, finished, index);
        match slot_of.entry(check_identity(node)) {
            Entry::Occupied(slot) => {
                let held = &mut slots[*slot.get()];
                if rank > held.1 {
                    *held = (index, rank);
                }
            }
            Entry::Vacant(slot) => {
                slot.insert(slots.len());
                slots.push((index, rank));
            }
        }
    }
    slots
        .into_iter()
        .map(|(index, _)| {
            let node = &nodes[index];
            let run = is_check_run(node);
            PullRequestCheck {
                name: text(node, if run { "name" } else { "context" })
                    .unwrap_or_default()
                    .to_owned(),
                state: check_state(node),
                url: text(node, if run { "detailsUrl" } else { "targetUrl" }).map(str::to_owned),
            }
        })
        .collect()
}
