use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_state::BrowserState;
use ardia_telemetry::{Consent, still_valid};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;
use crate::premain::Premain;
pub use crate::premain::process_start_ms;

mod crashes;
pub(crate) mod engine;
mod launch;
mod memory;
pub(crate) mod platform;
mod process_cpu;
mod process_work;

pub use crashes::{crash_context, crash_owner, plist_string, report_native_crashes};
pub(crate) use engine::note_engine_counts;
pub use engine::{gone_reason, hang_bucket, page_process_gone_props};
pub use launch::{
    LaunchInput, PrewarmRecord, ago, cold_nth_bucket, launch_mark_ms, launch_properties,
    version_age_bucket,
};
pub use memory::{Task, memory_fields, sample_memory, tasks_of};
pub use platform::{load_average, resource_usage, running_image_uuid};
pub use process_cpu::process_cpu_fields;
pub use process_work::{
    MIN_WORK_WINDOW_MS, ProcessWork, WorkSample, WorkShare, work_fields, work_share,
};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
const FIRST_MEMORY_SAMPLE: Duration = Duration::from_secs(10 * 60);
const LAUNCH_SETTLE: Duration = Duration::from_secs(3);
const LAUNCH_LIMIT: Duration =
    Duration::from_millis(crate::launch_journey::LAUNCH_GIVE_UP_MS as u64);
