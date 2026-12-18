use ardia_state::shortcuts::Platform;
use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div, prelude::*};

use crate::window::caption_buttons::{
    Metrics, WindowFrame, corner_in_strip, corner_metrics, window_controls,
};
use crate::window::chrome::Chrome;
use crate::window::place_at::PlaceAt;

struct CornerBar {
    top: f32,
    height: f32,
    fade: f32,
}

fn corner_bar(c: &Chrome) -> CornerBar {
    let full = ardia_theme::layout::toolbar::row(c.state.settings.compact_toolbar).height;
    let shown = c.layout.toolbar_row;
    let top = c.layout.card.y;
    if c.layout.custom_bar || shown >= full - 0.25 {
        return CornerBar {
            top,
            height: shown,
            fade: 1.0,
        };
    }
    let (progress, peek) = crate::content::auto_hide::with_motion(&c.window.id, |motion| {
        (
            motion.progress(crate::sidebar::motion_clock::now()),
            motion.peek,
        )
    });
    if peek {
        CornerBar {
            top,
            height: full,
            fade: 1.0,
        }
    } else {
        CornerBar {
            top,
            height: shown,
            fade: crate::content::auto_hide::controls_fade(progress),
        }
    }
}

fn fit_on_bar(corner: [f32; 2], bar: &CornerBar, m: Metrics) -> Option<[f32; 2]> {
    if bar.fade <= 0.0 || bar.height < m.height {
        return None;
    }
    let highest = bar.top + m.height / 2.0;
    let lowest = (bar.top + bar.height - m.height / 2.0).max(highest);
    Some([corner[0], corner[1].clamp(highest, lowest)])
}

pub(crate) fn linux_corner_on_its_bar(c: &Chrome, corner: [f32; 2]) -> Option<([f32; 2], f32)> {
    if corner_in_strip(c.layout) {
        return Some((corner, 1.0));
    }
    let bar = corner_bar(c);
    fit_on_bar(corner, &bar, corner_metrics()).map(|corner| (corner, bar.fade))
}

pub fn window_controls_beside_card(
    c: &Chrome,
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let uncovered = c.layout.chrome_beside_card();
    let controls = window_controls(
        c,
        platform,
        maximized,
        frame,
        [uncovered.x, uncovered.y],
        window,
        cx,
    );
    (!controls.is_empty()).then(|| {
        div()
            .debug_selector(|| "window-controls".into())
            .place_at(uncovered)
            .overflow_hidden()
            .children(controls)
            .into_any_element()
    })
}

pub fn corner_holds_captions(c: &Chrome, platform: Platform) -> bool {
    c.layout.caption_corner.is_some_and(|corner| {
        platform != Platform::Linux || linux_corner_on_its_bar(c, corner).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::caption_buttons::LINUX_METRICS;

    #[test]
    fn linux_corner_buttons_fit_inside_their_bar_or_are_not_drawn() {
        let corner = [800.0, 30.2];
        let bar = |height: f32| CornerBar {
            top: 9.0,
            height,
            fade: 0.5,
        };
        for height in [28.0, 34.0, 41.0] {
            let [_, y] = fit_on_bar(corner, &bar(height), LINUX_METRICS).expect("drawn");
            assert!(
                y - LINUX_METRICS.height / 2.0 >= 9.0,
                "{height}: top stays in the bar"
            );
            assert!(
                y + LINUX_METRICS.height / 2.0 <= 9.0 + height,
                "{height}: bottom too"
            );
        }
        for height in [27.5, 23.2, 0.0] {
            assert_eq!(
                fit_on_bar(corner, &bar(height), LINUX_METRICS),
                None,
                "{height}"
            );
        }
        let below_a_top_rail = CornerBar {
            top: 9.0 + 220.0,
            ..bar(41.0)
        };
        let [_, y] = fit_on_bar(corner, &below_a_top_rail, LINUX_METRICS).expect("drawn");
        assert!(
            y - LINUX_METRICS.height / 2.0 >= below_a_top_rail.top,
            "a toolbar pushed down by a top rail takes its buttons with it: {y}"
        );
        assert_eq!(
            fit_on_bar(
                corner,
                &CornerBar {
                    fade: 0.0,
                    ..bar(41.0)
                },
                LINUX_METRICS
            ),
            None
        );
    }
}
