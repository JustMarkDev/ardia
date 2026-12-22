use ardia_state::BrowserState;
use ardia_state::omnibox::engines::SearchEngine;
use ardia_state::shortcuts::{Key, Modifiers as ShortcutModifiers, Shortcut};
use gpui::Modifiers;

use super::{CommandPanel, Outcome, PanelKey};
use crate::platform::Platform;
use crate::primitives::text_input::SubmitKind;

impl PanelKey {
    pub fn enter_on(platform: Platform, held: Modifiers) -> Self {
        let only_alt = held.alt && !held.shift && !held.control && !held.platform;
        let new_tab = only_alt && !platform.is_mac();
        PanelKey::Enter {
            meta: held.platform || new_tab,
            alt: held.alt && !new_tab,
            shift: held.shift,
            ctrl: held.control,
        }
    }
}

pub fn own_ctrl_enter_command(
    kind: SubmitKind,
    state: &BrowserState,
    platform: Platform,
) -> Option<String> {
    if kind != SubmitKind::Alternate || platform.is_mac() {
        return None;
    }
    let ctrl = ShortcutModifiers {
        command: true,
        ..ShortcutModifiers::NONE
    };
    let ctrl_enter = Shortcut::new(Key::Enter, ctrl);
    let map = state.shortcut_map(platform);
    let mut holders = map.holders(&ctrl_enter).iter();
    holders
        .find(|id| !map.defaults(id).contains(&ctrl_enter))
        .cloned()
}

impl CommandPanel {
    pub fn submit_in_place(
        &mut self,
        kind: SubmitKind,
        engine: &SearchEngine,
        cx: &mut gpui::App,
    ) -> Outcome {
        let ctrl = kind == SubmitKind::Alternate && !crate::platform::current(cx).is_mac();
        self.enter(false, false, false, ctrl, engine, cx)
    }
}
