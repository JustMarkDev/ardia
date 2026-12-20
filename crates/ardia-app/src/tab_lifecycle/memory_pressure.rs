use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ardia_state::model::Millis;
use ardia_state::settings::{MemorySaverMode, Settings};
use ardia_state::{BrowserState, TabId};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::system_state::{MemoryPressure, SystemState};

use super::{LIFECYCLE_TICK, RECENTLY_SEEN_MS, is_awake_engine_tab, is_web_page, shown_or_mounted};

pub(super) const FOOTPRINT_SAMPLE_EVERY: Duration = Duration::from_secs(60);
const FOOTPRINT_WARNING_MIN_BYTES: u64 = 1_536 << 20;
const FOOTPRINT_WARNING_MAX_BYTES: u64 = 3_584 << 20;
const FOOTPRINT_CRITICAL_MIN_BYTES: u64 = 2_560 << 20;
const FOOTPRINT_CRITICAL_MAX_BYTES: u64 = 4_608 << 20;
const FOOTPRINT_HYSTERESIS_BYTES: u64 = 256 << 20;
const MEMORY_TRIM_DEBOUNCE: Duration = Duration::from_secs(5);
const MEMORY_TRIM_MIN_GAP: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
pub(super) struct FootprintWatch {
    pub(super) pressure: MemoryPressure,
    pub(super) last_sample_at: Option<Instant>,
    pub(super) bytes: Option<u64>,
    pub(super) credited: HashMap<TabId, (i64, u64, u64)>,
    pub(super) sample_seq: u64,
    pub(super) os_pressure: MemoryPressure,
}

impl FootprintWatch {
    pub(super) fn record_credit(&mut self, tab: TabId, pid: i64, bytes: u64) {
        self.credited.insert(tab, (pid, bytes, self.sample_seq));
    }

    pub(super) fn clear_pid_credits(&mut self, pid: i64) {
        self.credited
            .retain(|_, (credited_pid, _, _)| *credited_pid != pid);
    }

    pub(super) fn publish_sample(
        &mut self,
        sample_seq: u64,
        sampled: Option<u64>,
        physical_memory: u64,
        previous: MemoryPressure,
    ) -> MemoryPressure {
        if let Some(bytes) = sampled {
            self.pressure = footprint_memory_pressure(bytes, physical_memory, previous);
            self.bytes = Some(bytes);
            self.credited.retain(|_, (_, _, seq)| *seq >= sample_seq);
        } else {
            self.bytes = None;
            self.credited.clear();
        }
        self.pressure
    }

    pub(super) fn credited_bytes(&self, mut still_credited: impl FnMut(&TabId) -> bool) -> u64 {
        self.credited
            .iter()
            .filter(|(tab, _)| still_credited(tab))
            .fold(0u64, |sum, (_, (_, bytes, _))| sum.saturating_add(*bytes))
    }

    pub(super) fn credited_by_pid(
        &self,
        mut still_credited: impl FnMut(&TabId) -> bool,
    ) -> HashMap<i64, u64> {
        let mut by_pid: HashMap<i64, u64> = HashMap::new();
        for (tab, (pid, bytes, _)) in &self.credited {
            if still_credited(tab) {
                let total = by_pid.entry(*pid).or_default();
                *total = total.saturating_add(*bytes);
            }
        }
        by_pid
    }
}

#[derive(Debug, Default)]
pub(super) struct MemoryTrimState {
    pub(super) pending: bool,
    pub(super) last_at: Option<Instant>,
}

pub(super) struct TrimPendingGuard(pub(super) Weak<AppCoordinator>);

impl Drop for TrimPendingGuard {
    fn drop(&mut self) {
        if let Some(coordinator) = self.0.upgrade() {
            coordinator.clear_memory_trim_pending();
        }
    }
}

pub fn sleep_floor(mode: MemorySaverMode) -> usize {
    match mode {
        MemorySaverMode::Moderate => 12,
        MemorySaverMode::Balanced => 6,
        MemorySaverMode::Maximum => 4,
    }
}

