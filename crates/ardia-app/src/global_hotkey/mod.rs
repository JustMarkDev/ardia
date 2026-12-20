use crate::platform::global_hotkey as platform;

pub use platform::*;

pub mod chord;
pub mod driver;
pub mod registry;
pub mod search;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ardia_state::BrowserState;
use ardia_state::shortcuts::{Key, Platform, Shortcut};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, WindowId};

use crate::coordinator::AppCoordinator;

pub const COMMAND: &str = "newLittleArdia";
pub const SEARCH_COMMAND: &str = "searchWithLittleArdia";
pub use chord::{Chord, MOD_COMMAND, MOD_CONTROL, MOD_OPTION, MOD_SHIFT};

const FUNCTION_KEYS: [u32; 20] = [
    0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A,
    0x40, 0x4F, 0x50, 0x5A,
];

pub const LAYOUT_KEY_CODES: u16 = 128;
pub const LANDING_CHECK: Duration = Duration::from_millis(500);

pub type KeyLayout = [Option<String>];

pub const KEYPAD_KEY_CODES: [u16; 18] = [
    0x41, 0x43, 0x45, 0x47, 0x4B, 0x4C, 0x4E, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59,
    0x5B, 0x5C,
];

pub fn main_keys_shift_layer(
    unshifted: &KeyLayout,
    shifted: &KeyLayout,
) -> ardia_state::shortcuts::ShiftLayer {
    let main_keys = |layout: &KeyLayout| -> Vec<Option<String>> {
        layout
            .iter()
            .enumerate()
            .map(|(code, typed)| {
                let keypad = u16::try_from(code).is_ok_and(|code| KEYPAD_KEY_CODES.contains(&code));
                if keypad { None } else { typed.clone() }
            })
            .collect()
    };
    ardia_state::shortcuts::ShiftLayer::from_layout(&main_keys(unshifted), &main_keys(shifted))
}

pub fn fixed_key_code(key: Key) -> Option<u32> {
    Some(match key {
        Key::Char(' ') | Key::Space => 0x31,
        Key::Char(_) => return None,
        Key::Up => 0x7E,
        Key::Down => 0x7D,
        Key::Left => 0x7B,
        Key::Right => 0x7C,
        Key::PageUp => 0x74,
        Key::PageDown => 0x79,
        Key::Home => 0x73,
        Key::End => 0x77,
        Key::ForwardDelete => 0x75,
        Key::Backspace => 0x33,
        Key::Tab => 0x30,
        Key::Enter => 0x24,
        Key::Escape => 0x35,
        Key::Function(n) => *FUNCTION_KEYS.get(usize::from(n).checked_sub(1)?)?,
    })
}

pub fn key_code(key: Key, layout: &KeyLayout) -> Option<u32> {
    if let Some(code) = fixed_key_code(key) {
        return Some(code);
    }
    let Key::Char(c) = key else {
        return None;
    };
    let wanted: String = c.to_lowercase().collect();
    layout
        .iter()
        .take(usize::from(LAYOUT_KEY_CODES))
        .position(|typed| typed.as_ref().is_some_and(|t| t.to_lowercase() == wanted))
        .map(|code| code as u32)
}

pub trait KeyCodes {
    fn code(&mut self, key: Key) -> Option<Chord>;
}

pub fn unmodified(key_code: u32) -> Chord {
    Chord {
        key_code,
        modifiers: 0,
    }
}

impl KeyCodes for &KeyLayout {
    fn code(&mut self, key: Key) -> Option<Chord> {
        key_code(key, self).map(unmodified)
    }
}

pub struct LayoutCodes<F> {
    read: Option<F>,
    layout: Option<Vec<Option<String>>>,
}

impl<F: FnOnce() -> Vec<Option<String>>> LayoutCodes<F> {
    pub fn new(read: F) -> Self {
        LayoutCodes {
            read: Some(read),
            layout: None,
        }
    }
}