static PENDING_LAUNCH: Mutex<Option<Consent>> = Mutex::new(None);
static STARTED_AT: AtomicI64 = AtomicI64::new(0);
static COORDINATOR: Mutex<Option<Weak<AppCoordinator>>> = Mutex::new(None);
static MARKS: Mutex<LaunchMarks> = Mutex::new(LaunchMarks::new());
static LAUNCH_SENT: AtomicBool = AtomicBool::new(false);
static PAGE_GONE: Mutex<PageGone> = Mutex::new(PageGone {
    shared: 0,
    local: 0,
    gone_this_session: 0,
});
static HANGS: Mutex<Hangs> = Mutex::new(Hangs {
    open: None,
    taken: ardia_telemetry::PeriodTally::new(BTreeMap::new()),
});
static MAIN_WORK: Mutex<Option<WorkSample>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub page_ins: Option<i64>,
    pub block_reads: Option<i64>,
    pub cpu_ms: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mark {
    at: i64,
    usage: Option<Usage>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct LaunchMarks {
    premain: Option<Premain>,
    main: Option<Mark>,
    engine: Option<Mark>,
    first_window: Option<i64>,
}

impl LaunchMarks {
    const fn new() -> Self {
        LaunchMarks {
            premain: None,
            main: None,
            engine: None,
            first_window: None,
        }
    }
}

struct PageGone {
    shared: u32,
    local: u32,
    gone_this_session: u32,
}

struct Hangs {
    open: Option<HashMap<String, (i64, String)>>,
    taken: ardia_telemetry::PeriodTally<BTreeMap<&'static str, u64>>,
}

pub fn now_ms() -> i64 {
    ardia_telemetry::ids::now_ms()
}

pub fn mark_main_entry() {
    let mut marks = MARKS.lock();
    if marks.main.is_some() {
        return;
    }
    let usage = resource_usage();
    marks.premain = crate::premain::sample(usage.map(|u| u.cpu_ms));
    marks.main = Some(Mark {
        at: now_ms(),
        usage,
    });
}

pub fn mark_engine_started() {
    MARKS.lock().engine.get_or_insert(Mark {
        at: now_ms(),
        usage: resource_usage(),
    });
}

static FIRST_WINDOW_SHOWN: (Mutex<bool>, parking_lot::Condvar) =
    (Mutex::new(false), parking_lot::Condvar::new());

const HARDWARE_PROBE_WAIT: Duration = Duration::from_secs(20);

pub fn hardware_props_after_first_window() -> Map<String, Value> {
    let (shown, opened) = &FIRST_WINDOW_SHOWN;
    let mut shown = shown.lock();
    if !*shown {
        let _ = opened.wait_while_for(&mut shown, |shown| !*shown, HARDWARE_PROBE_WAIT);
    }
    drop(shown);
    hardware_props()
}

pub fn mark_first_window() {
    let first = {
        let mut marks = MARKS.lock();
        let first = marks.first_window.is_none();
        marks.first_window.get_or_insert(now_ms());
        first
    };
    if first {
        let (shown, opened) = &FIRST_WINDOW_SHOWN;
        *shown.lock() = true;
        opened.notify_all();
    }
    if first && let Some(state) = coordinator().map(|c| c.store().snapshot()) {
        crate::launch_journey::note_launch_keys(&state);
    }
    if first && let Some(client) = ardia_telemetry::client() {
        let consent = crate::counted::token();
        let hidden = coordinator().is_some_and(|c| c.config().background);
        let started = std::time::Instant::now();
        let fallback = AtomicBool::new(false);
        client.rescheduling(LAUNCH_SETTLE, move || {
            let last = fallback.swap(true, Ordering::Relaxed);
            if !last && !hidden {
                *PENDING_LAUNCH.lock() = consent.clone();
            }
            launch_step(hidden, last, started.elapsed(), |force| {
                try_send_launch(consent.as_ref(), force)
            })
        });
    }
}

pub fn chip_name(chip: &str) -> String {
    let head = chip.split(" @ ").next().unwrap_or("");
    head.replace("(R)", "")
        .replace("(TM)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

static SUGGESTS: Mutex<ardia_telemetry::PeriodTally<[u64; 4]>> =
    Mutex::new(ardia_telemetry::PeriodTally::new([0; 4]));
const SUGGEST_FIELDS: [&str; 4] = [
    "search_suggest_ok",
    "search_suggest_blocked",
    "search_suggest_failed",
    "search_suggest_throttled",
];

pub fn suggest_outcome(status: u64, blocked: bool) -> usize {
    if status == 200 {
        0
    } else if blocked {
        1
    } else {
        2
    }
}

pub fn note_search_suggest(outcome: usize, consent: Option<&Consent>) {
    SUGGESTS.lock().count(consent, |tally| {
        if let Some(slot) = tally.get_mut(outcome) {
            *slot += 1;
        }
    });
}

pub fn take_search_suggests(consent: Option<&Consent>) -> Map<String, Value> {
    let taken = SUGGESTS.lock().take(consent).unwrap_or_default();
    SUGGEST_FIELDS
        .iter()
        .zip(taken)
        .map(|(field, n)| ((*field).to_owned(), json!(n)))
        .collect()
}

const TAB_FLOORS: [usize; 8] = [0, 10, 25, 50, 100, 250, 500, 1000];

pub fn tabs_floor(tabs: usize) -> usize {
    TAB_FLOORS
        .iter()
        .rev()
        .find(|step| tabs >= **step)
        .copied()
        .unwrap_or(0)
}

pub fn thermal_label(state: isize) -> Option<&'static str> {
    ["nominal", "fair", "serious", "critical"]
        .get(usize::try_from(state).ok()?)
        .copied()
}

pub const FREEZE_CONTEXT_LOCK_WAIT: Duration = Duration::from_millis(50);

fn coordinator_context(coordinator: &AppCoordinator, fields: &mut Map<String, Value>) {
    if let Some(state) = coordinator
        .store()
        .try_snapshot_for(FREEZE_CONTEXT_LOCK_WAIT)
    {
        fields.insert("tabs_floor".into(), json!(tabs_floor(state.tabs.len())));
        fields.insert("windows".into(), json!(state.windows.len()));
        fields.insert(
            "layout".into(),
            json!(
                if state.settings.tab_layout == ardia_state::model::TabLayout::Top {
                    "top"
                } else {
                    "sidebar"
                }
            ),
        );
    }
    if let Some(sync_on) = coordinator
        .bridge
        .try_lock_for(FREEZE_CONTEXT_LOCK_WAIT)
        .map(|bridge| bridge.sync_status.enabled)
    {
        fields.insert("sync_on".into(), json!(sync_on));
    }
}

pub fn freeze_context(fields: &mut Map<String, Value>) {
    if let Some(coordinator) = coordinator() {
        coordinator_context(&coordinator, fields);
    }
    fields.insert("memory_pressure".into(), json!(memory_pressure()));
    fields.insert("thermal".into(), json!(platform::thermal_state()));
    fields.insert(
        "on_battery".into(),
        json!(crate::system_state::read().on_battery),
    );
    let thread = fields
        .get("freeze_thread")
        .and_then(Value::as_str)
        .unwrap_or("main")
        .to_owned();
    fields
        .entry("signature")
        .or_insert_with(|| json!(format!("none_{thread}")));
}

pub fn note_sync_status(was: (bool, bool), now: (bool, bool)) {
    let ((was_loaded, was_on), (loaded, on)) = (was, now);
    if !(was_loaded && loaded) || was_on == on {
        return;
    }
    let mut props = Map::from_iter([("on".to_owned(), json!(on))]);
    if on {
        props.insert("sync_core".into(), json!("rust"));
    }
    ardia_telemetry::capture("sync_toggled", props);
}

pub fn memory_pressure() -> Option<&'static str> {
    pressure_label(platform::pressure_level()?)
}

pub fn pressure_label(level: i64) -> Option<&'static str> {
    match level {
        1 => Some("normal"),
        2 => Some("warning"),
        4 => Some("critical"),
        _ => None,
    }
}