pub fn footprint_memory_pressure(
    footprint_bytes: u64,
    physical_memory: u64,
    previous: MemoryPressure,
) -> MemoryPressure {
    if physical_memory == 0 {
        return MemoryPressure::Normal;
    }
    let warn_at =
        (physical_memory / 4).clamp(FOOTPRINT_WARNING_MIN_BYTES, FOOTPRINT_WARNING_MAX_BYTES);
    let crit_at = (physical_memory.saturating_mul(35) / 100)
        .clamp(FOOTPRINT_CRITICAL_MIN_BYTES, FOOTPRINT_CRITICAL_MAX_BYTES)
        .max(warn_at.saturating_add(FOOTPRINT_HYSTERESIS_BYTES));
    let warn_release = warn_at.saturating_sub(FOOTPRINT_HYSTERESIS_BYTES);
    let crit_release = crit_at.saturating_sub(FOOTPRINT_HYSTERESIS_BYTES);
    if footprint_bytes >= crit_at
        || (previous == MemoryPressure::Critical && footprint_bytes >= crit_release)
    {
        MemoryPressure::Critical
    } else if footprint_bytes >= warn_at
        || (previous != MemoryPressure::Normal && footprint_bytes >= warn_release)
    {
        MemoryPressure::Warning
    } else {
        MemoryPressure::Normal
    }
}

pub fn effective_memory_pressure(
    system: MemoryPressure,
    footprint: MemoryPressure,
) -> MemoryPressure {
    match (system, footprint) {
        (MemoryPressure::Critical, _) | (_, MemoryPressure::Critical) => MemoryPressure::Critical,
        (MemoryPressure::Warning, _) | (_, MemoryPressure::Warning) => MemoryPressure::Warning,
        (MemoryPressure::Normal, MemoryPressure::Normal) => MemoryPressure::Normal,
    }
}

pub fn memory_saver_request(settings: &Settings) -> Value {
    json!({
        "state": if settings.memory_saver { "on" } else { "off" },
        "aggressiveness": match settings.memory_saver_mode {
            MemorySaverMode::Moderate => "moderate",
            MemorySaverMode::Balanced => "balanced",
            MemorySaverMode::Maximum => "maximum",
        },
        "sites": settings.keep_active_sites,
    })
}

pub fn pressure_field(pressure: MemoryPressure) -> Option<&'static str> {
    match pressure {
        MemoryPressure::Warning => Some("memory_pressure_warnings"),
        MemoryPressure::Critical => Some("memory_pressure_criticals"),
        MemoryPressure::Normal => None,
    }
}

pub(super) fn with_footprint_pressure(
    system: SystemState,
    footprint: MemoryPressure,
) -> SystemState {
    SystemState {
        memory_pressure: effective_memory_pressure(system.memory_pressure, footprint),
        ..system
    }
}

impl AppCoordinator {
    pub(super) fn profiles_check_active(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
    ) -> bool {
        let book = &bridge.lifecycle;
        if crate::idle_profiles::profile_unload_delay(&state.settings).is_none() {
            return !book.profiles.idle.is_empty();
        }
        if crate::idle_profiles::engine_profile_count(state) < 2 {
            return false;
        }
        if !book.profiles.idle.idle_since.is_empty() {
            return true;
        }
        let in_use = crate::idle_profiles::profiles_in_use(state);
        bridge.profiles.iter().any(|(profile, _)| {
            !profile.is_incognito() && state.profiles.contains_key(profile) && {
                let folder = crate::reconcile::canonical_profile_folder(state, profile);
                crate::idle_profiles::unloadable(&folder) && !in_use.contains(&folder)
            }
        })
    }

    pub(super) fn awake_tab_count(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
    ) -> usize {
        bridge
            .tabs
            .iter()
            .filter(|(tab, _)| is_awake_engine_tab(bridge, state, tab))
            .count()
    }

    pub(super) fn footprint_watch_active(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
    ) -> bool {
        crate::platform::DESKTOP_OS.is_some()
            && state.settings.memory_saver
            && Self::awake_tab_count(bridge, state) > sleep_floor(state.settings.memory_saver_mode)
    }

