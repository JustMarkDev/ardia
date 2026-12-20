use std::cell::RefCell;
use std::collections::HashMap;

use ardia_state::WindowId;
use ardia_state::shortcuts::Platform;
use gpui::{AnyElement, IntoElement, ParentElement, Styled, canvas, div, prelude::*};

use super::insets::{strip_keeps_light_slot, strip_lights_width};
use crate::scale::px;
use crate::sidebar::peek_backdrop::SidebarBackdrop;
use crate::window::backdrop_fallback::PanelFallback;
use crate::window::caption_buttons::WindowFrame;
use crate::window::chrome::Chrome;
use crate::window::layout::{ChromeLayout, Rect};
use crate::window::panes::TabStripSpec;
use crate::window::place_at::PlaceAt;

pub const PEEK_HEIGHT: f32 = crate::window::layout::STRIP_PEEK_HEIGHT;
pub const PEEK_HOVER_HEIGHT: f32 = 6.0;
pub const PEEK_IN: std::time::Duration = crate::window::motion::PEEK_IN;
pub const PEEK_OUT: std::time::Duration = crate::window::motion::PEEK_IN;
pub const PEEK_CLOSE_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Clone, Copy, Debug, Default)]
pub struct PeekState {
    pub out: bool,
    pub leave_at: Option<std::time::Instant>,
    pub moved_at: Option<std::time::Instant>,
    pub from: f32,
    pub leave_by_drag: bool,
    pub disarmed: bool,
    pub drawn: f32,
}

impl PeekState {
    pub fn show(&mut self, now: std::time::Instant) {
        self.leave_at = None;
        self.leave_by_drag = false;
        if !self.out {
            self.from = self.value(now);
            self.out = true;
            self.moved_at = Some(now);
        }
    }

    pub fn leave(&mut self, now: std::time::Instant) {
        self.leave_from(now, false);
    }

    pub fn leave_from(&mut self, now: std::time::Instant, dragging: bool) {
        if self.out && self.leave_at.is_none() {
            self.leave_at = Some(now);
            self.leave_by_drag = dragging;
        }
    }

    pub fn pointer_moved(&mut self, inside: bool, dragging: bool, now: std::time::Instant) -> bool {
        if !self.out {
            return false;
        }
        if !inside {
            let starts = self.leave_at.is_none();
            self.leave_from(now, dragging);
            return starts;
        }
        let keeps = self.leave_at.is_some() && (!dragging || self.leave_by_drag);
        if keeps {
            self.leave_at = None;
            self.leave_by_drag = false;
        }
        keeps
    }

    pub fn tick(&mut self, now: std::time::Instant) {
        if let Some(at) = self.leave_at
            && now.saturating_duration_since(at) >= PEEK_CLOSE_DEBOUNCE
        {
            self.from = self.value(now);
            self.out = false;
            self.leave_at = None;
            self.moved_at = Some(now);
        }
    }

    pub fn target(&self) -> f32 {
        if self.out { 1.0 } else { 0.0 }
    }

    pub fn value(&self, now: std::time::Instant) -> f32 {
        let to = self.target();
        let Some(at) = self.moved_at else {
            return to;
        };
        let (length, curve) = crate::window::motion::STRIP_PEEK_MOVE;
        let t = now.saturating_duration_since(at).as_secs_f32() / length.as_secs_f32();
        self.from + (to - self.from) * curve.apply(t)
    }

    pub fn running(&self, now: std::time::Instant) -> bool {
        self.leave_at.is_some() || self.sliding(now)
    }

    pub fn sliding(&self, now: std::time::Instant) -> bool {
        self.moved_at.is_some_and(|at| {
            now.saturating_duration_since(at) < crate::window::motion::PEEK_MOVE.0
        })
    }
}

thread_local! {
    static PEEKS: RefCell<HashMap<WindowId, PeekState>> = RefCell::new(HashMap::new());
}

