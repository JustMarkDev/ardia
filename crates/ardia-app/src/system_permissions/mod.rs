use std::sync::atomic::{AtomicBool, Ordering};

use ardia_state::WindowId;

use crate::coordinator::AppCoordinator;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemAccess {
    Granted,
    NotDetermined,
    Denied,
    Restricted,
    ServicesOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextStep {
    Nothing,
    AskSystem,
    PointToSettings,
}

pub fn next_step(access: SystemAccess, told_before: bool) -> NextStep {
    match access {
        SystemAccess::Granted => NextStep::Nothing,
        SystemAccess::NotDetermined => NextStep::AskSystem,
        _ if told_before => NextStep::Nothing,
        _ => NextStep::PointToSettings,
    }
}

pub struct SettingsNotice {
    pub title: &'static str,
    pub message: &'static str,
    pub settings_url: String,
}

pub fn location_notice(access: SystemAccess) -> SettingsNotice {
    if access == SystemAccess::ServicesOff {
        SettingsNotice {
            title: "Location Services Are Off",
            message: "Turn on Location Services in System Settings so websites you allow can use your location.",
            settings_url: LOCATION_SETTINGS.to_owned(),
        }
    } else {
        SettingsNotice {
            title: "Ardia Needs Location Permission",
            message: "You need to open System Settings to give Ardia permission to use your location.",
            settings_url: LOCATION_SETTINGS.to_owned(),
        }
    }
}

pub fn notifications_notice(bundle_id: &str) -> SettingsNotice {
    SettingsNotice {
        title: "Ardia Needs Notifications Permission",
        message: "You need to open System Settings to give Ardia permission to show you Notifications.",
        settings_url: format!(
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={bundle_id}"
        ),
    }
}

const LOCATION_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices";

static TOLD_ABOUT_LOCATION: AtomicBool = AtomicBool::new(false);
static LOCATION_ASKED: parking_lot::Mutex<Option<crate::counted::Token>> =
    parking_lot::Mutex::new(None);

pub const LOCATION_ACCESS_EVENT: &str = "location_access";

pub fn location_outcome(access: SystemAccess, asked: bool) -> Option<&'static str> {
    match access {
        SystemAccess::NotDetermined => None,
        SystemAccess::Granted => Some("granted"),
        _ if asked => Some("denied_by_user"),
        _ => Some("denied_by_system"),
    }
}

fn note_location_access(outcome: &'static str, consent: crate::counted::Token) {
    ardia_telemetry::capture_for(
        LOCATION_ACCESS_EVENT,
        serde_json::Map::from_iter([("outcome".to_owned(), serde_json::json!(outcome))]),
        consent.as_ref(),
    );
}

#[cfg(target_os = "macos")]
pub(crate) fn location_answered(access: SystemAccess) {
    let Some(outcome) = location_outcome(access, true) else {
        return;
    };
    if let Some(consent) = LOCATION_ASKED.lock().take() {
        note_location_access(outcome, consent);
    }
}

static TOLD_ABOUT_NOTIFICATIONS: AtomicBool = AtomicBool::new(false);

pub(crate) fn notifications_allowed(answer: Box<dyn FnOnce(bool) + Send>) {
    let answer = parking_lot::Mutex::new(Some(answer));
    platform::notification_access(move |access| {
        if let Some(answer) = answer.lock().take() {
            answer(access == SystemAccess::Granted);
        }
    });
}

impl AppCoordinator {
    pub(crate) fn ensure_location_permission(&self, window: Option<WindowId>) {
        if crate::screen_capture::background() {
            return;
        }
        let access = platform::location_access();
        if let Some(outcome) = location_outcome(access, false) {
            note_location_access(outcome, crate::counted::token());
        }
        match next_step(access, TOLD_ABOUT_LOCATION.load(Ordering::Acquire)) {
            NextStep::Nothing => {}
            NextStep::AskSystem => {
                *LOCATION_ASKED.lock() = Some(crate::counted::token());
                platform::ask_for_location();
            }
            NextStep::PointToSettings => {
                TOLD_ABOUT_LOCATION.store(true, Ordering::Release);
                self.point_to_settings(window, location_notice(access));
            }
        }
    }

    pub(crate) fn ensure_notification_permission(&self, window: Option<WindowId>) {
        if crate::screen_capture::background() {
            return;
        }
        let me = self.weak();
        platform::notification_access(move |access| {
            let Some(me) = me.upgrade() else {
                return;
            };
            let window = window.clone();
            me.post(move |c| {
                match next_step(access, TOLD_ABOUT_NOTIFICATIONS.load(Ordering::Acquire)) {
                    NextStep::Nothing => {}
                    NextStep::AskSystem => platform::ask_for_notifications(),
                    NextStep::PointToSettings => {
                        TOLD_ABOUT_NOTIFICATIONS.store(true, Ordering::Release);
                        c.point_to_settings(window, notifications_notice(&platform::bundle_id()));
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{NextStep, SystemAccess, location_notice, location_outcome, next_step};

    #[test]
    fn location_answers_are_reported_by_the_old_apps_outcome_names() {
        assert_eq!(location_outcome(SystemAccess::NotDetermined, false), None);
        assert_eq!(
            location_outcome(SystemAccess::Granted, false),
            Some("granted")
        );
        assert_eq!(
            location_outcome(SystemAccess::Granted, true),
            Some("granted")
        );
        assert_eq!(
            location_outcome(SystemAccess::Denied, false),
            Some("denied_by_system")
        );
        assert_eq!(
            location_outcome(SystemAccess::ServicesOff, false),
            Some("denied_by_system")
        );
        assert_eq!(
            location_outcome(SystemAccess::Denied, true),
            Some("denied_by_user")
        );
        assert_eq!(
            location_outcome(SystemAccess::Restricted, true),
            Some("denied_by_user")
        );
        assert_eq!(location_outcome(SystemAccess::NotDetermined, true), None);
    }

    #[test]
    fn the_system_is_asked_once_then_settings_are_offered_once_like_the_old_app() {
        assert_eq!(next_step(SystemAccess::Granted, false), NextStep::Nothing);
        assert_eq!(
            next_step(SystemAccess::NotDetermined, true),
            NextStep::AskSystem
        );
        assert_eq!(
            next_step(SystemAccess::Denied, false),
            NextStep::PointToSettings
        );
        assert_eq!(next_step(SystemAccess::Denied, true), NextStep::Nothing);
        assert_eq!(
            location_notice(SystemAccess::ServicesOff).title,
            "Location Services Are Off"
        );
        assert_eq!(
            location_notice(SystemAccess::Denied).title,
            "Ardia Needs Location Permission"
        );
    }
}
