use std::sync::Arc;

pub use crate::global_hotkey::chord::{HotKeyRole, HotKeys};
use crate::global_hotkey::{
    Chord, KeyCodes, MOD_OPTION, MOD_SHIFT, SEARCH_COMMAND, chord_in, wanted_in,
};
use ardia_state::{
    BrowserState, ProfileId,
    settings::Settings,
    shortcuts::{Key, Platform, Shortcut},
};

pub fn search_chord_in(shortcut: &Shortcut, codes: &mut impl KeyCodes) -> Option<Chord> {
    if let Some(chord) = chord_in(shortcut, codes) {
        return Some(chord);
    }
    let m = shortcut.modifiers;
    let named_key = !matches!(shortcut.key, Key::Char(c) if c != ' ');
    if !named_key || !m.option || m.function {
        return None;
    }
    let typed = codes.code(shortcut.key)?;
    Some(Chord {
        key_code: typed.key_code,
        modifiers: MOD_OPTION | if m.shift { MOD_SHIFT } else { 0 } | typed.modifiers,
    })
}

pub fn wanted_search_in(
    state: &BrowserState,
    app_active: bool,
    codes: &mut impl KeyCodes,
) -> Option<Chord> {
    if app_active {
        return None;
    }
    let map = state.shortcut_map(Platform::current());
    let shortcut = map.primary(SEARCH_COMMAND)?;
    search_chord_in(shortcut, codes)
}

impl HotKeys {
    pub fn wanted(state: &BrowserState, app_active: bool, codes: &mut impl KeyCodes) -> Self {
        HotKeys::of(
            wanted_in(state, app_active, codes),
            wanted_search_in(state, app_active, codes),
        )
    }
}

pub struct WantedKeys {
    settings: Arc<Settings>,
    profile_order: Arc<Vec<ProfileId>>,
    app_active: bool,
    pub keys: HotKeys,
}

impl WantedKeys {
    pub fn new(state: &BrowserState, app_active: bool, keys: HotKeys) -> Self {
        WantedKeys {
            settings: Arc::clone(&state.settings),
            profile_order: Arc::clone(&state.profile_order),
            app_active,
            keys,
        }
    }

    pub fn answers(&self, state: &BrowserState, app_active: bool) -> bool {
        self.app_active == app_active
            && Arc::ptr_eq(&self.settings, &state.settings)
            && Arc::ptr_eq(&self.profile_order, &state.profile_order)
    }
}
