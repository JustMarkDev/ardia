use crate::{
    ActiveTooltip, AnyView, App, AtlasTile, AvailableSpace, Bounds, ContentMask, DecorationRun,
    DispatchPhase, Element, ElementId, FontId, FontRun, GlobalElementId, GlyphId, HighlightStyle,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, IsZero, LayoutId, LineLayout,
    MonochromeSprite, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformTextSystem,
    Point, RenderGlyphParams, ScaledPixels, ShapedGlyph, ShapedRun, SharedString, Size,
    SpriteAnimationId, StrikethroughStyle, SubpixelSprite, TextAlign, TextRun, TextStyle,
    TooltipId, TransformationMatrix, UnderlineStyle, WhiteSpace, Window, WindowId, WrapBoundary,
    WrappedLine, WrappedLineLayout, point, px, register_tooltip_mouse_handlers,
    scene::{PaintOperation, Primitive},
    set_tooltip_on_window, size,
};
use anyhow::Context as _;
use gpui_util::ResultExt;
use itertools::Itertools;
use smallvec::{SmallVec, smallvec};
use std::{
    any::Any,
    borrow::Cow,
    cell::{Cell, RefCell},
    mem,
    ops::{Deref, DerefMut, Range},
    rc::Rc,
    sync::{Arc, Weak},
};

/// An [`Element`] that renders text.
///
/// In general, [`Text`] objects should be created via the [`text`] macro:
/// ```rust
/// # use gpui::*;
/// # fn render() -> impl IntoElement {
/// div().child(text!("hello"))
/// # }
/// ```
/// ## IDs and Accessibility
///
/// [`Text`] elements have an ID. This ID is primarily used to produce nodes in
/// the accessibility tree, which allows the text to be visible to screen
/// readers and other assistive technologies.
///
/// This ID is stable across frames. If the same text, with the same ID, is
/// present in two consecutive frames, no updates are reported to the screen
/// reader. If the text changes, but the ID stays the same, then the screen
/// reader will be notified that a text node's content has changed. **However**,
/// if the ID changes, then the screen reader will be notified that a node has
/// been removed, and a new node has been added.
///
/// When using the [`text`] macro, each invocation of the macro will get a
/// unique ID, derived from its position in the source code (filename, line, and
/// column). For example:
/// ```rust
/// # use gpui::*;
/// let x = text!("hello");
/// let y = text!("hello");
/// // not equal, because different `text!` invocations produced them
/// assert_ne!(x.id(), y.id());
///
/// fn make_text(s: &str) -> Text { text!(s) }
/// let x = make_text("hello");
/// let y = make_text("hello");
/// // equal, because the same `text!` invocation produced them
/// assert_eq!(x.id(), y.id());
/// ```
/// When the contents of an invocation of [`text`] do not change, this
/// distinction is less relevant (with the caveat that you still need to take
/// care to ensure that duplicate IDs do not appear).
///
/// However, when a [`text`] invocation's argument *does* change, you should
/// consider whether this change should be reported as a node "updating its
/// contents", or an old node being destroyed and a new node being created.
#[derive(Debug, Clone)]
pub struct Text {
    id: Option<ElementId>,
    text: SharedString,
}

impl Text {
    /// Create a new [`Text`] element with a specific ID.
    ///
    /// If you want a unique ID to be assigned automatically, use the [`text`]
    /// macro. The docs for [`Text`] have more detail about choosing IDs.
    #[inline]
    pub const fn new(id: ElementId, text: SharedString) -> Self {
        Self { id: Some(id), text }
    }

    /// Create a new [`Text`] element that is inaccessible to screen readers.
    ///
    /// In order for text to be accessible to screen readers, it must have an ID
    /// provided. If you want text to be accessible, either use [`text`] to have
    /// an ID automatically assigned, or use [`Text::new`] to manually assign an
    /// ID.
    ///
    /// This function is intended for use inside custom UI components, where
    /// accessible properties may be set on parent containers.
    #[inline]
    pub const fn new_inaccessible(text: SharedString) -> Self {
        Self { id: None, text }
    }

    /// The ID of this [`Text`] element.
    #[inline]
    pub const fn id(&self) -> Option<&ElementId> {
        self.id.as_ref()
    }

    /// Produce a new [`Text`] with the given `id`.
    pub fn with_id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The text that this [`Text`] element will display.
    #[inline]
    pub const fn text(&self) -> &SharedString {
        &self.text
    }
}

impl Deref for Text {
    type Target = SharedString;
    fn deref(&self) -> &Self::Target {
        &self.text
    }
}

impl DerefMut for Text {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.text
    }
}

/// Trivial hash function for the location information produced by the [`text`]
/// macro. Not covered by semver guarantees. Performance is not particularly
/// significant because it's only used on small strings in const contexts.
#[doc(hidden)]
pub const fn __hash_text_macro_location_unstable_do_not_use(s: &'static str) -> u64 {
    const BASIS: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;

    let bytes = s.as_bytes();
    let mut hash = BASIS;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(PRIME);
        i += 1;
    }
    hash
}

/// Create a new [`Text`] element.
///
/// ```rust
/// # use gpui::*;
/// let a = text!("hello");
/// let b = text!(id = "farewell-message", "hello");
///
/// ```
///
/// Text created with this macro is *accessible*. The macro generates an ID
/// based on the source location. See the docs for [`Text`] for a more in-depth
/// explanation of the significance of the ID of a [`Text`] element.
#[macro_export]
macro_rules! text {
    (id = $id:expr, $text:expr) => {{ $crate::Text::new($id.into(), $text.into()) }};
    ($text:expr) => {{
        const ID: &'static str = concat!(file!(), "/", line!(), ":", column!());
        const HASH: u64 = $crate::__hash_text_macro_location_unstable_do_not_use(ID);
        $crate::Text::new($crate::ElementId::Integer(HASH), $text.into())
    }};
}

impl Element for Text {
    type RequestLayoutState = TextLayout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        if self.id.is_some() {
            Some(accesskit::Role::Label)
        } else {
            None
        }
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_value(self.text.to_string());
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        <SharedString as Element>::request_layout(&mut self.text, id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        <SharedString as Element>::prepaint(
            &mut self.text,
            id,
            inspector_id,
            bounds,
            request_layout,
            window,
            cx,
        )
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        <SharedString as Element>::paint(
            &mut self.text,
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        );
    }
}

impl Element for &'static str {
    type RequestLayoutState = TextLayout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = take_pooled_text_layout();
        let layout_id = layout_plain_text(&state, SharedString::new_static(self), window, cx);
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        text_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
        crate::fast::text::prepaint_text(text_layout, bounds, self, _window, _cx)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        text_layout: &mut TextLayout,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        text_layout.paint(self, window, cx)
    }
}

impl IntoElement for String {
    type Element = SharedString;

    fn into_element(self) -> Self::Element {
        self.into()
    }
}

impl IntoElement for Cow<'static, str> {
    type Element = SharedString;

    fn into_element(self) -> Self::Element {
        self.into()
    }
}

impl Element for SharedString {
    type RequestLayoutState = TextLayout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = take_pooled_text_layout();
        let layout_id = layout_plain_text(&state, self.clone(), window, cx);
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        text_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
        crate::fast::text::prepaint_text(text_layout, bounds, self.as_ref(), _window, _cx)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        text_layout: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        text_layout.paint(self.as_ref(), window, cx)
    }
}

/// Renders text with runs of different styles.
///
/// Callers are responsible for setting the correct style for each run.
/// For text with a uniform style, you can usually avoid calling this constructor
/// and just pass text directly.
pub struct StyledText {
    text: SharedString,
    runs: Option<Vec<TextRun>>,
    delayed_highlights: Option<Vec<(Range<usize>, HighlightStyle)>>,
    delayed_font_family_overrides: Option<Vec<(Range<usize>, SharedString)>>,
    layout: TextLayout,
}

impl StyledText {
    /// Construct a new styled text element from the given string.
    pub fn new(text: impl Into<SharedString>) -> Self {
        StyledText {
            text: text.into(),
            runs: None,
            delayed_highlights: None,
            delayed_font_family_overrides: None,
            layout: TextLayout::default(),
        }
    }

    /// Get the layout for this element. This can be used to map indices to pixels and vice versa.
    pub fn layout(&self) -> &TextLayout {
        &self.layout
    }

    /// Set the styling attributes for the given text, as well as
    /// as any ranges of text that have had their style customized.
    pub fn with_default_highlights(
        self,
        default_style: &TextStyle,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Self {
        debug_assert!(
            self.delayed_highlights.is_none(),
            "Can't use `with_default_highlights` and `with_highlights`"
        );
        let runs = Self::compute_runs(&self.text, default_style, highlights);
        self.with_runs(runs)
    }

    /// Set the styling attributes for the given text, as well as
    /// as any ranges of text that have had their style customized.
    pub fn with_highlights(
        mut self,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Self {
        debug_assert!(
            self.runs.is_none(),
            "Can't use `with_highlights` and `with_default_highlights`"
        );
        self.delayed_highlights = Some(
            highlights
                .into_iter()
                .inspect(|(run, _)| {
                    debug_assert!(self.text.is_char_boundary(run.start));
                    debug_assert!(self.text.is_char_boundary(run.end));
                })
                .collect::<Vec<_>>(),
        );
        self
    }

    fn compute_runs(
        text: &str,
        default_style: &TextStyle,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Vec<TextRun> {
        let mut runs = Vec::new();
        let mut ix = 0;
        for (range, highlight) in highlights {
            if ix < range.start {
                debug_assert!(text.is_char_boundary(range.start));
                runs.push(default_style.to_run(range.start - ix));
            }
            debug_assert!(text.is_char_boundary(range.end));
            runs.push(
                default_style
                    .clone()
                    .highlight(highlight)
                    .to_run(range.len()),
            );
            ix = range.end;
        }
        if ix < text.len() {
            runs.push(default_style.to_run(text.len() - ix));
        }
        runs
    }

    /// Override the font family for specific byte ranges of the text.
    ///
    /// This is resolved lazily at layout time, so the overrides are applied
    /// on top of the inherited text style from the parent element.
    /// Can be combined with [`with_highlights`](Self::with_highlights).
    ///
    /// The overrides must be sorted by range start and non-overlapping.
    /// Each override range must fall on character boundaries.
    pub fn with_font_family_overrides(
        mut self,
        overrides: impl IntoIterator<Item = (Range<usize>, SharedString)>,
    ) -> Self {
        self.delayed_font_family_overrides = Some(
            overrides
                .into_iter()
                .inspect(|(range, _)| {
                    debug_assert!(self.text.is_char_boundary(range.start));
                    debug_assert!(self.text.is_char_boundary(range.end));
                })
                .collect(),
        );
        self
    }

    fn apply_font_family_overrides(
        runs: &mut [TextRun],
        overrides: &[(Range<usize>, SharedString)],
    ) {
        let mut byte_offset = 0;
        let mut override_idx = 0;
        for run in runs.iter_mut() {
            let run_end = byte_offset + run.len;
            while override_idx < overrides.len() && overrides[override_idx].0.end <= byte_offset {
                override_idx += 1;
            }
            if override_idx < overrides.len() {
                let (ref range, ref family) = overrides[override_idx];
                if byte_offset >= range.start && run_end <= range.end {
                    run.font.family = family.clone();
                }
            }
            byte_offset = run_end;
        }
    }

    /// Set the text runs for this piece of text.
    pub fn with_runs(mut self, runs: Vec<TextRun>) -> Self {
        let mut text = &*self.text;
        for run in &runs {
            text = text.get(run.len..).unwrap_or_else(|| {
                #[cfg(debug_assertions)]
                panic!("invalid text run. Text: '{text}', run: {run:?}");
                #[cfg(not(debug_assertions))]
                panic!("invalid text run");
            });
        }
        assert!(text.is_empty(), "invalid text run");
        self.runs = Some(runs);
        self
    }
}

impl Element for StyledText {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let font_family_overrides = self.delayed_font_family_overrides.take();
        let mut runs = self.runs.take().or_else(|| {
            self.delayed_highlights.take().map(|delayed_highlights| {
                Self::compute_runs(
                    &self.text,
                    &crate::fast::text_style::text_style(window),
                    delayed_highlights,
                )
            })
        });

        if let Some(ref overrides) = font_family_overrides {
            let runs = runs.get_or_insert_with(|| {
                vec![crate::fast::text_style::text_style(window).to_run(self.text.len())]
            });
            Self::apply_font_family_overrides(runs, overrides);
        }

        let layout_id = self.layout.layout(self.text.clone(), runs, window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
        crate::fast::text::prepaint_text(&self.layout, bounds, &self.text, _window, _cx)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.layout.paint(&self.text, window, cx)
    }
}

/// The Layout for TextElement. This can be used to map indices to pixels and vice versa.
#[derive(Default, Clone)]
pub struct TextLayout(pub(crate) Rc<RefCell<Option<TextLayoutInner>>>);

#[derive(Clone, Copy)]
enum TextPaintPass {
    All,
    Background,
    Foreground,
}

pub(crate) struct TextLayoutInner {
    pub(crate) len: usize,
    pub(crate) lines: SmallVec<[WrappedLine; 1]>,
    pub(crate) line_height: Pixels,
    pub(crate) wrap_width: Option<Pixels>,
    pub(crate) truncate_width: Option<Pixels>,
    pub(crate) size: Option<Size<Pixels>>,
    pub(crate) bounds: Option<Bounds<Pixels>>,
}

impl TextLayout {
    fn layout(
        &self,
        text: SharedString,
        runs: Option<Vec<TextRun>>,
        window: &mut Window,
        fast_cx: &mut App,
    ) -> LayoutId {
        crate::fast::text::layout_text(self, text, runs, window, fast_cx)
    }

    fn paint(&self, text: &str, window: &mut Window, cx: &mut App) {
        if !crate::fast::text::paintable(self, text) {
            return;
        }
        self.paint_lines(TextPaintPass::All, window, cx)
            .with_context(|| format!("failed to paint {text}"))
            .unwrap();
    }

    /// Paints the backgrounds of the text runs without the glyphs, so that callers can paint
    /// content, such as highlights, between the backgrounds and the text. Follow it with
    /// [`Self::paint_foreground`] to paint the glyphs.
    pub fn paint_background(&self, window: &mut Window, cx: &mut App) -> anyhow::Result<()> {
        self.paint_lines(TextPaintPass::Background, window, cx)
    }

    /// Paints the glyphs and decorations of the text without the run backgrounds.
    pub fn paint_foreground(&self, window: &mut Window, cx: &mut App) -> anyhow::Result<()> {
        self.paint_lines(TextPaintPass::Foreground, window, cx)
    }

    fn paint_lines(
        &self,
        pass: TextPaintPass,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<()> {
        let element_state = self.0.borrow();
        let element_state = element_state
            .as_ref()
            .context("measurement has not been performed")?;
        let bounds = element_state
            .bounds
            .context("prepaint has not been performed")?;

        let line_height = element_state.line_height;
        let mut line_origin = bounds.origin;
        let text_style = crate::fast::text_style::text_paint_style(window);
        let paint_bg = matches!(pass, TextPaintPass::All | TextPaintPass::Background);
        let paint_fg = matches!(pass, TextPaintPass::All | TextPaintPass::Foreground);
        for line in &element_state.lines {
            if paint_bg
                && line
                    .decoration_runs
                    .iter()
                    .any(|run| run.background_color.is_some())
            {
                line.paint_background(
                    line_origin,
                    line_height,
                    text_style.text_align,
                    Some(bounds),
                    window,
                    cx,
                )
                .log_err();
            }
            if paint_fg {
                paint_wrapped_line_cached(
                    line,
                    line_origin,
                    line_height,
                    text_style.text_align,
                    Some(bounds),
                    window,
                    cx,
                )
                .log_err();
            }
            line_origin.y += line.size(line_height).height;
        }
        Ok(())
    }

    /// Get the byte index into the input of the pixel position.
    pub fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        let element_state = self.0.borrow();
        let element_state = element_state
            .as_ref()
            .expect("measurement has not been performed");
        let bounds = element_state
            .bounds
            .expect("prepaint has not been performed");

        if position.y < bounds.top() {
            return Err(0);
        }

        let line_height = element_state.line_height;
        let mut line_origin = bounds.origin;
        let mut line_start_ix = 0;
        for line in &element_state.lines {
            let line_bottom = line_origin.y + line.size(line_height).height;
            if position.y > line_bottom {
                line_origin.y = line_bottom;
                line_start_ix += line.len() + 1;
            } else {
                let position_within_line = position - line_origin;
                match line.index_for_position(position_within_line, line_height) {
                    Ok(index_within_line) => return Ok(line_start_ix + index_within_line),
                    Err(index_within_line) => return Err(line_start_ix + index_within_line),
                }
            }
        }

        Err(line_start_ix.saturating_sub(1))
    }

    /// Get the pixel position for the given byte index.
    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        let element_state = self.0.borrow();
        let element_state = element_state
            .as_ref()
            .expect("measurement has not been performed");
        let bounds = element_state
            .bounds
            .expect("prepaint has not been performed");
        let line_height = element_state.line_height;

        let mut line_origin = bounds.origin;
        let mut line_start_ix = 0;

        for line in &element_state.lines {
            let line_end_ix = line_start_ix + line.len();
            if index < line_start_ix {
                break;
            } else if index > line_end_ix {
                line_origin.y += line.size(line_height).height;
                line_start_ix = line_end_ix + 1;
                continue;
            } else {
                let ix_within_line = index - line_start_ix;
                return Some(line_origin + line.position_for_index(ix_within_line, line_height)?);
            }
        }

        None
    }

    /// Retrieve the layout for the line containing the given byte index.
    pub fn line_layout_for_index(&self, index: usize) -> Option<Arc<WrappedLineLayout>> {
        let element_state = self.0.borrow();
        let element_state = element_state
            .as_ref()
            .expect("measurement has not been performed");
        let mut line_start_ix = 0;

        for line in &element_state.lines {
            let line_end_ix = line_start_ix + line.len();
            if index < line_start_ix {
                break;
            } else if index > line_end_ix {
                line_start_ix = line_end_ix + 1;
                continue;
            } else {
                return Some(line.layout.clone());
            }
        }

        None
    }

    /// Retrieve all line layouts in source order.
    pub fn line_layouts(&self) -> SmallVec<[Arc<WrappedLineLayout>; 1]> {
        self.0
            .borrow()
            .as_ref()
            .expect("measurement has not been performed")
            .lines
            .iter()
            .map(|line| line.layout.clone())
            .collect()
    }

    /// The bounds of this layout.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().as_ref().unwrap().bounds.unwrap()
    }

    /// The line height for this layout.
    pub fn line_height(&self) -> Pixels {
        self.0.borrow().as_ref().unwrap().line_height
    }

    /// The UTF-8 length of the underlying text.
    pub fn len(&self) -> usize {
        self.0.borrow().as_ref().unwrap().len
    }

    /// The text for this layout.
    pub fn text(&self) -> String {
        self.0
            .borrow()
            .as_ref()
            .unwrap()
            .lines
            .iter()
            .map(|s| &s.text)
            .join("\n")
    }

    /// The text for this layout (with soft-wraps as newlines)
    pub fn wrapped_text(&self) -> String {
        let mut accumulator = String::new();

        for wrapped in self.0.borrow().as_ref().unwrap().lines.iter() {
            let mut seen = 0;
            for boundary in wrapped.layout.wrap_boundaries.iter() {
                let index = wrapped.layout.unwrapped_layout.runs[boundary.run_ix].glyphs
                    [boundary.glyph_ix]
                    .index;

                accumulator.push_str(&wrapped.text[seen..index]);
                accumulator.push('\n');
                seen = index;
            }
            accumulator.push_str(&wrapped.text[seen..]);
            accumulator.push('\n');
        }
        accumulator.pop();
        accumulator
    }
}

const MAX_POOLED_TEXT_LAYOUTS: usize = 32;
const MIN_INC_TEXT_LEN: usize = 16;
const MIN_INC_PREFIX_LEN: usize = 8;
const ASCII_FIRST: u8 = 0x20;
const ASCII_LAST: u8 = 0x7e;
const ASCII_COUNT: usize = (ASCII_LAST - ASCII_FIRST + 1) as usize;
const INC_CHECKED_FIRST: u32 = 2;
const INC_CHECKED_EVERY: u64 = 256;
const INC_TOLERANCE: f32 = 1e-3;
const SEEN_ONCE_LEN: usize = 64;

thread_local! {
    static TEXT_LAYOUT_POOL: RefCell<Vec<TextLayout>> = const { RefCell::new(Vec::new()) };
    static ASCII_SHAPER: RefCell<AsciiShaper> = RefCell::new(AsciiShaper::default());
    static ASCII_ATLAS_CACHE: RefCell<AsciiAtlasCache> = RefCell::new(AsciiAtlasCache::default());
}

#[inline]
fn take_pooled_text_layout() -> TextLayout {
    TEXT_LAYOUT_POOL
        .with(|pool| pool.borrow_mut().pop())
        .unwrap_or_else(crate::fast::text::plain_text_layout)
}

#[inline]
fn recycle_text_layout(layout: TextLayout) {
    if Rc::strong_count(&layout.0) == 1 {
        layout.0.borrow_mut().take();
        let _ = TEXT_LAYOUT_POOL.try_with(|pool| {
            let mut pool = pool.borrow_mut();
            if pool.len() < MAX_POOLED_TEXT_LAYOUTS {
                pool.push(layout);
            }
        });
    }
}

#[inline]
fn same_plain_font(a: &TextStyle, b: &TextStyle) -> bool {
    a.font_family == b.font_family
        && a.font_features == b.font_features
        && a.font_fallbacks == b.font_fallbacks
        && a.font_weight == b.font_weight
        && a.font_style == b.font_style
}

#[inline]
fn plain_decoration(
    style: &TextStyle,
) -> (
    Hsla,
    Option<Hsla>,
    Option<UnderlineStyle>,
    Option<StrikethroughStyle>,
) {
    (
        style.color,
        style.background_color,
        style.underline,
        style.strikethrough,
    )
}

#[inline]
fn is_safe_ascii_wrap(bytes: &[u8]) -> bool {
    let mut prev_space = false;
    for &b in bytes {
        match b {
            b' ' => {
                prev_space = true;
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' => {
                prev_space = false;
            }
            b'.' | b',' | b':' | b';' => {
                if prev_space {
                    return false;
                }
                prev_space = false;
            }
            _ => return false,
        }
    }
    true
}

#[inline]
fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    let limit = a.len().min(b.len());
    let mut i = 0;
    while i + 8 <= limit {
        let wa = u64::from_ne_bytes(a[i..i + 8].try_into().unwrap());
        let wb = u64::from_ne_bytes(b[i..i + 8].try_into().unwrap());
        if wa != wb {
            break;
        }
        i += 8;
    }
    while i < limit && a[i] == b[i] {
        i += 1;
    }
    i
}