impl<F: FnOnce() -> Vec<Option<String>>> KeyCodes for LayoutCodes<F> {
    fn code(&mut self, key: Key) -> Option<Chord> {
        if let Some(code) = fixed_key_code(key) {
            return Some(unmodified(code));
        }
        let read = &mut self.read;
        let layout = self
            .layout
            .get_or_insert_with(|| read.take().map(|read| read()).unwrap_or_default());
        key_code(key, layout).map(unmodified)
    }
}

pub fn chord_in(shortcut: &Shortcut, codes: &mut impl KeyCodes) -> Option<Chord> {
    let m = shortcut.modifiers;
    let function_key = matches!(shortcut.key, Key::Function(_));
    if m.function && !function_key {
        return None;
    }
    let modifiers = if m.command { MOD_COMMAND } else { 0 }
        | if m.option { MOD_OPTION } else { 0 }
        | if m.control { MOD_CONTROL } else { 0 }
        | if m.shift { MOD_SHIFT } else { 0 };
    if modifiers & (MOD_COMMAND | MOD_CONTROL) == 0 && !function_key {
        return None;
    }
    let typed = codes.code(shortcut.key)?;
    Some(Chord {
        key_code: typed.key_code,
        modifiers: modifiers | typed.modifiers,
    })
}

pub fn chord(shortcut: &Shortcut, layout: &KeyLayout) -> Option<Chord> {
    chord_in(shortcut, &mut &*layout)
}

pub fn wanted_in(
    state: &BrowserState,
    app_active: bool,
    codes: &mut impl KeyCodes,
) -> Option<Chord> {
    if app_active || !state.settings.little_ardia_shortcut_from_any_app {
        return None;
    }
    let map = state.shortcut_map(Platform::current());
    let shortcut = map.primary(COMMAND)?;
    chord_in(shortcut, codes)
}

pub fn wanted(
    state: &BrowserState,
    app_active: bool,
    layout: impl FnOnce() -> Vec<Option<String>>,
) -> Option<Chord> {
    wanted_in(state, app_active, &mut LayoutCodes::new(layout))
}

static APP_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn app_active_noted() -> bool {
    APP_ACTIVE.load(Ordering::Acquire)
}

pub fn note_app_active(coordinator: &AppCoordinator, active: bool) {
    if APP_ACTIVE.swap(active, Ordering::AcqRel) != active {
        coordinator.sync_global_hotkey();
    }
}

impl AppCoordinator {
    pub(crate) fn toggle_little_search(&self, activation: Option<String>) {
        self.effect(crate::coordinator::ShellEffect::ToggleLittleSearch { activation });
    }

    pub(crate) fn open_little_ardia_from_search(&self, url: String) {
        if url.trim().is_empty() {
            return;
        }
        ardia_telemetry::counts::count("little_ardia_search_bar_results_opened");
        self.summon_little_ardia(Some(url), "little_ardia_search_result_behind", None);
    }

    pub(crate) fn summon_little_ardia(
        &self,
        url: Option<String>,
        behind: &'static str,
        activation: Option<String>,
    ) {
        let summon = !self.config().background && !platform::app_in_front();
        let summoned = match self.dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url,
            frame: None,
        }) {
            Ok(outcome) => outcome.window,
            Err(problem) => {
                log::warn!("the Little Ardia shortcut didn't open it: {problem}");
                return;
            }
        };
        let Some(window) = summoned else {
            return;
        };
        if summon {
            crate::little_handoff::summon_opened(&window);
        }
        if let Some(token) = activation.filter(|_| !self.config().background) {
            self.effect(crate::coordinator::ShellEffect::FocusWindowWithToken {
                window: window.clone(),
                token,
            });
        }
        self.later_under(
            "ardia-little-landing",
            crate::counted::token(),
            LANDING_CHECK,
            move |me| me.check_little_landing(&window, behind),
        );
    }

    fn check_little_landing(&self, window: &WindowId, behind: &'static str) {
        if self.store().snapshot().window(window.as_str()).is_none() {
            return;
        }
        let keyed = self.platform_focus_window().as_ref() == Some(window);
        if !landed(keyed, platform::app_in_front()) {
            log::info!("the summoned Little Ardia window isn't in front with the keyboard");
            ardia_telemetry::counts::count(behind);
        }
    }

    pub(crate) fn sync_global_hotkey(&self) {
        platform::sync(self);
    }
}

