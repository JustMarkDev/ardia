use std::sync::{Arc, Mutex, PoisonError, Weak};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, Keycode, Mapping, ModMask, Window};
use x11rb::rust_connection::RustConnection;

use super::{hop, keyboard_remapped, pressed};
use crate::coordinator::AppCoordinator;
use crate::global_hotkey::registry::{GlobalShortcut, Presses};
use crate::global_hotkey::search::HotKeyRole;
use crate::global_hotkey::{self, Chord};

const SHIFT: u16 = 1;
const LOCK: u16 = 2;
const CONTROL: u16 = 4;
const ALT: u16 = 8;
const NUM_LOCK: u16 = 16;
const SUPER: u16 = 64;
const LOCK_STATES: [u16; 4] = [0, LOCK, NUM_LOCK, LOCK | NUM_LOCK];
const CHORD_MASK: u16 = SHIFT | CONTROL | ALT | SUPER;
const CORE_GROUP_COLUMNS: usize = 4;
const KEYPAD_KEYSYMS: std::ops::RangeInclusive<u32> = 0xFF80..=0xFFBD;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Grab {
    ticket: u64,
    role: HotKeyRole,
    keycode: Keycode,
    mods: u16,
}

pub struct X11 {
    connection: Arc<RustConnection>,
    root: Window,
    grabs: Arc<Mutex<Vec<Grab>>>,
    next: u64,
}

pub fn x_modifiers(modifiers: u32) -> u16 {
    let has = |bit: u32| modifiers & bit != 0;
    (if has(global_hotkey::MOD_COMMAND) {
        CONTROL
    } else {
        0
    }) | if has(global_hotkey::MOD_OPTION) {
        ALT
    } else {
        0
    } | if has(global_hotkey::MOD_CONTROL) {
        SUPER
    } else {
        0
    } | if has(global_hotkey::MOD_SHIFT) {
        SHIFT
    } else {
        0
    }
}

fn same_symbol(mapped: u32, wanted: u32) -> bool {
    if mapped == wanted {
        return true;
    }
    let typed = |sym: u32| xkeysym::Keysym::new(sym).key_char();
    mapped != 0
        && !KEYPAD_KEYSYMS.contains(&mapped)
        && typed(wanted).is_some()
        && typed(mapped) == typed(wanted)
}

pub fn find_keycode(
    keysyms: &[u32],
    per_keycode: usize,
    first: Keycode,
    wanted: u32,
) -> Option<(Keycode, bool)> {
    let rows = || keysyms.chunks(per_keycode.max(1)).enumerate();
    let at_level = |level: usize| {
        rows().find_map(|(row, syms)| {
            syms.iter()
                .take(CORE_GROUP_COLUMNS)
                .skip(level)
                .step_by(2)
                .any(|sym| same_symbol(*sym, wanted))
                .then_some(row)
        })
    };
    let (row, shifted) = match at_level(0) {
        Some(row) => (row, false),
        None => (at_level(1)?, true),
    };
    Some((first.checked_add(u8::try_from(row).ok()?)?, shifted))
}

pub fn keyboard_mapping_changed(event: &Event) -> bool {
    matches!(event, Event::MappingNotify(notify) if notify.request == Mapping::KEYBOARD)
}

fn physically_taken(grabs: &[Grab], keycode: Keycode, mods: u16) -> bool {
    grabs
        .iter()
        .any(|grab| grab.keycode == keycode && grab.mods == mods)
}

fn grabbed(grabs: &Mutex<Vec<Grab>>, keycode: Keycode, state: u16) -> Option<Grab> {
    let mods = state & CHORD_MASK;
    grabs
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|grab| grab.keycode == keycode && grab.mods == mods)
        .copied()
}

impl X11 {
    pub fn start(coordinator: Weak<AppCoordinator>) -> Option<Self> {
        let (connection, screen) = match x11rb::connect(None) {
            Ok(connected) => connected,
            Err(problem) => {
                log::info!("the X server didn't take a global shortcut connection: {problem}");
                return None;
            }
        };
        let root = connection.setup().roots.get(screen)?.root;
        let connection = Arc::new(connection);
        let grabs = Arc::new(Mutex::new(Vec::new()));
        let listening = (Arc::clone(&connection), Arc::clone(&grabs));
        let started = crate::counted::thread_under(
            "ardia-global-shortcuts",
            crate::counted::token(),
            move || listen(&listening.0, &listening.1, &coordinator),
        );
        if let Err(problem) = started {
            log::warn!("the global shortcut thread didn't start: {problem}");
            return None;
        }
        Some(X11 {
            connection,
            root,
            grabs,
            next: 0,
        })
    }

    fn keycode(&self, keysym: u32) -> Option<(Keycode, bool)> {
        let setup = self.connection.setup();
        let first = setup.min_keycode;
        let count = setup.max_keycode.checked_sub(first)?.checked_add(1)?;
        let mapping = self
            .connection
            .get_keyboard_mapping(first, count)
            .ok()?
            .reply()
            .ok()?;
        find_keycode(
            &mapping.keysyms,
            usize::from(mapping.keysyms_per_keycode),
            first,
            keysym,
        )
    }

