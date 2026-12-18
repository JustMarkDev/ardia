pub const JUST_NOW_SECONDS: f64 = 1.0;
pub const COMMAND_WATCH_SECONDS: f64 = 0.03;
pub const RETURN_CHECK_SECONDS: f64 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Leaving {
    pub resigned_at: Option<f64>,
    pub gave_focus_back_at: Option<f64>,
    pub command_held_since_leaving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
    pub background: bool,
    pub active: bool,
    pub command_down: bool,
    pub modal: bool,
    pub key_is_pip_or_elsewhere: bool,
    pub pip_on_this_space: bool,
}

impl Scene {
    pub fn pip_took_the_key(&self) -> bool {
        !self.background
            && self.active
            && !self.modal
            && self.key_is_pip_or_elsewhere
            && self.pip_on_this_space
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandBack {
    No,
    Uncertain,
    Give { again: bool },
}

impl Leaving {
    pub fn resigned(&mut self, now: f64, command_down: bool) {
        self.resigned_at = Some(now);
        self.command_held_since_leaving = command_down;
    }

    pub fn watching_command(&self, now: f64) -> bool {
        self.resigned_at
            .is_some_and(|at| now - at < JUST_NOW_SECONDS)
    }

    pub fn hand_back(&self, now: f64, scene: &Scene, app_to_go_back_to: bool) -> HandBack {
        let just_left = self.watching_command(now);
        if !scene.pip_took_the_key()
            || !just_left
            || self.command_held_since_leaving
            || scene.command_down
        {
            return HandBack::No;
        }
        if !app_to_go_back_to {
            return HandBack::Uncertain;
        }
        let again = self
            .gave_focus_back_at
            .is_some_and(|at| now - at < 2.0 * JUST_NOW_SECONDS);
        HandBack::Give { again }
    }
}

pub fn note_hand_back(again: bool, consent: Option<&ardia_telemetry::Consent>) {
    log::info!("an activation over the Picture in Picture handed focus back (again: {again})");
    ardia_telemetry::counts::add_for(consent, "pip_activation_hand_backs", 1);
    if again {
        ardia_telemetry::counts::add_for(consent, "pip_activation_hand_back_repeats", 1);
    }
}

pub fn note_return(success: bool, consent: Option<&ardia_telemetry::Consent>) {
    log::info!("focus went past the Picture in Picture to a browser window (success: {success})");
    ardia_telemetry::counts::add_for(consent, "pip_activation_returns", 1);
    if !success {
        ardia_telemetry::counts::add_for(consent, "pip_activation_return_failures", 1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserShown {
    pub on_active_space: bool,
    pub last_key: bool,
}

pub fn browser_to_focus(front_to_back: &[BrowserShown]) -> Option<usize> {
    front_to_back
        .iter()
        .position(|b| b.on_active_space)
        .or_else(|| front_to_back.iter().position(|b| b.last_key))
        .or_else(|| (!front_to_back.is_empty()).then_some(0))
}

#[cfg_attr(target_os = "macos", path = "pip_activation/macos.rs")]
mod platform;

pub use platform::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn pip_scene() -> Scene {
        Scene {
            background: false,
            active: true,
            command_down: false,
            modal: false,
            key_is_pip_or_elsewhere: true,
            pip_on_this_space: true,
        }
    }

    fn left_at(at: f64) -> Leaving {
        let mut leaving = Leaving::default();
        leaving.resigned(at, false);
        leaving
    }

    #[test]
    fn an_activation_just_after_leaving_with_the_pip_in_front_gives_focus_back() {
        let leaving = left_at(10.0);
        assert_eq!(
            leaving.hand_back(10.4, &pip_scene(), true),
            HandBack::Give { again: false }
        );
    }

    #[test]
    fn a_second_hand_back_within_two_seconds_is_not_repeated() {
        let mut leaving = left_at(10.0);
        leaving.gave_focus_back_at = Some(10.2);
        leaving.resigned(10.5, false);
        assert_eq!(
            leaving.hand_back(11.0, &pip_scene(), true),
            HandBack::Give { again: true }
        );
        leaving.resigned(14.0, false);
        assert_eq!(
            leaving.hand_back(14.1, &pip_scene(), true),
            HandBack::Give { again: false }
        );
    }

    #[test]
    fn coming_back_later_than_a_second_is_the_users_choice() {
        let leaving = left_at(10.0);
        assert_eq!(leaving.hand_back(11.0, &pip_scene(), true), HandBack::No);
        assert_eq!(
            Leaving::default().hand_back(1.0, &pip_scene(), true),
            HandBack::No
        );
    }

    #[test]
    fn command_tab_back_is_the_users_choice() {
        let mut leaving = left_at(10.0);
        leaving.resigned(10.0, true);
        assert_eq!(leaving.hand_back(10.2, &pip_scene(), true), HandBack::No);
        let mut leaving = left_at(10.0);
        let held = Scene {
            command_down: true,
            ..pip_scene()
        };
        assert_eq!(leaving.hand_back(10.2, &held, true), HandBack::No);
        leaving.resigned(20.0, false);
        assert!(
            !leaving.command_held_since_leaving,
            "watched afresh each time Ardia is left"
        );
    }

    #[test]
    fn a_click_into_a_browser_window_or_a_dialog_keeps_focus() {
        for scene in [
            Scene {
                key_is_pip_or_elsewhere: false,
                ..pip_scene()
            },
            Scene {
                modal: true,
                ..pip_scene()
            },
            Scene {
                pip_on_this_space: false,
                ..pip_scene()
            },
            Scene {
                active: false,
                ..pip_scene()
            },
            Scene {
                background: true,
                ..pip_scene()
            },
        ] {
            assert_eq!(
                left_at(10.0).hand_back(10.1, &scene, true),
                HandBack::No,
                "{scene:?}"
            );
        }
    }

    #[test]
    fn with_no_app_to_go_back_to_ardia_keeps_the_activation() {
        assert_eq!(
            left_at(10.0).hand_back(10.1, &pip_scene(), false),
            HandBack::Uncertain
        );
    }

    #[test]
    fn a_browser_on_this_space_is_focused_before_the_last_key_one_and_then_the_front_one() {
        let here = BrowserShown {
            on_active_space: true,
            last_key: false,
        };
        let last = BrowserShown {
            on_active_space: false,
            last_key: true,
        };
        let other = BrowserShown {
            on_active_space: false,
            last_key: false,
        };
        assert_eq!(browser_to_focus(&[other, last, here]), Some(2));
        assert_eq!(browser_to_focus(&[other, last]), Some(1));
        assert_eq!(browser_to_focus(&[other, other]), Some(0));
        assert_eq!(browser_to_focus(&[]), None);
    }
}
