use std::sync::Arc;

use ardia_state::windows::CommandBarPlacementState;
use ardia_state::{BrowserState, TabId, Topics};
use gpui::{App, AppContext as _, Context, Entity, Window};

use super::BrowserWindowView;
use crate::report::sheet::ReportSheetView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StoreDraw {
    Full,
    Quiet,
    CommandOverlay,
    AlreadyDrawn,
}

impl StoreDraw {
    pub(super) fn quiet(quiet: bool) -> Self {
        if quiet { Self::Quiet } else { Self::Full }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StoreDiff {
    Library,
    TabDetails,
    ActiveTab,
    Other,
}

impl StoreDiff {
    pub(super) fn of(library_only: bool, tab_details_only: bool, active_tab_only: bool) -> Self {
        match (library_only, tab_details_only, active_tab_only) {
            (true, _, _) => Self::Library,
            (_, true, _) => Self::TabDetails,
            (_, _, true) => Self::ActiveTab,
            _ => Self::Other,
        }
    }
}

impl BrowserWindowView {
    pub(super) fn command_draw(
        &mut self,
        keep_sidebar: bool,
        revision: u64,
        next: &Arc<BrowserState>,
        cx: &mut Context<Self>,
    ) -> StoreDraw {
        use crate::omnibox::frame::Variant;
        let id = self.window_id.as_str();
        let leaves_sidebar = match self.panel.variant {
            Variant::Floating => true,
            Variant::Panel => {
                self.state.effective_layout(id) == ardia_state::model::EffectiveLayout::Sidebar
            }
            Variant::Hero | Variant::Dropdown => false,
        };
        let request = self.last_bar.as_ref();
        if !keep_sidebar
            || !leaves_sidebar
            || revision != self.applied_revision + 1
            || next.window(id).is_none_or(|w| {
                !w.chrome.command_bar.open || Some(&w.chrome.command_bar) != request
            })
        {
            cx.notify();
            return StoreDraw::Full;
        }
        if self.panel.variant != Variant::Floating
            || request.is_none_or(|bar| {
                bar.new_tab.is_some() || bar.placement != CommandBarPlacementState::Centred
            })
            || self.ui.rename.is_some()
            || self.menu_or_prompt_holds_keys()
            || self.overlay_state.occludes_page
            || self.report_sheet.is_some()
            || self.switch_hold.is_some()
            || self.state.shown_peek(id).is_some()
            || self.state.active_tab(id).is_none()
            || !self.only_command_changed(next)
        {
            return StoreDraw::Quiet;
        }
        self.card_pane.keep_for_command(&self.state, next);
        self.strip_pane.keep_for_command(&self.state, next);
        StoreDraw::CommandOverlay
    }

    fn only_command_changed(&self, next: &BrowserState) -> bool {
        let before = &self.state;
        let id = self.window_id.as_str();
        let (Some(old), Some(new)) = (before.window(id), next.window(id)) else {
            return false;
        };
        if old.chrome.command_bar.open
            || before.windows.len() != next.windows.len()
            || !before.windows.iter().all(|(key, window)| {
                key == &self.window_id
                    || next
                        .windows
                        .get(key)
                        .is_some_and(|other| Arc::ptr_eq(window, other))
            })
        {
            return false;
        }
        let mut window = (**new).clone();
        window.chrome.command_bar = old.chrome.command_bar.clone();
        let mut probe = next.clone();
        probe.windows = Arc::clone(&before.windows);
        window == **old
            && before.same_apart_from_library(&probe)
            && Arc::ptr_eq(&before.history, &next.history)
            && Arc::ptr_eq(&before.downloads, &next.downloads)
            && Arc::ptr_eq(&before.typed_redirects, &next.typed_redirects)
            && Arc::ptr_eq(&before.air_traffic, &next.air_traffic)
    }

    pub(super) fn first_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = Arc::clone(&self.state);
        let revision = self.applied_revision;
        self.apply_store(
            state,
            revision,
            Topics::ALL,
            StoreDraw::AlreadyDrawn,
            window,
            cx,
        );
        let view = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, cx| {
                    view.panel
                        .warm_active_index(&view.state, &view.window_id, cx);
                });
            });
        });
    }

    pub(super) fn redraw_after_store(
        &mut self,
        draw: StoreDraw,
        diff: StoreDiff,
        redraw_card: bool,
        cx: &mut Context<Self>,
    ) {
        match (draw, diff) {
            (StoreDraw::AlreadyDrawn, _) => {}
            (StoreDraw::CommandOverlay, _) => self.root_draw.update(cx, |_, cx| cx.notify()),
            (StoreDraw::Quiet, _) => {
                if redraw_card {
                    self.card_pane.invalidate(cx);
                }
            }
            (StoreDraw::Full, StoreDiff::Library) => {
                ardia_telemetry::counts::count("window_library_updates_kept_parts");
                self.sidebar_state = None;
                self.sidebar_pane.redraw_keeping_parts(cx);
                self.strip_pane.redraw_keeping_parts(cx);
                self.card_pane.redraw_keeping_parts(cx);
            }
            (StoreDraw::Full, StoreDiff::TabDetails) => {
                ardia_telemetry::counts::count("window_tab_updates_kept_rows");
                self.sidebar_state = None;
                self.sidebar_pane.redraw_keeping_parts(cx);
                self.strip_pane.redraw_keeping_parts(cx);
                if redraw_card {
                    self.card_pane.invalidate(cx);
                }
            }
            (StoreDraw::Full, StoreDiff::ActiveTab) => {
                ardia_telemetry::counts::count("window_tab_switches_kept_rows");
                self.sidebar_state = None;
                self.card_pane.invalidate(cx);
                cx.notify();
            }
            (StoreDraw::Full, StoreDiff::Other) => {
                self.sidebar_state = None;
                cx.notify();
            }
        }
    }

    pub(super) fn reveal_page_at_once(&self, tab: &TabId, window: &Window, cx: &App) {
        let Some(view) = self.natives.view_of(tab, self.gpui_window, cx) else {
            return;
        };
        if window.reveal_native_view_immediately(&view) {
            ardia_telemetry::counts::count("tab_switch_pages_revealed_at_once");
        }
    }

    pub(super) fn redraw_switch_turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.redraw_this_turn();
        cx.notify();
    }

    pub(super) fn restyle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host
            .note_system_dark(crate::look::system_dark(window.appearance()));
        let restyled = self
            .look
            .refresh(&self.state, self.window_id.as_str(), window.appearance());
        let kept_key_look = self.keeps_key_appearance;
        self.sync_key_appearance(window, cx);
        self.backdrop.retarget(self.backdrop_spec(window, cx));
        let decorations = window.window_decorations();
        let redecorated =
            std::mem::replace(&mut self.styled_decorations, decorations) != decorations;
        if !restyled && !redecorated && kept_key_look == self.keeps_key_appearance {
            ardia_telemetry::counts::count("window_restyles_skipped_unchanged");
            return;
        }
        self.sync_input_styles(cx);
        cx.notify();
    }

    pub(super) fn restyle_on_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos")
            && window.is_window_active()
            && self
                .host
                .pending_update()
                .is_some_and(|update| update.downloaded)
        {
            self.host
                .update_command(crate::host::UpdateCommand::PrepareInstall);
        }
        self.restyle(window, cx);
        cx.notify();
    }

    pub(super) fn report_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ReportSheetView>> {
        if self.report_sheet.is_none()
            && self
                .host
                .report()
                .is_some_and(|report| report.window.as_ref() == Some(&self.window_id))
        {
            let host = Arc::clone(&self.host);
            let window_id = self.window_id.clone();
            self.report_sheet =
                Some(cx.new(|cx| ReportSheetView::new(host, window_id, window, cx)));
        }
        self.report_sheet.clone()
    }
}