pub fn hardware_props() -> Map<String, Value> {
    let mut props = Map::new();
    props.insert(
        "chip".into(),
        json!(
            platform::chip()
                .map(|c| chip_name(&c))
                .filter(|c| !c.is_empty())
        ),
    );
    if let Some(platform::Graphics {
        gpu,
        displays,
        scale,
    }) = platform::graphics()
    {
        props.insert("gpu".into(), json!(gpu.map(|g| chip_name(&g))));
        props.insert("displays".into(), json!(displays));
        props.insert("max_scale".into(), json!((scale * 100.0).round() / 100.0));
    }
    props
}

pub fn bucket(n: i64, edges: &[(i64, &'static str)], last: &'static str) -> &'static str {
    edges
        .iter()
        .find(|(max, _)| n <= *max)
        .map_or(last, |(_, label)| label)
}

fn coordinator() -> Option<Arc<AppCoordinator>> {
    COORDINATOR.lock().as_ref().and_then(Weak::upgrade)
}

fn launch_step(
    hidden: bool,
    fallback: bool,
    elapsed: Duration,
    send: impl FnOnce(bool) -> bool,
) -> Option<Duration> {
    let force = hidden || fallback || elapsed >= LAUNCH_LIMIT;
    let sent = send(force);
    (!sent && !force).then(|| LAUNCH_LIMIT - elapsed)
}

pub(crate) fn launch_mark_arrived() {
    let Some(consent) = PENDING_LAUNCH.lock().clone() else {
        return;
    };
    if let Some(client) = ardia_telemetry::client() {
        client.every(Duration::ZERO, None, move || {
            try_send_launch(Some(&consent), false);
        });
    }
}

fn try_send_launch(consent: Option<&Consent>, force: bool) -> bool {
    if LAUNCH_SENT.load(Ordering::Relaxed) {
        return true;
    }
    if !still_valid(consent) {
        LAUNCH_SENT.store(true, Ordering::Relaxed);
        PENDING_LAUNCH.lock().take();
        crate::launch_journey::end();
        return true;
    }
    let Some(client) = ardia_telemetry::client() else {
        return true;
    };
    let marks = *MARKS.lock();
    let info = client.info();
    let Some(t0) = process_start_ms().or(info.process_start) else {
        return false;
    };
    let journey = crate::launch_journey::snapshot();
    let content = ardia_ui::launch_frames::content_at();
    let usable = ardia_ui::launch_frames::usable_at();
    if !force
        && !crate::launch_journey::settled(
            &journey,
            t0,
            marks.first_window,
            content,
            usable,
            now_ms(),
        )
    {
        return false;
    }
    if LAUNCH_SENT.swap(true, Ordering::Relaxed) {
        return true;
    }
    PENDING_LAUNCH.lock().take();
    crate::launch_journey::end();
    let Some(session) = client.session_start() else {
        return true;
    };
    let coordinator = coordinator();
    let state = coordinator.as_ref().map(|c| c.store().snapshot());
    let (history, oldest_visit) = state
        .as_deref()
        .map(launch::history_shape)
        .unwrap_or_default();
    let input = LaunchInput {
        t0,
        premain: marks.premain,
        main: marks.main.map(|m| (m.at, m.usage)),
        engine: marks.engine.map(|m| (m.at, m.usage)),
        first_window: marks.first_window,
        tabs: state.as_ref().map_or(0, |s| s.tabs.len()),
        windows: state.as_ref().map_or(0, |s| s.windows.len()),
        history,
        oldest_visit,
        boot_time: info.boot_time,
        session,
        load_1m: load_average(),
        launched_hidden: coordinator.as_ref().is_some_and(|c| c.config().background),
        update_prewarm: platform::update_prewarm(),
    };
    let mut props = launch_properties(&input);
    props.extend(crate::launch_journey::launch_mark_properties(
        &journey,
        t0,
        content,
        usable,
        |at| launch_mark_ms(t0, at),
    ));
    ardia_telemetry::capture_for("perf_launch", props, consent);
    true
}

const TOOLBAR_BOUNCE: Duration = Duration::from_millis(1000);

static TOOLBAR_SHOWN: Mutex<Option<HashMap<String, std::time::Instant>>> = Mutex::new(None);

pub fn note_toolbar_shown(tab: &str) {
    let now = std::time::Instant::now();
    let mut shown = TOOLBAR_SHOWN.lock();
    let shown = shown.get_or_insert_with(HashMap::new);
    shown.retain(|_, at| now.saturating_duration_since(*at) < TOOLBAR_BOUNCE);
    shown.insert(tab.to_owned(), now);
}

pub fn toolbar_hide_bounced(
    shown: &mut HashMap<String, std::time::Instant>,
    tab: &str,
    now: std::time::Instant,
) -> bool {
    shown.retain(|_, at| now.saturating_duration_since(*at) < TOOLBAR_BOUNCE);
    shown.remove(tab).is_some()
}

pub fn note_toolbar_hidden(tab: &str) {
    let bounced = {
        let mut shown = TOOLBAR_SHOWN.lock();
        toolbar_hide_bounced(
            shown.get_or_insert_with(HashMap::new),
            tab,
            std::time::Instant::now(),
        )
    };
    ardia_telemetry::counts::count("toolbar_scroll_hides");
    if bounced {
        ardia_telemetry::counts::count("toolbar_scroll_hide_bounces");
    }
}

pub use ardia_sync::telemetry_events::{note_top_apps_sharing_synced, top_apps_counts};
pub fn top_apps_at_launch(
    state: &BrowserState,
    saved: &str,
    updated_from: Option<&str>,
) -> Map<String, Value> {
    let settled = state.persisted.top_apps_merged.as_str();
    let mut props = top_apps_counts(state);
    props.insert("merge_recorded".into(), json!(!saved.is_empty()));
    props.insert(
        "merge_recorded_this_launch".into(),
        json!(!settled.is_empty() && saved != settled),
    );
    props.insert(
        "merge_marker_cleared".into(),
        json!(!saved.is_empty() && settled.is_empty()),
    );
    props.insert("from_version".into(), json!(updated_from));
    props
}

fn send_top_apps_at_launch(coordinator: &AppCoordinator) {
    let Some(client) = ardia_telemetry::client() else {
        return;
    };
    let Some(session) = client.session_start() else {
        return;
    };
    let state = coordinator.store().snapshot();
    let saved = state.persisted.top_apps_merged.clone();
    let props = Mutex::new(Some(top_apps_at_launch(
        &state,
        &saved,
        session.updated_from.as_deref(),
    )));
    let consent = crate::counted::token();
    client.every(Duration::ZERO, None, move || {
        if let Some(props) = props.lock().take() {
            ardia_telemetry::capture_for("top_apps_sharing", props, consent.as_ref());
        }
    });
}

pub fn session_ending() {
    if MARKS.lock().first_window.is_some() {
        try_send_launch(crate::counted::token().as_ref(), false);
    }
}

pub fn start(coordinator: &Arc<AppCoordinator>, unclean: bool) {
    STARTED_AT.store(now_ms(), Ordering::Relaxed);
    *COORDINATOR.lock() = Some(Arc::downgrade(coordinator));
    crate::webui_pages::start(
        coordinator.store(),
        process_start_ms().unwrap_or_else(|| STARTED_AT.load(Ordering::Relaxed)),
    );
    send_top_apps_at_launch(coordinator);
    ardia_telemetry::consent::on_period_change(|| {
        let mut hangs = HANGS.lock();
        hangs.open = None;
        hangs.taken.clear();
        *MAIN_WORK.lock() = None;
        let mut gone = PAGE_GONE.lock();
        gone.gone_this_session = 0;
        ardia_ui::content::stop_breathing::drop_stop_breathing();
    });
    let Some(client) = ardia_telemetry::client() else {
        return;
    };
    let first_crash_read = Duration::from_millis(if unclean { 1_000 } else { 5_000 });
    client.every(first_crash_read, None, report_native_crashes);
    client.every(
        ardia_telemetry::HOUR,
        Some(ardia_telemetry::HOUR),
        report_native_crashes,
    );
    client.every(
        FIRST_MEMORY_SAMPLE,
        Some(ardia_telemetry::HOUR),
        sample_memory,
    );
}

#[cfg(test)]
mod tests;
