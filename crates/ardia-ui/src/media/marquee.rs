use std::collections::HashMap;
use std::time::Instant;

use gpui::{
    App, Bounds, ContentMask, Element, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    LayoutId, Length, Pixels, ShapedLine, SharedString, Style, TextAlign, TextRun, Window, point,
};
use smallvec::SmallVec;

use crate::primitives::fade_label::single_line;
use crate::scale;
use crate::sidebar::motion_clock;

pub const FADE: f32 = 12.0;
pub const FADE_STEPS: usize = 6;
pub const PAUSE_MS: f64 = 1500.0;
pub const SPEED: f64 = 30.0;
pub const FADE_EDGE: f32 = 0.03;

#[derive(Clone, Debug)]
struct Group {
    reset: String,
    iterations: i32,
    overflows: HashMap<&'static str, f32>,
    started: Instant,
}

crate::window::forget::window_state! {
    static GROUPS: HashMap<String, Group> where crate::media::mini_player::player_of;
}

fn max_overflow(overflows: &HashMap<&'static str, f32>) -> f32 {
    overflows.values().copied().fold(0.0, f32::max)
}

fn travel_ms(overflow: f32) -> f64 {
    f64::from(overflow) / SPEED * 1000.0
}

fn cycle_ms(overflow: f32) -> f64 {
    2.0 * (PAUSE_MS + travel_ms(overflow))
}

#[derive(Debug, PartialEq, Eq)]
enum Wake {
    Done,
    After(u64),
    Frame,
}

pub fn progress_at(elapsed_ms: f64, max_overflow: f32, iterations: i32) -> (f32, bool) {
    let (progress, wake) = step_at(elapsed_ms, max_overflow, iterations);
    (progress, wake != Wake::Done)
}

fn step_at(elapsed_ms: f64, max_overflow: f32, iterations: i32) -> (f32, Wake) {
    if max_overflow < 1.0 || iterations == 0 {
        return (0.0, Wake::Done);
    }
    let travel = travel_ms(max_overflow);
    let cycle = cycle_ms(max_overflow);
    if iterations > 0 && elapsed_ms >= cycle * f64::from(iterations) {
        return (0.0, Wake::Done);
    }
    let t = elapsed_ms.max(0.0) % cycle;
    if t < PAUSE_MS {
        (0.0, Wake::After((PAUSE_MS - t).ceil() as u64))
    } else if t < PAUSE_MS + travel {
        (((t - PAUSE_MS) / travel) as f32, Wake::Frame)
    } else if t < 2.0 * PAUSE_MS + travel {
        (
            1.0,
            Wake::After((2.0 * PAUSE_MS + travel - t).ceil() as u64),
        )
    } else {
        (
            (1.0 - (t - 2.0 * PAUSE_MS - travel) / travel) as f32,
            Wake::Frame,
        )
    }
}

pub fn carried_elapsed(elapsed_ms: f64, from: f32, to: f32, iterations: i32) -> Option<f64> {
    if from < 1.0 || to < 1.0 {
        return None;
    }
    let elapsed = elapsed_ms.max(0.0);
    let (old_travel, old_cycle) = (travel_ms(from), cycle_ms(from));
    let (new_travel, new_cycle) = (travel_ms(to), cycle_ms(to));
    let runs = f64::from(iterations);
    if iterations > 0 && elapsed >= old_cycle * runs {
        return Some(new_cycle * runs + (elapsed - old_cycle * runs));
    }
    let laps = (elapsed / old_cycle).floor();
    let t = elapsed - laps * old_cycle;
    let kept =
        |gone: f64| travel_ms(((gone / old_travel) * f64::from(from)).min(f64::from(to)) as f32);
    let within = if t < PAUSE_MS {
        t
    } else if t < PAUSE_MS + old_travel {
        PAUSE_MS + kept(t - PAUSE_MS)
    } else if t < 2.0 * PAUSE_MS + old_travel {
        PAUSE_MS + new_travel + (t - PAUSE_MS - old_travel)
    } else {
        let back = old_travel - (t - 2.0 * PAUSE_MS - old_travel);
        2.0 * PAUSE_MS + new_travel + (new_travel - kept(back))
    };
    Some(laps * new_cycle + within)
}

fn sync_group(key: &str, reset: &str, iterations: i32) {
    GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let group = groups.entry(key.to_owned()).or_insert_with(|| Group {
            reset: reset.to_owned(),
            iterations,
            overflows: HashMap::new(),
            started: motion_clock::now(),
        });
        if group.reset != reset || group.iterations != iterations {
            group.reset = reset.to_owned();
            group.iterations = iterations;
            group.started = motion_clock::now();
        }
    });
}

