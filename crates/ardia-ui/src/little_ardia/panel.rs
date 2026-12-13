use super::{Arc, Context, Entity, LittleArdiaWindowView, PanelMsg, TextInput, Window};
use crate::omnibox::IndexReady;

impl LittleArdiaWindowView {
    pub(super) fn on_index_ready(
        &mut self,
        _: &Entity<TextInput>,
        _: &IndexReady,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keyword = self.panel.waiting_for_keyword();
        let Some(keys) = self.panel.resume_index(&self.state, &self.window_id, cx) else {
            return;
        };
        if keyword {
            self.request_providers(window, cx);
        }
        for key in keys {
            self.handle_panel_msg(PanelMsg::Key(key), window, cx);
        }
        cx.notify();
    }

    pub(super) fn request_providers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = Arc::clone(&self.host);
        let profile =
            crate::omnibox::provider_queries::window_profile(&self.state, &self.window_id);
        crate::omnibox::provider_queries::query_providers(
            &host,
            profile,
            &mut self.panel,
            window,
            cx,
            |this: &mut Self, answer, window, cx| {
                let state = Arc::clone(&this.state);
                let chosen = this.panel.take_provider_rows(
                    answer,
                    &state,
                    &this.window_id,
                    ardia_state::store::now_ms(),
                    cx,
                );
                if let Some(outcome) = chosen {
                    this.run_panel_outcome(outcome, window, cx);
                }
                cx.notify();
            },
        );
    }
}
