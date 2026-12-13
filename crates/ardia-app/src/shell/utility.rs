use super::{App, Shell, UiHost, UtilityWindowKind};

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
            self.show_utility(UtilityWindowKind::Intro, cx);
            return;
        }
        self.show_utility(kind, cx);
    }
}