fn report(key: &str, line: &'static str, overflow: f32) {
    GROUPS.with(|groups| {
        if let Some(group) = groups.borrow_mut().get_mut(key) {
            let known = group.overflows.get(line).copied().unwrap_or(0.0);
            if (known - overflow).abs() < 0.5 {
                return;
            }
            let before = max_overflow(&group.overflows);
            group.overflows.insert(line, overflow);
            let after = max_overflow(&group.overflows);
            if (after - before).abs() > f32::EPSILON {
                let now = motion_clock::now();
                let elapsed = now.saturating_duration_since(group.started);
                group.started = carried_elapsed(
                    elapsed.as_secs_f64() * 1000.0,
                    before,
                    after,
                    group.iterations,
                )
                .and_then(|ms| now.checked_sub(std::time::Duration::from_secs_f64(ms / 1000.0)))
                .unwrap_or(now);
            }
        }
    });
}

fn group_progress(key: &str) -> (f32, Wake) {
    GROUPS.with(|groups| {
        groups.borrow().get(key).map_or((0.0, Wake::Done), |group| {
            let elapsed = motion_clock::since(group.started).as_secs_f64() * 1000.0;
            step_at(elapsed, max_overflow(&group.overflows), group.iterations)
        })
    })
}

pub fn forget_group(key: &str) {
    GROUPS.with(|groups| groups.borrow_mut().remove(key));
}

pub fn edge_strengths(progress: f32) -> (f32, f32) {
    let left = (progress / FADE_EDGE).clamp(0.0, 1.0);
    let right = ((1.0 - progress) / FADE_EDGE).clamp(0.0, 1.0);
    (left, right)
}

pub fn glyph_alpha(center_x: f32, box_width: f32, left: f32, right: f32) -> f32 {
    let step = FADE / FADE_STEPS as f32;
    let mut alpha = 1.0;
    if center_x < FADE {
        let slice = (center_x.max(0.0) / step)
            .floor()
            .min(FADE_STEPS as f32 - 1.0);
        let kept = (slice + 0.5) / FADE_STEPS as f32;
        alpha *= 1.0 - left * (1.0 - kept);
    }
    let from = box_width - FADE;
    if center_x > from {
        let slice = ((center_x - from) / step)
            .floor()
            .clamp(0.0, FADE_STEPS as f32 - 1.0);
        let kept = 1.0 - (slice + 0.5) / FADE_STEPS as f32;
        alpha *= 1.0 - right * (1.0 - kept);
    }
    alpha
}

fn boundary_positions(
    mut glyphs: impl Iterator<Item = (usize, Pixels)>,
    width: Pixels,
) -> impl FnMut(usize) -> Pixels {
    let mut glyph = glyphs.next();
    move |index| {
        while glyph.is_some_and(|(byte, _)| byte < index) {
            glyph = glyphs.next();
        }
        glyph.map_or(width, |(_, x)| x)
    }
}

pub struct Marquee {
    redraw: crate::window::panes::Redraw,
    group: String,
    reset: String,
    iterations: i32,
    line: &'static str,
    text: SharedString,
    color: Hsla,
    font_size: f32,
    line_height: f32,
    weight: FontWeight,
    tabular: bool,
}

pub fn marquee(
    group: &str,
    reset: &str,
    iterations: i32,
    line: &'static str,
    text: impl Into<SharedString>,
) -> Marquee {
    Marquee {
        redraw: crate::window::panes::redraw_part(),
        group: group.to_owned(),
        reset: reset.to_owned(),
        iterations,
        line,
        text: single_line(text.into()),
        color: crate::primitives::theme_bridge::hsla(ardia_theme::tokens::media::BACKDROP),
        font_size: crate::primitives::tokens::type_size::body(),
        line_height: 16.0,
        weight: FontWeight::NORMAL,
        tabular: false,
    }
}

