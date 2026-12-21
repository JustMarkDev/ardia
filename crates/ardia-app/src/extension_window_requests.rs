use ardia_engine::commands::{ExtensionWindowRequest, ExtensionWindowState};
use ardia_engine::{EngineProfileId, EngineTabId, EngineWindowId};
use ardia_state::actions::{Action, NewTab};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, ProfileId, TabId, WindowId};

use crate::coordinator::{AppCoordinator, ShellEffect};

type Applied = Result<(), String>;

struct WindowWanted {
    tabs: Vec<EngineTabId>,
    urls: Vec<String>,
    focused: bool,
    state: ExtensionWindowState,
    popup: bool,
    profile: Option<EngineProfileId>,
    incognito: bool,
}

fn index_before(
    state: &BrowserState,
    window: &WindowId,
    tab: &TabId,
    before: Option<&TabId>,
) -> usize {
    let Some(listed) = state.window(window.as_str()) else {
        return usize::MAX;
    };
    before
        .filter(|before| *before != tab)
        .and_then(|before| {
            listed
                .tab_ids
                .iter()
                .filter(|id| *id != tab)
                .position(|id| id == before)
        })
        .unwrap_or(usize::MAX)
}

fn refuse_tabs_that_stay(state: &BrowserState, tabs: &[TabId]) -> Applied {
    for tab in tabs {
        let Some(listed) = state.tab(tab.as_str()) else {
            return Err("no such tab".into());
        };
        if listed.profile_id.is_incognito() {
            return Err("a private tab stays in its own window".into());
        }
        if ardia_state::tab_share::shares_tabs(state) || state.in_pinned_container(tab.as_str()) {
            return Err("a tab shown in every window can't move to a new one".into());
        }
    }
    Ok(())
}

impl AppCoordinator {
    pub(crate) fn on_extension_window_request(&self, request: ExtensionWindowRequest) {
        let Some(engine) = self.engine() else {
            return;
        };
        if !engine.presents_extension_windows() {
            log::debug!("an extension window request came from a host that doesn't present them");
            return;
        }
        let id = request.request().to_owned();
        self.bridge.lock().extension_windows.applying = true;
        let applied = match request {
            ExtensionWindowRequest::Unresolvable { error, .. } => Err(error),
            ExtensionWindowRequest::MoveTabs {
                tabs,
                window,
                before,
                ..
            } => self.move_tabs_for_extension(&id, &tabs, window, before),
            ExtensionWindowRequest::CreateWindow {
                tabs,
                urls,
                focused,
                state,
                popup,
                profile,
                incognito,
                ..
            } => self.create_window_for_extension(
                &id,
                WindowWanted {
                    tabs,
                    urls,
                    focused,
                    state,
                    popup,
                    profile,
                    incognito,
                },
            ),
            ExtensionWindowRequest::UpdateWindow {
                window,
                focused,
                state,
                ..
            } => self.update_window_for_extension(&id, window, focused, state),
            ExtensionWindowRequest::RemoveWindow {
                window, profile, ..
            } => self.remove_window_for_extension(window, profile),
        };
        self.bridge.lock().extension_windows.applying = false;
        match applied {
            Ok(()) => {
                ardia_telemetry::counts::count("extension_window_requests_applied");
                self.mark_dirty();
            }
            Err(error) => self.fail_extension_request(engine.as_ref(), &id, &error),
        }
    }

    fn extension_target(&self, engine_window: EngineWindowId) -> Result<WindowId, String> {
        let window = self.state_window(engine_window).ok_or("no such window")?;
        if self
            .bridge
            .lock()
            .closing_windows
            .contains_key(&engine_window)
        {
            return Err("that window is closing".into());
        }
        let state = self.store().snapshot();
        match state.window(window.as_str()) {
            None => Err("that window is closing".into()),
            Some(listed) if !listed.kind.has_tabs() => Err("that window holds no tabs".into()),
            Some(_) => Ok(window),
        }
    }

    fn extension_tabs(&self, tabs: &[EngineTabId]) -> Result<Vec<TabId>, String> {
        let state = self.store().snapshot();
        tabs.iter()
            .map(|engine_tab| {
                let tab = self.state_tab(*engine_tab).ok_or("no such tab")?;
                let listed = state.tab(tab.as_str()).ok_or("no such tab")?;
                let home = self.engine_window(&listed.window_id);
                if home.is_some_and(|home| self.bridge.lock().closing_windows.contains_key(&home)) {
                    return Err("that tab's window is closing".to_owned());
                }
                Ok(tab)
            })
            .collect()
    }

    fn act_for_extension(&self, action: Action) -> Result<ardia_state::actions::Outcome, String> {
        crate::close_warnings::without_warnings(|| self.dispatch_action(action))
            .map_err(|problem| problem.to_string())
    }

