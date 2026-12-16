use super::{AnyWindowHandle, App, Shell, UiHost, UtilityWindowKind, restore_minimized};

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
    pub(super) fn focus_window(handle: AnyWindowHandle, cx: &mut App) {
        let _ = handle.update(cx, |_, window, cx| {
            restore_minimized(window);
            #[cfg(target_os = "macos")]
            cx.activate(true);
            #[cfg(not(target_os = "macos"))]
            let _ = cx;
            window.activate_window();
        });
    }

    pub(super) fn toggle_little_search(&mut self, cx: &mut App) {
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
                if !background {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                }
                self.little_search = Some(handle);
            }
            Err(problem) => log::warn!("the Little Ardia search bar didn't open: {problem}"),
        }
    }

    pub(super) fn open_utility(&mut self, kind: UtilityWindowKind, cx: &mut App) {
        if kind == UtilityWindowKind::Onboarding
            && cfg!(target_os = "macos")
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
}
