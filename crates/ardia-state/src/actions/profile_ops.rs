use super::*;

impl Tx<'_> {
    pub(super) fn create_profile(
        &mut self,
        name: &str,
        color: Option<ProfileColor>,
        icon: Option<String>,
        wanted: Option<&ProfileId>,
    ) -> Result<ProfileId, ActionError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ActionError::Invalid("a profile needs a name"));
        }
        let reusable = wanted.filter(|id| {
            !id.as_str().is_empty()
                && !id.is_incognito()
                && !self.s.profiles.contains_key(*id)
                && !self
                    .s
                    .persisted
                    .orphaned_profile_data
                    .iter()
                    .any(|left| left == id.as_str())
        });
        let id = reusable.cloned().unwrap_or_else(|| self.ids.profile());
        let color = color.unwrap_or_else(|| {
            ProfileColor::NEW_PROFILE_CYCLE
                [self.s.profiles.len() % ProfileColor::NEW_PROFILE_CYCLE.len()]
        });
        let mut profile = Profile::new(id.clone(), name, color, self.now);
        profile.icon = icon;
        Arc::make_mut(&mut self.s.profiles).insert(id.clone(), Arc::new(profile));
        Arc::make_mut(&mut self.s.profile_order).push(id.clone());
        self.out.changes.note(Topics::PROFILES, false);
        push_unique(&mut self.out.changes.profiles, &id);
        self.out.profile = Some(id.clone());
        Ok(id)
    }

    pub(super) fn update_profile(
        &mut self,
        id: &ProfileId,
        patch: ProfilePatch,
    ) -> Result<(), ActionError> {
        let profiles = Arc::make_mut(&mut self.s.profiles);
        let profile = profiles
            .get_mut(id)
            .map(Arc::make_mut)
            .ok_or_else(|| ActionError::NoProfile(id.to_string()))?;
        if let Some(name) = patch
            .name
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
        {
            profile.name = name;
        }
        if let Some(color) = patch.color {
            let theme = profile.theme.clone();
            if let (Some(theme), Some(presets)) = (theme, profile.preset_themes.as_mut()) {
                presets.insert(profile.color.key().to_owned(), theme);
            }
            profile.color = ColorChoice::Preset(color);
            profile.theme = profile
                .preset_themes
                .as_ref()
                .and_then(|p| p.get(color.key()).cloned());
            profile.theme_cleared &= profile.theme.is_none();
            profile.seen_color = Some(profile.color.clone());
            profile.seen_theme = Some(profile.theme.clone());
        }
        if let Some(icon) = patch.icon {
            if icon != profile.icon {
                profile.switcher_dot = false;
            }
            profile.icon = icon;
        }
        if let Some(theme) = patch.theme {
            profile.theme_cleared = theme.is_none();
            profile.theme = theme;
            if let Some(presets) = profile.preset_themes.as_mut() {
                match &profile.theme {
                    Some(t) => {
                        presets.insert(profile.color.key().to_owned(), Arc::clone(t));
                    }
                    None => {
                        presets.shift_remove(profile.color.key());
                    }
                }
            }
            profile.seen_theme = Some(profile.theme.clone());
        }
        if let Some(collapsed) = patch.pinned_collapsed {
            profile.pinned_collapsed = Some(collapsed);
        }
        if let Some(share) = patch.share_top_apps {
            profile.share_top_apps = share;
        }
        if let Some(sync_tabs) = patch.sync_tabs {
            profile.sync_tabs = sync_tabs;
        }
        if let Some(manager) = patch.password_manager {
            profile.password_manager = manager;
        }
        self.out.changes.note(Topics::PROFILES, false);
        push_unique(&mut self.out.changes.profiles, id);
        Ok(())
    }

    pub(super) fn delete_profile(&mut self, id: &ProfileId) -> Result<(), ActionError> {
        if !self.s.profiles.contains_key(id) {
            return Err(ActionError::NoProfile(id.to_string()));
        }
        let order: Vec<ProfileId> = self
            .s
            .profile_order
            .iter()
            .filter(|p| *p != id && self.s.profiles.contains_key(*p))
            .fold(Vec::new(), |mut acc, p| {
                push_unique(&mut acc, p);
                acc
            });
        let Some(first) = order.first().cloned() else {
            return Err(ActionError::Invalid("the last profile can't be deleted"));
        };
        let private: Vec<WindowId> = self
            .s
            .windows
            .values()
            .filter(|w| w.kind == WindowKind::Incognito && w.profile_id.incognito_original() == *id)
            .map(|w| w.id.clone())
            .collect();
        for w in private {
            self.close_window(&w, false);
        }
        let fallback = if self.s.settings.default_profile_id == id.as_str() {
            first
        } else {
            ProfileId::new(&self.s.settings.default_profile_id)
        };
        let windows: Vec<WindowId> = self.s.windows.keys().cloned().collect();
        for window in windows {
            let showing = self.s.windows.get(&window).filter(|w| w.profile_id == *id);
            let Some(w) = showing.cloned() else { continue };
            if !w.kind.has_tabs() {
                if let Some(w) = self.window_mut(&w.id) {
                    w.profile_id = fallback.clone();
                }
                continue;
            }
            let other = w
                .tab_ids
                .iter()
                .filter_map(|t| self.s.tabs.get(t))
                .find(|t| t.profile_id != *id)
                .map(|t| {
                    w.active_tab_ids
                        .get(&t.profile_id)
                        .cloned()
                        .unwrap_or_else(|| t.id.clone())
                });
            match other {
                Some(tab) => self.activate(&tab),
                None => {
                    let tab = self.new_tab(
                        &w.id,
                        NewTab {
                            profile: Some(fallback.clone()),
                            background: true,
                            ..NewTab::default()
                        },
                    )?;
                    self.activate(&tab);
                }
            }
        }
        let doomed: Vec<TabId> = self
            .s
            .tabs
            .values()
            .filter(|t| t.profile_id == *id)
            .map(|t| t.id.clone())
            .collect();
        self.remove_tabs(&doomed, false);
        let engine = self.s.engine_profile(id);
        let engine_left = !order.iter().any(|p| self.s.engine_profile(p) == engine);
        if self.s.groups.values().any(|g| g.profile_id == *id) {
            let kept: groups::Groups = self
                .s
                .groups
                .iter()
                .filter(|(_, g)| g.profile_id != *id)
                .map(|(k, g)| (k.clone(), Arc::clone(g)))
                .collect();
            self.set_groups(kept);
        }
        Arc::make_mut(&mut self.s.profiles).shift_remove(id);
        self.s.profile_order = Arc::new(order);
        let stale: Vec<WindowId> = self
            .s
            .windows
            .values()
            .filter(|w| w.active_tab_ids.contains_key(id))
            .map(|w| w.id.clone())
            .collect();
        for w in stale {
            if let Some(w) = self.window_mut(&w) {
                w.active_tab_ids.shift_remove(id);
            }
        }
        let persisted = Arc::make_mut(&mut self.s.persisted);
        persisted.parked_pins.shift_remove(id);
        persisted.pin_choices.shift_remove(id.as_str());
        persisted.pin_sync.shift_remove(id.as_str());
        if engine_left && !persisted.orphaned_profile_data.contains(&engine) {
            persisted.orphaned_profile_data.push(engine.clone());
        }
        if engine_left {
            Arc::make_mut(&mut self.s.history).shift_remove(&engine);
            Arc::make_mut(&mut self.s.bookmarks).shift_remove(&engine);
            let looks = self.s.orphaned_folder_looks(&engine);
            self.forget_folder_looks(&engine, &looks);
            if self.s.typed_redirects.profiles().any(|(e, _)| e == engine) {
                Arc::make_mut(&mut self.s.typed_redirects).forget(&engine);
                self.out.changes.note(Topics::TYPED_REDIRECTS, false);
            }
            self.out
                .changes
                .note(Topics::HISTORY | Topics::BOOKMARKS, false);
        }
        let closed = self.closed_mut();
        closed.tabs.retain(|c| c.tab.profile_id != *id);
        closed.cleaned_tabs.retain(|c| c.tab.profile_id != *id);
        closed
            .groups
            .retain(|c| c.tabs.iter().all(|t| t.profile_id != *id));
        closed
            .deleted_groups
            .retain(|c| c.tabs.iter().all(|t| t.profile_id != *id));
        closed.windows = closed
            .windows
            .iter()
            .filter_map(|c| c.without_profile(id))
            .collect();
        let settings = Arc::make_mut(&mut self.s.settings);
        settings.default_profile_id = fallback.to_string();
        settings.never_translate_sites.shift_remove(id.as_str());
        if self.s.last_profile_id.as_ref() == Some(id) {
            self.s.last_profile_id = Some(fallback);
        }
        let empty: Vec<WindowId> = self
            .s
            .windows
            .values()
            .filter(|w| {
                w.kind.has_tabs()
                    && !w.tab_ids.iter().any(|t| {
                        self.s
                            .tabs
                            .get(t)
                            .is_some_and(|t| t.profile_id == w.profile_id)
                    })
            })
            .map(|w| w.id.clone())
            .collect();
        for w in empty {
            self.new_tab(&w, NewTab::default())?;
        }
        self.out.changes.note(
            Topics::PROFILES | Topics::SETTINGS | Topics::PINS | Topics::FOCUS,
            false,
        );
        push_unique(&mut self.out.changes.profiles, id);
        self.note_sync_retired(id);
        Ok(())
    }

    pub(super) fn set_site_muted(&mut self, tab: &TabId, muted: bool) -> Result<(), ActionError> {
        let tab = self.require_tab(tab)?;
        let host = crate::omnibox::url::host_of(&tab.url);
        if host.is_empty() {
            return Ok(());
        }
        if tab.is_incognito() {
            let windows = Arc::clone(&self.s.windows);
            let mutes = Arc::make_mut(&mut self.s.private_site_mutes);
            mutes.retain(|window, _| windows.contains_key(window));
            let own = mutes.entry(tab.window_id.clone()).or_default();
            if own.get(&host) == Some(&muted) {
                return Ok(());
            }
            own.insert(host, muted);
            self.note_tab(&tab.id, Topics::TABS, false);
            return Ok(());
        }
        let mut sites: Vec<String> = self
            .s
            .settings
            .muted_sites
            .iter()
            .filter(|h| **h != host)
            .cloned()
            .collect();
        if muted {
            sites.push(host);
        }
        self.update_settings(&SettingsPatch::new().set("mutedSites", sites), false);
        Ok(())
    }

    pub(super) fn write_settings(
        &mut self,
        patch: &SettingsPatch,
        from_sync: bool,
        inferring: bool,
    ) {
        let patch_len = patch.0.len();
        let known = |value: &serde_json::Value| {
            value.as_str().is_some_and(|id| {
                self.s.profiles.contains_key(id) && !ProfileId::new(id).is_incognito()
            })
        };
        let patch = &SettingsPatch(
            patch
                .0
                .iter()
                .filter(|(key, value)| key != "defaultProfileId" || known(value))
                .cloned()
                .collect(),
        );
        let unknown_profile = patch.0.len() < patch_len;
        let mut settings = (*self.s.settings).clone();
        let mut meta = (*self.s.settings_meta).clone();
        let applied = settings.apply(&mut meta, patch, from_sync, inferring);
        let rejected = applied.rejected.len() + usize::from(unknown_profile);
        if rejected > 0 {
            self.out
                .counts
                .push(("settings_writes_rejected", rejected as u64));
        }
        if !from_sync && !inferring {
            let before = &self.s.settings;
            let was = &self.s.settings_meta;
            let newly = applied
                .keys
                .iter()
                .filter(|key| !was.chosen_here(key) || before.get(key) != settings.get(key));
            meta.stamp_chosen(newly, self.now as f64);
        }
        let clear_tab_layouts =
            (!from_sync && !inferring && applied.keys.iter().any(|key| key == "tabLayout"))
                || applied.tab_layout_changed;
        if settings != *self.s.settings || meta != *self.s.settings_meta {
            if !from_sync {
                self.out.counts.extend(setting_choice_counts(
                    &self.s.settings,
                    &settings,
                    inferring,
                ));
            }
            let (was_zoom, page_zoom) = (self.s.settings.page_zoom(), settings.page_zoom());
            self.s.settings = Arc::new(settings);
            self.s.settings_meta = Arc::new(meta);
            self.out.changes.note(Topics::SETTINGS, false);
            if was_zoom.to_bits() != page_zoom.to_bits() {
                self.follow_default_page_zoom(was_zoom, page_zoom);
            }
        }
        self.drop_window_overrides(applied.auto_hide_changed, clear_tab_layouts);
    }

    fn follow_default_page_zoom(&mut self, was: f64, now: f64) {
        let following: Vec<TabId> = self
            .s
            .tabs
            .values()
            .filter(|t| (t.zoom - was).abs() < 1e-3)
            .map(|t| t.id.clone())
            .collect();
        for tab in following {
            let _ = self.edit_tab(&tab, Topics::TABS, false, |t| t.zoom = now);
        }
        let follows = |zoom: f64| (zoom - was).abs() < 1e-3;
        let parked_follow = self
            .s
            .persisted
            .parked_pins
            .values()
            .flat_map(|park| &park.tabs)
            .any(|parked| follows(parked.snapshot.zoom));
        if parked_follow {
            let persisted = Arc::make_mut(&mut self.s.persisted);
            for parked in persisted
                .parked_pins
                .values_mut()
                .flat_map(|park| &mut park.tabs)
            {
                if follows(parked.snapshot.zoom) {
                    parked.snapshot.zoom = now;
                }
            }
            self.out.changes.note(Topics::PINS, false);
        }
        if self.s.closed.snapshots().any(|t| follows(t.zoom)) {
            for snapshot in self.closed_mut().snapshots_mut() {
                if follows(snapshot.zoom) {
                    snapshot.zoom = now;
                }
            }
        }
    }

    fn drop_window_overrides(&mut self, auto_hide: bool, tab_layout: bool) {
        let overrides = |hides: &Option<bool>, layout: &Option<TabLayout>| {
            (auto_hide && hides.is_some()) || (tab_layout && layout.is_some())
        };
        let overridden: Vec<WindowId> = self
            .s
            .windows
            .values()
            .filter(|w| overrides(&w.auto_hide_tabs, &w.tab_layout))
            .map(|w| w.id.clone())
            .collect();
        for id in overridden {
            if let Some(w) = self.window_mut(&id) {
                if auto_hide {
                    w.auto_hide_tabs = None;
                }
                if tab_layout {
                    w.tab_layout = None;
                }
            }
        }
        let saved = self
            .s
            .closed
            .windows
            .iter()
            .any(|c| overrides(&c.window.auto_hide_tabs, &c.window.tab_layout));
        if saved {
            for entry in &mut self.closed_mut().windows {
                if auto_hide {
                    entry.window.auto_hide_tabs = None;
                }
                if tab_layout {
                    entry.window.tab_layout = None;
                }
            }
        }
    }

    pub(super) fn share_profile_data(
        &mut self,
        id: &ProfileId,
        with: &ProfileId,
    ) -> Result<(), ActionError> {
        let source = self
            .s
            .profiles
            .get(with)
            .ok_or_else(|| ActionError::NoProfile(with.to_string()))?;
        let data_id = source
            .data_id
            .clone()
            .unwrap_or_else(|| source.id.as_str().to_owned());
        if id == with {
            return Ok(());
        }
        let profiles = Arc::make_mut(&mut self.s.profiles);
        let profile = profiles
            .get_mut(id)
            .map(Arc::make_mut)
            .ok_or_else(|| ActionError::NoProfile(id.to_string()))?;
        profile.data_id = Some(data_id);
        self.out.changes.note(Topics::PROFILES, false);
        push_unique(&mut self.out.changes.profiles, id);
        Ok(())
    }

    pub(super) fn reorder_profiles(&mut self, order: Vec<ProfileId>) -> Result<(), ActionError> {
        let mut next: Vec<ProfileId> = order
            .into_iter()
            .filter(|p| self.s.profiles.contains_key(p))
            .fold(Vec::new(), |mut acc, p| {
                push_unique(&mut acc, &p);
                acc
            });
        for p in self.s.profile_order.iter() {
            push_unique(&mut next, p);
        }
        self.s.profile_order = Arc::new(next);
        self.out.changes.note(Topics::PROFILES, false);
        Ok(())
    }

    pub(super) fn set_shortcut(
        &mut self,
        id: String,
        shortcut: Option<Shortcut>,
    ) -> Result<(), ActionError> {
        let mut shortcuts = self.s.settings.shortcuts.clone();
        set_override(&mut shortcuts, &id, shortcut.as_ref());
        self.update_settings(&SettingsPatch::new().set("shortcuts", shortcuts), false);
        Ok(())
    }

    pub(super) fn reset_shortcut(&mut self, id: String) -> Result<(), ActionError> {
        let mut shortcuts = self.s.settings.shortcuts.clone();
        reset_override(&mut shortcuts, &id);
        self.update_settings(&SettingsPatch::new().set("shortcuts", shortcuts), false);
        Ok(())
    }
}

