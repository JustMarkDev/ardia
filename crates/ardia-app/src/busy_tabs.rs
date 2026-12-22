use std::collections::{HashMap, HashSet};

use ardia_engine::EngineTabId;
use ardia_state::actions::Action;
use ardia_state::model::{Millis, PageKind};
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::Tab;
use ardia_state::windows::{Toast, ToastKind, WindowKind};
use ardia_state::{BrowserState, TabId, WindowId};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

mod sites;

pub use sites::{kept_active, site_to_keep_active, toast_name, warning_title};

pub const BUSY_TICK_MS: Millis = 20_000;
pub const QUIET_TICK_MS: Millis = BUSY_TICK_MS * 3;
pub const HOT_CORES: f64 = 0.7;
pub const SUSTAINED_MS: Millis = 120_000;
const COOL_CORES: f64 = 0.15;
const LONGEST_GAP_MS: Millis = QUIET_TICK_MS * 5 / 2;
const OWNERS_FRESH_MS: Millis = 5 * 60_000;
const QUIET_AFTER_WARNING_MS: Millis = 120 * 60_000;
const WARNING_HOLD_MS: Millis = 20_000;
const CONFIRM_MS: Millis = 2_600;
const ICON: &str = "bolt.fill";
const ASLEEP_ICON: &str = "moon.zzz";

