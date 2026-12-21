use ardia_engine::{EngineTabId, NativeView, NativeViewHandle, TabCommand, ViewToken};
use ardia_state::WindowId;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn focus_extension_view(&self, window: &WindowId, view: ViewToken) -> Option<()> {
        let (popup, panel) = {
            let bridge = self.bridge.lock();
            (
                bridge
                    .popups
                    .get(window)
                    .filter(|entry| entry.sized)
                    .map(|entry| entry.engine_tab),
                bridge
                    .side_panels
                    .get(window)
                    .filter(|entry| !entry.hidden)
                    .and_then(|entry| entry.engine_tab),
            )
        };
        let shown = |tab: EngineTabId| {
            self.side()
                .and_then(|side| side.borrow().views.get(&tab).map(NativeView::handle))
        };
        let candidates = [popup, panel]
            .into_iter()
            .flatten()
            .map(|tab| (tab, shown(tab)));
        let Some(target) = focus_target(candidates, view) else {
            ardia_telemetry::counts::count("extension_view_focus_dropped_for_replaced");
            return None;
        };
        if let Err(problem) = self.engine()?.tab_command(target, TabCommand::Focus) {
            log::debug!("the extension view on {window} couldn't take focus: {problem}");
        }
        Some(())
    }
}

fn focus_target(
    candidates: impl IntoIterator<Item = (EngineTabId, Option<NativeViewHandle>)>,
    asked: ViewToken,
) -> Option<EngineTabId> {
    candidates
        .into_iter()
        .find(|(_, shown)| shown.map(NativeViewHandle::token) == Some(asked))
        .map(|(tab, _)| tab)
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;

    use super::*;

    fn tab(raw: u64) -> EngineTabId {
        EngineTabId::from_raw(raw).expect("a nonzero id")
    }

    #[test]
    fn a_deferred_focus_only_reaches_the_extension_view_it_was_meant_for() {
        let first = NativeViewHandle(0x5100 as *mut c_void);
        let replacement = NativeViewHandle(0x5200 as *mut c_void);
        let panel = NativeViewHandle(0x6100 as *mut c_void);
        let asked = first.token();

        assert_eq!(focus_target([(tab(7), Some(first))], asked), Some(tab(7)));
        assert_eq!(
            focus_target([(tab(7), Some(replacement))], asked),
            None,
            "a shown replacement ignores the focus asked for the popup it replaced"
        );
        assert_eq!(focus_target([(tab(7), None)], asked), None);
        assert_eq!(
            focus_target([], asked),
            None,
            "a popup still measuring itself or a hidden side panel is never a candidate"
        );
        assert_eq!(
            focus_target(
                [(tab(7), Some(first)), (tab(9), Some(panel))],
                panel.token()
            ),
            Some(tab(9)),
            "the side panel's web contents take the focus asked for the side panel"
        );
        assert_eq!(
            focus_target([(tab(7), Some(first)), (tab(9), Some(panel))], asked),
            Some(tab(7)),
            "a popup over a side panel takes the focus asked for the popup"
        );
    }
}
