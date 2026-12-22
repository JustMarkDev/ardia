use std::collections::HashMap;
use std::sync::atomic::Ordering;

use ardia_engine::EngineEvent;
use ardia_state::BrowserState;
use ardia_telemetry::{Consent, still_valid};
use serde_json::{Map, Value, json};

use super::{HANGS, MINUTE_MS, PAGE_GONE, STARTED_AT, memory_pressure, now_ms, process_start_ms};
use crate::coordinator::AppCoordinator;

const MAX_PAGE_PROCESS_EVENTS: u32 = 30;
pub(crate) const GONE_REASONS: [&str; 7] = [
    "abnormal",
    "killed",
    "crashed",
    "oom",
    "launchFailed",
    "integrity",
    "unknown",
];
const HANG_BUCKETS: [(i64, &str); 4] = [
    (5_000, "renderer_unresponsive_under_5s"),
    (30_000, "renderer_unresponsive_5_30s"),
    (120_000, "renderer_unresponsive_30s_2m"),
    (i64::MAX, "renderer_unresponsive_over_2m"),
];

pub fn gone_reason(status: &str) -> &'static str {
    GONE_REASONS
        .iter()
        .find(|reason| **reason == status)
        .copied()
        .unwrap_or("unknown")
}

pub fn page_process_gone_props(
    status: &str,
    code: i32,
    visible: bool,
    state: &BrowserState,
    session_min: i64,
    gone_this_session: u32,
    pressure: Option<&'static str>,
) -> Map<String, Value> {
    Map::from_iter([
        ("process".to_owned(), json!("renderer")),
        ("reason".to_owned(), json!(gone_reason(status))),
        ("exit_code".to_owned(), json!(code)),
        ("visible".to_owned(), json!(visible)),
        ("tabs".to_owned(), json!(state.tabs.len())),
        ("windows".to_owned(), json!(state.windows.len())),
        ("profiles".to_owned(), json!(state.profiles.len())),
        ("session_min".to_owned(), json!(session_min)),
        ("gone_this_session".to_owned(), json!(gone_this_session)),
        ("memory_pressure".to_owned(), json!(pressure)),
    ])
}

fn session_minutes() -> i64 {
    let start = process_start_ms().unwrap_or_else(|| STARTED_AT.load(Ordering::Relaxed));
    ((now_ms() - start).max(0) as f64 / MINUTE_MS as f64).round() as i64
}

fn tab_visible(state: &BrowserState, tab: &str) -> bool {
    state.windows.values().any(|window| {
        window
            .active_tab()
            .is_some_and(|active| active.as_str() == tab)
    })
}

impl AppCoordinator {
    fn note_launch_page_message(
        &self,
        tab: ardia_engine::EngineTabId,
        message: &ardia_engine::PageMessage,
    ) {
        match message.kind.as_str() {
            "hello" if ardia_telemetry::is_sharing() => {
                if let Some(engine) = self.engine()
                    && let Err(problem) = engine.call_page(
                        tab,
                        crate::launch_journey::FIELD_TIMING_CALL,
                        crate::launch_journey::FIELD_TIMING_ON,
                    )
                {
                    log::debug!("field timing didn't reach {tab}: {problem}");
                }
            }
            crate::launch_journey::PERF_MESSAGE => {
                let Some(id) = self.state_tab(tab) else {
                    return;
                };
                if let Some(fcp) = crate::launch_journey::fcp_of(&message.json) {
                    crate::launch_journey::note_fcp(id.as_str(), fcp);
                    ardia_telemetry::journeys::mark(
                        id.as_str(),
                        ardia_telemetry::journeys::FCP,
                        fcp,
                    );
                }
                if let Some(shown) = crate::launch_journey::shown_of(&message.json) {
                    ardia_telemetry::journeys::mark(
                        id.as_str(),
                        ardia_telemetry::journeys::SHOWN,
                        shown,
                    );
                }
            }
            _ => {}
        }
    }