struct PlainTextMeasureInputs {
    text: SharedString,
    text_style: Rc<TextStyle>,
    font_size: Pixels,
    line_height: Pixels,
    font_generation: usize,
    layout: RefCell<Option<TextLayout>>,
    prev_hint: RefCell<Option<WrappedLine>>,
}

impl Drop for PlainTextMeasureInputs {
    fn drop(&mut self) {
        if let Some(layout) = self.layout.get_mut().take() {
            recycle_text_layout(layout);
        }
    }
}

impl PlainTextMeasureInputs {
    fn same_shaping_style(&self, other: &Self) -> bool {
        if !(self.font_generation == other.font_generation
            && self.font_size == other.font_size
            && self.line_height == other.line_height)
        {
            return false;
        }
        if Rc::ptr_eq(&self.text_style, &other.text_style) {
            return true;
        }
        self.text_style.white_space == other.text_style.white_space
            && self.text_style.line_clamp == other.text_style.line_clamp
            && self.text_style.text_overflow == other.text_style.text_overflow
            && same_plain_font(&self.text_style, &other.text_style)
    }

    fn shapes_as(&self, other: &Self) -> bool {
        let same_text = (self.text.as_ptr() == other.text.as_ptr()
            && self.text.len() == other.text.len())
            || self.text == other.text;
        if !(same_text
            && self.font_generation == other.font_generation
            && self.font_size == other.font_size
            && self.line_height == other.line_height)
        {
            return false;
        }
        if Rc::ptr_eq(&self.text_style, &other.text_style) {
            return true;
        }
        if !(self.text_style.white_space == other.text_style.white_space
            && self.text_style.line_clamp == other.text_style.line_clamp
            && self.text_style.text_overflow == other.text_style.text_overflow)
        {
            return false;
        }
        self.text.is_empty() || same_plain_font(&self.text_style, &other.text_style)
    }

    fn decorated_as(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.text_style, &other.text_style)
            || self.text.is_empty()
            || plain_decoration(&self.text_style) == plain_decoration(&other.text_style)
    }
}

fn copy_text_layout_inner(inner: &TextLayoutInner) -> TextLayoutInner {
    TextLayoutInner {
        len: inner.len,
        lines: inner
            .lines
            .iter()
            .map(|line| WrappedLine {
                layout: line.layout.clone(),
                text: line.text.clone(),
                decoration_runs: line.decoration_runs.clone(),
            })
            .collect(),
        line_height: inner.line_height,
        wrap_width: inner.wrap_width,
        truncate_width: inner.truncate_width,
        size: inner.size,
        bounds: None,
    }
}

fn carry_plain_measurement(layout: &TextLayout) -> Option<TextLayoutInner> {
    if Rc::strong_count(&layout.0) == 1 {
        let mut inner = layout.0.borrow_mut().take()?;
        inner.bounds = None;
        Some(inner)
    } else {
        layout.0.borrow().as_ref().map(copy_text_layout_inner)
    }
}

