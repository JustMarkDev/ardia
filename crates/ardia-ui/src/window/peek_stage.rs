use std::rc::Rc;

use ardia_state::windows::PeekCard;
use ardia_state::{Action, Topics};
use gpui::{Context, PinchEvent, Window};

use crate::content::peek_motion::{DriveInput, PeekOutcome, PeekPhase, stage_input};
use crate::content::peek_overlay::{PeekShown, peek_click_point};
use crate::content::toolbar::PaneBadges;
use crate::sidebar::motion_clock;
use crate::window::browser_window::BrowserWindowView;
use crate::window::layout::{ChromeLayout, Rect};

impl BrowserWindowView {
    pub(crate) fn peek_start(
        &self,
        layout: &ChromeLayout,
        page: Rect,
        peek: &PeekCard,
        window_scale: f32,
    ) -> Option<[f32; 2]> {
        let source = peek
            .source_tab_id
            .as_ref()
            .filter(|_| self.state.fullscreen_tab(self.window_id.as_str()).is_none())
            .and_then(|tab| self.state.tab(tab.as_str()));
        let clicked_in = source.map_or(page, |tab| {
            let pane = self.active_pane(page, &tab.id);
            let local = Rect::new(pane.x - page.x, pane.y - page.y, pane.w, pane.h);
            let bar = PaneBadges::new(tab, false).bar_height(&self.state, layout, local);
            Rect::new(pane.x, pane.y + bar, pane.w, (pane.h - bar).max(0.0))
        });
        peek_click_point(peek, clicked_in, window_scale * crate::scale::current())
    }

    pub(crate) fn drive_peek(
        &mut self,
        layout: &ChromeLayout,
        page: Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = std::sync::Arc::clone(&self.state);
        let shown = state.shown_peek(self.window_id.as_str());
        let hidden = state
            .window(self.window_id.as_str())
            .and_then(|w| w.chrome.peek.as_ref())
            .filter(|_| shown.is_none())
            .map(|peek| &peek.tab_id);
        let peek_tab = shown.and_then(|peek| state.tab(peek.tab_id.as_str()));
        let attached = peek_tab.is_some_and(|tab| {
            self.host
                .tab_native_views(tab.id.clone())
                .and_then(|views| views.page_view)
                .is_some()
        });
        let ready =
            attached && peek_tab.is_some_and(|tab| !tab.title.is_empty() || !tab.live.loading);
        let surface = crate::content::peek_warp::PageSurface {
            native: attached,
            internal: crate::content::peek_warp::draws_internal_page(
                &state,
                peek_tab,
                shown.and_then(|peek| peek.source_tab_id.as_ref()),
            ),
            retiring: peek_tab.is_some_and(|tab| self.host.retiring_page(tab.id.clone()).is_some()),
        };
        let can_warp = surface.warps(window.supports_native_view_warp());
        let scale = window.scale_factor();
        let stage = shown.map(|peek| {
            stage_input(
                layout.card,
                page,
                layout.frame.inset,
                layout.frame.radius,
                state.settings.peek_buttons,
                self.peek_start(layout, page, peek, window.scale_factor()),
            )
        });
        let key = peek_tab
            .filter(|_| can_warp)
            .zip(stage)
            .map(|(tab, stage)| {
                crate::content::peek_card::shot_key(
                    tab,
                    crate::content::peek_card::snapshot_crop(
                        layout.card,
                        crate::content::peek_motion::stage_geometry(stage).card,
                    ),
                    crate::content::peek_card::appearance_key(
                        &self.look.treatment,
                        self.look.p.dark,
                    ),
                    state.settings.peek_buttons,
                    scale,
                )
            });
        let now = motion_clock::now();
        let steady_for = match (key, self.peek_motion.shot_seen) {
            (Some(key), Some((seen, since))) if seen == key => {
                now.saturating_duration_since(since).as_secs_f64()
            }
            (key, _) => {
                self.peek_motion.shot_seen = key.map(|key| (key, now));
                0.0
            }
        };
        let need = {
            let shot = self.peek_motion.shot.borrow();
            crate::content::peek_card::ShotNeed {
                key,
                shot: shot.key,
                has_image: peek_tab.is_some_and(|tab| shot.rides_for(tab)),
                warping: self.peek_motion.motion().warping(),
                opening: self.peek_motion.motion().phase() == PeekPhase::Waiting,
                steady_for,
            }
        };
        self.peek_motion.shot_wanted = need.wanted();
        if need.settling() {
            window.request_animation_frame();
        }
        let outcome = self.peek_motion.drive(
            DriveInput {
                peek: shown.map(|peek| &peek.tab_id),
                hidden_peek: hidden,
                ready: ready && need.ready(),
                reduce: cx.reduce_motion(),
                warp: crate::content::peek_motion::WarpReach::of(can_warp, need.rides()),
                stage,
            },
            now,
        );
        if let Some(outcome) = outcome {
            cx.defer_in(window, move |view, window, cx| {
                view.finish_peek(outcome, window, cx)
            });
        }
        if shown.is_some() && self.peek_motion.motion().animating() {
            window.request_animation_frame();
        }
    }

