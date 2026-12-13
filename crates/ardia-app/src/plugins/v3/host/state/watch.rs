use super::*;

struct StateSnapshot {
    tabs: Arc<ardia_state::state::TabMap>,
    windows: Arc<ardia_state::state::WindowMap>,
    groups: Weak<ardia_state::groups::Groups>,
    splits: Weak<ardia_state::state::SplitMap>,
    focus_order: Arc<Vec<WindowId>>,
    profiles: Weak<ardia_state::state::ProfileMap>,
    window_order: Arc<Vec<WindowId>>,
    profile_order: Weak<Vec<ProfileId>>,
    settings: Weak<ardia_state::settings::Settings>,
    history: Weak<ardia_state::state::HistoryMap>,
    bookmarks: Weak<ardia_state::state::BookmarkMap>,
    downloads: Weak<ardia_state::downloads::DownloadList>,
    closed: Weak<ardia_state::closed::ClosedLists>,
}

impl StateSnapshot {
    fn capture(state: &BrowserState) -> Self {
        Self {
            tabs: Arc::clone(&state.tabs),
            windows: Arc::clone(&state.windows),
            groups: Arc::downgrade(&state.groups),
            splits: Arc::downgrade(&state.splits),
            focus_order: Arc::clone(&state.focus_order),
            profiles: Arc::downgrade(&state.profiles),
            window_order: Arc::clone(&state.window_order),
            profile_order: Arc::downgrade(&state.profile_order),
            settings: Arc::downgrade(&state.settings),
            history: Arc::downgrade(&state.history),
            bookmarks: Arc::downgrade(&state.bookmarks),
            downloads: Arc::downgrade(&state.downloads),
            closed: Arc::downgrade(&state.closed),
        }
    }
}

#[derive(Default)]
pub(super) struct StateWatch {
    last: Option<StateSnapshot>,
    history_counts: HashMap<String, usize>,
    profiles: BTreeSet<String>,
}

impl StateWatch {
    pub(super) fn prime(&mut self, state: &Arc<BrowserState>, private_windows: bool) {
        self.history_counts = state
            .history
            .iter()
            .map(|(profile, history)| (profile.clone(), history.len()))
            .collect();
        self.profiles = state
            .profiles
            .keys()
            .filter(|id| private_windows || !id.is_incognito())
            .map(|id| id.to_string())
            .collect();
        self.last = Some(StateSnapshot::capture(state));
    }

