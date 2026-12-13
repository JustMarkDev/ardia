use super::{APP, CycleInput, float, profile_scope};
use crate::companion::adapters::{
    BookmarksAdapter, DeviceAdapter, DeviceTabsAdapter, HISTORY_WINDOW_MS, HistoryAdapter,
    LocalTab, LoginsAdapter, ProfileVisit, SEND_LIFETIME_MS, SendsAdapter, Shared, Work,
    history_expired,
};
use crate::companion::logins::LOGIN_SAVE_LIFETIME_MS;
use crate::companion::state::{CompanionState, Num};
use crate::companion::view::{data_owner, default_profile_id, live_profiles};
use crate::host::{Host, HostTransport};
use crate::js;
use ardia_sync_merge::scope::log_payload;
use ardia_sync_merge::{
    Adapter, Clock, IndexMap, LogFile, Millis, ScopeOptions, SyncScopeArgs, TransportError,
    pull_settled, recover_removed_outgoing, sync_scope,
};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

fn send_deadline(key: &str, value: &Value) -> Option<f64> {
    if !key.starts_with("send:") || value.is_null() {
        return None;
    }
    Some(js::field(value, "at").map_or(f64::NAN, js::to_number) + float(SEND_LIFETIME_MS))
}

fn recovered_sends(file: &LogFile) -> impl Iterator<Item = String> + '_ {
    file.ops
        .iter()
        .filter(|op| op.k.starts_with("send:") && !op.v.is_null())
        .map(|op| op.k.clone())
}

fn note_recovered_sends(c: &mut CompanionState, keys: Vec<String>, now: Millis) {
    for key in keys {
        c.published_sends.insert(key, Num(float(now)));
    }
}

pub(super) struct Run<'a> {
    pub(super) host: &'a dyn Host,
    pub(super) clock: Clock,
    pub(super) device: String,
    pub(super) now: Millis,
    pub(super) retiring: bool,
    pub(super) published: usize,
    pub(super) changed: usize,
    pub(super) pending: u64,
    pub(super) recovered: bool,
}