    pub(crate) fn place_page_view(
        &self,
        view: &gpui::NativeView,
        tab: &ardia_state::tabs::Tab,
        layout: &ChromeLayout,
        window: &Window,
    ) {
        view.set_scales_by_layer(tab.live.peek);
        let warp = (tab.live.peek && !tab.live.fullscreen)
            .then(|| self.peek_motion.frame())
            .flatten()
            .and_then(|frame| {
                let shot = self.peek_motion.shot.borrow();
                crate::content::peek_warp::peek_warp(
                    &frame,
                    layout.card,
                    self.peek_motion
                        .motion()
                        .geometry()
                        .map_or(0.0, |geometry| geometry.tab.y),
                    self.look.p.dark,
                    self.peek_motion
                        .motion()
                        .warp
                        .chrome_rides
                        .then_some(&*shot)
                        .filter(|shot| shot.rides_for(tab)),
                )
            });
        view.set_warp(warp, window);
    }

    pub(crate) fn peek_shown(&self, cx: &mut Context<Self>) -> Option<PeekShown> {
        let geometry = *self.peek_motion.motion().geometry()?;
        let frame = self.peek_motion.frame()?;
        let listener = cx.listener(Self::on_peek_pinch);
        let shot = self
            .peek_motion
            .shot_wanted
            .map(|key| (self.peek_motion.shot.clone(), key));
        Some(PeekShown {
            geometry,
            frame,
            on_pinch: Some(Rc::new(listener)),
            shot,
        })
    }

    fn on_peek_pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(area) = self.layout.map(|layout| layout.card) else {
            return;
        };
        let at = [
            crate::scale::points(event.position.x) - area.x,
            crate::scale::points(event.position.y) - area.y,
        ];
        let claimed = self.peek_motion.claims_pinch();
        self.peek_motion
            .pinch(event.phase, event.delta, at, motion_clock::now());
        if claimed || self.peek_motion.claims_pinch() {
            cx.stop_propagation();
        }
        cx.notify();
    }

    pub(crate) fn peek_motion_takes(&mut self, action: &Action, cx: &mut Context<Self>) -> bool {
        let (closing, target) = match action {
            Action::ClosePeek { window } => (true, window),
            Action::PromotePeek { window } => (false, window),
            _ => return false,
        };
        if *target != self.window_id {
            return false;
        }
        let Some(peek) = self.state.shown_peek(self.window_id.as_str()) else {
            return false;
        };
        if !self.peek_motion.owns(&peek.tab_id) {
            return false;
        }
        let now = motion_clock::now();
        let started = if closing {
            self.peek_motion.close(now)
        } else {
            self.peek_motion.promote(now)
        };
        let busy = matches!(
            self.peek_motion.motion().phase(),
            PeekPhase::Closing | PeekPhase::Promoting | PeekPhase::Finished
        );
        if started && self.peek_motion.take_outcome().is_some() {
            return false;
        }
        if started || busy {
            cx.notify();
            return true;
        }
        false
    }

    fn finish_peek(&mut self, outcome: PeekOutcome, window: &mut Window, cx: &mut Context<Self>) {
        let still_shown = self
            .state
            .shown_peek(self.window_id.as_str())
            .is_some_and(|peek| self.peek_motion.tab() == Some(&peek.tab_id));
        if !still_shown {
            return;
        }
        let action = match outcome {
            PeekOutcome::Closed => Action::ClosePeek {
                window: self.window_id.clone(),
            },
            PeekOutcome::Promoted => Action::PromotePeek {
                window: self.window_id.clone(),
            },
        };
        self.host.dispatch(action);
        self.on_store(Topics::ALL, window, cx);
    }
}