pub use ardia_ui::popovers::toast::{BUSY_TAB_ACTION, BUSY_TAB_KEEP, BUSY_TAB_SLEEP};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CpuReading {
    pub pid: i32,
    pub started: f64,
    pub cpu_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Reading {
    at: Millis,
    cpu_ms: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessHeat {
    pub started: f64,
    readings: Vec<Reading>,
    pub cores: f64,
    pub busy_since: Option<Millis>,
}

fn cpu_at(window: &[Reading], at: Millis) -> Option<f64> {
    let before = window.first()?;
    if before.at > at {
        return None;
    }
    let Some(after) = window.iter().find(|r| r.at >= at) else {
        return Some(before.cpu_ms);
    };
    if after == before {
        return Some(before.cpu_ms);
    }
    Some(
        before.cpu_ms
            + (after.cpu_ms - before.cpu_ms) * (at - before.at) as f64
                / (after.at - before.at) as f64,
    )
}

pub fn read_heat(
    prev: &HashMap<i32, ProcessHeat>,
    readings: &[CpuReading],
    now: Millis,
    hot_cores: f64,
) -> HashMap<i32, ProcessHeat> {
    let mut next = HashMap::new();
    let mut seen = HashSet::new();
    for r in readings {
        let valid = r.pid > 0
            && r.started.is_finite()
            && r.started >= 0.0
            && r.cpu_ms.is_finite()
            && r.cpu_ms >= 0.0
            && seen.insert(r.pid);
        if !valid {
            continue;
        }
        let was = prev.get(&r.pid);
        let last = was.and_then(|w| w.readings.last()).copied();
        let continued = match (was, last) {
            (Some(was), Some(last)) => {
                was.started == r.started
                    && now > last.at
                    && now - last.at <= LONGEST_GAP_MS
                    && r.cpu_ms >= last.cpu_ms
            }
            _ => false,
        };
        let kept: &[Reading] = match (continued, was) {
            (true, Some(was)) => &was.readings,
            _ => &[],
        };
        let mut from = 0;
        while from + 1 < kept.len() && kept[from + 1].at <= now - SUSTAINED_MS {
            from += 1;
        }
        let mut window: Vec<Reading> = kept[from..].to_vec();
        window.push(Reading {
            at: now,
            cpu_ms: r.cpu_ms,
        });
        let cores = match (continued, last) {
            (true, Some(last)) => (r.cpu_ms - last.cpu_ms) / (now - last.at) as f64,
            _ => 0.0,
        };
        let busy = cpu_at(&window, now - SUSTAINED_MS)
            .is_some_and(|at_cutoff| (r.cpu_ms - at_cutoff) / SUSTAINED_MS as f64 >= hot_cores);
        let busy_since = busy.then(|| was.and_then(|w| w.busy_since).unwrap_or(now));
        next.insert(
            r.pid,
            ProcessHeat {
                started: r.started,
                readings: window,
                cores,
                busy_since,
            },
        );
    }
    next
}

pub fn sustained_busy(heat: &HashMap<i32, ProcessHeat>) -> Vec<i32> {
    let mut pids: Vec<i32> = heat
        .iter()
        .filter(|(_, h)| h.busy_since.is_some())
        .map(|(pid, _)| *pid)
        .collect();
    pids.sort_unstable();
    pids
}

#[derive(Clone, Debug, Default)]
pub struct Owner {
    started: f64,
    at: Millis,
    tab_ids: Vec<TabId>,
    urls: HashMap<TabId, String>,
}

#[derive(Clone, Debug)]
struct Warning {
    window: WindowId,
    pid: i32,
    started: f64,
    tab_ids: Vec<TabId>,
    warned_urls: HashMap<TabId, String>,
    site: Option<String>,
    name: String,
    generation: u64,
}

#[derive(Debug, Default)]
pub struct BusyBook {
    heat: HashMap<i32, ProcessHeat>,
    owners: HashMap<i32, Owner>,
    hidden_since: HashMap<TabId, Millis>,
    quiet_until: HashMap<TabId, Millis>,
    kept_tabs: HashSet<TabId>,
    warnings: HashMap<u64, Warning>,
    pub(crate) ticking: bool,
    generation: u64,
    pub(crate) last_tick_at: Option<Millis>,
    watching: Option<bool>,
    sites: Option<Vec<String>>,
}

fn note_busy_tab(consent: &crate::counted::Token, field: &'static str) {
    ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
}

impl BusyBook {
    fn drop_work(&mut self) {
        self.hidden_since.clear();
        self.generation += 1;
        self.heat.clear();
        self.owners.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepOutcome {
    Gone,
    Shown,
    Already,
    Kept,
    Dropped,
    Asleep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NextTick {
    Idle,
    Immediate,
    At(Millis),
}

impl BusyBook {
    pub(crate) fn next_tick_at(&self) -> NextTick {
        if self.ticking {
            return NextTick::Idle;
        }
        match self.due_at() {
            Some(at) => NextTick::At(at),
            None => NextTick::Immediate,
        }
    }

    fn all_cool(&self) -> bool {
        self.heat.values().all(|heat| heat.cores < COOL_CORES)
    }

    fn cadence_ms(&self) -> Millis {
        if !self.heat.is_empty() && self.all_cool() {
            QUIET_TICK_MS
        } else {
            BUSY_TICK_MS
        }
    }

    fn due_at(&self) -> Option<Millis> {
        let cadence = self.last_tick_at.map(|at| at + self.cadence_ms());
        if !self.all_cool() {
            return cadence;
        }
        let Some(first_hidden) = self.hidden_since.values().min() else {
            return cadence;
        };
        let hidden_long_enough = first_hidden + BUSY_TICK_MS;
        Some(cadence.map_or(hidden_long_enough, |at| at.max(hidden_long_enough)))
    }

    fn due(&self, now: Millis) -> bool {
        self.due_at().is_none_or(|at| now >= at)
    }

    fn note_hidden(
        &mut self,
        state: &BrowserState,
        shown: &HashSet<TabId>,
        bound: &[TabId],
        now: Millis,
    ) {
        self.hidden_since
            .retain(|id, _| state.tab(id.as_str()).is_some() && !shown.contains(id));
        self.hidden_since.retain(|id, since| {
            state
                .tab(id.as_str())
                .is_none_or(|t| t.last_active_at < *since)
        });
        for id in bound {
            if state.tab(id.as_str()).is_some() && !shown.contains(id) {
                self.hidden_since.entry(id.clone()).or_insert(now);
            }
        }
    }
}

impl AppCoordinator {
    pub(crate) fn watching_busy_tabs(&self, state: &BrowserState) -> bool {
        state.settings.busy_tab_warnings && !self.is_shutting_down()
    }

    pub(crate) fn shown_family(&self, state: &BrowserState) -> HashSet<TabId> {
        let shown: Vec<TabId> = self
            .shown_or_mounted_everywhere(state)
            .into_iter()
            .collect();
        ardia_state::pin_share::with_shared_family(state, &shown)
            .into_iter()
            .collect()
    }

    fn is_private_tab(state: &BrowserState, tab: &Tab) -> bool {
        tab.is_incognito()
            || state
                .window(tab.window_id.as_str())
                .is_some_and(|w| w.kind == WindowKind::Incognito)
    }

    fn can_sleep_tab(&self, state: &BrowserState, tab: &Tab, shown: &HashSet<TabId>) -> bool {
        let asleep = matches!(tab.page.kind, PageKind::Asleep | PageKind::Frozen { .. })
            || self.bridge.lock().runtime(&tab.id).asleep();
        !tab.url.is_empty()
            && !asleep
            && self.engine_tab(&tab.id).is_some()
            && !shown.contains(&tab.id)
            && state.tab(tab.id.as_str()).is_some()
    }

    fn hidden_and_idle(
        &self,
        state: &BrowserState,
        id: &TabId,
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> bool {
        let Some(tab) = state.tab(id.as_str()) else {
            return false;
        };
        if Self::is_private_tab(state, tab)
            || !self.can_sleep_tab(state, tab, shown)
            || self.tab_in_use(tab)
        {
            return false;
        }
        let since = self
            .bridge
            .lock()
            .lifecycle
            .busy
            .hidden_since
            .get(id)
            .copied();
        since.is_some_and(|since| now - since >= SUSTAINED_MS)
            && now - tab.last_active_at >= SUSTAINED_MS
    }

    fn kept_running(&self, state: &BrowserState, id: &TabId) -> bool {
        self.bridge.lock().lifecycle.busy.kept_tabs.contains(id)
            || state
                .tab(id.as_str())
                .is_some_and(|t| kept_active(&t.url, &state.settings.keep_active_sites))
    }

    fn eligible_to_sleep(
        &self,
        state: &BrowserState,
        id: &TabId,
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> bool {
        self.hidden_and_idle(state, id, shown, now) && !self.kept_running(state, id)
    }

    fn busy_tabs_of(
        &self,
        state: &BrowserState,
        owner: &Owner,
        shown: &HashSet<TabId>,
        now: Millis,
    ) -> Option<Vec<TabId>> {
        if owner.tab_ids.is_empty()
            || !owner
                .tab_ids
                .iter()
                .all(|id| self.hidden_and_idle(state, id, shown, now))
        {
            return None;
        }
        let mut groups: Vec<(String, Vec<TabId>)> = Vec::new();
        for id in &owner.tab_ids {
            let host = state
                .tab(id.as_str())
                .and_then(|t| site_to_keep_active(&t.url))
                .unwrap_or_default();
            match groups.iter_mut().find(|(h, _)| *h == host) {
                Some((_, ids)) => ids.push(id.clone()),
                None => groups.push((host, vec![id.clone()])),
            }
        }
        let quiet = |id: &TabId| {
            self.bridge
                .lock()
                .lifecycle
                .busy
                .quiet_until
                .get(id)
                .is_some_and(|until| *until > now)
        };
        groups.into_iter().map(|(_, ids)| ids).find(|ids| {
            !ids.iter()
                .any(|id| self.kept_running(state, id) || quiet(id))
        })
    }

    pub(crate) fn note_tab_left_screen(&self, tab: &TabId) {
        let now = ardia_state::store::now_ms();
        let mut bridge = self.bridge.lock();
        let busy = &mut bridge.lifecycle.busy;
        if busy.watching == Some(true) {
            busy.hidden_since.entry(tab.clone()).or_insert(now);
        }
    }

    pub(crate) fn note_busy_settings(&self, state: &BrowserState) {
        let on = state.settings.busy_tab_warnings;
        let (turned_off, warned) = {
            let mut bridge = self.bridge.lock();
            let busy = &mut bridge.lifecycle.busy;
            let sites = Some(state.settings.keep_active_sites.clone());
            if busy.sites.is_some() && busy.sites != sites {
                busy.kept_tabs.clear();
            }
            busy.sites = sites;
            let before = busy.watching.replace(on);
            let turned_off = before == Some(true) && !on;
            let warned: Vec<(WindowId, u64)> = if turned_off {
                busy.drop_work();
                busy.warnings
                    .drain()
                    .map(|(id, w)| (w.window, id))
                    .collect()
            } else {
                Vec::new()
            };
            (turned_off, warned)
        };
        if turned_off {
            for (window, id) in warned {
                self.dispatch_quietly(Action::DismissToast { window, id });
            }
        }
    }

    pub(crate) fn has_hidden_loaded_tab(
        &self,
        state: &BrowserState,
        shown: &HashSet<TabId>,
    ) -> bool {
        let bound: Vec<TabId> = self.bridge.lock().tabs.lefts();
        bound.iter().any(|id| {
            state.tab(id.as_str()).is_some_and(|t| {
                !Self::is_private_tab(state, t) && self.can_sleep_tab(state, t, shown)
            })
        })
    }

    fn end_busy_tick(&self) {
        self.bridge.lock().lifecycle.busy.ticking = false;
        self.wake_lifecycle();
    }

    pub(crate) fn begin_busy_tick(&self, state: &BrowserState, now: Millis) -> Option<u64> {
        let watching = self.watching_busy_tabs(state);
        {
            let mut bridge = self.bridge.lock();
            let busy = &mut bridge.lifecycle.busy;
            busy.watching
                .get_or_insert(state.settings.busy_tab_warnings);
            if !watching || busy.ticking || !busy.due(now) {
                return None;
            }
        }
        let shown = self.shown_family(state);
        if !self.has_hidden_loaded_tab(state, &shown) {
            return None;
        }
        let bound: Vec<TabId> = self.bridge.lock().tabs.lefts();
        let generation = {
            let mut bridge = self.bridge.lock();
            let busy = &mut bridge.lifecycle.busy;
            if busy.ticking {
                return None;
            }
            busy.note_hidden(state, &shown, &bound, now);
            if !busy.due(now) {
                return None;
            }
            busy.ticking = true;
            busy.last_tick_at = Some(now);
            busy.quiet_until.retain(|_, until| *until > now);
            busy.kept_tabs.retain(|id| state.tab(id.as_str()).is_some());
            busy.generation
        };
        Some(generation)
    }

    pub(crate) fn settle_busy_tick(
        &self,
        readings: Option<Vec<CpuReading>>,
        now: Millis,
        generation: u64,
    ) -> Option<Vec<i32>> {
        ardia_telemetry::counts::count("busy_tab_watch_ticks");
        self.apply_busy_readings(readings, now, generation)
    }

    pub(crate) fn finish_busy_warning(&self, pids: Vec<i32>, now: Millis, generation: u64) {
        if !self.busy_still_wanted(generation) {
            self.end_busy_tick();
            return;
        }
        self.warn_for_busy(pids, now, generation);
    }

    #[cfg(test)]
    pub(crate) fn tend_busy_tabs(&self, state: &BrowserState, now: Millis) {
        let Some(generation) = self.begin_busy_tick(state, now) else {
            return;
        };
        ardia_telemetry::counts::count("busy_tab_watch_ticks");
        let (done, read) = futures::channel::oneshot::channel();
        let sampling = std::thread::Builder::new()
            .name("ardia-child-cpu".into())
            .spawn(move || {
                ardia_platform::scheduling::ThreadRole::Utility.apply();
                let _ = done.send(crate::child_cpu::sample());
            });
        if sampling.is_err() {
            self.end_busy_tick();
            return;
        }
        let me = self.weak();
        self.spawn(async move {
            let readings = read.await.ok().flatten();
            let Some(me) = me.upgrade() else {
                return;
            };
            me.busy_tick_read(readings, now, generation);
        });
    }

    fn busy_still_wanted(&self, generation: u64) -> bool {
        let state = self.store().snapshot();
        self.watching_busy_tabs(&state)
            && self.bridge.lock().lifecycle.busy.generation == generation
    }

    fn apply_busy_readings(
        &self,
        readings: Option<Vec<CpuReading>>,
        now: Millis,
        generation: u64,
    ) -> Option<Vec<i32>> {
        let wanted = self.busy_still_wanted(generation);
        let Some(readings) = readings.filter(|_| wanted) else {
            self.bridge.lock().lifecycle.busy.ticking = false;
            return None;
        };
        let state = self.store().snapshot();
        let busy_pids = {
            let mut bridge = self.bridge.lock();
            let busy = &mut bridge.lifecycle.busy;
            busy.heat = read_heat(&busy.heat, &readings, now, HOT_CORES);
            let heat = &busy.heat;
            busy.owners.retain(|pid, owner| {
                heat.get(pid).is_some_and(|h| h.started == owner.started)
                    && owner.tab_ids.iter().all(|id| {
                        state
                            .tab(id.as_str())
                            .is_some_and(|t| owner.urls.get(id) == Some(&t.url))
                    })
            });
            sustained_busy(&busy.heat)
        };
        if busy_pids.is_empty() {
            self.bridge.lock().lifecycle.busy.ticking = false;
            return None;
        }
        Some(busy_pids)
    }

    #[cfg(test)]
    fn busy_tick_read(&self, readings: Option<Vec<CpuReading>>, now: Millis, generation: u64) {
        match self.apply_busy_readings(readings, now, generation) {
            Some(busy_pids) => self.warn_for_busy(busy_pids, now, generation),
            None => self.wake_lifecycle(),
        }
    }

    fn focused_tab_window(state: &BrowserState) -> Option<WindowId> {
        state
            .focus_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
            .cloned()
    }

    fn toast_slot_free(&self, window: &WindowId, allowed: Option<u64>) -> bool {
        let state = self.store().snapshot();
        let now = ardia_state::store::now_ms();
        state.window(window.as_str()).is_some_and(|w| {
            w.chrome
                .toasts
                .iter()
                .filter(|t| t.expires_at.is_none_or(|at| at > now))
                .all(|t| Some(t.id) == allowed)
        })
    }

    pub(crate) fn session_tab_map(&self) -> HashMap<i64, TabId> {
        let Some(engine) = self.engine() else {
            return HashMap::new();
        };
        let bound: Vec<(TabId, EngineTabId)> = self
            .bridge
            .lock()
            .tabs
            .iter()
            .map(|(tab, engine_tab)| (tab.clone(), *engine_tab))
            .collect();
        let mut sessions = HashMap::with_capacity(bound.len());
        for (tab, engine_tab) in &bound {
            if let Ok(info) = engine.tab_info(*engine_tab) {
                sessions.insert(i64::from(info.tab_id), tab.clone());
            }
        }
        sessions
    }

    fn fresh_owners(
        &self,
        pids: Vec<i32>,
        now: Millis,
        then: impl FnOnce(&AppCoordinator, Option<HashMap<i32, Owner>>) + 'static,
    ) {
        ardia_telemetry::counts::count("busy_tab_owner_lookups");
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            then(self, None);
            return;
        };
        let before: HashMap<TabId, String> = self
            .store()
            .snapshot()
            .tabs
            .values()
            .map(|t| (t.id.clone(), t.url.clone()))
            .collect();
        let reply = engine.call_service("ac_tasks_list", "", "{}");
        let me = self.weak();
        self.spawn(async move {
            let tasks = reply.await.ok();
            let Some(me) = me.upgrade() else {
                return;
            };
            let found = tasks.map(|tasks| me.owners_from_tasks(&tasks, &pids, &before, now));
            then(&me, found);
        });
    }

    fn owners_from_tasks(
        &self,
        tasks: &Value,
        pids: &[i32],
        before: &HashMap<TabId, String>,
        now: Millis,
    ) -> HashMap<i32, Owner> {
        let sessions = self.session_tab_map();
        let heat_started: HashMap<i32, f64> = {
            let bridge = self.bridge.lock();
            pids.iter()
                .map(|pid| {
                    (
                        *pid,
                        bridge
                            .lifecycle
                            .busy
                            .heat
                            .get(pid)
                            .map_or(-1.0, |h| h.started),
                    )
                })
                .collect()
        };
        let mut found: HashMap<i32, Owner> = pids
            .iter()
            .map(|pid| {
                (
                    *pid,
                    Owner {
                        started: heat_started[pid],
                        at: now,
                        ..Owner::default()
                    },
                )
            })
            .collect();
        let rows = tasks
            .get("tasks")
            .and_then(Value::as_array)
            .or_else(|| tasks.as_array());
        for task in rows.into_iter().flatten() {
            let Some(pid) = task
                .get("pid")
                .and_then(Value::as_i64)
                .and_then(|p| i32::try_from(p).ok())
            else {
                continue;
            };
            let Some(owner) = found.get_mut(&pid) else {
                continue;
            };
            for id in task
                .get("tabIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(tab) = id.as_i64().and_then(|n| sessions.get(&n)) else {
                    continue;
                };
                if !owner.tab_ids.contains(tab) {
                    owner.tab_ids.push(tab.clone());
                }
            }
        }
        let state = self.store().snapshot();
        found.retain(|_, owner| {
            !owner.tab_ids.iter().any(|id| {
                before.contains_key(id)
                    && state
                        .tab(id.as_str())
                        .is_none_or(|t| Some(&t.url) != before.get(id))
            })
        });
        for owner in found.values_mut() {
            for id in &owner.tab_ids {
                if let Some(t) = state.tab(id.as_str()) {
                    owner.urls.insert(id.clone(), t.url.clone());
                }
            }
        }
        found
    }

    fn warn_for_busy(&self, pids: Vec<i32>, now: Millis, generation: u64) {
        let finish = |me: &AppCoordinator| me.end_busy_tick();
        let state = self.store().snapshot();
        let Some(window) = Self::focused_tab_window(&state) else {
            return finish(self);
        };
        if !self.toast_slot_free(&window, None) {
            return finish(self);
        }
        let stale: Vec<i32> = {
            let bridge = self.bridge.lock();
            let busy = &bridge.lifecycle.busy;
            pids.iter()
                .copied()
                .filter(|pid| {
                    busy.owners.get(pid).is_none_or(|known| {
                        Some(known.started) != busy.heat.get(pid).map(|h| h.started)
                            || now - known.at >= OWNERS_FRESH_MS
                    })
                })
                .collect()
        };
        let asked = stale.clone();
        let none_stale = stale.is_empty();
        let next =
            move |me: &AppCoordinator| me.warn_with_owners(pids, stale, window, now, generation);
        if none_stale {
            next(self);
            return;
        }
        self.fresh_owners(asked, now, move |me, found| {
            let Some(found) = found.filter(|_| me.busy_still_wanted(generation)) else {
                me.end_busy_tick();
                return;
            };
            me.bridge.lock().lifecycle.busy.owners.extend(found);
            next(me);
        });
    }

    fn warn_with_owners(
        &self,
        pids: Vec<i32>,
        stale: Vec<i32>,
        window: WindowId,
        now: Millis,
        generation: u64,
    ) {
        let state = self.store().snapshot();
        let shown = self.shown_family(&state);
        let owners = self.bridge.lock().lifecycle.busy.owners.clone();
        let candidates: Vec<i32> = pids
            .into_iter()
            .filter(|pid| {
                owners
                    .get(pid)
                    .is_some_and(|owner| self.busy_tabs_of(&state, owner, &shown, now).is_some())
            })
            .collect();
        if candidates.is_empty() {
            self.end_busy_tick();
            return;
        }
        let confirming = candidates.clone();
        let confirm = move |me: &AppCoordinator, confirmed: HashMap<i32, Owner>| {
            me.end_busy_tick();
            if !me.busy_still_wanted(generation) || !me.toast_slot_free(&window, None) {
                return;
            }
            let state = me.store().snapshot();
            let shown = me.shown_family(&state);
            for pid in &confirming {
                let Some(owner) = confirmed.get(pid) else {
                    continue;
                };
                let started = me
                    .bridge
                    .lock()
                    .lifecycle
                    .busy
                    .heat
                    .get(pid)
                    .map(|h| h.started);
                if Some(owner.started) != started {
                    continue;
                }
                me.bridge
                    .lock()
                    .lifecycle
                    .busy
                    .owners
                    .insert(*pid, owner.clone());
                if let Some(tabs) = me.busy_tabs_of(&state, owner, &shown, now) {
                    me.warn_about_tabs(&window, *pid, tabs, now, generation);
                    return;
                }
            }
        };
        let all_fresh = candidates.iter().all(|pid| stale.contains(pid));
        if all_fresh {
            let confirmed: HashMap<i32, Owner> = candidates
                .iter()
                .filter_map(|pid| owners.get(pid).map(|o| (*pid, o.clone())))
                .collect();
            confirm(self, confirmed);
            return;
        }
        self.fresh_owners(candidates, now, move |me, found| match found {
            Some(found) => confirm(me, found),
            None => me.end_busy_tick(),
        });
    }

    fn tab_name(state: &BrowserState, id: &TabId, fallback: &Tab) -> String {
        let tab = state.tab(id.as_str()).map_or(fallback, |t| &**t);
        let titled = tab
            .custom_title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&tab.title);
        let name = toast_name(titled);
        if !name.is_empty() {
            return name;
        }
        let site = toast_name(&site_to_keep_active(&tab.url).unwrap_or_default());
        if site.is_empty() {
            "A background tab".into()
        } else {
            site
        }
    }

    fn push_busy_toast(
        &self,
        window: &WindowId,
        message: String,
        icon: &str,
        action: Option<String>,
        hold: Millis,
    ) -> u64 {
        let now = ardia_state::store::now_ms();
        let id = ardia_ui::popovers::toast::next_toast_id();
        self.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast: Toast {
                id,
                kind: ToastKind::Info,
                message,
                action,
                icon: Some(icon.to_owned()),
                created_at: now,
                expires_at: Some(now + hold),
            },
        });
        id
    }

    fn warn_about_tabs(
        &self,
        window: &WindowId,
        pid: i32,
        tab_ids: Vec<TabId>,
        now: Millis,
        generation: u64,
    ) {
        let state = self.store().snapshot();
        let Some(first) = tab_ids
            .first()
            .and_then(|id| state.tab(id.as_str()))
            .cloned()
        else {
            return;
        };
        let Some(started) = self
            .bridge
            .lock()
            .lifecycle
            .busy
            .heat
            .get(&pid)
            .map(|h| h.started)
        else {
            return;
        };
        let site = site_to_keep_active(&first.url);
        let warned_urls: HashMap<TabId, String> = tab_ids
            .iter()
            .filter_map(|id| state.tab(id.as_str()).map(|t| (id.clone(), t.url.clone())))
            .collect();
        let name = Self::tab_name(&state, &first.id, &first);
        let names: Vec<String> = tab_ids
            .iter()
            .map(|id| Self::tab_name(&state, id, &first))
            .collect();
        {
            let mut bridge = self.bridge.lock();
            for id in &tab_ids {
                bridge
                    .lifecycle
                    .busy
                    .quiet_until
                    .insert(id.clone(), now + QUIET_AFTER_WARNING_MS);
            }
        }
        ardia_telemetry::counts::count("busy_tab_warnings");
        let title = warning_title(&names, site.as_deref());
        let id = ardia_ui::popovers::toast::next_toast_id();
        let action = format!("{BUSY_TAB_ACTION}{id}");
        let created = ardia_state::store::now_ms();
        self.bridge.lock().lifecycle.busy.warnings.insert(
            id,
            Warning {
                window: window.clone(),
                pid,
                started,
                tab_ids,
                warned_urls,
                site,
                name,
                generation,
            },
        );
        self.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast: Toast {
                id,
                kind: ToastKind::Info,
                message: title,
                action: Some(action),
                icon: Some(ICON.to_owned()),
                created_at: created,
                expires_at: Some(created + WARNING_HOLD_MS),
            },
        });
        log::info!("a background tab is using a lot of power");
    }

    pub(crate) fn busy_toast_command(&self, command: &str) -> bool {
        if let Some(id) = command
            .strip_prefix(BUSY_TAB_SLEEP)
            .and_then(|id| id.parse::<u64>().ok())
        {
            self.sleep_busy_tabs(id);
            return true;
        }
        if let Some(id) = command
            .strip_prefix(BUSY_TAB_KEEP)
            .and_then(|id| id.parse::<u64>().ok())
        {
            self.keep_busy_tabs_running(id);
            return true;
        }
        false
    }

    fn still_hot(&self, pid: i32, started: f64) -> bool {
        self.bridge
            .lock()
            .lifecycle
            .busy
            .heat
            .get(&pid)
            .is_some_and(|h| h.started == started && h.busy_since.is_some())
    }

    fn sleep_busy_tabs(&self, warning_id: u64) {
        let Some(warning) = self
            .bridge
            .lock()
            .lifecycle
            .busy
            .warnings
            .get(&warning_id)
            .cloned()
        else {
            return;
        };
        let asked = crate::counted::token();
        if !self.busy_still_wanted(warning.generation)
            || !self.still_hot(warning.pid, warning.started)
        {
            return note_busy_tab(&asked, "busy_tab_sleep_moot");
        }
        let now = ardia_state::store::now_ms();
        self.fresh_owners(vec![warning.pid], now, move |me, found| {
            let Some(owner) = found.and_then(|mut f| f.remove(&warning.pid)) else {
                return note_busy_tab(&asked, "busy_tab_sleep_moot");
            };
            if !me.busy_still_wanted(warning.generation)
                || !me.still_hot(warning.pid, warning.started)
            {
                return note_busy_tab(&asked, "busy_tab_sleep_moot");
            }
            let state = me.store().snapshot();
            let shown = me.shown_family(&state);
            let now = ardia_state::store::now_ms();
            let still: Vec<TabId> = warning
                .tab_ids
                .iter()
                .filter(|id| {
                    owner.tab_ids.contains(id) && me.eligible_to_sleep(&state, id, &shown, now)
                })
                .cloned()
                .collect();
            if still.is_empty() {
                return note_busy_tab(&asked, "busy_tab_sleep_moot");
            }
            let outcomes: Vec<SleepOutcome> = still
                .iter()
                .map(|id| {
                    me.sleep_asked(id, |me| {
                        let now_state = me.store().snapshot();
                        let shown = me.shown_family(&now_state);
                        me.busy_still_wanted(warning.generation)
                            && now_state
                                .tab(id.as_str())
                                .is_some_and(|t| Some(&t.url) == warning.warned_urls.get(id))
                            && me.still_hot(warning.pid, warning.started)
                            && me.eligible_to_sleep(
                                &now_state,
                                id,
                                &shown,
                                ardia_state::store::now_ms(),
                            )
                    })
                })
                .collect();
            if outcomes.iter().all(|o| *o == SleepOutcome::Dropped) {
                return note_busy_tab(&asked, "busy_tab_sleep_moot");
            }
            let asleep: Vec<&TabId> = still
                .iter()
                .zip(&outcomes)
                .filter(|(_, o)| **o == SleepOutcome::Asleep)
                .map(|(id, _)| id)
                .collect();
            let kept: Vec<&TabId> = still
                .iter()
                .zip(&outcomes)
                .filter(|(_, o)| **o == SleepOutcome::Kept)
                .map(|(id, _)| id)
                .collect();
            note_busy_tab(
                &asked,
                if asleep.is_empty() {
                    "busy_tab_stayed_awake"
                } else {
                    "busy_tab_slept"
                },
            );
            if !me.busy_still_wanted(warning.generation)
                || !me.toast_slot_free(&warning.window, Some(warning_id))
            {
                return;
            }
            let state = me.store().snapshot();
            let fallback = state.tab(still[0].as_str()).cloned();
            let name_of = |id: &TabId| {
                fallback
                    .as_ref()
                    .map_or_else(|| warning.name.clone(), |f| Self::tab_name(&state, id, f))
            };
            if !asleep.is_empty() {
                let message = if asleep.len() > 1 {
                    format!("{} tabs are asleep", asleep.len())
                } else {
                    format!("“{}” is asleep", name_of(asleep[0]))
                };
                me.push_busy_toast(&warning.window, message, ASLEEP_ICON, None, CONFIRM_MS);
            } else if let Some(first) = kept.first() {
                me.push_busy_toast(
                    &warning.window,
                    format!("“{}” stayed awake", name_of(first)),
                    ICON,
                    None,
                    CONFIRM_MS,
                );
            }
        });
    }

    fn on_warned_site(me: &AppCoordinator, warning: &Warning) -> bool {
        let state = me.store().snapshot();
        warning.tab_ids.iter().all(|id| {
            state
                .tab(id.as_str())
                .is_some_and(|t| site_to_keep_active(&t.url) == warning.site)
        })
    }

    fn keep_busy_tabs_running(&self, warning_id: u64) {
        let Some(warning) = self
            .bridge
            .lock()
            .lifecycle
            .busy
            .warnings
            .get(&warning_id)
            .cloned()
        else {
            return;
        };
        if !self.busy_still_wanted(warning.generation) || !Self::on_warned_site(self, &warning) {
            return;
        }
        ardia_telemetry::counts::count("busy_tab_kept_running");
        let Some(site) = warning.site.clone() else {
            {
                let mut bridge = self.bridge.lock();
                for id in &warning.tab_ids {
                    bridge.lifecycle.busy.kept_tabs.insert(id.clone());
                }
            }
            self.push_busy_toast(
                &warning.window,
                format!("“{}” will keep running", warning.name),
                ICON,
                None,
                CONFIRM_MS,
            );
            return;
        };
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return;
        };
        let reply = engine.call_service(
            "ac_memory_saver",
            "",
            &json!({ "validate": site }).to_string(),
        );
        let me = self.weak();
        self.spawn(async move {
            let valid = reply
                .await
                .ok()
                .and_then(|v| v.get("valid").and_then(Value::as_bool))
                .unwrap_or(false);
            let Some(me) = me.upgrade() else {
                return;
            };
            if !valid
                || !me.busy_still_wanted(warning.generation)
                || !Self::on_warned_site(&me, &warning)
            {
                return;
            }
            let mut sites = me.store().snapshot().settings.keep_active_sites.clone();
            if !sites.contains(&site) {
                sites.push(site.clone());
                me.dispatch_quietly(Action::UpdateSettings {
                    patch: SettingsPatch::new().set("keepActiveSites", sites),
                    from_sync: false,
                });
            }
            let saved = me
                .store()
                .snapshot()
                .settings
                .keep_active_sites
                .contains(&site);
            if saved && me.toast_slot_free(&warning.window, Some(warning_id)) {
                me.push_busy_toast(
                    &warning.window,
                    format!("{} will keep running", toast_name(&site)),
                    ICON,
                    None,
                    CONFIRM_MS,
                );
            }
        });
    }

    pub(crate) fn sleep_asked(
        &self,
        id: &TabId,
        still_wanted: impl Fn(&AppCoordinator) -> bool,
    ) -> SleepOutcome {
        let state = self.store().snapshot();
        let Some(tab) = state.tab(id.as_str()).cloned() else {
            return SleepOutcome::Gone;
        };
        if self.shown_family(&state).contains(id) {
            return SleepOutcome::Shown;
        }
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(id), self.engine()) else {
            return SleepOutcome::Already;
        };
        if self.tab_in_use(&tab) {
            return SleepOutcome::Kept;
        }
        if !still_wanted(self) {
            return SleepOutcome::Dropped;
        }
        let kept_by = engine
            .sleep_if_hidden(engine_tab, 0.0)
            .unwrap_or_else(|_| vec![-1]);
        if kept_by.is_empty() {
            return SleepOutcome::Asleep;
        }
        if !crate::tab_lifecycle::only_automatic_protections(&kept_by) {
            return SleepOutcome::Kept;
        }
        let after = self.store().snapshot();
        if after.tab(id.as_str()).is_none() || self.engine_tab(id) != Some(engine_tab) {
            return SleepOutcome::Gone;
        }
        if self.shown_family(&after).contains(id) {
            return SleepOutcome::Shown;
        }
        if self.tab_in_use(&tab) {
            return SleepOutcome::Kept;
        }
        if !still_wanted(self) {
            return SleepOutcome::Dropped;
        }
        match engine.discard(engine_tab) {
            Ok(true) => SleepOutcome::Asleep,
            _ => SleepOutcome::Kept,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab_lifecycle::tests::World;
    use ardia_engine::BrowserEngine;

    const PID: i32 = 4242;

    fn taken(consent: Option<&ardia_telemetry::Consent>) -> serde_json::Map<String, Value> {
        ardia_telemetry::counts::take(consent)
    }

    fn field(counts: &serde_json::Map<String, Value>, name: &str) -> u64 {
        counts.get(name).and_then(Value::as_u64).unwrap_or(0)
    }

    fn hidden_since(world: &World, tab: &TabId, at: Millis) {
        let store = world.app.store();
        let mut state = (*store.snapshot()).clone();
        let window = state.tab(tab.as_str()).expect("the tab").window_id.clone();
        if let Some(listed) = std::sync::Arc::make_mut(&mut state.tabs).get_mut(tab) {
            std::sync::Arc::make_mut(listed).last_active_at = at;
        }
        if !state.focus_order.contains(&window) {
            std::sync::Arc::make_mut(&mut state.focus_order).insert(0, window);
        }
        store.replace(state);
        let mut bridge = world.app.bridge.lock();
        bridge.lifecycle.busy.hidden_since.insert(tab.clone(), at);
        bridge.lifecycle.busy.last_tick_at = Some(ardia_state::store::now_ms());
    }

    fn heat_up(world: &World, at: Millis) {
        world.app.bridge.lock().lifecycle.busy.heat.insert(
            PID,
            ProcessHeat {
                started: 7.0,
                readings: Vec::new(),
                cores: 1.0,
                busy_since: Some(at),
            },
        );
    }

    fn answer(world: &World, warning: u64, command: &str) {
        assert!(world.app.busy_toast_command(&format!("{command}{warning}")));
        world.pump();
    }

    #[test]
    fn a_busy_tab_watch_tick_is_counted_once_per_tick_that_runs() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(1);
        let now = ardia_state::store::now_ms();
        let tab = world.hidden[0].clone();
        hidden_since(&world, &tab, now - 2 * BUSY_TICK_MS);
        {
            let mut bridge = world.app.bridge.lock();
            bridge
                .lifecycle
                .busy
                .hidden_since
                .insert(tab, now - BUSY_TICK_MS);
            bridge.lifecycle.busy.last_tick_at = None;
        }
        taken(consent.as_ref());
        let state = world.app.store().snapshot();
        world.app.tend_busy_tabs(&state, now);
        world.app.tend_busy_tabs(&state, now + 1);
        assert_eq!(
            field(&taken(consent.as_ref()), "busy_tab_watch_ticks"),
            1,
            "a tick that isn't due yet isn't counted"
        );
        drop(started);
    }

    #[test]
    fn stale_sleep_replies_do_not_discard_a_new_page() {
        let _started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        for flags in 0..8 {
            let world = World::new(1);
            let tab = world.hidden[0].clone();
            let engine_tab = world.engine_tab(&tab);
            let chrome_tab = world.engine.tab_info(engine_tab).unwrap().tab_id;
            world
                .engine
                .set_service_handler("ac_tasks_list", move |_, _| {
                    Ok(json!({ "tasks": [{ "pid": PID, "tabIds": [chrome_tab] }] }))
                });
            let now = ardia_state::store::now_ms();
            hidden_since(&world, &tab, now - 10 * 60_000);
            heat_up(&world, now - 3 * 60_000);
            world.pump();
            let generation = world.app.bridge.lock().lifecycle.busy.generation;
            world.app.warn_for_busy(vec![PID], now, generation);
            world.pump();
            let id = {
                let mut bridge = world.app.bridge.lock();
                let busy = &mut bridge.lifecycle.busy;
                let (&id, warning) = busy.warnings.iter_mut().next().unwrap();
                if flags & 1 != 0 {
                    warning
                        .warned_urls
                        .insert(tab, "https://old.example/".into());
                }
                if flags & 2 != 0 {
                    busy.generation += 1;
                }
                if flags & 4 != 0 {
                    busy.heat.clear();
                }
                id
            };
            taken(consent.as_ref());
            answer(&world, id, BUSY_TAB_SLEEP);
            let counts = taken(consent.as_ref());
            assert_eq!(field(&counts, "busy_tab_slept"), u64::from(flags == 0));
            assert_eq!(field(&counts, "busy_tab_sleep_moot"), u64::from(flags != 0));
        }
    }

    #[test]
    fn a_busy_tab_warning_its_owner_lookups_and_each_answer_are_counted_like_the_old_app() {
        let started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let world = World::new(1);
        let tab = world.hidden[0].clone();
        let engine_tab = world.engine_tab(&tab);
        let chrome_tab = world.engine.tab_info(engine_tab).expect("tab info").tab_id;
        world
            .engine
            .set_service_handler("ac_tasks_list", move |_, _| {
                Ok(json!({ "tasks": [{ "pid": PID, "tabIds": [chrome_tab] }] }))
            });
        let now = ardia_state::store::now_ms();
        hidden_since(&world, &tab, now - 10 * 60_000);
        heat_up(&world, now - 3 * 60_000);
        world.pump();
        taken(consent.as_ref());
        let generation = world.app.bridge.lock().lifecycle.busy.generation;
        world.app.warn_for_busy(vec![PID], now, generation);
        world.pump();
        let warning = *world
            .app
            .bridge
            .lock()
            .lifecycle
            .busy
            .warnings
            .keys()
            .next()
            .expect("a warning");
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "busy_tab_owner_lookups"), 1);
        assert_eq!(field(&counts, "busy_tab_warnings"), 1);

        answer(&world, warning, BUSY_TAB_SLEEP);
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "busy_tab_owner_lookups"), 1);
        assert_eq!(field(&counts, "busy_tab_slept"), 1);
        assert_eq!(field(&counts, "busy_tab_stayed_awake"), 0);

        world.engine.set_soft_keeps(engine_tab, vec![26]);
        answer(&world, warning, BUSY_TAB_SLEEP);
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "busy_tab_stayed_awake"), 1);
        assert_eq!(field(&counts, "busy_tab_slept"), 0);

        world.app.bridge.lock().lifecycle.busy.heat.clear();
        answer(&world, warning, BUSY_TAB_SLEEP);
        let counts = taken(consent.as_ref());
        assert_eq!(field(&counts, "busy_tab_sleep_moot"), 1);
        assert_eq!(
            field(&counts, "busy_tab_owner_lookups"),
            0,
            "a cooled process needs no lookup"
        );

        answer(&world, warning, BUSY_TAB_KEEP);
        assert_eq!(field(&taken(consent.as_ref()), "busy_tab_kept_running"), 1);
        drop(started);
    }

    fn reading(pid: i32, cpu_ms: f64) -> CpuReading {
        CpuReading {
            pid,
            started: 7.0,
            cpu_ms,
        }
    }

    #[test]
    fn a_renderer_is_busy_after_two_minutes_above_seven_tenths_of_a_core() {
        const _: () = assert!(SUSTAINED_MS / BUSY_TICK_MS >= 6);
        const _: () = assert!(LONGEST_GAP_MS > 2 * BUSY_TICK_MS);
        let ticks = SUSTAINED_MS / BUSY_TICK_MS;
        let mut heat = HashMap::new();
        let mut cpu = 0.0;
        for tick in 0..=ticks {
            let now = tick * BUSY_TICK_MS;
            heat = read_heat(&heat, &[reading(9, cpu)], now, HOT_CORES);
            cpu += 0.8 * BUSY_TICK_MS as f64;
            if tick < ticks {
                assert!(sustained_busy(&heat).is_empty(), "tick {tick}");
            }
        }
        assert_eq!(sustained_busy(&heat), vec![9]);
        assert_eq!(heat[&9].busy_since, Some(ticks * BUSY_TICK_MS));
        assert!((heat[&9].cores - 0.8).abs() < 1e-9);
    }

    #[test]
    fn a_light_or_restarted_process_never_counts_as_busy() {
        let mut heat = HashMap::new();
        let mut cpu = 0.0;
        for tick in 0..=14 {
            heat = read_heat(&heat, &[reading(9, cpu)], tick * BUSY_TICK_MS, HOT_CORES);
            cpu += 0.5 * BUSY_TICK_MS as f64;
        }
        assert!(sustained_busy(&heat).is_empty());
        let restarted = CpuReading {
            started: 8.0,
            ..reading(9, cpu * 4.0)
        };
        let heat = read_heat(&heat, &[restarted], 15 * BUSY_TICK_MS, HOT_CORES);
        assert_eq!(heat[&9].readings.len(), 1);
        let gap = read_heat(
            &heat,
            &[reading(9, cpu * 8.0)],
            30 * BUSY_TICK_MS,
            HOT_CORES,
        );
        assert_eq!(gap[&9].readings.len(), 1);
        let bad = read_heat(
            &HashMap::new(),
            &[reading(-1, 1.0), reading(3, f64::NAN)],
            0,
            HOT_CORES,
        );
        assert!(bad.is_empty());
    }

    fn heat_at(cores: f64) -> ProcessHeat {
        ProcessHeat {
            started: 7.0,
            readings: Vec::new(),
            cores,
            busy_since: None,
        }
    }

    #[test]
    fn the_first_sample_waits_until_a_cool_tab_has_been_hidden_a_whole_tick() {
        let tab = TabId::new("hidden");
        let mut book = BusyBook::default();
        assert_eq!(book.next_tick_at(), NextTick::Immediate);
        book.hidden_since.insert(tab, 1_000);
        assert_eq!(book.next_tick_at(), NextTick::At(1_000 + BUSY_TICK_MS));
        assert!(!book.due(1_000 + BUSY_TICK_MS - 1));
        assert!(book.due(1_000 + BUSY_TICK_MS));
        book.heat.insert(PID, heat_at(COOL_CORES - 0.01));
        assert_eq!(book.next_tick_at(), NextTick::At(1_000 + BUSY_TICK_MS));
        book.last_tick_at = Some(500);
        assert_eq!(book.next_tick_at(), NextTick::At(500 + QUIET_TICK_MS));
        book.last_tick_at = Some(5_000);
        assert_eq!(book.next_tick_at(), NextTick::At(5_000 + QUIET_TICK_MS));
    }

    #[test]
    fn a_cool_session_samples_at_the_quiet_cadence_until_a_renderer_warms() {
        const _: () = assert!(LONGEST_GAP_MS > 2 * QUIET_TICK_MS);
        let mut book = BusyBook {
            last_tick_at: Some(1_000),
            ..BusyBook::default()
        };
        assert_eq!(book.next_tick_at(), NextTick::At(1_000 + BUSY_TICK_MS));
        book.heat.insert(PID, heat_at(COOL_CORES - 0.01));
        assert_eq!(book.next_tick_at(), NextTick::At(1_000 + QUIET_TICK_MS));
        book.heat.insert(PID + 1, heat_at(COOL_CORES));
        assert_eq!(book.next_tick_at(), NextTick::At(1_000 + BUSY_TICK_MS));
    }

    #[test]
    fn quiet_samples_a_minute_apart_still_find_a_busy_renderer() {
        let mut heat = HashMap::new();
        let mut cpu = 0.0;
        let ticks = SUSTAINED_MS / QUIET_TICK_MS;
        for tick in 0..=ticks {
            heat = read_heat(&heat, &[reading(9, cpu)], tick * QUIET_TICK_MS, HOT_CORES);
            cpu += 0.8 * QUIET_TICK_MS as f64;
        }
        assert_eq!(sustained_busy(&heat), vec![9]);
    }

    #[test]
    fn a_warm_renderer_keeps_the_regular_cadence() {
        let mut book = BusyBook::default();
        book.hidden_since.insert(TabId::new("hidden"), 1_000);
        book.heat.insert(PID, heat_at(COOL_CORES));
        assert_eq!(book.next_tick_at(), NextTick::Immediate);
        assert!(book.due(1_000));
        book.last_tick_at = Some(900);
        assert_eq!(book.next_tick_at(), NextTick::At(900 + BUSY_TICK_MS));
        book.ticking = true;
        assert_eq!(book.next_tick_at(), NextTick::Idle);
    }

    #[test]
    fn a_reading_that_fails_is_tried_again_on_the_next_tick() {
        let world = World::new(1);
        let now = ardia_state::store::now_ms() + 1;
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.busy.last_tick_at = None;
            bridge.lifecycle.busy.hidden_since.clear();
        }
        let state = world.app.store().snapshot();
        assert!(world.app.begin_busy_tick(&state, now).is_none());
        let first = now + BUSY_TICK_MS;
        let generation = world.app.begin_busy_tick(&state, first).expect("due");
        assert_eq!(world.app.settle_busy_tick(None, first, generation), None);
        assert!(!world.app.bridge.lock().lifecycle.busy.ticking);
        assert!(
            world
                .app
                .begin_busy_tick(&state, first + QUIET_TICK_MS)
                .is_some()
        );
    }

    #[test]
    fn a_freshly_hidden_tab_is_noted_without_sampling_until_a_tick_has_passed() {
        let world = World::new(1);
        let tab = world.hidden[0].clone();
        let now = ardia_state::store::now_ms() + 1;
        {
            let mut bridge = world.app.bridge.lock();
            bridge.lifecycle.busy.last_tick_at = None;
            bridge.lifecycle.busy.hidden_since.clear();
        }
        let state = world.app.store().snapshot();
        assert!(world.app.begin_busy_tick(&state, now).is_none());
        {
            let bridge = world.app.bridge.lock();
            let busy = &bridge.lifecycle.busy;
            assert_eq!(busy.hidden_since.get(&tab), Some(&now));
            assert_eq!(busy.last_tick_at, None);
            assert!(!busy.ticking);
            assert_eq!(busy.next_tick_at(), NextTick::At(now + BUSY_TICK_MS));
        }
        assert!(
            world
                .app
                .begin_busy_tick(&state, now + BUSY_TICK_MS - 1)
                .is_none()
        );
        assert!(
            world
                .app
                .begin_busy_tick(&state, now + BUSY_TICK_MS)
                .is_some()
        );
        let busy = &world.app.bridge.lock().lifecycle.busy;
        assert!(busy.ticking);
        assert_eq!(busy.last_tick_at, Some(now + BUSY_TICK_MS));
    }

    #[test]
    fn kept_sites_match_hosts_subdomains_schemes_and_literals_like_the_old_app() {
        let rules = |r: &[&str]| r.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(kept_active(
            "https://music.youtube.com/x",
            &rules(&["youtube.com"])
        ));
        assert!(kept_active(
            "https://youtube.com/",
            &rules(&["YouTube.com/"])
        ));
        assert!(!kept_active(
            "https://music.youtube.com/",
            &rules(&[".youtube.com"])
        ));
        assert!(kept_active(
            "https://youtube.com/",
            &rules(&[".youtube.com"])
        ));
        assert!(!kept_active(
            "http://youtube.com/",
            &rules(&["https://youtube.com"])
        ));
        assert!(kept_active("http://[::1]:8080/", &rules(&["[::1]"])));
        assert!(!kept_active("http://[::1]/", &rules(&["[0::1]"])));
        assert!(!kept_active("ardia://history", &rules(&["history"])));
        assert!(!kept_active(
            "https://a.example/",
            &rules(&["a.example/path"])
        ));
    }

    #[test]
    fn sites_and_names_read_like_the_old_toasts() {
        assert_eq!(
            site_to_keep_active("https://www.Example.com./a").as_deref(),
            Some("example.com")
        );
        assert_eq!(site_to_keep_active("file:///tmp/a"), None);
        assert_eq!(toast_name("  Inbox\n\t(3)  "), "Inbox (3)");
        assert_eq!(toast_name("a\u{200B}b"), "a b");
        assert_eq!(
            toast_name("A very long tab title that goes on"),
            "A very long tab title t…"
        );
        assert_eq!(
            warning_title(&["YouTube".into()], Some("youtube.com")),
            "“YouTube” is using a lot of power"
        );
        assert_eq!(
            warning_title(&["a".into(), "b".into()], Some("youtube.com")),
            "2 youtube.com tabs are using a lot of power"
        );
        assert_eq!(
            warning_title(&["a".into(), "b".into()], None),
            "2 background tabs are using a lot of power"
        );
    }
}
