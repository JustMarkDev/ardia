use super::{Action, AppCoordinator, PageKind, PageUpdate, TabId, engine_profile_gone, shown_tabs};

impl AppCoordinator {
    pub(crate) fn retry_unmaterialized_tab(&self, tab: &TabId, ignore_cache: bool) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let url = listed
            .live
            .navigation
            .as_deref()
            .filter(|url| !url.is_empty())
            .unwrap_or(listed.url.as_str());
        let closing = {
            let bridge = self.bridge.lock();
            bridge.runtime(tab).closing
                || bridge
                    .windows
                    .by_left(&listed.window_id)
                    .is_some_and(|w| bridge.closing_windows.contains_key(w))
        };
        if listed.page.is_asleep()
            || matches!(listed.page.kind, PageKind::Frozen { .. })
            || ardia_ui::InternalPage::of(url).is_some()
            || self.is_webkit_page(tab)
            || (self.offers_webkit()
                && ardia_state::engines::tab_engine(&state, tab.as_str())
                    != ardia_state::model::PageEngine::Chromium)
            || closing
        {
            return;
        }
        let shown = state
            .window(listed.window_id.as_str())
            .is_some_and(|window| shown_tabs(&state, window).contains(tab));
        let keeps_hidden = crate::tab_lifecycle::keeps_hidden_page(listed);
        let reloading_restore = listed.page.kind == PageKind::Idle
            && listed.live.navigation.is_none()
            && !url.is_empty()
            && !listed.live.peek
            && self
                .bridge
                .lock()
                .runtime(tab)
                .engine
                .pending_restore
                .is_some();
        if (!shown || reloading_restore) && !keeps_hidden {
            if url.is_empty() || listed.live.peek {
                return;
            }
            self.dispatch_quietly(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    url: Some(url.to_owned()),
                    discarded: Some(false),
                    ..PageUpdate::default()
                },
            });
        }
        self.clear_profile_failures(&listed.profile_id);
        self.bridge.lock().defer_reload(tab, ignore_cache);
        if let Some(engine) = self.engine().filter(|engine| engine.is_started()) {
            if let Some(engine_profile) = self.engine_profile(&listed.profile_id)
                && engine_profile_gone(engine.as_ref(), engine_profile)
            {
                self.recover_stale_engine_profile(engine_profile, &listed.profile_id);
            }
            if listed.profile_id.is_incognito() {
                let original = listed.profile_id.incognito_original();
                if let Some(engine_profile) = self.engine_profile(&original)
                    && engine_profile_gone(engine.as_ref(), engine_profile)
                {
                    self.recover_stale_engine_profile(engine_profile, &original);
                }
            }
        }
        if self.side().is_some() && self.is_started() {
            self.reconcile();
        } else {
            self.mark_dirty();
        }
    }
}