    pub(super) fn sample_footprint_if_due(
        &self,
        state: &BrowserState,
        system: SystemState,
        instant_now: Instant,
    ) -> (SystemState, bool) {
        let (sample_seq, current, reset) = {
            let mut bridge = self.bridge.lock();
            bridge.lifecycle.footprint.os_pressure = system.memory_pressure;
            if !Self::footprint_watch_active(&bridge, state) {
                let had = bridge.lifecycle.footprint.pressure != MemoryPressure::Normal
                    || bridge.lifecycle.footprint.last_sample_at.is_some();
                bridge.lifecycle.footprint.pressure = MemoryPressure::Normal;
                bridge.lifecycle.footprint.last_sample_at = None;
                bridge.lifecycle.footprint.bytes = None;
                bridge.lifecycle.footprint.credited.clear();
                (None, MemoryPressure::Normal, had)
            } else {
                let due = bridge.lifecycle.footprint.last_sample_at.is_none_or(|at| {
                    instant_now.saturating_duration_since(at) >= FOOTPRINT_SAMPLE_EVERY
                });
                let seq = if due {
                    bridge.lifecycle.footprint.sample_seq =
                        bridge.lifecycle.footprint.sample_seq.saturating_add(1);
                    Some(bridge.lifecycle.footprint.sample_seq)
                } else {
                    None
                };
                (seq, bridge.lifecycle.footprint.pressure, false)
            }
        };
        let Some(sample_seq) = sample_seq else {
            return (with_footprint_pressure(system, current), reset);
        };
        let sampled = crate::child_cpu::process_tree_footprint_bytes();
        let next = {
            let mut bridge = self.bridge.lock();
            if !Self::footprint_watch_active(&bridge, state) {
                bridge.lifecycle.footprint.pressure = MemoryPressure::Normal;
                bridge.lifecycle.footprint.last_sample_at = None;
                bridge.lifecycle.footprint.bytes = None;
                bridge.lifecycle.footprint.credited.clear();
                MemoryPressure::Normal
            } else {
                bridge.lifecycle.footprint.last_sample_at = Some(instant_now);
                bridge.lifecycle.footprint.publish_sample(
                    sample_seq,
                    sampled,
                    system.physical_memory,
                    current,
                )
            }
        };
        (with_footprint_pressure(system, next), true)
    }

    pub(crate) fn schedule_memory_trim(&self) {
        if self.is_shutting_down() || !self.engine().is_some_and(|engine| engine.is_started()) {
            return;
        }
        let now = Instant::now();
        let wait = {
            let mut bridge = self.bridge.lock();
            let trim = &mut bridge.lifecycle.memory_trim;
            if trim.pending {
                return;
            }
            trim.pending = true;
            match trim.last_at {
                Some(last) => {
                    let elapsed = now.saturating_duration_since(last);
                    MEMORY_TRIM_MIN_GAP
                        .saturating_sub(elapsed)
                        .max(MEMORY_TRIM_DEBOUNCE)
                }
                None => MEMORY_TRIM_DEBOUNCE,
            }
        };
        let guard = TrimPendingGuard(self.weak());
        self.later_under(
            "ardia-memory-trim",
            crate::counted::token(),
            wait,
            move |coordinator| {
                if !coordinator.is_shutting_down() {
                    coordinator.run_memory_trim_with_guard(Some(guard));
                }
            },
        );
    }

    pub(super) fn sweep_unused_if_due(&self, now: Millis) {
        let state = self.store().snapshot();
        let wanted = super::unused_after_ms(&state.settings).is_some();
        if self.bridge.lock().lifecycle.unused_sweep_due(wanted, now) {
            self.sleep_unused_tabs(now);
        }
    }

    pub(super) fn sleep_unused_tabs_budgeted(&self, now: Millis, budget: usize) -> Vec<TabId> {
        let pressure = self.bridge.lock().lifecycle.last_pressure;
        let slice_ms = super::pressure_budget::PressureSlicePolicy::slice_budget_ms(pressure);
        self.sleep_unused_tabs_with_slice(now, budget, slice_ms)
    }

    pub(super) fn schedule_unused_sweep_continuation(
        &self,
        min_now: Millis,
        remaining: usize,
        consent: Option<ardia_telemetry::Consent>,
    ) {
        if remaining == 0 {
            return;
        }
        self.later_under(
            "ardia-unused-sweep-slice",
            consent,
            Duration::from_millis(super::pressure_budget::SLICE_YIELD_DELAY_MS),
            move |coordinator| {
                if !coordinator.is_shutting_down() {
                    let now = ardia_state::store::now_ms().max(min_now);
                    let _ = coordinator.sleep_unused_tabs_budgeted(now, remaining);
                }
            },
        );
    }

    pub(super) fn clear_memory_trim_pending(&self) {
        self.bridge.lock().lifecycle.memory_trim.pending = false;
    }