pub fn landed(keyed: bool, app_in_front: bool) -> bool {
    keyed && app_in_front
}

#[cfg(test)]
mod tests {
    use super::{
        AppCoordinator, BrowserState, COMMAND, Chord, Duration, Key, LANDING_CHECK,
        LAYOUT_KEY_CODES, MOD_COMMAND, MOD_OPTION, Platform, Shortcut, chord, key_code, landed,
        main_keys_shift_layer, wanted,
    };
    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::settings::SettingsPatch;
    use ardia_state::shortcuts::Modifiers;

    const US_KEYS: [(u16, char); 47] = [
        (0x00, 'a'),
        (0x01, 's'),
        (0x02, 'd'),
        (0x03, 'f'),
        (0x04, 'h'),
        (0x05, 'g'),
        (0x06, 'z'),
        (0x07, 'x'),
        (0x08, 'c'),
        (0x09, 'v'),
        (0x0B, 'b'),
        (0x0C, 'q'),
        (0x0D, 'w'),
        (0x0E, 'e'),
        (0x0F, 'r'),
        (0x10, 'y'),
        (0x11, 't'),
        (0x12, '1'),
        (0x13, '2'),
        (0x14, '3'),
        (0x15, '4'),
        (0x16, '6'),
        (0x17, '5'),
        (0x18, '='),
        (0x19, '9'),
        (0x1A, '7'),
        (0x1B, '-'),
        (0x1C, '8'),
        (0x1D, '0'),
        (0x1E, ']'),
        (0x1F, 'o'),
        (0x20, 'u'),
        (0x21, '['),
        (0x22, 'i'),
        (0x23, 'p'),
        (0x25, 'l'),
        (0x26, 'j'),
        (0x27, '\''),
        (0x28, 'k'),
        (0x29, ';'),
        (0x2A, '\\'),
        (0x2B, ','),
        (0x2C, '/'),
        (0x2D, 'n'),
        (0x2E, 'm'),
        (0x2F, '.'),
        (0x32, '`'),
    ];

    fn layout(swaps: &[(u16, char)]) -> Vec<Option<String>> {
        let mut typed = vec![None; usize::from(LAYOUT_KEY_CODES)];
        for (code, c) in US_KEYS.iter().chain(swaps) {
            typed[usize::from(*code)] = Some(c.to_string());
        }
        typed
    }

    fn us() -> Vec<Option<String>> {
        layout(&[])
    }

    fn german() -> Vec<Option<String>> {
        layout(&[(0x06, 'y'), (0x10, 'z'), (0x29, '\u{f6}'), (0x27, '\u{e4}')])
    }

    fn french() -> Vec<Option<String>> {
        layout(&[
            (0x00, 'q'),
            (0x0C, 'a'),
            (0x0D, 'z'),
            (0x06, 'w'),
            (0x29, 'm'),
            (0x2E, ','),
            (0x2B, ';'),
        ])
    }

    fn cmd(key: char) -> Shortcut {
        Shortcut::new(
            Key::Char(key),
            Modifiers {
                command: true,
                option: true,
                ..Modifiers::default()
            },
        )
    }

    #[test]
    fn key_codes_follow_the_live_keyboard_layout() {
        assert_eq!(key_code(Key::Char('z'), &us()), Some(0x06));
        assert_eq!(key_code(Key::Char('z'), &german()), Some(0x10));
        assert_eq!(key_code(Key::Char('Y'), &german()), Some(0x06));
        assert_eq!(key_code(Key::Char('\u{f6}'), &german()), Some(0x29));
        assert_eq!(key_code(Key::Char('a'), &french()), Some(0x0C));
        assert_eq!(key_code(Key::Char('m'), &french()), Some(0x29));
        assert_eq!(key_code(Key::Char('\u{f6}'), &us()), None);
        assert_eq!(
            chord(&cmd('z'), &german()).map(|c| c.key_code),
            Some(0x10),
            "a German layout registers Z where it sits, not the US key"
        );
        assert_eq!(key_code(Key::Function(5), &french()), Some(0x60));
        assert_eq!(key_code(Key::Space, &vec![None; 128]), Some(0x31));
        assert_eq!(key_code(Key::Char('n'), &[]), None);
    }

