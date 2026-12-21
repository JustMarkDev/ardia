use std::sync::{Arc, LazyLock};

use crate::scale::px;
use gpui::{
    App, Bounds, ContentMask, Element, FadeEdge, FadeMask, FontFeatures, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, LayoutId, Length, Pixels, ShapedLine, SharedString,
    Style, TextAlign, TextRun, Window,
};

pub const TITLE_FADE: f32 = 24.0;
pub const LABEL_CELL_INSET: f32 = ardia_theme::tokens::space::XXS;

static TABULAR_DIGITS: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));

pub(crate) fn tabular_digits() -> FontFeatures {
    TABULAR_DIGITS.clone()
}

#[cfg(test)]
thread_local! {
    static PAINTED_LABELS: std::cell::RefCell<Vec<(Bounds<Pixels>, Hsla)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn take_painted_labels() -> Vec<(Bounds<Pixels>, Hsla)> {
    PAINTED_LABELS.with(|labels| std::mem::take(&mut *labels.borrow_mut()))
}

pub struct FadeLabel {
    text: SharedString,
    color: Hsla,
    font_size: Pixels,
    line_height: Pixels,
    weight: FontWeight,
    fade: Pixels,
    hug_trailing: Option<Pixels>,
    text_inset: Pixels,
    bold: Vec<std::ops::Range<usize>>,
}

pub fn fade_label(
    text: impl Into<SharedString>,
    color: impl Into<Hsla>,
    font_size: f32,
) -> FadeLabel {
    FadeLabel {
        text: single_line(text.into()),
        color: color.into(),
        font_size: px(font_size),
        line_height: px((font_size * 1.3).round()),
        weight: FontWeight::NORMAL,
        fade: px(TITLE_FADE),
        hug_trailing: None,
        text_inset: gpui::px(0.),
        bold: Vec::new(),
    }
}

impl FadeLabel {
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn line_height(mut self, line_height: f32) -> Self {
        self.line_height = px(line_height);
        self
    }

    pub fn fade_width(mut self, fade: f32) -> Self {
        self.fade = px(fade.max(1.0));
        self
    }

    pub fn bold(mut self, ranges: impl IntoIterator<Item = std::ops::Range<usize>>) -> Self {
        self.bold = ranges.into_iter().collect();
        self.bold.sort_by_key(|range| range.start);
        self
    }

    pub fn cell_inset(mut self) -> Self {
        self.text_inset = px(LABEL_CELL_INSET);
        self
    }

    pub fn hug(self) -> Self {
        self.hug_with_trailing(0.)
    }

    pub(crate) fn hug_with_trailing(mut self, trailing: f32) -> Self {
        self.hug_trailing = Some(px(trailing));
        self
    }
}

pub fn single_line(text: SharedString) -> SharedString {
    if !text.contains([
        '\n', '\r', '\u{2028}', '\u{2029}', '\u{85}', '\u{0B}', '\u{0C}',
    ]) {
        return text;
    }
    let parts: Vec<&str> = text
        .split([
            '\n', '\r', '\u{2028}', '\u{2029}', '\u{85}', '\u{0B}', '\u{0C}',
        ])
        .map(|part| part.trim_matches([' ', '\t']))
        .filter(|part| !part.is_empty())
        .collect();
    SharedString::from(parts.join(" "))
}

pub fn without_orphan(text: &str) -> String {
    match text.trim_end().rsplit_once(' ') {
        Some((head, last)) if head.contains(' ') => format!("{head}\u{a0}{last}"),
        _ => text.to_owned(),
    }
}

pub fn ceil_to_pixel_grid(width: Pixels, scale: f32) -> Pixels {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    gpui::px((f32::from(width) * scale).ceil() / scale)
}

pub fn overflows(line_width: f32, room: f32) -> bool {
    line_width > room + 0.5
}

pub fn fade_length(room: f32, fade: f32) -> f32 {
    fade.min(room).max(0.0)
}

pub fn head_shift(glyphs: &[(usize, f32)], width: f32, room: f32) -> f32 {
    let Some(&(_, head)) = glyphs.iter().min_by_key(|(index, _)| *index) else {
        return 0.0;
    };
    let head_end = glyphs
        .iter()
        .map(|&(_, x)| x)
        .filter(|&x| x > head)
        .fold(width, f32::min);
    (room - head_end).min(0.0)
}

impl Element for FadeLabel {
    type RequestLayoutState = Option<ShapedLine>;
    type PrepaintState = bool;

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.height = self.line_height.into();
        style.min_size.width = px(0.).into();
        style.flex_shrink = 1.0;
        let measured = if let Some(trailing) = self.hug_trailing {
            let line = self.shape(window);
            let width = line.as_ref().map_or(px(0.), |line| line.width);
            style.size.width = (ceil_to_pixel_grid(width, window.scale_factor()) + trailing).into();
            line
        } else {
            style.flex_grow = 1.0;
            style.flex_basis = Length::Definite(px(0.).into());
            None
        };
        (window.request_layout(style, [], cx), measured)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        line: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        if line.is_none() {
            *line = self.shape(window);
        }
        let room = bounds.size.width - self.text_inset * 2.;
        line.as_ref()
            .is_some_and(|line| overflows(f32::from(line.width), f32::from(room)))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        line: &mut Self::RequestLayoutState,
        fades: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = line.as_ref() else {
            return;
        };
        #[cfg(test)]
        PAINTED_LABELS.with(|labels| labels.borrow_mut().push((bounds, self.color)));
        let line_height = self.line_height;
        let text_inset = self.text_inset;
        let shift = if *fades {
            let glyphs: Vec<(usize, f32)> = line
                .runs
                .iter()
                .flat_map(|run| &run.glyphs)
                .map(|glyph| (glyph.index, f32::from(glyph.position.x)))
                .collect();
            head_shift(
                &glyphs,
                f32::from(line.width),
                f32::from(bounds.size.width - text_inset * 2.),
            )
        } else {
            0.0
        };
        let edge = if shift < 0.0 {
            FadeEdge::Leading
        } else {
            FadeEdge::Trailing
        };
        let draw = |window: &mut Window, cx: &mut App| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let painted = line.paint(
                    bounds.origin + gpui::point(text_inset + gpui::px(shift), gpui::px(0.)),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if let Err(error) = painted {
                    log::debug!("label failed to paint: {error}");
                }
            });
        };
        if *fades {
            let mask = FadeMask {
                bounds,
                edge,
                length: px(fade_length(
                    f32::from(bounds.size.width),
                    f32::from(self.fade),
                )),
            };
            window.with_fade_mask(mask, |window| draw(window, cx));
        } else {
            draw(window, cx);
        }
    }
}