impl Marquee {
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    pub fn size(mut self, font_size: f32, line_height: f32) -> Self {
        self.font_size = font_size;
        self.line_height = line_height;
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    fn template(&self, window: &Window) -> TextRun {
        let mut font = window.text_style().font();
        font.weight = self.weight;
        if self.tabular {
            font.features = gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
        }
        TextRun {
            len: self.text.len(),
            font,
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }
}

pub struct Prepared {
    line: Option<ShapedLine>,
    offset: f32,
}

impl Element for Marquee {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.height = scale::px(self.line_height).into();
        style.size.width = Length::Auto;
        style.min_size.width = scale::px(0.).into();
        style.flex_grow = 1.0;
        style.flex_shrink = 1.0;
        style.flex_basis = Length::Definite(scale::px(0.).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        sync_group(&self.group, &self.reset, self.iterations);
        if self.text.is_empty() {
            report(&self.group, self.line, 0.0);
            return Prepared {
                line: None,
                offset: 0.0,
            };
        }
        let template = self.template(window);
        let font_size = scale::px(self.font_size);
        let plain = window.text_system().shape_line(
            self.text.clone(),
            font_size,
            std::slice::from_ref(&template),
            None,
        );
        let natural = scale::points(plain.width);
        let box_width = scale::points(bounds.size.width);
        let overflow = if box_width > 0.0 && natural > box_width + 0.5 {
            natural - box_width
        } else {
            0.0
        };
        report(&self.group, self.line, overflow);
        if overflow <= 0.0 {
            return Prepared {
                line: Some(plain),
                offset: 0.0,
            };
        }
        let (progress, wake) = effective_progress(&self.group, cx.reduce_motion());
        match wake {
            Wake::Done => {}
            Wake::After(ms) => {
                super::mini_player::schedule_tick(&self.group, self.redraw, ms, window, cx)
            }
            Wake::Frame => window.request_animation_frame(),
        }
        let offset = -overflow * progress;
        let (left, right) = edge_strengths(progress);
        let mut runs: SmallVec<[TextRun; 16]> = SmallVec::new();
        let glyphs = plain.runs.iter().flat_map(|run| {
            run.glyphs
                .iter()
                .map(|glyph| (glyph.index, glyph.position.x))
        });
        let mut boundary = boundary_positions(glyphs, plain.width);
        let mut x = scale::points(boundary(0));
        let mut indices = self.text.char_indices().peekable();
        while let Some((start, _)) = indices.next() {
            let end = indices.peek().map_or(self.text.len(), |(next, _)| *next);
            let end_x = scale::points(boundary(end));
            let alpha = glyph_alpha((x + end_x) / 2.0 + offset, box_width, left, right);
            x = end_x;
            let color = template.color.opacity(alpha);
            match runs.last_mut() {
                Some(last) if last.color == color => last.len += end - start,
                _ => runs.push(TextRun {
                    len: end - start,
                    color,
                    ..template.clone()
                }),
            }
        }
        let line = window
            .text_system()
            .shape_line(self.text.clone(), font_size, &runs, None);
        Prepared {
            line: Some(line),
            offset,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepared: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = prepared.line.take() else {
            return;
        };
        let origin = point(
            bounds.origin.x + scale::px(prepared.offset),
            bounds.origin.y,
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Err(error) = line.paint(
                origin,
                bounds.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            ) {
                log::debug!("marquee failed to paint: {error}");
            }
        });
    }
}

fn effective_progress(group: &str, reduce_motion: bool) -> (f32, Wake) {
    if reduce_motion {
        (0.0, Wake::Done)
    } else {
        group_progress(group)
    }
}

pub fn tabular(mut m: Marquee) -> Marquee {
    m.tabular = true;
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marquee_pauses_scrolls_at_thirty_points_a_second_and_comes_back() {
        assert_eq!(progress_at(0.0, 30.0, -1), (0.0, true));
        assert_eq!(progress_at(1499.0, 30.0, -1).0, 0.0);
        assert!((progress_at(2000.0, 30.0, -1).0 - 0.5).abs() < 1e-6);
        assert_eq!(progress_at(2600.0, 30.0, -1).0, 1.0);
        assert!((progress_at(4500.0, 30.0, -1).0 - 0.5).abs() < 1e-6);
        assert_eq!(progress_at(5000.0, 30.0, -1).0, 0.0);
        assert_eq!(progress_at(5100.0, 30.0, -1).0, 0.0);
    }

    #[test]
    fn a_counted_marquee_stops_at_rest_and_short_text_never_moves() {
        assert!(progress_at(4999.0, 30.0, 1).1);
        assert_eq!(progress_at(5000.0, 30.0, 1), (0.0, false));
        assert_eq!(progress_at(2000.0, 0.5, -1), (0.0, false));
        assert_eq!(progress_at(2000.0, 30.0, 0), (0.0, false));
    }

    #[test]
    fn a_stationary_marquee_wakes_only_at_the_next_motion_boundary() {
        let wake = |elapsed| step_at(elapsed, 30.0, 1).1;
        assert_eq!(wake(0.0), Wake::After(1500));
        assert_eq!(wake(1499.1), Wake::After(1));
        assert_eq!(wake(1500.0), Wake::Frame);
        assert_eq!(wake(2500.0), Wake::After(1500));
        assert_eq!(wake(3999.9), Wake::After(1));
        assert_eq!(wake(4000.0), Wake::Frame);
        assert_eq!(wake(5000.0), Wake::Done);
        assert_eq!(step_at(5000.0, 30.0, -1).1, Wake::After(1500));
    }

    #[test]
    fn fade_boundaries_preserve_ligatures_and_reordered_glyphs_in_one_pass() {
        let glyphs = [0, 0, 2, 8, 6, 4, 10];
        let width = gpui::px(70.);
        let positions = glyphs
            .into_iter()
            .enumerate()
            .map(|(i, index)| (index, gpui::px(i as f32 * 10.)));
        let mut visited = 0;
        {
            let mut boundary =
                boundary_positions(positions.clone().inspect(|_| visited += 1), width);
            for byte in 0..=12 {
                let expected = positions
                    .clone()
                    .find(|(index, _)| *index >= byte)
                    .map_or(width, |(_, x)| x);
                assert_eq!(boundary(byte), expected);
            }
        }
        assert_eq!(visited, glyphs.len());
    }

    #[test]
    fn edges_fade_in_slices_once_the_text_has_moved() {
        assert_eq!(edge_strengths(0.0), (0.0, 1.0));
        assert_eq!(edge_strengths(1.0), (1.0, 0.0));
        assert_eq!(edge_strengths(0.5), (1.0, 1.0));
        assert_eq!(glyph_alpha(50.0, 100.0, 1.0, 1.0), 1.0);
        assert!((glyph_alpha(1.0, 100.0, 1.0, 1.0) - 0.5 / 6.0).abs() < 1e-6);
        assert_eq!(glyph_alpha(1.0, 100.0, 0.0, 1.0), 1.0);
        assert!((glyph_alpha(99.0, 100.0, 1.0, 1.0) - 0.5 / 6.0).abs() < 1e-6);
    }

    fn offset_of(group: &str) -> f32 {
        let (progress, _) = group_progress(group);
        let overflow = GROUPS.with(|groups| {
            groups
                .borrow()
                .get(group)
                .map_or(0.0, |g| max_overflow(&g.overflows))
        });
        overflow * progress
    }

    #[test]
    fn resizing_mid_scroll_keeps_the_title_where_it_is() {
        let group = "resize-mid-scroll-marquee-test";
        motion_clock::step_by_hand();
        sync_group(group, "track-1", -1);
        report(group, "title", 80.0);
        motion_clock::advance(std::time::Duration::from_millis(2500));
        let before = offset_of(group);
        assert!(before > 20.0, "not scrolling yet: {before}");
        let frame = std::time::Duration::from_micros(16_667);
        let mut last = before;
        for n in 1..=30 {
            motion_clock::advance(frame);
            report(group, "title", 80.0 - 20.0 * n as f32 / 30.0);
            let now = offset_of(group);
            assert!(
                (now - last).abs() <= 1.0,
                "frame {n} jumped from {last} to {now}"
            );
            last = now;
        }
        assert!(last > before, "the scroll stalled at {last}");
        motion_clock::run_freely();
        forget_group(group);
    }

    #[test]
    fn a_finished_marquee_stays_at_rest_through_a_resize_and_new_text_restarts_it() {
        let group = "finished-marquee-resize-test";
        motion_clock::step_by_hand();
        sync_group(group, "track-1", 1);
        report(group, "title", 30.0);
        motion_clock::advance(std::time::Duration::from_millis(6000));
        assert_eq!(group_progress(group), (0.0, Wake::Done));
        report(group, "title", 50.0);
        assert_eq!(group_progress(group), (0.0, Wake::Done));
        sync_group(group, "track-2", 1);
        assert_eq!(group_progress(group), (0.0, Wake::After(1500)));
        motion_clock::run_freely();
        forget_group(group);
    }

    #[test]
    fn reduce_motion_holds_marquee_at_zero_with_static_right_fade() {
        let group = "reduce-motion-marquee-test";
        sync_group(group, "track-1", -1);
        report(group, "title", 80.0);
        let (_, animating_normally) = effective_progress(group, false);
        assert_ne!(animating_normally, Wake::Done);
        let (progress, animating_reduced) = effective_progress(group, true);
        assert_eq!(progress, 0.0);
        assert_eq!(animating_reduced, Wake::Done);
        assert_eq!(edge_strengths(progress), (0.0, 1.0));
        assert!(glyph_alpha(99.0, 100.0, 0.0, 1.0) < 1.0);
        forget_group(group);
    }
}