    pub(crate) fn note_telemetry_event(&self, event: &EngineEvent) {
        match event {
            EngineEvent::RendererGone { tab, status, code } => {
                super::note_still_running();
                if self.is_shutting_down() || self.engine_is_quitting() {
                    return;
                }
                let consent = crate::counted::token();
                let sharing = still_valid(consent.as_ref());
                let gone = {
                    let mut gone = PAGE_GONE.lock();
                    if sharing {
                        gone.gone_this_session += 1;
                    }
                    let cap = if sharing {
                        &mut gone.shared
                    } else {
                        &mut gone.local
                    };
                    if *cap >= MAX_PAGE_PROCESS_EVENTS {
                        return;
                    }
                    *cap += 1;
                    gone.gone_this_session
                };
                let key = tab.to_string();
                close_hang(&key, true, consent.as_ref());
                let state = self.store().snapshot();
                let visible = self
                    .state_tab(*tab)
                    .is_some_and(|id| tab_visible(&state, id.as_str()));
                let mut props = page_process_gone_props(
                    status,
                    *code,
                    visible,
                    &state,
                    session_minutes(),
                    gone,
                    memory_pressure(),
                );
                let id = self.state_tab(*tab);
                props.extend(self.bridge.lock().translate.crash_context(id.as_ref()));
                ardia_telemetry::capture_for("page_process_gone", props, consent.as_ref());
            }
            EngineEvent::Unresponsive { tab } => {
                let consent = crate::counted::token();
                if still_valid(consent.as_ref())
                    && let Some(epoch) = consent.as_ref().map(|c| c.epoch().to_owned())
                {
                    HANGS
                        .lock()
                        .open
                        .get_or_insert_with(HashMap::new)
                        .entry(tab.to_string())
                        .or_insert((now_ms(), epoch));
                }
            }
            EngineEvent::Responsive { tab } => {
                close_hang(&tab.to_string(), false, crate::counted::token().as_ref())
            }
            EngineEvent::TabWillClose { tab } => {
                if let Some(open) = HANGS.lock().open.as_mut() {
                    open.remove(&tab.to_string());
                }
            }
            EngineEvent::LoadingChanged { tab, loading: true } => {
                if let Some(id) = self.state_tab(*tab) {
                    let at = now_ms();
                    crate::launch_journey::note_request(id.as_str(), at);
                    ardia_telemetry::journeys::mark(
                        id.as_str(),
                        ardia_telemetry::journeys::REQUEST,
                        at,
                    );
                }
            }
            EngineEvent::DocumentCommitted { tab } => {
                if let Some(id) = self.state_tab(*tab) {
                    let at = now_ms();
                    crate::launch_journey::note_commit(id.as_str(), at);
                    ardia_telemetry::journeys::mark(
                        id.as_str(),
                        ardia_telemetry::journeys::COMMIT,
                        at,
                    );
                }
            }
            EngineEvent::PageMessage { tab, message } if message.main_frame => {
                self.note_launch_page_message(*tab, message);
            }
            _ => {}
        }
    }
}

pub fn hang_bucket(ms: i64) -> &'static str {
    HANG_BUCKETS
        .iter()
        .find(|(limit, _)| ms < *limit)
        .map_or("renderer_unresponsive_over_2m", |(_, field)| field)
}

const ENGINE_COUNTS: [(&str, &str); 4] = [
    ("keptFramesHeld", "kept_frames_held"),
    ("keptFramesReleasedAtLimit", "kept_frames_released_at_limit"),
    (
        "keptFramesReleasedUnderPressure",
        "kept_frames_released_under_pressure",
    ),
    ("memorySaverKeptPageRearms", "memory_saver_kept_tab_rearms"),
];

const MOST_PER_ENGINE_COUNT: u64 = 10_000;

pub(crate) fn note_engine_counts(payload: &Value) {
    let Some(counts) = payload.get("counts").and_then(Value::as_object) else {
        return;
    };
    let Some(at) = payload
        .get("at")
        .and_then(Value::as_f64)
        .filter(|at| at.is_finite())
    else {
        return;
    };
    let Some(consent) = ardia_telemetry::consent::consent_for_engine_count(at) else {
        return;
    };
    if ardia_telemetry::counts::consent_in_scope().as_ref() != Some(&consent) {
        return;
    }
    for (key, field) in ENGINE_COUNTS {
        if let Some(by) = counts.get(key).and_then(Value::as_u64) {
            ardia_telemetry::counts::add_for(Some(&consent), field, by.min(MOST_PER_ENGINE_COUNT));
        }
    }
}

pub(super) fn close_hang(tab: &str, exited: bool, consent: Option<&Consent>) {
    let mut hangs = HANGS.lock();
    let Some((at, epoch)) = hangs.open.as_mut().and_then(|open| open.remove(tab)) else {
        return;
    };
    if consent.map(Consent::epoch) != Some(epoch.as_str()) || !still_valid(consent) {
        return;
    }
    hangs.taken.count(consent, |taken| {
        *taken.entry("renderer_unresponsive").or_default() += 1;
        if exited {
            *taken.entry("renderer_unresponsive_exited").or_default() += 1;
        }
        *taken.entry(hang_bucket(now_ms() - at)).or_default() += 1;
    });
}