fn layout_plain_text(
    layout: &TextLayout,
    text: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> LayoutId {
    let text_style = crate::fast::text_style::text_style(window);
    if text_style.text_overflow.is_some() {
        return crate::fast::text::layout_text(layout, text, None, window, cx);
    }
    let font_size = text_style.font_size.to_pixels(window.current_rem_size());
    let line_height = window.pixel_snap(
        text_style
            .line_height
            .to_pixels(font_size.into(), window.current_rem_size()),
    );
    let inputs = PlainTextMeasureInputs {
        text,
        text_style,
        font_size,
        line_height,
        font_generation: window.text_system().font_generation(),
        layout: RefCell::new(Some(layout.clone())),
        prev_hint: RefCell::new(None),
    };
    window.request_carried_measured_layout(
        inputs,
        adopt_plain_text,
        forget_plain_text,
        measure_plain_text,
        cx,
    )
}

fn adopt_plain_text(
    inputs: &PlainTextMeasureInputs,
    previous: &dyn Any,
) -> crate::fast::layout::Adopted {
    use crate::fast::layout::Adopted;
    let Some(previous) = previous.downcast_ref::<PlainTextMeasureInputs>() else {
        return Adopted::No;
    };
    if previous.shapes_as(inputs) {
        let recolored = !previous.decorated_as(inputs);
        let prev_layout_guard = previous.layout.borrow();
        let Some(prev_layout) = prev_layout_guard.as_ref() else {
            return Adopted::No;
        };
        let Some(mut inner) = carry_plain_measurement(prev_layout) else {
            return Adopted::No;
        };
        drop(prev_layout_guard);
        if recolored {
            let curr_layout_guard = inputs.layout.borrow();
            let Some(curr_layout) = curr_layout_guard.as_ref() else {
                return Adopted::No;
            };
            let run = inputs.text_style.to_run(inputs.text.len());
            crate::fast::text::update_decoration_runs(&mut inner.lines, std::slice::from_ref(&run));
            *curr_layout.0.borrow_mut() = Some(inner);
            Adopted::Measurement
        } else {
            let Some(curr_layout) = inputs.layout.borrow_mut().take() else {
                return Adopted::No;
            };
            *curr_layout.0.borrow_mut() = Some(inner);
            let replaced = previous.layout.replace(Some(curr_layout));
            if let Some(emptied) = replaced {
                recycle_text_layout(emptied);
            }
            Adopted::Node
        }
    } else {
        if inputs.text_style.white_space == WhiteSpace::Normal
            && previous.same_shaping_style(inputs)
            && previous.text.len() >= MIN_INC_TEXT_LEN
            && inputs.text.len() >= MIN_INC_TEXT_LEN
            && is_safe_ascii_wrap(inputs.text.as_bytes())
            && common_prefix_len(previous.text.as_bytes(), inputs.text.as_bytes())
                >= MIN_INC_PREFIX_LEN
        {
            let prev_layout_guard = previous.layout.borrow();
            if let Some(prev_layout) = prev_layout_guard.as_ref() {
                let candidate = if Rc::strong_count(&prev_layout.0) == 1 {
                    let mut inner_opt = prev_layout.0.borrow_mut();
                    if inner_opt
                        .as_ref()
                        .is_some_and(|inner| inner.lines.len() == 1)
                    {
                        inner_opt.take().and_then(|mut inner| inner.lines.pop())
                    } else {
                        None
                    }
                } else {
                    prev_layout.0.borrow().as_ref().and_then(|inner| {
                        if inner.lines.len() == 1 {
                            let line = &inner.lines[0];
                            Some(WrappedLine {
                                layout: line.layout.clone(),
                                text: line.text.clone(),
                                decoration_runs: line.decoration_runs.clone(),
                            })
                        } else {
                            None
                        }
                    })
                };
                if let Some(prev_line) = candidate {
                    *inputs.prev_hint.borrow_mut() = Some(prev_line);
                }
            }
        }
        Adopted::No
    }
}

fn forget_plain_text(inputs: &PlainTextMeasureInputs) {
    if let Some(layout) = inputs.layout.borrow().as_ref() {
        layout.0.borrow_mut().take();
    }
    inputs.prev_hint.borrow_mut().take();
}

#[derive(Clone, Copy)]
struct AsciiGlyphMetric {
    id: GlyphId,
    advance: f32,
}

struct AsciiFontMetrics {
    glyphs: [AsciiGlyphMetric; ASCII_COUNT],
    kerning: Box<[f32; ASCII_COUNT * ASCII_COUNT]>,
    ascent: Pixels,
    descent: Pixels,
    is_emoji: bool,
    checked: u32,
    lines: u64,
    disagreed: bool,
    digits_warmed: bool,
    lowercase_warmed: bool,
}

impl AsciiFontMetrics {
    fn new() -> Self {
        Self {
            glyphs: [AsciiGlyphMetric {
                id: GlyphId(0),
                advance: f32::NAN,
            }; ASCII_COUNT],
            kerning: Box::new([f32::NAN; ASCII_COUNT * ASCII_COUNT]),
            ascent: px(0.),
            descent: px(0.),
            is_emoji: false,
            checked: 0,
            lines: 0,
            disagreed: false,
            digits_warmed: false,
            lowercase_warmed: false,
        }
    }

    fn prewarm_kerning_seq(
        &mut self,
        seq: &str,
        platform: &dyn PlatformTextSystem,
        font_id: FontId,
        font_size: Pixels,
    ) {
        let bytes = seq.as_bytes();
        let layout = platform.layout_line(
            seq,
            font_size,
            &[FontRun {
                len: bytes.len(),
                font_id,
            }],
        );
        let [run] = layout.runs.as_slice() else {
            return;
        };
        if run.font_id != font_id || run.glyphs.len() != bytes.len() {
            return;
        }
        for (i, (&b, g)) in bytes.iter().zip(&run.glyphs).enumerate() {
            let slot = (b - ASCII_FIRST) as usize;
            if g.index != i || g.id != self.glyphs[slot].id || g.position.y != px(0.) {
                return;
            }
        }
        let last_slot = (bytes[bytes.len() - 1] - ASCII_FIRST) as usize;
        let expected_width =
            run.glyphs[bytes.len() - 1].position.x.0 + self.glyphs[last_slot].advance;
        if (layout.width.0 - expected_width).abs() > INC_TOLERANCE {
            return;
        }
        for i in 0..bytes.len() - 1 {
            let left = (bytes[i] - ASCII_FIRST) as usize;
            let right = (bytes[i + 1] - ASCII_FIRST) as usize;
            let kern = run.glyphs[i + 1].position.x.0
                - run.glyphs[i].position.x.0
                - self.glyphs[left].advance;
            if kern.is_finite() {
                self.kerning[left * ASCII_COUNT + right] = kern;
            }
        }
    }

    fn prewarm_digits(
        &mut self,
        platform: &dyn PlatformTextSystem,
        font_id: FontId,
        font_size: Pixels,
    ) {
        self.digits_warmed = true;
        const DIGITS_SEQ: &str = " 0 1 2 3 4 5 6 7 8 9 00102030405060708091121314151617181922324252627282933435363738394454647484955657585966768697787988990";
        let space_slot = (b' ' - ASCII_FIRST) as usize;
        if self
            .glyph(platform, space_slot, font_id, font_size)
            .is_none()
        {
            return;
        }
        for b in b'0'..=b'9' {
            if self
                .glyph(platform, (b - ASCII_FIRST) as usize, font_id, font_size)
                .is_none()
            {
                return;
            }
        }
        self.prewarm_kerning_seq(DIGITS_SEQ, platform, font_id, font_size);
    }

    fn prewarm_lowercase(
        &mut self,
        platform: &dyn PlatformTextSystem,
        font_id: FontId,
        font_size: Pixels,
    ) {
        self.lowercase_warmed = true;
        const LOWER_SEQ: &str = " abcdefghijklmnopqrstuvwxyza";
        let space_slot = (b' ' - ASCII_FIRST) as usize;
        if self
            .glyph(platform, space_slot, font_id, font_size)
            .is_none()
        {
            return;
        }
        for b in b'a'..=b'z' {
            if self
                .glyph(platform, (b - ASCII_FIRST) as usize, font_id, font_size)
                .is_none()
            {
                return;
            }
        }
        self.prewarm_kerning_seq(LOWER_SEQ, platform, font_id, font_size);
    }

    fn glyph(
        &mut self,
        platform: &dyn PlatformTextSystem,
        slot: usize,
        font_id: FontId,
        font_size: Pixels,
    ) -> Option<AsciiGlyphMetric> {
        let cached = self.glyphs[slot];
        if !cached.advance.is_nan() {
            return cached.advance.is_finite().then_some(cached);
        }
        let byte = ASCII_FIRST + slot as u8;
        let buf = [byte];
        let text = std::str::from_utf8(&buf).ok()?;
        let layout = platform.layout_line(text, font_size, &[FontRun { len: 1, font_id }]);
        let metric = match layout.runs.as_slice() {
            [run] if run.font_id == font_id => match run.glyphs.as_slice() {
                [shaped] if shaped.position == point(px(0.), px(0.)) && shaped.index == 0 => {
                    self.ascent = layout.ascent;
                    self.descent = layout.descent;
                    self.is_emoji = shaped.is_emoji;
                    Some(AsciiGlyphMetric {
                        id: shaped.id,
                        advance: layout.width.0,
                    })
                }
                _ => None,
            },
            _ => None,
        }
        .filter(|m| m.advance.is_finite());
        self.glyphs[slot] = metric.unwrap_or(AsciiGlyphMetric {
            id: GlyphId(0),
            advance: f32::INFINITY,
        });
        metric
    }

    fn kerning(
        &mut self,
        platform: &dyn PlatformTextSystem,
        left: usize,
        right: usize,
        font_id: FontId,
        font_size: Pixels,
    ) -> Option<f32> {
        let pair = left * ASCII_COUNT + right;
        let cached = self.kerning[pair];
        if !cached.is_nan() {
            return cached.is_finite().then_some(cached);
        }
        let left_glyph = self.glyph(platform, left, font_id, font_size)?;
        let right_glyph = self.glyph(platform, right, font_id, font_size)?;
        let buf = [ASCII_FIRST + left as u8, ASCII_FIRST + right as u8];
        let text = std::str::from_utf8(&buf).ok()?;
        let layout = platform.layout_line(text, font_size, &[FontRun { len: 2, font_id }]);
        let kern = match layout.runs.as_slice() {
            [run] if run.font_id == font_id => match run.glyphs.as_slice() {
                [first, second]
                    if first.id == left_glyph.id
                        && second.id == right_glyph.id
                        && first.index == 0
                        && second.index == 1
                        && first.position == point(px(0.), px(0.))
                        && second.position.y == px(0.) =>
                {
                    let kern = second.position.x.0 - left_glyph.advance;
                    let width = second.position.x.0 + right_glyph.advance;
                    ((layout.width.0 - width).abs() <= INC_TOLERANCE).then_some(kern)
                }
                _ => None,
            },
            _ => None,
        }
        .filter(|v| v.is_finite());
        self.kerning[pair] = kern.unwrap_or(f32::INFINITY);
        kern
    }
}

struct ResolvedAsciiFont {
    ts_id: u64,
    font_gen: usize,
    style: Rc<TextStyle>,
    rem_bits: u32,
    scale_bits: u32,
    font_id: FontId,
    font_size: Pixels,
    line_height: Pixels,
    real_font: bool,
}

#[derive(Default)]
struct AsciiShaper {
    fonts: SmallVec<[((u64, usize, FontId, u32), AsciiFontMetrics); 8]>,
    resolved_fonts: SmallVec<[ResolvedAsciiFont; 8]>,
}

impl AsciiShaper {
    fn metrics_mut(&mut self, key: (u64, usize, FontId, u32)) -> &mut AsciiFontMetrics {
        if let Some(pos) = self.fonts.iter().position(|(k, _)| *k == key) {
            if pos > 0 {
                self.fonts.swap(0, pos);
            }
            return &mut self.fonts[0].1;
        }
        if self.fonts.len() >= 16 {
            self.fonts.pop();
        }
        self.fonts.insert(0, (key, AsciiFontMetrics::new()));
        &mut self.fonts[0].1
    }

    fn resolve_style(
        &mut self,
        text_style: &Rc<TextStyle>,
        window: &Window,
    ) -> (FontId, Pixels, Pixels, bool) {
        let ts = window.text_system();
        let ts_id = ts.id;
        let font_gen = ts.font_generation();
        let rem_size = window.current_rem_size();
        let scale_factor = window.scale_factor();
        let rem_bits = rem_size.0.to_bits();
        let scale_bits = scale_factor.to_bits();
        for entry in &self.resolved_fonts {
            if entry.ts_id == ts_id
                && entry.font_gen == font_gen
                && entry.rem_bits == rem_bits
                && entry.scale_bits == scale_bits
                && Rc::ptr_eq(&entry.style, text_style)
            {
                return (
                    entry.font_id,
                    entry.font_size,
                    entry.line_height,
                    entry.real_font,
                );
            }
        }
        let font_size = text_style.font_size.to_pixels(rem_size);
        let line_height =
            window.pixel_snap(text_style.line_height.to_pixels(font_size.into(), rem_size));
        let font = text_style.font();
        let font_id = ts.resolve_font(&font);
        let platform = &*ts.platform_text_system;
        let real_font =
            platform.glyph_for_char(font_id, 'A') != platform.glyph_for_char(font_id, 'B');
        if self.resolved_fonts.len() >= 8 {
            self.resolved_fonts.pop();
        }
        self.resolved_fonts.insert(
            0,
            ResolvedAsciiFont {
                ts_id,
                font_gen,
                style: text_style.clone(),
                rem_bits,
                scale_bits,
                font_id,
                font_size,
                line_height,
                real_font,
            },
        );
        (font_id, font_size, line_height, real_font)
    }
}

fn line_layouts_agree(ours: &LineLayout, theirs: &LineLayout) -> bool {
    let close = |a: Pixels, b: Pixels| (a.0 - b.0).abs() <= INC_TOLERANCE;
    ours.len == theirs.len
        && ours.font_size == theirs.font_size
        && close(ours.width, theirs.width)
        && ours.ascent == theirs.ascent
        && ours.descent == theirs.descent
        && ours.runs.len() == theirs.runs.len()
        && ours.runs.iter().zip(&theirs.runs).all(|(a, b)| {
            a.font_id == b.font_id
                && a.glyphs.len() == b.glyphs.len()
                && a.glyphs.iter().zip(&b.glyphs).all(|(ga, gb)| {
                    ga.id == gb.id
                        && ga.index == gb.index
                        && ga.is_emoji == gb.is_emoji
                        && close(ga.position.x, gb.position.x)
                        && close(ga.position.y, gb.position.y)
                })
        })
}

fn compute_ascii_wrap_boundaries(
    bytes: &[u8],
    glyphs: &[ShapedGlyph],
    total_width: Pixels,
    wrap_width: Pixels,
    max_lines: Option<usize>,
    boundaries: &mut SmallVec<[WrapBoundary; 1]>,
) {
    boundaries.clear();
    if total_width <= wrap_width || max_lines.is_some_and(|count| count <= 1) {
        return;
    }
    let mut last_candidate_ix: Option<usize> = None;
    let mut last_candidate_x = px(0.);
    let mut last_boundary_ix = 0usize;
    let mut last_boundary_x = px(0.);
    let mut in_word = false;
    let mut prev_was_space = false;
    let n = glyphs.len();
    for i in 0..n {
        let byte = bytes[i];
        let x = glyphs[i].position.x;
        if byte == b' ' {
            prev_was_space = true;
        } else {
            if prev_was_space && in_word {
                last_candidate_ix = Some(i);
                last_candidate_x = x;
            }
            in_word = true;
            prev_was_space = false;
        }
        let next_x = if i + 1 < n {
            glyphs[i + 1].position.x
        } else {
            total_width
        };
        if next_x - last_boundary_x > wrap_width && i > last_boundary_ix {
            if let Some(max_lines) = max_lines
                && boundaries.len() >= max_lines.saturating_sub(1)
            {
                break;
            }
            if let Some(cand_ix) = last_candidate_ix.take() {
                last_boundary_ix = cand_ix;
                last_boundary_x = last_candidate_x;
            } else {
                last_boundary_ix = i;
                last_boundary_x = x;
            }
            boundaries.push(WrapBoundary {
                run_ix: 0,
                glyph_ix: last_boundary_ix,
            });
        }
    }
}

fn incremental_shape_and_wrap(
    mut prev_line: WrappedLine,
    new_text: &SharedString,
    font_size: Pixels,
    wrap_width: Option<Pixels>,
    max_lines: Option<usize>,
    text_style: &TextStyle,
    window: &Window,
) -> Option<WrappedLine> {
    let new_bytes = new_text.as_bytes();
    let prev_bytes = prev_line.text.as_bytes();
    let prefix = common_prefix_len(prev_bytes, new_bytes);
    if prefix < MIN_INC_PREFIX_LEN || !is_safe_ascii_wrap(new_bytes) {
        return None;
    }
    let (font_id, start_x, ascent, descent) = {
        let prev_unwrapped = &prev_line.layout.unwrapped_layout;
        if prev_unwrapped.font_size != font_size || prev_unwrapped.runs.len() != 1 {
            return None;
        }
        let prev_run = &prev_unwrapped.runs[0];
        if prev_run.glyphs.len() != prev_bytes.len() || prev_unwrapped.len != prev_bytes.len() {
            return None;
        }
        if prefix > prev_run.glyphs.len() {
            return None;
        }
        if prev_run.glyphs[prefix - 1].index != prefix - 1
            || prev_run.glyphs[0].index != 0
            || prev_run.glyphs[prefix - 1].position.y.0 != 0.0
        {
            return None;
        }
        (
            prev_run.font_id,
            prev_run.glyphs[prefix - 1].position.x.0,
            prev_unwrapped.ascent,
            prev_unwrapped.descent,
        )
    };
    let ts = window.text_system();
    let ts_id = ts.id;
    let font_gen = ts.font_generation();
    let platform = &*ts.platform_text_system;

    let shaped_ok = ASCII_SHAPER.with(|cell| {
        let mut shaper = cell.borrow_mut();
        let metrics = shaper.metrics_mut((ts_id, font_gen, font_id, font_size.0.to_bits()));
        if metrics.disagreed {
            return None;
        }
        if !metrics.digits_warmed {
            metrics.prewarm_digits(platform, font_id, font_size);
        }
        if !metrics.lowercase_warmed {
            metrics.prewarm_lowercase(platform, font_id, font_size);
        }
        let prev_last_slot = (new_bytes[prefix - 1] - ASCII_FIRST) as usize;
        let mut prev_glyph_metric = metrics.glyph(platform, prev_last_slot, font_id, font_size)?;
        let mut prev_slot = prev_last_slot;
        let mut cur_x = start_x;
        let is_emoji = metrics.is_emoji;
        let mut tail_glyphs = SmallVec::<[ShapedGlyph; 16]>::new();
        for (idx, &b) in new_bytes.iter().enumerate().skip(prefix) {
            let slot = (b - ASCII_FIRST) as usize;
            let gm = metrics.glyph(platform, slot, font_id, font_size)?;
            let kern = metrics.kerning(platform, prev_slot, slot, font_id, font_size)?;
            cur_x += prev_glyph_metric.advance + kern;
            tail_glyphs.push(ShapedGlyph {
                id: gm.id,
                position: point(px(cur_x), px(0.)),
                index: idx,
                is_emoji,
            });
            prev_slot = slot;
            prev_glyph_metric = gm;
        }
        let new_width = px(cur_x + prev_glyph_metric.advance);
        let need_check = metrics.checked < INC_CHECKED_FIRST
            || (metrics.lines + 1).is_multiple_of(INC_CHECKED_EVERY);

        let mut reused_wrapped = Arc::get_mut(&mut prev_line.layout).is_some();
        if reused_wrapped {
            let w_mut = Arc::get_mut(&mut prev_line.layout).unwrap();
            if let Some(u_mut) = Arc::get_mut(&mut w_mut.unwrapped_layout) {
                let glyphs = &mut u_mut.runs[0].glyphs;
                glyphs.truncate(prefix);
                glyphs.extend_from_slice(&tail_glyphs);
                u_mut.width = new_width;
                u_mut.len = new_bytes.len();
                if need_check {
                    let theirs = platform.layout_line(
                        new_text.as_ref(),
                        font_size,
                        &[FontRun {
                            len: new_bytes.len(),
                            font_id,
                        }],
                    );
                    if !line_layouts_agree(u_mut, &theirs) {
                        metrics.disagreed = true;
                        return None;
                    } else {
                        metrics.checked = metrics.checked.saturating_add(1);
                    }
                }
                metrics.lines += 1;
                w_mut.wrap_width = wrap_width;
                if let Some(ww) = wrap_width {
                    compute_ascii_wrap_boundaries(
                        new_bytes,
                        &w_mut.unwrapped_layout.runs[0].glyphs,
                        w_mut.unwrapped_layout.width,
                        ww,
                        max_lines,
                        &mut w_mut.wrap_boundaries,
                    );
                } else {
                    w_mut.wrap_boundaries.clear();
                }
            } else {
                reused_wrapped = false;
            }
        }
        if !reused_wrapped {
            let mut glyphs = Vec::with_capacity(new_bytes.len().max(256));
            glyphs.extend_from_slice(&prev_line.layout.unwrapped_layout.runs[0].glyphs[..prefix]);
            glyphs.extend_from_slice(&tail_glyphs);
            let line_layout = LineLayout {
                font_size,
                width: new_width,
                ascent,
                descent,
                runs: vec![ShapedRun { font_id, glyphs }],
                len: new_bytes.len(),
            };
            if need_check {
                let theirs = platform.layout_line(
                    new_text.as_ref(),
                    font_size,
                    &[FontRun {
                        len: new_bytes.len(),
                        font_id,
                    }],
                );
                if !line_layouts_agree(&line_layout, &theirs) {
                    metrics.disagreed = true;
                    return None;
                } else {
                    metrics.checked = metrics.checked.saturating_add(1);
                }
            }
            metrics.lines += 1;
            let mut wrap_boundaries = SmallVec::new();
            if let Some(ww) = wrap_width {
                compute_ascii_wrap_boundaries(
                    new_bytes,
                    &line_layout.runs[0].glyphs,
                    line_layout.width,
                    ww,
                    max_lines,
                    &mut wrap_boundaries,
                );
            }
            prev_line.layout = Arc::new(WrappedLineLayout {
                unwrapped_layout: Arc::new(line_layout),
                wrap_boundaries,
                wrap_width,
            });
        }
        prev_line.text = new_text.clone();
        prev_line.decoration_runs.clear();
        prev_line.decoration_runs.push(DecorationRun {
            len: new_bytes.len() as u32,
            color: text_style.color,
            background_color: text_style.background_color,
            underline: text_style.underline,
            strikethrough: text_style.strikethrough,
        });
        Some(prev_line)
    });
    shaped_ok
}

fn measure_plain_text(
    inputs: &PlainTextMeasureInputs,
    known_dimensions: Size<Option<Pixels>>,
    available_space: Size<AvailableSpace>,
    window: &mut Window,
    _cx: &mut App,
) -> Size<Pixels> {
    let layout_guard = inputs.layout.borrow();
    let Some(layout) = layout_guard.as_ref() else {
        return Size::default();
    };
    let text_style = &inputs.text_style;
    let font_size = inputs.font_size;
    let line_height = inputs.line_height;
    let wrap_width = if text_style.white_space == WhiteSpace::Normal {
        known_dimensions.width.or(match available_space.width {
            AvailableSpace::Definite(x) => Some(x),
            _ => None,
        })
    } else {
        None
    };

    if let Some(text_layout) = layout.0.borrow().as_ref()
        && let Some(size) = text_layout.size
        && (wrap_width == text_layout.wrap_width
            || (wrap_width.is_none()
                && text_layout
                    .lines
                    .iter()
                    .all(|line| line.wrap_boundaries.is_empty()))
            || (text_layout.wrap_width.is_none() && wrap_width.is_some_and(|ww| size.width <= ww)))
        && text_layout.truncate_width.is_none()
    {
        return size;
    }

    if text_style.white_space == WhiteSpace::Normal
        && let Some(prev_line) = inputs.prev_hint.borrow_mut().take()
        && let Some(wrapped) = incremental_shape_and_wrap(
            prev_line,
            &inputs.text,
            font_size,
            wrap_width,
            text_style.line_clamp,
            text_style,
            window,
        )
    {
        let line_size = wrapped.size(line_height);
        let size = Size {
            width: line_size.width.ceil(),
            height: line_size.height,
        };
        layout.0.borrow_mut().replace(TextLayoutInner {
            lines: smallvec![wrapped],
            len: inputs.text.len(),
            line_height,
            wrap_width,
            truncate_width: None,
            size: Some(size),
            bounds: None,
        });
        return size;
    }

    let run = text_style.to_run(inputs.text.len());
    let measured = window
        .text_system()
        .shape_text(
            inputs.text.clone(),
            font_size,
            std::slice::from_ref(&run),
            wrap_width,
            text_style.line_clamp,
        )
        .log_err();
    let Some(lines) = measured else {
        layout.0.borrow_mut().replace(TextLayoutInner {
            lines: Default::default(),
            len: 0,
            line_height,
            wrap_width,
            truncate_width: None,
            size: Some(Size::default()),
            bounds: None,
        });
        return Size::default();
    };
    let mut size: Size<Pixels> = Size::default();
    for line in &lines {
        let line_size = line.size(line_height);
        size.height += line_size.height;
        size.width = size.width.max(line_size.width).ceil();
    }
    layout.0.borrow_mut().replace(TextLayoutInner {
        lines,
        len: inputs.text.len(),
        line_height,
        wrap_width,
        truncate_width: None,
        size: Some(size),
        bounds: None,
    });
    size
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct AsciiAtlasKey {
    atlas_id: u64,
    epoch: (u64, u64),
    font_id: FontId,
    font_size_bits: u32,
    scale_bits: u32,
    dilation: u8,
}

#[derive(Clone, Copy)]
struct AsciiAtlasSlot {
    glyph_id: GlyphId,
    occupied: bool,
    raster_origin: Point<ScaledPixels>,
    tile: Option<AtlasTile>,
}

impl Default for AsciiAtlasSlot {
    fn default() -> Self {
        Self {
            glyph_id: GlyphId(0),
            occupied: false,
            raster_origin: Point::default(),
            tile: None,
        }
    }
}

struct AsciiAtlasTable {
    key: AsciiAtlasKey,
    slots: Box<[AsciiAtlasSlot; ASCII_COUNT * 4]>,
}

#[derive(Default)]
struct AsciiAtlasCache {
    tables: SmallVec<[AsciiAtlasTable; 4]>,
    scratch_glyphs: Vec<CachedGlyph>,
    epoch_state: Option<FrameEpochState>,
}

impl AsciiAtlasCache {
    fn table_index(&mut self, key: AsciiAtlasKey) -> usize {
        for (i, table) in self.tables.iter().enumerate() {
            if table.key == key {
                return i;
            }
        }
        if self.tables.len() >= 4 {
            self.tables[0].key = key;
            for slot in self.tables[0].slots.iter_mut() {
                slot.occupied = false;
            }
            return 0;
        }
        let idx = self.tables.len();
        self.tables.push(AsciiAtlasTable {
            key,
            slots: Box::new([AsciiAtlasSlot::default(); ASCII_COUNT * 4]),
        });
        idx
    }

    #[inline]
    fn frame_state(
        &mut self,
        window: &Window,
        atlas_id: u64,
        logical_mask: Bounds<Pixels>,
        scale_bits: u32,
    ) -> ((u64, u64), bool, ContentMask<ScaledPixels>) {
        let window_id = window.handle.window_id();
        let frame = window.fast_layers.frame;
        let ops = &window.next_frame.scene.paint_operations;
        let ops_ptr = ops.as_ptr() as usize;
        let ops_len = ops.len();
        if let Some(state) = &mut self.epoch_state
            && state.window_id == window_id
            && state.atlas_id == atlas_id
            && state.frame == frame
            && state.ops_ptr == ops_ptr
            && state.last_ops_len > 0
            && ops_len >= state.last_ops_len
        {
            if state.cached_logical_mask != logical_mask || state.cached_scale_bits != scale_bits {
                state.cached_logical_mask = logical_mask;
                state.cached_scale_bits = scale_bits;
                state.cached_snapped_mask = window.snapped_content_mask();
            }
            return (
                state.epoch,
                state.subpixel_supported,
                state.cached_snapped_mask,
            );
        }
        let epoch = window.scene_snapshot_epoch();
        let subpixel_supported = window.platform_window.is_subpixel_rendering_supported();
        let snapped_mask = window.snapped_content_mask();
        self.epoch_state = Some(FrameEpochState {
            window_id,
            atlas_id,
            frame,
            ops_ptr,
            last_ops_len: ops_len,
            epoch,
            subpixel_supported,
            cached_logical_mask: logical_mask,
            cached_scale_bits: scale_bits,
            cached_snapped_mask: snapped_mask,
        });
        (epoch, subpixel_supported, snapped_mask)
    }

    #[inline]
    fn note_ops_after(&mut self, window: &Window) {
        if let Some(state) = &mut self.epoch_state {
            let ops = &window.next_frame.scene.paint_operations;
            state.ops_ptr = ops.as_ptr() as usize;
            state.last_ops_len = ops.len();
        }
    }
}

const MAX_DIRECT_ASCII_LEN: usize = 64;

#[derive(Clone, Copy)]
pub(crate) struct DirectAsciiLayout {
    white_space: WhiteSpace,
    color: Hsla,
    font_id: FontId,
    font_size: Pixels,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
}

pub(crate) struct TextLeafLayout {
    raw: usize,
}

const _: () = assert!(mem::align_of::<RefCell<Option<TextLayoutInner>>>() >= 2);
const _: () = assert!(mem::size_of::<TextLeafLayout>() == mem::size_of::<usize>());

impl TextLeafLayout {
    pub(crate) const NONE: Self = Self { raw: 0 };

    #[inline(always)]
    fn standard(layout: TextLayout) -> Self {
        let raw = Rc::into_raw(layout.0) as usize;
        debug_assert!(raw != 0 && (raw & 1) == 0);
        Self { raw }
    }

    #[inline(always)]
    fn direct_ascii(index: u32) -> Self {
        Self {
            raw: ((index as usize) << 1) | 1,
        }
    }
}

impl Drop for TextLeafLayout {
    #[inline(always)]
    fn drop(&mut self) {
        let raw = self.raw;
        if raw != 0 && (raw & 1) == 0 {
            let layout =
                TextLayout(unsafe { Rc::from_raw(raw as *const RefCell<Option<TextLayoutInner>>) });
            recycle_text_layout(layout);
        }
    }
}

#[derive(Clone)]
pub(crate) struct DirectAsciiMeasureInputs {
    pub(crate) text: SharedString,
    pub(crate) text_style: Rc<TextStyle>,
    pub(crate) font_id: FontId,
    pub(crate) font_size: Pixels,
    pub(crate) line_height: Pixels,
    pub(crate) font_generation: usize,
}

#[inline]
fn is_printable_ascii(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= MAX_DIRECT_ASCII_LEN
        && bytes
            .iter()
            .all(|&b| (ASCII_FIRST..=ASCII_LAST).contains(&b))
}

fn shape_ascii_into_stack(
    text: &str,
    font_id: FontId,
    font_size: Pixels,
    window: &Window,
    validate: bool,
    x_positions: &mut [f32; MAX_DIRECT_ASCII_LEN],
    glyph_ids: &mut [GlyphId; MAX_DIRECT_ASCII_LEN],
) -> Option<(Pixels, Pixels, Pixels)> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if len == 0 || len > MAX_DIRECT_ASCII_LEN {
        return None;
    }
    let ts = window.text_system();
    let ts_id = ts.id;
    let font_gen = ts.font_generation();
    let platform = &*ts.platform_text_system;
    ASCII_SHAPER.with(|cell| {
        let mut shaper = cell.borrow_mut();
        let metrics = shaper.metrics_mut((ts_id, font_gen, font_id, font_size.0.to_bits()));
        if metrics.disagreed {
            return None;
        }
        if !metrics.digits_warmed {
            metrics.prewarm_digits(platform, font_id, font_size);
        }
        let first_slot = (bytes[0] - ASCII_FIRST) as usize;
        let mut prev_metric = metrics.glyph(platform, first_slot, font_id, font_size)?;
        if metrics.is_emoji {
            return None;
        }
        let mut prev_slot = first_slot;
        let mut cur_x = 0.0f32;
        x_positions[0] = 0.0;
        glyph_ids[0] = prev_metric.id;
        for (i, &b) in bytes.iter().enumerate().skip(1) {
            let slot = (b - ASCII_FIRST) as usize;
            let gm = metrics.glyph(platform, slot, font_id, font_size)?;
            let kern = metrics.kerning(platform, prev_slot, slot, font_id, font_size)?;
            cur_x += prev_metric.advance + kern;
            x_positions[i] = cur_x;
            glyph_ids[i] = gm.id;
            prev_slot = slot;
            prev_metric = gm;
        }
        let total_width = px(cur_x + prev_metric.advance);
        if validate {
            let need_check = metrics.checked < INC_CHECKED_FIRST
                || (metrics.lines + 1).is_multiple_of(INC_CHECKED_EVERY);
            if need_check {
                let theirs = platform.layout_line(text, font_size, &[FontRun { len, font_id }]);
                let close = |a: Pixels, b: Pixels| (a.0 - b.0).abs() <= INC_TOLERANCE;
                let agrees = theirs.len == len
                    && theirs.font_size == font_size
                    && close(total_width, theirs.width)
                    && metrics.ascent == theirs.ascent
                    && metrics.descent == theirs.descent
                    && theirs.runs.len() == 1
                    && theirs.runs[0].font_id == font_id
                    && theirs.runs[0].glyphs.len() == len
                    && theirs.runs[0].glyphs.iter().enumerate().all(|(i, g)| {
                        g.id == glyph_ids[i]
                            && g.index == i
                            && !g.is_emoji
                            && close(px(x_positions[i]), g.position.x)
                            && g.position.y.0.abs() <= INC_TOLERANCE
                    });
                if !agrees {
                    metrics.disagreed = true;
                    return None;
                }
                metrics.checked = metrics.checked.saturating_add(1);
            }
            metrics.lines += 1;
        }
        Some((total_width, metrics.ascent, metrics.descent))
    })
}

fn compute_ascii_wrap_indices(
    bytes: &[u8],
    x_positions: &[f32],
    total_width: Pixels,
    wrap_width: Pixels,
    boundaries: &mut SmallVec<[usize; 8]>,
) {
    boundaries.clear();
    if total_width <= wrap_width {
        return;
    }
    let mut last_candidate_ix: Option<usize> = None;
    let mut last_candidate_x = 0.0f32;
    let mut last_boundary_ix = 0usize;
    let mut last_boundary_x = 0.0f32;
    let mut in_word = false;
    let mut prev_was_space = false;
    let n = bytes.len();
    for i in 0..n {
        let byte = bytes[i];
        let x = x_positions[i];
        if byte == b' ' {
            prev_was_space = true;
        } else {
            if prev_was_space && in_word {
                last_candidate_ix = Some(i);
                last_candidate_x = x;
            }
            in_word = true;
            prev_was_space = false;
        }
        let next_x = if i + 1 < n {
            x_positions[i + 1]
        } else {
            total_width.0
        };
        if next_x - last_boundary_x > wrap_width.0 && i > last_boundary_ix {
            if let Some(cand_ix) = last_candidate_ix.take() {
                last_boundary_ix = cand_ix;
                last_boundary_x = last_candidate_x;
            } else {
                last_boundary_ix = i;
                last_boundary_x = x;
            }
            boundaries.push(last_boundary_ix);
        }
    }
}

#[inline]
pub(crate) fn direct_ascii_fields_match(
    text: &SharedString,
    white_space: WhiteSpace,
    font_id: FontId,
    font_size: Pixels,
    line_height: Pixels,
    font_generation: usize,
    previous: &DirectAsciiMeasureInputs,
) -> bool {
    let same_text = (text.as_ptr() == previous.text.as_ptr() && text.len() == previous.text.len())
        || text == &previous.text;
    same_text
        && font_generation == previous.font_generation
        && font_id == previous.font_id
        && font_size == previous.font_size
        && line_height == previous.line_height
        && white_space == previous.text_style.white_space
}

#[inline]
pub(crate) fn direct_ascii_inputs_match(
    inputs: &DirectAsciiMeasureInputs,
    previous: &DirectAsciiMeasureInputs,
) -> bool {
    direct_ascii_fields_match(
        &inputs.text,
        inputs.text_style.white_space,
        inputs.font_id,
        inputs.font_size,
        inputs.line_height,
        inputs.font_generation,
        previous,
    )
}

pub(crate) fn adopt_direct_ascii(
    inputs: &DirectAsciiMeasureInputs,
    previous: &dyn Any,
) -> crate::fast::layout::Adopted {
    use crate::fast::layout::Adopted;
    let Some(previous) = previous.downcast_ref::<DirectAsciiMeasureInputs>() else {
        return Adopted::No;
    };
    if direct_ascii_inputs_match(inputs, previous) {
        Adopted::Node
    } else {
        Adopted::No
    }
}

pub(crate) fn forget_direct_ascii(_inputs: &DirectAsciiMeasureInputs) {}

pub(crate) fn measure_direct_ascii(
    inputs: &DirectAsciiMeasureInputs,
    known_dimensions: Size<Option<Pixels>>,
    available_space: Size<AvailableSpace>,
    window: &mut Window,
    _cx: &mut App,
) -> Size<Pixels> {
    let wrap_width = if inputs.text_style.white_space == WhiteSpace::Normal {
        known_dimensions.width.or(match available_space.width {
            AvailableSpace::Definite(x) => Some(x),
            _ => None,
        })
    } else {
        None
    };
    let bytes = inputs.text.as_bytes();
    let mut x_positions = [0.0f32; MAX_DIRECT_ASCII_LEN];
    let mut glyph_ids = [GlyphId(0); MAX_DIRECT_ASCII_LEN];
    if let Some((total_width, _, _)) = shape_ascii_into_stack(
        inputs.text.as_ref(),
        inputs.font_id,
        inputs.font_size,
        window,
        true,
        &mut x_positions,
        &mut glyph_ids,
    ) {
        match wrap_width {
            None => {
                return Size {
                    width: total_width.ceil(),
                    height: inputs.line_height,
                };
            }
            Some(ww) if total_width <= ww => {
                return Size {
                    width: total_width.ceil(),
                    height: inputs.line_height,
                };
            }
            Some(ww) if is_safe_ascii_wrap(bytes) => {
                let mut wraps = SmallVec::<[usize; 8]>::new();
                compute_ascii_wrap_indices(
                    bytes,
                    &x_positions[..bytes.len()],
                    total_width,
                    ww,
                    &mut wraps,
                );
                return Size {
                    width: ww.min(total_width).ceil(),
                    height: inputs.line_height * (wraps.len() as f32 + 1.0),
                };
            }
            _ => {}
        }
    }
    let run = inputs.text_style.to_run(inputs.text.len());
    let Some(lines) = window
        .text_system()
        .shape_text(
            inputs.text.clone(),
            inputs.font_size,
            std::slice::from_ref(&run),
            wrap_width,
            None,
        )
        .log_err()
    else {
        return Size::default();
    };
    let mut size: Size<Pixels> = Size::default();
    for line in &lines {
        let line_size = line.size(inputs.line_height);
        size.height += line_size.height;
        size.width = size.width.max(line_size.width).ceil();
    }
    size
}

fn paint_direct_ascii_fallback(
    text: &SharedString,
    direct: DirectAsciiLayout,
    window: &mut Window,
    cx: &mut App,
) {
    let text_style = crate::fast::text_style::text_style(window);
    let wrap_width = if direct.white_space == WhiteSpace::Normal {
        Some(direct.bounds.size.width)
    } else {
        None
    };
    let mut run = text_style.to_run(text.len());
    run.color = direct.color;
    let Some(lines) = window
        .text_system()
        .shape_text(
            text.clone(),
            direct.font_size,
            std::slice::from_ref(&run),
            wrap_width,
            None,
        )
        .log_err()
    else {
        return;
    };
    let text_align = crate::fast::text_style::text_paint_style(window).text_align;
    let mut origin = direct.bounds.origin;
    for line in &lines {
        line.paint(
            origin,
            direct.line_height,
            text_align,
            Some(direct.bounds),
            window,
            cx,
        )
        .log_err();
        origin.y += line.size(direct.line_height).height;
    }
}

#[inline]
fn aligned_origin_x_direct(
    origin_x: Pixels,
    align_width: Pixels,
    last_glyph_x: f32,
    align: TextAlign,
    x_positions: &[f32],
    total_width: f32,
    wrap_boundary: Option<usize>,
) -> Pixels {
    if align == TextAlign::Left {
        return origin_x;
    }
    let end_of_line = match wrap_boundary {
        Some(ix) => x_positions[ix],
        None => total_width,
    };
    let line_width = px(end_of_line - last_glyph_x);
    match align {
        TextAlign::Left => origin_x,
        TextAlign::Center => (origin_x * 2.0 + align_width - line_width) / 2.0,
        TextAlign::Right => origin_x + align_width - line_width,
    }
}

fn paint_direct_ascii(
    text: &SharedString,
    direct: DirectAsciiLayout,
    window: &mut Window,
    cx: &mut App,
) {
    if window.refreshing
        || !window.next_frame.scene.fast_top_level()
        || window.next_frame.scene.fast_quad_pieces.is_some()
        || crate::fast::glyph_transform::is_transformed(window)
    {
        paint_direct_ascii_fallback(text, direct, window, cx);
        return;
    }
    let logical_mask = window.content_mask().bounds;
    if logical_mask.is_empty() {
        window.invalidator.debug_assert_paint();
        return;
    }
    let bytes = text.as_bytes();
    let mut x_positions = [0.0f32; MAX_DIRECT_ASCII_LEN];
    let mut glyph_ids = [GlyphId(0); MAX_DIRECT_ASCII_LEN];
    let Some((total_width, ascent, descent)) = shape_ascii_into_stack(
        text.as_ref(),
        direct.font_id,
        direct.font_size,
        window,
        false,
        &mut x_positions,
        &mut glyph_ids,
    ) else {
        paint_direct_ascii_fallback(text, direct, window, cx);
        return;
    };

    let wrap_width = if direct.white_space == WhiteSpace::Normal {
        Some(direct.bounds.size.width)
    } else {
        None
    };
    let mut wraps = SmallVec::<[usize; 8]>::new();
    if let Some(ww) = wrap_width
        && total_width > ww
    {
        if !is_safe_ascii_wrap(bytes) {
            paint_direct_ascii_fallback(text, direct, window, cx);
            return;
        }
        compute_ascii_wrap_indices(
            bytes,
            &x_positions[..bytes.len()],
            total_width,
            ww,
            &mut wraps,
        );
    }

    let origin = direct.bounds.origin;
    let line_height = direct.line_height;
    let max_glyph_size =
        crate::fast::glyphs::bounding_box(window, cx, direct.font_id, direct.font_size).size;
    let padding_top = (line_height - ascent - descent) / 2.0;
    let baseline_y = padding_top + ascent;
    let line_height_total = line_height * (wraps.len() as f32 + 1.0);
    if origin.y >= logical_mask.bottom() || origin.y + line_height_total <= logical_mask.top() {
        let margin = max_glyph_size.height.0 + 2.0;
        let first_baseline = origin.y.0 + baseline_y.0;
        let last_baseline = origin.y.0 + line_height.0 * (wraps.len() as f32) + baseline_y.0;
        if first_baseline >= logical_mask.bottom().0 + margin
            || last_baseline <= logical_mask.top().0 - margin
        {
            window.invalidator.debug_assert_paint();
            return;
        }
    }

    let align = crate::fast::text_style::text_paint_style(window).text_align;
    let align_w = direct.bounds.size.width;
    let effective_width = wrap_width.map_or(total_width, |ww| ww.min(total_width));
    let line_x = if align == TextAlign::Left {
        origin.x
    } else {
        match align {
            TextAlign::Left => origin.x,
            TextAlign::Center => {
                if wraps.is_empty() {
                    (origin.x * 2.0 + align_w - total_width) / 2.0
                } else {
                    origin.x
                }
            }
            TextAlign::Right => {
                if wraps.is_empty() {
                    origin.x + align_w - total_width
                } else {
                    origin.x
                }
            }
        }
    };
    let line_bounds = Bounds {
        origin: point(line_x, origin.y),
        size: Size {
            width: if wraps.is_empty() {
                effective_width
            } else {
                align_w.max(effective_width)
            },
            height: line_height_total,
        },
    };
    let clipped = line_bounds.intersect(&logical_mask);
    if clipped.is_empty() {
        let ink_bounds = Bounds {
            origin: point(
                line_bounds.origin.x - (max_glyph_size.width + px(2.0)),
                line_bounds.origin.y - (max_glyph_size.height + px(2.0)),
            ),
            size: Size {
                width: line_bounds.size.width + (max_glyph_size.width + px(2.0)) * 2.0,
                height: line_bounds.size.height + (max_glyph_size.height + px(2.0)) * 2.0,
            },
        };
        if ink_bounds.intersect(&logical_mask).is_empty() {
            window.invalidator.debug_assert_paint();
        } else {
            paint_direct_ascii_fallback(text, direct, window, cx);
        }
        return;
    }

    let scale_factor = window.scale_factor();
    let scale_bits = scale_factor.to_bits();
    let opacity = window.element_opacity();
    let dec_color = direct.color;
    let effective_color = dec_color.opacity(opacity);
    let dilation = window.text_system().glyph_dilation_for_color(dec_color);
    let atlas_id = window.atlas_instance_id;

    let reach_left = logical_mask.origin.x - (max_glyph_size.width + px(2.0));
    let reach_top = logical_mask.origin.y - (max_glyph_size.height + px(2.0));
    let reach_right = logical_mask.bottom_right().x + (max_glyph_size.height + px(2.0));
    let reach_bottom = logical_mask.bottom_right().y + (max_glyph_size.height + px(2.0));

    let painted = ASCII_ATLAS_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let (epoch, subpixel_supported, snapped_mask) =
            cache.frame_state(window, atlas_id, logical_mask, scale_bits);
        if subpixel_supported {
            return None;
        }
        let atlas_key = AsciiAtlasKey {
            atlas_id,
            epoch,
            font_id: direct.font_id,
            font_size_bits: direct.font_size.0.to_bits(),
            scale_bits,
            dilation,
        };
        let table_idx = cache.table_index(atlas_key);
        let AsciiAtlasCache {
            tables,
            scratch_glyphs,
            ..
        } = &mut *cache;
        let slots = &mut tables[table_idx].slots;
        scratch_glyphs.clear();

        let mut wrap_idx = 0usize;
        let mut glyph_origin = point(
            aligned_origin_x_direct(
                origin.x,
                align_w,
                0.0,
                align,
                &x_positions[..bytes.len()],
                total_width.0,
                wraps.first().copied(),
            ),
            origin.y,
        );
        let mut prev_x = 0.0f32;
        let mut union_bounds = None::<Bounds<ScaledPixels>>;

        for (glyph_ix, &b) in bytes.iter().enumerate() {
            let gx = x_positions[glyph_ix];
            glyph_origin.x += px(gx - prev_x);
            if wrap_idx < wraps.len() && wraps[wrap_idx] == glyph_ix {
                wrap_idx += 1;
                glyph_origin.x = aligned_origin_x_direct(
                    origin.x,
                    align_w,
                    gx,
                    align,
                    &x_positions[..bytes.len()],
                    total_width.0,
                    wraps.get(wrap_idx).copied(),
                );
                glyph_origin.y += line_height;
            }
            prev_x = gx;

            let y_base = glyph_origin.y + baseline_y;
            if !(y_base > reach_top
                && y_base < reach_bottom
                && glyph_origin.x > reach_left
                && glyph_origin.x < reach_right)
            {
                continue;
            }

            let pos_scaled = point(glyph_origin.x, y_base).scale(scale_factor);
            let (int_origin, subpixel_variant) = crate::fast::glyphs::quantize_origin(pos_scaled);
            if subpixel_variant.y != 0 || (subpixel_variant.x as usize) >= 4 {
                return None;
            }
            let glyph_id = glyph_ids[glyph_ix];
            let slot_idx = ((b - ASCII_FIRST) as usize) * 4 + (subpixel_variant.x as usize);
            let slot = &mut slots[slot_idx];
            if !slot.occupied || slot.glyph_id != glyph_id {
                let params = RenderGlyphParams {
                    font_id: direct.font_id,
                    glyph_id,
                    font_size: direct.font_size,
                    subpixel_variant,
                    scale_factor,
                    is_emoji: false,
                    subpixel_rendering: false,
                    dilation,
                };
                let raster_bounds = window.text_system().raster_bounds(&params).ok()?;
                if raster_bounds.is_zero() {
                    *slot = AsciiAtlasSlot {
                        glyph_id,
                        occupied: true,
                        raster_origin: Point::default(),
                        tile: None,
                    };
                    continue;
                }
                let tile = window
                    .sprite_atlas
                    .get_or_insert_with(params.clone().into(), &mut || {
                        let (size, bytes) = window.text_system().rasterize_glyph(&params)?;
                        Ok(Some((size, Cow::Owned(bytes))))
                    })
                    .ok()??;
                *slot = AsciiAtlasSlot {
                    glyph_id,
                    occupied: true,
                    raster_origin: raster_bounds.origin.map(Into::into),
                    tile: Some(tile),
                };
            }
            let Some(tile) = slot.tile else {
                continue;
            };
            let sprite_origin = int_origin + slot.raster_origin;
            let g_bounds = Bounds {
                origin: sprite_origin,
                size: tile.bounds.size.map(Into::into),
            };
            let clipped_g = g_bounds.intersect(&snapped_mask.bounds);
            if !clipped_g.is_empty() {
                union_bounds = Some(match union_bounds {
                    Some(prev) => prev.join(&clipped_g),
                    None => clipped_g,
                });
                scratch_glyphs.push(CachedGlyph {
                    origin: sprite_origin,
                    tile,
                });
            }
        }

        window.invalidator.debug_assert_paint();
        let cover = cover_bounds_scaled(clipped, scale_factor);
        let scene = &mut window.next_frame.scene;
        scene
            .paint_operations
            .push(PaintOperation::StartLayer(cover));
        if let Some(union) = union_bounds {
            let ops_index = scene.paint_operations.len();
            let order = crate::fast::beyond_window::bands::order(scene, union, ops_index);
            let count = scratch_glyphs.len();
            let transformation = TransformationMatrix::unit();
            scene.monochrome_sprites.reserve(count);
            scene.paint_operations.reserve(count + 1);
            let ms_base = scene.monochrome_sprites.len();
            let op_base = scene.paint_operations.len();
            let ms_ptr = scene.monochrome_sprites.as_mut_ptr();
            let op_ptr = scene.paint_operations.as_mut_ptr();
            unsafe {
                for (i, g) in scratch_glyphs.iter().enumerate() {
                    let sprite = MonochromeSprite {
                        order,
                        animation: SpriteAnimationId::NONE,
                        bounds: Bounds {
                            origin: g.origin,
                            size: g.tile.bounds.size.map(Into::into),
                        },
                        content_mask: snapped_mask,
                        color: effective_color,
                        tile: g.tile,
                        transformation,
                    };
                    ms_ptr.add(ms_base + i).write(sprite);
                    op_ptr.add(op_base + i).write(PaintOperation::Primitive(
                        Primitive::MonochromeSprite(sprite),
                    ));
                }
                scene.monochrome_sprites.set_len(ms_base + count);
                scene.paint_operations.set_len(op_base + count);
            }
        }
        scene.paint_operations.push(PaintOperation::EndLayer);
        cache.note_ops_after(window);
        Some(())
    });
    if painted.is_none() {
        paint_direct_ascii_fallback(text, direct, window, cx);
    }
}