    fn ungrab(&self, keycode: Keycode, mods: u16, locks: &[u16]) {
        for lock in locks {
            if let Err(problem) =
                self.connection
                    .ungrab_key(keycode, self.root, ModMask::from(mods | lock))
            {
                log::debug!("the X server didn't release a global shortcut: {problem}");
            }
        }
        if let Err(problem) = self.connection.flush() {
            log::debug!("the X connection didn't flush: {problem}");
        }
    }
}

impl GlobalShortcut for X11 {
    type Handle = u64;

    fn register(&mut self, role: HotKeyRole, chord: Chord) -> Option<u64> {
        let (keycode, shifted) = self.keycode(chord.key_code)?;
        let mods = x_modifiers(chord.modifiers) | if shifted { SHIFT } else { 0 };
        let taken = physically_taken(
            &self.grabs.lock().unwrap_or_else(PoisonError::into_inner),
            keycode,
            mods,
        );
        if taken {
            log::info!("another global shortcut already holds this key");
            return None;
        }
        for (done, lock) in LOCK_STATES.iter().enumerate() {
            let grabbed = self
                .connection
                .grab_key(
                    false,
                    self.root,
                    ModMask::from(mods | lock),
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .ok()
                .and_then(|cookie| cookie.check().ok())
                .is_some();
            if !grabbed {
                self.ungrab(keycode, mods, &LOCK_STATES[..done]);
                return None;
            }
        }
        self.next += 1;
        let ticket = self.next;
        self.grabs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Grab {
                ticket,
                role,
                keycode,
                mods,
            });
        Some(ticket)
    }

    fn unregister(&mut self, _: HotKeyRole, ticket: u64) {
        let released = {
            let mut grabs = self.grabs.lock().unwrap_or_else(PoisonError::into_inner);
            let at = grabs.iter().position(|grab| grab.ticket == ticket);
            at.map(|at| grabs.remove(at))
        };
        if let Some(grab) = released {
            self.ungrab(grab.keycode, grab.mods, &LOCK_STATES);
        }
    }
}