    #[test]
    fn keypad_keys_never_hide_a_symbol_typed_with_shift() {
        let mut unshifted = us();
        let mut shifted: Vec<Option<String>> = vec![None; usize::from(LAYOUT_KEY_CODES)];
        for (code, base, typed) in [(0x18, '=', '+'), (0x21, '[', '{'), (0x1B, '-', '_')] {
            unshifted[code] = Some(base.to_string());
            shifted[code] = Some(typed.to_string());
        }
        for (code, keypad) in [(0x45, '+'), (0x4E, '-'), (0x51, '='), (0x43, '*')] {
            unshifted[code] = Some(keypad.to_string());
            shifted[code] = Some(keypad.to_string());
        }
        let layer = main_keys_shift_layer(&unshifted, &shifted);
        assert_eq!(
            layer.base_of('+'),
            Some('='),
            "the keypad + doesn't hide Shift+="
        );
        assert_eq!(layer.base_of('{'), Some('['));
        assert_eq!(layer.base_of('_'), Some('-'));
        let with_keypad = ardia_state::shortcuts::ShiftLayer::from_layout(&unshifted, &shifted);
        assert_eq!(
            with_keypad.base_of('+'),
            None,
            "the keypad + is typed without Shift"
        );
    }

    struct ShiftedQuestionMark;

    impl super::KeyCodes for ShiftedQuestionMark {
        fn code(&mut self, key: Key) -> Option<Chord> {
            match key {
                Key::Char('?') => Some(Chord {
                    key_code: 0xBF,
                    modifiers: super::MOD_SHIFT,
                }),
                Key::Char('/') => Some(super::unmodified(0xBF)),
                _ => None,
            }
        }
    }

    #[test]
    fn a_character_typed_with_shift_registers_with_shift() {
        let ctrl = |c| {
            Shortcut::new(
                Key::Char(c),
                Modifiers {
                    command: true,
                    ..Modifiers::default()
                },
            )
        };
        assert_eq!(
            super::chord_in(&ctrl('?'), &mut ShiftedQuestionMark),
            Some(Chord {
                key_code: 0xBF,
                modifiers: MOD_COMMAND | super::MOD_SHIFT
            }),
            "Ctrl+? must not register as Ctrl+/"
        );
        assert_eq!(
            super::chord_in(&ctrl('/'), &mut ShiftedQuestionMark),
            Some(Chord {
                key_code: 0xBF,
                modifiers: MOD_COMMAND
            })
        );
    }

