use ardia_engine::macos::dialogs::Alert;
use futures::channel::oneshot;

use super::{AppCoordinator, CANCEL, NO_SHEET, Warning, WarningAnswer, WarningAsk};

impl WarningAsk {
    fn showing(&self, request: Option<u64>) {
        self.0
            .store(request.unwrap_or(0), std::sync::atomic::Ordering::Release);
    }
}

pub(super) fn take_away(request: u64) -> bool {
    request != 0 && request != NO_SHEET && Alert::take_away(request).is_ok()
}

impl AppCoordinator {
    pub(super) fn show_warning(
        &self,
        warning: &Warning,
        sheet_only: bool,
        dismissable_as: Option<&str>,
        ask: &WarningAsk,
        answer: oneshot::Sender<WarningAnswer>,
    ) {
        let mut alert = Alert::confirm(&warning.title, &warning.message, &warning.confirm, CANCEL)
            .suppression(warning.suppression);
        if let Some(tag) = dismissable_as {
            alert = alert.dismissable_as(tag);
        }
        let parent = warning
            .window
            .as_ref()
            .filter(|_| self.config.hosts_native_windows)
            .and_then(|window| self.engine_window(window))
            .and_then(|engine_window| {
                self.engine()
                    .and_then(|engine| engine.native_window_handle(engine_window).ok())
            });
        let sheet = parent.is_some();
        if sheet_only && !sheet {
            ask.had_none();
            let _ = answer.send(WarningAnswer::default());
            return;
        }
        let shown = alert.show(parent.as_ref());
        ask.showing(shown.request());
        let asked = ask.clone();
        let kind = warning.kind;
        self.spawn(async move {
            let mut response = shown.await;
            if sheet_only && response.is_err() {
                asked.had_none();
            } else if sheet && let Err(problem) = &response {
                log::info!(
                    "{kind:?} couldn't attach to its window ({problem}), so it asks app-wide"
                );
                let app_wide = alert.show(None);
                asked.showing(app_wide.request());
                response = app_wide.await;
            }
            let answered = match response {
                Ok(response) => WarningAnswer {
                    confirmed: response.chose(0),
                    suppressed: response.suppressed,
                    dismissed: response.dismissed,
                },
                Err(problem) => {
                    log::warn!("{kind:?} couldn't be shown ({problem}), so nothing changes");
                    WarningAnswer::default()
                }
            };
            let _ = answer.send(answered);
        });
    }
}
