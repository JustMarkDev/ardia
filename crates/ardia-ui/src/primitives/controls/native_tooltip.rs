use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::look::Palette;
use crate::scale::px;
use crate::sidebar::motion_clock;
use gpui::{
    AnyView, App, Context, Hsla, IntoElement, ParentElement, Render, SharedString, Styled, Window,
    div, prelude::*,
};

pub const NATIVE_TOOLTIP_DELAY: Duration = Duration::from_millis(1530);
pub const NATIVE_TOOLTIP_WARM_DELAY: Duration = Duration::from_millis(270);
pub const GPUI_TOOLTIP_DELAY: Duration = Duration::from_millis(500);
pub const TOOLTIP_WARM_WINDOW: Duration = Duration::from_millis(1000);
pub const NATIVE_TOOLTIP_HEIGHT: f32 = 20.;
pub const NATIVE_TOOLTIP_MAX_WIDTH: f32 = 260.;
pub const NATIVE_TOOLTIP_PAD_X: f32 = 6.;
pub const NATIVE_TOOLTIP_RADIUS: f32 = 5.;
pub const NATIVE_TOOLTIP_TEXT: f32 = 11.;
pub const NATIVE_TOOLTIP_DROP: f32 = 19.;
pub const GPUI_TOOLTIP_NUDGE: f32 = 1.;
pub const NATIVE_TOOLTIP_FILL_DARK: u32 = 0x4a4a49;
pub const NATIVE_TOOLTIP_FILL_LIGHT: u32 = 0xe7e7e6;
pub const NATIVE_TOOLTIP_TEXT_DARK: u32 = 0xededec;
pub const NATIVE_TOOLTIP_TEXT_LIGHT: u32 = 0x464645;

thread_local! {
    static LAST_TOOLTIP_SHOWN: Cell<Option<Instant>> = const { Cell::new(None) };
    static ACTIVE_TOOLTIPS: Cell<usize> = const { Cell::new(0) };
}

pub fn tooltip_reveal_after(last_shown: Option<Instant>, now: Instant) -> Duration {
    let warm =
        last_shown.is_some_and(|at| now.saturating_duration_since(at) <= TOOLTIP_WARM_WINDOW);
    let wanted = if warm {
        NATIVE_TOOLTIP_WARM_DELAY
    } else {
        NATIVE_TOOLTIP_DELAY
    };
    wanted.saturating_sub(GPUI_TOOLTIP_DELAY)
}

pub fn native_tooltip_colors(dark: bool) -> (Hsla, Hsla) {
    if dark {
        (
            gpui::rgb(NATIVE_TOOLTIP_FILL_DARK).into(),
            gpui::rgb(NATIVE_TOOLTIP_TEXT_DARK).into(),
        )
    } else {
        (
            gpui::rgb(NATIVE_TOOLTIP_FILL_LIGHT).into(),
            gpui::rgb(NATIVE_TOOLTIP_TEXT_LIGHT).into(),
        )
    }
}

#[derive(Clone, Copy)]
struct TooltipPaint {
    fill: Hsla,
    color: Hsla,
    ring: Hsla,
    dark: bool,
}

impl From<&Palette> for TooltipPaint {
    fn from(p: &Palette) -> Self {
        Self {
            fill: Hsla {
                a: 1.,
                ..p.tooltip_fill
            },
            color: p.tooltip_text,
            ring: p.tooltip_ring,
            dark: p.surface_dark,
        }
    }
}

pub struct TooltipView {
    text: SharedString,
    paint: TooltipPaint,
    reveal_at: Instant,
    waiting: bool,
    was_shown: bool,
}

impl TooltipView {
    pub fn new(text: SharedString, dark: bool) -> Self {
        Self::new_raw(crate::i18n::shared(text), dark)
    }

    pub fn new_raw(text: SharedString, dark: bool) -> Self {
        let (fill, color) = native_tooltip_colors(dark);
        Self::with_paint(
            text,
            TooltipPaint {
                fill,
                color,
                ring: gpui::transparent_black(),
                dark,
            },
        )
    }

