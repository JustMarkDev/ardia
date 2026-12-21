use ardia_engine::{NativeView, NativeViewHandle, TabCommand, ViewToken};
use ardia_state::WindowId;

use super::PopupEntry;
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn focus_popup(&self, window: &WindowId, view: ViewToken) -> Option<()> {
        let entry = self.bridge.lock().popups.get(window).cloned()?;
        let shown = self.side().and_then(|side| {
            side.borrow()
                .views
                .get(&entry.engine_tab)
                .map(NativeView::handle)
        });
        if !popup_takes_focus(&entry, shown, view) {
            ardia_telemetry::counts::count("extension_popup_focus_dropped_for_replaced");
            return None;
        }
        if let Err(problem) = self
            .engine()?
            .tab_command(entry.engine_tab, TabCommand::Focus)
        {
            log::debug!("the extension popup on {window} couldn't take focus: {problem}");
        }
        Some(())
    }
}

fn popup_takes_focus(
    entry: &PopupEntry,
    shown: Option<NativeViewHandle>,
    asked: ViewToken,
) -> bool {
    entry.sized && shown.map(NativeViewHandle::token) == Some(asked)
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;

    use ardia_engine::EngineTabId;
    use ardia_state::TabId;

    use super::*;
    use crate::extensions::POPUP_SIZE;

    fn entry(sized: bool) -> PopupEntry {
        PopupEntry {
            extension_id: "icloud-passwords".into(),
            name: "iCloud Passwords".into(),
            engine_tab: EngineTabId::from_raw(7).expect("a nonzero id"),
            opened_on: TabId::new("tab"),
            size: POPUP_SIZE,
            content_scale: None,
            sized,
        }
    }

    #[test]
    fn a_deferred_popup_focus_only_reaches_the_popup_it_was_meant_for() {
        let first = NativeViewHandle(0x5100 as *mut c_void);
        let replacement = NativeViewHandle(0x5200 as *mut c_void);

        let asked = first.token();

        assert!(popup_takes_focus(&entry(true), Some(first), asked));
        assert!(
            !popup_takes_focus(&entry(false), Some(replacement), asked),
            "a replacement still measuring itself keeps its hands off the keyboard"
        );
        assert!(
            !popup_takes_focus(&entry(false), Some(first), asked),
            "an invisible popup never takes focus"
        );
        assert!(
            !popup_takes_focus(&entry(true), Some(replacement), asked),
            "a shown replacement ignores the focus asked for the popup it replaced"
        );
        assert!(!popup_takes_focus(&entry(true), None, asked));
    }
}