#[inline]
pub(crate) fn layout_text_leaf(
    text: &SharedString,
    window: &mut Window,
    cx: &mut App,
) -> (LayoutId, TextLeafLayout) {
    if is_printable_ascii(text.as_bytes())
        && !window.refreshing
        && !window.platform_window.is_subpixel_rendering_supported()
    {
        let text_style = crate::fast::text_style::text_style(window);
        if text_style.text_overflow.is_none()
            && text_style.line_clamp.is_none()
            && text_style.background_color.is_none()
            && text_style.underline.is_none()
            && text_style.strikethrough.is_none()
            && (text_style.white_space == WhiteSpace::Nowrap || is_safe_ascii_wrap(text.as_bytes()))
        {
            let (font_id, font_size, line_height, real_font) =
                ASCII_SHAPER.with(|cell| cell.borrow_mut().resolve_style(&text_style, window));
            if real_font {
                let white_space = text_style.white_space;
                let color = text_style.color;
                let font_generation = window.text_system().font_generation();
                let layout_id = crate::fast::layout::request_direct_ascii_layout(
                    window,
                    text,
                    &text_style,
                    font_id,
                    font_size,
                    line_height,
                    font_generation,
                    cx,
                );
                let index = window.next_frame.direct_ascii_layouts.len() as u32;
                window
                    .next_frame
                    .direct_ascii_layouts
                    .push(DirectAsciiLayout {
                        white_space,
                        color,
                        font_id,
                        font_size,
                        line_height,
                        bounds: Bounds::default(),
                    });
                return (layout_id, TextLeafLayout::direct_ascii(index));
            }
        }
    }
    let state = take_pooled_text_layout();
    let layout_id = layout_plain_text(&state, text.clone(), window, cx);
    (layout_id, TextLeafLayout::standard(state))
}

