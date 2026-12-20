mod budget;
mod engine_codes;
mod facts;
mod memory_pressure;
pub mod pressure_budget;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ardia_engine::{BrowserEngine, EngineTabId};
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::{Millis, PageKind};
use ardia_state::settings::{BatterySaverWhen, MemorySaverMode, NewTabOpens, OnLaunch, Settings};
use ardia_state::store::{Interest, Subscription};
use ardia_state::tabs::Tab;
use ardia_state::windows::{BrowserWindow, Toast, ToastKind, WindowKind};
use ardia_state::{BrowserState, TabId, Topics, WindowId};
use ardia_telemetry::Consent;
use parking_lot::{Condvar, Mutex};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::system_state::{MemoryPressure, SystemState};

use budget::{TabMemory, tabs_to_sleep_within};
pub use engine_codes::{
    engine_veto, kept_awake_reason, only_automatic_protections, slept_past_soft_keeps, veto_field,
};
use memory_pressure::{
    FOOTPRINT_SAMPLE_EVERY, FootprintWatch, MemoryTrimState, with_footprint_pressure,
};
pub use memory_pressure::{
    effective_memory_pressure, footprint_memory_pressure, memory_saver_request, pressure_field,
    sleep_floor,
};

pub const LAUNCH_SETTLES_AFTER: Duration = Duration::from_millis(1500);
pub const NEW_TAB_PREWARM_DELAY: Duration = Duration::from_millis(120);
pub const RECENT_TABS_AFTER: Duration = Duration::from_secs(3);
pub const RECENT_TABS_STEP: Duration = Duration::from_secs(2);
pub const LIFECYCLE_TICK: Duration = Duration::from_secs(5);
pub const LIFECYCLE_MIN_GAP: Duration = Duration::from_millis(500);
const RECENT_TABS_WITHIN_MS: Millis = 24 * 60 * MINUTE_MS;
const MINUTE_MS: Millis = 60_000;
const RECENTLY_SEEN_MS: Millis = 10 * MINUTE_MS;
const RECENTLY_AUDIBLE_MS: Millis = MINUTE_MS;
const FREQUENT_SWITCHES: u32 = 15;
const FREQUENT_STALE_MS: Millis = 2 * 60 * MINUTE_MS;
const SLEEPS_PER_TICK: usize = 4;
const BACKLOG_SWEEP_MS: Millis = 1_000;
const SWEEP_EVERY_MS: Millis = MINUTE_MS;
const PRESSURE_ARMS_AFTER: Duration = Duration::from_secs(10);
const ASK_AGAIN_MS: Millis = 10 * MINUTE_MS;
const KEPT_RECENTLY_MS: Millis = 60 * MINUTE_MS;
const GIB: f64 = (1u64 << 30) as f64;
const REOPENED_SOON_MS: Millis = 30 * MINUTE_MS;
const REOPENED_SOON_KEEP_MS: Millis = 2 * 60 * MINUTE_MS;
pub const MENU_SLEEP_SETTLES_MS: Millis = 10_000;
pub const UNUSED_SWEEP_MS: Millis = 5 * MINUTE_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewTabPrewarm {
    Open,
    Wait(Duration),
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepRules {
    pub tabs: usize,
    pub hidden_ms: Millis,
    pub pressure: MemoryPressure,
    pub per_tick: usize,
    pub every_ms: Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SleepVeto {
    NotSleepable,
    Shown,
    CliSession,
    Call,
    LiveConnection,
    PictureInPicture,
    Audible,
    RecentlyAudible,
    FrequentlyUsed,
    ReopenedSoon,
    RecentlySeen,
    KeptRecently,
    Loading,
    TypedInput,
    PostedDocument,
    BeforeUnload,
    Download,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabSleepFacts {
    pub id: TabId,
    pub sleepable: bool,
    pub shown: bool,
    pub cli_session: bool,
    pub last_seen_at: Millis,
    pub switches: u32,
    pub audible: bool,
    pub last_audible_at: Millis,
    pub call: bool,
    pub picture_in_picture: bool,
    pub loading: bool,
    pub ask_again_at: Millis,
    pub reopened_soon: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SleepPlan {
    pub sleep: Vec<TabId>,
    pub vetoed: Vec<(TabId, SleepVeto)>,
}

pub fn sleep_rules(settings: &Settings, system: Option<&SystemState>) -> Option<SleepRules> {
    let system = system.filter(|_| settings.memory_saver)?;
    let (floor, ceiling, per_gib, hidden_ms) = match settings.memory_saver_mode {
        MemorySaverMode::Moderate => (
            sleep_floor(MemorySaverMode::Moderate),
            24,
            1.0,
            60 * MINUTE_MS,
        ),
        MemorySaverMode::Balanced => (
            sleep_floor(MemorySaverMode::Balanced),
            14,
            0.5,
            20 * MINUTE_MS,
        ),
        MemorySaverMode::Maximum => (
            sleep_floor(MemorySaverMode::Maximum),
            8,
            0.25,
            10 * MINUTE_MS,
        ),
    };
    let pressured = |pressure_hidden_ms: Millis, every_ms: Millis| SleepRules {
        tabs: floor,
        hidden_ms: hidden_ms.min(pressure_hidden_ms),
        pressure: system.memory_pressure,
        per_tick: SLEEPS_PER_TICK,
        every_ms,
    };
    Some(match system.memory_pressure {
        MemoryPressure::Warning => pressured(5 * MINUTE_MS, 15_000),
        MemoryPressure::Critical => pressured(2 * MINUTE_MS, 10_000),
        MemoryPressure::Normal => SleepRules {
            tabs: floor
                .max((system.physical_memory as f64 / GIB * per_gib).round() as usize)
                .min(ceiling),
            hidden_ms,
            pressure: MemoryPressure::Normal,
            per_tick: SLEEPS_PER_TICK,
            every_ms: SWEEP_EVERY_MS,
        },
    })
}

fn seen_window_ms(rules: &SleepRules) -> Millis {
    if rules.pressure == MemoryPressure::Normal {
        rules.hidden_ms.max(RECENTLY_SEEN_MS)
    } else {
        rules.hidden_ms
    }
}

pub fn sleep_veto(tab: &TabSleepFacts, now: Millis, rules: &SleepRules) -> Option<SleepVeto> {
    if !tab.sleepable {
        return Some(SleepVeto::NotSleepable);
    }
    if tab.shown {
        return Some(SleepVeto::Shown);
    }
    if tab.cli_session {
        return Some(SleepVeto::CliSession);
    }
    if tab.call {
        return Some(SleepVeto::Call);
    }
    if tab.picture_in_picture {
        return Some(SleepVeto::PictureInPicture);
    }
    if tab.audible {
        return Some(SleepVeto::Audible);
    }
    if now - tab.last_audible_at < RECENTLY_AUDIBLE_MS {
        return Some(SleepVeto::RecentlyAudible);
    }
    let frequent_window = (rules.hidden_ms.saturating_mul(4)).max(FREQUENT_STALE_MS);
    if tab.switches >= FREQUENT_SWITCHES
        && rules.pressure == MemoryPressure::Normal
        && now - tab.last_seen_at < frequent_window
    {
        return Some(SleepVeto::FrequentlyUsed);
    }
    if tab.reopened_soon && rules.pressure == MemoryPressure::Normal {
        return Some(SleepVeto::ReopenedSoon);
    }
    if now - tab.last_seen_at < seen_window_ms(rules) {
        return Some(SleepVeto::RecentlySeen);
    }
    if tab.ask_again_at > now {
        return Some(SleepVeto::KeptRecently);
    }
    if tab.loading {
        return Some(SleepVeto::Loading);
    }
    None
}

pub fn tabs_to_sleep(awake: &[TabSleepFacts], now: Millis, rules: &SleepRules) -> SleepPlan {
    let mut plan = SleepPlan::default();
    if awake.len() <= rules.tabs {
        return plan;
    }
    let recency = |t: &TabSleepFacts| if t.shown { now } else { t.last_seen_at };
    let mut ordered: Vec<&TabSleepFacts> = awake.iter().collect();
    ordered.sort_by_key(|t| std::cmp::Reverse(recency(t)));
    for tab in ordered.into_iter().skip(rules.tabs).rev() {
        match sleep_veto(tab, now, rules) {
            Some(veto) => plan.vetoed.push((tab.id.clone(), veto)),
            None => plan.sleep.push(tab.id.clone()),
        }
    }
    plan
}

pub fn unused_after_ms(settings: &Settings) -> Option<Millis> {
    let hours = settings
        .sleep_unused_tabs_after
        .hours()
        .filter(|_| settings.memory_saver)?;
    Some(hours as Millis * 60 * MINUTE_MS)
}

pub fn unused_tabs_to_sleep(awake: &[TabSleepFacts], now: Millis, after_ms: Millis) -> SleepPlan {
    let rules = SleepRules {
        tabs: 0,
        hidden_ms: after_ms,
        pressure: MemoryPressure::Normal,
        per_tick: SLEEPS_PER_TICK,
        every_ms: UNUSED_SWEEP_MS,
    };
    let mut ordered: Vec<&TabSleepFacts> = awake.iter().collect();
    ordered.sort_by_key(|t| {
        let eligible_at = t.last_seen_at.saturating_add(seen_window_ms(&rules));
        (eligible_at.max(t.ask_again_at), t.last_seen_at)
    });
    let mut plan = SleepPlan::default();
    for tab in ordered {
        let plain = TabSleepFacts {
            switches: 0,
            reopened_soon: false,
            ..tab.clone()
        };
        match sleep_veto(&plain, now, &rules) {
            Some(SleepVeto::RecentlySeen) => {}
            Some(veto) => plan.vetoed.push((tab.id.clone(), veto)),
            None => plan.sleep.push(tab.id.clone()),
        }
    }
    plan
}

static MENU_SLEEP_KEPT_REASON: parking_lot::Mutex<Option<(Option<Consent>, &'static str)>> =
    parking_lot::Mutex::new(None);
static MENU_SLEEP_KEPT_REASON_SENT: std::sync::Once = std::sync::Once::new();

pub fn note_menu_sleep_kept_reason(consent: Option<&Consent>, reason: &'static str) {
    if !ardia_telemetry::still_valid(consent) {
        return;
    }
    MENU_SLEEP_KEPT_REASON_SENT.call_once(|| {
        ardia_telemetry::counts::register_source(|consent| {
            let mut kept = MENU_SLEEP_KEPT_REASON.lock();
            match kept.take() {
                Some((noted, reason)) if noted.as_ref() == consent => {
                    serde_json::Map::from_iter([(
                        "menu_sleep_kept_reason".to_owned(),
                        json!(reason),
                    )])
                }
                other => {
                    *kept = other;
                    serde_json::Map::new()
                }
            }
        });
    });
    *MENU_SLEEP_KEPT_REASON.lock() = Some((consent.cloned(), reason));
}

pub fn battery_saver_wanted(
    when: BatterySaverWhen,
    system: Option<&SystemState>,
    low_battery_held: bool,
) -> (bool, bool) {
    let Some(system) = system.filter(|_| when != BatterySaverWhen::Never) else {
        return (false, false);
    };
    let low = when == BatterySaverWhen::LowBattery
        && system.on_battery
        && (low_battery_held || system.low_battery());
    let on =
        system.low_power_mode || (system.on_battery && when == BatterySaverWhen::Unplugged) || low;
    (on, low)
}

fn battery_saver_reply_counter<E>(on: bool, reply: &Result<Value, E>) -> Option<&'static str> {
    match reply {
        Ok(answer) if answer.get("active").and_then(Value::as_bool) == Some(on) => {
            on.then_some("battery_saver_on")
        }
        Ok(_) | Err(_) => Some("battery_saver_switch_failed"),
    }
}

pub fn recent_reload_count(system: &SystemState) -> usize {
    let busy = system.on_battery
        || system.low_power_mode
        || system.memory_pressure != MemoryPressure::Normal;
    let gib = system.physical_memory as f64 / GIB;
    match () {
        _ if busy => 0,
        _ if gib >= 32.0 => 4,
        _ if gib >= 16.0 => 3,
        _ if gib >= 8.0 => 1,
        _ => 0,
    }
}

pub fn restored_lazily(tab: &Tab) -> bool {
    !tab.url.is_empty() && tab.page.kind == PageKind::Idle
}

pub fn new_tab_prewarms(state: &BrowserState, kind: WindowKind, tab: &TabId) -> bool {
    kind != WindowKind::LittleArdia
        && state.split_of(tab.as_str()).is_none()
        && state.settings.new_tab_opens() != NewTabOpens::CommandBar
}

pub fn is_blank_new_tab(tab: &Tab) -> bool {
    tab.url.is_empty() && tab.live.navigation.is_none() && tab.page.pending_restore().is_none()
}

pub fn keeps_hidden_page(tab: &Tab) -> bool {
    tab.page.has_page()
        && !tab.url.is_empty()
        && !tab.live.peek
        && !ardia_ui::pages::is_internal(&tab.url)
}

pub fn shown_everywhere(state: &BrowserState) -> HashSet<TabId> {
    state
        .windows
        .values()
        .filter(|window| window.kind.has_tabs())
        .flat_map(|window| crate::reconcile::shown_tabs(state, window))
        .collect()
}

pub fn mounted_in<'a>(
    state: &'a BrowserState,
    window: &'a WindowId,
    tabs: &'a [TabId],
) -> impl Iterator<Item = &'a TabId> + 'a {
    tabs.iter()
        .filter(move |tab| {
            state
                .tab(tab.as_str())
                .is_some_and(|listed| listed.window_id == *window)
        })
        .take(ardia_ui::window::viewports::MAX_VIEWPORTS_PER_WINDOW)
}

pub fn shown_or_mounted(
    state: &BrowserState,
    mounted: &HashMap<WindowId, Vec<TabId>>,
) -> HashSet<TabId> {
    let mut shown = shown_everywhere(state);
    for (window, tabs) in mounted {
        if state
            .window(window.as_str())
            .is_some_and(|listed| listed.kind.has_tabs())
        {
            shown.extend(mounted_in(state, window, tabs).cloned());
        }
    }
    shown
}

fn is_web_page(url: &str) -> bool {
    url.get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || url
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
}

fn eligible_for_reload(state: &BrowserState, tab: &Tab, now: Millis) -> bool {
    restored_lazily(tab)
        && tab.last_active_at >= now - RECENT_TABS_WITHIN_MS
        && tab.page.pending_restore().is_none()
        && is_web_page(&tab.url)
        && state
            .window(tab.window_id.as_str())
            .is_some_and(|window| window.profile_id == tab.profile_id)
}

pub fn recent_tabs_to_reload(
    state: &BrowserState,
    shown: &HashSet<TabId>,
    count: usize,
    now: Millis,
) -> Vec<TabId> {
    if count == 0 || state.settings.on_launch() == OnLaunch::KeepTabsUnloaded {
        return Vec::new();
    }
    let mut found: Vec<&Tab> = Vec::with_capacity(count.min(state.tabs.len()));
    for tab in state.tabs.values() {
        if found.len() == count && found[count - 1].last_active_at >= tab.last_active_at {
            continue;
        }
        if tab.created_at >= now || !eligible_for_reload(state, tab, now) || shown.contains(&tab.id)
        {
            continue;
        }
        let index = found.partition_point(|other| other.last_active_at >= tab.last_active_at);
        if found.len() == count {
            found.pop();
        }
        found.insert(index, tab);
    }
    found.into_iter().map(|tab| tab.id.clone()).collect()
}

type BusyWarning = (Vec<i32>, Millis, u64);

fn is_awake_engine_tab(
    bridge: &crate::coordinator::Bridge,
    state: &BrowserState,
    tab: &TabId,
) -> bool {
    state.tab(tab.as_str()).is_some_and(|listed| {
        !matches!(listed.page.kind, PageKind::Asleep | PageKind::Frozen { .. })
            && !bridge.runtime(tab).asleep()
    })
}

#[derive(Default)]
struct SeenSinceWake {
    profiles: HashSet<String>,
    heard: HashSet<TabId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct TabLifecycleFlags {
    audible: bool,
    loading: bool,
    discarded: bool,
}

impl TabLifecycleFlags {
    fn of(tab: &Tab) -> Self {
        Self {
            audible: tab.live.audible,
            loading: tab.live.loading,
            discarded: tab.live.discarded,
        }
    }
}

#[derive(Default)]
struct LifecycleWake {
    notified: Mutex<bool>,
    condvar: Condvar,
    seen: Mutex<SeenSinceWake>,
    tab_flags: Mutex<HashMap<TabId, TabLifecycleFlags>>,
}

impl std::fmt::Debug for LifecycleWake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LifecycleWake").finish()
    }
}

impl LifecycleWake {
    fn seed_tab_flags(&self, state: &BrowserState) {
        let mut flags = self.tab_flags.lock();
        flags.clear();
        for (id, tab) in state.tabs.iter() {
            flags.insert(id.clone(), TabLifecycleFlags::of(tab));
        }
    }

    fn note_page_details(&self, state: &BrowserState, tabs: &[TabId]) -> bool {
        let mut flags = self.tab_flags.lock();
        let mut changed = false;
        let mut newly_heard = Vec::new();
        for id in tabs {
            let Some(tab) = state.tab(id.as_str()) else {
                if flags.remove(id).is_some() {
                    changed = true;
                }
                continue;
            };
            let current = TabLifecycleFlags::of(tab);
            if flags.insert(id.clone(), current) != Some(current) {
                changed = true;
                if current.audible {
                    newly_heard.push(id.clone());
                }
            }
        }
        drop(flags);
        if !newly_heard.is_empty() {
            self.seen.lock().heard.extend(newly_heard);
        }
        changed
    }

    fn note_update(&self, state: &BrowserState) {
        let profiles = crate::idle_profiles::shown_engine_profiles(state);
        let mut heard = Vec::new();
        {
            let mut flags = self.tab_flags.lock();
            flags.clear();
            for (id, tab) in state.tabs.iter() {
                let current = TabLifecycleFlags::of(tab);
                if current.audible {
                    heard.push(id.clone());
                }
                flags.insert(id.clone(), current);
            }
        }
        let mut seen = self.seen.lock();
        seen.profiles.extend(profiles);
        seen.heard.extend(heard);
    }

    fn take_seen(&self) -> SeenSinceWake {
        std::mem::take(&mut *self.seen.lock())
    }

    fn notify(&self) {
        *self.notified.lock() = true;
        self.condvar.notify_all();
    }

    fn wait(&self, timeout: Option<Duration>) -> bool {
        let mut notified = self.notified.lock();
        if std::mem::take(&mut *notified) {
            return true;
        }
        match timeout {
            Some(wait) => {
                if !wait.is_zero() {
                    self.condvar.wait_for(&mut notified, wait);
                }
            }
            None => {
                self.condvar.wait(&mut notified);
            }
        }
        std::mem::take(&mut *notified)
    }
}

#[derive(Default)]
struct LifecycleWatch {
    _store: Option<Subscription>,
    _system: Option<crate::system_state::WatchGuard>,
    wake: Option<Arc<LifecycleWake>>,
}

impl Drop for LifecycleWatch {
    fn drop(&mut self) {
        if let Some(wake) = self.wake.take() {
            wake.notify();
        }
    }
}

impl std::fmt::Debug for LifecycleWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LifecycleWatch").finish()
    }
}

