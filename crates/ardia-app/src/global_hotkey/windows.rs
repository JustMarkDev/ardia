use std::cell::RefCell;
use std::sync::Weak;
use std::sync::mpsc::{self, Receiver, Sender};

use ardia_state::shortcuts::{Key, ShiftLayer};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
    VkKeyScanW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
};

use crate::coordinator::AppCoordinator;
use crate::global_hotkey::driver::Driver;
use crate::global_hotkey::registry::GlobalShortcut;
use crate::global_hotkey::search::HotKeyRole;
use crate::global_hotkey::{self, Chord, KeyCodes};

const OPS_WAITING: u32 = WM_APP + 0x41;

enum Op {
    Register {
        ticket: u64,
        role: HotKeyRole,
        chord: Chord,
    },
    Unregister {
        role: HotKeyRole,
    },
}

struct Win32 {
    thread: u32,
    ops: Sender<Op>,
    next: u64,
}

impl Win32 {
    fn send(&self, op: Op) {
        if self.ops.send(op).is_ok() {
            unsafe {
                PostThreadMessageW(self.thread, OPS_WAITING, 0, 0);
            }
        }
    }
}

impl GlobalShortcut for Win32 {
    type Handle = u64;

    fn register(&mut self, role: HotKeyRole, chord: Chord) -> Option<u64> {
        self.next += 1;
        let ticket = self.next;
        self.send(Op::Register {
            ticket,
            role,
            chord,
        });
        Some(ticket)
    }

    fn unregister(&mut self, role: HotKeyRole, _: u64) {
        self.send(Op::Unregister { role });
    }
}

struct VirtualKeys;

impl KeyCodes for VirtualKeys {
    fn code(&mut self, key: Key) -> Option<Chord> {
        if let Some(code) = named_virtual_key(key) {
            return Some(global_hotkey::unmodified(code));
        }
        let Key::Char(c) = key else {
            return None;
        };
        let c = lowercase(c);
        let unit = u16::try_from(u32::from(c)).ok()?;
        typed_with(unsafe { VkKeyScanW(unit) })
            .or_else(|| ascii_virtual_key(c).map(global_hotkey::unmodified))
    }
}

pub fn lowercase(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => single,
        _ => c,
    }
}

pub fn typed_with(scan: i16) -> Option<Chord> {
    if scan == -1 {
        return None;
    }
    let [state, virtual_key] = scan.to_be_bytes();
    let has = |bit: u8| state & bit != 0;
    let modifiers = if has(1) { global_hotkey::MOD_SHIFT } else { 0 }
        | if has(2) {
            global_hotkey::MOD_COMMAND
        } else {
            0
        }
        | if has(4) { global_hotkey::MOD_OPTION } else { 0 };
    Some(Chord {
        key_code: u32::from(virtual_key),
        modifiers,
    })
}

pub fn named_virtual_key(key: Key) -> Option<u32> {
    Some(match key {
        Key::Char(' ') | Key::Space => 0x20,
        Key::Char(_) => return None,
        Key::Up => 0x26,
        Key::Down => 0x28,
        Key::Left => 0x25,
        Key::Right => 0x27,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::ForwardDelete => 0x2E,
        Key::Backspace => 0x08,
        Key::Tab => 0x09,
        Key::Enter => 0x0D,
        Key::Escape => 0x1B,
        Key::Function(n @ 1..=24) => 0x6F + u32::from(n),
        Key::Function(_) => return None,
    })
}

pub fn ascii_virtual_key(c: char) -> Option<u32> {
    c.is_ascii_alphanumeric()
        .then(|| u32::from(c.to_ascii_uppercase()))
}

pub fn hot_key_modifiers(modifiers: u32) -> u32 {
    let has = |bit: u32| modifiers & bit != 0;
    MOD_NOREPEAT
        | if has(global_hotkey::MOD_COMMAND) {
            MOD_CONTROL
        } else {
            0
        }
        | if has(global_hotkey::MOD_OPTION) {
            MOD_ALT
        } else {
            0
        }
        | if has(global_hotkey::MOD_CONTROL) {
            MOD_WIN
        } else {
            0
        }
        | if has(global_hotkey::MOD_SHIFT) {
            MOD_SHIFT
        } else {
            0
        }
}

thread_local! {
    static HOT_KEYS: RefCell<Option<Driver<Win32>>> = const { RefCell::new(None) };
}

pub fn works_from_other_apps() -> bool {
    true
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
    HOT_KEYS.with(|cell| {
        let mut driver = cell.borrow_mut();
        if driver.is_none() {
            *driver = start(coordinator.weak()).map(|win32| Driver::new(win32, true));
        }
        if let Some(driver) = driver.as_mut() {
            driver.sync(coordinator, &mut VirtualKeys);
        }
    });
}

fn start(coordinator: Weak<AppCoordinator>) -> Option<Win32> {
    let (ops, waiting) = mpsc::channel();
    let (ready, thread) = mpsc::channel();
    let started = crate::counted::thread_under(
        "ardia-global-shortcuts",
        crate::counted::token(),
        move || serve(coordinator, waiting, ready),
    );
    if let Err(problem) = started {
        log::warn!("the global shortcut thread didn't start: {problem}");
        return None;
    }
    let thread = thread.recv().ok()?;
    Some(Win32 {
        thread,
        ops,
        next: 0,
    })
}