    fn move_tabs_for_extension(
        &self,
        request: &str,
        tabs: &[EngineTabId],
        engine_window: EngineWindowId,
        before: Option<EngineTabId>,
    ) -> Applied {
        let window = self.extension_target(engine_window)?;
        let tabs = self.extension_tabs(tabs)?;
        let before = before
            .map(|tab| self.state_tab(tab).ok_or("no such tab"))
            .transpose()?;
        let state = self.store().snapshot();
        let little = state
            .window(window.as_str())
            .is_some_and(|listed| listed.kind == WindowKind::LittleArdia);
        let arriving = tabs.iter().any(|tab| {
            state
                .tab(tab.as_str())
                .is_some_and(|listed| listed.window_id != window)
        });
        if little && arriving {
            return Err("a Little Ardia window holds only its own tab".into());
        }
        self.move_tabs_into(&window, &tabs, before)?;
        self.note_extension_request_done(&window, request, None, false);
        Ok(())
    }

    fn move_tabs_into(&self, window: &WindowId, tabs: &[TabId], before: Option<TabId>) -> Applied {
        if tabs.is_empty() {
            return Ok(());
        }
        let state = self.store().snapshot();
        let mut sources: Vec<(WindowId, Vec<TabId>)> = Vec::new();
        for tab in tabs {
            let source = &state.tab(tab.as_str()).ok_or("no such tab")?.window_id;
            if source == window {
                continue;
            }
            match sources.iter_mut().find(|(from, _)| from == source) {
                Some((_, arriving)) => arriving.push(tab.clone()),
                None => sources.push((source.clone(), vec![tab.clone()])),
            }
        }
        for (_, arriving) in sources {
            self.act_for_extension(Action::MoveTabs {
                tabs: arriving,
                window: window.clone(),
                before: before.clone(),
            })?;
        }
        self.act_for_extension(Action::MoveTabs {
            tabs: tabs.to_vec(),
            window: window.clone(),
            before,
        })?;
        Ok(())
    }

    fn extension_window_profile(
        &self,
        wanted: &WindowWanted,
        tabs: &[TabId],
    ) -> (WindowKind, Option<ProfileId>) {
        let state = self.store().snapshot();
        if let Some(first) = tabs.first().and_then(|tab| state.tab(tab.as_str())) {
            return (WindowKind::Main, Some(first.profile_id.clone()));
        }
        let owner = wanted
            .profile
            .and_then(|profile| self.profile_owner(profile));
        match owner {
            Some(known) if known.owner.is_private() || wanted.incognito => {
                (WindowKind::Incognito, Some(known.owner.original().clone()))
            }
            Some(known) => (WindowKind::Main, Some(known.owner.original().clone())),
            None if wanted.incognito => (WindowKind::Incognito, None),
            None => (WindowKind::Main, None),
        }
    }

