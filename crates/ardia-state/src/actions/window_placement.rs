use super::Tx;
use crate::ids::WindowId;
use crate::model::Frame;
use crate::state::BrowserState;
use crate::windows::{BrowserWindow, LAST_WINDOW_PLACEMENT, WindowKind, WindowPlacement};
use serde::Deserialize;
use std::sync::Arc;

impl BrowserState {
    pub fn last_window_placement(&self) -> Option<WindowPlacement> {
        let saved = self.persisted.extra.get(LAST_WINDOW_PLACEMENT)?;
        WindowPlacement::deserialize(saved)
            .ok()
            .filter(|last| last.frame.is_valid())
    }
}

impl Tx<'_> {
    pub(super) fn is_last_main_window(&self, window: &WindowId) -> bool {
        self.s
            .windows
            .get(window)
            .is_some_and(|w| w.kind == WindowKind::Main)
            && self
                .s
                .windows
                .values()
                .all(|o| o.id == *window || o.kind != WindowKind::Main)
    }

    pub(super) fn remember_last_window_placement(&mut self, w: &BrowserWindow) {
        let Some(frame) = w.frame.filter(Frame::is_valid) else {
            return;
        };
        let placement = WindowPlacement {
            frame,
            maximized: w.maximized,
        };
        if let Ok(saved) = serde_json::to_value(placement) {
            Arc::make_mut(&mut self.s.persisted)
                .extra
                .insert(LAST_WINDOW_PLACEMENT.to_owned(), saved);
        }
    }
}
