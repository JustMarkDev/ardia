use std::sync::Arc;

use ardia_state::TabId;
use gpui::{Context, Window};

use super::{BrowserWindowView, FocusRestore};

impl BrowserWindowView {
    pub(super) fn focus_engine_page(
        &self,
        tab: TabId,
        restore: FocusRestore,
        window: &mut Window,
        cx: &Context<Self>,
    ) {
        let host = Arc::clone(&self.host);
        let page_focus = self.natives.focus_handle(&tab, cx);
        let viewless = self
            .host
            .page_views_never_attach()
            .then(|| cx.weak_entity());
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let chrome_took_keys = match &viewless {
                    Some(view) => !view
                        .read_with(cx, |view, cx| {
                            view.page_keeps_keys_after_commit(&tab, window, cx)
                        })
                        .unwrap_or(false),
                    None => page_focus
                        .as_ref()
                        .is_some_and(|handle| !handle.is_focused(window)),
                };
                if chrome_took_keys {
                    ardia_telemetry::counts::count("page_focus_requests_dropped_for_chrome");
                    return;
                }
                let took = host.focus_page(tab);
                if let (FocusRestore::WebKit(consent), Some(took)) = (restore, took) {
                    let outcome = if took {
                        "webkit_focus_restores"
                    } else {
                        "webkit_focus_restores_refused"
                    };
                    ardia_telemetry::counts::add_for(consent.as_ref(), outcome, 1);
                }
            });
            window.request_redraw();
        });
        window.request_redraw();
    }
}