pub(super) fn forget(window: &WindowId) {
    PEEKS.with(|p| p.borrow_mut().remove(window));
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeekEdge {
    pub left: f32,
    pub right: f32,
}

impl PeekEdge {
    pub fn on(platform: Platform, frame: WindowFrame, window_width: f32) -> PeekEdge {
        let left = if strip_keeps_light_slot(platform, frame, true) {
            strip_lights_width()
        } else {
            0.0
        };
        PeekEdge {
            left,
            right: window_width,
        }
    }

    pub fn of(layout: &ChromeLayout) -> PeekEdge {
        PeekEdge::on(
            crate::window::caption_buttons::platform(),
            layout.window_frame,
            layout.width,
        )
    }
}

pub fn over_peek_edge(x: f32, y: f32, edge: PeekEdge) -> bool {
    (edge.left..edge.right).contains(&x) && (0.0..PEEK_HOVER_HEIGHT).contains(&y)
}

fn over_peek(position: gpui::Point<gpui::Pixels>, rest: Rect, edge: PeekEdge) -> bool {
    let x = crate::scale::points(position.x);
    let y = crate::scale::points(position.y);
    over_peek_edge(x, y, edge) || over_peek_panel(x, y, rest, edge)
}

pub fn over_peek_panel(x: f32, y: f32, rest: Rect, edge: PeekEdge) -> bool {
    let on_panel = (rest.x..=rest.right()).contains(&x) && (rest.y..rest.bottom()).contains(&y);
    let bridging_from_the_edge =
        (edge.left.max(rest.x)..=rest.right()).contains(&x) && (0.0..rest.y).contains(&y);
    on_panel || bridging_from_the_edge
}

pub(super) fn disarm_peek_at_edge(window: WindowId, layout: &ChromeLayout) -> AnyElement {
    let edge = PeekEdge::of(layout);
    let watch =
        move |_: gpui::Bounds<gpui::Pixels>, _: (), w: &mut gpui::Window, _: &mut gpui::App| {
            let window = window.clone();
            w.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, _| {
                if phase == gpui::DispatchPhase::Capture {
                    let (x, y) = crate::scale::logical_point(event.position);
                    with_peek(&window, |p| p.disarmed = over_peek_edge(x, y, edge));
                }
            });
        };
    canvas(|_, _, _| {}, watch)
        .absolute()
        .size_0()
        .into_any_element()
}

pub fn reset_peek(window: &WindowId) {
    PEEKS.with(|p| {
        if let Some(peek) = p.borrow_mut().get_mut(window) {
            *peek = PeekState {
                disarmed: peek.disarmed,
                ..PeekState::default()
            };
        }
    });
}

pub(crate) fn with_peek<R>(window: &WindowId, f: impl FnOnce(&mut PeekState) -> R) -> R {
    PEEKS.with(|p| f(p.borrow_mut().entry(window.clone()).or_default()))
}

fn reveal_peek(window: &WindowId) -> (bool, bool) {
    with_peek(window, |p| {
        let was_out = p.out;
        let changed = !was_out || p.leave_at.is_some();
        if changed {
            p.show(crate::sidebar::motion_clock::now());
        }
        (changed, !was_out)
    })
}

pub fn peek_controls_first(frame: crate::window::caption_buttons::WindowFrame) -> [f32; 2] {
    let row = crate::window::caption_buttons::spot_metrics(frame);
    [
        PEEK_CONTROLS_LEFT + row.lead + row.button / 2.0,
        PEEK_HEIGHT / 2.0,
    ]
}

pub const PEEK_CONTROLS_LEFT: f32 = 8.0;

pub fn peek_controls_room(count: usize, frame: crate::window::caption_buttons::WindowFrame) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * crate::window::caption_buttons::spot_metrics(frame).pitch + 4.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeekReveal {
    pub slide: f32,
    pub running: bool,
    pub sliding: bool,
}

pub fn hold_peek(
    window: &WindowId,
    held: bool,
    pointer: gpui::Point<gpui::Pixels>,
    layout: &ChromeLayout,
    now: std::time::Instant,
) {
    let inside = over_peek(pointer, peek_reach(layout), PeekEdge::of(layout));
    with_peek(window, |p| {
        if !p.out {
            return;
        }
        if held {
            p.leave_at = None;
            p.leave_by_drag = false;
        } else if !inside {
            p.leave(now);
        }
    });
}