fn listen(
    connection: &RustConnection,
    grabs: &Mutex<Vec<Grab>>,
    coordinator: &Weak<AppCoordinator>,
) {
    let mut presses = Presses::default();
    let mut tickets = [0u64; 2];
    while coordinator.strong_count() > 0 {
        let event = match connection.wait_for_event() {
            Ok(event) => event,
            Err(problem) => {
                log::info!("the global shortcut connection to the X server closed: {problem}");
                return;
            }
        };
        match event {
            Event::KeyPress(key) => {
                let Some(grab) = grabbed(grabs, key.detail, u16::from(key.state)) else {
                    continue;
                };
                if std::mem::replace(&mut tickets[grab.role.index()], grab.ticket) != grab.ticket {
                    presses.forget(grab.role);
                }
                if presses.pressed(grab.role, u64::from(key.time)) {
                    let (role, ticket) = (grab.role, grab.ticket);
                    hop(coordinator, move |app| pressed(app, role, ticket, None));
                }
            }
            Event::KeyRelease(key) => {
                if let Some(grab) = grabbed(grabs, key.detail, u16::from(key.state)) {
                    presses.released(grab.role, u64::from(key.time));
                }
            }
            event if keyboard_mapping_changed(&event) => {
                hop(coordinator, keyboard_remapped);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ALT, CONTROL, Grab, LOCK, NUM_LOCK, SHIFT, SUPER, find_keycode, grabbed,
        keyboard_mapping_changed, physically_taken, x_modifiers,
    };
    use crate::global_hotkey::search::HotKeyRole;
    use crate::global_hotkey::{MOD_COMMAND, MOD_CONTROL, MOD_OPTION, MOD_SHIFT};
    use std::sync::Mutex;

    #[test]
    fn chord_modifiers_map_to_the_x_masks() {
        assert_eq!(x_modifiers(MOD_COMMAND | MOD_OPTION), CONTROL | ALT);
        assert_eq!(x_modifiers(MOD_CONTROL | MOD_SHIFT), SUPER | SHIFT);
        assert_eq!(x_modifiers(0), 0);
    }

    const US_SLASH_AND_N: [u32; 8] = [0x2F, 0x3F, 0x2F, 0x3F, 0x6E, 0x4E, 0x6E, 0x4E];

    #[test]
    fn a_symbol_on_the_shift_level_grabs_with_shift() {
        assert_eq!(
            find_keycode(&US_SLASH_AND_N, 4, 61, 0x3F),
            Some((61, true)),
            "Ctrl+? grabs Shift+slash, not plain slash"
        );
        assert_eq!(
            find_keycode(&US_SLASH_AND_N, 4, 61, 0x2F),
            Some((61, false))
        );
        assert_eq!(
            find_keycode(&US_SLASH_AND_N, 4, 61, 0x6E),
            Some((62, false))
        );
        assert_eq!(find_keycode(&US_SLASH_AND_N, 4, 61, 0x5A), None);
    }

    #[test]
    fn a_legacy_cyrillic_keymap_matches_by_character() {
        let cyrillic_de = [0x64, 0x44, 0x06C4, 0x06E4];
        assert_eq!(find_keycode(&cyrillic_de, 2, 40, 0x06C4), Some((41, false)));
        assert_eq!(
            find_keycode(&cyrillic_de, 2, 40, 0x0100_0434),
            Some((41, false)),
            "a Unicode keysym still finds the legacy Cyrillic_de key"
        );
        assert_eq!(
            find_keycode(&[0x0100_0434, 0], 2, 40, 0x06C4),
            Some((40, false))
        );
    }

    #[test]
    fn a_symbol_in_a_secondary_layout_group_is_found() {
        let us_then_russian = [0x64, 0x44, 0x06C4, 0x06E4, 0, 0, 0, 0];
        assert_eq!(
            find_keycode(&us_then_russian, 8, 40, 0x06C4),
            Some((40, false)),
            "Cyrillic_de sits in the second group of the d key"
        );
        assert_eq!(
            find_keycode(&us_then_russian, 8, 40, 0x06E4),
            Some((40, true))
        );
        assert_eq!(
            find_keycode(&us_then_russian, 8, 40, 0x64),
            Some((40, false))
        );
    }

    #[test]
    fn a_symbol_that_needs_alt_gr_is_never_grabbed_as_the_plain_key() {
        let euro_on_e = [0x65, 0x45, 0x65, 0x45, 0x20AC, 0x20AC, 0, 0];
        assert_eq!(
            find_keycode(&euro_on_e, 8, 26, 0x20AC),
            None,
            "Ctrl+\u{20ac} must not register as Ctrl+E"
        );
        assert_eq!(find_keycode(&euro_on_e, 8, 26, 0x65), Some((26, false)));
    }

    #[test]
    fn a_main_keyboard_symbol_is_never_grabbed_on_the_keypad() {
        let equal_plus_and_keypad = [
            0x3D, 0x2B, 0x3D, 0x2B, 0x38, 0x2A, 0x38, 0x2A, 0xFFAB, 0xFFAB, 0xFFAB, 0xFFAB, 0xFFAA,
            0xFFAA, 0xFFAA, 0xFFAA,
        ];
        assert_eq!(
            find_keycode(&equal_plus_and_keypad, 4, 21, 0x2B),
            Some((21, true)),
            "Ctrl++ grabs Shift+equal, not KP_Add"
        );
        assert_eq!(
            find_keycode(&equal_plus_and_keypad, 4, 21, 0x2A),
            Some((22, true)),
            "Ctrl+* grabs Shift+8, not KP_Multiply"
        );
        assert_eq!(
            find_keycode(&equal_plus_and_keypad, 4, 21, 0xFFAB),
            Some((23, false))
        );
        assert_eq!(find_keycode(&[0xFFAB, 0xFFAB], 2, 86, 0x2B), None);
    }

    #[test]
    fn two_roles_never_share_one_physical_grab() {
        let little = Grab {
            ticket: 1,
            role: HotKeyRole::Little,
            keycode: 61,
            mods: CONTROL | SHIFT,
        };
        assert!(
            physically_taken(&[little], 61, CONTROL | SHIFT),
            "Ctrl+? and Ctrl+Shift+/ are the same key on a US keyboard"
        );
        assert!(!physically_taken(&[little], 61, CONTROL));
        assert!(!physically_taken(&[], 61, CONTROL | SHIFT));
    }

    #[test]
    fn a_keyboard_mapping_change_is_noticed() {
        use x11rb::protocol::Event;
        use x11rb::protocol::xproto::{Mapping, MappingNotifyEvent};
        let notify = |request| {
            Event::MappingNotify(MappingNotifyEvent {
                response_type: 34,
                sequence: 0,
                request,
                first_keycode: 8,
                count: 248,
            })
        };
        assert!(keyboard_mapping_changed(&notify(Mapping::KEYBOARD)));
        assert!(!keyboard_mapping_changed(&notify(Mapping::POINTER)));
        assert!(!keyboard_mapping_changed(&notify(Mapping::MODIFIER)));
    }

    #[test]
    fn caps_lock_and_num_lock_still_match_the_grab() {
        let grab = Grab {
            ticket: 3,
            role: HotKeyRole::Little,
            keycode: 57,
            mods: CONTROL | ALT,
        };
        let grabs = Mutex::new(vec![grab]);
        assert_eq!(grabbed(&grabs, 57, CONTROL | ALT), Some(grab));
        assert_eq!(
            grabbed(&grabs, 57, CONTROL | ALT | LOCK | NUM_LOCK),
            Some(grab)
        );
        assert_eq!(grabbed(&grabs, 57, CONTROL), None);
        assert_eq!(grabbed(&grabs, 58, CONTROL | ALT), None);
    }
}
