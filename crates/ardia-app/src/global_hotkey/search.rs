use std::sync::Arc;

use crate::global_hotkey::{
    CARBON_OPTION, CARBON_SHIFT, Chord, KeyLayout, SEARCH_COMMAND, chord, fixed_key_code,
};
use ardia_state::{
    BrowserState, ProfileId,
    settings::Settings,
    shortcuts::{Key, Platform, Shortcut},
};

pub fn search_chord(shortcut: &Shortcut, layout: &KeyLayout) -> Option<Chord> {
    if let Some(chord) = chord(shortcut, layout) {
        return Some(chord);
    }
    let m = shortcut.modifiers;
    let named_key = !matches!(shortcut.key, Key::Char(c) if c != ' ');
    if !named_key || !m.option || m.function {
        return None;
    }
    Some(Chord {
        key_code: fixed_key_code(shortcut.key)?,
        modifiers: CARBON_OPTION | if m.shift { CARBON_SHIFT } else { 0 },
    })
}

pub fn wanted_search(
    state: &BrowserState,
    app_active: bool,
    layout: impl FnOnce() -> Vec<Option<String>>,
) -> Option<Chord> {
    if app_active {
        return None;
    }
    let map = state.shortcut_map(Platform::current());
    let shortcut = map.primary(SEARCH_COMMAND)?;
    search_chord(shortcut, &layout())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HotKeys {
    pub little: Option<Chord>,
    pub search: Option<Chord>,
}

impl HotKeys {
    pub fn of(little: Option<Chord>, search: Option<Chord>) -> Self {
        HotKeys {
            little: little.filter(|chord| Some(*chord) != search),
            search,
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotKeyRole {
    Little,
    Search,
}

impl HotKeyRole {
    pub const ALL: [HotKeyRole; 2] = [HotKeyRole::Little, HotKeyRole::Search];

    pub const fn id(self) -> u32 {
        match self {
            HotKeyRole::Little => 1,
            HotKeyRole::Search => 2,
        }
    }

    pub fn from_id(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.id() == id)
    }

    pub fn chord(self, keys: HotKeys) -> Option<Chord> {
        match self {
            HotKeyRole::Little => keys.little,
            HotKeyRole::Search => keys.search,
        }
    }
}