pub fn peek_reveal(
    window: &WindowId,
    shown: bool,
    reduce_motion: bool,
    now: std::time::Instant,
) -> PeekReveal {
    with_peek(window, |p| {
        let reveal = if !shown {
            PeekReveal::default()
        } else if reduce_motion {
            p.tick(now);
            PeekReveal {
                slide: p.target(),
                running: p.leave_at.is_some(),
                sliding: false,
            }
        } else {
            p.tick(now);
            PeekReveal {
                slide: p.value(now),
                running: p.running(now),
                sliding: p.sliding(now),
            }
        };
        p.drawn = reveal.slide;
        reveal
    })
}

pub fn peek_drop(window: &WindowId, layout: &ChromeLayout) -> f32 {
    let slide = with_peek(window, |p| p.drawn);
    (layout.strip_cover(slide) - layout.card.y).max(0.0)
}

pub fn uncovered_above(
    strip: AnyElement,
    layout: &ChromeLayout,
    TabStripSpec { rect, .. }: TabStripSpec,
    cover: f32,
) -> AnyElement {
    if cover >= rect.bottom() - 0.5 {
        return strip;
    }
    div()
        .debug_selector(|| "tab-strip-uncovered".into())
        .place_at(Rect::new(rect.x, rect.y, rect.w, (cover - rect.y).max(0.0)))
        .opacity(layout.strip_alpha(cover))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .left(px(-rect.x))
                .top(px(-rect.y))
                .size_full()
                .child(strip),
        )
        .into_any_element()
}

pub fn peeked_card(card: Rect, cover: f32) -> Rect {
    let drop = (cover - card.y).max(0.0);
    Rect {
        y: card.y + drop,
        h: (card.h - drop).max(0.0),
        ..card
    }
}

pub fn strip_band(layout: &ChromeLayout, cover: f32) -> Option<TabStripSpec> {
    let rect = layout.strip.or_else(|| {
        (cover > layout.card.y).then(|| crate::window::layout::strip_rect(layout.width))
    })?;
    let sink = layout.tuck_share(cover);
    Some(TabStripSpec { rect, sink })
}

pub struct PeekSurface {
    pub keep_active: bool,
    pub painted: Option<PanelFallback>,
}

pub fn cover_page(
    card_view: AnyElement,
    c: &Chrome,
    page: Rect,
    cover: f32,
    surface: PeekSurface,
) -> [Option<AnyElement>; 2] {
    let layout = c.layout;
    let card = layout.card;
    let drop = cover - card.y;
    if drop <= 0.0 {
        return [Some(card_view), None];
    }
    let band = Rect::new(card.x, cover, card.w, layout.toolbar + layout.frame.radius);
    let backdrop = SidebarBackdrop::new(
        "strip-peek-backdrop",
        c.look,
        [layout.width, layout.height],
        band,
        layout.frame.radius,
    )
    .keep_active(surface.keep_active)
    .painted(surface.painted);
    let over = div()
        .absolute()
        .left_0()
        .top_0()
        .right_0()
        .h(px((cover + layout.toolbar).max(0.0)))
        .overflow_hidden()
        .child(div().place_at(band).child(backdrop))
        .child(card_view)
        .child(
            div()
                .place_at(Rect::new(card.x, page.y, card.w, drop))
                .child(crate::content::web_slot::page_hole(0.0)),
        )
        .into_any_element();
    let under_page = Rect::new(0.0, page.y, layout.width, (layout.height - page.y).max(0.0));
    let under = div()
        .place_at(under_page)
        .overflow_hidden()
        .child(crate::content::split_view::card_fill(
            div()
                .id("strip-peek-card-under")
                .place_at(Rect {
                    y: card.y - page.y,
                    ..card
                })
                .rounded(px(layout.frame.radius)),
            c,
            card,
            c.p.card,
        ))
        .into_any_element();
    [Some(under), Some(over)]
}

