use super::{
    AnyWindowHandle, App, AppCoordinator, Arc, DownloadsChoice, DownloadsQuestion, ShellMode,
    ShownWindow, UtilityWindowKind, Window, WindowId, WindowKind,
};

pub(crate) trait ShellBackend {
    const QUIT_WORDS: (&'static str, &'static str) = ("Quit", "quit");

    const SHOW_ONBOARDING_INTRO: bool = false;

    fn install_identity(_: &mut App) {}
    fn install_controls(_: &mut App, _: ShellMode) {}
    fn install_scripting(_: &mut App, _: &Arc<AppCoordinator>) {}
    fn window_closed(_: &AppCoordinator, _: gpui::WindowId) {}
    fn observe_browser(&self, _: &WindowId, _: WindowKind, _: AnyWindowHandle, _: &mut App) {}
    fn observe_utility(&self, _: UtilityWindowKind, _: AnyWindowHandle, _: &mut App) {}
    fn restore_minimized(_: &mut Window) {}
    fn activate_app(_: &mut App) {}
    fn shown_windows() -> Vec<ShownWindow> {
        Vec::new()
    }
    fn shown_on_this_space(_: &mut Window) -> bool {
        true
    }
    fn dismiss_quit_question(_: u64) {}

    fn utility_placement(_: UtilityWindowKind) -> Option<ardia_ui::UtilityPlacement> {
        None
    }

    fn show_downloads(
        question: &DownloadsQuestion,
        window: &mut Window,
        cx: &mut App,
    ) -> futures::channel::oneshot::Receiver<usize> {
        window.prompt(
            gpui::PromptLevel::Warning,
            &question.title,
            Some(&question.detail),
            &[question.leave.as_str(), question.keep.as_str()],
            cx,
        )
    }

    fn ask_without_a_window(
        _: &AppCoordinator,
        _: DownloadsQuestion,
        unanswerable: bool,
        answer: impl FnOnce(DownloadsChoice) + 'static,
    ) {
        log::warn!("there's no window to ask about the downloads in");
        answer(DownloadsChoice::unchosen(unanswerable));
    }
}