    fn create_window_for_extension(&self, request: &str, wanted: WindowWanted) -> Applied {
        let tabs = self.extension_tabs(&wanted.tabs)?;
        let before = self.store().snapshot();
        refuse_tabs_that_stay(&before, &tabs)?;
        let focused_before = self.platform_focus_window();
        let (kind, profile) = self.extension_window_profile(&wanted, &tabs);
        let kind = if wanted.popup
            && tabs.is_empty()
            && wanted.urls.len() == 1
            && kind == WindowKind::Main
        {
            WindowKind::LittleArdia
        } else {
            kind
        };
        let first_url = if tabs.is_empty() {
            wanted.urls.first().cloned()
        } else {
            None
        };
        let torn = self.torn_off_group(&tabs, kind);
        let window = if torn.is_empty() {
            let window = self
                .act_for_extension(Action::OpenWindow {
                    kind,
                    profile,
                    url: first_url,
                    frame: None,
                })?
                .window
                .ok_or("no window opened")?;
            self.gather_into_new_window(&window, &tabs)?;
            window
        } else {
            let window = self
                .act_for_extension(Action::TearOffTabs {
                    tabs: torn.clone(),
                    frame: None,
                })?
                .window
                .ok_or("no window opened")?;
            if torn.len() < tabs.len() {
                self.move_tabs_into(&window, &tabs, None)?;
                self.act_for_extension(Action::ActivateTab {
                    tab: tabs[0].clone(),
                })?;
            }
            window
        };
        let more = if tabs.is_empty() { 1 } else { 0 };
        for url in wanted.urls.iter().skip(more) {
            self.act_for_extension(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.clone()),
                    background: true,
                    ..NewTab::default()
                },
            })?;
        }
        let still_open = self.store().snapshot();
        let keep_focus = focused_before.filter(|previous| {
            !wanted.focused && *previous != window && still_open.window(previous.as_str()).is_some()
        });
        if let Some(previous) = keep_focus {
            self.act_for_extension(Action::FocusWindow {
                window: previous.clone(),
            })?;
            self.effect(ShellEffect::FocusWindow { window: previous });
        } else if wanted.focused {
            self.act_for_extension(Action::FocusWindow {
                window: window.clone(),
            })?;
        }
        let awaits = (wanted.state != ExtensionWindowState::Normal).then_some(wanted.state);
        if let Some(look) = awaits {
            self.want_window_look(&window, look);
        }
        let awaits = awaits.filter(|look| *look != ExtensionWindowState::Minimized);
        self.note_extension_request_done(&window, request, awaits, wanted.focused);
        Ok(())
    }

    fn torn_off_group(&self, tabs: &[TabId], kind: WindowKind) -> Vec<TabId> {
        let state = self.store().snapshot();
        let home_of = |tab: &TabId| {
            state
                .tab(tab.as_str())
                .map(|listed| listed.window_id.clone())
        };
        let Some(home) = tabs.first().and_then(home_of) else {
            return Vec::new();
        };
        let regular_home = state
            .window(home.as_str())
            .is_some_and(|listed| listed.kind == WindowKind::Main);
        if kind != WindowKind::Main || !regular_home {
            return Vec::new();
        }
        tabs.iter()
            .filter(|tab| home_of(tab).as_ref() == Some(&home))
            .cloned()
            .collect()
    }

    fn gather_into_new_window(&self, window: &WindowId, tabs: &[TabId]) -> Applied {
        let Some(first) = tabs.first() else {
            return Ok(());
        };
        let blank: Vec<TabId> = self
            .store()
            .snapshot()
            .window(window.as_str())
            .map(|listed| listed.tab_ids.clone())
            .unwrap_or_default();
        self.move_tabs_into(window, tabs, None)?;
        if !blank.is_empty() {
            self.act_for_extension(Action::CloseTabs {
                tabs: blank,
                last_closes_window: false,
            })?;
        }
        self.act_for_extension(Action::ActivateTab { tab: first.clone() })?;
        Ok(())
    }

    fn update_window_for_extension(
        &self,
        request: &str,
        engine_window: EngineWindowId,
        focused: Option<bool>,
        look: Option<ExtensionWindowState>,
    ) -> Applied {
        let window = self.extension_target(engine_window)?;
        if focused == Some(true) {
            self.act_for_extension(Action::FocusWindow {
                window: window.clone(),
            })?;
            self.effect(ShellEffect::FocusWindow {
                window: window.clone(),
            });
        }
        if let Some(look) = look {
            self.want_window_look(&window, look);
        }
        let awaits = look.filter(|look| *look != ExtensionWindowState::Minimized);
        self.note_extension_request_done(&window, request, awaits, focused == Some(true));
        Ok(())
    }

    fn remove_window_for_extension(
        &self,
        engine_window: EngineWindowId,
        profile: Option<EngineProfileId>,
    ) -> Applied {
        let window = self.extension_target(engine_window)?;
        if let Some(profile) = profile {
            let state = self.store().snapshot();
            let listed = state
                .window(window.as_str())
                .ok_or("that window is closing")?;
            if listed
                .tab_ids
                .iter()
                .any(|tab| !self.same_chromium_profile(self.engine_profile_of(tab), profile))
            {
                return Err("that window also holds another profile's tabs".into());
            }
        }
        self.act_for_extension(Action::CloseWindow { window })?;
        Ok(())
    }

    fn same_chromium_profile(&self, held: Option<EngineProfileId>, named: EngineProfileId) -> bool {
        let Some(held) = held else {
            return false;
        };
        let private_owner = |profile: EngineProfileId| {
            self.profile_owner(profile)
                .filter(|known| known.certain && known.owner.is_private())
                .map(|known| known.owner)
        };
        held == named
            || private_owner(held).is_some_and(|owner| private_owner(named) == Some(owner))
    }

    pub(crate) fn place_adopted_extension_tabs(&self) {
        let waiting: Vec<EngineTabId> = self
            .bridge
            .lock()
            .extension_windows
            .placements
            .keys()
            .copied()
            .collect();
        for engine_tab in waiting {
            self.place_adopted_extension_tab(engine_tab);
        }
    }

    pub(crate) fn place_adopted_extension_tab(&self, engine_tab: EngineTabId) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        let Some(before) = self
            .bridge
            .lock()
            .extension_windows
            .placements
            .remove(&engine_tab)
        else {
            return;
        };
        let state = self.store().snapshot();
        let Some(window) = state
            .tab(tab.as_str())
            .map(|listed| listed.window_id.clone())
        else {
            return;
        };
        let before = before
            .and_then(|before| self.state_tab(before))
            .filter(|before| {
                state
                    .tab(before.as_str())
                    .is_some_and(|listed| listed.window_id == window)
            });
        let index = index_before(&state, &window, &tab, before.as_ref());
        if let Err(problem) = self.dispatch_action(Action::MoveTab { tab, window, index }) {
            log::debug!("an extension's new tab stayed where it landed: {problem}");
        }
    }

    pub(crate) fn note_extension_tab_placement(
        &self,
        engine_tab: EngineTabId,
        before: Option<EngineTabId>,
    ) {
        self.bridge
            .lock()
            .extension_windows
            .placements
            .insert(engine_tab, before);
    }
}

#[cfg(test)]
#[path = "extension_window_requests_tests.rs"]
mod tests;