impl FadeLabel {
    fn template(&self, window: &Window) -> TextRun {
        let mut font = window.text_style().font();
        font.weight = self.weight;
        font.features = TABULAR_DIGITS.clone();
        TextRun {
            len: self.text.len(),
            font,
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn shape(&self, window: &mut Window) -> Option<ShapedLine> {
        if self.text.is_empty() {
            return None;
        }
        let template = self.template(window);
        Some(window.text_system().shape_line(
            self.text.clone(),
            self.font_size,
            &bold_runs(&template, &self.bold),
            None,
        ))
    }
}

pub fn bold_runs(template: &TextRun, bold: &[std::ops::Range<usize>]) -> Vec<TextRun> {
    let len = template.len;
    let mut runs = Vec::new();
    let mut at = 0;
    let push = |runs: &mut Vec<TextRun>, from: usize, to: usize, weight: FontWeight| {
        if to > from {
            let mut run = template.clone();
            run.len = to - from;
            run.font.weight = weight;
            runs.push(run);
        }
    };
    for range in bold {
        let start = range.start.clamp(at, len);
        let end = range.end.clamp(start, len);
        push(&mut runs, at, start, template.font.weight);
        push(&mut runs, start, end, FontWeight::BOLD);
        at = end;
    }
    push(&mut runs, at, len, template.font.weight);
    runs
}

#[cfg(test)]
mod tests {

    #[test]
    fn hugged_labels_round_up_to_the_pixel_grid_like_yoga() {
        assert_eq!(ceil_to_pixel_grid(gpui::px(36.2), 2.0), gpui::px(36.5));
        assert_eq!(ceil_to_pixel_grid(gpui::px(36.5), 2.0), gpui::px(36.5));
        assert_eq!(ceil_to_pixel_grid(gpui::px(36.2), 1.0), gpui::px(37.0));
        assert_eq!(ceil_to_pixel_grid(gpui::px(36.2), 0.0), gpui::px(37.0));
    }

    use super::*;

    #[test]
    fn the_cell_inset_is_the_two_points_an_appkit_label_draws_its_text_in() {
        assert_eq!(LABEL_CELL_INSET, 2.0);
    }

    #[test]
    fn only_text_wider_than_the_room_by_half_a_point_fades() {
        assert!(!overflows(100.0, 100.0));
        assert!(!overflows(100.5, 100.0));
        assert!(overflows(100.6, 100.0));
    }

    #[test]
    fn the_fade_spans_the_last_twenty_four_points_or_the_whole_label() {
        assert_eq!(TITLE_FADE, 24.0);
        assert_eq!(fade_length(200.0, TITLE_FADE), 24.0);
        assert_eq!(fade_length(10.0, TITLE_FADE), 10.0);
        assert_eq!(fade_length(-4.0, TITLE_FADE), 0.0);
    }

    #[test]
    fn a_wrapped_hint_never_leaves_its_last_word_alone() {
        assert_eq!(
            without_orphan("Choose the Glass style to use this"),
            "Choose the Glass style to use\u{a0}this"
        );
        assert_eq!(without_orphan("Two words"), "Two words");
        assert_eq!(without_orphan("使用此项"), "使用此项");
    }

    #[test]
    fn an_overflowing_title_keeps_the_glyph_it_starts_with_in_view() {
        let left_to_right = [(0, 0.0), (1, 8.0), (2, 16.0), (3, 24.0)];
        assert_eq!(head_shift(&left_to_right, 32.0, 20.0), 0.0);
        let right_to_left = [(6, 0.0), (4, 10.0), (2, 20.0), (0, 30.0)];
        assert_eq!(head_shift(&right_to_left, 40.0, 25.0), -15.0);
        let persian_then_latin_in_a_left_to_right_paragraph = [
            (6, 0.0),
            (4, 10.0),
            (2, 20.0),
            (0, 30.0),
            (8, 40.0),
            (9, 48.0),
            (10, 56.0),
        ];
        assert_eq!(
            head_shift(&persian_then_latin_in_a_left_to_right_paragraph, 64.0, 50.0),
            0.0
        );
        assert_eq!(
            head_shift(&persian_then_latin_in_a_left_to_right_paragraph, 64.0, 25.0),
            -15.0
        );
        let latin_then_persian_in_a_right_to_left_paragraph = [
            (14, 0.0),
            (12, 8.0),
            (10, 16.0),
            (6, 24.0),
            (4, 34.0),
            (2, 44.0),
            (0, 54.0),
        ];
        assert_eq!(
            head_shift(&latin_then_persian_in_a_right_to_left_paragraph, 64.0, 30.0),
            -34.0
        );
        assert_eq!(head_shift(&[], 0.0, 30.0), 0.0);
    }

    #[test]
    fn labels_are_always_one_line() {
        assert_eq!(single_line("Work\nReading".into()), "Work Reading");
        assert_eq!(
            single_line("  Work \r\n\n  Reading  ".into()),
            "Work Reading"
        );
        assert_eq!(single_line("Line\u{2028}Two".into()), "Line Two");
        assert_eq!(single_line("Plain".into()), "Plain");
    }
}