#[inline]
pub(crate) fn prepaint_text_leaf(
    text: &SharedString,
    bounds: Bounds<Pixels>,
    layout: &mut TextLeafLayout,
    window: &mut Window,
    cx: &mut App,
) {
    let raw = layout.raw;
    if raw == 0 {
        return;
    }
    if (raw & 1) != 0 {
        let idx = raw >> 1;
        if let Some(direct) = window.next_frame.direct_ascii_layouts.get_mut(idx) {
            direct.bounds = bounds;
        }
    } else {
        let text_layout = mem::ManuallyDrop::new(TextLayout(unsafe {
            Rc::from_raw(raw as *const RefCell<Option<TextLayoutInner>>)
        }));
        crate::fast::text::prepaint_text(&text_layout, bounds, text.as_ref(), window, cx);
    }
}

#[inline]
pub(crate) fn paint_text_leaf(
    text: &SharedString,
    layout: &mut TextLeafLayout,
    window: &mut Window,
    cx: &mut App,
) {
    let raw = layout.raw;
    if raw == 0 {
        return;
    }
    if (raw & 1) != 0 {
        let idx = raw >> 1;
        if let Some(&direct) = window.next_frame.direct_ascii_layouts.get(idx) {
            paint_direct_ascii(text, direct, window, cx);
        }
    } else {
        let text_layout = mem::ManuallyDrop::new(TextLayout(unsafe {
            Rc::from_raw(raw as *const RefCell<Option<TextLayoutInner>>)
        }));
        text_layout.paint(text.as_ref(), window, cx);
    }
}

