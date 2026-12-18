use super::{PENDING, WindowId};

pub(crate) fn opens_link_over_other_spaces(window: &WindowId, background: bool) -> bool {
    !background && PENDING.with(|p| p.borrow().link_opens.contains_key(window))
}

impl crate::coordinator::AppCoordinator {
    pub(crate) fn close_little_ardia_for_app_link(&self, window: &WindowId) {
        let little = self
            .store()
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::LittleArdia);
        let closing = self.engine_window(window).is_some_and(|engine_window| {
            self.bridge
                .lock()
                .closing_windows
                .contains_key(&engine_window)
        });
        if !little || closing {
            return;
        }
        log::info!("a page in Little Ardia opened another app, so its window closes");
        ardia_telemetry::counts::count("little_ardia_app_link_closes");
        ardia_ui::UiHost::request_window_close(self, window.clone());
    }
}
