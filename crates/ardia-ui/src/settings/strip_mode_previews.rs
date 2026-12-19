use crate::primitives::tokens::typography::TextRole;
use ardia_theme::motion::{duration, ease::lerp};
use ardia_theme::tokens::opacity;
use std::time::Duration;

use gpui::{AnyElement, Hsla, IntoElement, ParentElement, Styled, div, prelude::*};

use crate::look::Palette;
use crate::primitives::ambient;
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::space;
use crate::scale::px;
use crate::settings::mini_window::{LARGE, Layout, Look, MiniWindow};

pub const INSET: f32 = ardia_theme::tokens::space::M;
pub const TOP: f32 = 8.0;
pub const HEIGHT: f32 = 9.0;
pub const GAP: f32 = ardia_theme::tokens::space::XXS;
pub const TAB: f32 = 30.0;
pub const FOLDED: f32 = 9.0;
pub const SPEAKER: f32 = 8.0;
pub const SIMPLE_TABS: usize = 7;
pub const SIMPLE_COUNT: &str = "12";
pub const GENIUS_COUNT: &str = "4";
pub const GENIUS_LOOP: Duration = duration::SCENE.saturating_mul(6);
pub const GENIUS_PHASES: [(f32, f32); 3] = [(0.15, 0.22), (0.32, 0.39), (0.5, 0.56)];
pub const RESET_AT: f32 = 0.94;
pub const CLASSIC_WIDTHS: [f32; 7] = [18.0, 44.0, 18.0, 18.0, 30.0, 18.0, 18.0];
pub const SWITCH: Duration = duration::SLOWER.saturating_mul(3);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Awake,
    Active,
    Sleeper,
}

const GENIUS_TABS: [Kind; 7] = [
    Kind::Awake,
    Kind::Active,
    Kind::Sleeper,
    Kind::Awake,
    Kind::Sleeper,
    Kind::Awake,
    Kind::Awake,
];

#[derive(Clone, Copy, PartialEq)]
struct Colors {
    bar: Hsla,
    accent: Hsla,
    faint: Hsla,
    ink: Hsla,
}

pub fn phase(t: f32, (from, to): (f32, f32)) -> f32 {
    if t <= from {
        0.0
    } else if t < to {
        (t - from) / (to - from)
    } else if t <= RESET_AT {
        1.0
    } else {
        (1.0 - (t - RESET_AT) / (1.0 - RESET_AT)).clamp(0.0, 1.0)
    }
}

fn capsule(width: f32, color: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .w(px(width.max(0.0)))
        .h(px(HEIGHT))
        .rounded(px(HEIGHT / 2.0))
        .bg(color)
}

fn strip(
    colors: Colors,
    tabs: Vec<AnyElement>,
    count: Option<&'static str>,
    speaker: f32,
) -> gpui::Div {
    div()
        .relative()
        .flex()
        .items_center()
        .h(px(HEIGHT))
        .gap(px(GAP))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(GAP))
                .overflow_hidden()
                .children(tabs),
        )
        .child(capsule(HEIGHT, colors.bar))
        .children(count.map(|count| {
            TextRole::CaptionStrong
                .apply(div())
                .flex_none()
                .h(px(HEIGHT + 2.0))
                .px(px(space::XXS))
                .rounded(px((HEIGHT + 2.0) / 2.0))
                .bg(colors.faint)
                .flex()
                .items_center()
                .text_color(colors.ink)
                .child(count)
        }))
        .when(speaker > 0.0, |this| {
            this.child(
                div()
                    .absolute()
                    .right_0()
                    .top(px(-1.0))
                    .opacity(speaker)
                    .child(icon(Icon::Speaker, SPEAKER, colors.accent)),
            )
        })
}

fn simple_strip(colors: Colors, active: usize) -> gpui::Div {
    let tabs = (0..SIMPLE_TABS)
        .map(|i| {
            capsule(
                TAB,
                if i == active {
                    colors.accent
                } else {
                    colors.bar
                },
            )
            .opacity(if i == SIMPLE_TABS - 1 {
                opacity::DIMMED
            } else {
                1.0
            })
            .into_any_element()
        })
        .collect();
    strip(colors, tabs, Some(SIMPLE_COUNT), 0.0)
}

pub fn genius_widths(t: f32) -> (f32, f32, f32, f32) {
    let fold = phase(t, GENIUS_PHASES[0]);
    let open = phase(t, GENIUS_PHASES[1]);
    let play = phase(t, GENIUS_PHASES[2]);
    (lerp(TAB, FOLDED, fold), lerp(0.0, TAB, open), open, play)
}

