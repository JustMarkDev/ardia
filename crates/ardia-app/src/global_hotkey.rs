use std::time::Duration;

use ardia_state::BrowserState;
use ardia_state::shortcuts::{Key, Platform, Shortcut};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, WindowId};

use crate::coordinator::AppCoordinator;

pub const COMMAND: &str = "newLittleArdia";
pub const SEARCH_COMMAND: &str = "searchWithLittleArdia";
pub const CARBON_COMMAND: u32 = 0x0100;
pub const CARBON_SHIFT: u32 = 0x0200;
pub const CARBON_OPTION: u32 = 0x0800;
pub const CARBON_CONTROL: u32 = 0x1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub key_code: u32,
    pub modifiers: u32,
}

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

pub fn chord(shortcut: &Shortcut, layout: &KeyLayout) -> Option<Chord> {
    let m = shortcut.modifiers;
    let function_key = matches!(shortcut.key, Key::Function(_));
    if m.function && !function_key {
        return None;
    }
    let modifiers = if m.command { CARBON_COMMAND } else { 0 }
        | if m.option { CARBON_OPTION } else { 0 }
        | if m.control { CARBON_CONTROL } else { 0 }
        | if m.shift { CARBON_SHIFT } else { 0 };
    if modifiers & (CARBON_COMMAND | CARBON_CONTROL) == 0 && !function_key {
        return None;
    }
    Some(Chord {
        key_code: key_code(shortcut.key, layout)?,
        modifiers,
    })
}

#[cfg(target_os = "macos")]
mod search;