impl Tx<'_> {
    pub(super) fn expand_pins_on_pin(&mut self, prev: &BrowserState) {
        if Arc::ptr_eq(&self.s.tabs, &prev.tabs) && Arc::ptr_eq(&self.s.groups, &prev.groups) {
            return;
        }
        let folded: Vec<ProfileId> = self
            .s
            .profiles
            .iter()
            .filter(|(_, p)| p.pinned_collapsed == Some(true))
            .map(|(id, _)| id.clone())
            .collect();
        for profile in folded {
            if entered_pinned_section(self.s, prev, &profile) {
                let _ = self.update_profile(
                    &profile,
                    ProfilePatch {
                        pinned_collapsed: Some(false),
                        ..ProfilePatch::default()
                    },
                );
            }
        }
    }
}

fn pinned_row_in(tab: &Tab, profile: &ProfileId) -> bool {
    &tab.profile_id == profile && tab.pin.as_ref().is_some_and(TabPin::is_row)
}

fn in_pinned_group_of(s: &BrowserState, id: &TabId, profile: &ProfileId) -> bool {
    s.groups
        .values()
        .any(|g| g.pinned && &g.profile_id == profile && g.tab_ids.contains(id))
}

fn pinned_section_tabs(s: &BrowserState, profile: &ProfileId) -> HashSet<TabId> {
    let mut ids: HashSet<TabId> = s
        .groups
        .values()
        .filter(|g| g.pinned && &g.profile_id == profile)
        .flat_map(|g| g.tab_ids.iter().cloned())
        .collect();
    ids.extend(
        s.tabs
            .values()
            .filter(|t| pinned_row_in(t, profile))
            .map(|t| t.id.clone()),
    );
    ids
}

