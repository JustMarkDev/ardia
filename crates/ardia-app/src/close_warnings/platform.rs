use futures::channel::oneshot;

use super::{AppCoordinator, CANCEL, Warning, WarningAnswer, WarningAsk, WarningKind};

pub(super) fn take_away(_request: u64) -> bool {
    false
}

impl AppCoordinator {
    pub(super) fn show_warning(
        &self,
        warning: &Warning,
        sheet_only: bool,
        _dismissable_as: Option<&str>,
        ask: &WarningAsk,
        answer: oneshot::Sender<WarningAnswer>,
    ) {
        let seen = warning.kind == WarningKind::Quitting || self.a_person_can_see_questions();
        if !sheet_only && seen {
            let confirmed = self.ask_confirm_with(
                warning.window.clone(),
                warning.title.clone(),
                warning.message.clone(),
                warning.confirm.clone(),
                CANCEL,
            );
            self.spawn(async move {
                let _ = answer.send(WarningAnswer {
                    confirmed: confirmed.await.unwrap_or_default(),
                    suppressed: false,
                    dismissed: false,
                });
            });
        } else {
            ask.had_none();
            log::info!(
                "{:?} needs a sheet or a person to see it, and has neither here",
                warning.kind
            );
            let _ = answer.send(WarningAnswer::default());
        }
    }
}