fn serve(coordinator: Weak<AppCoordinator>, waiting: Receiver<Op>, ready: Sender<u32>) {
    let mut message = MSG::default();
    unsafe {
        PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
    }
    if ready.send(unsafe { GetCurrentThreadId() }).is_err() {
        return;
    }
    let mut tickets: [Option<u64>; 2] = [None; 2];
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        match message.message {
            WM_HOTKEY => {
                let Some(role) = u32::try_from(message.wParam)
                    .ok()
                    .and_then(HotKeyRole::from_id)
                else {
                    continue;
                };
                if let Some(ticket) = tickets[role.index()] {
                    hop(&coordinator, move |app| pressed(app, role, ticket));
                }
            }
            OPS_WAITING => {
                while let Ok(op) = waiting.try_recv() {
                    apply(&coordinator, &mut tickets, op);
                }
            }
            _ => {}
        }
        if coordinator.strong_count() == 0 {
            break;
        }
    }
    for role in HotKeyRole::ALL {
        if tickets[role.index()].take().is_some() {
            unsafe {
                UnregisterHotKey(std::ptr::null_mut(), role.id() as i32);
            }
        }
    }
}

fn apply(coordinator: &Weak<AppCoordinator>, tickets: &mut [Option<u64>; 2], op: Op) {
    match op {
        Op::Register {
            ticket,
            role,
            chord,
        } => {
            let registered = unsafe {
                RegisterHotKey(
                    std::ptr::null_mut(),
                    role.id() as i32,
                    hot_key_modifiers(chord.modifiers),
                    chord.key_code,
                )
            } != 0;
            if registered {
                tickets[role.index()] = Some(ticket);
            } else {
                hop(coordinator, move |app| revoked(app, role, ticket));
            }
        }
        Op::Unregister { role } => {
            if tickets[role.index()].take().is_some() {
                unsafe {
                    UnregisterHotKey(std::ptr::null_mut(), role.id() as i32);
                }
            }
        }
    }
}

fn hop(coordinator: &Weak<AppCoordinator>, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
    if let Some(coordinator) = coordinator.upgrade() {
        coordinator.post(job);
    }
}

fn pressed(coordinator: &AppCoordinator, role: HotKeyRole, ticket: u64) {
    let held = HOT_KEYS.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|driver| driver.holds(role, ticket))
    });
    if held {
        coordinator.global_shortcut_pressed(role, None);
    }
}

fn revoked(_: &AppCoordinator, role: HotKeyRole, ticket: u64) {
    HOT_KEYS.with(|cell| {
        if let Some(driver) = cell.borrow_mut().as_mut() {
            driver.revoked(role, ticket);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{ascii_virtual_key, hot_key_modifiers, lowercase, named_virtual_key, typed_with};
    use crate::global_hotkey::{Chord, MOD_COMMAND, MOD_CONTROL, MOD_OPTION, MOD_SHIFT};
    use ardia_state::shortcuts::Key;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL as WIN_CONTROL, MOD_NOREPEAT, MOD_SHIFT as WIN_SHIFT, MOD_WIN,
    };

    #[test]
    fn ctrl_alt_n_registers_as_ctrl_alt_with_no_repeat() {
        assert_eq!(
            hot_key_modifiers(MOD_COMMAND | MOD_OPTION),
            WIN_CONTROL | MOD_ALT | MOD_NOREPEAT
        );
        assert_eq!(
            hot_key_modifiers(MOD_CONTROL | MOD_SHIFT),
            MOD_WIN | WIN_SHIFT | MOD_NOREPEAT
        );
        assert_eq!(ascii_virtual_key('n'), Some(0x4E));
        assert_eq!(ascii_virtual_key('7'), Some(0x37));
        assert_eq!(ascii_virtual_key('\u{f6}'), None);
    }

    #[test]
    fn a_shifted_or_alt_gr_character_keeps_the_modifiers_that_type_it() {
        assert_eq!(
            typed_with(0x01BF),
            Some(Chord {
                key_code: 0xBF,
                modifiers: MOD_SHIFT
            }),
            "VkKeyScanW('?') on a US layout is Shift+VK_OEM_2"
        );
        assert_eq!(
            typed_with(0x00BF),
            Some(Chord {
                key_code: 0xBF,
                modifiers: 0
            })
        );
        assert_eq!(
            typed_with(0x0651),
            Some(Chord {
                key_code: 0x51,
                modifiers: MOD_COMMAND | MOD_OPTION
            }),
            "AltGr+Q types @ on a German layout"
        );
        assert_eq!(typed_with(-1), None);
        assert_eq!(lowercase('N'), 'n');
        assert_eq!(lowercase('?'), '?');
    }

    #[test]
    fn named_keys_map_to_their_virtual_keys() {
        assert_eq!(named_virtual_key(Key::Space), Some(0x20));
        assert_eq!(named_virtual_key(Key::Function(1)), Some(0x70));
        assert_eq!(named_virtual_key(Key::Function(24)), Some(0x87));
        assert_eq!(named_virtual_key(Key::Function(25)), None);
        assert_eq!(named_virtual_key(Key::Char('n')), None);
        assert_eq!(named_virtual_key(Key::Escape), Some(0x1B));
    }
}