pub fn wanted(
    state: &BrowserState,
    app_active: bool,
    layout: impl FnOnce() -> Vec<Option<String>>,
) -> Option<Chord> {
    if app_active || !state.settings.little_ardia_shortcut_from_any_app {
        return None;
    }
    let map = state.shortcut_map(Platform::current());
    let shortcut = map.primary(COMMAND)?;
    chord(shortcut, &layout())
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::Weak;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2_foundation::MainThreadMarker;

    use super::{
        Chord,
        search::{HotKeyRole, HotKeys, wanted_search},
        wanted,
    };
    use crate::coordinator::AppCoordinator;
    use crate::main_thread::mac::app_active;
    use ardia_state::shortcuts::ShiftLayer;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct EventHotKeyId {
        signature: u32,
        id: u32,
    }

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn RegisterEventHotKey(
            key_code: u32,
            modifiers: u32,
            id: EventHotKeyId,
            target: *mut c_void,
            options: u32,
            out: *mut *mut c_void,
        ) -> i32;
        fn UnregisterEventHotKey(hot_key: *mut c_void) -> i32;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: Handler,
            count: u32,
            list: *const EventTypeSpec,
            data: *mut c_void,
            out: *mut *mut c_void,
        ) -> i32;
        fn GetEventParameter(
            event: *mut c_void,
            name: u32,
            desired: u32,
            actual: *mut u32,
            size: usize,
            actual_size: *mut usize,
            data: *mut c_void,
        ) -> i32;
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyUnicodeKeyLayoutData: *const c_void;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
        fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
        fn UCKeyTranslate(
            layout: *const c_void,
            key_code: u16,
            action: u16,
            modifiers: u32,
            keyboard_type: u32,
            options: u32,
            dead_keys: *mut u32,
            max_length: usize,
            length: *mut usize,
            chars: *mut u16,
        ) -> i32;
        fn LMGetKbdType() -> u8;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFRelease(object: *const c_void);
    }

    const KEY_ACTION_DISPLAY: u16 = 3;
    const KEY_ACTION_DOWN: u16 = 0;
    const NO_DEAD_KEYS: u32 = 1;
    const INPUT_SOURCE_CHANGED: &str =
        "com.apple.Carbon.TISNotifySelectedKeyboardInputSourceChanged";

    const SHIFT_KEY_STATE: u32 = 0x02;

    thread_local! {
        static SHIFT_LAYER: RefCell<Option<ShiftLayer>> = const { RefCell::new(None) };
        static SHIFT_LAYER_EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    }

    static TEXT_INPUT_SOURCES: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub fn shift_layer_epoch() -> u64 {
        SHIFT_LAYER_EPOCH.with(std::cell::Cell::get)
    }

    #[cfg(test)]
    pub(crate) fn hold_shift_layer(layer: ShiftLayer) {
        SHIFT_LAYER.with(|held| *held.borrow_mut() = Some(layer));
    }

    pub fn shift_layer() -> ShiftLayer {
        SHIFT_LAYER.with(|layer| {
            layer
                .borrow_mut()
                .get_or_insert_with(|| {
                    super::main_keys_shift_layer(
                        &live_layout(),
                        &translated_layout(SHIFT_KEY_STATE),
                    )
                })
                .clone()
        })
    }

    pub fn live_layout() -> Vec<Option<String>> {
        translated_layout(0)
    }

    fn translated_layout(modifier_state: u32) -> Vec<Option<String>> {
        let (action, options) = if modifier_state == 0 {
            (KEY_ACTION_DISPLAY, 0)
        } else {
            (KEY_ACTION_DOWN, NO_DEAD_KEYS)
        };
        let mut typed = vec![None; usize::from(super::LAYOUT_KEY_CODES)];
        if MainThreadMarker::new().is_none() && !cfg!(test) {
            return typed;
        }
        let _one_at_a_time = TEXT_INPUT_SOURCES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return typed;
            }
            let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            let layout = if data.is_null() {
                std::ptr::null()
            } else {
                CFDataGetBytePtr(data)
            };
            if !layout.is_null() {
                let keyboard = u32::from(LMGetKbdType());
                for (code, slot) in typed.iter_mut().enumerate() {
                    let mut dead = 0u32;
                    let mut length = 0usize;
                    let mut chars = [0u16; 4];
                    let status = UCKeyTranslate(
                        layout.cast(),
                        code as u16,
                        action,
                        modifier_state,
                        keyboard,
                        options,
                        &mut dead,
                        chars.len(),
                        &mut length,
                        chars.as_mut_ptr(),
                    );
                    if status == 0 && length > 0 {
                        *slot = String::from_utf16(&chars[..length.min(chars.len())]).ok();
                    }
                }
            }
            CFRelease(source);
        }
        typed
    }

    const SIGNATURE: u32 = 0x4172_4C41;
    const KEYBOARD_CLASS: u32 = 0x6B65_7962;
    const HOT_KEY_PRESSED: u32 = 5;
    const DIRECT_OBJECT: u32 = 0x2D2D_2D2D;
    const HOT_KEY_ID_TYPE: u32 = 0x686B_6964;
    const NOT_HANDLED: i32 = -9874;

    #[derive(Default)]
    struct Slot {
        registered: Option<(Chord, usize)>,
        held_back: Option<Chord>,
        refused: Option<Chord>,
    }

    impl Slot {
        fn current(&self) -> Option<Chord> {
            self.registered
                .map(|(chord, _)| chord)
                .or(self.held_back)
                .or(self.refused)
        }
    }

    #[derive(Default)]
    struct HotKey {
        coordinator: Weak<AppCoordinator>,
        background: bool,
        little: Slot,
        search: Slot,
        handler: bool,
        watching: bool,
        layout: Option<Vec<Option<String>>>,
    }

    impl HotKey {
        fn slot(&mut self, role: HotKeyRole) -> &mut Slot {
            match role {
                HotKeyRole::Little => &mut self.little,
                HotKeyRole::Search => &mut self.search,
            }
        }
    }

    thread_local! {
        static HOT_KEY: RefCell<HotKey> = RefCell::new(HotKey::default());
    }

    extern "C" fn pressed(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
        let mut id = EventHotKeyId::default();
        let status = unsafe {
            GetEventParameter(
                event,
                DIRECT_OBJECT,
                HOT_KEY_ID_TYPE,
                std::ptr::null_mut(),
                std::mem::size_of::<EventHotKeyId>(),
                std::ptr::null_mut(),
                (&raw mut id).cast(),
            )
        };
        if status != 0 || id.signature != SIGNATURE {
            return NOT_HANDLED;
        }
        let Some(role) = HotKeyRole::from_id(id.id) else {
            return NOT_HANDLED;
        };
        let coordinator = HOT_KEY.with(|h| h.borrow().coordinator.upgrade());
        if let Some(coordinator) = coordinator {
            match role {
                HotKeyRole::Little => {
                    log::info!("the Little Ardia shortcut was pressed in another app");
                    coordinator.open_little_ardia_from_shortcut();
                }
                HotKeyRole::Search => {
                    log::info!("the Search with Little Ardia shortcut was pressed");
                    coordinator.toggle_little_search_from_shortcut();
                }
            }
        }
        0
    }

    fn unregister(slot: &mut Slot) {
        if let Some((_, reference)) = slot.registered.take() {
            unsafe {
                UnregisterEventHotKey(reference as *mut c_void);
            }
        }
        slot.held_back = None;
        slot.refused = None;
    }

    fn install_handler(hot_key: &mut HotKey) {
        if hot_key.handler {
            return;
        }
        let spec = EventTypeSpec {
            event_class: KEYBOARD_CLASS,
            event_kind: HOT_KEY_PRESSED,
        };
        let mut handler = std::ptr::null_mut();
        let status = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                pressed,
                1,
                &spec,
                std::ptr::null_mut(),
                &mut handler,
            )
        };
        hot_key.handler = status == 0;
    }

    fn watch_activation() {
        use crate::note_center::{Center, Queue, observe_forever};
        let names = [
            (Center::App, "NSApplicationDidBecomeActiveNotification"),
            (Center::App, "NSApplicationDidResignActiveNotification"),
            (Center::Distributed, INPUT_SOURCE_CHANGED),
        ];
        for (center, name) in names {
            let layout_changed = name == INPUT_SOURCE_CHANGED;
            let block = RcBlock::new(move |_: NonNull<AnyObject>| {
                if layout_changed {
                    let coordinator = HOT_KEY.with(|h| h.borrow().coordinator.upgrade());
                    input_source_changed(coordinator.as_deref());
                }
                refresh();
            });
            observe_forever(center, name, Queue::Main, &block);
        }
    }

    pub(crate) fn input_source_changed(coordinator: Option<&AppCoordinator>) {
        HOT_KEY.with(|h| h.borrow_mut().layout = None);
        SHIFT_LAYER.with(|layer| layer.borrow_mut().take());
        SHIFT_LAYER_EPOCH.with(|epoch| epoch.set(epoch.get().wrapping_add(1)));
        if let Some(coordinator) = coordinator {
            coordinator.effect(crate::coordinator::ShellEffect::InstallMenu);
        }
    }

    fn cached_layout() -> Vec<Option<String>> {
        HOT_KEY.with(|h| {
            h.borrow_mut()
                .layout
                .get_or_insert_with(live_layout)
                .clone()
        })
    }

    pub fn refresh() {
        let Some(coordinator) = HOT_KEY.with(|h| h.borrow().coordinator.upgrade()) else {
            return;
        };
        let state = coordinator.store().snapshot();
        let active = app_active();
        let keys = HotKeys::of(
            wanted(&state, active, cached_layout),
            wanted_search(&state, active, cached_layout),
        );
        HOT_KEY.with(|h| {
            let mut hot_key = h.borrow_mut();
            for role in HotKeyRole::ALL {
                if hot_key.slot(role).current() != role.chord(keys) {
                    unregister(hot_key.slot(role));
                }
            }
            for role in HotKeyRole::ALL {
                register(&mut hot_key, role, role.chord(keys));
            }
        });
    }

    fn register(hot_key: &mut HotKey, role: HotKeyRole, want: Option<Chord>) {
        if hot_key.slot(role).current() == want {
            return;
        }
        let Some(chord) = want else {
            return;
        };
        if hot_key.background {
            hot_key.slot(role).held_back = Some(chord);
            log::info!(
                "global shortcut {}/{} not registered (background mode)",
                chord.key_code,
                chord.modifiers
            );
            return;
        }
        install_handler(hot_key);
        let mut reference = std::ptr::null_mut();
        let status = unsafe {
            RegisterEventHotKey(
                chord.key_code,
                chord.modifiers,
                EventHotKeyId {
                    signature: SIGNATURE,
                    id: role.id(),
                },
                GetApplicationEventTarget(),
                0,
                &mut reference,
            )
        };
        if status != 0 || reference.is_null() {
            log::info!(
                "global shortcut {}/{} is taken ({status})",
                chord.key_code,
                chord.modifiers
            );
            if role == HotKeyRole::Search {
                ardia_telemetry::counts::count("little_ardia_search_shortcut_taken");
                hot_key.slot(role).refused = Some(chord);
            }
            return;
        }
        hot_key.slot(role).registered = Some((chord, reference as usize));
    }

    pub fn sync(coordinator: &AppCoordinator, background: bool) {
        if MainThreadMarker::new().is_none() {
            return;
        }
        let first = HOT_KEY.with(|h| {
            let mut hot_key = h.borrow_mut();
            hot_key.coordinator = coordinator.weak();
            hot_key.background = background;
            !std::mem::replace(&mut hot_key.watching, true)
        });
        if first {
            watch_activation();
        }
        refresh();
    }
}

