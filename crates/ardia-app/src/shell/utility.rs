use super::{
    AnyWindowHandle, App, Shell, ShellBackend, UiHost, UtilityWindowKind,
    open_placeholder_with_focus,
};

pub(super) fn title(kind: UtilityWindowKind) -> &'static str {
    ardia_ui::i18n::t(match kind {
        UtilityWindowKind::Settings => "Settings",
        UtilityWindowKind::Import => "Import",
        UtilityWindowKind::Onboarding => "Welcome to Ardia",
        UtilityWindowKind::Intro => "Ardia",
        UtilityWindowKind::PluginInspector => ardia_ui::plugins::inspector::TITLE,
    })
}

impl Shell {
    pub(super) fn focus_window(handle: AnyWindowHandle, token: Option<&str>, cx: &mut App) {
        let _ = handle.update(cx, |_, window, cx| {
            Self::restore_minimized(window);
            Self::activate_app(cx);
            window.activate_window_with_token(token);
        });
    }

    pub(super) fn toggle_little_search(&mut self, activation: Option<&str>, cx: &mut App) {
        if let Some(handle) = self.little_search.take()
            && ardia_ui::little_search::dismiss(handle, cx)
        {
            ardia_telemetry::counts::count("little_ardia_search_bar_toggled_closed");
            return;
        }
        let background = self.coordinator.config().background;
        let ui: std::sync::Arc<dyn UiHost> = self.coordinator.clone();
        match ardia_ui::little_search::open(ui, background, cx) {
            Ok(handle) => {
                ardia_telemetry::counts::count("little_ardia_search_bar_opens");
                crate::window_watch::little_search_opened(handle, &self.coordinator);
                if !background {
                    let _ = handle.update(cx, |_, window, _| {
                        window.activate_window_with_token(activation)
                    });
                }
                self.little_search = Some(handle);
            }
            Err(problem) => log::warn!("the Little Ardia search bar didn't open: {problem}"),
        }
    }

    pub(super) fn open_utility(&mut self, kind: UtilityWindowKind, cx: &mut App) {
        if kind == UtilityWindowKind::Onboarding
            && Self::SHOW_ONBOARDING_INTRO
            && !self.coordinator.config().background
            && !cx.reduce_motion()
            && self
                .coordinator
                .onboarding_record()
                .is_some_and(|record| record.completed)
            && !self
                .utility
                .get(&kind)
                .is_some_and(|handle| cx.windows().contains(handle))
        {
            self.show_utility(UtilityWindowKind::Intro, true, cx);
            return;
        }
        self.show_utility(kind, true, cx);
    }

    pub(super) fn intro_closed(&mut self, was_active: bool, cx: &mut App) {
        let onboarding_open = self
            .utility
            .get(&UtilityWindowKind::Onboarding)
            .is_some_and(|handle| cx.windows().contains(handle));
        if crate::onboarding_launch::onboarding_takes_activation(
            was_active,
            onboarding_open,
            self.coordinator.config().background,
        ) {
            self.raise_utility(UtilityWindowKind::Onboarding, true, cx);
        }
    }

    fn raise_utility(&mut self, kind: UtilityWindowKind, activates: bool, cx: &mut App) -> bool {
        let Some(handle) = self.utility.get(&kind).copied() else {
            return false;
        };
        let _ = handle.update(cx, |_, window, _| {
            crate::window_roles::float_utility(window, kind)
        });
        crate::window_roles::restack_utilities(&self.coordinator, cx);
        crate::window_roles::bring_app_forward(activates, cx);
        if ardia_ui::bring_forward_utility(handle, activates, cx) {
            return true;
        }
        self.utility.remove(&kind);
        false
    }

    pub(super) fn show_utility(&mut self, kind: UtilityWindowKind, activate: bool, cx: &mut App) {
        let slot = utility_slot(kind, cx);
        let background = self.coordinator.config().background;
        let activates = activate && !background;
        if self.raise_utility(slot, activates, cx) {
            return;
        }
        let ui: std::sync::Arc<dyn UiHost> = self.coordinator.clone();
        let opening = match slot {
            UtilityWindowKind::Settings => Some(ardia_profile::FrameSlot::Settings),
            UtilityWindowKind::Onboarding => Some(ardia_profile::FrameSlot::Onboarding),
            UtilityWindowKind::Import
            | UtilityWindowKind::Intro
            | UtilityWindowKind::PluginInspector => None,
        }
        .map(ardia_profile::window_opening);
        let opened = match kind {
            UtilityWindowKind::Settings => ardia_ui::open_settings_window_with_focus(
                ui,
                Self::utility_placement(slot),
                activates,
                cx,
            ),
            UtilityWindowKind::Import => match Self::utility_placement(slot) {
                Some(placement) => ardia_ui::open_import_window_unshown(ui, placement, cx),
                None => ardia_ui::open_import_window(ui, cx),
            },
            UtilityWindowKind::Onboarding => ardia_ui::open_onboarding_picker(ui, activates, cx),
            UtilityWindowKind::Intro => ardia_ui::open_intro_window(ui, cx),
            UtilityWindowKind::PluginInspector => ardia_ui::open_plugin_inspector_window(cx),
        };
        if let Some(opening) = opening {
            opening.opened(opened.as_ref().map_or(0, |h| h.window_id().as_u64()));
        }

        let handle = match opened {
            Ok(handle) => {
                crate::window_roles::bring_app_forward(activates, cx);
                let _ = handle.update(cx, |_, window, _| {
                    crate::window_roles::float_utility(window, slot);
                    let placed =
                        crate::window_frames::utility_native(window).is_some_and(|native| {
                            crate::window_frames::place_utility(native, slot, activates)
                        });
                    if !placed {
                        crate::window_frames::remember_utility_frame(window, slot);
                        if activates {
                            window.activate_window();
                        }
                    }
                });
                handle
            }
            Err(problem) => {
                log::info!("ardia-ui didn't open {kind:?} ({problem}), so a placeholder stands in");
                match open_placeholder_with_focus(
                    cx,
                    &self.coordinator,
                    None,
                    title(slot),
                    None,
                    activates,
                ) {
                    Ok(handle) => {
                        let _ = handle.update(cx, |_, window, _| {
                            crate::window_roles::float_utility(window, slot)
                        });
                        handle
                    }
                    Err(problem) => {
                        log::error!("{kind:?} has no window on screen: {problem}");
                        return;
                    }
                }
            }
        };
        crate::window_watch::utility_opened(handle, slot, cx);
        if slot == UtilityWindowKind::Settings {
            let _ = handle.update(cx, |_, window, _| {
                crate::mouse_shortcuts::note_settings_window(
                    handle.window_id(),
                    crate::mouse_shortcuts::native_number_of(window),
                );
            });
        }
        self.observe_utility(slot, handle, cx);
        crate::window_roles::restack_utilities(&self.coordinator, cx);
        self.utility.insert(slot, handle);
    }
}

pub(super) fn utility_slot(kind: UtilityWindowKind, cx: &App) -> UtilityWindowKind {
    if kind == UtilityWindowKind::Intro && ardia_ui::intro_uses_onboarding_window(cx) {
        UtilityWindowKind::Onboarding
    } else {
        kind
    }
}