#[inline]
fn aligned_origin_x_fast(
    origin: Point<Pixels>,
    align_width: Pixels,
    last_glyph_x: Pixels,
    align: TextAlign,
    layout: &LineLayout,
    wrap_boundary: Option<&WrapBoundary>,
) -> Pixels {
    if align == TextAlign::Left {
        return origin.x;
    }
    let end_of_line = if let Some(WrapBoundary { run_ix, glyph_ix }) = wrap_boundary {
        layout.runs[*run_ix].glyphs[*glyph_ix].position.x
    } else {
        layout.width
    };
    let line_width = end_of_line - last_glyph_x;
    match align {
        TextAlign::Left => origin.x,
        TextAlign::Center => (origin.x * 2.0 + align_width - line_width) / 2.0,
        TextAlign::Right => origin.x + align_width - line_width,
    }
}

fn paint_ascii_line_direct(
    line: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    align: TextAlign,
    align_width: Option<Pixels>,
    dec_color: Hsla,
    opacity: f32,
    scale_factor: f32,
    atlas_id: u64,
    epoch: (u64, u64),
    logical_mask: Bounds<Pixels>,
    snapped_mask: ContentMask<ScaledPixels>,
    window: &mut Window,
    cx: &App,
) -> Option<()> {
    let unwrapped = &line.layout.unwrapped_layout;
    if unwrapped.runs.len() != 1 {
        return None;
    }
    let run = &unwrapped.runs[0];
    let bytes = line.text.as_bytes();
    if run.glyphs.len() != bytes.len() || bytes.len() > 512 {
        return None;
    }
    let line_bounds = crate::fast::text::line_paint_bounds(
        origin,
        unwrapped,
        line_height,
        align,
        align_width,
        &line.layout.wrap_boundaries,
    );
    let clipped = line_bounds.intersect(&logical_mask);
    if clipped.is_empty() {
        return None;
    }

    let font_id = run.font_id;
    let font_size = unwrapped.font_size;
    let max_glyph_size = crate::fast::glyphs::bounding_box(window, cx, font_id, font_size).size;
    let reach_left = logical_mask.origin.x - (max_glyph_size.width + px(2.0));
    let reach_top = logical_mask.origin.y - (max_glyph_size.height + px(2.0));
    let reach_right = logical_mask.bottom_right().x + (max_glyph_size.height + px(2.0));
    let reach_bottom = logical_mask.bottom_right().y + (max_glyph_size.height + px(2.0));

    let dilation = window.text_system().glyph_dilation_for_color(dec_color);
    let effective_color = dec_color.opacity(opacity);
    let atlas_key = AsciiAtlasKey {
        atlas_id,
        epoch,
        font_id,
        font_size_bits: font_size.0.to_bits(),
        scale_bits: scale_factor.to_bits(),
        dilation,
    };

    let padding_top = (line_height - unwrapped.ascent - unwrapped.descent) / 2.;
    let baseline_y = padding_top + unwrapped.ascent;
    let align_w = align_width.unwrap_or(unwrapped.width);
    let wraps = &line.layout.wrap_boundaries;

    ASCII_ATLAS_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let table_idx = cache.table_index(atlas_key);
        let AsciiAtlasCache {
            tables,
            scratch_glyphs,
            ..
        } = &mut *cache;
        let slots = &mut tables[table_idx].slots;
        scratch_glyphs.clear();

        let mut wrap_idx = 0usize;
        let mut glyph_origin = point(
            aligned_origin_x_fast(origin, align_w, px(0.0), align, unwrapped, wraps.first()),
            origin.y,
        );
        let mut prev_x = px(0.0);
        let mut union_bounds = None::<Bounds<ScaledPixels>>;

        for (glyph_ix, glyph) in run.glyphs.iter().enumerate() {
            let b = bytes[glyph_ix];
            if !(ASCII_FIRST..=ASCII_LAST).contains(&b) || glyph.is_emoji || glyph.index != glyph_ix
            {
                return None;
            }
            glyph_origin.x += glyph.position.x - prev_x;
            if wrap_idx < wraps.len()
                && wraps[wrap_idx].run_ix == 0
                && wraps[wrap_idx].glyph_ix == glyph_ix
            {
                wrap_idx += 1;
                glyph_origin.x = aligned_origin_x_fast(
                    origin,
                    align_w,
                    glyph.position.x,
                    align,
                    unwrapped,
                    wraps.get(wrap_idx),
                );
                glyph_origin.y += line_height;
            }
            prev_x = glyph.position.x;

            let y_base = glyph_origin.y + baseline_y + glyph.position.y;
            if !(y_base > reach_top
                && y_base < reach_bottom
                && glyph_origin.x > reach_left
                && glyph_origin.x < reach_right)
            {
                continue;
            }

            let pos_scaled = point(glyph_origin.x, y_base).scale(scale_factor);
            let (int_origin, subpixel_variant) = crate::fast::glyphs::quantize_origin(pos_scaled);
            if subpixel_variant.y != 0 || (subpixel_variant.x as usize) >= 4 {
                return None;
            }
            let slot_idx = ((b - ASCII_FIRST) as usize) * 4 + (subpixel_variant.x as usize);
            let slot = &mut slots[slot_idx];
            if !slot.occupied || slot.glyph_id != glyph.id {
                let params = RenderGlyphParams {
                    font_id,
                    glyph_id: glyph.id,
                    font_size,
                    subpixel_variant,
                    scale_factor,
                    is_emoji: false,
                    subpixel_rendering: false,
                    dilation,
                };
                let raster_bounds = window.text_system().raster_bounds(&params).ok()?;
                if raster_bounds.is_zero() {
                    *slot = AsciiAtlasSlot {
                        glyph_id: glyph.id,
                        occupied: true,
                        raster_origin: Point::default(),
                        tile: None,
                    };
                    continue;
                }
                let tile = window
                    .sprite_atlas
                    .get_or_insert_with(params.clone().into(), &mut || {
                        let (size, bytes) = window.text_system().rasterize_glyph(&params)?;
                        Ok(Some((size, Cow::Owned(bytes))))
                    })
                    .ok()??;
                *slot = AsciiAtlasSlot {
                    glyph_id: glyph.id,
                    occupied: true,
                    raster_origin: raster_bounds.origin.map(Into::into),
                    tile: Some(tile),
                };
            }
            let Some(tile) = slot.tile else {
                continue;
            };
            let sprite_origin = int_origin + slot.raster_origin;
            let g_bounds = Bounds {
                origin: sprite_origin,
                size: tile.bounds.size.map(Into::into),
            };
            let clipped_g = g_bounds.intersect(&snapped_mask.bounds);
            if !clipped_g.is_empty() {
                union_bounds = Some(match union_bounds {
                    Some(prev) => prev.join(&clipped_g),
                    None => clipped_g,
                });
                scratch_glyphs.push(CachedGlyph {
                    origin: sprite_origin,
                    tile,
                });
            }
        }

        window.invalidator.debug_assert_paint();
        let cover = cover_bounds_scaled(clipped, scale_factor);
        let scene = &mut window.next_frame.scene;
        scene
            .paint_operations
            .push(PaintOperation::StartLayer(cover));
        if let Some(union) = union_bounds {
            let ops_index = scene.paint_operations.len();
            let order = crate::fast::beyond_window::bands::order(scene, union, ops_index);
            let count = scratch_glyphs.len();
            let transformation = TransformationMatrix::unit();
            scene.monochrome_sprites.reserve(count);
            scene.paint_operations.reserve(count + 1);
            let ms_base = scene.monochrome_sprites.len();
            let op_base = scene.paint_operations.len();
            let ms_ptr = scene.monochrome_sprites.as_mut_ptr();
            let op_ptr = scene.paint_operations.as_mut_ptr();
            unsafe {
                for (i, g) in scratch_glyphs.iter().enumerate() {
                    let sprite = MonochromeSprite {
                        order,
                        animation: SpriteAnimationId::NONE,
                        bounds: Bounds {
                            origin: g.origin,
                            size: g.tile.bounds.size.map(Into::into),
                        },
                        content_mask: snapped_mask,
                        color: effective_color,
                        tile: g.tile,
                        transformation,
                    };
                    ms_ptr.add(ms_base + i).write(sprite);
                    op_ptr.add(op_base + i).write(PaintOperation::Primitive(
                        Primitive::MonochromeSprite(sprite),
                    ));
                }
                scene.monochrome_sprites.set_len(ms_base + count);
                scene.paint_operations.set_len(op_base + count);
            }
        }
        scene.paint_operations.push(PaintOperation::EndLayer);
        Some(())
    })
}

const PAINTED_LINE_SETS: usize = 256;
const PAINTED_LINE_WAYS: usize = 2;
const PAINTED_LINE_SLOTS: usize = PAINTED_LINE_SETS * PAINTED_LINE_WAYS;
const MAX_PAINTED_GLYPHS: usize = 16_384;
const MAX_FAST_MONO_OPS: usize = 4_096;

#[derive(Clone, Copy)]
struct CachedGlyph {
    origin: Point<ScaledPixels>,
    tile: AtlasTile,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PaintedLineKey {
    layout_ptr: usize,
    color_bits: [u32; 4],
    opacity_bits: u32,
    scale_bits: u32,
    line_height_bits: u32,
    origin_x_bits: u32,
    align_key: u64,
    atlas_id: u64,
    epoch: (u64, u64),
    subpixel: bool,
}

struct PaintedLineEntry {
    key: PaintedLineKey,
    slab_gen: u64,
    fast_gen: u64,
    layout: Weak<WrappedLineLayout>,
    base_origin: Point<Pixels>,
    line_size: Size<Pixels>,
    baseline_y: f32,
    wrap_count: usize,
    all_zero_glyph_y: bool,
    unclipped: bool,
    is_subpixel: bool,
    effective_color: Hsla,
    captured_logical_mask: Bounds<Pixels>,
    captured_snapped_mask: ContentMask<ScaledPixels>,
    captured_layer_cover: Bounds<ScaledPixels>,
    union_bounds: Option<Bounds<ScaledPixels>>,
    glyph_start: usize,
    glyph_end: usize,
    fast_start: usize,
    fast_end: usize,
    fast_order: crate::DrawOrder,
}

struct FrameEpochState {
    window_id: WindowId,
    atlas_id: u64,
    frame: u64,
    ops_ptr: usize,
    last_ops_len: usize,
    epoch: (u64, u64),
    subpixel_supported: bool,
    cached_logical_mask: Bounds<Pixels>,
    cached_scale_bits: u32,
    cached_snapped_mask: ContentMask<ScaledPixels>,
}

struct PaintedLineCache {
    slots: Vec<Option<PaintedLineEntry>>,
    glyphs: Vec<CachedGlyph>,
    fast_sprites: Vec<MonochromeSprite>,
    fast_ops: Vec<PaintOperation>,
    slab_gen: u64,
    fast_gen: u64,
    next_way: [u8; PAINTED_LINE_SETS],
    epoch_state: Option<FrameEpochState>,
    seen_once: [(usize, usize, usize); SEEN_ONCE_LEN],
    seen_cursor: usize,
}

impl PaintedLineCache {
    fn new() -> Self {
        let mut slots = Vec::with_capacity(PAINTED_LINE_SLOTS);
        slots.resize_with(PAINTED_LINE_SLOTS, || None);
        Self {
            slots,
            glyphs: Vec::new(),
            fast_sprites: Vec::new(),
            fast_ops: Vec::new(),
            slab_gen: 1,
            fast_gen: 1,
            next_way: [0; PAINTED_LINE_SETS],
            epoch_state: None,
            seen_once: [(0, 0, 0); SEEN_ONCE_LEN],
            seen_cursor: 0,
        }
    }

    #[inline]
    fn check_and_mark_seen(&mut self, sig: (usize, usize, usize)) -> bool {
        if self.seen_once.contains(&sig) {
            return true;
        }
        self.seen_once[self.seen_cursor] = sig;
        self.seen_cursor = (self.seen_cursor + 1) & (SEEN_ONCE_LEN - 1);
        false
    }

    #[inline]
    fn set_index(layout_ptr: usize, origin_x_bits: u32) -> usize {
        let h = (layout_ptr as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15u64)
            ^ (origin_x_bits as u64).wrapping_mul(0x517c_c1b7_2722_0a95u64);
        ((h >> 56) as usize) & (PAINTED_LINE_SETS - 1)
    }

    #[inline]
    fn frame_state(
        &mut self,
        window: &Window,
        atlas_id: u64,
        logical_mask: Bounds<Pixels>,
        scale_bits: u32,
    ) -> ((u64, u64), bool, ContentMask<ScaledPixels>) {
        let window_id = window.handle.window_id();
        let frame = window.fast_layers.frame;
        let ops = &window.next_frame.scene.paint_operations;
        let ops_ptr = ops.as_ptr() as usize;
        let ops_len = ops.len();
        if let Some(state) = &mut self.epoch_state
            && state.window_id == window_id
            && state.atlas_id == atlas_id
            && state.frame == frame
            && state.ops_ptr == ops_ptr
            && state.last_ops_len > 0
            && ops_len >= state.last_ops_len
        {
            if state.cached_logical_mask != logical_mask || state.cached_scale_bits != scale_bits {
                state.cached_logical_mask = logical_mask;
                state.cached_scale_bits = scale_bits;
                state.cached_snapped_mask = window.snapped_content_mask();
            }
            return (
                state.epoch,
                state.subpixel_supported,
                state.cached_snapped_mask,
            );
        }
        let epoch = window.scene_snapshot_epoch();
        let subpixel_supported = window.platform_window.is_subpixel_rendering_supported();
        let snapped_mask = window.snapped_content_mask();
        self.epoch_state = Some(FrameEpochState {
            window_id,
            atlas_id,
            frame,
            ops_ptr,
            last_ops_len: ops_len,
            epoch,
            subpixel_supported,
            cached_logical_mask: logical_mask,
            cached_scale_bits: scale_bits,
            cached_snapped_mask: snapped_mask,
        });
        (epoch, subpixel_supported, snapped_mask)
    }

