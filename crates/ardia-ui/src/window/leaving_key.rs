use ardia_state::windows::Popover;
use ardia_state::{Action, Topics};
use gpui::{Context, Window};

use crate::window::browser_window::BrowserWindowView;

pub fn closes_on_leaving_key(popover: &Popover) -> bool {
    match popover {
        Popover::SiteControls | Popover::Zoom | Popover::Downloads | Popover::BlockedPopups => true,
        Popover::Custom(name) => name == crate::site::render::HIDDEN_ELEMENTS_POPOVER,
        _ => false,
    }
}

impl BrowserWindowView {
    pub(crate) fn window_left_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.removed || window.is_window_active() || self.native_popovers.is_open() {
            return;
        }
        let shown = self
            .state
            .window(self.window_id.as_str())
            .and_then(|w| w.chrome.popover.clone())
            .filter(closes_on_leaving_key);
        let popover = shown.is_some_and(|shown| self.close_popover_still_shown(&shown));
        let menus = self.close_menus_left_open(cx);
        if !popover && !menus {
            return;
        }
        ardia_telemetry::counts::count("popover_closes_on_deactivate");
        if popover {
            self.on_store(Topics::ALL, window, cx);
        }
        cx.notify();
    }

    fn close_popover_still_shown(&self, shown: &Popover) -> bool {
        let id = self.window_id.clone();
        let action = Action::SetPopover {
            window: id.clone(),
            popover: None,
        };
        let outcome = self.host.store().dispatch_if(action, |state| {
            state
                .window(id.as_str())
                .and_then(|w| w.chrome.popover.as_ref())
                == Some(shown)
        });
        matches!(outcome, Ok(Some(outcome)) if !outcome.changes.is_empty())
    }

    fn close_menus_left_open(&mut self, cx: &mut Context<Self>) -> bool {
        let id = self.window_id.as_str();
        let picker = crate::sidebar::icon_picker::is_open(id);
        if picker {
            crate::sidebar::icon_picker::close(id);
        }
        let closed = [
            crate::bookmarks_bar::escape(&self.window_id, cx),
            crate::sidebar::folders::close_folder_panel_in(&self.window_id),
            self.overlays.close_history(),
            self.ui.menu.take().is_some(),
            picker,
        ];
        closed.contains(&true)
    }
}
