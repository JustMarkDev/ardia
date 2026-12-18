use std::cell::Cell;

use ardia_state::windows::ToastKind;
use ardia_ui::host::{SwitchPhase, UpdaterState};

use crate::coordinator::AppCoordinator;

thread_local! {
    static ASKED: Cell<bool> = const { Cell::new(false) };
    static SHOWN: Cell<Option<SwitchPhase>> = const { Cell::new(None) };
}

pub(super) fn asked_from_menu(coordinator: &AppCoordinator) {
    ASKED.with(|asked| asked.set(true));
    SHOWN.with(|shown| shown.set(None));
    answer(coordinator);
}

pub(super) fn answer(coordinator: &AppCoordinator) {
    if !ASKED.with(Cell::get) {
        return;
    }
    let state = super::UPDATER.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|updater| updater.as_ref().map(super::Updater::state))
    });
    let Some(state) = state else {
        return;
    };
    let notice = notice(&state);
    let shown = SHOWN.with(Cell::get);
    match decide(shown, notice.as_ref().map(|notice| notice.2)) {
        Step::Forget => ASKED.with(|asked| asked.set(false)),
        Step::Wait => {}
        Step::Show => {
            let Some((message, kind, phase, settled)) = notice else {
                return;
            };
            let store = coordinator.store();
            let Some(window) = crate::menu_bridge::focused_window(&store.snapshot()) else {
                return;
            };
            SHOWN.with(|shown| shown.set(Some(phase)));
            if settled {
                ASKED.with(|asked| asked.set(false));
            }
            let toast =
                ardia_ui::popovers::toast::toast(message, kind, None, ardia_state::store::now_ms());
            coordinator.dispatch_quietly(ardia_state::Action::PushToast { window, toast });
            ardia_telemetry::counts::count(match phase {
                SwitchPhase::Waiting | SwitchPhase::Checking => "update_menu_check_started",
                SwitchPhase::UpToDate | SwitchPhase::NewerThanLatest => {
                    "update_menu_check_up_to_date"
                }
                SwitchPhase::Failed => "update_menu_check_failed",
                _ => "update_menu_check_found",
            });
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Show,
    Wait,
    Forget,
}

fn in_progress(phase: SwitchPhase) -> bool {
    matches!(phase, SwitchPhase::Waiting | SwitchPhase::Checking)
}

fn decide(shown: Option<SwitchPhase>, now: Option<SwitchPhase>) -> Step {
    match (shown, now) {
        (_, None) => Step::Forget,
        (Some(shown), Some(now)) if shown == now || (in_progress(shown) && in_progress(now)) => {
            Step::Wait
        }
        _ => Step::Show,
    }
}

fn notice(state: &UpdaterState) -> Option<(String, ToastKind, SwitchPhase, bool)> {
    let phase = state.switch_check.as_ref()?.phase;
    let app = ardia_ui::settings::updates::APP;
    let line = ardia_ui::settings::updates::switch_check_line(Some(state), app)?;
    Some(match phase {
        SwitchPhase::Waiting | SwitchPhase::Checking => (line, ToastKind::Info, phase, false),
        SwitchPhase::Failed => (
            "Couldn't check for updates. Try again in a moment.".to_owned(),
            ToastKind::Error,
            phase,
            true,
        ),
        _ => (line, ToastKind::Info, phase, true),
    })
}

#[cfg(test)]
mod tests {
    use ardia_ui::host::{UpdateChannel, UpdaterReport};

    use super::*;

    fn state(phase: SwitchPhase, version: Option<&str>) -> UpdaterState {
        UpdaterState {
            configured: true,
            automatic_checks: true,
            automatic_downloads: true,
            can_check: true,
            session_in_progress: false,
            last_check_ms: None,
            version: "0.2.52-nightly.5".into(),
            display_version: "0.2.52 Nightly 5".into(),
            channel: UpdateChannel::Nightly,
            switch_check: Some(UpdaterReport {
                phase,
                channel: UpdateChannel::Nightly,
                version: version.map(str::to_owned),
            }),
        }
    }

    #[test]
    fn a_menu_check_says_it_is_checking_then_settles_on_the_answer() {
        let checking = notice(&state(SwitchPhase::Checking, None)).expect("a notice");
        assert_eq!(checking.0, "Checking Nightly…");
        assert!(!checking.3);
        let current = notice(&state(SwitchPhase::UpToDate, None)).expect("a notice");
        assert_eq!(current.0, "You're up to date on Nightly.");
        assert!(current.3);
        let found = notice(&state(SwitchPhase::Found, Some("0.2.53 Nightly 1"))).expect("a notice");
        assert_eq!(found.0, "Ardia 0.2.53 Nightly 1 is available on Nightly.");
        assert!(found.3);
        let failed = notice(&state(SwitchPhase::Failed, None)).expect("a notice");
        assert_eq!(failed.1, ToastKind::Error);
        assert!(failed.3);
    }

    #[test]
    fn progress_shows_once_and_the_answer_once() {
        use SwitchPhase::{Checking, UpToDate, Waiting};
        assert_eq!(decide(None, Some(Waiting)), Step::Show);
        assert_eq!(decide(Some(Waiting), Some(Checking)), Step::Wait);
        assert_eq!(decide(Some(Checking), Some(Checking)), Step::Wait);
        assert_eq!(decide(Some(Checking), Some(UpToDate)), Step::Show);
        assert_eq!(decide(None, Some(UpToDate)), Step::Show);
    }

    #[test]
    fn a_check_that_ends_without_an_answer_forgets_the_request() {
        assert_eq!(decide(None, None), Step::Forget);
        assert_eq!(decide(Some(SwitchPhase::Checking), None), Step::Forget);
    }

    #[test]
    fn no_check_running_means_no_notice() {
        let mut idle = state(SwitchPhase::Checking, None);
        idle.switch_check = None;
        assert!(notice(&idle).is_none());
    }
}
