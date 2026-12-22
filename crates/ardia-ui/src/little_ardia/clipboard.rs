use std::time::Duration;

use ardia_state::{Action, TabId};
use gpui::Context;

use super::LittleArdiaWindowView;

const COPIED_TIMEOUT: Duration = Duration::from_millis(1400);

impl LittleArdiaWindowView {
    pub(super) fn copy_tab_url(&mut self, tab: &TabId, markdown: bool, cx: &mut Context<Self>) {
        if let Some(page) = self
            .state
            .active_tab(self.window_id.as_str())
            .filter(|page| &page.id == tab)
        {
            if markdown {
                if let Some(text) = crate::popovers::menu_items::link_text(&[page], true) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
            } else {
                self.copy_url(cx);
            }
        }
    }

    pub(super) fn copy_url(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.state.active_tab(self.window_id.as_str()).cloned() else {
            return;
        };
        let Some(text) = crate::popovers::menu_items::link_text(&[tab.as_ref()], false) else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        ardia_telemetry::counts::count("url_copies");
        ardia_telemetry::counts::count("little_ardia_url_copies");
        if ardia_state::omnibox::url::clean_url(&tab.url) != tab.url {
            ardia_telemetry::counts::count("url_copies_cleaned");
        }
        let message = crate::popovers::menu_items::copied_link_message(&tab.url);
        if !self
            .host
            .toast_copied_url(tab.id.clone(), message.to_owned())
        {
            self.host.dispatch(Action::PushToast {
                window: self.window_id.clone(),
                toast: crate::popovers::toast::copied(
                    message,
                    crate::sidebar::motion_clock::now_ms(),
                ),
            });
        }
    }

    pub(super) fn copy_link(&mut self, cx: &mut Context<Self>) {
        let has_url = self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|t| !t.url.is_empty());
        if !has_url {
            return;
        }
        self.copy_url(cx);
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_TIMEOUT).await;
            let _ = this.update(cx, |view, cx| {
                view.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}