fn entered_pinned_section(s: &BrowserState, prev: &BrowserState, profile: &ProfileId) -> bool {
    if Arc::ptr_eq(&s.groups, &prev.groups) {
        return s.tabs.iter().any(|(id, tab)| {
            prev.tabs.get(id).is_some_and(|was| {
                !Arc::ptr_eq(was, tab)
                    && pinned_row_in(tab, profile)
                    && !pinned_row_in(was, profile)
                    && !in_pinned_group_of(s, id, profile)
            })
        });
    }
    let before = pinned_section_tabs(prev, profile);
    pinned_section_tabs(s, profile)
        .iter()
        .any(|id| prev.tabs.contains_key(id) && !before.contains(id))
}

pub(super) fn setting_choice_counts(
    before: &crate::settings::Settings,
    after: &crate::settings::Settings,
    inferring: bool,
) -> Vec<(&'static str, u64)> {
    let mut counts = Vec::new();
    if before.minimalism_mode != after.minimalism_mode {
        counts.push((
            if after.minimalism_mode {
                "minimalism_turned_on"
            } else {
                "minimalism_turned_off"
            },
            1,
        ));
    }
    if !inferring && before.minimalism_pinned_icons != after.minimalism_pinned_icons {
        counts.push((
            match after.minimalism_pinned_icons {
                crate::settings::MinimalismPinnedIcons::Letters => {
                    "minimalism_pinned_icons_letters"
                }
                crate::settings::MinimalismPinnedIcons::Logos => "minimalism_pinned_icons_logos",
            },
            1,
        ));
    }
    counts
}