#[derive(Debug, Default)]
pub struct LifecycleBook {
    booted_at: Option<Instant>,
    cold_new_tabs: HashSet<TabId>,
    new_tabs_seen: HashMap<TabId, Instant>,
    new_tabs_this_pass: HashSet<TabId>,
    wake_due: Option<Instant>,
    wake_signal: Arc<LifecycleWake>,
    watch: LifecycleWatch,
    pub(crate) system: Option<SystemState>,
    pending_system: Option<SystemState>,
    pending_busy: Option<BusyWarning>,
    tick_queued: bool,
    memory_saver_sent: Option<Value>,
    memory_saver_retry_at: Option<Millis>,
    pub(crate) battery_saver: Option<bool>,
    battery_saver_when: Option<BatterySaverWhen>,
    low_battery_held: bool,
    seen_at: HashMap<TabId, Millis>,
    audible: HashSet<TabId>,
    last_audible_at: HashMap<TabId, Millis>,
    switches: HashMap<TabId, u32>,
    front: HashMap<WindowId, TabId>,
    ask_again_at: HashMap<TabId, Millis>,
    kept_at: HashMap<TabId, Millis>,
    last_sweep_at: Option<Millis>,
    sweep_backlog: bool,
    memory_reads: u64,
    last_pressure: MemoryPressure,
    footprint: FootprintWatch,
    memory_trim: MemoryTrimState,
    last_ui_interaction: Option<Instant>,
    slept_at: HashMap<TabId, (Millis, Option<Consent>)>,
    reopened_soon: HashMap<TabId, (Millis, Option<Consent>)>,
    unused_ask_again_at: HashMap<TabId, Millis>,
    unused_slot: Option<Millis>,
    on_screen: HashSet<TabId>,
    menu_sleeps: HashMap<TabId, (Millis, Option<Consent>)>,
    pub(crate) reopening: HashMap<TabId, Option<Consent>>,
    counted_vetoes: HashSet<(TabId, SleepVeto)>,
    counted_in: CountedConsent,
    pub(crate) history_bound: HashSet<TabId>,
    pub(crate) profiles: crate::idle_profiles::ProfileUnloading,
    pub(crate) busy: crate::busy_tabs::BusyBook,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum CountedConsent {
    #[default]
    Unset,
    In(Option<Consent>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuSleepConsent {
    None,
    Recorded(Option<Consent>),
}

impl LifecycleBook {
    pub(crate) fn profile_visited_since_wake(&self, folder: &str) -> bool {
        self.wake_signal.seen.lock().profiles.contains(folder)
    }

    pub fn boot(&mut self, now: Instant) {
        self.booted_at.get_or_insert(now);
    }

    fn settled(&self, now: Instant) -> bool {
        self.booted_at
            .is_some_and(|booted| now.duration_since(booted) >= LAUNCH_SETTLES_AFTER)
    }

    fn pressure_armed(&self, now: Instant) -> bool {
        self.booted_at
            .is_some_and(|booted| now.duration_since(booted) >= PRESSURE_ARMS_AFTER)
    }

    pub fn begin_pass(&mut self) {
        self.new_tabs_this_pass.clear();
    }

    pub fn end_pass(&mut self) {
        let seen = &self.new_tabs_this_pass;
        self.cold_new_tabs.retain(|tab| seen.contains(tab));
        self.new_tabs_seen.retain(|tab, _| seen.contains(tab));
    }

    pub fn new_tab_prewarm(&mut self, tab: &TabId, eligible: bool, now: Instant) -> NewTabPrewarm {
        if !eligible {
            return NewTabPrewarm::Hold;
        }
        self.new_tabs_this_pass.insert(tab.clone());
        if !self.settled(now) {
            self.cold_new_tabs.insert(tab.clone());
        }
        if self.cold_new_tabs.contains(tab) {
            return NewTabPrewarm::Hold;
        }
        let since = now.duration_since(*self.new_tabs_seen.entry(tab.clone()).or_insert(now));
        match NEW_TAB_PREWARM_DELAY.checked_sub(since) {
            Some(left) if !left.is_zero() => NewTabPrewarm::Wait(left),
            _ => NewTabPrewarm::Open,
        }
    }

    fn wants_wake_at(&mut self, due: Instant) -> bool {
        if self.wake_due.is_some_and(|pending| pending <= due) {
            return false;
        }
        self.wake_due = Some(due);
        true
    }

    pub fn note_front(&mut self, window: &WindowId, tab: &TabId) {
        if self.front.get(window) == Some(tab) {
            return;
        }
        if self.front.insert(window.clone(), tab.clone()).is_some() {
            self.last_ui_interaction = Some(Instant::now());
        }
        *self.switches.entry(tab.clone()).or_default() += 1;
    }

    fn note_heard(&mut self, heard: &HashSet<TabId>, now: Millis) {
        for tab in heard.iter().filter(|tab| !self.audible.contains(*tab)) {
            self.last_audible_at.insert(tab.clone(), now);
        }
    }

    pub fn note_audible(&mut self, playing: HashSet<TabId>, now: Millis) {
        for stopped in self.audible.difference(&playing) {
            self.last_audible_at.insert(stopped.clone(), now);
        }
        self.audible = playing;
    }

    pub fn note_veto(&mut self, tab: &TabId, veto: SleepVeto, consent: Option<&Consent>) {
        let Some(field) = veto_field(veto) else {
            return;
        };
        if !ardia_telemetry::still_valid(consent) {
            return;
        }
        if veto == SleepVeto::ReopenedSoon
            && !ardia_telemetry::still_valid(
                self.reopened_soon
                    .get(tab)
                    .and_then(|(_, consent)| consent.as_ref()),
            )
        {
            return;
        }
        if !matches!(&self.counted_in, CountedConsent::In(current) if current.as_ref() == consent) {
            self.counted_vetoes.clear();
            self.counted_in = CountedConsent::In(consent.cloned());
        }
        if self.counted_vetoes.insert((tab.clone(), veto)) {
            ardia_telemetry::counts::add_for(consent, field, 1);
        }
    }

    pub fn note_slept_over_budget(
        &mut self,
        tab: &TabId,
        now: Millis,
        pressure: MemoryPressure,
        consent: Option<&Consent>,
    ) {
        self.slept_at.insert(tab.clone(), (now, consent.cloned()));
        self.kept_at.remove(tab);
        ardia_telemetry::counts::add_for(consent, "tabs_slept_over_budget", 1);
        let under = match pressure {
            MemoryPressure::Warning => Some("tabs_slept_under_memory_warning"),
            MemoryPressure::Critical => Some("tabs_slept_under_memory_critical"),
            MemoryPressure::Normal => None,
        };
        if let Some(field) = under {
            ardia_telemetry::counts::add_for(consent, field, 1);
        }
    }

    pub fn note_tab_opened(&mut self, tab: &TabId, now: Millis) {
        self.footprint.credited.remove(tab);
        let Some((at, consent)) = self.slept_at.remove(tab) else {
            return;
        };
        if now - at >= REOPENED_SOON_MS {
            return;
        }
        ardia_telemetry::counts::add_for(consent.as_ref(), "tabs_slept_over_budget_reopened", 1);
        self.reopened_soon
            .insert(tab.clone(), (now.max(at), consent));
    }

    fn reopened_soon_active(&self, tab: &TabId, now: Millis) -> bool {
        self.reopened_soon
            .get(tab)
            .is_some_and(|(at, _)| now - *at < REOPENED_SOON_KEEP_MS)
    }

    pub fn note_on_screen(&mut self, tab: &TabId, now: Millis) {
        self.seen_at.insert(tab.clone(), now);
        if self.on_screen.insert(tab.clone()) {
            self.note_tab_opened(tab, now);
        }
    }

    pub fn note_off_screen(&mut self, tab: &TabId, now: Millis) {
        self.seen_at.insert(tab.clone(), now);
        self.on_screen.remove(tab);
    }

    pub fn on_screen_now(&self) -> &HashSet<TabId> {
        &self.on_screen
    }

    pub fn note_menu_sleeps(&mut self, tabs: &[TabId], now: Millis, consent: Option<Consent>) {
        self.menu_sleeps
            .retain(|_, (at, _)| now - *at < MENU_SLEEP_SETTLES_MS);
        for tab in tabs {
            self.menu_sleeps.insert(tab.clone(), (now, consent.clone()));
        }
    }

    pub fn take_menu_sleep(&mut self, tab: &TabId, now: Millis) -> MenuSleepConsent {
        match self
            .menu_sleeps
            .remove(tab)
            .filter(|(at, _)| now - *at < MENU_SLEEP_SETTLES_MS)
        {
            Some((_, consent)) => MenuSleepConsent::Recorded(consent),
            None => MenuSleepConsent::None,
        }
    }

    pub fn unused_sweep_needs_main(&self, wanted: bool, now: Millis) -> bool {
        if !wanted {
            return self.unused_slot.is_some();
        }
        let slot = now.div_euclid(UNUSED_SWEEP_MS);
        self.unused_slot.is_none_or(|last| slot > last)
    }

    pub fn unused_sweep_due(&mut self, wanted: bool, now: Millis) -> bool {
        if !wanted {
            self.unused_slot = None;
            return false;
        }
        let slot = now.div_euclid(UNUSED_SWEEP_MS);
        let due = self.unused_slot.is_some_and(|last| slot > last);
        if due || self.unused_slot.is_none() {
            self.unused_slot = Some(slot);
        }
        due
    }

    pub(crate) fn forget_tab(&mut self, tab: &TabId) {
        self.slept_at.remove(tab);
        self.reopened_soon.remove(tab);
        self.unused_ask_again_at.remove(tab);
        self.on_screen.remove(tab);
        self.reopening.remove(tab);
        self.counted_vetoes.retain(|(listed, _)| listed != tab);
        self.seen_at.remove(tab);
        self.audible.remove(tab);
        self.last_audible_at.remove(tab);
        self.switches.remove(tab);
        self.front.retain(|_, front| front != tab);
        self.ask_again_at.remove(tab);
        self.kept_at.remove(tab);
        self.menu_sleeps.remove(tab);
        self.history_bound.remove(tab);
    }

    fn next_sweep_at(&self, rules: &SleepRules) -> Option<Millis> {
        let delay = if self.sweep_backlog {
            BACKLOG_SWEEP_MS
        } else {
            rules.every_ms
        };
        self.last_sweep_at.map(|at| at.saturating_add(delay))
    }

    fn forget_missing(&mut self, state: &BrowserState, now: Millis) {
        let listed = |tab: &TabId| state.tab(tab.as_str()).is_some();
        self.slept_at.retain(|tab, _| listed(tab));
        self.reopened_soon
            .retain(|tab, (at, _)| listed(tab) && now - *at < REOPENED_SOON_KEEP_MS);
        self.unused_ask_again_at.retain(|tab, _| listed(tab));
        self.on_screen.retain(|tab| listed(tab));
        self.reopening.retain(|tab, _| listed(tab));
        self.counted_vetoes.retain(|(tab, _)| listed(tab));
        self.seen_at.retain(|tab, _| listed(tab));
        self.audible.retain(|tab| listed(tab));
        self.last_audible_at.retain(|tab, _| listed(tab));
        self.switches.retain(|tab, _| listed(tab));
        self.front
            .retain(|window, tab| state.window(window.as_str()).is_some() && listed(tab));
        self.ask_again_at.retain(|tab, at| listed(tab) && *at > now);
        self.kept_at
            .retain(|tab, at| listed(tab) && now - *at < KEPT_RECENTLY_MS);
        self.menu_sleeps
            .retain(|tab, (at, _)| listed(tab) && now - *at < MENU_SLEEP_SETTLES_MS);
        self.history_bound.retain(|tab| listed(tab));
    }
}

fn delay_then(
    me: Weak<AppCoordinator>,
    wait: Duration,
    job: impl FnOnce(&AppCoordinator) + Send + 'static,
) {
    if let Some(me) = me.upgrade() {
        me.later_under(
            "ardia-tab-lifecycle",
            crate::counted::token(),
            wait,
            move |me| {
                if !me.is_shutting_down() {
                    job(me);
                }
            },
        );
    }
}

struct LifecycleTicker {
    boot_until: Instant,
    last_queued: Option<Instant>,
}

impl LifecycleTicker {
    fn new(boot_until: Instant) -> Self {
        Self {
            boot_until,
            last_queued: None,
        }
    }

    fn step(
        &mut self,
        me: &Weak<AppCoordinator>,
        wake: &LifecycleWake,
        on_queue: &mut impl FnMut(&Arc<AppCoordinator>),
    ) -> bool {
        let now_instant = Instant::now();
        let next_wait = {
            let Some(coordinator) = me.upgrade() else {
                return false;
            };
            if coordinator.is_shutting_down() {
                None
            } else if now_instant < self.boot_until {
                Some(self.boot_until.saturating_duration_since(now_instant))
            } else {
                let system = crate::system_state::current_for(coordinator.config.force_low_power);
                let now = ardia_state::store::now_ms();
                let state = coordinator.store().snapshot();
                coordinator.next_lifecycle_wait(&state, system, now, now_instant)
            }
        };
        wake.wait(next_wait);
        let Some(coordinator) = self.after_min_gap(me, wake) else {
            return me.strong_count() > 0;
        };
        let system = crate::system_state::current_for(coordinator.config.force_low_power);
        let now = ardia_state::store::now_ms();
        let state = coordinator.store().snapshot();
        coordinator.note_seen_since_wake(wake, &state, now);
        let mut ran_busy = false;
        let mut shared_footprint = None;
        let busy = coordinator
            .begin_busy_tick(&state, now)
            .and_then(|generation| {
                ran_busy = true;
                let readings = if coordinator.footprint_sample_due(&state, Instant::now()) {
                    let (readings, shared) = crate::child_cpu::sample_and_share_footprint();
                    shared_footprint = Some(shared);
                    readings
                } else {
                    crate::child_cpu::sample()
                };
                coordinator
                    .settle_busy_tick(readings, now, generation)
                    .map(|pids| (pids, now, generation))
            });
        let (effective_system, ran_footprint) =
            coordinator.sample_footprint_if_due(&state, system, Instant::now());
        drop(shared_footprint);
        let queued = coordinator.queue_lifecycle_tick(&state, effective_system, busy, now);
        if queued {
            self.last_queued = Some(Instant::now());
            on_queue(&coordinator);
        } else if !ran_busy && !ran_footprint && next_wait == Some(Duration::ZERO) {
            wake.wait(Some(Duration::from_millis(50)));
        }
        true
    }

    fn after_min_gap(
        &self,
        me: &Weak<AppCoordinator>,
        wake: &LifecycleWake,
    ) -> Option<Arc<AppCoordinator>> {
        let gap_ends = self.last_queued.map(|at| at + LIFECYCLE_MIN_GAP);
        let coordinator = loop {
            let coordinator = me.upgrade()?;
            if coordinator.is_shutting_down() || Instant::now() < self.boot_until {
                return None;
            }
            let Some(gap_left) = gap_ends
                .map(|ends| ends.saturating_duration_since(Instant::now()))
                .filter(|left| !left.is_zero())
            else {
                break coordinator;
            };
            let state = coordinator.store().snapshot();
            let now = ardia_state::store::now_ms();
            coordinator.note_seen_since_wake(wake, &state, now);
            coordinator.note_profiles_in_use(&state, now);
            drop(state);
            drop(coordinator);
            wake.wait(Some(gap_left));
        };
        Some(coordinator)
    }
}

impl AppCoordinator {
    fn footprint_sample_due(&self, state: &BrowserState, instant_now: Instant) -> bool {
        let bridge = self.bridge.lock();
        Self::footprint_watch_active(&bridge, state)
            && bridge.lifecycle.footprint.last_sample_at.is_none_or(|at| {
                instant_now.saturating_duration_since(at) >= FOOTPRINT_SAMPLE_EVERY
            })
    }

    pub(crate) fn wake_lifecycle(&self) {
        let wake = Arc::clone(&self.bridge.lock().lifecycle.wake_signal);
        wake.notify();
    }

    fn subscribe_lifecycle_store(&self, wake: Arc<LifecycleWake>) -> Subscription {
        wake.seed_tab_flags(&self.store().snapshot());
        self.store().subscribe(
            Interest::Topics(
                Topics::TABS
                    | Topics::WINDOWS
                    | Topics::SETTINGS
                    | Topics::PROFILES
                    | Topics::FOCUS
                    | Topics::SPLITS
                    | Topics::PINS
                    | Topics::LIVE,
            ),
            move |update| {
                let live_only = (Topics::TABS | Topics::LIVE).contains(update.changes.topics);
                if live_only && update.changes.progress_only {
                    return;
                }
                if live_only && update.changes.page_details_only {
                    if wake.note_page_details(&update.state, &update.changes.tabs) {
                        wake.notify();
                    }
                    return;
                }
                wake.note_update(&update.state);
                wake.notify();
            },
        )
    }

    fn note_seen_since_wake(&self, wake: &LifecycleWake, state: &BrowserState, now: Millis) {
        let watch_profiles = crate::idle_profiles::profile_unload_delay(&state.settings).is_some();
        let mut in_use = watch_profiles.then(|| crate::idle_profiles::shown_engine_profiles(state));
        let mut bridge = self.bridge.lock();
        let seen = wake.take_seen();
        if let Some(in_use) = in_use.as_mut().filter(|_| !seen.profiles.is_empty()) {
            in_use.extend(seen.profiles);
            bridge.lifecycle.profiles.idle.note_shown(in_use, now);
        }
        bridge.lifecycle.note_heard(&seen.heard, now);
    }

    pub(crate) fn shown_or_mounted_everywhere(&self, state: &BrowserState) -> HashSet<TabId> {
        let mounted = self.bridge.lock().mounted_viewports.clone();
        shown_or_mounted(state, &mounted)
    }

    pub(crate) fn note_shown_tabs(&self, state: &BrowserState, now: Millis) {
        let shown = self.shown_or_mounted_everywhere(state);
        let mut bridge = self.bridge.lock();
        let book = &mut bridge.lifecycle;
        let left: Vec<TabId> = book.on_screen_now().difference(&shown).cloned().collect();
        for tab in left {
            book.note_off_screen(&tab, now);
        }
        for tab in &shown {
            book.note_on_screen(tab, now);
        }
    }

    pub(crate) fn start_tab_lifecycle(&self) {
        let (fresh, wake) = {
            let mut bridge = self.bridge.lock();
            let fresh = bridge.lifecycle.booted_at.is_none();
            bridge.lifecycle.boot(Instant::now());
            (fresh, Arc::clone(&bridge.lifecycle.wake_signal))
        };
        if !fresh {
            return;
        }
        let system_wake = Arc::clone(&wake);
        let system_watch = crate::system_state::watch(Arc::new(move || {
            system_wake.notify();
        }));
        let store_watch = self.subscribe_lifecycle_store(Arc::clone(&wake));
        let system = crate::system_state::current_for(self.config.force_low_power);
        {
            let mut bridge = self.bridge.lock();
            bridge.lifecycle.system = Some(system);
            bridge.lifecycle.watch = LifecycleWatch {
                _store: Some(store_watch),
                _system: Some(system_watch),
                wake: Some(Arc::clone(&wake)),
            };
        }
        self.push_memory_saver();
        self.update_battery_saver(false, true);
        self.after_first_windows(AppCoordinator::load_profiles_eagerly);
        let launched_at = ardia_state::store::now_ms();
        delay_then(self.weak(), RECENT_TABS_AFTER, move |app| {
            app.reload_recent_tabs(launched_at)
        });
        let me = self.weak();
        let spawned = std::thread::Builder::new()
            .name("ardia-tab-lifecycle-tick".into())
            .spawn(move || {
                ardia_platform::scheduling::ThreadRole::Utility.apply();
                let mut ticker = LifecycleTicker::new(Instant::now() + LIFECYCLE_TICK);
                let mut on_queue = |coordinator: &Arc<AppCoordinator>| {
                    coordinator.post(|coordinator| {
                        coordinator.drain_lifecycle_tick();
                    });
                };
                while ticker.step(&me, &wake, &mut on_queue) {}
            });
        if let Err(problem) = spawned {
            log::warn!("tabs won't sleep on their own: {problem}");
        }
    }

    pub(crate) fn new_tab_page_ready(
        &self,
        state: &BrowserState,
        window: &BrowserWindow,
        tab: &TabId,
    ) -> bool {
        let Some(listed) = state.tab(tab.as_str()) else {
            return true;
        };
        if !self.config.delays_new_tab_pages
            || !is_blank_new_tab(listed)
            || self.engine_tab(tab).is_some()
        {
            return true;
        }
        let eligible = new_tab_prewarms(state, window.kind, tab);
        let now = Instant::now();
        let decision = self
            .bridge
            .lock()
            .lifecycle
            .new_tab_prewarm(tab, eligible, now);
        match decision {
            NewTabPrewarm::Open => true,
            NewTabPrewarm::Hold => false,
            NewTabPrewarm::Wait(left) => {
                let due = now + left;
                if self.bridge.lock().lifecycle.wants_wake_at(due) {
                    delay_then(self.weak(), left, |coordinator| {
                        coordinator.bridge.lock().lifecycle.wake_due = None;
                        coordinator.mark_dirty();
                    });
                }
                false
            }
        }
    }

    pub(crate) fn note_front_tab(&self, window: &WindowId, tab: &TabId) {
        self.bridge.lock().lifecycle.note_front(window, tab);
    }

    fn reload_recent_tabs(&self, launched_at: Millis) {
        let Some(system) = self.bridge.lock().lifecycle.system else {
            return;
        };
        let count = recent_reload_count(&system);
        let state = self.store().snapshot();
        if count == 0 || state.settings.on_launch() == OnLaunch::KeepTabsUnloaded {
            return;
        }
        let shown = self.shown_or_mounted_everywhere(&state);
        let ids = recent_tabs_to_reload(&state, &shown, count, launched_at);
        for (index, tab) in ids.into_iter().enumerate() {
            let wait = RECENT_TABS_STEP * (index as u32 + 1);
            delay_then(self.weak(), wait, move |coordinator| {
                coordinator.wake_restored_tab(&tab, index);
            });
        }
    }

    fn wake_restored_tab(&self, tab: &TabId, index: usize) {
        let Some(system) = self.bridge.lock().lifecycle.system else {
            return;
        };
        if index >= recent_reload_count(&system) {
            return;
        }
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if state.settings.on_launch() == OnLaunch::KeepTabsUnloaded
            || !eligible_for_reload(&state, listed, ardia_state::store::now_ms())
            || ardia_state::pin_share::holder_of(&state, tab).is_some()
        {
            return;
        }
        self.mark_page_awake(listed);
    }

    pub(crate) fn mark_page_awake(&self, listed: &Tab) {
        self.dispatch_quietly(Action::UpdatePage {
            tab: listed.id.clone(),
            update: PageUpdate {
                url: Some(listed.url.clone()),
                discarded: Some(false),
                ..PageUpdate::default()
            },
        });
        self.mark_dirty();
    }

    pub(crate) fn note_lifecycle_settings(&self) {
        self.push_memory_saver();
        self.note_busy_settings(&self.store().snapshot());
        let when = self.store().snapshot().settings.battery_saver_when;
        let changed = {
            let mut bridge = self.bridge.lock();
            let before = bridge.lifecycle.battery_saver_when.replace(when);
            let changed = before.is_some_and(|before| before != when);
            if changed {
                bridge.lifecycle.low_battery_held = false;
            }
            changed
        };
        if changed {
            self.update_battery_saver(false, false);
        }
        self.wake_lifecycle();
    }

    fn update_battery_saver(&self, announce: bool, push_always: bool) {
        let state = self.store().snapshot();
        let (on, changed) = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle;
            book.battery_saver_when
                .get_or_insert(state.settings.battery_saver_when);
            let (on, held) = battery_saver_wanted(
                state.settings.battery_saver_when,
                book.system.as_ref(),
                book.low_battery_held,
            );
            book.low_battery_held = held;
            let before = book.battery_saver.replace(on);
            (on, before.is_some_and(|before| before != on))
        };
        if !changed && !push_always {
            return;
        }
        if let Some(engine) = self.engine().filter(|engine| engine.is_started()) {
            let reply = engine.call_service(
                "ac_battery_saver",
                "",
                &json!({ "mode": if on { "on" } else { "off" } }).to_string(),
            );
            self.spawn(async move {
                let outcome = reply.await;
                match &outcome {
                    Ok(answer) => {
                        log::info!("Battery Saver {}: {answer}", if on { "on" } else { "off" });
                    }
                    Err(problem) => {
                        log::debug!("Battery Saver didn't switch: {problem}");
                    }
                }
                if let Some(counter) = battery_saver_reply_counter(on, &outcome) {
                    ardia_telemetry::counts::count(counter);
                }
            });
        }
        if !announce || !changed {
            return;
        }
        let Some(window) = state
            .focus_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
            .cloned()
        else {
            return;
        };
        let now = ardia_state::store::now_ms();
        let (message, icon, action) = if on {
            (
                "Battery Saver Mode Activated\nBusy background tabs are paused.",
                "battery.25",
                Some(ardia_ui::popovers::toast::open_settings_action("advanced")),
            )
        } else {
            ("Battery Saver Mode Deactivated", "battery.100.bolt", None)
        };
        self.dispatch_quietly(Action::PushToast {
            window,
            toast: Toast {
                id: now.max(0) as u64,
                kind: ToastKind::Info,
                message: message.to_owned(),
                action,
                icon: Some(icon.to_owned()),
                created_at: now,
                expires_at: Some(now + 6_000),
            },
        });
    }

    fn tab_is_playing(bridge: &crate::coordinator::Bridge, tab: &Tab) -> bool {
        tab.live.audible
            || bridge
                .media
                .book
                .sessions
                .get(&tab.id)
                .is_some_and(|session| session.now.is_playing())
    }

    fn audible_changed(bridge: &crate::coordinator::Bridge, state: &BrowserState) -> bool {
        let mut live_playing = 0usize;
        for tab in state.tabs.values() {
            if Self::tab_is_playing(bridge, tab) {
                if !bridge.lifecycle.audible.contains(&tab.id) {
                    return true;
                }
                live_playing += 1;
            }
        }
        live_playing != bridge.lifecycle.audible.len()
    }

    fn lifecycle_needs_main_locked(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
        system: SystemState,
        now: Millis,
    ) -> bool {
        let book = &bridge.lifecycle;
        if book.system != Some(system) || book.memory_saver_retry_at.is_some_and(|at| now >= at) {
            return true;
        }
        if Self::audible_changed(bridge, state) {
            return true;
        }
        if Self::profiles_check_active(bridge, state)
            && book
                .profiles
                .last_check_at
                .is_none_or(|at| now - at >= crate::idle_profiles::CHECK_EVERY_MS)
        {
            return true;
        }
        if Self::profiles_release_active(bridge, state)
            && book
                .profiles
                .last_release_at
                .is_none_or(|at| now - at >= crate::idle_profiles::RELEASE_EVERY_MS)
        {
            return true;
        }
        let unused_after = unused_after_ms(&state.settings);
        if unused_after.is_none() && book.unused_slot.is_some() {
            return true;
        }
        if let Some(after_ms) = unused_after
            && Self::has_hidden_awake_page(bridge, state)
            && (book.unused_slot.is_none()
                || (book.unused_sweep_needs_main(true, now)
                    && Self::earliest_unused_eligible_at(bridge, state, after_ms)
                        .is_some_and(|at| now >= at)))
        {
            return true;
        }
        if let Some(rules) = sleep_rules(&state.settings, Some(&system))
            && (rules.pressure == MemoryPressure::Normal || book.pressure_armed(Instant::now()))
            && book.next_sweep_at(&rules).is_none_or(|at| now >= at)
            && Self::sweep_wanted(bridge, state, &system, &rules)
        {
            return true;
        }
        false
    }

    pub(super) fn sweep_wanted(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
        system: &SystemState,
        rules: &SleepRules,
    ) -> bool {
        let awake = Self::awake_tab_count(bridge, state);
        awake > rules.tabs || Self::memory_excess_with_room(bridge, state, system, awake) > 0
    }

    fn next_lifecycle_wait(
        &self,
        state: &BrowserState,
        system: SystemState,
        now: Millis,
        instant_now: Instant,
    ) -> Option<Duration> {
        let event_driven = crate::system_state::is_watching();
        let busy_watching = self.watching_busy_tabs(state);
        let busy_hidden = busy_watching && {
            let shown = self.shown_family(state);
            self.has_hidden_loaded_tab(state, &shown)
        };
        let bridge = self.bridge.lock();
        Self::next_lifecycle_wait_locked(
            &bridge,
            state,
            system,
            now,
            instant_now,
            busy_hidden,
            event_driven,
        )
    }

    fn next_lifecycle_wait_locked(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
        system: SystemState,
        now: Millis,
        instant_now: Instant,
        busy_hidden: bool,
        event_driven: bool,
    ) -> Option<Duration> {
        let book = &bridge.lifecycle;
        if book.tick_queued {
            return None;
        }
        let system = with_footprint_pressure(system, book.footprint.pressure);
        let mut best: Option<Duration> = (!event_driven).then_some(LIFECYCLE_TICK);
        let mut soonest = |candidate: Duration| {
            best = Some(best.map_or(candidate, |current| current.min(candidate)));
        };
        let ms_until = |target: Millis| -> Duration {
            Duration::from_millis(target.saturating_sub(now).max(0) as u64)
        };
        if book.system != Some(system) {
            return Some(Duration::ZERO);
        }
        if let Some(at) = book.memory_saver_retry_at {
            soonest(ms_until(at));
        }
        if Self::audible_changed(bridge, state) {
            return Some(Duration::ZERO);
        }
        if busy_hidden {
            match book.busy.next_tick_at() {
                crate::busy_tabs::NextTick::Idle => {}
                crate::busy_tabs::NextTick::Immediate => return Some(Duration::ZERO),
                crate::busy_tabs::NextTick::At(at) => soonest(ms_until(at)),
            }
        }
        if Self::profiles_check_active(bridge, state) {
            match book.profiles.last_check_at {
                Some(at) => soonest(ms_until(at + crate::idle_profiles::CHECK_EVERY_MS)),
                None => return Some(Duration::ZERO),
            }
        }
        if Self::profiles_release_active(bridge, state) {
            match book.profiles.last_release_at {
                Some(at) => soonest(ms_until(at + crate::idle_profiles::RELEASE_EVERY_MS)),
                None => return Some(Duration::ZERO),
            }
        }
        let unused_after = unused_after_ms(&state.settings);
        if unused_after.is_none() && book.unused_slot.is_some() {
            return Some(Duration::ZERO);
        }
        if let Some(after_ms) = unused_after
            && Self::has_hidden_awake_page(bridge, state)
        {
            if book.unused_slot.is_none() {
                return Some(Duration::ZERO);
            }
            if let Some(earliest) = Self::earliest_unused_eligible_at(bridge, state, after_ms) {
                if book.unused_sweep_needs_main(true, now) && now >= earliest {
                    return Some(Duration::ZERO);
                }
                let next_slot_at = (now.div_euclid(UNUSED_SWEEP_MS) + 1) * UNUSED_SWEEP_MS;
                let target = if now >= earliest {
                    next_slot_at
                } else {
                    earliest.max(next_slot_at)
                };
                soonest(ms_until(target));
            }
        }
        if Self::footprint_watch_active(bridge, state) {
            match book.footprint.last_sample_at {
                Some(at) => {
                    let elapsed = instant_now.saturating_duration_since(at);
                    soonest(FOOTPRINT_SAMPLE_EVERY.saturating_sub(elapsed));
                }
                None => return Some(Duration::ZERO),
            }
        } else if book.footprint.pressure != MemoryPressure::Normal {
            return Some(Duration::ZERO);
        }
        if let Some(rules) = sleep_rules(&state.settings, Some(&system))
            && Self::sweep_wanted(bridge, state, &system, &rules)
        {
            let sweep_wait = match book.next_sweep_at(&rules) {
                Some(at) => ms_until(at),
                None => Duration::ZERO,
            };
            let pressure_wait =
                if rules.pressure != MemoryPressure::Normal && !book.pressure_armed(instant_now) {
                    book.booted_at.map_or(PRESSURE_ARMS_AFTER, |booted| {
                        PRESSURE_ARMS_AFTER
                            .saturating_sub(instant_now.saturating_duration_since(booted))
                    })
                } else {
                    Duration::ZERO
                };
            soonest(sweep_wait.max(pressure_wait));
        }
        best
    }

    #[cfg(test)]
    pub(crate) fn lifecycle_needs_main(
        &self,
        state: &BrowserState,
        system: SystemState,
        now: Millis,
    ) -> bool {
        let bridge = self.bridge.lock();
        Self::lifecycle_needs_main_locked(&bridge, state, system, now)
    }

    fn queue_lifecycle_tick(
        &self,
        state: &BrowserState,
        system: SystemState,
        busy: Option<BusyWarning>,
        now: Millis,
    ) -> bool {
        self.note_profiles_in_use(state, now);
        let mut bridge = self.bridge.lock();
        bridge.lifecycle.pending_system = Some(system);
        if busy.is_some() {
            bridge.lifecycle.pending_busy = busy;
        }
        if bridge.lifecycle.tick_queued {
            return false;
        }
        let needed = bridge.lifecycle.pending_busy.is_some()
            || Self::lifecycle_needs_main_locked(&bridge, state, system, now);
        if needed {
            bridge.lifecycle.tick_queued = true;
        }
        needed
    }

    fn drain_lifecycle_tick(&self) {
        struct ClearTickQueued<'a>(&'a AppCoordinator);
        impl Drop for ClearTickQueued<'_> {
            fn drop(&mut self) {
                self.0.bridge.lock().lifecycle.tick_queued = false;
            }
        }
        let (system, busy) = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle;
            let Some(system) = book.pending_system.take() else {
                book.tick_queued = false;
                return;
            };
            (system, book.pending_busy.take())
        };
        {
            let _clear = ClearTickQueued(self);
            self.lifecycle_tick_with(system, busy);
        }
        self.wake_lifecycle();
    }

    fn lifecycle_tick_with(&self, system: SystemState, sampled_busy: Option<BusyWarning>) {
        self.lifecycle_tick_at(system, sampled_busy, ardia_state::store::now_ms());
    }

    fn lifecycle_tick_at(
        &self,
        system: SystemState,
        sampled_busy: Option<BusyWarning>,
        now: Millis,
    ) {
        let state = self.store().snapshot();
        let wake = Arc::clone(&self.bridge.lock().lifecycle.wake_signal);
        self.note_seen_since_wake(&wake, &state, now);
        let audible_dirty = {
            let bridge = self.bridge.lock();
            Self::audible_changed(&bridge, &state)
        };
        let playing = audible_dirty.then(|| {
            let bridge = self.bridge.lock();
            state
                .tabs
                .values()
                .filter(|tab| Self::tab_is_playing(&bridge, tab))
                .map(|tab| tab.id.clone())
                .collect::<HashSet<TabId>>()
        });
        let pressure_rose = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle;
            book.system = Some(system);
            if let Some(playing) = playing {
                book.note_audible(playing, now);
            }
            book.forget_missing(&state, now);
            let before = std::mem::replace(&mut book.last_pressure, system.memory_pressure);
            system.memory_pressure.severity() > before.severity()
        };
        if pressure_rose {
            log::info!(
                "memory pressure is {}, so hidden tabs sleep sooner",
                system.memory_pressure.name()
            );
            if let Some(field) = pressure_field(system.memory_pressure) {
                ardia_telemetry::counts::count(field);
            }
            self.schedule_memory_trim();
        }
        self.update_battery_saver(true, false);
        self.push_memory_saver();
        self.sweep_if_due(&state, now, pressure_rose);
        self.sweep_unused_if_due(now);
        self.tend_profiles(&state, now);
        if let Some((pids, sampled_at, generation)) = sampled_busy {
            self.finish_busy_warning(pids, sampled_at, generation);
        }
    }

    pub(super) fn awake_engine_tabs<'a>(&self, state: &'a BrowserState) -> Vec<&'a Tab> {
        let bridge = self.bridge.lock();
        bridge
            .tabs
            .iter()
            .filter(|(tab, _)| is_awake_engine_tab(&bridge, state, tab))
            .filter_map(|(tab, _)| state.tab(tab.as_str()).map(Arc::as_ref))
            .collect()
    }

    pub(super) fn sweep(
        &self,
        state: &BrowserState,
        awake: &[&Tab],
        rules: &SleepRules,
        now: Millis,
        within: Option<(&TabMemory, u64)>,
    ) {
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return;
        };
        let shown = self.shown_family(state);
        let credited_by_pid = {
            let awake_ids: HashSet<&TabId> = awake.iter().map(|tab| &tab.id).collect();
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle;
            for tab in &shown {
                book.seen_at.insert(tab.clone(), now);
            }
            book.footprint
                .credited
                .retain(|tab, _| !awake_ids.contains(tab));
            book.forget_missing(state, now);
            book.footprint.credited_by_pid(|_| true)
        };
        let facts = self.sleep_facts_batch(state, awake, &shown, now);
        let (plan, freed) = match within {
            Some((memory, excess)) => tabs_to_sleep_within(
                &facts,
                memory,
                &credited_by_pid,
                excess,
                sleep_floor(state.settings.memory_saver_mode),
                now,
                rules,
            ),
            None => (tabs_to_sleep(&facts, now, rules), HashMap::new()),
        };
        let consent = crate::counted::token();
        let asking: Vec<TabId> = {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle;
            for (tab, veto) in &plan.vetoed {
                book.note_veto(tab, *veto, consent.as_ref());
            }
            let asking: Vec<_> = if within.is_some() {
                plan.sleep.iter().take(rules.per_tick).cloned().collect()
            } else {
                let kept = &book.kept_at;
                let fresh = plan.sleep.iter().filter(|tab| !kept.contains_key(*tab));
                let again = plan.sleep.iter().filter(|tab| kept.contains_key(*tab));
                fresh.chain(again).take(rules.per_tick).cloned().collect()
            };
            let skipped_loading = plan
                .vetoed
                .iter()
                .filter(|(_, veto)| *veto == SleepVeto::Loading)
                .count();
            let passed_on = plan
                .sleep
                .iter()
                .take(rules.per_tick)
                .filter(|tab| !asking.contains(tab))
                .count();
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "tabs_over_budget_skipped_loading",
                skipped_loading as u64,
            );
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "tabs_over_budget_asks_passed_on",
                passed_on as u64,
            );
            asking
        };
        let hidden_seconds = rules.hidden_ms as f64 / 1000.0;
        let mut kept_pids = HashSet::new();
        let mut slept_batch = Vec::new();
        let slice_started = Instant::now();
        let slice_limit = asking.len();
        let mut processed = 0usize;
        let mut yielded_early = false;
        for tab in asking {
            let elapsed_ms = u64::try_from(slice_started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if !pressure_budget::PressureSlicePolicy::can_continue_slice(
                rules.pressure,
                elapsed_ms,
                processed,
                slice_limit,
            ) {
                yielded_early = true;
                break;
            }
            let Some(engine_tab) = self.engine_tab(&tab) else {
                continue;
            };
            processed += 1;
            let answer = engine.sleep_if_hidden(engine_tab, hidden_seconds);
            if matches!(&answer, Ok(kept_by) if kept_by.is_empty()) {
                self.bridge.lock().runtime_mut(&tab).applied_mut().asleep = true;
                self.suspend_media_for_discard(&tab);
                slept_batch.push(tab.clone());
            }
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle;
            match answer {
                Ok(kept_by) if kept_by.is_empty() => {
                    book.sweep_backlog = plan.sleep.len() > rules.per_tick;
                    if let Some(&(pid, bytes)) = freed.get(&tab)
                        && !kept_pids.contains(&pid)
                    {
                        book.footprint.record_credit(tab.clone(), pid, bytes);
                    }
                    book.note_slept_over_budget(&tab, now, rules.pressure, consent.as_ref());
                    log::debug!("{tab} slept: more tabs were awake than Memory Saver keeps");
                }
                answer => {
                    let refused_pid = within
                        .and_then(|(memory, _)| memory.get(&tab))
                        .map(|process| process.pid)
                        .or_else(|| freed.get(&tab).map(|&(pid, _)| pid));
                    if let Some(pid) = refused_pid {
                        kept_pids.insert(pid);
                        book.footprint.clear_pid_credits(pid);
                    }
                    if matches!(&answer, Ok(kept_by) if engine_veto(kept_by) == Some(SleepVeto::RecentlySeen))
                    {
                        book.seen_at.insert(tab, now);
                    } else {
                        if let Some(veto) = answer.ok().as_deref().and_then(engine_veto) {
                            book.note_veto(&tab, veto, consent.as_ref());
                        }
                        book.ask_again_at.insert(tab.clone(), now + ASK_AGAIN_MS);
                        book.kept_at.insert(tab, now);
                    }
                }
            }
        }
        if yielded_early {
            self.bridge.lock().lifecycle.sweep_backlog = true;
        }
        if !slept_batch.is_empty() {
            self.dispatch_quietly(Action::SleepTabs { tabs: slept_batch });
            self.schedule_memory_trim();
        }
    }

    pub(crate) fn mark_slept(&self, tab: &TabId) {
        self.bridge.lock().runtime_mut(tab).applied_mut().asleep = true;
        self.suspend_media_for_discard(tab);
        self.dispatch_quietly(Action::SleepTabs {
            tabs: vec![tab.clone()],
        });
        self.schedule_memory_trim();
    }

    pub(crate) fn sleep_unused_tabs(&self, now: Millis) -> Vec<TabId> {
        self.sleep_unused_tabs_budgeted(now, SLEEPS_PER_TICK)
    }

    pub(super) fn sleep_unused_tabs_with_slice(
        &self,
        now: Millis,
        budget: usize,
        slice_budget_ms: u64,
    ) -> Vec<TabId> {
        let state = self.store().snapshot();
        let Some(planned) = unused_after_ms(&state.settings) else {
            return Vec::new();
        };
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return Vec::new();
        };
        let consent = crate::counted::token();
        let shown = self.shown_family(&state);
        {
            let mut bridge = self.bridge.lock();
            let book = &mut bridge.lifecycle;
            for tab in &shown {
                book.seen_at.insert(tab.clone(), now);
            }
            book.forget_missing(&state, now);
        }
        let awake = self.awake_engine_tabs(&state);
        let facts = self.unused_facts_batch(&state, &awake, &shown, now);
        let plan = unused_tabs_to_sleep(&facts, now, planned);
        {
            let mut bridge = self.bridge.lock();
            for (tab, veto) in &plan.vetoed {
                bridge.lifecycle.note_veto(tab, *veto, consent.as_ref());
            }
        }
        let mut slept = Vec::new();
        let slice_started = Instant::now();
        let mut processed = 0usize;
        let mut yielded_slice = false;
        for tab in plan.sleep.into_iter().take(budget) {
            let elapsed_ms = u64::try_from(slice_started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if !pressure_budget::PressureSlicePolicy::can_continue_with_budget(
                slice_budget_ms,
                elapsed_ms,
                processed,
                budget,
            ) {
                yielded_slice = true;
                break;
            }
            let fresh = self.store().snapshot();
            let Some(after_ms) = unused_after_ms(&fresh.settings) else {
                break;
            };
            let Some(listed) = fresh.tab(tab.as_str()).filter(|t| t.page.has_page()) else {
                continue;
            };
            let engine_tab = {
                let bridge = self.bridge.lock();
                let Some(id) = bridge.tabs.by_left(&tab) else {
                    continue;
                };
                if !is_awake_engine_tab(&bridge, &fresh, &tab) {
                    continue;
                }
                *id
            };
            let fresh_shown = self.shown_family(&fresh);
            let recheck = unused_tabs_to_sleep(
                &[self.unused_facts(&fresh, listed, &fresh_shown, now)],
                now,
                after_ms,
            );
            if recheck.sleep.is_empty() {
                if let Some((_, veto)) = recheck.vetoed.first() {
                    self.bridge
                        .lock()
                        .lifecycle
                        .note_veto(&tab, *veto, consent.as_ref());
                }
                continue;
            }
            processed += 1;
            let seconds = after_ms as f64 / 1000.0;
            let answer = engine
                .sleep_if_unused(engine_tab, seconds)
                .or_else(|_| engine.sleep_if_hidden(engine_tab, seconds));
            let Ok(kept_by) = answer else {
                self.bridge
                    .lock()
                    .lifecycle
                    .unused_ask_again_at
                    .insert(tab, now);
                continue;
            };
            let past_soft_keeps = slept_past_soft_keeps(&kept_by);
            if !kept_by.is_empty() && !past_soft_keeps {
                let mut bridge = self.bridge.lock();
                let book = &mut bridge.lifecycle;
                match engine_veto(&kept_by) {
                    Some(SleepVeto::RecentlySeen) => {
                        book.seen_at.insert(tab, now);
                    }
                    veto => {
                        if let Some(veto) = veto {
                            book.note_veto(&tab, veto, consent.as_ref());
                        }
                        book.unused_ask_again_at.insert(tab, now + ASK_AGAIN_MS);
                    }
                }
                continue;
            }
            {
                let mut bridge = self.bridge.lock();
                bridge.lifecycle.unused_ask_again_at.remove(&tab);
                bridge.runtime_mut(&tab).applied_mut().asleep = true;
            }
            self.suspend_media_for_discard(&tab);
            let counted = |field| ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
            counted("tabs_slept_unused");
            if listed.is_pinned() {
                counted("pinned_tabs_slept_unused");
            }
            if past_soft_keeps {
                counted("tabs_slept_unused_past_soft_keeps");
            }
            log::debug!("{tab} slept: unused longer than Sleep tabs unused for");
            slept.push(tab);
        }
        if !slept.is_empty() {
            self.dispatch_quietly(Action::SleepTabs {
                tabs: slept.clone(),
            });
            self.schedule_memory_trim();
        }
        if yielded_slice {
            self.schedule_unused_sweep_continuation(now, budget.saturating_sub(processed), consent);
        }
        slept
    }

    pub(crate) fn tab_in_use(&self, tab: &Tab) -> bool {
        let bridge = self.bridge.lock();
        tab.live.audible
            || bridge
                .media
                .book
                .sessions
                .get(&tab.id)
                .is_some_and(|session| session.now.is_playing())
            || bridge.media.book.pip_open.contains(&tab.id)
            || bridge.runtime(&tab.id).capturing()
    }

    pub(crate) fn sleep_when_asked(
        &self,
        listed: &Tab,
        engine_tab: EngineTabId,
        engine: &std::sync::Arc<dyn BrowserEngine>,
    ) -> bool {
        let mut past_automatic = false;
        let kept_by: Option<&'static str> = if self.tab_in_use(listed) {
            Some("playingOrSharing")
        } else {
            match engine.sleep_if_hidden(engine_tab, 0.0) {
                Ok(kept_by) if kept_by.is_empty() => None,
                Ok(kept_by) if only_automatic_protections(&kept_by) => {
                    past_automatic = engine.discard(engine_tab).unwrap_or(false);
                    (!past_automatic).then_some("other")
                }
                Ok(kept_by) => Some(kept_awake_reason(&kept_by)),
                Err(_) => Some("noPage"),
            }
        };
        let slept = kept_by.is_none();
        let from_menu = self
            .bridge
            .lock()
            .lifecycle
            .take_menu_sleep(&listed.id, ardia_state::store::now_ms());
        if let MenuSleepConsent::Recorded(consent) = from_menu {
            if let Some(reason) = kept_by {
                ardia_telemetry::counts::add_for(consent.as_ref(), "menu_sleeps_kept_awake", 1);
                note_menu_sleep_kept_reason(consent.as_ref(), reason);
            }
            if past_automatic {
                ardia_telemetry::counts::add_for(consent.as_ref(), "menu_sleeps_past_automatic", 1);
            }
        }
        if slept {
            self.suspend_media_for_discard(&listed.id);
        } else {
            log::info!("{} stays awake: it's busy", listed.id);
            self.mark_page_awake(listed);
        }
        slept
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::memory_pressure::TrimPendingGuard;
    use super::*;
    use ardia_state::model::TabPage;
    use ardia_state::{ProfileId, WindowId};

    fn system(gib: u64) -> SystemState {
        SystemState {
            physical_memory: gib << 30,
            ..SystemState::default()
        }
    }

    fn facts(id: &str, seen: Millis) -> TabSleepFacts {
        TabSleepFacts {
            id: TabId::new(id),
            sleepable: true,
            shown: false,
            last_seen_at: seen,
            switches: 0,
            audible: false,
            last_audible_at: 0,
            call: false,
            picture_in_picture: false,
            loading: false,
            ask_again_at: 0,
            cli_session: false,
            reopened_soon: false,
        }
    }

    #[test]
    fn memory_saver_keeps_as_many_tabs_as_the_old_app() {
        let mut settings = Settings::default();
        let rules = sleep_rules(&settings, Some(&system(16))).unwrap();
        assert_eq!(
            (rules.tabs, rules.hidden_ms, rules.every_ms),
            (8, 20 * MINUTE_MS, MINUTE_MS)
        );
        settings.memory_saver_mode = MemorySaverMode::Maximum;
        let tight = SystemState {
            memory_pressure: MemoryPressure::Critical,
            ..system(8)
        };
        let rules = sleep_rules(&settings, Some(&tight)).unwrap();
        assert_eq!(
            (rules.tabs, rules.hidden_ms, rules.every_ms),
            (4, 2 * MINUTE_MS, 10_000)
        );
        settings.memory_saver = false;
        assert!(sleep_rules(&settings, Some(&system(8))).is_none());
    }

    #[test]
    fn the_oldest_unseen_tabs_over_the_budget_sleep_first() {
        let rules = SleepRules {
            tabs: 2,
            hidden_ms: 60 * MINUTE_MS,
            pressure: MemoryPressure::Normal,
            per_tick: 4,
            every_ms: MINUTE_MS,
        };
        let now = 1_000 * MINUTE_MS;
        let mut playing = facts("playing", now - 500 * MINUTE_MS);
        playing.audible = true;
        let awake = vec![
            facts("fresh", now - MINUTE_MS),
            facts("old", now - 300 * MINUTE_MS),
            facts("older", now - 400 * MINUTE_MS),
            playing,
            facts("recent", now - 2 * MINUTE_MS),
        ];
        let plan = tabs_to_sleep(&awake, now, &rules);
        assert_eq!(plan.sleep, vec![TabId::new("older"), TabId::new("old")]);
        assert_eq!(
            plan.vetoed,
            vec![(TabId::new("playing"), SleepVeto::Audible)]
        );
    }

    #[test]
    fn engine_answers_pick_the_strongest_reason() {
        assert_eq!(engine_veto(&[]), None);
        assert_eq!(engine_veto(&[7, 5]), Some(SleepVeto::Audible));
        assert_eq!(engine_veto(&[7]), Some(SleepVeto::RecentlySeen));
        assert_eq!(engine_veto(&[999]), Some(SleepVeto::Other));
        assert_eq!(engine_veto(&[7, 104]), Some(SleepVeto::LiveConnection));
        assert_eq!(engine_veto(&[13, 25, 104]), Some(SleepVeto::LiveConnection));
        assert!(only_automatic_protections(&[6, 7, 101]));
        assert!(!only_automatic_protections(&[104]));
        assert!(!only_automatic_protections(&[13, 104]));
        assert!(!only_automatic_protections(&[7, 5]));
        assert!(!only_automatic_protections(&[]));
    }

    #[test]
    fn battery_saver_follows_the_setting_and_holds_low_battery() {
        let unplugged = SystemState {
            on_battery: true,
            battery_level: Some(0.19),
            ..system(16)
        };
        assert_eq!(
            battery_saver_wanted(BatterySaverWhen::LowBattery, Some(&unplugged), false),
            (true, true)
        );
        let charged = SystemState {
            battery_level: Some(0.5),
            ..unplugged
        };
        assert_eq!(
            battery_saver_wanted(BatterySaverWhen::LowBattery, Some(&charged), true),
            (true, true)
        );
        assert_eq!(
            battery_saver_wanted(BatterySaverWhen::LowBattery, Some(&charged), false),
            (false, false)
        );
        assert_eq!(
            battery_saver_wanted(BatterySaverWhen::Unplugged, Some(&charged), false),
            (true, false)
        );
        assert_eq!(
            battery_saver_wanted(BatterySaverWhen::Never, Some(&unplugged), true),
            (false, false)
        );
        assert_eq!(
            battery_saver_wanted(BatterySaverWhen::LowBattery, None, true),
            (false, false)
        );
    }

    #[test]
    fn battery_saver_reply_counter_records_mismatched_active_state_as_a_failure() {
        assert_eq!(
            battery_saver_reply_counter::<&str>(true, &Ok(json!({ "active": true }))),
            Some("battery_saver_on")
        );
        assert_eq!(
            battery_saver_reply_counter::<&str>(true, &Ok(json!({ "active": false }))),
            Some("battery_saver_switch_failed")
        );
        assert_eq!(
            battery_saver_reply_counter::<&str>(true, &Ok(json!({}))),
            Some("battery_saver_switch_failed")
        );
        assert_eq!(
            battery_saver_reply_counter::<&str>(false, &Ok(json!({ "active": false }))),
            None
        );
        assert_eq!(
            battery_saver_reply_counter::<&str>(false, &Ok(json!({ "active": true }))),
            Some("battery_saver_switch_failed")
        );
        assert_eq!(
            battery_saver_reply_counter::<&str>(false, &Ok(json!({}))),
            Some("battery_saver_switch_failed")
        );
        assert_eq!(
            battery_saver_reply_counter(true, &Err("engine error")),
            Some("battery_saver_switch_failed")
        );
        assert_eq!(
            battery_saver_reply_counter(false, &Err("engine error")),
            Some("battery_saver_switch_failed")
        );
    }

    #[test]
    fn recent_tabs_reload_by_memory_like_the_old_app() {
        assert_eq!(recent_reload_count(&system(48)), 4);
        assert_eq!(recent_reload_count(&system(24)), 3);
        assert_eq!(recent_reload_count(&system(8)), 1);
        assert_eq!(recent_reload_count(&system(4)), 0);
        let unplugged = SystemState {
            on_battery: true,
            ..system(48)
        };
        assert_eq!(recent_reload_count(&unplugged), 0);
    }

    #[test]
    fn a_new_tab_shown_at_launch_gets_no_page_until_it_is_shown_again() {
        let start = Instant::now();
        let mut book = LifecycleBook::default();
        book.boot(start);
        let tab = TabId::new("new");
        book.begin_pass();
        assert_eq!(book.new_tab_prewarm(&tab, true, start), NewTabPrewarm::Hold);
        book.end_pass();
        let later = start + Duration::from_secs(5);
        book.begin_pass();
        assert_eq!(book.new_tab_prewarm(&tab, true, later), NewTabPrewarm::Hold);
        book.end_pass();
        book.begin_pass();
        book.end_pass();
        book.begin_pass();
        assert_eq!(
            book.new_tab_prewarm(&tab, true, later),
            NewTabPrewarm::Wait(NEW_TAB_PREWARM_DELAY)
        );
        book.end_pass();
        book.begin_pass();
        assert_eq!(
            book.new_tab_prewarm(&tab, true, later + NEW_TAB_PREWARM_DELAY),
            NewTabPrewarm::Open
        );
        assert_eq!(
            book.new_tab_prewarm(&TabId::new("split"), false, later),
            NewTabPrewarm::Hold
        );
    }

    #[test]
    fn a_blank_tab_gets_no_prewarmed_page_while_new_tab_opens_the_bar() {
        let tab = TabId::new("blank");
        let mut state = BrowserState::default();
        assert!(new_tab_prewarms(&state, WindowKind::Main, &tab));
        std::sync::Arc::make_mut(&mut state.settings).minimalism_mode = true;
        assert!(
            !new_tab_prewarms(&state, WindowKind::Main, &tab),
            "minimalism makes ⌘T open the bar, so a blank tab stays an empty card"
        );
        let settings = std::sync::Arc::make_mut(&mut state.settings);
        settings.minimalism_mode = false;
        settings.new_tab_opens = NewTabOpens::CommandBar;
        assert!(!new_tab_prewarms(&state, WindowKind::Main, &tab));
    }

    #[test]
    fn only_loaded_web_pages_stay_loaded_while_hidden() {
        let tab = |url: &str, page: TabPage| {
            let mut t = Tab::new(
                TabId::new("t"),
                WindowId::new("w"),
                ProfileId::new("p"),
                url,
                0,
            );
            t.page = page;
            t
        };
        assert!(keeps_hidden_page(&tab(
            "https://a.example/",
            TabPage::LOADED
        )));
        assert!(!keeps_hidden_page(&tab(
            "https://a.example/",
            TabPage::IDLE
        )));
        assert!(!keeps_hidden_page(&tab(
            "https://a.example/",
            TabPage::ASLEEP
        )));
        assert!(!keeps_hidden_page(&tab("ardia://history", TabPage::LOADED)));
        assert!(!keeps_hidden_page(&tab("", TabPage::LOADED)));
        let mut peek = tab("https://a.example/", TabPage::LOADED);
        peek.live.peek = true;
        assert!(!keeps_hidden_page(&peek));
    }

    #[test]
    fn switches_count_each_time_a_tab_comes_to_the_front() {
        let mut book = LifecycleBook::default();
        let window = WindowId::new("w");
        let (a, b) = (TabId::new("a"), TabId::new("b"));
        book.note_front(&window, &a);
        book.note_front(&window, &a);
        book.note_front(&window, &b);
        book.note_front(&window, &a);
        assert_eq!(book.switches.get(&a), Some(&2));
        assert_eq!(book.switches.get(&b), Some(&1));
    }

    #[test]
    fn delayed_reloads_recheck_power_pressure_and_launch_settings() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        let app = &world.app;
        let mut state = (*app.store().snapshot()).clone();
        let listed = Arc::make_mut(Arc::make_mut(&mut state.tabs).get_mut(tab).unwrap());
        listed.page = TabPage::IDLE;
        listed.last_active_at = ardia_state::store::now_ms();
        let settings = Arc::make_mut(&mut state.settings);
        settings.restore_session = true;
        settings.restore_tabs_unloaded = true;
        app.store().replace(state.clone());
        let try_reload = |system, index| {
            app.bridge.lock().lifecycle.system = Some(system);
            app.wake_restored_tab(tab, index);
            app.store()
                .snapshot()
                .tab(tab.as_str())
                .unwrap()
                .page
                .kind
                .clone()
        };
        assert_eq!(try_reload(system(48), 0), PageKind::Idle);
        Arc::make_mut(&mut state.settings).restore_tabs_unloaded = false;
        app.store().replace(state);
        for busy in [
            SystemState {
                on_battery: true,
                ..system(48)
            },
            SystemState {
                memory_pressure: MemoryPressure::Warning,
                ..system(48)
            },
            SystemState {
                low_power_mode: true,
                ..system(48)
            },
        ] {
            assert_eq!(try_reload(busy, 0), PageKind::Idle);
        }
        assert_eq!(try_reload(system(8), 1), PageKind::Idle);
        assert_eq!(try_reload(system(8), 0), PageKind::Loaded);
    }

    #[test]
    fn only_recent_lazy_web_tabs_in_the_window_profile_reload() {
        let now = 100 * RECENT_TABS_WITHIN_MS;
        let window = WindowId::new("w");
        let profile = ProfileId::new("p");
        let other = ProfileId::new("o");
        let tab = |id: &str, url: &str, at: Millis, profile: &ProfileId, page: TabPage| {
            let mut t = Tab::new(TabId::new(id), window.clone(), profile.clone(), url, at);
            t.last_active_at = at;
            t.page = page;
            t
        };
        let tabs = [
            tab(
                "newest",
                "https://a.example/",
                now - 10,
                &profile,
                TabPage::IDLE,
            ),
            tab(
                "asleep",
                "https://b.example/",
                now - 5,
                &profile,
                TabPage::ASLEEP,
            ),
            tab(
                "loaded",
                "https://c.example/",
                now - 5,
                &profile,
                TabPage::LOADED,
            ),
            tab(
                "other",
                "https://d.example/",
                now - 5,
                &other,
                TabPage::IDLE,
            ),
            tab(
                "stale",
                "https://e.example/",
                now - RECENT_TABS_WITHIN_MS - 1,
                &profile,
                TabPage::IDLE,
            ),
            tab(
                "internal",
                "ardia://history",
                now - 1,
                &profile,
                TabPage::IDLE,
            ),
            tab("empty", "", now - 1, &profile, TabPage::IDLE),
            tab(
                "copied",
                "https://copy.example/",
                now,
                &profile,
                TabPage::IDLE,
            ),
            tab(
                "file",
                "file:///tmp/document",
                now - 1,
                &profile,
                TabPage::IDLE,
            ),
            tab(
                "extension",
                "chrome-extension://id/page",
                now - 1,
                &profile,
                TabPage::IDLE,
            ),
            tab(
                "restore",
                "https://restore.example/",
                now - 1,
                &profile,
                TabPage::from_value(&json!({"kind":"idle","wake":"restore:tab-1"})),
            ),
            tab(
                "second",
                "https://f.example/",
                now - 20,
                &profile,
                TabPage::IDLE,
            ),
            tab(
                "shown",
                "https://g.example/",
                now - 1,
                &profile,
                TabPage::IDLE,
            ),
        ];
        let mut state = BrowserState::default();
        let mut listed = BrowserWindow::new(window.clone(), WindowKind::Main, profile, 0);
        listed.tab_ids = tabs.iter().map(|t| t.id.clone()).collect();
        std::sync::Arc::make_mut(&mut state.windows)
            .insert(window.clone(), std::sync::Arc::new(listed));
        std::sync::Arc::make_mut(&mut state.tabs).extend(
            tabs.into_iter()
                .map(|t| (t.id.clone(), std::sync::Arc::new(t))),
        );
        let shown = HashSet::from([TabId::new("shown")]);
        assert!(recent_tabs_to_reload(&state, &shown, 0, now).is_empty());
        assert_eq!(
            recent_tabs_to_reload(&state, &shown, 4, now),
            vec![TabId::new("newest"), TabId::new("second")]
        );
        assert_eq!(
            recent_tabs_to_reload(&state, &shown, 1, now),
            vec![TabId::new("newest")]
        );
        let mut tied = state.clone();
        let tabs = Arc::make_mut(&mut tied.tabs);
        Arc::make_mut(tabs.get_mut("second").unwrap()).last_active_at = now - 10;
        assert_eq!(
            recent_tabs_to_reload(&tied, &shown, 1, now),
            vec![TabId::new("newest")]
        );
        Arc::make_mut(Arc::make_mut(&mut tied.tabs).get_mut("second").unwrap()).last_active_at =
            now;
        assert_eq!(
            recent_tabs_to_reload(&tied, &shown, 1, now),
            vec![TabId::new("second")]
        );
        std::sync::Arc::make_mut(&mut state.settings).restore_tabs_unloaded = true;
        assert!(
            recent_tabs_to_reload(&state, &shown, 4, now).is_empty(),
            "Keep tabs unloaded wakes no restored tab behind the user's back"
        );
        std::sync::Arc::make_mut(&mut state.settings).restore_session = false;
        assert_eq!(
            recent_tabs_to_reload(&state, &shown, 1, now),
            vec![TabId::new("newest")]
        );
    }

    #[test]
    fn the_budget_stops_at_each_modes_ceiling_so_a_big_mac_no_longer_keeps_a_tab_per_gib() {
        let tabs = |mode: MemorySaverMode, gib: u64| {
            let settings = Settings {
                memory_saver_mode: mode,
                ..Settings::default()
            };
            sleep_rules(&settings, Some(&system(gib))).unwrap().tabs
        };
        let balanced: Vec<usize> = [8, 16, 24, 32, 64, 128]
            .map(|gib| tabs(MemorySaverMode::Balanced, gib))
            .into();
        assert_eq!(balanced, vec![6, 8, 12, 14, 14, 14]);
        let moderate: Vec<usize> = [8, 16, 24, 32, 64]
            .map(|gib| tabs(MemorySaverMode::Moderate, gib))
            .into();
        assert_eq!(moderate, vec![12, 16, 24, 24, 24]);
        let maximum: Vec<usize> = [8, 16, 24, 32, 64]
            .map(|gib| tabs(MemorySaverMode::Maximum, gib))
            .into();
        assert_eq!(maximum, vec![4, 4, 6, 8, 8]);
    }

    #[test]
    fn a_tab_reopened_soon_after_the_budget_slept_it_is_kept_at_normal_pressure_only() {
        let now = 1_000 * MINUTE_MS;
        let normal = SleepRules {
            tabs: 2,
            hidden_ms: 30 * MINUTE_MS,
            pressure: MemoryPressure::Normal,
            per_tick: 4,
            every_ms: MINUTE_MS,
        };
        let reopened = TabSleepFacts {
            reopened_soon: true,
            ..facts("a", now - 120 * MINUTE_MS)
        };
        assert_eq!(
            sleep_veto(&reopened, now, &normal),
            Some(SleepVeto::ReopenedSoon)
        );
        let warning = SleepRules {
            pressure: MemoryPressure::Warning,
            hidden_ms: 5 * MINUTE_MS,
            ..normal
        };
        assert_eq!(sleep_veto(&reopened, now, &warning), None);
        let held = TabSleepFacts {
            cli_session: true,
            ..facts("b", now - 120 * MINUTE_MS)
        };
        assert_eq!(sleep_veto(&held, now, &normal), Some(SleepVeto::CliSession));
        let plan = tabs_to_sleep(
            &[
                reopened,
                facts("b", now - 90 * MINUTE_MS),
                facts("c", now - 60 * MINUTE_MS),
            ],
            now,
            &normal,
        );
        assert_eq!(plan.sleep, Vec::<TabId>::new());
        assert_eq!(
            plan.vetoed,
            vec![(TabId::new("a"), SleepVeto::ReopenedSoon)]
        );
    }

    #[test]
    fn sleep_tabs_unused_for_picks_every_tab_hidden_that_long_oldest_first_whatever_the_budget() {
        let now = 1_000 * MINUTE_MS;
        let mut old = facts("old", now - 300 * MINUTE_MS);
        old.switches = FREQUENT_SWITCHES;
        old.reopened_soon = true;
        let mut loud = facts("loud", now - 400 * MINUTE_MS);
        loud.audible = true;
        let mut shown = facts("shown", now - 500 * MINUTE_MS);
        shown.shown = true;
        let tabs = vec![
            facts("young", now - 30 * MINUTE_MS),
            old,
            facts("mid", now - 200 * MINUTE_MS),
            loud,
            shown,
        ];
        let plan = unused_tabs_to_sleep(&tabs, now, 120 * MINUTE_MS);
        assert_eq!(plan.sleep, vec![TabId::new("old"), TabId::new("mid")]);
        assert_eq!(
            plan.vetoed,
            vec![
                (TabId::new("shown"), SleepVeto::Shown),
                (TabId::new("loud"), SleepVeto::Audible)
            ]
        );
        assert!(
            unused_tabs_to_sleep(&tabs, now, 600 * MINUTE_MS)
                .sleep
                .is_empty()
        );
        let kept = TabSleepFacts {
            ask_again_at: now + 1,
            ..facts("t", now - 300 * MINUTE_MS)
        };
        assert_eq!(
            unused_tabs_to_sleep(&[kept], now, 60 * MINUTE_MS).vetoed,
            vec![(TabId::new("t"), SleepVeto::KeptRecently)]
        );
    }

    #[test]
    fn frequently_used_veto_yields_to_memory_pressure_and_extended_inactivity() {
        let now = 1_000 * MINUTE_MS;
        let normal = SleepRules {
            tabs: 0,
            hidden_ms: 60 * MINUTE_MS,
            pressure: MemoryPressure::Normal,
            per_tick: SLEEPS_PER_TICK,
            every_ms: SWEEP_EVERY_MS,
        };
        let warning = SleepRules {
            pressure: MemoryPressure::Warning,
            hidden_ms: 5 * MINUTE_MS,
            ..normal
        };
        let mut frequent_recent = facts("recent", now - 90 * MINUTE_MS);
        frequent_recent.switches = FREQUENT_SWITCHES;
        assert_eq!(
            sleep_veto(&frequent_recent, now, &normal),
            Some(SleepVeto::FrequentlyUsed)
        );
        assert_eq!(
            sleep_veto(&frequent_recent, now, &warning),
            None,
            "memory pressure must sleep frequently used hidden tabs instead of pinning RAM"
        );
        let mut frequent_stale = facts("stale", now - 250 * MINUTE_MS);
        frequent_stale.switches = FREQUENT_SWITCHES;
        assert_eq!(
            sleep_veto(&frequent_stale, now, &normal),
            None,
            "extended inactivity must expire the frequent-use veto"
        );
    }

    #[test]
    fn the_unused_wait_follows_the_setting_and_memory_saver_and_only_code_200_is_past_soft_keeps() {
        use ardia_state::settings::SleepUnusedTabsAfter as After;
        let wait = |after: After, on: bool| {
            unused_after_ms(&Settings {
                sleep_unused_tabs_after: after,
                memory_saver: on,
                ..Settings::default()
            })
        };
        let waits: Vec<Option<Millis>> = [
            After::Never,
            After::OneHour,
            After::FourHours,
            After::TwelveHours,
            After::OneDay,
        ]
        .map(|after| wait(after, true))
        .into();
        assert_eq!(
            waits,
            vec![
                None,
                Some(60 * MINUTE_MS),
                Some(240 * MINUTE_MS),
                Some(720 * MINUTE_MS),
                Some(1440 * MINUTE_MS)
            ]
        );
        assert_eq!(wait(After::OneHour, false), None);
        assert!(slept_past_soft_keeps(&[200]));
        for kept in [&[][..], &[13], &[25, 23, 13], &[200, 26], &[-1]] {
            assert!(!slept_past_soft_keeps(kept), "{kept:?}");
        }
    }

    #[test]
    fn the_unused_sweep_runs_on_its_own_five_minute_grid_and_stops_at_never() {
        let mut book = LifecycleBook::default();
        let start = 1_000 * UNUSED_SWEEP_MS + 10;
        assert!(!book.unused_sweep_due(true, start));
        assert!(!book.unused_sweep_due(true, start + UNUSED_SWEEP_MS - 20));
        assert!(book.unused_sweep_due(true, start + UNUSED_SWEEP_MS));
        assert!(!book.unused_sweep_due(true, start + UNUSED_SWEEP_MS + 5_000));
        assert!(!book.unused_sweep_due(false, start + 3 * UNUSED_SWEEP_MS));
        assert!(!book.unused_sweep_due(true, start + 3 * UNUSED_SWEEP_MS));
        assert!(book.unused_sweep_due(true, start + 4 * UNUSED_SWEEP_MS));
    }

    pub(crate) struct World {
        pub(crate) engine: std::sync::Arc<ardia_engine::MockBrowserEngine>,
        pub(crate) app: std::sync::Arc<AppCoordinator>,
        pub(crate) front: TabId,
        pub(crate) hidden: Vec<TabId>,
    }

    impl World {
        pub(crate) fn new(count: usize) -> World {
            use ardia_state::BrowserStore;
            use ardia_state::actions::NewTab;
            use ardia_state::ids::IdGen;
            use ardia_state::persistence::session::{LoadOptions, SessionData};
            let store = std::sync::Arc::new(BrowserStore::in_memory(
                BrowserState::from_session(
                    SessionData::fresh(LoadOptions::default()),
                    ardia_state::store::now_ms(),
                ),
                IdGen::with_launch("b5"),
            ));
            let engine = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
            let shared: std::sync::Arc<dyn BrowserEngine> = engine.clone();
            let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
            app.start();
            let window = app.store().snapshot().window_order[0].clone();
            app.dispatch_quietly(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some("https://front.example/".into()),
                    ..NewTab::default()
                },
            });
            let mut hidden = Vec::new();
            for index in 0..count {
                let url = format!("https://hidden-{index}.example/");
                app.dispatch_quietly(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url.clone()),
                        background: true,
                        ..NewTab::default()
                    },
                });
                let id = app
                    .store()
                    .snapshot()
                    .tabs
                    .values()
                    .find(|tab| tab.url == url)
                    .map(|tab| tab.id.clone())
                    .expect("the hidden tab");
                hidden.push(id);
            }
            let world = World {
                front: app
                    .store()
                    .snapshot()
                    .window(window.as_str())
                    .and_then(|w| w.active_tab().cloned())
                    .expect("a front tab"),
                engine,
                app,
                hidden,
            };
            world.pump();
            {
                let mut bridge = world.app.bridge.lock();
                bridge.lifecycle.system = Some(SystemState {
                    physical_memory: 16 << 30,
                    ..SystemState::default()
                });
                bridge.lifecycle.battery_saver = Some(false);
                bridge.lifecycle.last_ui_interaction = None;
            }
            for tab in &world.hidden {
                assert!(world.app.engine_tab(tab).is_some(), "{tab} has its page");
            }
            world
        }

        pub(crate) fn pump(&self) {
            for _ in 0..12 {
                if self.app.pump().rounds == 0 {
                    break;
                }
            }
        }

        pub(crate) fn engine_tab(&self, tab: &TabId) -> EngineTabId {
            self.app.engine_tab(tab).expect("an engine tab")
        }

        fn unused_after(&self, value: &str) {
            self.app.dispatch_quietly(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("sleepUnusedTabsAfter", value),
                from_sync: false,
            });
        }

        fn seen(&self, tab: &TabId, at: Millis) {
            self.app
                .bridge
                .lock()
                .lifecycle
                .seen_at
                .insert(tab.clone(), at);
        }

        fn asleep(&self, tab: &TabId) -> bool {
            self.app
                .store()
                .snapshot()
                .tab(tab.as_str())
                .is_some_and(|t| t.page.is_asleep())
        }

        fn activate(&self, tab: &TabId) {
            self.app
                .dispatch_quietly(Action::ActivateTab { tab: tab.clone() });
            self.pump();
        }

        fn unused_asks(&self) -> Vec<(EngineTabId, f64)> {
            self.engine
                .take_calls()
                .into_iter()
                .filter_map(|call| match call {
                    ardia_engine::mock::MockCall::SleepIfUnused(tab, seconds) => {
                        Some((tab, seconds))
                    }
                    _ => None,
                })
                .collect()
        }
    }

    fn counted(consent: Option<&Consent>, field: &str) -> u64 {
        ardia_telemetry::counts::take(consent)
            .get(field)
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    fn taken(consent: Option<&Consent>) -> serde_json::Map<String, Value> {
        ardia_telemetry::counts::take(consent)
    }

    fn field(counts: &serde_json::Map<String, Value>, field: &str) -> u64 {
        counts.get(field).and_then(Value::as_u64).unwrap_or(0)
    }

    #[test]
    fn sleep_tabs_unused_for_asks_the_engine_to_check_and_sleep_each_tab_in_one_call_oldest_first_and_pinned_too()
     {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(3);
        let [pinned, busy, idle] = [&world.hidden[0], &world.hidden[1], &world.hidden[2]];
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        world.seen(pinned, now - 5 * 60 * MINUTE_MS);
        world.seen(busy, now - 4 * 60 * MINUTE_MS);
        world.seen(idle, now - 3 * 60 * MINUTE_MS);
        world.app.dispatch_quietly(Action::SetPin {
            tab: pinned.clone(),
            pin: Some(ardia_state::model::TabPin::Row),
        });
        world.pump();
        world
            .engine
            .set_soft_keeps(world.engine_tab(pinned), vec![23, 13]);
        world
            .engine
            .simulate_capture(world.engine_tab(busy), true)
            .expect("capture");
        world.pump();
        world.engine.take_calls();
        taken(consent.as_ref());
        world.unused_after("never");
        assert!(
            world.app.sleep_unused_tabs(now).is_empty(),
            "Never asks nothing"
        );
        assert!(world.unused_asks().is_empty());
        world.unused_after("1h");
        let slept = world.app.sleep_unused_tabs(now);
        assert_eq!(slept, vec![pinned.clone(), idle.clone()]);
        assert_eq!(
            world.unused_asks(),
            vec![
                (world.engine_tab(pinned), 3600.0),
                (world.engine_tab(idle), 3600.0)
            ],
            "oldest first, the call kept out by the app, and the engine checks the same wait"
        );
        assert!(world.asleep(pinned) && world.asleep(idle) && !world.asleep(busy));
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "tabs_slept_unused"), 2);
        assert_eq!(field(&counts, "pinned_tabs_slept_unused"), 1);
        assert_eq!(field(&counts, "tabs_slept_unused_past_soft_keeps"), 1);
        assert_eq!(field(&counts, "sleep_kept_call"), 1);
        world.pump();
        assert!(
            world.app.sleep_unused_tabs(now + MINUTE_MS).is_empty(),
            "a slept tab is never asked twice"
        );
        assert!(world.unused_asks().is_empty());
        assert_eq!(
            counted(consent.as_ref(), "sleep_kept_call"),
            0,
            "once per tab"
        );
        drop(started);
    }

    #[test]
    fn a_tab_a_plugin_viewport_mounts_stays_out_of_sleep_and_idle_plans_until_unmounted() {
        let world = World::new(1);
        let side = world.hidden[0].clone();
        let window = world
            .app
            .store()
            .snapshot()
            .tab(side.as_str())
            .map(|tab| tab.window_id.clone())
            .expect("the hidden tab's window");
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        world.seen(&side, now - 3 * 60 * MINUTE_MS);
        world.unused_after("1h");
        let hidden_awake = |world: &World| {
            let state = world.app.store().snapshot();
            let bridge = world.app.bridge.lock();
            AppCoordinator::has_hidden_awake_page(&bridge, &state)
        };
        assert!(hidden_awake(&world), "unmounted, the tab is hidden");

        ardia_ui::UiHost::set_mounted_viewports(&*world.app, window.clone(), vec![side.clone()]);
        world.pump();
        let state = world.app.store().snapshot();
        assert!(!shown_everywhere(&state).contains(&side));
        assert!(
            world
                .app
                .shown_or_mounted_everywhere(&state)
                .contains(&side),
            "a mounted viewport shows its tab"
        );
        assert!(
            !hidden_awake(&world),
            "the idle-profile plan sees the mounted tab as shown"
        );
        assert!(
            world.app.sleep_unused_tabs(now).is_empty(),
            "a mounted tab is never slept"
        );
        assert!(!world.asleep(&side));

        let mut foreign = HashMap::new();
        foreign.insert(WindowId::new("elsewhere"), vec![side.clone()]);
        assert!(
            !shown_or_mounted(&state, &foreign).contains(&side),
            "a window can't keep another window's tab shown"
        );

        ardia_ui::UiHost::set_mounted_viewports(&*world.app, window, Vec::new());
        world.pump();
        assert!(hidden_awake(&world), "unmounted again, the tab is hidden");
        let later = now + 2 * 60 * MINUTE_MS;
        assert_eq!(
            world.app.sleep_unused_tabs(later),
            vec![side.clone()],
            "once unmounted the tab sleeps like any hidden tab"
        );
        assert!(world.asleep(&side));
    }

    #[test]
    fn expired_unused_retries_run_before_later_arrivals() {
        let now = 1000 * MINUTE_MS;
        let mut retry = facts("retry", now - 300 * MINUTE_MS);
        retry.ask_again_at = now - MINUTE_MS;
        let waiting = facts("waiting", now - 90 * MINUTE_MS);
        let recent = facts("recent", now - 60 * MINUTE_MS);
        let plan = unused_tabs_to_sleep(&[recent, retry, waiting], now, 60 * MINUTE_MS);
        assert_eq!(plan.sleep, ["waiting", "retry", "recent"].map(TabId::new));
    }

    #[test]
    fn unused_sweeps_reach_idle_pages_behind_repeated_engine_refusals() {
        let _started = crate::telemetry::test_client::start(true);
        let world = World::new(12);
        world.unused_after("1h");
        world.engine.set_sleeps_unused_natively(false);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        for (index, tab) in world.hidden.iter().enumerate() {
            world.seen(tab, now - (200 - index as Millis) * MINUTE_MS);
            if index < 8 {
                world.engine.set_soft_keeps(world.engine_tab(tab), vec![25]);
            }
        }
        for round in 0..3 {
            let asked = &world.hidden[round * 4..round * 4 + 4];
            let expected: Vec<_> = asked
                .iter()
                .map(|id| (world.engine_tab(id), 3600.0))
                .collect();
            let slept = world
                .app
                .sleep_unused_tabs(now + round as Millis * UNUSED_SWEEP_MS);
            assert_eq!(world.unused_asks(), expected);
            assert_eq!(slept, if round == 2 { asked } else { &[] });
        }
        assert!(world.hidden[..8].iter().all(|id| !world.asleep(id)));
        let released = &world.hidden[0];
        world
            .engine
            .set_soft_keeps(world.engine_tab(released), vec![]);
        assert_eq!(
            world.app.sleep_unused_tabs(now + 3 * UNUSED_SWEEP_MS),
            vec![released.clone()]
        );
    }

    #[test]
    fn unused_sweeps_pass_tabs_that_have_lost_their_engine_page() {
        let _started = crate::telemetry::test_client::start(true);
        let world = World::new(5);
        world.unused_after("1h");
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        for (index, tab) in world.hidden.iter().enumerate() {
            world.seen(tab, now - (200 - index as Millis) * MINUTE_MS);
            if index < 4 {
                world
                    .engine
                    .remove_tab_losing_its_events(world.engine_tab(tab));
            }
        }
        assert!(world.app.sleep_unused_tabs(now).is_empty());
        assert_eq!(
            world.app.sleep_unused_tabs(now + UNUSED_SWEEP_MS),
            vec![world.hidden[4].clone()]
        );
        assert!(world.hidden[..4].iter().all(|id| !world.asleep(id)));
    }

    #[test]
    fn an_engine_without_the_unused_tab_call_is_asked_the_plain_sleep_which_never_passes_a_keep() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(2);
        let [kept, idle] = [&world.hidden[0], &world.hidden[1]];
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        world.engine.set_sleeps_unused_natively(false);
        world
            .engine
            .set_soft_keeps(world.engine_tab(kept), vec![25]);
        world.unused_after("4h");
        taken(consent.as_ref());
        assert_eq!(world.app.sleep_unused_tabs(now), vec![idle.clone()]);
        assert!(!world.asleep(kept));
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "tabs_slept_unused"), 1);
        assert_eq!(field(&counts, "tabs_slept_unused_past_soft_keeps"), 0);
        assert_eq!(field(&counts, "sleep_kept_other"), 1);
        world.engine.set_sleeps_unused_natively(true);
        assert!(
            world.app.sleep_unused_tabs(now + MINUTE_MS).is_empty(),
            "the kept tab waits ten minutes before it's asked again"
        );
        drop(started);
    }

    #[test]
    fn a_budget_refusal_for_soft_keeps_doesnt_hold_back_sleep_tabs_unused_for() {
        let _started = crate::telemetry::test_client::start(true);
        let world = World::new(2);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        for tab in &world.hidden {
            world
                .engine
                .set_soft_keeps(world.engine_tab(tab), vec![13, 25]);
        }
        let state = world.app.store().snapshot();
        let awake = world.app.awake_engine_tabs(&state);
        let rules = SleepRules {
            tabs: 1,
            hidden_ms: 30 * MINUTE_MS,
            pressure: MemoryPressure::Normal,
            per_tick: 4,
            every_ms: MINUTE_MS,
        };
        world.app.sweep(&state, &awake, &rules, now, None);
        assert!(world.hidden.iter().all(|tab| !world.asleep(tab)));
        world.unused_after("1h");
        let mut slept = world.app.sleep_unused_tabs(now + 5 * MINUTE_MS);
        slept.sort();
        let mut both = world.hidden;
        both.sort();
        assert_eq!(slept, both);
    }

    #[test]
    fn a_live_webrtc_peer_keeps_its_tab_through_the_budget_sweep_until_the_connection_closes() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(2);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        let [receiver, plain] = [&world.hidden[0], &world.hidden[1]];
        world.seen(receiver, now - 3 * 60 * MINUTE_MS);
        world.seen(plain, now - 2 * 60 * MINUTE_MS);
        world
            .engine
            .set_soft_keeps(world.engine_tab(receiver), vec![104]);
        let rules = SleepRules {
            tabs: 1,
            hidden_ms: 30 * MINUTE_MS,
            pressure: MemoryPressure::Normal,
            per_tick: 4,
            every_ms: MINUTE_MS,
        };
        let sweep = |at: Millis| {
            let state = world.app.store().snapshot();
            let awake = world.app.awake_engine_tabs(&state);
            world.app.sweep(&state, &awake, &rules, at, None);
        };
        taken(consent.as_ref());
        sweep(now);
        assert!(!world.asleep(receiver), "the live peer stays connected");
        assert!(world.asleep(plain), "an ordinary tab still sleeps");
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "sleep_kept_live_connection"), 1);
        assert_eq!(field(&counts, "sleep_kept_other"), 0);
        world
            .engine
            .set_soft_keeps(world.engine_tab(receiver), Vec::new());
        sweep(now + ASK_AGAIN_MS + MINUTE_MS);
        assert!(
            world.asleep(receiver),
            "a closed connection no longer keeps the tab awake"
        );
        drop(started);
    }

    #[test]
    fn reopen_protection_and_its_count_come_from_opening_the_tab_under_the_consent_of_its_sleep() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(2);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        let [first, second] = [&world.hidden[0], &world.hidden[1]];
        world.seen(first, now - 3 * 60 * MINUTE_MS);
        world.seen(second, now - 2 * 60 * MINUTE_MS);
        let rules = SleepRules {
            tabs: 1,
            hidden_ms: 30 * MINUTE_MS,
            pressure: MemoryPressure::Normal,
            per_tick: 4,
            every_ms: MINUTE_MS,
        };
        let sweep = |at: Millis, rules: &SleepRules| {
            let state = world.app.store().snapshot();
            let awake = world.app.awake_engine_tabs(&state);
            world.app.sweep(&state, &awake, rules, at, None);
        };
        taken(consent.as_ref());
        sweep(now, &rules);
        assert!(world.asleep(first) && world.asleep(second));
        world.pump();
        world.activate(first);
        world.activate(&world.front);
        assert!(!world.asleep(first), "opening it loaded it again");
        world.seen(first, now - 3 * 60 * MINUTE_MS);
        sweep(now + 4 * MINUTE_MS, &rules);
        assert!(
            !world.asleep(first),
            "the opened tab is kept and nobody sleeps in its place"
        );
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "tabs_slept_over_budget"), 2);
        assert_eq!(field(&counts, "tabs_slept_over_budget_reopened"), 1);
        assert_eq!(field(&counts, "sleep_kept_reopened_soon"), 1);
        let warning = SleepRules {
            pressure: MemoryPressure::Warning,
            hidden_ms: 0,
            ..rules
        };
        world.app.bridge.lock().lifecycle.last_sweep_at = None;
        sweep(now + 6 * MINUTE_MS, &warning);
        assert!(world.asleep(first), "memory pressure overrides it");
        assert_eq!(
            counted(consent.as_ref(), "tabs_slept_under_memory_warning"),
            1
        );
        drop(started);
    }

    #[test]
    fn a_reopen_is_never_counted_without_the_sleep_it_pairs_with() {
        let started = crate::telemetry::test_client::start(true);
        let world = World::new(1);
        let tab = &world.hidden[0];
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        world.seen(tab, now - 3 * 60 * MINUTE_MS);
        started
            .client
            .set_sharing(false, ardia_telemetry::SharingSource::Settings, None);
        let rules = SleepRules {
            tabs: 1,
            hidden_ms: 30 * MINUTE_MS,
            pressure: MemoryPressure::Normal,
            per_tick: 4,
            every_ms: MINUTE_MS,
        };
        let state = world.app.store().snapshot();
        let awake = world.app.awake_engine_tabs(&state);
        world.app.sweep(&state, &awake, &rules, now, None);
        assert!(world.asleep(tab), "slept while sharing is off");
        started
            .client
            .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        let on = ardia_telemetry::consent_now();
        world.pump();
        world.activate(tab);
        let counts = taken(on.as_ref());
        assert_eq!(field(&counts, "tabs_slept_over_budget"), 0);
        assert_eq!(field(&counts, "tabs_slept_over_budget_reopened"), 0);
        assert!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .reopened_soon
                .contains_key(tab),
            "the protection itself stays"
        );
        drop(started);
    }

    #[test]
    fn a_reopened_closed_tab_is_counted_once_its_page_arrives_and_whether_it_can_go_back() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(2);
        let [with_back, without_back] = [&world.hidden[0], &world.hidden[1]];
        let histories = std::collections::HashMap::from([
            (
                with_back.to_string(),
                r#"["https://before.example/","https://hidden-0.example/"]"#,
            ),
            (without_back.to_string(), r#"["https://hidden-1.example/"]"#),
        ]);
        world
            .engine
            .set_service_handler("ac_tab_restore_take", move |_, args| {
                let key = args.get("key").and_then(Value::as_str).unwrap_or_default();
                assert_eq!(args["keep"], true);
                Ok(serde_json::json!({ "state": histories.get(key).copied().unwrap_or(""), "entry": 41 }))
            });
        world
            .engine
            .set_service_handler("ac_tab_restore_forget", |_, args| {
                assert_eq!(args["entry"], 41);
                Ok(serde_json::json!({}))
            });
        let window = world
            .app
            .store()
            .snapshot()
            .tab(with_back.as_str())
            .map(|tab| tab.window_id.clone())
            .expect("a window");
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "reopened_pages"), 0, "opened, not reopened");
        for tab in [with_back, without_back] {
            world.app.dispatch_quietly(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            });
            world.pump();
        }
        for _ in 0..2 {
            world.app.dispatch_quietly(Action::ReopenClosed {
                window: Some(window.clone()),
            });
            world.pump();
            world.pump();
        }
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "reopened_pages"), 2);
        assert_eq!(field(&counts, "reopened_pages_with_back"), 1);
        let released_entries = world
            .engine
            .calls()
            .into_iter()
            .filter(|call| matches!(call, ardia_engine::mock::MockCall::Service { name, .. } if name == "ac_tab_restore_forget"))
            .count();
        assert_eq!(released_entries, 2);
        let reopened: Vec<TabId> = world
            .app
            .bridge
            .lock()
            .lifecycle
            .reopening
            .keys()
            .cloned()
            .collect();
        assert!(
            reopened.is_empty(),
            "each reopened page counts once: {reopened:?}"
        );
        drop(started);
    }

    fn reopen_with_saved_file(chromium: Option<&'static str>) -> (usize, bool, bool) {
        let world = World::new(1);
        let tab = world.hidden[0].clone();
        let dir = tempfile::tempdir().unwrap();
        world.engine.set_profile_root(dir.path().to_string_lossy());
        world.app.bridge.lock().profile_paths.clear();
        let folder = dir.path().join("Default");
        let file = crate::saved_history::history_file(&folder, &tab);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let saved = serde_json::json!({
            "version": 1,
            "state": r#"["https://before.example/","https://hidden-0.example/"]"#,
            "url": "https://hidden-0.example/",
            "generation": "g",
        });
        std::fs::write(&file, saved.to_string()).unwrap();
        let take = serde_json::json!({ "state": chromium });
        let generation = serde_json::json!({ "generation": "g" });
        let engine = &world.engine;
        engine.set_service_handler("ac_tab_restore_take", move |_, _| Ok(take.clone()));
        engine.set_service_handler("ac_tab_history_generation", move |_, _| {
            Ok(generation.clone())
        });
        let window = world.app.store().snapshot().tabs[&tab].window_id.clone();
        let (tabs, last_closes_window) = (vec![tab], false);
        world.app.dispatch_quietly(Action::CloseTabs {
            tabs,
            last_closes_window,
        });
        world.pump();
        world.app.dispatch_quietly(Action::ReopenClosed {
            window: Some(window),
        });
        world.pump();
        world.pump();
        let state = world.app.store().snapshot();
        let back = state
            .tabs
            .values()
            .find(|t| t.url.contains("hidden-0"))
            .unwrap();
        let page = world.app.engine_tab(&back.id).expect("the page came back");
        let entries = world.engine.navigation_entries(page).unwrap().len();
        let moved = crate::saved_history::history_file(&folder, &back.id).exists();
        (entries, file.exists(), moved)
    }

    #[test]
    fn a_reopened_tab_takes_chromiums_history_first_and_its_saved_file_only_without_it() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let from_file = reopen_with_saved_file(None);
        assert_eq!(
            from_file,
            (2, false, true),
            "restored from the file, which moves"
        );
        let restored = field(&taken(consent.as_ref()), "reopen_history_from_file");
        assert_eq!(restored, 1);
        let chromium = r#"["https://a.example/","https://b.example/","https://hidden-0.example/"]"#;
        let from_chromium = reopen_with_saved_file(Some(chromium));
        assert_eq!(
            from_chromium,
            (3, false, false),
            "Chromium wins; the file is removed"
        );
        let restored = field(&taken(consent.as_ref()), "reopen_history_from_file");
        assert_eq!(restored, 0);
        drop(started);
    }

    #[test]
    fn menu_sleeps_count_the_tabs_kept_awake_and_those_slept_past_automatic_protections() {
        use ardia_ui::{HostCommand, UiHost};
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(3);
        let [past, kept, plain] = [&world.hidden[0], &world.hidden[1], &world.hidden[2]];
        world
            .engine
            .set_soft_keeps(world.engine_tab(past), vec![13]);
        world.engine.set_soft_keeps(world.engine_tab(kept), vec![2]);
        taken(consent.as_ref());
        world.app.send(HostCommand::SleepTabsFromMenu(vec![
            past.clone(),
            kept.clone(),
            plain.clone(),
        ]));
        world.pump();
        assert!(world.asleep(past) && world.asleep(plain));
        assert!(!world.asleep(kept));
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "menu_sleeps_kept_awake"), 1);
        assert_eq!(field(&counts, "menu_sleeps_past_automatic"), 1);
        assert_eq!(
            counts.get("menu_sleep_kept_reason"),
            Some(&json!("other")),
            "a keep the menus can't override is reported by its kind"
        );
        world.app.dispatch_quietly(Action::SleepTabs {
            tabs: vec![kept.clone()],
        });
        world.pump();
        let counts = taken(consent.as_ref());
        assert_eq!(
            field(&counts, "menu_sleeps_kept_awake"),
            0,
            "a sleep asked outside the menus isn't a menu sleep"
        );
        assert_eq!(counts.get("menu_sleep_kept_reason"), None);
        drop(started);
    }

    #[test]
    fn a_menu_sleep_kept_awake_records_which_protection_kept_it() {
        use ardia_ui::{HostCommand, UiHost};
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(2);
        let [playing, capturing] = [&world.hidden[0], &world.hidden[1]];
        world
            .engine
            .set_soft_keeps(world.engine_tab(playing), vec![13, 5]);
        world
            .engine
            .set_soft_keeps(world.engine_tab(capturing), vec![16]);
        taken(consent.as_ref());
        world
            .app
            .send(HostCommand::SleepTabsFromMenu(vec![playing.clone()]));
        world.pump();
        assert!(!world.asleep(playing), "audio keeps the tab awake");
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "menu_sleeps_kept_awake"), 1);
        assert_eq!(counts.get("menu_sleep_kept_reason"), Some(&json!("audio")));
        world
            .app
            .send(HostCommand::SleepTabsFromMenu(vec![capturing.clone()]));
        world.pump();
        let counts = taken(consent.as_ref());
        assert_eq!(
            counts.get("menu_sleep_kept_reason"),
            Some(&json!("capturing"))
        );
        assert_eq!(
            taken(consent.as_ref()).get("menu_sleep_kept_reason"),
            None,
            "the reason goes out once"
        );
        drop(started);
    }

    #[test]
    fn kept_awake_reasons_skip_the_protections_asking_overrides() {
        assert_eq!(kept_awake_reason(&[13, 5]), "audio");
        assert_eq!(kept_awake_reason(&[-1]), "noPage");
        assert_eq!(kept_awake_reason(&[8]), "pictureInPicture");
        assert_eq!(kept_awake_reason(&[20]), "device");
        assert_eq!(kept_awake_reason(&[27]), "typedInput");
        assert_eq!(kept_awake_reason(&[24]), "devTools");
        assert_eq!(kept_awake_reason(&[13, 104]), "liveConnection");
        assert_eq!(kept_awake_reason(&[100, 2]), "other");
        assert_eq!(kept_awake_reason(&[2]), "other");
        assert_eq!(kept_awake_reason(&[]), "other");
    }

    #[test]
    fn a_pinned_tab_the_engine_slept_proactively_is_counted_by_the_old_apps_name() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(2);
        let [pinned, plain] = [&world.hidden[0], &world.hidden[1]];
        world.app.dispatch_quietly(Action::SetPin {
            tab: pinned.clone(),
            pin: Some(ardia_state::model::TabPin::Row),
        });
        world.pump();
        taken(consent.as_ref());
        for tab in [pinned, plain] {
            assert_eq!(
                world
                    .engine
                    .tab_action(world.engine_tab(tab), ardia_engine::TabAction::Discard),
                Ok(true)
            );
        }
        world.pump();
        assert!(world.asleep(pinned) && world.asleep(plain));
        assert_eq!(
            counted(consent.as_ref(), "pinned_tabs_slept_by_memory_saver"),
            1
        );
        drop(started);
    }

    #[test]
    fn a_capture_indicator_a_crashed_page_leaves_behind_is_cleared_and_counted() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(1);
        let tab = &world.hidden[0];
        let engine_tab = world.engine_tab(tab);
        world
            .engine
            .simulate_capture(engine_tab, true)
            .expect("capture");
        world.pump();
        assert!(world.app.bridge.lock().runtime(tab).media_access.is_some());
        taken(consent.as_ref());
        world
            .engine
            .simulate_renderer_crash(engine_tab)
            .expect("crash");
        world.pump();
        assert!(world.app.bridge.lock().runtime(tab).media_access.is_none());
        assert_eq!(counted(consent.as_ref(), "capture_indicators_cleared"), 1);
        world
            .engine
            .simulate_renderer_crash(engine_tab)
            .expect("crash");
        world.pump();
        assert_eq!(
            counted(consent.as_ref(), "capture_indicators_cleared"),
            0,
            "nothing was left to clear"
        );
        drop(started);
    }

    #[test]
    fn a_media_card_a_crashed_page_leaves_behind_is_cleared_and_counted() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(1);
        let tab = &world.hidden[0];
        let engine_tab = world.engine_tab(tab);
        world
            .engine
            .simulate_page_message(
                engine_tab,
                "nowPlaying",
                r#"{"title":"Song","playbackState":"playing"}"#,
                "",
                true,
            )
            .expect("now playing");
        world.pump();
        assert!(
            world
                .app
                .bridge
                .lock()
                .media
                .book
                .sessions
                .contains_key(tab)
        );
        taken(consent.as_ref());
        world
            .engine
            .simulate_renderer_crash(engine_tab)
            .expect("crash");
        world.pump();
        assert!(
            !world
                .app
                .bridge
                .lock()
                .media
                .book
                .sessions
                .contains_key(tab)
        );
        assert_eq!(counted(consent.as_ref(), "media_cards_cleared"), 1);
        world
            .engine
            .simulate_renderer_crash(engine_tab)
            .expect("crash");
        world.pump();
        assert_eq!(
            counted(consent.as_ref(), "media_cards_cleared"),
            0,
            "nothing was left to clear"
        );
        drop(started);
    }

    fn playing_events(world: &World, engine_tab: EngineTabId) {
        world.engine.emit(ardia_engine::EngineEvent::PageMessage {
            tab: engine_tab,
            message: ardia_engine::PageMessage {
                kind: "nowPlaying".into(),
                json: r#"{"title":"Song","playbackState":"playing","controllable":true}"#.into(),
                frame_id: "frame".into(),
                main_frame: true,
                origin: None,
            },
        });
        world.engine.emit(ardia_engine::EngineEvent::PipChanged {
            tab: engine_tab,
            state: ardia_engine::PipState {
                active: true,
                ..Default::default()
            },
        });
        world
            .engine
            .emit(ardia_engine::EngineEvent::MediaAccessChanged {
                tab: engine_tab,
                access: ardia_engine::MediaAccess {
                    camera: true,
                    ..Default::default()
                },
            });
        world.engine.emit(ardia_engine::EngineEvent::AudioChanged {
            tab: engine_tab,
            audible: true,
            muted: false,
        });
    }

    fn assert_media_ended(world: &World, tab: &TabId) {
        let bridge = world.app.bridge.lock();
        assert!(!bridge.media.book.sessions.contains_key(tab));
        assert!(!bridge.media.frames.contains_key(tab));
        assert!(!bridge.media.book.pip_open.contains(tab));
        assert!(!bridge.media.pip_kinds.contains_key(tab));
        assert!(bridge.runtime(tab).media_access.is_none());
        drop(bridge);
        assert!(
            world
                .app
                .store()
                .snapshot()
                .tab(tab.as_str())
                .is_none_or(|listed| !listed.live.audible)
        );
    }

    #[test]
    fn closing_a_playing_pin_clears_media_and_drops_reports_from_its_old_page() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        world.app.dispatch_quietly(Action::SetPin {
            tab: tab.clone(),
            pin: Some(ardia_state::model::TabPin::Row),
        });
        world.pump();
        let engine_tab = world.engine_tab(tab);
        playing_events(&world, engine_tab);
        world.pump();
        let window = world.app.window_of(tab).unwrap();
        let profile = world.app.store().snapshot().tabs[tab].profile_id.clone();
        assert_eq!(
            world.app.sidebar_player_for(&window, &profile).as_ref(),
            Some(tab)
        );
        world
            .app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            })
            .unwrap();
        assert!(world.asleep(tab));
        assert_media_ended(&world, tab);
        assert_eq!(world.app.sidebar_player_for(&window, &profile), None);

        playing_events(&world, engine_tab);
        world.pump();
        assert_media_ended(&world, tab);
    }

    #[test]
    fn a_discarded_page_cannot_restore_media_through_its_still_bound_engine_tab() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        let engine_tab = world.engine_tab(tab);
        playing_events(&world, engine_tab);
        world.pump();
        assert!(world.app.media_session_of(tab).is_some());
        assert!(world.engine.discard(engine_tab).unwrap());
        playing_events(&world, engine_tab);
        world.pump();
        assert!(world.asleep(tab));
        assert_eq!(world.app.engine_tab(tab), Some(engine_tab));
        assert_media_ended(&world, tab);
    }

    #[test]
    fn nightly3_reports_from_before_wake_cannot_repopulate_media_after_activation() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        let engine_tab = world.engine_tab(tab);
        assert!(world.engine.discard(engine_tab).unwrap());
        world.pump();
        playing_events(&world, engine_tab);
        world
            .app
            .dispatch_action(Action::ActivateTab { tab: tab.clone() })
            .unwrap();
        assert_eq!(world.app.engine_tab(tab), Some(engine_tab));
        world.pump();
        assert_media_ended(&world, tab);

        playing_events(&world, engine_tab);
        world.pump();
        assert!(world.app.media_session_of(tab).is_some());
        assert!(world.app.store().snapshot().tabs[tab].live.audible);
    }

    #[test]
    fn losing_the_wake_event_requests_a_fresh_media_report_from_the_resumed_frame() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        let live = world.engine_tab(tab);
        assert!(world.engine.discard(live).unwrap());
        world.pump();
        assert!(world.asleep(tab));
        world
            .engine
            .tab_command(live, ardia_engine::TabCommand::LoadIfNeeded)
            .unwrap();
        overflow_engine_feed(&world);

        let report = resumed_frame_media(live);
        world.engine.emit(report.clone());
        world.pump();

        assert!(!world.asleep(tab));
        assert!(
            world
                .engine
                .page_calls(live)
                .iter()
                .any(|(kind, frame, json)| {
                    kind == "media"
                        && frame == "resumed-frame"
                        && serde_json::from_str::<Value>(json)
                            .is_ok_and(|data| data["action"] == "report")
                })
        );
        world.engine.emit(report);
        world.pump();
        assert!(world.app.media_session_of(tab).is_some());
    }

    #[test]
    fn the_first_subframe_report_after_an_overflow_drain_can_show_the_media_card() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        let live = world.engine_tab(tab);
        assert!(world.engine.discard(live).unwrap());
        world.pump();
        assert!(world.asleep(tab));
        world
            .engine
            .tab_command(live, ardia_engine::TabCommand::LoadIfNeeded)
            .unwrap();
        overflow_engine_feed(&world);

        let overflow = world.app.feed.take_counted();
        assert!(overflow.first().is_some_and(|event| matches!(
            event.get(),
            ardia_engine::EngineEvent::EventsDropped { resync: true, .. }
        )));
        world.app.apply_counted_events(overflow);
        world.engine.emit(resumed_frame_media(live));
        world.pump();

        assert!(world.app.media_session_of(tab).is_some());
    }

    fn resumed_frame_media(live: EngineTabId) -> ardia_engine::EngineEvent {
        ardia_engine::EngineEvent::PageMessage {
            tab: live,
            message: ardia_engine::PageMessage {
                kind: "nowPlaying".into(),
                json: r#"{"title":"Resumed","playbackState":"playing","controllable":true}"#.into(),
                frame_id: "resumed-frame".into(),
                main_frame: false,
                origin: None,
            },
        }
    }

    fn overflow_engine_feed(world: &World) {
        for n in 0..(ardia_engine::DEFAULT_EVENT_CAPACITY as u64 * 4 + 1) {
            world.engine.emit(ardia_engine::EngineEvent::TabWillClose {
                tab: EngineTabId::from_raw(10_000_000 + n).unwrap(),
            });
        }
    }

    #[test]
    fn a_hard_overflow_cannot_let_a_retired_page_displace_paused_media() {
        assert_media_survives_overflow(true);
    }

    #[test]
    fn a_pending_discard_after_overflow_retires_its_earlier_reports() {
        assert_media_survives_overflow(false);
    }

    fn assert_media_survives_overflow(discard_seen: bool) {
        let world = World::new(2);
        let [paused, retired] = [&world.hidden[0], &world.hidden[1]];
        let retired_engine = world.engine_tab(retired);
        world.engine.emit(ardia_engine::EngineEvent::PageMessage {
            tab: world.engine_tab(paused),
            message: ardia_engine::PageMessage {
                kind: "nowPlaying".into(),
                json: r#"{"title":"Paused","playbackState":"paused","controllable":true}"#.into(),
                frame_id: "frame".into(),
                main_frame: true,
                origin: None,
            },
        });
        world.pump();
        assert!(world.app.media_session_of(paused).is_some());
        if discard_seen {
            assert!(world.engine.discard(retired_engine).unwrap());
            world.pump();
        }

        overflow_engine_feed(&world);
        playing_events(&world, retired_engine);
        if !discard_seen {
            assert!(world.engine.discard(retired_engine).unwrap());
        }
        world
            .engine
            .tab_command(retired_engine, ardia_engine::TabCommand::LoadIfNeeded)
            .unwrap();
        world.pump();

        assert!(
            !world
                .app
                .bridge
                .lock()
                .media
                .book
                .left_paused
                .contains(paused)
        );
        assert_media_ended(&world, retired);
        playing_events(&world, retired_engine);
        world.pump();
        assert!(world.app.media_session_of(retired).is_some());
    }

    #[test]
    fn nightly3_a_restore_reply_cannot_reopen_a_closed_pin() {
        let world = World::new(1);
        let tab = &world.hidden[0];
        world
            .app
            .dispatch_action(Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::Row),
            })
            .unwrap();
        let generation = world.app.begin_restore(tab);
        world
            .app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            })
            .unwrap();
        assert!(world.asleep(tab));
        assert_eq!(world.app.engine_tab(tab), None);
        assert!(!world.app.finish_restore(tab, generation, None));
        assert_eq!(world.app.engine_tab(tab), None);
    }

    #[test]
    fn retiring_a_webkit_page_clears_its_media_even_when_the_pin_survives() {
        use crate::webkit::services::PageMessage;

        let world = World::new(1);
        let tab = &world.hidden[0];
        world.app.dispatch_quietly(Action::SetPin {
            tab: tab.clone(),
            pin: Some(ardia_state::model::TabPin::Row),
        });
        world.app.unbind_tab(tab);
        let now_playing = PageMessage {
            kind: "nowPlaying".into(),
            data: serde_json::json!({
                "title": "Song",
                "playbackState": "playing",
                "controllable": true,
            }),
            frame: "webkit".into(),
            main_frame: true,
            origin: None,
            autofill: false,
            page_url: None,
        };
        world.app.webkit_media_message(tab, &now_playing);
        assert!(
            world
                .app
                .tab_in_use(&world.app.store().snapshot().tabs[tab])
        );
        world
            .app
            .dispatch_action(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: false,
            })
            .unwrap();
        assert!(world.asleep(tab));
        assert_media_ended(&world, tab);
        world.app.webkit_media_message(tab, &now_playing);
        assert_media_ended(&world, tab);
    }

    #[test]
    fn an_idle_lifecycle_tick_skips_the_main_thread_until_state_changes_or_work_is_due() {
        let world = World::new(2);
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;
        let steady = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        world.app.lifecycle_tick_at(steady, None, t0);
        let state = world.app.store().snapshot();
        assert!(!world.app.lifecycle_needs_main(&state, steady, t0));
        let battery = SystemState {
            on_battery: true,
            ..steady
        };
        assert!(world.app.lifecycle_needs_main(&state, battery, t0));
        world.app.bridge.lock().lifecycle.memory_saver_retry_at = Some(t0 + 5_000);
        assert!(!world.app.lifecycle_needs_main(&state, steady, t0 + 4_999));
        assert!(world.app.lifecycle_needs_main(&state, steady, t0 + 5_000));
        world.app.bridge.lock().lifecycle.memory_saver_retry_at = None;
        assert!(!world.app.lifecycle_needs_main(
            &state,
            steady,
            t0 + crate::idle_profiles::CHECK_EVERY_MS
        ));
        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("unloadProfilesAfter", "15m"),
            from_sync: false,
        });
        let one_profile_enabled = world.app.store().snapshot();
        assert!(!world.app.lifecycle_needs_main(
            &one_profile_enabled,
            steady,
            t0 + crate::idle_profiles::CHECK_EVERY_MS
        ));
        let work = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("second profile")
            .profile
            .expect("created profile id");
        let two_profiles = world.app.store().snapshot();
        assert!(!world.app.lifecycle_needs_main(
            &two_profiles,
            steady,
            t0 + crate::idle_profiles::CHECK_EVERY_MS
        ));
        let _ = world.app.resolve_profile(&work);
        world.pump();
        assert!(world.app.lifecycle_needs_main(
            &two_profiles,
            steady,
            t0 + crate::idle_profiles::CHECK_EVERY_MS
        ));
    }

    #[test]
    fn idle_single_tab_event_driven_lifecycle_parks_indefinitely() {
        let world = World::new(0);
        world
            .engine
            .set_service_handler("ac_memory_saver", |_, _| Ok(json!({})));
        world.app.bridge.lock().lifecycle.memory_saver_retry_at = None;
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;
        let steady = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        world.app.lifecycle_tick_at(steady, None, t0);
        world.pump();
        let state = world.app.store().snapshot();
        let bridge = world.app.bridge.lock();
        assert_eq!(
            AppCoordinator::next_lifecycle_wait_locked(
                &bridge,
                &state,
                steady,
                t0 + 1_000,
                Instant::now(),
                false,
                true,
            ),
            None
        );
        assert_eq!(
            AppCoordinator::next_lifecycle_wait_locked(
                &bridge,
                &state,
                steady,
                t0 + 1_000,
                Instant::now(),
                false,
                false,
            ),
            Some(LIFECYCLE_TICK)
        );
    }

    #[test]
    fn queued_lifecycle_tick_parks_until_main_drains() {
        let world = World::new(2);
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;
        let steady = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        world.app.lifecycle_tick_at(steady, None, t0);
        world.app.bridge.lock().lifecycle.tick_queued = true;
        let state = world.app.store().snapshot();
        let bridge = world.app.bridge.lock();
        assert_eq!(
            AppCoordinator::next_lifecycle_wait_locked(
                &bridge,
                &state,
                steady,
                t0 + 1_000,
                Instant::now(),
                true,
                true,
            ),
            None
        );
    }

    #[test]
    fn queued_lifecycle_tick_consumes_only_the_latest_power_and_pressure_sample() {
        let world = World::new(1);
        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("batterySaverWhen", "unplugged"),
            from_sync: false,
        });
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;
        let ac = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let battery = SystemState {
            on_battery: true,
            memory_pressure: MemoryPressure::Warning,
            ..ac
        };
        world.app.lifecycle_tick_at(ac, None, t0);
        assert_eq!(world.app.bridge.lock().lifecycle.battery_saver, Some(false));
        let state = world.app.store().snapshot();
        assert!(
            world
                .app
                .queue_lifecycle_tick(&state, battery, None, t0 + 5_000)
        );
        assert!(
            !world
                .app
                .queue_lifecycle_tick(&state, ac, None, t0 + 10_000)
        );
        world.app.drain_lifecycle_tick();
        assert_eq!(world.app.bridge.lock().lifecycle.system, Some(ac));
        assert_eq!(world.app.bridge.lock().lifecycle.battery_saver, Some(false));
        assert_eq!(
            world.app.bridge.lock().lifecycle.last_pressure,
            MemoryPressure::Normal
        );
    }

    #[test]
    fn battery_saver_switch_counts_inactive_reply_after_enable_as_failed() {
        let _started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(0);
        world.pump();
        let _ = taken(consent.as_ref());

        let active_reply = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reply_flag = Arc::clone(&active_reply);
        world
            .engine
            .set_service_handler("ac_battery_saver", move |_, _| {
                Ok(json!({ "active": reply_flag.load(std::sync::atomic::Ordering::SeqCst) }))
            });

        let ac = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let low_power = SystemState {
            low_power_mode: true,
            ..ac
        };
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;

        world.app.lifecycle_tick_at(low_power, None, t0);
        world.pump();
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "battery_saver_on"), 0);
        assert_eq!(field(&counts, "battery_saver_switch_failed"), 1);

        world.app.lifecycle_tick_at(ac, None, t0 + 1_000);
        world.pump();
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "battery_saver_on"), 0);
        assert_eq!(field(&counts, "battery_saver_switch_failed"), 0);

        active_reply.store(true, std::sync::atomic::Ordering::SeqCst);
        world.app.lifecycle_tick_at(low_power, None, t0 + 2_000);
        world.pump();
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "battery_saver_on"), 1);
        assert_eq!(field(&counts, "battery_saver_switch_failed"), 0);

        world.app.lifecycle_tick_at(ac, None, t0 + 3_000);
        world.pump();
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "battery_saver_on"), 0);
        assert_eq!(field(&counts, "battery_saver_switch_failed"), 1);
    }

    #[test]
    fn over_budget_backlogs_recheck_the_budget_and_activity_between_bounded_batches() {
        let _started = crate::telemetry::test_client::start(true);
        let world = World::new(17);
        let system = SystemState {
            physical_memory: 8 << 30,
            ..SystemState::default()
        };
        world.app.bridge.lock().lifecycle.system = Some(system);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        for (index, tab) in world.hidden.iter().enumerate() {
            world.seen(tab, now - (200 - index as Millis) * MINUTE_MS);
        }
        let sweep = |at| {
            let state = world.app.store().snapshot();
            let rules = sleep_rules(&state.settings, Some(&system)).unwrap();
            assert_eq!(rules.tabs, 6);
            world.app.sweep_if_due(&state, at, false);
            let next = world.app.bridge.lock().lifecycle.next_sweep_at(&rules);
            let asleep = world.hidden.iter().filter(|id| world.asleep(id)).count();
            (next, asleep)
        };
        let next = now + BACKLOG_SWEEP_MS;
        assert_eq!(sweep(now), (Some(next), 4));
        assert_eq!(sweep(next - 1), (Some(next), 4));
        world.seen(&world.hidden[4], next);
        assert_eq!(sweep(next), (Some(next + BACKLOG_SWEEP_MS), 8));
        assert_eq!(
            sweep(next + BACKLOG_SWEEP_MS),
            (Some(next + BACKLOG_SWEEP_MS + SWEEP_EVERY_MS), 12)
        );
        assert!(!world.asleep(&world.hidden[4]));
        assert!(!world.asleep(&world.front));
    }

    #[test]
    fn an_over_budget_sweep_skips_the_task_manager_until_a_tab_can_sleep() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(7);
        let now = ardia_state::store::now_ms() + 60 * MINUTE_MS;
        for tab in &world.hidden {
            world.seen(tab, now);
        }
        let victim = &world.hidden[0];
        let session = world
            .engine
            .tab_info(world.engine_tab(victim))
            .unwrap()
            .tab_id;
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = reads.clone();
        world
            .engine
            .set_service_handler("ac_tasks_list", move |_, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"tasks": [{"pid": 32, "memory": 1_u64 << 30, "tabIds": [session]}]}))
            });
        world.app.bridge.lock().lifecycle.footprint.bytes = Some(4 << 30);
        let sweep = |at| {
            world
                .app
                .sweep_if_due(&world.app.store().snapshot(), at, false);
            world.pump();
        };
        sweep(now);
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        assert_eq!(world.app.bridge.lock().lifecycle.last_sweep_at, Some(now));
        world.seen(victim, now - 40 * MINUTE_MS);
        sweep(now + SWEEP_EVERY_MS - 1);
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        sweep(now + SWEEP_EVERY_MS);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert!(world.asleep(victim));
        assert!(!world.asleep(&world.front));
    }

    #[test]
    fn the_memory_budget_counts_the_whole_footprint_and_rechecks_it_before_sleeping_the_heavy_tab()
    {
        let world = World::new(7);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        let mut rows = Vec::new();
        for (index, tab) in world.hidden.iter().enumerate() {
            world.seen(
                tab,
                now - (200 - 100 * Millis::from(index == 0)) * MINUTE_MS,
            );
            let chrome_tab = world
                .engine
                .tab_info(world.engine_tab(tab))
                .expect("tab info")
                .tab_id;
            let mib: u64 = if index == 0 { 1200 } else { 100 };
            rows.push(json!({ "pid": 100 + index, "memory": mib << 20, "tabIds": [chrome_tab] }));
        }
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&reads);
        world
            .engine
            .set_service_handler("ac_tasks_list", move |_, _| {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(json!({ "tasks": rows }))
            });
        let task_reads = || reads.swap(0, std::sync::atomic::Ordering::SeqCst);
        let footprint = |bytes: u64| {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.system = Some(system(16));
            bridge.lifecycle.footprint.bytes = Some(bytes);
        };
        let sweep = |at: Millis| {
            world
                .app
                .sweep_if_due(&world.app.store().snapshot(), at, false);
        };
        footprint(1 << 30);
        sweep(now);
        world.pump();
        assert_eq!(task_reads(), 0);
        footprint(4 << 30);
        world.engine.gate().hold_services(&["ac_tasks_list"]);
        sweep(now + SWEEP_EVERY_MS);
        footprint(1 << 30);
        world.engine.gate().stop_holding();
        world.engine.gate().release_all();
        world.pump();
        assert_eq!(task_reads(), 1);
        assert!(!world.asleep(&world.hidden[0]));
        footprint(4 << 30);
        sweep(now + 2 * SWEEP_EVERY_MS);
        world.pump();
        assert_eq!(task_reads(), 1);
        assert!(world.asleep(&world.hidden[0]));
        assert!(!world.asleep(&world.front));
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .footprint
                .credited_bytes(|_| true),
            1400 << 20
        );
        world
            .app
            .bridge
            .lock()
            .lifecycle
            .note_tab_opened(&world.hidden[0], now + 3 * SWEEP_EVERY_MS);
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .footprint
                .credited_bytes(|_| true),
            200 << 20
        );
    }

    #[test]
    fn budget_sweep_asks_heaviest_tab_first_even_after_a_cleared_engine_veto() {
        let world = World::new(11);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        let mut rows = Vec::new();
        for (index, tab) in world.hidden.iter().enumerate() {
            world.seen(tab, now - (300 - index as Millis * 10) * MINUTE_MS);
            let chrome_tab = world
                .engine
                .tab_info(world.engine_tab(tab))
                .expect("tab info")
                .tab_id;
            let mib: u64 = if index == 4 { 1000 } else { 80 };
            rows.push(json!({ "pid": 200 + index, "memory": mib << 20, "tabIds": [chrome_tab] }));
        }
        world
            .engine
            .set_service_handler("ac_tasks_list", move |_, _| Ok(json!({ "tasks": rows })));
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.system = Some(system(16));
            bridge.lifecycle.footprint.bytes = Some(3_300 << 20);
            bridge
                .lifecycle
                .kept_at
                .insert(world.hidden[4].clone(), now - 15 * MINUTE_MS);
        }
        world
            .app
            .sweep_if_due(&world.app.store().snapshot(), now, false);
        world.pump();
        assert!(world.asleep(&world.hidden[4]));
    }

    #[test]
    fn a_fully_vetoed_batch_returns_to_the_regular_sweep_interval() {
        let _started = crate::telemetry::test_client::start(true);
        let world = World::new(17);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        let system = SystemState {
            physical_memory: 8 << 30,
            ..SystemState::default()
        };
        world.app.bridge.lock().lifecycle.system = Some(system);
        let state = world.app.store().snapshot();
        let rules = sleep_rules(&state.settings, Some(&system)).unwrap();
        for tab in &world.hidden {
            world.engine.set_soft_keeps(world.engine_tab(tab), vec![26]);
        }
        world.app.sweep_if_due(&state, now, false);
        let bridge = world.app.bridge.lock();
        assert_eq!(bridge.lifecycle.ask_again_at.len(), SLEEPS_PER_TICK);
        assert_eq!(
            bridge.lifecycle.next_sweep_at(&rules),
            Some(now + rules.every_ms)
        );
    }

    #[test]
    fn sleeping_tabs_over_budget_do_not_defeat_the_idle_lifecycle_gate() {
        let world = World::new(7);
        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("memorySaverMode", "maximum"),
            from_sync: false,
        });
        let tight = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 8 << 30,
        };
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;
        {
            let mut bridge = world.app.bridge.lock();
            for tab in &world.hidden {
                bridge.runtime_mut(tab).applied_mut().asleep = true;
            }
        }
        world.app.lifecycle_tick_at(tight, None, t0);
        let state = world.app.store().snapshot();
        assert!(
            !world.app.lifecycle_needs_main(&state, tight, t0 + 5_000),
            "asleep tabs should not keep waking the main thread"
        );
    }

    #[test]
    fn short_profile_visits_between_minute_checks_reset_idle_timestamps() {
        let world = World::new(0);
        let created = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("profile");
        let work = created.profile.expect("profile id");
        let steady = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;
        world.app.lifecycle_tick_at(steady, None, t0);
        let work_folder =
            crate::reconcile::canonical_profile_folder(&world.app.store().snapshot(), &work);
        {
            let mut bridge = world.app.bridge.lock();
            let mut loaded = HashSet::new();
            loaded.insert(work_folder.clone());
            bridge.lifecycle.profiles.idle.ready(
                &loaded,
                &HashSet::new(),
                t0 - 30 * MINUTE_MS,
                Some(15 * MINUTE_MS),
            );
        }
        assert!(world.app.bridge.lock().lifecycle.profiles.idle.due(
            &work_folder,
            t0,
            Some(15 * MINUTE_MS)
        ));
        let work_window = world
            .app
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(work),
                url: None,
                frame: None,
            })
            .expect("work window")
            .window
            .expect("window id");
        let shown_state = world.app.store().snapshot();
        assert!(
            !world
                .app
                .queue_lifecycle_tick(&shown_state, steady, None, t0 + 5_000)
        );
        world
            .app
            .store()
            .dispatch(Action::CloseWindow {
                window: work_window,
            })
            .expect("close work window");
        let hidden_state = world.app.store().snapshot();
        assert!(
            !world
                .app
                .queue_lifecycle_tick(&hidden_state, steady, None, t0 + 25_000)
        );
        assert!(
            !world.app.bridge.lock().lifecycle.profiles.idle.due(
                &work_folder,
                t0 + crate::idle_profiles::CHECK_EVERY_MS,
                Some(15 * MINUTE_MS)
            ),
            "a brief visit between minute checks must reset the profile idle timer"
        );
    }

    struct LoopUnderTest {
        ticks: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        wakeups: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        wake: std::sync::Arc<LifecycleWake>,
        exited: std::sync::mpsc::Receiver<()>,
    }

    impl LoopUnderTest {
        fn ticks(&self) -> usize {
            self.ticks.load(std::sync::atomic::Ordering::Acquire)
        }

        fn wakeups(&self) -> usize {
            self.wakeups.load(std::sync::atomic::Ordering::Acquire)
        }

        fn finish(self, world: World) {
            drop(world);
            self.wake.notify();
            assert!(
                self.exited.recv_timeout(Duration::from_secs(5)).is_ok(),
                "the lifecycle loop must exit once its coordinator is gone"
            );
        }
    }

    const LOOP_TEST_TICK_CAP: usize = 25;

    fn spawn_lifecycle_loop_for_test(app: &std::sync::Arc<AppCoordinator>) -> LoopUnderTest {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let wake = std::sync::Arc::new(LifecycleWake::default());
        {
            let mut bridge = app.bridge.lock();
            bridge.lifecycle.wake_signal = std::sync::Arc::clone(&wake);
            bridge.lifecycle.watch.wake = Some(std::sync::Arc::clone(&wake));
            bridge.lifecycle.system =
                Some(crate::system_state::current_for(app.config.force_low_power));
        }
        app.dispatch_quietly(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("busyTabWarnings", false)
                .set("sleepUnusedTabsAfter", "never"),
            from_sync: false,
        });
        let ticks = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = std::sync::Arc::clone(&ticks);
        let wakeups = std::sync::Arc::new(AtomicUsize::new(0));
        let wakeup_counter = std::sync::Arc::clone(&wakeups);
        let me = app.weak();
        let loop_wake = std::sync::Arc::clone(&wake);
        let (exited_tx, exited) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut ticker = LifecycleTicker::new(Instant::now());
            let mut on_queue = move |coordinator: &std::sync::Arc<AppCoordinator>| {
                let count = counter.fetch_add(1, Ordering::AcqRel) + 1;
                if count <= LOOP_TEST_TICK_CAP {
                    coordinator.drain_lifecycle_tick();
                }
            };
            while ticker.step(&me, &loop_wake, &mut on_queue) {
                wakeup_counter.fetch_add(1, Ordering::AcqRel);
            }
            let _ = exited_tx.send(());
        });
        LoopUnderTest {
            ticks,
            wakeups,
            wake,
            exited,
        }
    }

    #[test]
    fn lifecycle_loop_does_not_spin_during_steady_state_audio_playback() {
        let world = World::new(1);
        world.app.dispatch_quietly(Action::UpdatePage {
            tab: world.front.clone(),
            update: PageUpdate {
                audible: Some(true),
                ..PageUpdate::default()
            },
        });
        let under_test = spawn_lifecycle_loop_for_test(&world.app);
        world.app.wake_lifecycle();
        std::thread::sleep(LIFECYCLE_MIN_GAP * 4 + Duration::from_millis(300));
        let during_playback = under_test.ticks();
        assert!(
            under_test.wakeups() <= 3,
            "steady-state audio playback must not keep waking the lifecycle worker (wakeups={})",
            under_test.wakeups()
        );
        assert!(
            (1..=2).contains(&during_playback),
            "steady-state audio playback must not spin the lifecycle loop (ticks={during_playback})"
        );
        assert!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .audible
                .contains(&world.front),
            "playing tab must be tracked in lifecycle.audible"
        );
        world.app.dispatch_quietly(Action::UpdatePage {
            tab: world.front.clone(),
            update: PageUpdate {
                audible: Some(false),
                ..PageUpdate::default()
            },
        });
        world.app.wake_lifecycle();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if world
                .app
                .bridge
                .lock()
                .lifecycle
                .last_audible_at
                .contains_key(&world.front)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .last_audible_at
                .contains_key(&world.front),
            "stopping audio must record last_audible_at promptly"
        );
        under_test.finish(world);
    }

    #[test]
    fn a_profile_visit_inside_the_tick_gap_still_resets_its_idle_timer() {
        let world = World::new(0);
        let work = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("profile")
            .profile
            .expect("profile id");
        let work_folder =
            crate::reconcile::canonical_profile_folder(&world.app.store().snapshot(), &work);
        let delay = Some(15 * MINUTE_MS);
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.memory_saver_sent = None;
            bridge.lifecycle.memory_saver_retry_at = Some(ardia_state::store::now_ms() - 1_000);
        }
        let under_test = spawn_lifecycle_loop_for_test(&world.app);
        let deadline = Instant::now() + Duration::from_secs(3);
        while under_test.ticks() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(under_test.ticks(), 1);
        let now = ardia_state::store::now_ms();
        {
            let mut bridge = world.app.bridge.lock();
            let mut loaded = HashSet::new();
            loaded.insert(work_folder.clone());
            bridge.lifecycle.profiles.idle.ready(
                &loaded,
                &HashSet::new(),
                now - 30 * MINUTE_MS,
                delay,
            );
        }
        assert!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .profiles
                .idle
                .due(&work_folder, now, delay)
        );
        let visit = world
            .app
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(work),
                url: None,
                frame: None,
            })
            .expect("work window")
            .window
            .expect("window id");
        world.app.wake_lifecycle();
        std::thread::sleep(Duration::from_millis(60));
        world
            .app
            .store()
            .dispatch(Action::CloseWindow { window: visit })
            .expect("close work window");
        world.app.wake_lifecycle();
        std::thread::sleep(LIFECYCLE_MIN_GAP + Duration::from_millis(200));
        assert!(
            !world.app.bridge.lock().lifecycle.profiles.idle.due(
                &work_folder,
                ardia_state::store::now_ms(),
                delay
            ),
            "a profile shown during the tick gap must still count as recently used"
        );
        under_test.finish(world);
    }

    #[test]
    fn lifecycle_loop_does_not_spin_when_memory_saver_retry_returns_early() {
        let world = World::new(1);
        let now = ardia_state::store::now_ms();
        {
            let mut bridge = world.app.bridge.lock();
            bridge.profiles = Default::default();
            bridge.lifecycle.memory_saver_sent = None;
            bridge.lifecycle.memory_saver_retry_at = Some(now - 1_000);
        }
        let under_test = spawn_lifecycle_loop_for_test(&world.app);
        world.app.wake_lifecycle();
        std::thread::sleep(LIFECYCLE_MIN_GAP * 4 + Duration::from_millis(300));
        let count = under_test.ticks();
        assert_eq!(
            count, 1,
            "early-returning push_memory_saver must not spin on expired retry_at (ticks={count})"
        );
        assert!(
            under_test.wakeups() <= 3,
            "an expired retry that can't be sent must not keep waking the worker (wakeups={})",
            under_test.wakeups()
        );
        assert_eq!(
            world.app.bridge.lock().lifecycle.memory_saver_retry_at,
            None,
            "expired memory_saver_retry_at must be cleared when push_memory_saver cannot send"
        );
        under_test.finish(world);
    }

    #[test]
    fn a_profile_shown_and_hidden_before_the_worker_wakes_still_resets_its_idle_timer() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(0);
        let work = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("profile")
            .profile
            .expect("profile id");
        let work_folder =
            crate::reconcile::canonical_profile_folder(&world.app.store().snapshot(), &work);
        let delay =
            crate::idle_profiles::profile_unload_delay(&world.app.store().snapshot().settings);
        let now = 30 * MINUTE_MS;
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.profiles.idle.ready(
                &HashSet::from([work_folder.clone()]),
                &HashSet::new(),
                0,
                delay,
            );
        }
        let wake = private_wake(&world);
        let _store_watch = world
            .app
            .subscribe_lifecycle_store(std::sync::Arc::clone(&wake));
        let visit = world
            .app
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(work),
                url: None,
                frame: None,
            })
            .expect("work window")
            .window
            .expect("window id");
        world
            .app
            .store()
            .dispatch(Action::CloseWindow { window: visit })
            .expect("close work window");
        let state = world.app.store().snapshot();
        assert!(
            !crate::idle_profiles::shown_engine_profiles(&state).contains(&work_folder),
            "the visit is over before the worker reads state"
        );
        let due = || {
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .profiles
                .idle
                .due(&work_folder, now, delay)
        };
        assert!(due());
        assert_eq!(
            world.app.unload_idle_profile(&work_folder, now, true),
            crate::idle_profiles::UnloadOutcome::Busy("notDue".into()),
            "the settle retry can run before the worker consumes the visit"
        );
        world.app.note_seen_since_wake(&wake, &state, now);
        world.app.note_profiles_in_use(&state, now);
        assert!(
            !due(),
            "a profile shown and hidden between worker wakes must count as recently used"
        );
    }

    #[test]
    fn audio_that_starts_and_stops_before_the_worker_wakes_still_counts_as_recent() {
        let world = World::new(1);
        let wake = std::sync::Arc::new(LifecycleWake::default());
        let _store_watch = world
            .app
            .subscribe_lifecycle_store(std::sync::Arc::clone(&wake));
        for audible in [true, false] {
            world.app.dispatch_quietly(Action::UpdatePage {
                tab: world.front.clone(),
                update: PageUpdate {
                    audible: Some(audible),
                    ..PageUpdate::default()
                },
            });
        }
        let now = ardia_state::store::now_ms();
        let state = world.app.store().snapshot();
        world.app.note_seen_since_wake(&wake, &state, now);
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .last_audible_at
                .get(&world.front)
                .copied(),
            Some(now),
            "a short burst of audio between worker wakes must still keep the tab from sleeping"
        );
    }

    fn private_wake(world: &World) -> std::sync::Arc<LifecycleWake> {
        let wake = std::sync::Arc::new(LifecycleWake::default());
        world.app.bridge.lock().lifecycle.wake_signal = std::sync::Arc::clone(&wake);
        wake
    }

    fn fail_front_folder_lookup(world: &World) {
        let state = world.app.store().snapshot();
        let profile = state
            .tab(world.front.as_str())
            .expect("front")
            .profile_id
            .clone();
        let engine_profile = world.app.engine_profile(&profile).expect("bound profile");
        world.engine.fail_profile_info(
            engine_profile,
            Some(ardia_engine::EngineError::bad_argument(
                "folder lookup failed",
            )),
        );
        world.app.bridge.lock().profile_paths.clear();
    }

    #[test]
    fn a_failed_memory_saver_folder_lookup_retries_after_a_tick_and_wakes_the_worker() {
        let world = World::new(1);
        let wake = private_wake(&world);
        fail_front_folder_lookup(&world);
        world.app.bridge.lock().lifecycle.memory_saver_sent = None;
        let before = ardia_state::store::now_ms();
        world.app.push_memory_saver();
        let retry_at = world
            .app
            .bridge
            .lock()
            .lifecycle
            .memory_saver_retry_at
            .expect("a retry is armed");
        assert!(retry_at - before >= LIFECYCLE_TICK.as_millis() as Millis);
        assert!(
            wake.wait(Some(Duration::ZERO)),
            "arming the retry must wake a parked worker"
        );
    }

    #[test]
    fn audio_that_starts_and_stops_between_ticks_keeps_the_tab_awake_for_a_minute() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let wake = private_wake(&world);
        let _store_watch = world
            .app
            .subscribe_lifecycle_store(std::sync::Arc::clone(&wake));
        for audible in [true, false] {
            world.app.dispatch_quietly(Action::UpdatePage {
                tab: world.front.clone(),
                update: PageUpdate {
                    audible: Some(audible),
                    ..PageUpdate::default()
                },
            });
        }
        let now = ardia_state::store::now_ms();
        world
            .app
            .lifecycle_tick_at(crate::system_state::current_for(false), None, now);
        let state = world.app.store().snapshot();
        let tab = state.tab(world.front.as_str()).expect("front").clone();
        let hidden = TabSleepFacts {
            shown: false,
            ..world.app.sleep_facts(&state, &tab, &HashSet::new(), now)
        };
        let rules = SleepRules {
            tabs: 0,
            hidden_ms: 0,
            pressure: MemoryPressure::Normal,
            per_tick: 4,
            every_ms: MINUTE_MS,
        };
        assert_eq!(
            sleep_veto(&hidden, now + MINUTE_MS / 2, &rules),
            Some(SleepVeto::RecentlyAudible),
            "a short burst of audio between ticks must still keep the tab awake for a minute"
        );
    }

    #[test]
    fn a_main_thread_tick_folds_in_what_the_store_showed_since_the_last_wake() {
        let world = World::new(1);
        let wake = private_wake(&world);
        let _store_watch = world
            .app
            .subscribe_lifecycle_store(std::sync::Arc::clone(&wake));
        for audible in [true, false] {
            world.app.dispatch_quietly(Action::UpdatePage {
                tab: world.front.clone(),
                update: PageUpdate {
                    audible: Some(audible),
                    ..PageUpdate::default()
                },
            });
        }
        let now = ardia_state::store::now_ms();
        world
            .app
            .lifecycle_tick_at(crate::system_state::current_for(false), None, now);
        assert_eq!(
            world
                .app
                .bridge
                .lock()
                .lifecycle
                .last_audible_at
                .get(&world.front)
                .copied(),
            Some(now),
            "a tick queued before the burst still sees it, without waiting for the worker"
        );
        assert!(wake.take_seen().heard.is_empty());
    }

    #[test]
    fn release_checks_skip_profiles_that_are_still_in_use() {
        let world = World::new(0);
        let work = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("profile")
            .profile
            .expect("profile id");
        let window = world
            .app
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(work.clone()),
                url: None,
                frame: None,
            })
            .expect("work window")
            .window
            .expect("window id");
        let open = world.app.store().snapshot();
        let work_folder = crate::reconcile::canonical_profile_folder(&open, &work);
        assert!(crate::idle_profiles::unloadable(&work_folder));
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.profiles.orphaned.clear();
            bridge.lifecycle.profiles.had_pages.clear();
            bridge.lifecycle.profiles.had_pages.insert(work_folder);
        }
        assert!(
            !AppCoordinator::profiles_release_active(&world.app.bridge.lock(), &open),
            "a profile whose window is open must not keep a minute-by-minute release check alive"
        );
        world
            .app
            .store()
            .dispatch(Action::CloseWindow { window })
            .expect("close work window");
        let closed = world.app.store().snapshot();
        assert!(
            AppCoordinator::profiles_release_active(&world.app.bridge.lock(), &closed),
            "once its last window closes the profile is a release candidate again"
        );
    }

    #[test]
    fn parked_lifecycle_wakes_on_live_audio_incognito_bind_and_orphaned_profile() {
        let world = World::new(1);
        let wake = std::sync::Arc::new(LifecycleWake::default());
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.wake_signal = std::sync::Arc::clone(&wake);
        }
        let _store_watch = world
            .app
            .subscribe_lifecycle_store(std::sync::Arc::clone(&wake));
        wake.wait(Some(Duration::ZERO));

        world.app.dispatch_quietly(Action::UpdatePage {
            tab: world.front.clone(),
            update: PageUpdate {
                audible: Some(true),
                ..PageUpdate::default()
            },
        });
        assert!(
            wake.wait(Some(Duration::from_millis(100))),
            "Topics::LIVE audio UpdatePage must wake parked lifecycle"
        );

        let incognito_window = world
            .app
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("incognito window")
            .window
            .expect("incognito window id");
        let incognito_tab = world
            .app
            .store()
            .snapshot()
            .window(incognito_window.as_str())
            .and_then(|w| w.active_tab().cloned())
            .expect("incognito tab");
        wake.wait(Some(Duration::ZERO));
        world.app.note_tab_had_page(&incognito_tab);
        assert!(
            wake.wait(Some(Duration::from_millis(100))),
            "note_tab_had_page for an incognito tab must wake parked lifecycle"
        );

        let work = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Orphan".into(),
                color: None,
                icon: None,
            })
            .expect("work profile")
            .profile
            .expect("work profile id");
        let folder =
            crate::reconcile::canonical_profile_folder(&world.app.store().snapshot(), &work);
        wake.wait(Some(Duration::ZERO));
        world.app.release_if_unreferenced_folder(
            &folder,
            ardia_engine::EngineProfileId::from_raw(999).expect("profile id"),
        );
        assert!(
            wake.wait(Some(Duration::from_millis(100))),
            "orphaned profile insertion must wake parked lifecycle"
        );
    }

    #[test]
    fn lifecycle_store_subscription_ignores_progress_and_cosmetic_updates() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(2);
        let wake = private_wake(&world);
        let _store_watch = world
            .app
            .subscribe_lifecycle_store(std::sync::Arc::clone(&wake));
        wake.wait(Some(Duration::ZERO));

        for step in 1..=20 {
            world.app.dispatch_quietly(Action::UpdatePage {
                tab: world.front.clone(),
                update: PageUpdate {
                    progress: Some(step as f32 / 20.0),
                    ..PageUpdate::default()
                },
            });
        }
        assert!(
            !wake.wait(Some(Duration::ZERO)),
            "progress-only updates must not wake tab lifecycle"
        );

        world.app.dispatch_quietly(Action::UpdatePage {
            tab: world.front.clone(),
            update: PageUpdate {
                title: Some("Updated Title".into()),
                ..PageUpdate::default()
            },
        });
        assert!(
            !wake.wait(Some(Duration::ZERO)),
            "cosmetic page-detail updates must not wake tab lifecycle"
        );

        world.app.dispatch_quietly(Action::UpdatePage {
            tab: world.front.clone(),
            update: PageUpdate {
                loading: Some(true),
                ..PageUpdate::default()
            },
        });
        assert!(
            wake.wait(Some(Duration::ZERO)),
            "loading state changes must wake tab lifecycle"
        );

        world.app.dispatch_quietly(Action::UpdatePage {
            tab: world.front.clone(),
            update: PageUpdate {
                audible: Some(true),
                ..PageUpdate::default()
            },
        });
        assert!(
            wake.wait(Some(Duration::ZERO)),
            "audible state changes must wake tab lifecycle"
        );
        assert!(wake.take_seen().heard.contains(&world.front));
    }

    #[test]
    fn idle_busy_tab_ticks_settle_in_background_without_queuing_main_thread_work() {
        let world = World::new(1);
        let tick = crate::busy_tabs::BUSY_TICK_MS;
        let t0 = ardia_state::store::now_ms();
        let hidden_at = t0 - tick;
        {
            let store = world.app.store();
            let mut aged = (*store.snapshot()).clone();
            for id in &world.hidden {
                if let Some(listed) = Arc::make_mut(&mut aged.tabs).get_mut(id) {
                    Arc::make_mut(listed).last_active_at = hidden_at - 1;
                }
            }
            store.replace(aged);
        }
        let state = world.app.store().snapshot();
        let system = crate::system_state::current_for(world.app.config.force_low_power);
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.system = Some(system);
            bridge.lifecycle.last_sweep_at = Some(t0);
            bridge.lifecycle.unused_slot = Some(t0.div_euclid(UNUSED_SWEEP_MS));
            bridge.lifecycle.busy.last_tick_at = None;
        }
        assert!(
            world.app.begin_busy_tick(&state, hidden_at).is_none(),
            "a freshly hidden cool tab waits a tick before its first sample"
        );
        let generation = world
            .app
            .begin_busy_tick(&state, t0)
            .expect("busy tick begins");
        let cool = vec![crate::busy_tabs::CpuReading {
            pid: 5150,
            started: 3.0,
            cpu_ms: 10.0,
        }];
        let warning = world.app.settle_busy_tick(Some(cool), t0, generation);
        assert!(warning.is_none());
        assert!(!world.app.bridge.lock().lifecycle.busy.ticking);
        assert!(
            !world.app.queue_lifecycle_tick(&state, system, None, t0),
            "cool busy tick must not wake the main thread"
        );

        let mut cpu = 10.0;
        let mut last = t0;
        let mut warning = None;
        let steps = crate::busy_tabs::SUSTAINED_MS / tick;
        for _ in 0..=steps * 2 {
            let at = match world.app.bridge.lock().lifecycle.busy.next_tick_at() {
                crate::busy_tabs::NextTick::At(at) => at,
                other => panic!("a scheduled tick, not {other:?}"),
            };
            cpu += 0.8 * (at - last) as f64;
            last = at;
            let tick_gen = world.app.begin_busy_tick(&state, at).expect("due tick");
            let hot = vec![crate::busy_tabs::CpuReading {
                pid: 5150,
                started: 3.0,
                cpu_ms: cpu,
            }];
            warning = world
                .app
                .settle_busy_tick(Some(hot), at, tick_gen)
                .map(|pids| (pids, at, tick_gen));
            if warning.is_some() {
                break;
            }
        }
        let (pids, at, tick_gen) = warning.expect("sustained busy process produces warning");
        assert_eq!(pids, vec![5150]);
        assert!(world.app.bridge.lock().lifecycle.busy.ticking);
        assert!(world.app.queue_lifecycle_tick(
            &state,
            system,
            Some((pids, at, tick_gen)),
            at + tick,
        ));
        world.app.drain_lifecycle_tick();
        assert!(!world.app.bridge.lock().lifecycle.busy.ticking);
    }

    #[test]
    fn binding_an_idle_profile_wakes_the_lifecycle_worker() {
        let world = World::new(0);
        let work = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("second profile")
            .profile
            .expect("created profile id");
        let wake = Arc::new(LifecycleWake::default());
        world.app.bridge.lock().lifecycle.wake_signal = Arc::clone(&wake);
        let _ = world.app.resolve_profile(&work);
        world.pump();
        assert!(
            wake.wait(Some(Duration::ZERO)),
            "binding a secondary profile must wake the lifecycle worker"
        );
    }

    #[test]
    fn memory_trim_calls_engine_service_and_clears_pending_when_guard_drops() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let world = World::new(1);
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        world
            .engine
            .set_service_handler("ac_memory_trim", move |_, _| {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "ok": true }))
            });
        world.app.run_memory_trim_with_guard(None);
        world.pump();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(
            world
                .app
                .take_effects()
                .contains(&crate::coordinator::ShellEffect::TrimMemory)
        );

        world.app.bridge.lock().lifecycle.memory_trim.pending = true;
        {
            let _guard = TrimPendingGuard(world.app.weak());
            world.app.schedule_memory_trim();
            assert!(world.app.bridge.lock().lifecycle.memory_trim.pending);
        }
        assert!(
            !world.app.bridge.lock().lifecycle.memory_trim.pending,
            "dropping TrimPendingGuard on shutdown or timer drop must clear pending"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn deferred_memory_trim_preserves_pending_ownership_until_replacement_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let world = World::new(1);
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        world
            .engine
            .set_service_handler("ac_memory_trim", move |_, _| {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "ok": true }))
            });
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.memory_trim.pending = true;
            bridge.lifecycle.last_ui_interaction = Some(Instant::now());
        }
        world
            .app
            .run_memory_trim_with_guard(Some(TrimPendingGuard(world.app.weak())));
        assert!(
            world.app.bridge.lock().lifecycle.memory_trim.pending,
            "deferring a scheduled trim must transfer TrimPendingGuard ownership instead of clearing pending"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unused_sweep_schedules_yielded_continuation_when_slice_budget_exhausts() {
        let world = World::new(3);
        let now = ardia_state::store::now_ms() + 16 * 60 * MINUTE_MS;
        for (index, tab) in world.hidden.iter().enumerate() {
            world.seen(tab, now - (5 - index as Millis) * 60 * MINUTE_MS);
        }
        world.unused_after("1h");
        let first = world
            .app
            .sleep_unused_tabs_with_slice(now, SLEEPS_PER_TICK, 0);
        assert_eq!(first.len(), 1);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !world.hidden.iter().all(|tab| world.asleep(tab)) && Instant::now() < deadline {
            world.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            world.hidden.iter().all(|tab| world.asleep(tab)),
            "yielded unused-tab slice must resume and finish sleeping remaining eligible tabs"
        );
    }

    #[test]
    fn cli_hold_changes_wake_the_lifecycle_worker() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let wake = Arc::new(LifecycleWake::default());
        world.app.bridge.lock().lifecycle.wake_signal = Arc::clone(&wake);
        let tab = world.hidden[0].clone();
        crate::control_tabs::hold_tabs_for_tests("agent", vec![tab]);
        world.app.push_cli_holds();
        assert!(
            wake.wait(Some(Duration::ZERO)),
            "acquiring a CLI hold must wake the lifecycle worker"
        );
        crate::control_tabs::release_all_holds();
        world.app.push_cli_holds();
        assert!(
            wake.wait(Some(Duration::ZERO)),
            "releasing a CLI hold must wake the lifecycle worker"
        );
    }

    #[test]
    fn unused_sweep_parks_until_earliest_hidden_tab_is_due_instead_of_waking_every_five_minutes() {
        let world = World::new(1);
        let t0: Millis = 1_000 * UNUSED_SWEEP_MS + 10_000;
        world.seen(&world.hidden[0], t0);
        let steady = SystemState {
            on_battery: false,
            battery_level: Some(1.0),
            low_power_mode: false,
            memory_pressure: MemoryPressure::Normal,
            physical_memory: 16 << 30,
        };
        world.app.lifecycle_tick_at(steady, None, t0);
        world.pump();
        let state = world.app.store().snapshot();
        let bridge = world.app.bridge.lock();
        let wait = AppCoordinator::next_lifecycle_wait_locked(
            &bridge,
            &state,
            steady,
            t0 + 1_000,
            Instant::now(),
            false,
            true,
        )
        .expect("schedules unused sleep deadline");
        assert!(
            wait >= Duration::from_secs(3 * 3600),
            "should wait ~4h until unused deadline, not 5m: {wait:?}"
        );
        assert!(!AppCoordinator::lifecycle_needs_main_locked(
            &bridge,
            &state,
            steady,
            t0 + UNUSED_SWEEP_MS + 1_000,
        ));
    }

    #[test]
    fn falling_from_critical_to_warning_does_not_count_as_a_pressure_rise() {
        assert!(MemoryPressure::Warning.severity() > MemoryPressure::Normal.severity());
        assert!(MemoryPressure::Critical.severity() > MemoryPressure::Warning.severity());
        assert!(!(MemoryPressure::Warning.severity() > MemoryPressure::Critical.severity()));
    }
}