impl AppCoordinator {
    #[cfg(any(test, target_os = "macos"))]
    pub(crate) fn open_little_ardia_from_shortcut(&self) {
        ardia_telemetry::counts::count("little_ardia_global_shortcut_opens");
        self.summon_little_ardia(None, "little_ardia_global_shortcut_behind");
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn toggle_little_search_from_shortcut(&self) {
        ardia_telemetry::counts::count("little_ardia_search_shortcut_presses");
        self.toggle_little_search();
    }

    pub(crate) fn toggle_little_search(&self) {
        self.effect(crate::coordinator::ShellEffect::ToggleLittleSearch);
    }

    pub(crate) fn open_little_ardia_from_search(&self, url: String) {
        if url.trim().is_empty() {
            return;
        }
        ardia_telemetry::counts::count("little_ardia_search_bar_results_opened");
        self.summon_little_ardia(Some(url), "little_ardia_search_result_behind");
    }

    fn summon_little_ardia(&self, url: Option<String>, behind: &'static str) {
        let summon = !self.config().background && !app_in_front();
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
        if !landed(keyed, app_in_front()) {
            log::info!("the summoned Little Ardia window isn't in front with the keyboard");
            ardia_telemetry::counts::count(behind);
        }
    }

    pub(crate) fn sync_global_hotkey(&self) {
        #[cfg(target_os = "macos")]
        mac::sync(self, self.config.background);
    }
}

pub const WORKS_FROM_OTHER_APPS: bool = cfg!(target_os = "macos");

pub fn landed(keyed: bool, app_in_front: bool) -> bool {
    keyed && app_in_front
}

#[cfg(target_os = "macos")]
pub fn live_shift_layer() -> ardia_state::shortcuts::ShiftLayer {
    mac::shift_layer()
}

#[cfg(target_os = "macos")]
pub fn shift_layer_epoch() -> u64 {
    mac::shift_layer_epoch()
}

#[cfg(all(target_os = "macos", test))]
pub(crate) fn input_source_changed(coordinator: &AppCoordinator) {
    mac::input_source_changed(Some(coordinator));
}

#[cfg(all(target_os = "macos", test))]
pub(crate) fn hold_shift_layer(layer: ardia_state::shortcuts::ShiftLayer) {
    mac::hold_shift_layer(layer);
}

#[cfg(target_os = "macos")]
fn app_in_front() -> bool {
    crate::main_thread::mac::app_active()
}

#[cfg(not(target_os = "macos"))]
fn app_in_front() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::settings::SettingsPatch;
    use ardia_state::shortcuts::Modifiers;

