use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Weak;

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2_foundation::MainThreadMarker;

mod search;

use crate::coordinator::AppCoordinator;
use crate::global_hotkey::{self, Chord, wanted};
use crate::main_thread::mac::app_active;
use ardia_state::shortcuts::ShiftLayer;
use search::{HotKeyRole, HotKeys, WantedKeys, wanted_search};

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
const INPUT_SOURCE_CHANGED: &str = "com.apple.Carbon.TISNotifySelectedKeyboardInputSourceChanged";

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

pub fn live_shift_layer() -> ShiftLayer {
    SHIFT_LAYER.with(|layer| {
        layer
            .borrow_mut()
            .get_or_insert_with(|| {
                global_hotkey::main_keys_shift_layer(
                    &live_layout(),
                    &translated_layout(SHIFT_KEY_STATE),
                )
            })
            .clone()
    })
}

fn live_layout() -> Vec<Option<String>> {
    translated_layout(0)
}

fn translated_layout(modifier_state: u32) -> Vec<Option<String>> {
    let (action, options) = if modifier_state == 0 {
        (KEY_ACTION_DISPLAY, 0)
    } else {
        (KEY_ACTION_DOWN, NO_DEAD_KEYS)
    };
    let mut typed = vec![None; usize::from(global_hotkey::LAYOUT_KEY_CODES)];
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
    wanted: Option<WantedKeys>,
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
                reset_input_source(coordinator.as_deref());
            }
            refresh();
        });
        observe_forever(center, name, Queue::Main, &block);
    }
}

fn reset_input_source(coordinator: Option<&AppCoordinator>) {
    HOT_KEY.with(|h| {
        let mut hot_key = h.borrow_mut();
        hot_key.layout = None;
        hot_key.wanted = None;
    });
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

fn refresh() {
    let Some(coordinator) = HOT_KEY.with(|h| h.borrow().coordinator.upgrade()) else {
        return;
    };
    let state = coordinator.store().snapshot();
    let active = app_active();
    let keys = wanted_keys(&state, active);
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

fn wanted_keys(state: &ardia_state::BrowserState, active: bool) -> HotKeys {
    let known = HOT_KEY.with(|h| {
        h.borrow()
            .wanted
            .as_ref()
            .filter(|wanted| wanted.answers(state, active))
            .map(|wanted| wanted.keys)
    });
    if let Some(keys) = known {
        return keys;
    }
    let keys = HotKeys::of(
        wanted(state, active, cached_layout),
        wanted_search(state, active, cached_layout),
    );
    HOT_KEY.with(|h| h.borrow_mut().wanted = Some(WantedKeys::new(state, active, keys)));
    keys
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

pub(crate) fn sync(coordinator: &AppCoordinator) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let first = HOT_KEY.with(|h| {
        let mut hot_key = h.borrow_mut();
        hot_key.coordinator = coordinator.weak();
        hot_key.background = coordinator.config.background;
        !std::mem::replace(&mut hot_key.watching, true)
    });
    if first {
        watch_activation();
    }
    refresh();
}

pub const WORKS_FROM_OTHER_APPS: bool = true;

pub fn window_cycle_key() -> Option<char> {
    let layout = live_layout();
    let text = layout.get(50)?.as_deref()?;
    let mut chars = text.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

pub(crate) fn app_in_front() -> bool {
    app_active()
}

impl AppCoordinator {
    pub(crate) fn toggle_little_search_from_shortcut(&self) {
        ardia_telemetry::counts::count("little_ardia_search_shortcut_presses");
        self.toggle_little_search();
    }
}

#[cfg(test)]
pub(crate) fn input_source_changed(coordinator: &AppCoordinator) {
    reset_input_source(Some(coordinator));
}

#[cfg(test)]
mod tests {
    use super::{
        HOT_KEY, HotKeys, WantedKeys, hold_shift_layer, live_layout, live_shift_layer,
        reset_input_source, shift_layer_epoch,
    };
    use crate::global_hotkey::{LAYOUT_KEY_CODES, key_code};
    use ardia_state::shortcuts::Key;

    #[test]
    fn wanted_keys_stay_until_settings_profiles_or_activation_change() {
        let state = ardia_state::BrowserState::default();
        let kept = WantedKeys::new(&state, false, HotKeys::default());
        assert!(kept.answers(&state, false));
        assert!(!kept.answers(&state, true));
        let mut resettled = state.clone();
        assert!(kept.answers(&resettled, false));
        resettled.settings = std::sync::Arc::new((*state.settings).clone());
        assert!(!kept.answers(&resettled, false));
        let mut reordered = state.clone();
        reordered.profile_order = std::sync::Arc::new((*state.profile_order).clone());
        assert!(!kept.answers(&reordered, false));
    }

    #[test]
    fn input_source_change_forgets_the_wanted_keys() {
        let state = ardia_state::BrowserState::default();
        HOT_KEY.with(|h| {
            h.borrow_mut().wanted = Some(WantedKeys::new(&state, false, HotKeys::default()))
        });
        reset_input_source(None);
        assert!(HOT_KEY.with(|h| h.borrow().wanted.is_none()));
    }

    #[test]
    fn input_source_change_drops_the_cached_shift_layer_and_bumps_the_epoch() {
        let held = ardia_state::shortcuts::ShiftLayer::from_keys([('1', '"')]);
        hold_shift_layer(held.clone());
        assert_eq!(live_shift_layer(), held);
        let epoch = shift_layer_epoch();
        reset_input_source(None);
        assert_eq!(shift_layer_epoch(), epoch.wrapping_add(1));
        assert_ne!(
            live_shift_layer(),
            held,
            "a layout change must re-read the keyboard instead of serving the cached layer"
        );
    }

    #[test]
    fn the_macs_own_layout_translates_its_keys() {
        let live = live_layout();
        assert_eq!(live.len(), usize::from(LAYOUT_KEY_CODES));
        let typed = live.iter().filter(|t| t.is_some()).count();
        assert!(typed > 30, "only {typed} keys typed anything");
        assert!(key_code(Key::Char('1'), &live).is_some());
    }

    #[test]
    fn a_us_mac_keeps_shift_equals_as_plus_beside_its_keypad_plus() {
        let live = live_layout();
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

    #[test]
    fn the_macs_own_layout_knows_which_symbols_need_shift() {
        let layer = live_shift_layer();
        let shifted: Vec<(char, char)> = live_layout()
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
}
