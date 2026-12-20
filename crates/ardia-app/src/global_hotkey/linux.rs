use std::cell::RefCell;
use std::sync::Weak;

use ardia_state::shortcuts::{Key, ShiftLayer};

use crate::coordinator::AppCoordinator;
use crate::global_hotkey::driver::Driver;
use crate::global_hotkey::search::HotKeyRole;
use crate::global_hotkey::{self, Chord, KeyCodes};

#[path = "linux/portal.rs"]
mod portal;
#[path = "linux/x11.rs"]
mod x11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Wayland,
    X11,
}

pub fn session_from(wayland: Option<&str>, display: Option<&str>) -> Option<Session> {
    let set = |value: Option<&str>| value.is_some_and(|value| !value.is_empty());
    if set(wayland) {
        Some(Session::Wayland)
    } else if set(display) {
        Some(Session::X11)
    } else {
        None
    }
}

fn session() -> Option<Session> {
    let read = |name: &str| std::env::var(name).ok();
    session_from(
        read("WAYLAND_DISPLAY").as_deref(),
        read("DISPLAY").as_deref(),
    )
}

enum Backend {
    X11(Driver<x11::X11>),
    Portal(Driver<portal::Portal>),
    Missing,
}

impl Backend {
    fn start(coordinator: &AppCoordinator) -> Self {
        let weak = coordinator.weak();
        let started = match session() {
            Some(Session::Wayland) => portal::Portal::start(weak)
                .map(|portal| Backend::Portal(Driver::new(portal, false))),
            Some(Session::X11) => {
                x11::X11::start(weak).map(|x11| Backend::X11(Driver::new(x11, true)))
            }
            None => None,
        };
        started.unwrap_or_else(|| {
            log::info!("this desktop session has no way to register a global shortcut");
            ardia_telemetry::counts::count("little_ardia_global_shortcut_unavailable");
            Backend::Missing
        })
    }

    fn holds(&self, role: HotKeyRole, ticket: u64) -> bool {
        match self {
            Backend::X11(driver) => driver.holds(role, ticket),
            Backend::Portal(driver) => driver.holds(role, ticket),
            Backend::Missing => false,
        }
    }

    fn revoked(&mut self, role: HotKeyRole, ticket: u64) {
        match self {
            Backend::X11(driver) => driver.revoked(role, ticket),
            Backend::Portal(driver) => driver.revoked(role, ticket),
            Backend::Missing => {}
        }
    }
}

thread_local! {
    static BACKEND: RefCell<Option<Backend>> = const { RefCell::new(None) };
}

pub struct Keysyms;

impl KeyCodes for Keysyms {
    fn code(&mut self, key: Key) -> Option<Chord> {
        keysym(key).map(global_hotkey::unmodified)
    }
}

pub fn keysym(key: Key) -> Option<u32> {
    Some(match key {
        Key::Char(' ') | Key::Space => 0x20,
        Key::Char(c) => {
            let mut lower = c.to_lowercase();
            let c = match (lower.next(), lower.next()) {
                (Some(single), None) => single,
                _ => c,
            };
            let keysym = xkeysym::Keysym::from_char(c);
            if keysym == xkeysym::Keysym::NoSymbol {
                return None;
            }
            keysym.raw()
        }
        Key::Up => 0xFF52,
        Key::Down => 0xFF54,
        Key::Left => 0xFF51,
        Key::Right => 0xFF53,
        Key::PageUp => 0xFF55,
        Key::PageDown => 0xFF56,
        Key::Home => 0xFF50,
        Key::End => 0xFF57,
        Key::ForwardDelete => 0xFFFF,
        Key::Backspace => 0xFF08,
        Key::Tab => 0xFF09,
        Key::Enter => 0xFF0D,
        Key::Escape => 0xFF1B,
        Key::Function(n @ 1..=35) => 0xFFBD + u32::from(n),
        Key::Function(_) => return None,
    })
}

pub fn works_from_other_apps() -> bool {
    session().is_some()
}

pub fn live_shift_layer() -> ShiftLayer {
    ShiftLayer::us()
}

pub(crate) fn app_in_front() -> bool {
    global_hotkey::app_active_noted()
}

