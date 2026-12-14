use std::collections::HashMap;

use ardia_state::TabId;
use gpui::{Context, NativeView, Window};

use crate::window::browser_window::BrowserWindowView;
use crate::window::viewports::Frame;

impl BrowserWindowView {
    pub(crate) fn release_detached_viewports(
        &mut self,
        me: gpui::WindowId,
        stock: &HashMap<TabId, (Option<NativeView>, Option<NativeView>)>,
        frame: &mut Frame,
        root_replaced: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let released_focus = if root_replaced {
            let before = self.natives.len();
            let mounted = &frame.mounted;
            let held_focus = self.natives.retain_handing_focus_to(
                me,
                |tab| stock.contains_key(tab) || mounted.iter().any(|(kept, _)| kept == tab),
                &self.focus,
                window,
                cx,
            );
            let detached = before - self.natives.len();
            if detached > 0 {
                ardia_telemetry::counts::add("tab_viewports_detached", detached as u64);
            }
            held_focus
        } else {
            let gone: Vec<TabId> = std::mem::take(&mut frame.unmounted)
                .into_iter()
                .filter(|tab| !stock.contains_key(tab))
                .collect();
            if gone.is_empty() {
                false
            } else {
                ardia_telemetry::counts::add("tab_viewports_detached", gone.len() as u64);
                self.natives.retain_handing_focus_to(
                    me,
                    |tab| !gone.contains(tab),
                    &self.focus,
                    window,
                    cx,
                )
            }
        };
        if released_focus {
            ardia_telemetry::counts::count("page_focus_released_by_detached_viewport");
        }
        released_focus
    }
}