    pub(crate) fn trim_cold_caches(&self, aggressive: bool) {
        let state = self.store().snapshot();
        let active_profiles: HashSet<&ardia_state::ProfileId> = state
            .windows
            .values()
            .map(|window| &window.profile_id)
            .collect();
        let active_urls: HashSet<&str> = state
            .windows
            .values()
            .filter_map(|window| window.active_tab())
            .filter_map(|tab_id| state.tab(tab_id.as_str()))
            .filter_map(|tab| tab.favicon.as_deref())
            .collect();
        let active_page_keys: HashSet<Arc<str>> = state
            .tabs
            .values()
            .filter(|tab| active_profiles.contains(&tab.profile_id) && !tab.url.is_empty())
            .map(|tab| crate::page_icons::page_icon_key(&tab.profile_id, tab.url.as_str()))
            .collect();
        let keep_backdrops = if aggressive {
            crate::backdrop::MAX_BACKDROPS / 4
        } else {
            crate::backdrop::MAX_BACKDROPS / 2
        };
        let mut bridge = self.bridge.lock();
        let mut page_icons_evicted = false;
        bridge.page_icons.retain(|key, _| {
            let keep = active_page_keys.contains(key);
            if !keep {
                page_icons_evicted = true;
            }
            keep
        });
        if page_icons_evicted {
            bridge.page_icons_revision = bridge.page_icons_revision.wrapping_add(1);
        }
        let crate::coordinator::Bridge {
            icons,
            page_icons,
            backdrops,
            ..
        } = &mut *bridge;
        icons.trim_cold(&active_urls, |page_key| page_icons.contains_key(page_key));
        backdrops.trim_cold(keep_backdrops);
    }