    #[inline]
    fn note_ops_after(&mut self, window: &Window) {
        if let Some(state) = &mut self.epoch_state {
            let ops = &window.next_frame.scene.paint_operations;
            state.ops_ptr = ops.as_ptr() as usize;
            state.last_ops_len = ops.len();
        }
    }
}

thread_local! {
    static PAINTED_LINE_CACHE: RefCell<PaintedLineCache> = RefCell::new(PaintedLineCache::new());
}

#[inline]
fn extend_copy_mono_ops(dest: &mut Vec<PaintOperation>, src: &[PaintOperation]) {
    let count = src.len();
    if count == 0 {
        return;
    }
    dest.reserve(count);
    let old_len = dest.len();
    unsafe {
        std::ptr::copy_nonoverlapping(src.as_ptr(), dest.as_mut_ptr().add(old_len), count);
        dest.set_len(old_len + count);
    }
}

#[inline]
fn cover_bounds_scaled(bounds: Bounds<Pixels>, scale_factor: f32) -> Bounds<ScaledPixels> {
    let left = crate::util::floor_to_device_pixel(bounds.left().0, scale_factor);
    let top = crate::util::floor_to_device_pixel(bounds.top().0, scale_factor);
    if bounds.is_empty() {
        return Bounds::new(
            point(ScaledPixels(left), ScaledPixels(top)),
            Size::default(),
        );
    }
    let right = crate::util::ceil_to_device_pixel(bounds.right().0, scale_factor).max(left);
    let bottom = crate::util::ceil_to_device_pixel(bounds.bottom().0, scale_factor).max(top);
    Bounds::from_corners(
        point(ScaledPixels(left), ScaledPixels(top)),
        point(ScaledPixels(right), ScaledPixels(bottom)),
    )
}

#[inline]
fn color_bits(color: Hsla) -> [u32; 4] {
    [
        color.h.to_bits(),
        color.s.to_bits(),
        color.l.to_bits(),
        color.a.to_bits(),
    ]
}

#[inline]
fn align_key(align: TextAlign, align_width: Option<Pixels>, fallback: Pixels) -> u64 {
    match align {
        TextAlign::Left => 0,
        TextAlign::Center => 1 | ((align_width.unwrap_or(fallback).0.to_bits() as u64) << 2),
        TextAlign::Right => 2 | ((align_width.unwrap_or(fallback).0.to_bits() as u64) << 2),
    }
}

#[inline]
fn vertical_shift_exact(
    entry: &PaintedLineEntry,
    origin_y: Pixels,
    line_height: Pixels,
    scale_factor: f32,
) -> Option<f32> {
    if origin_y.0.to_bits() == entry.base_origin.y.0.to_bits() {
        return Some(0.0);
    }
    if !entry.unclipped || !entry.all_zero_glyph_y {
        return None;
    }
    let dy_scaled = (origin_y.0 - entry.base_origin.y.0) * scale_factor;
    if !dy_scaled.is_finite() || dy_scaled.fract() != 0.0 {
        return None;
    }
    if entry.wrap_count == 0
        && ((entry.base_origin.y.0 + entry.baseline_y) * scale_factor).fract() == 0.0
    {
        return Some(dy_scaled);
    }
    let mut old_y = entry.base_origin.y.0;
    let mut new_y = origin_y.0;
    for _ in 0..=entry.wrap_count {
        let q_old = crate::fast::glyphs::quantize_origin(point(
            ScaledPixels(0.0),
            ScaledPixels((old_y + entry.baseline_y) * scale_factor),
        ))
        .0
        .y
        .0;
        let q_new = crate::fast::glyphs::quantize_origin(point(
            ScaledPixels(0.0),
            ScaledPixels((new_y + entry.baseline_y) * scale_factor),
        ))
        .0
        .y
        .0;
        if (q_new - (q_old + dy_scaled)).to_bits() != 0 {
            return None;
        }
        old_y += line_height.0;
        new_y += line_height.0;
    }
    Some(dy_scaled)
}

fn uniform_subpixel_mode(window: &Window, unwrapped: &crate::LineLayout) -> Option<bool> {
    if !window.platform_window.is_subpixel_rendering_supported() {
        return Some(false);
    }
    let first = unwrapped.runs.first()?;
    let mode = window.should_use_subpixel_rendering(first.font_id, unwrapped.font_size);
    for run in unwrapped.runs.iter().skip(1) {
        if window.should_use_subpixel_rendering(run.font_id, unwrapped.font_size) != mode {
            return None;
        }
    }
    Some(mode)
}

fn line_outside_mask_vertically(
    origin_y: Pixels,
    line_height: Pixels,
    wrap_count: usize,
    unwrapped: &crate::LineLayout,
    logical_mask: &Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) -> bool {
    if logical_mask.is_empty() {
        return true;
    }
    let baseline_y =
        ((line_height - unwrapped.ascent - unwrapped.descent) / 2. + unwrapped.ascent).0;
    let mut max_h = 0.0f32;
    for run in &unwrapped.runs {
        let h = crate::fast::glyphs::bounding_box(window, cx, run.font_id, unwrapped.font_size)
            .size
            .height
            .0;
        if h > max_h {
            max_h = h;
        }
        for g in &run.glyphs {
            if g.position.y.0 != 0.0 {
                return false;
            }
        }
    }
    let margin = max_h + 2.0;
    let first_baseline = origin_y.0 + baseline_y;
    let last_baseline = origin_y.0 + line_height.0 * (wrap_count as f32) + baseline_y;
    first_baseline >= logical_mask.bottom().0 + margin
        || last_baseline <= logical_mask.top().0 - margin
}

fn paint_wrapped_line_cached(
    line: &WrappedLine,
    origin: Point<Pixels>,
    line_height: Pixels,
    align: TextAlign,
    bounds: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut App,
) -> anyhow::Result<()> {
    let unwrapped = &line.layout.unwrapped_layout;
    if window.refreshing
        || !window.next_frame.scene.fast_top_level()
        || window.next_frame.scene.fast_quad_pieces.is_some()
        || crate::fast::glyph_transform::is_transformed(window)
        || unwrapped.len == 0
        || unwrapped.runs.is_empty()
        || line.decoration_runs.len() != 1
    {
        return line.paint(origin, line_height, align, bounds, window, cx);
    }
    let dec = &line.decoration_runs[0];
    if dec.underline.is_some() || dec.strikethrough.is_some() || (dec.len as usize) < unwrapped.len
    {
        return line.paint(origin, line_height, align, bounds, window, cx);
    }

    let logical_mask = window.content_mask().bounds;
    let line_height_total = line_height * (line.layout.wrap_boundaries.len() as f32 + 1.);
    if (origin.y >= logical_mask.bottom() || origin.y + line_height_total <= logical_mask.top())
        && line_outside_mask_vertically(
            origin.y,
            line_height,
            line.layout.wrap_boundaries.len(),
            unwrapped,
            &logical_mask,
            window,
            cx,
        )
    {
        window.invalidator.debug_assert_paint();
        return Ok(());
    }

    let align_width = match bounds {
        Some(bounds) => Some(bounds.size.width),
        None => line.layout.wrap_width,
    };
    let scale_factor = window.scale_factor();
    let scale_bits = scale_factor.to_bits();
    let opacity = window.element_opacity();
    let atlas_id = window.atlas_instance_id;
    let layout_ptr = Arc::as_ptr(&line.layout) as usize;
    let set = PaintedLineCache::set_index(layout_ptr, origin.x.0.to_bits());

    let replayed = PAINTED_LINE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let (epoch, subpixel_supported, snapped_mask) =
            cache.frame_state(window, atlas_id, logical_mask, scale_bits);
        let subpixel = if !subpixel_supported {
            false
        } else {
            match uniform_subpixel_mode(window, unwrapped) {
                Some(mode) => mode,
                None => return Err(None),
            }
        };
        let key = PaintedLineKey {
            layout_ptr,
            color_bits: color_bits(dec.color),
            opacity_bits: opacity.to_bits(),
            scale_bits,
            line_height_bits: line_height.0.to_bits(),
            origin_x_bits: origin.x.0.to_bits(),
            align_key: align_key(align, align_width, unwrapped.width),
            atlas_id,
            epoch,
            subpixel,
        };
        let slab_gen = cache.slab_gen;
        let fast_gen = cache.fast_gen;
        let base_slot = set * PAINTED_LINE_WAYS;
        let mut matched_slot = None;
        for way in 0..PAINTED_LINE_WAYS {
            let slot_ix = base_slot + way;
            if let Some(entry) = &cache.slots[slot_ix]
                && entry.slab_gen == slab_gen
                && entry.key == key
                && entry.layout.as_ptr() as usize == layout_ptr
                && entry.layout.strong_count() > 0
            {
                matched_slot = Some(slot_ix);
                break;
            }
        }
        let Some(slot_ix) = matched_slot else {
            return Err(Some((key, snapped_mask)));
        };
        let entry = cache.slots[slot_ix].as_ref().unwrap();
        let Some(dy_scaled) = vertical_shift_exact(entry, origin.y, line_height, scale_factor)
        else {
            return Err(Some((key, snapped_mask)));
        };
        let exact_mask = dy_scaled == 0.0
            && snapped_mask == entry.captured_snapped_mask
            && logical_mask == entry.captured_logical_mask;
        let (layer_cover, union, all_inside) = if exact_mask {
            (entry.captured_layer_cover, entry.union_bounds, true)
        } else {
            if !entry.unclipped {
                return Err(Some((key, snapped_mask)));
            }
            let line_bounds = if align == TextAlign::Left {
                Bounds::new(origin, entry.line_size)
            } else {
                crate::fast::text::line_paint_bounds(
                    origin,
                    unwrapped,
                    line_height,
                    align,
                    align_width,
                    &line.layout.wrap_boundaries,
                )
            };
            let clipped = line_bounds.intersect(&logical_mask);
            if clipped.is_empty() {
                return Err(Some((key, snapped_mask)));
            }
            let cover = cover_bounds_scaled(clipped, scale_factor);
            let translated_union = entry.union_bounds.map(|u| Bounds {
                origin: point(u.origin.x, ScaledPixels(u.origin.y.0 + dy_scaled)),
                size: u.size,
            });
            match translated_union {
                None => (cover, None, true),
                Some(u) if u.is_contained_within(&snapped_mask.bounds) => (cover, Some(u), true),
                Some(_) => {
                    let glyphs = &cache.glyphs[entry.glyph_start..entry.glyph_end];
                    let mut clipped_union = None::<Bounds<ScaledPixels>>;
                    for g in glyphs {
                        let g_bounds = Bounds {
                            origin: point(g.origin.x, ScaledPixels(g.origin.y.0 + dy_scaled)),
                            size: g.tile.bounds.size.map(Into::into),
                        };
                        let c = g_bounds.intersect(&snapped_mask.bounds);
                        if !c.is_empty() {
                            clipped_union = Some(match clipped_union {
                                Some(prev) => prev.join(&c),
                                None => c,
                            });
                        }
                    }
                    (cover, clipped_union, false)
                }
            }
        };

        window.invalidator.debug_assert_paint();
        let is_subpixel = entry.is_subpixel;
        let color = entry.effective_color;
        let glyph_start = entry.glyph_start;
        let glyph_end = entry.glyph_end;
        let has_fast_mono = exact_mask
            && !is_subpixel
            && entry.fast_gen == fast_gen
            && entry.fast_end > entry.fast_start;
        let fast_start = entry.fast_start;
        let fast_end = entry.fast_end;
        let fast_order = entry.fast_order;

        let scene = &mut window.next_frame.scene;
        scene
            .paint_operations
            .push(PaintOperation::StartLayer(layer_cover));
        if let Some(union) = union {
            let ops_index = scene.paint_operations.len();
            let order = crate::fast::beyond_window::bands::order(scene, union, ops_index);
            if has_fast_mono {
                if order != fast_order {
                    for s in &mut cache.fast_sprites[fast_start..fast_end] {
                        s.order = order;
                    }
                    for op in &mut cache.fast_ops[fast_start..fast_end] {
                        if let PaintOperation::Primitive(Primitive::MonochromeSprite(s)) = op {
                            s.order = order;
                        }
                    }
                    cache.slots[slot_ix].as_mut().unwrap().fast_order = order;
                }
                scene
                    .monochrome_sprites
                    .extend_from_slice(&cache.fast_sprites[fast_start..fast_end]);
                extend_copy_mono_ops(
                    &mut scene.paint_operations,
                    &cache.fast_ops[fast_start..fast_end],
                );
            } else {
                let glyphs = &cache.glyphs[glyph_start..glyph_end];
                let count = glyphs.len();
                let transformation = TransformationMatrix::unit();
                if is_subpixel {
                    scene.subpixel_sprites.reserve(count);
                    scene.paint_operations.reserve(count + 1);
                    for g in glyphs {
                        let g_bounds = Bounds {
                            origin: point(g.origin.x, ScaledPixels(g.origin.y.0 + dy_scaled)),
                            size: g.tile.bounds.size.map(Into::into),
                        };
                        if !all_inside && g_bounds.intersect(&snapped_mask.bounds).is_empty() {
                            continue;
                        }
                        let sprite = SubpixelSprite {
                            order,
                            pad: 0,
                            bounds: g_bounds,
                            content_mask: snapped_mask,
                            color,
                            tile: g.tile,
                            transformation,
                        };
                        scene.subpixel_sprites.push(sprite);
                        scene
                            .paint_operations
                            .push(PaintOperation::Primitive(Primitive::SubpixelSprite(sprite)));
                    }
                } else if all_inside {
                    scene.monochrome_sprites.reserve(count);
                    scene.paint_operations.reserve(count + 1);
                    let ms_base = scene.monochrome_sprites.len();
                    let op_base = scene.paint_operations.len();
                    let ms_ptr = scene.monochrome_sprites.as_mut_ptr();
                    let op_ptr = scene.paint_operations.as_mut_ptr();
                    unsafe {
                        for (i, g) in glyphs.iter().enumerate() {
                            let sprite = MonochromeSprite {
                                order,
                                animation: SpriteAnimationId::NONE,
                                bounds: Bounds {
                                    origin: point(
                                        g.origin.x,
                                        ScaledPixels(g.origin.y.0 + dy_scaled),
                                    ),
                                    size: g.tile.bounds.size.map(Into::into),
                                },
                                content_mask: snapped_mask,
                                color,
                                tile: g.tile,
                                transformation,
                            };
                            ms_ptr.add(ms_base + i).write(sprite);
                            op_ptr.add(op_base + i).write(PaintOperation::Primitive(
                                Primitive::MonochromeSprite(sprite),
                            ));
                        }
                        scene.monochrome_sprites.set_len(ms_base + count);
                        scene.paint_operations.set_len(op_base + count);
                    }
                    if exact_mask && count > 0 && count <= MAX_FAST_MONO_OPS {
                        if cache.fast_sprites.len() + count > MAX_FAST_MONO_OPS {
                            cache.fast_sprites.clear();
                            cache.fast_ops.clear();
                            cache.fast_gen = cache.fast_gen.wrapping_add(1);
                        }
                        let start = cache.fast_sprites.len();
                        cache
                            .fast_sprites
                            .extend_from_slice(&scene.monochrome_sprites[ms_base..ms_base + count]);
                        extend_copy_mono_ops(
                            &mut cache.fast_ops,
                            &scene.paint_operations[op_base..op_base + count],
                        );
                        let end = cache.fast_sprites.len();
                        let fg = cache.fast_gen;
                        if let Some(entry_mut) = cache.slots[slot_ix].as_mut() {
                            entry_mut.fast_start = start;
                            entry_mut.fast_end = end;
                            entry_mut.fast_gen = fg;
                            entry_mut.fast_order = order;
                        }
                    }
                } else {
                    scene.monochrome_sprites.reserve(count);
                    scene.paint_operations.reserve(count + 1);
                    for g in glyphs {
                        let g_bounds = Bounds {
                            origin: point(g.origin.x, ScaledPixels(g.origin.y.0 + dy_scaled)),
                            size: g.tile.bounds.size.map(Into::into),
                        };
                        if g_bounds.intersect(&snapped_mask.bounds).is_empty() {
                            continue;
                        }
                        let sprite = MonochromeSprite {
                            order,
                            animation: SpriteAnimationId::NONE,
                            bounds: g_bounds,
                            content_mask: snapped_mask,
                            color,
                            tile: g.tile,
                            transformation,
                        };
                        scene.monochrome_sprites.push(sprite);
                        scene.paint_operations.push(PaintOperation::Primitive(
                            Primitive::MonochromeSprite(sprite),
                        ));
                    }
                }
            }
        }
        scene.paint_operations.push(PaintOperation::EndLayer);
        cache.note_ops_after(window);
        Ok(())
    });

    let (key, snapped_mask, should_capture) = match replayed {
        Ok(()) => return Ok(()),
        Err(None) => return line.paint(origin, line_height, align, bounds, window, cx),
        Err(Some((key, snapped_mask))) => {
            let sig = (layout_ptr, line.text.as_ptr() as usize, line.text.len());
            let seen = PAINTED_LINE_CACHE.with(|cell| cell.borrow_mut().check_and_mark_seen(sig));
            (key, snapped_mask, seen)
        }
    };
    let subpixel = key.subpixel;

    let op_start = window.next_frame.scene.paint_operations.len();
    let direct_painted = !subpixel
        && paint_ascii_line_direct(
            line,
            origin,
            line_height,
            align,
            align_width,
            dec.color,
            opacity,
            scale_factor,
            atlas_id,
            key.epoch,
            logical_mask,
            snapped_mask,
            window,
            cx,
        )
        .is_some();
    if !direct_painted {
        line.paint(origin, line_height, align, bounds, window, cx)?;
    }
    if !should_capture {
        PAINTED_LINE_CACHE.with(|cell| cell.borrow_mut().note_ops_after(window));
        return Ok(());
    }
    let ops = &window.next_frame.scene.paint_operations;
    let op_end = ops.len();
    if op_end < op_start + 2 {
        return Ok(());
    }
    let PaintOperation::StartLayer(captured_layer_cover) = ops[op_start] else {
        return Ok(());
    };
    if !matches!(ops[op_end - 1], PaintOperation::EndLayer) {
        return Ok(());
    }
    let sprite_ops = &ops[op_start + 1..op_end - 1];
    let sprite_count = sprite_ops.len();
    if sprite_count > MAX_PAINTED_GLYPHS {
        return Ok(());
    }

    let effective_color = dec.color.opacity(opacity);
    let mut union_bounds = None::<Bounds<ScaledPixels>>;
    let mut all_sprites_inside = true;
    let mut is_subpixel = subpixel;
    let mut seen_kind = false;
    let unit_transform = TransformationMatrix::unit();
    for op in sprite_ops {
        let (g_bounds, g_subpixel) = match op {
            PaintOperation::Primitive(Primitive::MonochromeSprite(s))
                if s.animation == SpriteAnimationId::NONE
                    && s.transformation == unit_transform
                    && s.color == effective_color =>
            {
                (s.bounds, false)
            }
            PaintOperation::Primitive(Primitive::SubpixelSprite(s))
                if s.transformation == unit_transform && s.color == effective_color =>
            {
                (s.bounds, true)
            }
            _ => return Ok(()),
        };
        if seen_kind {
            if g_subpixel != is_subpixel {
                return Ok(());
            }
        } else {
            is_subpixel = g_subpixel;
            seen_kind = true;
        }
        if !g_bounds.is_contained_within(&snapped_mask.bounds) {
            all_sprites_inside = false;
        }
        let clipped_g = g_bounds.intersect(&snapped_mask.bounds);
        if !clipped_g.is_empty() {
            union_bounds = Some(match union_bounds {
                Some(prev) => prev.join(&clipped_g),
                None => clipped_g,
            });
        }
    }

    let painted_size = line.size(line_height);
    let (span_x, span_w) = if line.layout.wrap_boundaries.is_empty() {
        let align_x = match (align, align_width) {
            (TextAlign::Center, Some(w)) => origin.x + (w - painted_size.width) / 2.,
            (TextAlign::Right, Some(w)) => origin.x + w - painted_size.width,
            _ => origin.x,
        };
        (align_x, painted_size.width)
    } else {
        (
            origin.x,
            align_width
                .unwrap_or(painted_size.width)
                .max(painted_size.width),
        )
    };
    let ink_pad = unwrapped.font_size;
    let full_ink_bounds = Bounds {
        origin: point(span_x - ink_pad, origin.y - ink_pad),
        size: size(span_w + ink_pad * 2., painted_size.height + ink_pad * 2.),
    };
    let baseline_y =
        ((line_height - unwrapped.ascent - unwrapped.descent) / 2. + unwrapped.ascent).0;
    let all_zero_glyph_y = unwrapped
        .runs
        .iter()
        .all(|run| run.glyphs.iter().all(|g| g.position.y.0 == 0.0));
    let unclipped = all_sprites_inside
        && full_ink_bounds.is_contained_within(&logical_mask)
        && baseline_y >= 0.0
        && baseline_y <= line_height.0
        && union_bounds.is_some();
    let line_size = size(unwrapped.width, line_height_total);

    PAINTED_LINE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.glyphs.len() + sprite_count > MAX_PAINTED_GLYPHS {
            cache.glyphs.clear();
            cache.slab_gen = cache.slab_gen.wrapping_add(1);
            for slot in &mut cache.slots {
                if let Some(entry) = slot
                    && entry.layout.strong_count() == 0
                {
                    *slot = None;
                }
            }
        }
        let glyph_start = cache.glyphs.len();
        cache.glyphs.reserve(sprite_count);
        for op in sprite_ops {
            match op {
                PaintOperation::Primitive(Primitive::MonochromeSprite(s)) => {
                    cache.glyphs.push(CachedGlyph {
                        origin: s.bounds.origin,
                        tile: s.tile,
                    });
                }
                PaintOperation::Primitive(Primitive::SubpixelSprite(s)) => {
                    cache.glyphs.push(CachedGlyph {
                        origin: s.bounds.origin,
                        tile: s.tile,
                    });
                }
                _ => unreachable!(),
            }
        }
        let glyph_end = cache.glyphs.len();
        let (fast_start, fast_end, fast_gen, first_order) = (0, 0, 0, 0);
        let slab_gen = cache.slab_gen;
        let base_slot = set * PAINTED_LINE_WAYS;
        let mut target_slot = None;
        for way in 0..PAINTED_LINE_WAYS {
            let slot_ix = base_slot + way;
            let replaceable = match &cache.slots[slot_ix] {
                None => true,
                Some(existing) => {
                    existing.slab_gen != slab_gen
                        || existing.layout.strong_count() == 0
                        || existing.key == key
                }
            };
            if replaceable {
                target_slot = Some(slot_ix);
                break;
            }
        }
        let target_slot = target_slot.unwrap_or_else(|| {
            let way = cache.next_way[set] as usize & (PAINTED_LINE_WAYS - 1);
            cache.next_way[set] = cache.next_way[set].wrapping_add(1);
            base_slot + way
        });
        cache.slots[target_slot] = Some(PaintedLineEntry {
            key,
            slab_gen,
            fast_gen,
            layout: Arc::downgrade(&line.layout),
            base_origin: origin,
            line_size,
            baseline_y,
            wrap_count: line.layout.wrap_boundaries.len(),
            all_zero_glyph_y,
            unclipped,
            is_subpixel,
            effective_color,
            captured_logical_mask: logical_mask,
            captured_snapped_mask: snapped_mask,
            captured_layer_cover,
            union_bounds,
            glyph_start,
            glyph_end,
            fast_start,
            fast_end,
            fast_order: first_order,
        });
        cache.note_ops_after(window);
    });
    Ok(())
}

