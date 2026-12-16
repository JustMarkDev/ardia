use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::look::Palette;
use crate::scale::px;
use crate::sidebar::motion_clock;
use gpui::{
    AnyView, App, Context, Hsla, IntoElement, ParentElement, Render, SharedString, Styled,
    VisualEffectBlending, VisualEffectState, Window, div, prelude::*, visual_effect,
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

pub struct TooltipView {
    text: SharedString,
    fill: Hsla,
    color: Hsla,
    glass: bool,
    glass_tint: Hsla,
    theme_backdrop: Option<crate::sidebar::peek_backdrop::PeekBackdrop>,
    theme_panel: Hsla,
    reveal_at: Instant,
    waiting: bool,
    was_shown: bool,
}

impl TooltipView {
    pub fn new(text: SharedString, dark: bool) -> Self {
        Self::with_glass(text, dark, false, gpui::transparent_black())
    }

    pub fn with_glass(text: SharedString, dark: bool, glass: bool, glass_tint: Hsla) -> Self {
        Self::with_glass_raw(crate::i18n::shared(text), dark, glass, glass_tint)
    }

    #[cfg(any(debug_assertions, feature = "preview"))]
    pub(crate) fn preview(text: SharedString, p: &Palette) -> Self {
        let mut tip = Self::with_palette(crate::i18n::shared(text), p);
        tip.reveal_at = motion_clock::now();
        tip
    }

    fn with_palette(text: SharedString, p: &Palette) -> Self {
        let mut tip = Self::with_glass_raw(text, p.surface_dark, p.glass, p.glass_panel_tint);
        tip.theme_backdrop = Some(p.theme_backdrop);
        tip.theme_panel = p.theme_panel;
        tip.color = p.text;
        tip
    }

    pub fn with_glass_raw(text: SharedString, dark: bool, glass: bool, glass_tint: Hsla) -> Self {
        let now = motion_clock::now();
        let (fill, color) = native_tooltip_colors(dark);
        let warm_stamp = if ACTIVE_TOOLTIPS.with(Cell::get) > 0 {
            Some(now)
        } else {
            LAST_TOOLTIP_SHOWN.with(Cell::get)
        };
        let wait = tooltip_reveal_after(warm_stamp, now);
        TooltipView {
            text,
            fill,
            color,
            glass,
            glass_tint,
            theme_backdrop: None,
            theme_panel: fill,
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
                    .py(px(ardia_theme::tokens::space::XXS))
                    .px(px(NATIVE_TOOLTIP_PAD_X))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .rounded(px(NATIVE_TOOLTIP_RADIUS))
                    .when(shown, |this| {
                        this.child(crate::content::web_slot::page_hole(NATIVE_TOOLTIP_RADIUS))
                    })
                    .when_else(
                        self.glass && shown,
                        |this| {
                            this.child(
                                crate::primitives::glass::liquid_glass_shell(
                                    NATIVE_TOOLTIP_RADIUS,
                                    self.glass_tint,
                                )
                                .absolute()
                                .inset_0(),
                            )
                        },
                        |this| match self.theme_backdrop {
                            Some(backdrop) => this.bg(self.theme_panel).child(
                                visual_effect(backdrop.material)
                                    .id("tooltip-backdrop")
                                    .blending(VisualEffectBlending::WithinWindow)
                                    .state(VisualEffectState::Active)
                                    .emphasized(true)
                                    .appearance(backdrop.appearance)
                                    .layers(backdrop.layers)
                                    .bg(self.theme_panel)
                                    .absolute()
                                    .inset_0()
                                    .rounded(px(NATIVE_TOOLTIP_RADIUS)),
                            ),
                            None => this.bg(self.fill),
                        },
                    )
                    .text_size(px(NATIVE_TOOLTIP_TEXT))
                    .text_color(self.color)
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
    let p = *p;
    move |_, cx| {
        let text = crate::i18n::shared(text.clone());
        cx.new(|_| TooltipView::with_palette(text, &p)).into()
    }
}

pub fn tooltip_raw(
    text: SharedString,
    p: &Palette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let p = *p;
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| TooltipView::with_palette(text, &p)).into()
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
        {
            let _unshown = TooltipView {
                text: "One".into(),
                fill: gpui::black(),
                color: gpui::white(),
                glass: false,
                glass_tint: gpui::transparent_black(),
                theme_backdrop: None,
                theme_panel: gpui::black(),
                reveal_at: Instant::now() + Duration::from_secs(1),
                waiting: false,
                was_shown: false,
            };
        }
        assert!(LAST_TOOLTIP_SHOWN.with(Cell::get).is_none());
        {
            let _shown = TooltipView {
                text: "Two".into(),
                fill: gpui::black(),
                color: gpui::white(),
                glass: false,
                glass_tint: gpui::transparent_black(),
                theme_backdrop: None,
                theme_panel: gpui::black(),
                reveal_at: Instant::now(),
                waiting: false,
                was_shown: true,
            };
        }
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

    #[test]
    fn tooltip_plates_use_the_measured_system_colours() {
        let (dark_fill, dark_text) = native_tooltip_colors(true);
        let (light_fill, light_text) = native_tooltip_colors(false);
        assert!(dark_fill.l < 0.3 && dark_text.l > 0.9);
        assert!(light_fill.l > 0.9 && light_text.l < 0.3);
    }
}