    #[cfg(target_os = "macos")]
    #[test]
    fn input_source_change_drops_the_cached_shift_layer_and_bumps_the_epoch() {
        let held = ardia_state::shortcuts::ShiftLayer::from_keys([('1', '"')]);
        hold_shift_layer(held.clone());
        assert_eq!(live_shift_layer(), held);
        let epoch = shift_layer_epoch();
        mac::input_source_changed(None);
        assert_eq!(shift_layer_epoch(), epoch.wrapping_add(1));
        assert_ne!(
            live_shift_layer(),
            held,
            "a layout change must re-read the keyboard instead of serving the cached layer"
        );
    }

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

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macs_own_layout_translates_its_keys() {
        let live = mac::live_layout();
        assert_eq!(live.len(), usize::from(LAYOUT_KEY_CODES));
        let typed = live.iter().filter(|t| t.is_some()).count();
        assert!(typed > 30, "only {typed} keys typed anything");
        assert!(key_code(Key::Char('1'), &live).is_some());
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

    #[cfg(target_os = "macos")]
    #[test]
    fn a_us_mac_keeps_shift_equals_as_plus_beside_its_keypad_plus() {
        let live = mac::live_layout();
        if live.get(0x18).cloned().flatten().as_deref() != Some("=") {
            return;
        }
        assert_eq!(
            live.get(0x45).cloned().flatten().as_deref(),
            Some("+"),
            "a US Mac's keypad types +"
        );
        assert_eq!(live_shift_layer().base_of('+'), Some('='));
        assert_eq!(live_shift_layer().base_of('{'), Some('['));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macs_own_layout_knows_which_symbols_need_shift() {
        let layer = live_shift_layer();
        let shifted: Vec<(char, char)> = mac::live_layout()
            .iter()
            .flatten()
            .filter_map(|typed| typed.chars().next())
            .filter_map(|base| Some((base, layer.typed_with_shift(base)?)))
            .collect();
        assert!(shifted.len() >= 5, "only {shifted:?} need Shift");
        for (base, typed) in shifted {
            assert_eq!(layer.base_of(typed), Some(base), "{typed} sits on {base}");
            assert!(!typed.is_alphabetic(), "{typed} is a letter");
        }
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
                modifiers: CARBON_COMMAND | CARBON_OPTION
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
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("hotkey-press"),
        ));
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
        app.open_little_ardia_from_shortcut();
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
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("hotkey-landing"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let consent = ardia_telemetry::consent_now();
        let _ = ardia_telemetry::counts::take(consent.as_ref());
        app.open_little_ardia_from_shortcut();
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