/// A text element that can be interacted with.
pub struct InteractiveText {
    element_id: ElementId,
    text: StyledText,
    click_listener:
        Option<Box<dyn Fn(&[Range<usize>], InteractiveTextClickEvent, &mut Window, &mut App)>>,
    hover_listener: Option<Box<dyn Fn(Option<usize>, MouseMoveEvent, &mut Window, &mut App)>>,
    tooltip_builder: Option<Rc<dyn Fn(usize, &mut Window, &mut App) -> Option<AnyView>>>,
    tooltip_id: Option<TooltipId>,
    clickable_ranges: Vec<Range<usize>>,
    fast_clickable_hitboxes: crate::fast::interactive_text::ClickableHitboxes,
}

struct InteractiveTextClickEvent {
    mouse_down_index: usize,
    mouse_up_index: usize,
}

#[doc(hidden)]
#[derive(Default)]
pub struct InteractiveTextState {
    mouse_down_index: Rc<Cell<Option<usize>>>,
    hovered_index: Rc<Cell<Option<usize>>>,
    active_tooltip: Rc<RefCell<Option<ActiveTooltip>>>,
    long_press_tooltip_active: Rc<Cell<bool>>,
}

/// InteractiveTest is a wrapper around StyledText that adds mouse interactions.
impl InteractiveText {
    /// Creates a new InteractiveText from the given text.
    pub fn new(id: impl Into<ElementId>, text: StyledText) -> Self {
        Self {
            element_id: id.into(),
            text,
            click_listener: None,
            hover_listener: None,
            tooltip_builder: None,
            tooltip_id: None,
            clickable_ranges: Vec::new(),
            fast_clickable_hitboxes: crate::fast::interactive_text::ClickableHitboxes::default(),
        }
    }

    /// on_click is called when the user clicks on one of the given ranges, passing the index of
    /// the clicked range.
    pub fn on_click(
        mut self,
        ranges: Vec<Range<usize>>,
        listener: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.click_listener = Some(Box::new(move |ranges, event, window, cx| {
            for (range_ix, range) in ranges.iter().enumerate() {
                if range.contains(&event.mouse_down_index) && range.contains(&event.mouse_up_index)
                {
                    listener(range_ix, window, cx);
                }
            }
        }));
        self.clickable_ranges = ranges;
        self
    }

    /// on_hover is called when the mouse moves over a character within the text, passing the
    /// index of the hovered character, or None if the mouse leaves the text.
    pub fn on_hover(
        mut self,
        listener: impl Fn(Option<usize>, MouseMoveEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.hover_listener = Some(Box::new(listener));
        self
    }

    /// tooltip lets you specify a tooltip for a given character index in the string.
    pub fn tooltip(
        mut self,
        builder: impl Fn(usize, &mut Window, &mut App) -> Option<AnyView> + 'static,
    ) -> Self {
        self.tooltip_builder = Some(Rc::new(builder));
        self
    }
}

impl Element for InteractiveText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.element_id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        Some(accesskit::Role::Label)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_value(self.text.text.to_string());
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.text.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        window.with_optional_element_state::<InteractiveTextState, _>(
            global_id,
            |interactive_state, window| {
                let mut interactive_state = interactive_state
                    .map(|interactive_state| interactive_state.unwrap_or_default());

                if let Some(interactive_state) = interactive_state.as_mut() {
                    if self.tooltip_builder.is_some() {
                        self.tooltip_id =
                            set_tooltip_on_window(&interactive_state.active_tooltip, window);
                    } else {
                        // If there is no longer a tooltip builder, remove the active tooltip.
                        interactive_state.long_press_tooltip_active.set(false);
                        interactive_state.active_tooltip.take();
                    }
                }

                self.text
                    .prepaint(None, inspector_id, bounds, state, window, cx);
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                crate::fast::interactive_text::insert_clickable_hitboxes(
                    &mut self.fast_clickable_hitboxes,
                    self.text.layout(),
                    &self.clickable_ranges,
                    window,
                );
                (hitbox, interactive_state)
            },
        )
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current_view = window.current_view();
        let text_layout = self.text.layout().clone();
        window.with_element_state::<InteractiveTextState, _>(
            global_id.unwrap(),
            |interactive_state, window| {
                let interactive_state = interactive_state.unwrap_or_default();
                if let Some(click_listener) = self.click_listener.take() {
                    crate::fast::interactive_text::set_clickable_cursor(
                        &self.fast_clickable_hitboxes,
                        window,
                    );

                    let text_layout = text_layout.clone();
                    let mouse_down = interactive_state.mouse_down_index.clone();
                    if let Some(mouse_down_index) = mouse_down.get() {
                        let hitbox = hitbox.clone();
                        let clickable_ranges = mem::take(&mut self.clickable_ranges);
                        window.on_mouse_event(
                            move |event: &MouseUpEvent, phase, window: &mut Window, cx| {
                                if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                                    if let Ok(mouse_up_index) =
                                        text_layout.index_for_position(event.position)
                                    {
                                        click_listener(
                                            &clickable_ranges,
                                            InteractiveTextClickEvent {
                                                mouse_down_index,
                                                mouse_up_index,
                                            },
                                            window,
                                            cx,
                                        )
                                    }

                                    mouse_down.take();
                                    window.refresh();
                                }
                            },
                        );
                    } else {
                        let hitbox = hitbox.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                            if phase == DispatchPhase::Bubble
                                && hitbox.is_hovered(window)
                                && let Ok(mouse_down_index) =
                                    text_layout.index_for_position(event.position)
                            {
                                mouse_down.set(Some(mouse_down_index));
                                window.refresh();
                            }
                        });
                    }
                }

                if let Some(hover_listener) = self.hover_listener.take() {
                    window.on_mouse_event({
                        let hitbox = hitbox.clone();
                        let text_layout = text_layout.clone();
                        let hovered_index = interactive_state.hovered_index.clone();
                        move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                                let current = hovered_index.get();
                                let updated = text_layout.index_for_position(event.position).ok();
                                if current != updated {
                                    hovered_index.set(updated);
                                    hover_listener(updated, event.clone(), window, cx);
                                    cx.notify(current_view);
                                }
                            }
                        }
                    });
                } else {
                    interactive_state.hovered_index.set(None);
                }

                if let Some(tooltip_builder) = self.tooltip_builder.clone() {
                    let active_tooltip = interactive_state.active_tooltip.clone();
                    let build_tooltip = Rc::new({
                        let tooltip_is_hoverable = false;
                        let text_layout = text_layout.clone();
                        move |window: &mut Window, cx: &mut App| {
                            text_layout
                                .index_for_position(window.mouse_position())
                                .ok()
                                .and_then(|position| tooltip_builder(position, window, cx))
                                .map(|view| (view, tooltip_is_hoverable))
                        }
                    });

                    // Use bounds instead of testing hitbox since this is called during prepaint.
                    let check_is_hovered_during_prepaint = Rc::new({
                        let source_bounds = hitbox.bounds;
                        let text_layout = text_layout.clone();
                        let pending_mouse_down = interactive_state.mouse_down_index.clone();
                        move |window: &Window| {
                            !window.pointer_exited()
                                && text_layout
                                    .index_for_position(window.mouse_position())
                                    .is_ok()
                                && source_bounds.contains(&window.mouse_position())
                                && pending_mouse_down.get().is_none()
                        }
                    });

                    let check_is_hovered = Rc::new({
                        let hitbox = hitbox.clone();
                        let text_layout = text_layout.clone();
                        let pending_mouse_down = interactive_state.mouse_down_index.clone();
                        move |window: &Window| {
                            text_layout
                                .index_for_position(window.mouse_position())
                                .is_ok()
                                && hitbox.is_hovered(window)
                                && pending_mouse_down.get().is_none()
                        }
                    });

                    register_tooltip_mouse_handlers(
                        &active_tooltip,
                        self.tooltip_id,
                        build_tooltip,
                        check_is_hovered,
                        check_is_hovered_during_prepaint,
                        interactive_state.long_press_tooltip_active.clone(),
                        None,
                        window,
                    );
                }

                self.text
                    .paint(None, inspector_id, bounds, &mut (), &mut (), window, cx);

                ((), interactive_state)
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_into_element_for() {
        use crate::{ParentElement as _, SharedString, div};
        use std::borrow::Cow;

        let _ = div().child("static str");
        let _ = div().child("String".to_string());
        let _ = div().child(Cow::Borrowed("Cow"));
        let _ = div().child(SharedString::from("SharedString"));
    }

    #[test]
    fn text_macro_id() {
        // one call to `text!` = one id
        fn make_text_stable_id(happy: bool) -> Text {
            text!(if happy { "happy" } else { "sad" })
        }

        // two calls to `text!` = two ids
        fn make_text_unstable_id(happy: bool) -> Text {
            if happy { text!("happy") } else { text!("sad") }
        }

        assert_eq!(make_text_stable_id(false).id, make_text_stable_id(true).id);
        assert_ne!(
            make_text_unstable_id(false).id,
            make_text_unstable_id(true).id
        );
    }

    #[test]
    fn ascii_wrap_boundaries_match_line_layout_wrap() {
        let samples = [
            "Paragraph 08: The quick brown fox jumps over the lazy dog while GPUI renders crisp typography across multiple wrapped lines at 120Hz.abcdefgh",
            "  leading spaces and   multiple   spaces  ",
            "a_very_long_single_word_without_any_spaces_at_all_1234567890",
            "punctuation: one, two; three. four_five 120.50: ok.",
            "short",
        ];
        let mut scratch = crate::WrapScratch::default();
        for sample in samples {
            assert!(is_safe_ascii_wrap(sample.as_bytes()));
            let glyphs: Vec<ShapedGlyph> = sample
                .bytes()
                .enumerate()
                .map(|(i, _)| ShapedGlyph {
                    id: GlyphId(i as u32),
                    position: point(px(i as f32 * 7.5), px(0.0)),
                    index: i,
                    is_emoji: false,
                })
                .collect();
            let layout = LineLayout {
                font_size: px(14.0),
                width: px(sample.len() as f32 * 7.5),
                ascent: px(11.0),
                descent: px(3.0),
                runs: vec![ShapedRun {
                    font_id: FontId(0),
                    glyphs,
                }],
                len: sample.len(),
            };
            for wrap_w in [20.0, 50.0, 120.0, 260.0, 600.0] {
                for max_lines in [None, Some(1), Some(2), Some(3)] {
                    let expected =
                        layout.compute_wrap_boundaries(sample, px(wrap_w), max_lines, &mut scratch);
                    let mut actual = SmallVec::new();
                    compute_ascii_wrap_boundaries(
                        sample.as_bytes(),
                        &layout.runs[0].glyphs,
                        layout.width,
                        px(wrap_w),
                        max_lines,
                        &mut actual,
                    );
                    assert_eq!(
                        actual, expected,
                        "{sample:?} wrap={wrap_w} max={max_lines:?}"
                    );
                }
            }
        }
    }
}