    #[cfg(any(debug_assertions, feature = "preview"))]
    pub(crate) fn preview(text: SharedString, p: &Palette) -> Self {
        let mut tip = Self::with_paint(crate::i18n::shared(text), p.into());
        tip.reveal_at = motion_clock::now();
        tip
    }

    fn with_paint(text: SharedString, paint: TooltipPaint) -> Self {
        let now = motion_clock::now();
        let warm_stamp = if ACTIVE_TOOLTIPS.with(Cell::get) > 0 {
            Some(now)
        } else {
            LAST_TOOLTIP_SHOWN.with(Cell::get)
        };
        let wait = tooltip_reveal_after(warm_stamp, now);
        TooltipView {
            text,
            paint,
            reveal_at: now + wait,
            waiting: false,
            was_shown: false,
        }
    }
}

impl Drop for TooltipView {
    fn drop(&mut self) {
        if self.was_shown {
            let _ = ACTIVE_TOOLTIPS.try_with(|active| active.set(active.get().saturating_sub(1)));
            let _ = LAST_TOOLTIP_SHOWN.try_with(|last| last.set(Some(motion_clock::now())));
        }
    }
}

impl Render for TooltipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = motion_clock::now();
        let shown = now >= self.reveal_at;
        if shown {
            if !self.was_shown {
                self.was_shown = true;
                ACTIVE_TOOLTIPS.with(|active| active.set(active.get().saturating_add(1)));
            }
            LAST_TOOLTIP_SHOWN.with(|last| last.set(Some(now)));
        } else if !self.waiting {
            self.waiting = true;
            let reveal_at = self.reveal_at;
            cx.spawn(async move |this, cx| {
                motion_clock::sleep_until(cx.background_executor().clone(), reveal_at).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
        div()
            .pt(px(NATIVE_TOOLTIP_DROP - GPUI_TOOLTIP_NUDGE))
            .when(!shown, |this| this.opacity(0.))
            .child(
                div()
                    .relative()
                    .min_h(px(NATIVE_TOOLTIP_HEIGHT))
                    .max_w(px(NATIVE_TOOLTIP_MAX_WIDTH))
                    .py(px(ardia_theme::tokens::space::XXS - super::TOOLTIP_RING))
                    .px(px(NATIVE_TOOLTIP_PAD_X - super::TOOLTIP_RING))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .rounded(px(NATIVE_TOOLTIP_RADIUS))
                    .when(shown, |this| {
                        this.child(crate::content::web_slot::page_hole(NATIVE_TOOLTIP_RADIUS))
                    })
                    .bg(self.paint.fill)
                    .border(px(super::TOOLTIP_RING))
                    .border_color(self.paint.ring)
                    .shadow(crate::primitives::tokens::shadows(
                        &ardia_theme::tokens::shadow::CONTACT,
                        self.paint.dark,
                    ))
                    .text_size(px(NATIVE_TOOLTIP_TEXT))
                    .text_color(self.paint.color)
                    .child(
                        div()
                            .debug_selector(|| "tooltip-text".into())
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .child(self.text.clone()),
                    ),
            )
    }
}

pub fn tooltip(
    text: SharedString,
    p: &Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let paint = TooltipPaint::from(p);
    move |_, cx| {
        let text = crate::i18n::shared(text.clone());
        cx.new(|_| TooltipView::with_paint(text, paint)).into()
    }
}

pub fn tooltip_raw(
    text: SharedString,
    p: &Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let paint = TooltipPaint::from(p);
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| TooltipView::with_paint(text, paint)).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltips_wait_like_macos_and_warm_up_after_one_was_shown() {
        let now = Instant::now();
        assert_eq!(tooltip_reveal_after(None, now), Duration::from_millis(1030));
        assert_eq!(
            tooltip_reveal_after(Some(now - Duration::from_millis(1200)), now),
            Duration::from_millis(1030)
        );
        assert_eq!(
            tooltip_reveal_after(Some(now - Duration::from_millis(600)), now),
            Duration::ZERO
        );
        assert_eq!(
            tooltip_reveal_after(Some(now - Duration::from_millis(16)), now),
            Duration::ZERO
        );
    }

    #[test]
    fn tooltip_drop_stamps_warm_window_only_when_previously_shown() {
        ACTIVE_TOOLTIPS.with(|active| active.set(0));
        LAST_TOOLTIP_SHOWN.with(|last| last.set(None));
        drop(TooltipView::new("One".into(), true));
        assert!(LAST_TOOLTIP_SHOWN.with(Cell::get).is_none());
        let mut shown = TooltipView::new("Two".into(), true);
        shown.was_shown = true;
        drop(shown);
        assert!(LAST_TOOLTIP_SHOWN.with(Cell::get).is_some());
        LAST_TOOLTIP_SHOWN.with(|last| last.set(None));
        ACTIVE_TOOLTIPS.with(|active| active.set(0));
    }

    #[test]
    fn active_tooltip_keeps_next_tooltip_warm_without_a_heartbeat_timer() {
        ACTIVE_TOOLTIPS.with(|active| active.set(1));
        LAST_TOOLTIP_SHOWN
            .with(|last| last.set(Some(motion_clock::now() - Duration::from_secs(10))));
        let next = TooltipView::new("Next".into(), true);
        let cold_wait = tooltip_reveal_after(None, motion_clock::now());
        assert!(
            next.reveal_at
                .saturating_duration_since(motion_clock::now())
                < cold_wait
        );
        drop(next);
        ACTIVE_TOOLTIPS.with(|active| active.set(0));
        LAST_TOOLTIP_SHOWN.with(|last| last.set(None));
    }

    #[gpui::test]
    fn tooltips_keep_one_opaque_plate_without_native_materials(cx: &mut gpui::TestAppContext) {
        use ardia_state::BrowserState;
        use ardia_state::persistence::session::{LoadOptions, SessionData};

        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let mut p = crate::look::Look::new(&state, "missing", appearance).p;
            for glass in [false, true] {
                p.glass = glass;
                let handle = cx.add_window(move |_, _| {
                    let mut tip = TooltipView::with_paint("Back".into(), (&p).into());
                    tip.reveal_at = motion_clock::now();
                    tip
                });
                let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
                visual.set_composites_visual_effects(true);
                visual.set_composites_liquid_glass(true);
                visual.update(|window, cx| {
                    window.set_background_appearance(gpui::WindowBackgroundAppearance::LiquidGlass);
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let scene = window.rendered_scene();
                    assert!(scene.liquid_glass_regions.is_empty());
                    assert!(scene.visual_effect_regions.is_empty());
                    let mut rings = scene
                        .quads
                        .iter()
                        .filter(|quad| quad.border_color == p.tooltip_ring);
                    let ring = rings.next().expect("tooltip ring");
                    assert!(rings.all(|strip| strip.bounds == ring.bounds));
                    assert!(!ring.bounds.is_empty());
                    let fill = gpui::Hsla {
                        a: 1.,
                        ..p.tooltip_fill
                    };
                    let plates = scene.quads.iter().filter(|quad| {
                        quad.bounds == ring.bounds
                            && quad.content_mask.bounds.contains(&ring.bounds.center())
                            && quad.background.as_solid() == Some(fill)
                    });
                    assert_eq!(plates.count(), 1, "one opaque fill inside the tooltip ring");
                });
            }
        }
    }

    #[test]
    fn tooltip_plates_use_the_measured_system_colours() {
        let (dark_fill, dark_text) = native_tooltip_colors(true);
        let (light_fill, light_text) = native_tooltip_colors(false);
        assert!(dark_fill.l < 0.3 && dark_text.l > 0.9);
        assert!(light_fill.l > 0.9 && light_text.l < 0.3);
    }
}
