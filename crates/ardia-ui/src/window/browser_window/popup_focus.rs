use std::sync::Arc;

use ardia_engine::NativeViewHandle;
use ardia_state::{TabId, WindowId};
use gpui::{App, Context, FocusHandle, Focusable as _, Window};

use super::BrowserWindowView;
use crate::host::{ExtensionCommand, UiHost};
use crate::host_data::ExtensionPopupView;

#[derive(Default)]
pub(super) struct PopupKeys {
    opened: Option<(NativeViewHandle, bool)>,
    keyed: Option<(NativeViewHandle, FocusHandle)>,
    pub(super) panel: super::side_panel_focus::PanelKeys,
}

impl BrowserWindowView {
    pub(super) fn hand_keys_to_extension_popup(
        &mut self,
        popup: Option<&ExtensionPopupView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slot = TabId::new(crate::popovers::extensions::POPUP_SLOT);
        if let Some(view) = popup.and_then(|popup| popup.view)
            && self
                .popup_keys
                .opened
                .as_ref()
                .is_none_or(|(opened, _)| *opened != view)
        {
            self.popup_keys.opened = Some((view, false));
        }
        let shown = popup
            .filter(|popup| popup.sized)
            .and_then(|popup| popup.view)
            .filter(|view| self.popup_natives.shows_page(&slot, Some(*view)));
        if let Some(view) = shown {
            let keyed = self
                .popup_keys
                .keyed
                .as_ref()
                .is_some_and(|(keyed, _)| *keyed == view);
            if !keyed && let Some(keys) = self.popup_natives.focus_handle(&slot, cx) {
                let replaced = self
                    .popup_keys
                    .keyed
                    .replace((view, keys.clone()))
                    .map(|(_, replaced)| replaced);
                if !window.is_window_active() {
                    ardia_telemetry::counts::count("extension_popup_focus_left_inactive");
                } else if self.chrome_free_for_popup(view, replaced.as_ref(), window, cx) {
                    window.focus(&keys, cx);
                    ardia_telemetry::counts::count("extension_popups_focused");
                    self.focus_engine_extension_view(view, keys, window, cx, popup_still_shows);
                } else {
                    ardia_telemetry::counts::count("extension_popup_focus_left_with_chrome");
                }
            }
            return;
        }
        if popup.is_none() {
            self.popup_keys.opened = None;
            if let Some((_, keys)) = self.popup_keys.keyed.take()
                && self.keys_left_with_closed_popup(&keys, window, cx)
            {
                self.refocus_page(window, cx);
            }
        }
    }

    pub(crate) fn note_chrome_edit_for_popup(&mut self) {
        if let Some((_, edited)) = self.popup_keys.opened.as_mut() {
            *edited = true;
        }
        self.popup_keys.panel.note_chrome_edit();
    }

    fn chrome_free_for_popup(
        &self,
        view: NativeViewHandle,
        replaced: Option<&FocusHandle>,
        window: &Window,
        cx: &App,
    ) -> bool {
        !self.hero_typed_since_popup_opened(view, window, cx)
            && !self.menu_or_prompt_holds_keys()
            && (replaced.is_some_and(|replaced| replaced.is_focused(window))
                || self.popup_keys.panel.holds_focus(window)
                || self.chrome_free_for_page(window, cx))
    }

    fn hero_typed_since_popup_opened(
        &self,
        view: NativeViewHandle,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.panel.is_hero()
            && self.panel.input.focus_handle(cx).is_focused(window)
            && self
                .popup_keys
                .opened
                .as_ref()
                .is_none_or(|(opened, edited)| *opened != view || *edited)
    }

    pub(super) fn keys_left_with_closed_popup(
        &self,
        popup: &FocusHandle,
        window: &Window,
        cx: &App,
    ) -> bool {
        !self.menu_or_prompt_holds_keys()
            && (popup.is_focused(window)
                || window
                    .focused(cx)
                    .is_none_or(|focused| focused == self.focus))
    }

    pub(super) fn focus_engine_extension_view(
        &self,
        view: NativeViewHandle,
        keys: FocusHandle,
        window: &mut Window,
        cx: &Context<Self>,
        still_shown: fn(&dyn UiHost, &WindowId, NativeViewHandle) -> bool,
    ) {
        let host = Arc::clone(&self.host);
        let owner = self.window_id.clone();
        let browser = cx.weak_entity();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let prompt_holds_keys = browser
                    .read_with(cx, |browser, _| browser.menu_or_prompt_holds_keys())
                    .unwrap_or(true);
                if !still_shown(host.as_ref(), &owner, view) {
                    ardia_telemetry::counts::count("extension_view_focus_dropped_for_replaced");
                } else if !window.is_window_active() {
                    ardia_telemetry::counts::count("extension_view_focus_dropped_inactive");
                } else if keys.is_focused(window) && !prompt_holds_keys {
                    host.extension_command(ExtensionCommand::FocusExtensionView(
                        owner,
                        view.token(),
                    ));
                } else {
                    ardia_telemetry::counts::count("extension_view_focus_dropped_for_chrome");
                }
            });
            window.refresh();
        });
        window.refresh();
    }
}

fn popup_still_shows(host: &dyn UiHost, owner: &WindowId, view: NativeViewHandle) -> bool {
    host.extension_popup(owner)
        .is_some_and(|popup| popup.sized && popup.view == Some(view))
}
