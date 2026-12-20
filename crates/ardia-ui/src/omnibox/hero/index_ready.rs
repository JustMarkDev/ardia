use super::{BrowserWindowView, Context, PanelMsg, Window};
use crate::omnibox::{IndexReady, TextInput};

impl BrowserWindowView {
    pub(super) fn track_suggestions(&self) {
        if self.panel.is_hero()
            && let Some(tab) = &self.panel.hero_tab
            && !self.panel.result.items.is_empty()
        {
            ardia_telemetry::journeys::suggestions(tab.as_str(), ardia_telemetry::ids::now_ms());
        }
    }

    pub(super) fn note_typed_redirect_chosen(&self, url: &str) {
        let Some(profile) = self
            .state
            .window(self.window_id.as_str())
            .map(|w| w.profile_id.clone())
        else {
            return;
        };
        let engine = self.state.engine_profile(&profile);
        if !self.state.suggestion_redirects(&profile).is_empty()
            && self.state.typed_redirects.has(&engine, url)
        {
            ardia_telemetry::counts::count("command_bar_typed_redirects_chosen");
        }
    }

    pub(crate) fn on_index_ready(
        &mut self,
        _: &gpui::Entity<TextInput>,
        _: &IndexReady,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keyword = self.panel.waiting_for_keyword();
        let Some(keys) = self.panel.resume_index(&self.state, &self.window_id, cx) else {
            return;
        };
        self.track_suggestions();
        if keyword {
            self.request_remote(window, cx);
            self.request_providers(window, cx);
        }
        super::submit_watch::replaying(|| {
            for key in keys {
                self.panel_msg(PanelMsg::Key(key), window, cx);
            }
        });
        cx.notify();
    }
}