impl Run<'_> {
    fn scope(
        &mut self,
        c: &mut CompanionState,
        scope: &str,
        mut adapters: Vec<Box<dyn Adapter + '_>>,
        profile: bool,
    ) -> Result<(), TransportError> {
        let state = c.scopes.entry(scope.to_owned()).or_default();
        let passes = if self.retiring && !state.joined { 2 } else { 1 };
        let transport = HostTransport { host: self.host };
        let now = self.now;
        let now_fn = move || now;
        let expired = |key: &str, value: &Value, at: Millis| history_expired(key, value, at);
        let deadline = |key: &str, value: &Value| send_deadline(key, value);
        let recovered = RefCell::new(Vec::new());
        let host = self.host;
        let mut remaining = 0;
        let mut outcome = Ok(());
        for _ in 0..passes {
            let persist = move |batches: &[LogFile]| -> Result<(), TransportError> {
                let payloads: Vec<String> = batches.iter().map(log_payload).collect();
                host.persist_journal(scope, &payloads)
                    .map_err(|_| TransportError::Failed("couldn't save the sync journal".into()))
            };
            let note = |file: &LogFile| recovered.borrow_mut().extend(recovered_sends(file));
            let options = ScopeOptions {
                persist: Some(Box::new(persist)),
                compact_after_files: usize::MAX,
                expired: profile.then_some(&expired as &dyn Fn(&str, &Value, Millis) -> bool),
                write_deadline: profile
                    .then_some(&deadline as &dyn Fn(&str, &Value) -> Option<f64>),
                on_outgoing_recovery: Some(Box::new(note)),
                ..ScopeOptions::default()
            };
            match sync_scope(SyncScopeArgs {
                scope,
                state,
                transport: &transport,
                adapters: &mut adapters,
                clock: &mut self.clock,
                device: &self.device,
                now: &now_fn,
                options,
            }) {
                Ok(result) => {
                    self.published += result.published;
                    self.changed += result.changed;
                    remaining = result.pending;
                }
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        if outcome.is_ok() {
            self.pending += remaining;
            state
                .unapplied
                .retain(|k| adapters.iter().any(|a| k.starts_with(a.prefix())));
            c.pulled.insert(scope.to_owned(), true);
        }
        note_recovered_sends(c, recovered.into_inner(), now);
        outcome
    }

    fn recover_removed(
        &mut self,
        c: &mut CompanionState,
        live: &[String],
    ) -> Result<(), TransportError> {
        let Some(app) = c.scopes.get(APP).filter(|app| app.joined) else {
            return Ok(());
        };
        let discard_absent = pull_settled(app);
        let removed: Vec<String> = c
            .scopes
            .iter()
            .filter(|(scope, state)| {
                state.journal.as_ref().is_some_and(|j| !j.is_empty())
                    && scope
                        .strip_prefix("p:")
                        .is_some_and(|id| !live.iter().any(|live| live == id))
            })
            .map(|(scope, _)| scope.clone())
            .collect();
        let transport = HostTransport { host: self.host };
        for scope in removed {
            let Some(state) = c.scopes.get_mut(&scope) else {
                continue;
            };
            let mut keys = Vec::new();
            let settled = recover_removed_outgoing(
                state,
                &transport,
                &scope,
                self.now,
                &|key| key.starts_with("send:"),
                discard_absent,
                &mut |file| keys.extend(recovered_sends(file)),
            );
            note_recovered_sends(c, keys, self.now);
            self.recovered |= settled?;
        }
        Ok(())
    }
}

fn profile_of(
    profiles: &IndexMap<String, Value>,
    fallback: Option<&String>,
    p: Option<&String>,
) -> Option<String> {
    p.filter(|p| !p.is_empty() && profiles.contains_key(*p))
        .or(fallback)
        .cloned()
}

fn prune_queued_logins(c: &mut CompanionState, work: &Shared, now: f64) {
    let app = c.scopes.get(APP);
    let profiles = live_profiles(app);
    work.lock().logins.retain(|l| {
        now - l.at.0 < float(LOGIN_SAVE_LIFETIME_MS)
            && profiles.contains_key(&l.profile)
            && profile_scope(&data_owner(app, &l.profile)) == l.scope
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "mirrors the TypeScript cycle step by step"
)]
pub(super) fn scopes_run(
    c: &mut CompanionState,
    work: &Shared,
    input: &CycleInput,
    run: &mut Run,
) -> Result<(), TransportError> {
    let ghosts: Vec<String> = c.ghosts.iter().map(|g| g.id.clone()).collect();
    let device = run.device.clone();
    let now = float(run.now);
    run.scope(
        c,
        APP,
        vec![Box::new(DeviceAdapter::new(
            &device,
            &input.name,
            run.retiring,
            &ghosts,
        ))],
        false,
    )?;
    prune_queued_logins(c, work, now);
    if run.retiring {
        let profile_scopes: Vec<String> = c
            .scopes
            .keys()
            .filter(|s| s.starts_with("p:"))
            .cloned()
            .collect();
        for scope in profile_scopes {
            let adapters: Vec<Box<dyn Adapter>> = vec![
                Box::new(DeviceTabsAdapter::new(
                    &device,
                    &input.name,
                    Some(Vec::new()),
                    true,
                    &ghosts,
                )),
                Box::new(LoginsAdapter {
                    scope: scope.clone(),
                    work: Arc::clone(work),
                }),
            ];
            run.scope(c, &scope, adapters, true)?;
        }
        return Ok(());
    }
    let app = c.scopes.get(APP);
    let profiles = live_profiles(app);
    let fallback = default_profile_id(&profiles);
    let owner: IndexMap<String, String> = profiles
        .keys()
        .map(|id| (id.clone(), data_owner(app, id)))
        .collect();
    let mut tabs_of: IndexMap<String, Vec<LocalTab>> = IndexMap::new();
    for t in input.tabs.iter().flatten() {
        if let Some(p) = profile_of(&profiles, fallback.as_ref(), t.p.as_ref()) {
            tabs_of.entry(p).or_default().push(t.clone());
        }
    }
    let mut visits_of: IndexMap<String, Vec<ProfileVisit>> = IndexMap::new();
    {
        let mut w = work.lock();
        for v in input.visits.iter().flatten() {
            let Some(p) = profile_of(&profiles, fallback.as_ref(), v.p.as_ref()) else {
                continue;
            };
            let o = owner.get(&p).cloned().unwrap_or_else(|| p.clone());
            visits_of.entry(o.clone()).or_default().push(ProfileVisit {
                visit: v.clone(),
                profile: p,
            });
            let newest =
                v.vt.iter()
                    .filter(|t| t.is_finite())
                    .fold(f64::NEG_INFINITY, |m, t| m.max(*t));
            let mine = w.visited.entry(profile_scope(&o)).or_default();
            if newest.is_finite() && newest > mine.get(&v.u).map_or(f64::NEG_INFINITY, |n| n.0) {
                mine.insert(v.u.clone(), Num(newest));
            }
        }
    }
    let mut ids: Vec<String> = profiles.keys().cloned().collect();
    ids.sort_by(|a, b| js::order(a, b));
    for id in &ids {
        let scope = profile_scope(id);
        let owns_data = owner.get(id) == Some(id);
        {
            let mut w = work.lock();
            let floors = w.floors.entry(scope.clone()).or_default();
            floors.retain(|_, at| {
                at.0.partial_cmp(&(now - float(HISTORY_WINDOW_MS)))
                    != Some(std::cmp::Ordering::Less)
            });
            let mine = w.visited.entry(scope.clone()).or_default();
            mine.retain(|_, at| {
                at.0.partial_cmp(&(now - float(HISTORY_WINDOW_MS)))
                    != Some(std::cmp::Ordering::Less)
            });
        }
        c.scopes.entry(scope.clone()).or_default();
        let tabs = input
            .tabs
            .as_ref()
            .map(|_| tabs_of.get(id).cloned().unwrap_or_default());
        let mut adapters: Vec<Box<dyn Adapter>> = vec![
            Box::new(DeviceTabsAdapter::new(
                &device,
                &input.name,
                tabs,
                false,
                &ghosts,
            )),
            Box::new(SendsAdapter {
                scope: scope.clone(),
                work: Arc::clone(work),
            }),
        ];
        if owns_data {
            let mut sharing: Vec<String> = ids
                .iter()
                .filter(|p| owner.get(*p) == Some(id))
                .cloned()
                .collect();
            sharing.sort_by(|a, b| js::order(a, b));
            adapters.push(Box::new(HistoryAdapter {
                scope: scope.clone(),
                visits: visits_of.shift_remove(id).unwrap_or_default(),
                profiles: sharing,
                work: Arc::clone(work),
                has_visits: input.visits.is_some(),
                pulled: c.pulled.get(&scope).copied().unwrap_or(false),
                extracts: 0,
            }));
            adapters.push(Box::new(BookmarksAdapter {
                scope: scope.clone(),
                work: Arc::clone(work),
            }));
            adapters.push(Box::new(LoginsAdapter {
                scope: scope.clone(),
                work: Arc::clone(work),
            }));
        }
        run.scope(c, &scope, adapters, true)?;
        let mut w = work.lock();
        if w.floors.get(&scope).is_some_and(IndexMap::is_empty) {
            w.floors.shift_remove(&scope);
        }
        if w.visited.get(&scope).is_some_and(IndexMap::is_empty) {
            w.visited.shift_remove(&scope);
        }
    }
    run.recover_removed(c, &ids)?;
    let fetched: HashSet<&String> = input.fetched_due.iter().collect();
    let mut w = work.lock();
    let Work { due, visited, .. } = &mut *w;
    for (scope, urls) in due.iter_mut() {
        let mine = visited.get(scope);
        urls.retain(|url, _| !fetched.contains(url) && mine.is_some_and(|m| m.contains_key(url)));
    }
    due.retain(|_, urls| !urls.is_empty());
    Ok(())
}