    pub(super) fn diff(
        &mut self,
        state: &Arc<BrowserState>,
        history_deleted_profiles: &[ProfileId],
        private_windows: bool,
    ) -> Vec<(&'static str, Value)> {
        let Some(previous) = self.last.replace(StateSnapshot::capture(state)) else {
            self.prime(state, private_windows);
            return Vec::new();
        };
        let mut events = Vec::new();
        let mut topics: Vec<&'static str> = Vec::new();
        let mut changed_tabs = Vec::new();
        let mut removed_tabs = Vec::new();
        if !Arc::ptr_eq(&previous.tabs, &state.tabs) {
            for (id, tab) in state.tabs.iter() {
                if !window_visible(state, &tab.window_id, private_windows) {
                    continue;
                }
                if previous
                    .tabs
                    .get(id)
                    .is_none_or(|old| !Arc::ptr_eq(old, tab))
                {
                    changed_tabs.push(id.to_string());
                }
            }
            for (id, old) in previous.tabs.iter() {
                if visible_in(&previous.windows, &old.window_id, private_windows)
                    && !state.tabs.contains_key(id)
                {
                    removed_tabs.push(id.to_string());
                }
            }
            if !changed_tabs.is_empty() || !removed_tabs.is_empty() {
                topics.push("tabs");
            }
        }
        let mut changed_windows = Vec::new();
        if !Arc::ptr_eq(&previous.windows, &state.windows)
            || !Arc::ptr_eq(&previous.window_order, &state.window_order)
            || !Arc::ptr_eq(&previous.focus_order, &state.focus_order)
        {
            for (id, window) in state.windows.iter() {
                if !window_visible(state, id, private_windows) {
                    continue;
                }
                if previous
                    .windows
                    .get(id)
                    .is_none_or(|old| !Arc::ptr_eq(old, window))
                {
                    changed_windows.push(id.to_string());
                }
            }
            let removed_visible_window = previous.windows.keys().any(|id| {
                visible_in(&previous.windows, id, private_windows)
                    && !state.windows.contains_key(id)
            });
            let visible_order_changed = !previous
                .window_order
                .iter()
                .filter(|id| visible_in(&previous.windows, id, private_windows))
                .eq(state
                    .window_order
                    .iter()
                    .filter(|id| window_visible(state, id, private_windows)));
            let visible_focus_changed = !previous
                .focus_order
                .iter()
                .filter(|id| visible_in(&previous.windows, id, private_windows))
                .eq(state
                    .focus_order
                    .iter()
                    .filter(|id| window_visible(state, id, private_windows)));
            if !changed_windows.is_empty()
                || removed_visible_window
                || visible_order_changed
                || visible_focus_changed
            {
                topics.push("windows");
            }
        }
        let groups_changed = !previous.groups.ptr_eq(&Arc::downgrade(&state.groups));
        if groups_changed {
            topics.push("groups");
        }
        let splits_changed = !previous.splits.ptr_eq(&Arc::downgrade(&state.splits));
        if splits_changed {
            topics.push("splits");
        }
        let profiles_changed = !previous.profiles.ptr_eq(&Arc::downgrade(&state.profiles))
            || !previous
                .profile_order
                .ptr_eq(&Arc::downgrade(&state.profile_order));
        if profiles_changed {
            topics.push("profiles");
        }
        let settings_changed = !previous.settings.ptr_eq(&Arc::downgrade(&state.settings));
        if settings_changed {
            topics.push("settings");
        }
        let history_changed = !previous.history.ptr_eq(&Arc::downgrade(&state.history))
            || !history_deleted_profiles.is_empty();
        if history_changed {
            topics.push("history");
        }
        let bookmarks_changed = !previous.bookmarks.ptr_eq(&Arc::downgrade(&state.bookmarks));
        if bookmarks_changed {
            topics.push("bookmarks");
        }
        let downloads_changed = !previous.downloads.ptr_eq(&Arc::downgrade(&state.downloads));
        if downloads_changed {
            topics.push("downloads");
        }
        let closed_changed = !previous.closed.ptr_eq(&Arc::downgrade(&state.closed));
        if closed_changed {
            topics.push("closed");
        }
        if !topics.is_empty() {
            events.push((
                "changed",
                json!({
                    "topics": topics,
                    "changedTabs": changed_tabs,
                    "removedTabs": removed_tabs,
                    "changedWindows": changed_windows,
                    "groupsChanged": groups_changed,
                    "splitsChanged": splits_changed,
                    "profilesChanged": profiles_changed,
                    "settingsChanged": settings_changed,
                    "historyChanged": history_changed,
                    "bookmarksChanged": bookmarks_changed,
                    "downloadsChanged": downloads_changed,
                    "closedChanged": closed_changed,
                }),
            ));
        }
        if history_changed {
            let mut emitted_engine: BTreeSet<String> = BTreeSet::new();
            for profile in history_deleted_profiles {
                if !private_windows && profile.is_incognito() {
                    continue;
                }
                let engine = state.engine_profile(profile);
                if emitted_engine.insert(engine.clone()) {
                    let before = self.history_counts.get(&engine).copied().unwrap_or(0);
                    let now = state
                        .history
                        .get(&engine)
                        .map_or(0, |history| history.len());
                    events.push((
                        "historyDeleted",
                        json!({
                            "profile": engine,
                            "beforeCount": before,
                            "afterCount": now,
                            "cleared": now == 0,
                        }),
                    ));
                }
            }
            for (profile, history) in state.history.iter() {
                if emitted_engine.contains(profile) {
                    continue;
                }
                let before = self.history_counts.get(profile).copied().unwrap_or(0);
                let now = history.len();
                if now < before {
                    events.push((
                        "historyDeleted",
                        json!({
                            "profile": profile,
                            "beforeCount": before,
                            "afterCount": now,
                            "cleared": now == 0,
                        }),
                    ));
                }
            }
            for (profile, before) in &self.history_counts {
                if emitted_engine.contains(profile) {
                    continue;
                }
                if *before > 0 && !state.history.contains_key(profile) {
                    events.push((
                        "historyDeleted",
                        json!({
                            "profile": profile,
                            "beforeCount": before,
                            "afterCount": 0,
                            "cleared": true,
                        }),
                    ));
                }
            }
            self.history_counts = state
                .history
                .iter()
                .map(|(profile, history)| (profile.clone(), history.len()))
                .collect();
        }
        if profiles_changed {
            let current: BTreeSet<String> = state
                .profiles
                .keys()
                .filter(|id| private_windows || !id.is_incognito())
                .map(|id| id.to_string())
                .collect();
            for removed in self.profiles.difference(&current) {
                events.push(("profileDeleted", json!({ "profileId": removed })));
            }
            self.profiles = current;
        }
        events
    }
}

pub(super) fn watch_state(ctx: &Arc<PluginCtx>) {
    let private_windows = ctx.effective.private_windows;
    let watch = Arc::new(Mutex::new(StateWatch::default()));
    if let Some(state) = ctx.env.state() {
        watch.lock().prime(&state, private_windows);
    }
    let weak: Weak<PluginCtx> = Arc::downgrade(ctx);
    let guard = ctx.env.watch_updates(Box::new(move |update| {
        let Some(ctx) = weak.upgrade() else {
            return;
        };
        if !ctx.alive() {
            return;
        }
        let events = watch.lock().diff(
            &update.state,
            &update.history_deleted_profiles,
            private_windows,
        );
        for (name, payload) in events {
            ctx.emit(MODULE, name, &payload);
        }
    }));
    if let Some(guard) = guard {
        ctx.teardown.on_close(Box::new(move || drop(guard)));
    }
}