    pub(super) fn run_memory_trim_with_guard(&self, guard: Option<TrimPendingGuard>) {
        let interaction_active = self
            .bridge
            .lock()
            .lifecycle
            .last_ui_interaction
            .is_some_and(|at| {
                at.elapsed() < Duration::from_millis(super::pressure_budget::INTERACTION_QUIET_MS)
            });
        if interaction_active {
            let guard = guard.unwrap_or_else(|| TrimPendingGuard(self.weak()));
            self.later_under(
                "ardia-memory-trim-defer",
                crate::counted::token(),
                Duration::from_millis(super::pressure_budget::INTERACTION_QUIET_MS),
                move |coordinator| {
                    if !coordinator.is_shutting_down() {
                        coordinator.run_memory_trim_with_guard(Some(guard));
                    }
                },
            );
            return;
        }
        {
            let mut bridge = self.bridge.lock();
            if guard.is_some()
                && bridge
                    .lifecycle
                    .memory_trim
                    .last_at
                    .is_some_and(|last| last.elapsed() < MEMORY_TRIM_MIN_GAP)
            {
                bridge.lifecycle.memory_trim.pending = false;
                return;
            }
            bridge.lifecycle.memory_trim.pending = false;
            bridge.lifecycle.memory_trim.last_at = Some(Instant::now());
        }
        drop(guard);
        self.effect(crate::coordinator::ShellEffect::TrimMemory);
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            crate::system_state::trim_process_memory(false);
            return;
        };
        let reply = engine.call_service("ac_memory_trim", "", "{}");
        self.spawn(async move {
            let engine_trimmed = match reply.await {
                Ok(_) => true,
                Err(problem) => {
                    log::debug!("memory trim didn't run: {problem}");
                    false
                }
            };
            crate::system_state::trim_process_memory(engine_trimmed);
        });
    }

    pub(super) fn earliest_unused_eligible_at(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
        after_ms: Millis,
    ) -> Option<Millis> {
        let shown = shown_or_mounted(state, &bridge.mounted_viewports);
        let window = after_ms.max(RECENTLY_SEEN_MS);
        let book = &bridge.lifecycle;
        let candidate_at = |tab: &TabId| -> Option<Millis> {
            if shown.contains(tab) || !is_awake_engine_tab(bridge, state, tab) {
                return None;
            }
            let listed = state.tab(tab.as_str())?;
            if !listed.page.has_page() || !is_web_page(&listed.url) {
                return None;
            }
            let seen_at = listed
                .last_active_at
                .max(book.seen_at.get(tab).copied().unwrap_or(0));
            let ask_again = book.unused_ask_again_at.get(tab).copied().unwrap_or(0);
            Some(seen_at.saturating_add(window).max(ask_again))
        };
        bridge
            .tabs
            .iter()
            .filter_map(|(tab, _)| candidate_at(tab))
            .min()
    }

    pub(super) fn profiles_release_active(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
    ) -> bool {
        let book = &bridge.lifecycle;
        if !book.profiles.orphaned.is_empty() {
            return true;
        }
        let mut candidates = book
            .profiles
            .had_pages
            .iter()
            .filter(|folder| crate::idle_profiles::unloadable(folder))
            .peekable();
        if candidates.peek().is_none() {
            return false;
        }
        let mut in_use = crate::idle_profiles::shown_engine_profiles(state);
        in_use.extend(bridge.tabs.iter().filter_map(|(tab, _)| {
            state
                .tab(tab.as_str())
                .map(|listed| crate::reconcile::canonical_profile_folder(state, &listed.profile_id))
        }));
        candidates.any(|folder| !in_use.contains(folder))
    }

    pub(super) fn has_hidden_awake_page(
        bridge: &crate::coordinator::Bridge,
        state: &BrowserState,
    ) -> bool {
        let shown = shown_or_mounted(state, &bridge.mounted_viewports);
        bridge.tabs.iter().any(|(tab, _)| {
            !shown.contains(tab)
                && is_awake_engine_tab(bridge, state, tab)
                && state
                    .tab(tab.as_str())
                    .is_some_and(|listed| listed.page.has_page())
        })
    }

    pub(crate) fn push_memory_saver(&self) {
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            self.bridge.lock().lifecycle.memory_saver_retry_at = None;
            return;
        };
        let state = self.store().snapshot();
        let request = memory_saver_request(&state.settings);
        {
            let mut bridge = self.bridge.lock();
            if bridge.lifecycle.memory_saver_sent.as_ref() == Some(&request) {
                bridge.lifecycle.memory_saver_retry_at = None;
                return;
            }
        }
        let mut bound = state
            .profile_order
            .iter()
            .filter(|profile| !profile.is_incognito() && self.engine_profile(profile).is_some())
            .peekable();
        let any_bound = bound.peek().is_some();
        let Some(folder) = bound.find_map(|profile| self.service_profile_dir(profile)) else {
            self.retry_memory_saver(any_bound);
            return;
        };
        {
            let mut bridge = self.bridge.lock();
            bridge.lifecycle.memory_saver_sent = Some(request.clone());
            bridge.lifecycle.memory_saver_retry_at = None;
        }
        let reply = engine.call_service("ac_memory_saver", &folder, &request.to_string());
        let me = self.weak();
        self.spawn(async move {
            if let Err(problem) = reply.await {
                log::debug!("Memory Saver didn't take the settings: {problem}");
                if let Some(me) = me.upgrade() {
                    me.bridge.lock().lifecycle.memory_saver_sent = None;
                    me.retry_memory_saver(true);
                }
            }
        });
    }

    fn retry_memory_saver(&self, retry: bool) {
        self.bridge.lock().lifecycle.memory_saver_retry_at =
            retry.then(|| ardia_state::store::now_ms() + LIFECYCLE_TICK.as_millis() as Millis);
        if retry {
            self.wake_lifecycle();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footprint_sample_keeps_overlapping_credits_and_invalidates_failed_samples() {
        const GIB: u64 = 1 << 30;
        let mut watch = FootprintWatch {
            sample_seq: 1,
            ..Default::default()
        };
        watch.publish_sample(1, Some(4 * GIB), 16 * GIB, MemoryPressure::Normal);
        watch.record_credit(TabId::new("before"), 10, 500 << 20);

        watch.sample_seq = 2;
        watch.record_credit(TabId::new("during"), 20, 700 << 20);
        watch.publish_sample(2, Some(4 * GIB), 16 * GIB, watch.pressure);
        assert_eq!(watch.credited_bytes(|_| true), 700 << 20);

        watch.sample_seq = 3;
        watch.publish_sample(3, Some(4 * GIB), 16 * GIB, watch.pressure);
        assert_eq!(watch.credited_bytes(|_| true), 0);

        let before_fail_pressure = watch.pressure;
        watch.record_credit(TabId::new("stale"), 30, 300 << 20);
        watch.sample_seq = 4;
        assert_eq!(
            watch.publish_sample(4, None, 16 * GIB, before_fail_pressure),
            before_fail_pressure
        );
        assert_eq!(watch.bytes, None);
        assert_eq!(watch.credited_bytes(|_| true), 0);
    }
}