fn peek_reach(layout: &ChromeLayout) -> Rect {
    Rect::new(
        0.0,
        0.0,
        layout.width,
        ardia_theme::layout::tab_strip::CARD_TOP + layout.toolbar,
    )
}

pub fn strip_peek(
    c: &Chrome,
    controls: Vec<AnyElement>,
    reveal: PeekReveal,
    cover: f32,
) -> AnyElement {
    let window_width = c.layout.width;
    let edge = PeekEdge::of(c.layout);
    let reach = peek_reach(c.layout);
    let enter_window = c.window.id.clone();
    let auto_hide_tabs = c.state.settings.auto_hide_tabs;
    let exit_window = c.window.id.clone();
    let pointer_window = c.window.id.clone();
    let release_window = c.window.id.clone();
    div()
        .absolute()
        .inset_0()
        .child(crate::sidebar::strip_motion::frame_driver(
            reveal.running && !reveal.sliding,
        ))
        .child(crate::sidebar::strip_motion::interactive_frame_driver(
            reveal.sliding,
        ))
        .child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, w, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let dragging = cx.has_active_drag();
                            with_peek(&exit_window, |p| {
                                p.leave_from(crate::sidebar::motion_clock::now(), dragging)
                            });
                            w.refresh();
                        }
                    });
                    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, w, cx| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let inside = over_peek(event.position, reach, edge);
                        let dragging = event.pressed_button.is_some() || cx.has_active_drag();
                        let (x, y) = crate::scale::logical_point(event.position);
                        let on_edge = over_peek_edge(x, y, edge);
                        let shown = reveal.slide > 0.0;
                        let changed = with_peek(&pointer_window, |p| {
                            p.disarmed &= on_edge;
                            p.pointer_moved(inside, dragging, crate::sidebar::motion_clock::now())
                        }) || (inside
                            && shown
                            && !dragging
                            && reveal_peek(&pointer_window).0);
                        if changed {
                            w.refresh();
                        }
                    });
                    window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, w, _| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let inside = over_peek(event.position, reach, edge);
                        let changed = with_peek(&release_window, |p| {
                            p.pointer_moved(inside, false, crate::sidebar::motion_clock::now())
                        });
                        if changed {
                            w.refresh();
                        }
                    });
                },
            )
            .absolute()
            .size_0(),
        )
        .child(
            div()
                .id("strip-peek-edge")
                .debug_selector(|| "strip-peek-edge".into())
                .absolute()
                .left(px(edge.left))
                .right_0()
                .top_0()
                .h(px(PEEK_HOVER_HEIGHT))
                .on_mouse_move(move |event, w, cx| {
                    let disarmed = with_peek(&enter_window, |p| p.disarmed);
                    if event.pressed_button.is_some() || cx.has_active_drag() || disarmed {
                        return;
                    }
                    let (changed, opened) = reveal_peek(&enter_window);
                    if opened {
                        crate::window::motion::begin_chrome_motion(w);
                        ardia_telemetry::counts::count("tab_strip_peeks");
                        if !auto_hide_tabs {
                            ardia_telemetry::counts::count("tab_peeks_with_auto_hide_off");
                        }
                    }
                    if changed {
                        w.refresh();
                    }
                }),
        )
        .when(reveal.slide > 0.0, |this| {
            this.child(
                div()
                    .id("strip-peek")
                    .debug_selector(|| "strip-peek".into())
                    .place_at(Rect::new(0.0, 0.0, window_width, cover))
                    .overflow_hidden()
                    .children(controls),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hover_band_starts_after_what_the_hidden_strip_draws_at_the_top_left() {
        use crate::sidebar::strip_layout::TRAFFIC_LIGHTS_WIDTH;
        use crate::window::caption_buttons::{draw_as, lay_out_as, set_style};
        use crate::window::layout::{LayoutInput, chrome_layout};
        use ardia_state::model::EffectiveLayout;
        use ardia_state::settings::WindowButtons;
        use gpui::{WindowButton as B, WindowButtonLayout};

        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                draw_as(None);
                set_style(WindowButtons::Native);
                lay_out_as(None);
            }
        }
        let _restore = Restore;
        let side = |buttons: &[B]| {
            let mut slots = [None; gpui::MAX_BUTTONS_PER_SIDE];
            for (slot, button) in slots.iter_mut().zip(buttons) {
                *slot = Some(*button);
            }
            slots
        };
        type Sides = (&'static [B], &'static [B]);
        let desktops: [Option<Sides>; 5] = [
            None,
            Some((&[], &[B::Minimize, B::Maximize, B::Close])),
            Some((&[B::Close, B::Minimize, B::Maximize], &[])),
            Some((&[B::Close], &[B::Minimize, B::Maximize])),
            Some((&[], &[B::Close])),
        ];
        let mut checked = 0;
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            draw_as(Some(platform));
            for style in [
                WindowButtons::Native,
                WindowButtons::TrafficLights,
                WindowButtons::Hidden,
            ] {
                set_style(style);
                for desktop in desktops {
                    lay_out_as(Some(desktop.map(|(left, right)| WindowButtonLayout {
                        left: side(left),
                        right: side(right),
                    })));
                    for full_screen in [false, true] {
                        let layout = chrome_layout(LayoutInput {
                            dock: 0.0,
                            full_screen,
                            ..LayoutInput::for_tests(EffectiveLayout::TopStrip)
                        });
                        let case =
                            format!("{platform:?} {style:?} {desktop:?} full screen {full_screen}");
                        assert!(layout.strip.is_none(), "{case}: the strip is hidden");
                        let edge = PeekEdge::of(&layout);
                        let reach = peek_reach(&layout);
                        assert_eq!(edge.right, layout.width, "{case}");
                        assert!(
                            over_peek_edge(edge.left, 0.0, edge),
                            "{case}: the band starts at {}",
                            edge.left
                        );
                        assert!(
                            over_peek_panel(edge.left, 1.0, reach, edge),
                            "{case}: the open peek holds from the band's first point"
                        );
                        if platform == Platform::Mac {
                            assert_eq!(edge.left, strip_lights_width(), "{case}");
                            assert!(edge.left >= TRAFFIC_LIGHTS_WIDTH, "{case}");
                            assert!(
                                !over_peek_edge(edge.left - 0.1, 1.0, edge),
                                "{case}: the native traffic lights stay out of the band"
                            );
                            checked += 1;
                            continue;
                        }
                        assert!(
                            layout.controls.is_none() && layout.lights.is_none(),
                            "{case}: the hidden strip draws no window buttons at the top left"
                        );
                        if let Some([corner_x, _]) = layout.caption_corner {
                            assert!(
                                corner_x > layout.width / 2.0,
                                "{case}: the caption corner sits at the top right"
                            );
                        }
                        assert_eq!(edge.left, 0.0, "{case}: nothing to avoid at the top left");
                        assert!(over_peek_edge(0.0, 1.0, edge), "{case}");
                        assert!(over_peek_panel(0.0, 1.0, reach, edge), "{case}");
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 3 * 3 * 5 * 2);
    }

    #[test]
    fn the_peek_slides_in_and_leaves_after_a_short_delay() {
        let now = std::time::Instant::now();
        let mut peek = PeekState::default();
        assert_eq!(peek.value(now), 0.0);
        peek.show(now);
        assert_eq!(peek.value(now), 0.0);
        assert_eq!(peek.value(now + PEEK_IN), 1.0);
        peek.leave(now + PEEK_IN);
        peek.tick(now + PEEK_IN + PEEK_CLOSE_DEBOUNCE / 2);
        assert!(peek.out);
        peek.tick(now + PEEK_IN + PEEK_CLOSE_DEBOUNCE);
        assert!(!peek.out);
        assert_eq!(
            peek.value(now + PEEK_IN + PEEK_CLOSE_DEBOUNCE + PEEK_OUT),
            0.0
        );
    }
}