pub(crate) fn sync(coordinator: &AppCoordinator) {
    if cfg!(test) {
        return;
    }
    BACKEND.with(|cell| {
        let mut backend = cell.borrow_mut();
        let backend = backend.get_or_insert_with(|| Backend::start(coordinator));
        match backend {
            Backend::X11(driver) => driver.sync(coordinator, &mut Keysyms),
            Backend::Portal(driver) => driver.sync(coordinator, &mut Keysyms),
            Backend::Missing => {}
        }
    });
}

fn hop(coordinator: &Weak<AppCoordinator>, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
    if let Some(coordinator) = coordinator.upgrade() {
        coordinator.post(job);
    }
}

fn pressed(
    coordinator: &AppCoordinator,
    role: HotKeyRole,
    ticket: u64,
    activation: Option<String>,
) {
    let held = BACKEND.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|backend| backend.holds(role, ticket))
    });
    if held {
        coordinator.global_shortcut_pressed(role, activation);
    }
}

fn keyboard_remapped(coordinator: &AppCoordinator) {
    BACKEND.with(|cell| {
        if let Some(Backend::X11(driver)) = cell.borrow_mut().as_mut() {
            log::info!("the keyboard mapping changed, so the global shortcuts are grabbed again");
            driver.rebuild(coordinator, &mut Keysyms);
        }
    });
}

fn revoked(_: &AppCoordinator, role: HotKeyRole, ticket: u64) {
    BACKEND.with(|cell| {
        if let Some(backend) = cell.borrow_mut().as_mut() {
            backend.revoked(role, ticket);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Session, keysym, portal::trigger, session_from};
    use crate::global_hotkey::{Chord, MOD_COMMAND, MOD_CONTROL, MOD_OPTION, MOD_SHIFT};
    use ardia_state::shortcuts::Key;

    #[test]
    fn a_wayland_session_uses_the_portal_even_with_xwayland_running() {
        assert_eq!(
            session_from(Some("wayland-1"), Some(":0")),
            Some(Session::Wayland)
        );
        assert_eq!(session_from(Some(""), Some(":0")), Some(Session::X11));
        assert_eq!(session_from(None, None), None);
    }

    #[test]
    fn keys_become_x_keysyms() {
        assert_eq!(keysym(Key::Char('N')), Some(0x6E));
        assert_eq!(keysym(Key::Char('7')), Some(0x37));
        assert_eq!(keysym(Key::Char('\u{f6}')), Some(0xF6));
        assert_eq!(
            keysym(Key::Char('\u{434}')),
            Some(0x06C4),
            "д is the legacy Cyrillic_de keysym that X keymaps carry"
        );
        assert_eq!(
            keysym(Key::Char('\u{3b1}')),
            Some(0x07E1),
            "α is Greek_alpha"
        );
        assert_eq!(keysym(Key::Char('\u{414}')), Some(0x06C4));
        assert_eq!(keysym(Key::Char('\u{2603}')), Some(0x0100_2603));
        assert_eq!(keysym(Key::Function(1)), Some(0xFFBE));
        assert_eq!(keysym(Key::Function(12)), Some(0xFFC9));
        assert_eq!(keysym(Key::Function(36)), None);
        assert_eq!(keysym(Key::Space), Some(0x20));
    }

    #[test]
    fn the_portal_is_offered_the_same_chord_as_its_preferred_trigger() {
        let chord = |key_code, modifiers| Chord {
            key_code,
            modifiers,
        };
        assert_eq!(
            trigger(chord(0x6E, MOD_COMMAND | MOD_OPTION)).as_deref(),
            Some("CTRL+ALT+n")
        );
        assert_eq!(
            trigger(chord(0x20, MOD_CONTROL | MOD_SHIFT)).as_deref(),
            Some("SHIFT+LOGO+space")
        );
        assert_eq!(trigger(chord(0xFFBE, 0)).as_deref(), Some("F1"));
        assert_eq!(
            trigger(chord(0x2C, MOD_COMMAND)).as_deref(),
            Some("CTRL+comma")
        );
        assert_eq!(
            trigger(chord(0x06C4, MOD_COMMAND)).as_deref(),
            Some("CTRL+Cyrillic_de")
        );
    }
}