#[cfg(test)]
mod pressure_field_tests {
    use super::*;

    #[test]
    fn a_rise_in_memory_pressure_is_counted_by_the_old_apps_names() {
        assert_eq!(
            pressure_field(MemoryPressure::Warning),
            Some("memory_pressure_warnings")
        );
        assert_eq!(
            pressure_field(MemoryPressure::Critical),
            Some("memory_pressure_criticals")
        );
        assert_eq!(pressure_field(MemoryPressure::Normal), None);
    }

    #[test]
    fn footprint_pressure_scales_with_ram_and_uses_hysteresis() {
        const MIB: u64 = 1 << 20;
        let ram_24g = 24u64 << 30;
        assert_eq!(
            footprint_memory_pressure(10 * (1u64 << 30), 0, MemoryPressure::Normal),
            MemoryPressure::Normal
        );
        assert_eq!(
            footprint_memory_pressure(3_500 * MIB, ram_24g, MemoryPressure::Normal),
            MemoryPressure::Normal
        );
        assert_eq!(
            footprint_memory_pressure(3_584 * MIB, ram_24g, MemoryPressure::Normal),
            MemoryPressure::Warning
        );
        assert_eq!(
            footprint_memory_pressure(3_400 * MIB, ram_24g, MemoryPressure::Warning),
            MemoryPressure::Warning
        );
        assert_eq!(
            footprint_memory_pressure(3_300 * MIB, ram_24g, MemoryPressure::Warning),
            MemoryPressure::Normal
        );
        assert_eq!(
            footprint_memory_pressure(4_608 * MIB, ram_24g, MemoryPressure::Warning),
            MemoryPressure::Critical
        );
        assert_eq!(
            footprint_memory_pressure(4_400 * MIB, ram_24g, MemoryPressure::Critical),
            MemoryPressure::Critical
        );
        assert_eq!(
            footprint_memory_pressure(4_300 * MIB, ram_24g, MemoryPressure::Critical),
            MemoryPressure::Warning
        );
        let ram_8g = 8u64 << 30;
        assert_eq!(
            footprint_memory_pressure(2_048 * MIB, ram_8g, MemoryPressure::Normal),
            MemoryPressure::Warning
        );
        assert_eq!(
            footprint_memory_pressure(2_868 * MIB, ram_8g, MemoryPressure::Warning),
            MemoryPressure::Critical
        );
        assert_eq!(
            effective_memory_pressure(MemoryPressure::Normal, MemoryPressure::Warning),
            MemoryPressure::Warning
        );
        assert_eq!(
            effective_memory_pressure(MemoryPressure::Warning, MemoryPressure::Critical),
            MemoryPressure::Critical
        );
    }

    #[test]
    fn reopened_soon_protection_expires_after_two_hours() {
        let mut book = LifecycleBook::default();
        let tab = TabId::new("t1");
        let t0 = 1_000 * MINUTE_MS;
        book.note_slept_over_budget(&tab, t0, MemoryPressure::Normal, None);
        book.note_tab_opened(&tab, t0 + 5 * MINUTE_MS);
        assert!(book.reopened_soon_active(&tab, t0 + 60 * MINUTE_MS));
        assert!(!book.reopened_soon_active(&tab, t0 + 5 * MINUTE_MS + REOPENED_SOON_KEEP_MS));
    }
}
