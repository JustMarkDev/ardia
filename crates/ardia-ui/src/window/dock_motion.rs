use std::time::{Duration, Instant};

use ardia_state::model::EffectiveLayout;
use ardia_theme::motion::Spring;

use crate::content::auto_hide::{PageGlide, ToolbarHeight};
use crate::sidebar::tab_strip::{PeekReveal, PeekSurface, cover_page, hold_peek, peek_reveal};
use crate::window::browser_window::BrowserWindowView;
use crate::window::layout::ChromeLayout;
use crate::window::motion::{DockMove, PEEK_MOVE};

#[derive(Clone, Debug)]
pub(super) struct DockSlide {
    duration: Duration,
    resize_ack: Option<Duration>,
    held_counted: bool,
}

impl BrowserWindowView {
    pub(super) fn refresh_dock_resize_ack(&mut self, now: Instant) {
        if self.dock.running(now) {
            let ack = self.single_page_resize_ack();
            if let Some(slide) = &mut self.dock_slide {
                slide.resize_ack = ack;
            }
        }
    }

    pub(crate) fn dock_holds_page(&mut self, now: Instant) -> bool {
        if !self.dock.running(now)
            || self.state.effective_layout(self.window_id.as_str()) == EffectiveLayout::TopStrip
        {
            return false;
        }
        let Some(slide) = self.dock_slide.as_mut() else {
            return false;
        };
        if slide.resize_ack.is_none_or(|ack| ack <= slide.duration) {
            return false;
        }
        if !slide.held_counted {
            slide.held_counted = true;
            ardia_telemetry::counts::count("sidebar_slides_held_page_width");
        }
        true
    }

    fn single_page_resize_ack(&self) -> Option<Duration> {
        let tabs = self.visible_tabs();
        let [tab] = tabs.as_slice() else {
            return None;
        };
        self.host.resize_ack_latency(&tab.id)
    }

    pub(super) fn move_dock(
        &mut self,
        movement: DockMove,
        target: f32,
        peek_out: f32,
        now: Instant,
    ) {
        let floating = self.float_morph.value(now) > 0.0;
        match movement {
            DockMove::Jump => {
                self.dock.snap(target);
                self.float_morph.snap(0.0);
                self.float_peek.snap(0.0);
            }
            DockMove::Slide => {
                self.dock.go_spring(target, Spring::STRIP_DOCK, now);
            }
            DockMove::HoverToDock if !floating => {
                self.float_peek.snap(peek_out);
                self.float_morph.snap(1.0);
                self.float_morph.go_spring(0.0, Spring::SIDEBAR_DOCK, now);
                self.dock.go_spring(target, Spring::SIDEBAR_DOCK, now);
            }
            DockMove::HoverToDock | DockMove::Spring if floating => {
                if target > 0.5 {
                    self.float_peek.snap(self.float_peek.value(now));
                    self.float_morph.go_spring(0.0, Spring::SIDEBAR_DOCK, now);
                } else {
                    let (duration, curve) = PEEK_MOVE;
                    self.float_peek.go(0.0, duration, curve, now);
                    self.float_morph.go_spring(1.0, Spring::SIDEBAR_DOCK, now);
                }
                self.dock.go_spring(target, Spring::SIDEBAR_DOCK, now);
            }
            DockMove::HoverToDock | DockMove::Spring => {
                self.dock.go_spring(target, Spring::SIDEBAR_DOCK, now);
            }
        }
        self.dock_slide = self.dock.ends_at().map(|end| {
            let resize_ack = self.single_page_resize_ack();
            if let Some(ack) = resize_ack {
                ardia_telemetry::perf::sample(
                    "sidebar_slide_page_resize_ack",
                    ack.as_secs_f64() * 1000.0,
                );
            }
            DockSlide {
                duration: end.saturating_duration_since(now),
                resize_ack,
                held_counted: false,
            }
        });
        if target > 0.5 {
            self.peek.snap(0.0);
        }
    }

    pub(super) fn settle_float_morph(&mut self, now: Instant) {
        let floating = self.float_morph.value(now) > 0.0 || self.float_peek.value(now) > 0.0;
        if floating && !self.float_morph.running(now) && !self.float_peek.running(now) {
            self.float_morph.snap(0.0);
            self.float_peek.snap(0.0);
        }
    }

    #[cfg(test)]
    pub(crate) fn snap_dock(&mut self, value: f32) {
        self.dock.snap(value);
        self.float_morph.snap(0.0);
        self.float_peek.snap(0.0);
    }

    pub(super) fn strip_peek_reveal(
        &self,
        shown: bool,
        layout: &ChromeLayout,
        window: &gpui::Window,
        cx: &gpui::App,
        now: Instant,
    ) -> PeekReveal {
        if shown {
            let held = self.peek_holders().downloads;
            hold_peek(&self.window_id, held, window.mouse_position(), layout, now);
        }
        peek_reveal(&self.window_id, shown, self.reduce_motion(cx), now)
    }

    pub(super) fn page_glide(
        &self,
        toolbar: Option<&ToolbarHeight>,
        layout: &ChromeLayout,
        now: Instant,
    ) -> PageGlide {
        PageGlide {
            overhang: toolbar
                .map_or(0.0, |height| height.page.overhang)
                .max(self.strip_slide_overhang(layout, now)),
        }
    }

    pub(super) fn cover_page(
        &self,
        card_view: gpui::AnyElement,
        chrome: &crate::window::chrome::Chrome,
        page: crate::window::layout::Rect,
        cover: f32,
        window: &gpui::Window,
        cx: &gpui::App,
    ) -> [Option<gpui::AnyElement>; 2] {
        let surface = PeekSurface {
            keep_active: self.holds_key_appearance(cx),
            painted: self.backdrop.panel_fallback(window),
        };
        cover_page(card_view, chrome, page, cover, surface)
    }

    fn strip_slide_overhang(&self, layout: &ChromeLayout, now: Instant) -> f32 {
        let web_page = self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|tab| !tab.url.is_empty());
        if layout.layout == EffectiveLayout::TopStrip && web_page && self.dock.running(now) {
            (layout.card.y - layout.frame.inset).max(0.0)
        } else {
            0.0
        }
    }

    pub(crate) fn dock_moving(&self, now: Instant) -> bool {
        self.dock.running(now) || self.float_morph.running(now) || self.float_peek.running(now)
    }
}