    #[test]
    fn chords_need_command_control_or_a_function_key() {
        let cmd_opt_n = Shortcut::new(
            Key::Char('n'),
            Modifiers {
                command: true,
                option: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(
            chord(&cmd_opt_n, &us()),
            Some(Chord {
                key_code: 0x2D,
                modifiers: MOD_COMMAND | MOD_OPTION
            })
        );
        let opt_n = Shortcut::new(
            Key::Char('n'),
            Modifiers {
                option: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(chord(&opt_n, &us()), None);
        let f5 = Shortcut::new(Key::Function(5), Modifiers::default());
        assert_eq!(
            chord(&f5, &us()),
            Some(Chord {
                key_code: 0x60,
                modifiers: 0
            })
        );
        let fn_n = Shortcut::new(
            Key::Char('n'),
            Modifiers {
                command: true,
                function: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(chord(&fn_n, &us()), None);
    }

    #[test]
    fn the_shortcut_is_wanted_only_from_other_apps_when_turned_on() {
        let ids = IdGen::with_launch("hotkey");
        let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1);
        assert_eq!(wanted(&state, false, us), None);
        state
            .apply(
                Action::UpdateSettings {
                    patch: SettingsPatch::new().set("littleArdiaShortcutFromAnyApp", true),
                    from_sync: false,
                },
                2,
                &ids,
            )
            .expect("settings");
        let expected = state
            .shortcut_map(Platform::current())
            .primary(COMMAND)
            .and_then(|shortcut| chord(shortcut, &us()));
        assert!(expected.is_some(), "Little Ardia has a default shortcut");
        assert_eq!(wanted(&state, false, us), expected);
        assert_eq!(wanted(&state, true, us), None);
        let moved = state
            .shortcut_map(Platform::current())
            .primary(COMMAND)
            .and_then(|shortcut| chord(shortcut, &french()));
        assert_eq!(wanted(&state, false, french), moved);
    }

    #[test]
    fn a_press_of_the_global_shortcut_is_counted_and_opens_little_ardia() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::windows::WindowKind;

        let _started = crate::telemetry::test_client::start(true);
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "hotkey-press",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let littles = |app: &AppCoordinator| {
            app.store()
                .snapshot()
                .windows
                .values()
                .filter(|w| w.kind == WindowKind::LittleArdia)
                .count()
        };
        assert_eq!(littles(&app), 0);
        let consent = ardia_telemetry::consent_now();
        let _ = ardia_telemetry::counts::take(consent.as_ref());
        app.open_little_ardia_from_shortcut(None);
        app.pump();
        assert_eq!(littles(&app), 1, "the press opens Little Ardia");
        let counts = ardia_telemetry::counts::take(consent.as_ref());
        assert_eq!(
            counts
                .get("little_ardia_global_shortcut_opens")
                .and_then(serde_json::Value::as_u64),
            Some(1),
            "{counts:?}"
        );
    }

    #[test]
    fn a_portal_activation_token_reaches_the_window_the_shortcut_opens() {
        use std::sync::Arc;

        use crate::coordinator::ShellEffect;
        use crate::global_hotkey::search::HotKeyRole;
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::windows::WindowKind;

        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "hotkey-token",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let _ = app.take_effects();
        app.global_shortcut_pressed(HotKeyRole::Little, Some("portal-token".into()));
        app.pump();
        let little = app
            .store()
            .snapshot()
            .windows
            .values()
            .find(|w| w.kind == WindowKind::LittleArdia)
            .map(|w| w.id.clone())
            .expect("the press opens Little Ardia");
        let focused: Vec<_> = app
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                ShellEffect::FocusWindowWithToken { window, token } => Some((window, token)),
                _ => None,
            })
            .collect();
        assert_eq!(focused, [(little, "portal-token".to_owned())]);
        app.global_shortcut_pressed(HotKeyRole::Search, Some("search-token".into()));
        app.pump();
        assert!(app.take_effects().into_iter().any(|effect| matches!(
            effect,
            ShellEffect::ToggleLittleSearch { activation: Some(token) } if token == "search-token"
        )));
    }

    #[test]
    fn a_shortcut_window_lands_only_in_front_with_the_keyboard() {
        assert!(landed(true, true));
        assert!(!landed(false, true));
        assert!(!landed(true, false));
        assert!(!landed(false, false));
    }

    #[test]
    fn a_shortcut_window_not_in_front_with_the_keyboard_half_a_second_later_is_counted() {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        let _started = crate::telemetry::test_client::start(true);
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "hotkey-landing",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let consent = ardia_telemetry::consent_now();
        let _ = ardia_telemetry::counts::take(consent.as_ref());
        app.open_little_ardia_from_shortcut(None);
        app.pump();
        let behind = || {
            ardia_telemetry::counts::take(consent.as_ref())
                .get("little_ardia_global_shortcut_behind")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        assert_eq!(behind(), 0, "nothing is judged before half a second");
        let deadline = std::time::Instant::now() + LANDING_CHECK * 6;
        while app.queued_jobs() == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        app.pump();
        assert_eq!(behind(), 1);
    }
}