fn genius_strip(colors: Colors, t: f32) -> gpui::Div {
    let (folded, opened, open, play) = genius_widths(t);
    let mut tabs = Vec::new();
    for kind in GENIUS_TABS {
        let (width, color) = match kind {
            Kind::Active => (TAB, colors.accent),
            Kind::Sleeper => (folded, colors.faint),
            Kind::Awake => (TAB, colors.bar),
        };
        tabs.push(capsule(width, color).into_any_element());
        if kind == Kind::Active {
            tabs.push(
                capsule(opened, colors.bar)
                    .ml(px(lerp(-GAP, 0.0, open)))
                    .opacity(open)
                    .into_any_element(),
            );
        }
    }
    strip(colors, tabs, Some(GENIUS_COUNT), play)
}

fn classic_strip(colors: Colors) -> gpui::Div {
    let tabs = CLASSIC_WIDTHS
        .iter()
        .enumerate()
        .map(|(i, w)| {
            capsule(*w, if i == 1 { colors.accent } else { colors.bar }).into_any_element()
        })
        .collect();
    strip(colors, tabs, None, 0.0)
}

#[derive(Clone, Copy, PartialEq)]
enum Loop {
    Genius,
    Simple,
}

#[derive(Clone, Copy, PartialEq)]
struct Playing {
    colors: Colors,
    kind: Loop,
}

pub fn simple_active_at(elapsed: Duration) -> usize {
    let switches = elapsed.as_nanos() / SWITCH.as_nanos().max(1);
    1 + usize::try_from(switches % (SIMPLE_TABS as u128 - 2)).unwrap_or(0)
}

fn draw_playing(playing: &Playing, window: &mut gpui::Window, cx: &mut gpui::App) -> AnyElement {
    let body = div().size_full().px(px(INSET)).pt(px(TOP));
    match playing.kind {
        Loop::Genius => {
            let elapsed = ambient::looping("strip-mode-genius", None, window, cx);
            body.child(genius_strip(
                playing.colors,
                ambient::phase(elapsed, GENIUS_LOOP),
            ))
        }
        Loop::Simple => {
            let elapsed = ambient::stepping("strip-mode-simple", SWITCH, window, cx);
            body.child(simple_strip(playing.colors, simple_active_at(elapsed)))
        }
    }
    .into_any_element()
}

fn playing(id: &'static str, colors: Colors, kind: Loop) -> AnyElement {
    let style = gpui::StyleRefinement::default().absolute().size_full();
    ambient::isolated(id, style, Playing { colors, kind }, draw_playing).into_any_element()
}

pub fn preview(p: &Palette, mode: &str) -> AnyElement {
    let look = Look::settings(p);
    let colors = Colors {
        bar: look.bar,
        accent: p.form_accent,
        faint: look.bar.opacity(opacity::DIMMED),
        ink: p.text_secondary,
    };
    let animated: AnyElement = match mode {
        "genius" => playing("strip-mode-genius", colors, Loop::Genius),
        "simple" => playing("strip-mode-simple", colors, Loop::Simple),
        _ => div()
            .absolute()
            .size_full()
            .px(px(INSET))
            .pt(px(TOP))
            .child(classic_strip(colors))
            .into_any_element(),
    };
    MiniWindow::new(Layout::Plain, look.plain(), LARGE)
        .overlay(
            div()
                .absolute()
                .size_full()
                .child(animated)
                .into_any_element(),
        )
        .render()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_genius_beat_plays_in_turn_and_resets_before_the_loop_restarts() {
        assert_eq!(genius_widths(0.0), (TAB, 0.0, 0.0, 0.0));
        let (folded, opened, _, play) = genius_widths(0.25);
        assert_eq!((folded, opened, play), (FOLDED, 0.0, 0.0));
        let (_, opened, _, play) = genius_widths(0.45);
        assert_eq!((opened, play), (TAB, 0.0));
        assert_eq!(genius_widths(0.9), (FOLDED, TAB, 1.0, 1.0));
        assert_eq!(genius_widths(1.0), (TAB, 0.0, 0.0, 0.0));
    }

    #[test]
    fn simple_switches_one_tab_at_a_time_without_reaching_the_faded_last_one() {
        let steps = SIMPLE_TABS as u32 - 2;
        assert_eq!(simple_active_at(Duration::ZERO), 1);
        assert_eq!(simple_active_at(SWITCH - Duration::from_millis(1)), 1);
        for k in 0..steps * 3 {
            let shown = simple_active_at(SWITCH * k + SWITCH / 2);
            assert_eq!(shown, 1 + (k % steps) as usize, "switch {k}");
            assert!(shown < SIMPLE_TABS - 1);
        }
    }
}
