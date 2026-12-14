use crate::{
    AbsoluteLength, AlignContent, AlignItems, AlignSelf, AnyElement, App, AvailableSpace, Bounds,
    DefiniteLength, Display, Edges, EdgesRefinement, ElementId, FlexDirection, FlexWrap,
    GlobalElementId, HitboxBehavior, InteractiveElement as _, JustifyContent, LayoutId, Length,
    Overflow, Pixels, Point, Position, SharedString, Size, Style, WhiteSpace, Window,
    elements::{
        BORDER_BOTTOM_1, BORDER_LEFT_1, BORDER_RIGHT_1, BORDER_TOP_1, Div, DivChildren,
        Interactivity, PooledLayoutIds, ScrollHandle, Stateful, take_layout_ids_vec,
    },
    point, px, rems, size,
    style::{
        CompactLen, FAST_BIT_DISPLAY, FAST_BIT_FLEX_DIR, FAST_BIT_FLEX_PRESET, FAST_BIT_FLEX_WRAP,
        FAST_BIT_GAP, FAST_BIT_HEIGHT, FAST_BIT_HOVER_BG, FAST_BIT_OVERFLOW_X, FAST_BIT_OVERFLOW_Y,
        FAST_BIT_PAD_X, FAST_BIT_PAD_Y, FAST_BIT_TEXT_REM, FAST_BIT_TEXT_SIZE, FAST_BIT_WIDTH,
        FastFlex,
    },
    util::{round_half_toward_zero, round_stroke_to_device_pixel, round_to_device_pixel},
};
use std::{cell::RefCell, ops::Range};

pub(crate) const LAZY_LAYOUT_MIN_CHILDREN: usize = 16;
pub(crate) const PREPAINT_CULL_MIN_CHILDREN: usize = 16;

const DEFAULT_OVERSCAN_PX: f32 = 64.0;
const PREPAINT_BLEED_PX: f32 = 4.0;
const MAX_EXACT_DP: f32 = 8_000_000.0;

#[cfg(test)]
thread_local! {
    static SCROLL_CULL_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

#[inline(always)]
fn is_enabled() -> bool {
    #[cfg(test)]
    {
        SCROLL_CULL_ENABLED.with(|enabled| enabled.get())
    }
    #[cfg(not(test))]
    {
        true
    }
}

thread_local! {
    #[allow(clippy::vec_box)]
    static SCROLL_CULL_POOL: RefCell<Vec<Box<ScrollCullState>>> = const { RefCell::new(Vec::new()) };
}

pub(crate) struct ScrollCullBox(Option<Box<ScrollCullState>>);

impl ScrollCullBox {
    fn new(state: ScrollCullState) -> Self {
        let mut boxed = SCROLL_CULL_POOL
            .try_with(|pool| pool.borrow_mut().pop())
            .ok()
            .flatten()
            .unwrap_or_else(|| Box::new(ScrollCullState::Empty));
        *boxed = state;
        Self(Some(boxed))
    }

    #[inline(always)]
    pub(crate) fn as_ref(&self) -> &ScrollCullState {
        self.0.as_deref().unwrap()
    }

    #[inline(always)]
    pub(crate) fn as_mut(&mut self) -> &mut ScrollCullState {
        self.0.as_deref_mut().unwrap()
    }
}

impl Drop for ScrollCullBox {
    fn drop(&mut self) {
        if let Some(mut boxed) = self.0.take() {
            *boxed = ScrollCullState::Empty;
            let _ = SCROLL_CULL_POOL.try_with(|pool| {
                let mut pool = pool.borrow_mut();
                if pool.len() < 64 {
                    pool.push(boxed);
                }
            });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollAxis {
    Vertical,
    Horizontal,
}

pub(crate) enum ScrollCullState {
    Empty,
    Lazy(Box<LazyLayoutPlan>),
    PrepaintRange(Range<usize>),
    PrepaintIndices(Vec<usize>),
}

#[derive(Clone, Copy, Debug)]
struct ContainerAxisLayout {
    axis: ScrollAxis,
    is_block: bool,
    scroll_cross: bool,
    gap_dp: f32,
    pad_start_dp: f32,
    pad_end_dp: f32,
    border_start_dp: f32,
    cross_pad_start_dp: f32,
    cross_pad_end_dp: f32,
    cross_border_start_dp: f32,
    cross_border_end_dp: f32,
    align_items: Option<AlignItems>,
    definite_main_px: Option<f32>,
    definite_cross_px: Option<f32>,
    container_cross_constrained: bool,
    uses_rems: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ChildCross {
    Full,
    FixedDp {
        dp: f32,
        m_start_dp: f32,
        m_end_dp: f32,
    },
}

#[derive(Clone, Copy, Debug)]
struct ChildMainMetrics {
    m_start_dp: f32,
    main_dp: f32,
    m_end_dp: f32,
    cross: ChildCross,
    uses_rems: bool,
}

enum ChildPositions {
    Uniform {
        count: usize,
        m_start_dp: f32,
        main_dp: f32,
        m_end_dp: f32,
        stride_dp: f32,
    },
    Variable {
        starts_dp: Vec<f32>,
        m_starts_dp: Vec<f32>,
        mains_dp: Vec<f32>,
        m_ends_dp: Vec<f32>,
    },
}

impl ChildPositions {
    #[inline(always)]
    fn len(&self) -> usize {
        match self {
            Self::Uniform { count, .. } => *count,
            Self::Variable { starts_dp, .. } => starts_dp.len(),
        }
    }

    #[inline(always)]
    fn outer_start_dp(&self, index: usize) -> f32 {
        match self {
            Self::Uniform { stride_dp, .. } => index as f32 * *stride_dp,
            Self::Variable { starts_dp, .. } => starts_dp[index],
        }
    }

    #[inline(always)]
    fn margin_start_dp(&self, index: usize) -> f32 {
        match self {
            Self::Uniform { m_start_dp, .. } => *m_start_dp,
            Self::Variable { m_starts_dp, .. } => m_starts_dp[index],
        }
    }

    #[inline(always)]
    fn main_dp(&self, index: usize) -> f32 {
        match self {
            Self::Uniform { main_dp, .. } => *main_dp,
            Self::Variable { mains_dp, .. } => mains_dp[index],
        }
    }

    #[inline(always)]
    fn margin_end_dp(&self, index: usize) -> f32 {
        match self {
            Self::Uniform { m_end_dp, .. } => *m_end_dp,
            Self::Variable { m_ends_dp, .. } => m_ends_dp[index],
        }
    }

    #[inline(always)]
    fn outer_end_dp(&self, index: usize) -> f32 {
        self.outer_start_dp(index)
            + self.margin_start_dp(index)
            + self.main_dp(index)
            + self.margin_end_dp(index)
    }

    #[inline(always)]
    fn border_range_dp(&self, index: usize) -> (f32, f32) {
        let start = self.outer_start_dp(index) + self.margin_start_dp(index);
        (start, start + self.main_dp(index))
    }

    #[inline(always)]
    fn content_span_dp(&self) -> f32 {
        let n = self.len();
        if n == 0 {
            0.0
        } else {
            (self.border_range_dp(n - 1).1 - self.border_range_dp(0).0).max(0.0)
        }
    }

    fn visible_range_dp(&self, min_dp: f32, max_dp: f32) -> Range<usize> {
        let n = self.len();
        if n == 0 || max_dp <= min_dp {
            return 0..0;
        }
        match self {
            Self::Uniform {
                count,
                m_start_dp,
                main_dp,
                stride_dp,
                ..
            } => {
                if *stride_dp <= 0.0 {
                    return 0..*count;
                }
                let start = if min_dp <= *m_start_dp + *main_dp {
                    0
                } else {
                    let raw = ((min_dp - *m_start_dp - *main_dp) / *stride_dp).floor() as isize + 1;
                    raw.clamp(0, *count as isize) as usize
                };
                let mut start = start;
                while start > 0 && self.border_range_dp(start - 1).1 > min_dp {
                    start -= 1;
                }
                while start < *count && self.border_range_dp(start).1 <= min_dp {
                    start += 1;
                }
                if start >= *count {
                    return *count..*count;
                }
                let raw_end = if max_dp <= *m_start_dp {
                    0
                } else {
                    ((max_dp - *m_start_dp) / *stride_dp).ceil() as isize
                };
                let mut end = raw_end.clamp(start as isize, *count as isize) as usize;
                while end < *count && self.border_range_dp(end).0 < max_dp {
                    end += 1;
                }
                while end > start && self.border_range_dp(end - 1).0 >= max_dp {
                    end -= 1;
                }
                start..end
            }
            Self::Variable {
                starts_dp,
                m_starts_dp,
                mains_dp,
                ..
            } => {
                let mut lo = 0usize;
                let mut hi = n;
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    let border_end = starts_dp[mid] + m_starts_dp[mid] + mains_dp[mid];
                    if border_end <= min_dp {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                let start = lo;
                let mut end_lo = start;
                let mut end_hi = n;
                while end_lo < end_hi {
                    let mid = end_lo + (end_hi - end_lo) / 2;
                    let border_start = starts_dp[mid] + m_starts_dp[mid];
                    if border_start < max_dp {
                        end_lo = mid + 1;
                    } else {
                        end_hi = mid;
                    }
                }
                start..end_lo
            }
        }
    }
}

enum CrossSummary {
    Uniform(ChildCross),
    Mixed {
        any_full: bool,
        max_fixed_dp: f32,
        uniform_fixed_margin: Option<(f32, f32)>,
        per_child: Option<Vec<ChildCross>>,
    },
}

impl CrossSummary {
    fn spacer_cross(&self) -> (bool, f32, (f32, f32)) {
        match self {
            Self::Uniform(ChildCross::Full) => (true, 0.0, (0.0, 0.0)),
            Self::Uniform(ChildCross::FixedDp {
                dp,
                m_start_dp,
                m_end_dp,
            }) => (false, *dp, (*m_start_dp, *m_end_dp)),
            Self::Mixed {
                any_full,
                max_fixed_dp,
                uniform_fixed_margin,
                ..
            } => (
                *any_full,
                *max_fixed_dp,
                uniform_fixed_margin.unwrap_or((0.0, 0.0)),
            ),
        }
    }

    fn child_cross(&self, index: usize) -> ChildCross {
        match self {
            Self::Uniform(c) => *c,
            Self::Mixed {
                per_child: Some(vec),
                ..
            } => vec[index],
            Self::Mixed {
                any_full,
                max_fixed_dp,
                uniform_fixed_margin,
                per_child: None,
            } => {
                if *any_full {
                    ChildCross::Full
                } else {
                    let (m_start_dp, m_end_dp) = uniform_fixed_margin.unwrap_or((0.0, 0.0));
                    ChildCross::FixedDp {
                        dp: *max_fixed_dp,
                        m_start_dp,
                        m_end_dp,
                    }
                }
            }
        }
    }
}

pub(crate) struct LazyLayoutPlan {
    axis: ScrollAxis,
    is_block: bool,
    scale_factor: f32,
    gap_dp: f32,
    pad_start_dp: f32,
    border_start_dp: f32,
    cross_pad_start_dp: f32,
    cross_pad_end_dp: f32,
    cross_border_start_dp: f32,
    cross_border_end_dp: f32,
    align_items: Option<AlignItems>,
    positions: ChildPositions,
    cross: CrossSummary,
    laid_out_range: Range<usize>,
    has_leading_spacer: bool,
    prepainted_range: Range<usize>,
    verified_cross_px: Option<f32>,
}

#[derive(Clone, Copy)]
struct SpacerSpec {
    size_dp: f32,
    m_start_dp: f32,
    m_end_dp: f32,
}

#[inline]
fn resolve_absolute_dp(
    len: AbsoluteLength,
    rem_size: Pixels,
    scale_factor: f32,
    uses_rems: &mut bool,
) -> f32 {
    match len {
        AbsoluteLength::Pixels(p) => round_to_device_pixel(p.0, scale_factor),
        AbsoluteLength::Rems(r) => {
            *uses_rems = true;
            round_to_device_pixel(r.0 * rem_size.0, scale_factor)
        }
    }
}

#[inline]
fn resolve_definite_absolute_dp(
    len: DefiniteLength,
    rem_size: Pixels,
    scale_factor: f32,
    uses_rems: &mut bool,
) -> Option<f32> {
    match len {
        DefiniteLength::Absolute(a) => {
            Some(resolve_absolute_dp(a, rem_size, scale_factor, uses_rems))
        }
        DefiniteLength::Fraction(_) => None,
    }
}

#[inline]
fn resolve_nonneg_margin_dp(
    len: Option<Length>,
    rem_size: Pixels,
    scale_factor: f32,
    uses_rems: &mut bool,
) -> Option<f32> {
    match len {
        None => Some(0.0),
        Some(Length::Definite(DefiniteLength::Absolute(a))) => {
            let v = a.to_pixels(rem_size).0;
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            if matches!(a, AbsoluteLength::Rems(_)) {
                *uses_rems = true;
            }
            Some(round_to_device_pixel(v, scale_factor))
        }
        Some(Length::Auto | Length::Definite(DefiniteLength::Fraction(_))) => None,
    }
}

#[inline]
fn resolve_border_dp(
    len: Option<AbsoluteLength>,
    rem_size: Pixels,
    scale_factor: f32,
    uses_rems: &mut bool,
) -> f32 {
    match len {
        None => 0.0,
        Some(a) => {
            if matches!(a, AbsoluteLength::Rems(_)) {
                *uses_rems = true;
            }
            round_stroke_to_device_pixel(a.to_pixels(rem_size).0, scale_factor)
        }
    }
}

#[inline]
fn resolve_padding_opt_dp(
    len: Option<DefiniteLength>,
    rem_size: Pixels,
    scale_factor: f32,
    uses_rems: &mut bool,
) -> Option<f32> {
    match len {
        None => Some(0.0),
        Some(d) => resolve_definite_absolute_dp(d, rem_size, scale_factor, uses_rems),
    }
}

#[inline]
fn margins_are_nonneg_or_unset(margin: &EdgesRefinement<Length>) -> bool {
    let ok = |edge: Option<Length>| match edge {
        None | Some(Length::Auto) => true,
        Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p)))) => p.0 >= 0.0,
        Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Rems(r)))) => r.0 >= 0.0,
        Some(Length::Definite(DefiniteLength::Fraction(f))) => f >= 0.0,
    };
    ok(margin.top) && ok(margin.bottom) && ok(margin.left) && ok(margin.right)
}

#[inline]
fn inset_is_empty(inset: &EdgesRefinement<Length>) -> bool {
    inset.top.is_none() && inset.bottom.is_none() && inset.left.is_none() && inset.right.is_none()
}

#[inline]
pub(crate) fn is_pure_interactivity(i: &Interactivity) -> bool {
    if i.element_id.is_some()
        || i.key_context.is_some()
        || i.focusable
        || i.tracked_focus_handle.is_some()
        || i.tracked_scroll_handle.is_some()
        || i.scroll_anchor.is_some()
        || i.scroll_offset.is_some()
        || i.group.is_some()
        || i.focus_style.is_some()
        || i.in_focus_style.is_some()
        || i.focus_visible_style.is_some()
        || i.hover_style.is_some()
        || i.group_hover_style.is_some()
        || i.active_style.is_some()
        || i.group_active_style.is_some()
        || !i.drag_over_styles.is_empty()
        || !i.group_drag_over_styles.is_empty()
        || !i.mouse_down_listeners.is_empty()
        || !i.mouse_up_listeners.is_empty()
        || !i.mouse_pressure_listeners.is_empty()
        || !i.mouse_move_listeners.is_empty()
        || !i.mouse_exit_listeners.is_empty()
        || !i.file_drop_exit_listeners.is_empty()
        || !i.scroll_listeners.is_empty()
        || !i.pinch_listeners.is_empty()
        || !i.back_gesture_listeners.is_empty()
        || !i.key_down_listeners.is_empty()
        || !i.key_up_listeners.is_empty()
        || !i.modifiers_changed_listeners.is_empty()
        || !i.action_listeners.is_empty()
        || !i.drop_listeners.is_empty()
        || i.can_drop_predicate.is_some()
        || !i.click_listeners.is_empty()
        || !i.aux_click_listeners.is_empty()
        || i.drag_listener.is_some()
        || i.hover_listener.is_some()
        || i.tooltip_builder.is_some()
        || i.window_control.is_some()
        || i.hitbox_behavior != HitboxBehavior::Normal
        || i.tab_index.is_some()
        || i.tab_group
        || i.tab_stop
        || !i.a11y_action_listeners.is_empty()
        || i.a11y_synthetic_children.is_some()
        || i.report_active_descendant_focus
        || i.override_role.is_some()
    {
        return false;
    }
    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    if i.debug_selector.is_some() {
        return false;
    }
    let s = &i.base_style;
    if s.position == Some(Position::Absolute)
        || !inset_is_empty(&s.inset)
        || s.overflow.x == Some(Overflow::Scroll)
        || s.overflow.y == Some(Overflow::Scroll)
        || s.box_shadow.as_ref().is_some_and(|v| !v.is_empty())
        || s.scale.is_some()
        || s.scale_xy.is_some()
        || s.rotation.is_some()
        || s.mouse_cursor.is_some()
        || !margins_are_nonneg_or_unset(&s.margin)
    {
        return false;
    }
    #[cfg(debug_assertions)]
    if s.debug == Some(true) || s.debug_below == Some(true) {
        return false;
    }
    true
}

#[inline]
fn is_pure_children(children: &mut DivChildren) -> bool {
    match children {
        DivChildren::Empty | DivChildren::Text(_) => true,
        DivChildren::One(child) => is_pure_any_element(child),
        DivChildren::Many(children) => {
            for child in &mut children.0 {
                if !is_pure_any_element(child) {
                    return false;
                }
            }
            true
        }
        DivChildren::Divs(divs) => {
            for child in &mut divs.0 {
                if !is_pure_div_subtree(&mut child.div) {
                    return false;
                }
            }
            true
        }
    }
}

#[inline]
fn div_clips_axis(div: &Div, axis: ScrollAxis) -> bool {
    if let Some(interactivity) = div
        .extra
        .0
        .as_deref()
        .and_then(|e| e.interactivity.as_deref())
    {
        let overflow = match axis {
            ScrollAxis::Vertical => interactivity.base_style.overflow.y,
            ScrollAxis::Horizontal => interactivity.base_style.overflow.x,
        };
        return matches!(overflow, Some(Overflow::Hidden | Overflow::Scroll));
    }
    let layout = &div.fast.layout;
    match axis {
        ScrollAxis::Vertical => {
            layout.bits & FAST_BIT_OVERFLOW_Y != 0 && layout.overflow_y != Overflow::Visible
        }
        ScrollAxis::Horizontal => {
            layout.bits & FAST_BIT_OVERFLOW_X != 0 && layout.overflow_x != Overflow::Visible
        }
    }
}

#[derive(Clone, Copy)]
struct TextContainmentCtx {
    font_size: AbsoluteLength,
    line_height: DefiniteLength,
    white_space: WhiteSpace,
    line_clamp: Option<usize>,
    rem_size: Pixels,
    scale_factor: f32,
}

impl TextContainmentCtx {
    fn from_window_and_style(window: &Window, style: &Style) -> Self {
        let base = window.text_style();
        Self {
            font_size: style.text.font_size.unwrap_or(base.font_size),
            line_height: style.text.line_height.unwrap_or(base.line_height),
            white_space: style.text.white_space.unwrap_or(base.white_space),
            line_clamp: style.text.line_clamp.or(base.line_clamp),
            rem_size: window.current_rem_size(),
            scale_factor: window.scale_factor(),
        }
    }

    fn refine_from_div(self, div: &Div) -> Self {
        if let Some(interactivity) = div
            .extra
            .0
            .as_deref()
            .and_then(|e| e.interactivity.as_deref())
        {
            let t = &interactivity.base_style.text;
            Self {
                font_size: t.font_size.unwrap_or(self.font_size),
                line_height: t.line_height.unwrap_or(self.line_height),
                white_space: t.white_space.unwrap_or(self.white_space),
                line_clamp: t.line_clamp.or(self.line_clamp),
                ..self
            }
        } else if div.fast.layout.bits & FAST_BIT_TEXT_SIZE != 0 {
            let font_size = if div.fast.layout.bits & FAST_BIT_TEXT_REM != 0 {
                AbsoluteLength::Rems(rems(div.fast.text_size))
            } else {
                AbsoluteLength::Pixels(px(div.fast.text_size))
            };
            Self { font_size, ..self }
        } else {
            self
        }
    }

    #[inline]
    fn snap_px(self, v: f32) -> f32 {
        round_to_device_pixel(v, self.scale_factor) / self.scale_factor
    }

    #[inline]
    fn snap_stroke_px(self, v: f32) -> f32 {
        round_stroke_to_device_pixel(v, self.scale_factor) / self.scale_factor
    }

    fn font_px(self) -> f32 {
        self.font_size.to_pixels(self.rem_size).0
    }

    fn line_height_px(self) -> f32 {
        let raw = self.line_height.to_pixels(self.font_size, self.rem_size).0;
        let logical_round = raw.round();
        let dp_ceil = (raw * self.scale_factor).ceil() / self.scale_factor;
        logical_round.max(dp_ceil)
    }
}

#[inline]
fn resolve_len_opt_px(
    len: Option<Length>,
    basis_px: Option<f32>,
    text_ctx: TextContainmentCtx,
) -> Option<Option<f32>> {
    match len {
        None | Some(Length::Auto) => Some(None),
        Some(Length::Definite(DefiniteLength::Absolute(a))) => {
            let v = a.to_pixels(text_ctx.rem_size).0;
            if v.is_finite() && v >= 0.0 {
                Some(Some(text_ctx.snap_px(v)))
            } else {
                None
            }
        }
        Some(Length::Definite(DefiniteLength::Fraction(f))) => {
            let basis = basis_px?;
            if f.is_finite() && (0.0..=1.0).contains(&f) {
                Some(Some(
                    (basis * f * text_ctx.scale_factor).ceil() / text_ctx.scale_factor,
                ))
            } else {
                None
            }
        }
    }
}

#[inline]
fn resolve_compact_len_px(
    len: CompactLen,
    basis_px: Option<f32>,
    text_ctx: TextContainmentCtx,
) -> Option<Option<f32>> {
    match len {
        CompactLen::Auto => Some(None),
        CompactLen::Px(v) => {
            if v.is_finite() && v >= 0.0 {
                Some(Some(text_ctx.snap_px(v)))
            } else {
                None
            }
        }
        CompactLen::Rem(r) => {
            let v = r * text_ctx.rem_size.0;
            if v.is_finite() && v >= 0.0 {
                Some(Some(text_ctx.snap_px(v)))
            } else {
                None
            }
        }
        CompactLen::Frac(f) => {
            let basis = basis_px?;
            if f.is_finite() && (0.0..=1.0).contains(&f) {
                Some(Some(
                    (basis * f * text_ctx.scale_factor).ceil() / text_ctx.scale_factor,
                ))
            } else {
                None
            }
        }
    }
}

#[inline]
fn resolve_nonneg_abs_len_opt(len: Option<Length>, text_ctx: TextContainmentCtx) -> Option<f32> {
    match len {
        None => Some(0.0),
        Some(Length::Definite(DefiniteLength::Absolute(a))) => {
            let v = a.to_pixels(text_ctx.rem_size).0;
            if v.is_finite() && v >= 0.0 {
                Some(text_ctx.snap_px(v))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[inline]
fn resolve_nonneg_def_len_opt(
    len: Option<DefiniteLength>,
    text_ctx: TextContainmentCtx,
) -> Option<f32> {
    match len {
        None => Some(0.0),
        Some(DefiniteLength::Absolute(a)) => {
            let v = a.to_pixels(text_ctx.rem_size).0;
            if v.is_finite() && v >= 0.0 {
                Some(text_ctx.snap_px(v))
            } else {
                None
            }
        }
        Some(DefiniteLength::Fraction(_)) => None,
    }
}

#[inline]
fn resolve_nonneg_border_opt(
    len: Option<AbsoluteLength>,
    text_ctx: TextContainmentCtx,
) -> Option<f32> {
    match len {
        None => Some(0.0),
        Some(a) => {
            let v = a.to_pixels(text_ctx.rem_size).0;
            if v.is_finite() && v >= 0.0 {
                Some(text_ctx.snap_stroke_px(v))
            } else {
                None
            }
        }
    }
}

#[inline]
fn resolve_compact_nonneg_abs(len: CompactLen, text_ctx: TextContainmentCtx) -> Option<f32> {
    match len {
        CompactLen::Auto => Some(0.0),
        CompactLen::Px(v) => {
            if v.is_finite() && v >= 0.0 {
                Some(text_ctx.snap_px(v))
            } else {
                None
            }
        }
        CompactLen::Rem(r) => {
            let v = r * text_ctx.rem_size.0;
            if v.is_finite() && v >= 0.0 {
                Some(text_ctx.snap_px(v))
            } else {
                None
            }
        }
        CompactLen::Frac(_) => None,
    }
}

fn conservative_char_width_px(ch: char, font_px: f32) -> f32 {
    if ch.is_ascii() {
        font_px * 1.05
    } else {
        font_px * 1.5
    }
}

fn wrap_lines_upper_bound(text: &str, font_px: f32, max_width_px: f32) -> Option<usize> {
    if !font_px.is_finite() || font_px <= 0.0 || !max_width_px.is_finite() || max_width_px <= 0.0 {
        return None;
    }
    let space_w = font_px * 1.05;
    let mut total_lines = 0usize;
    for hard_line in text.split('\n') {
        total_lines += 1;
        let mut cur_w = 0.0f32;
        let mut first_word = true;
        for word in hard_line.split_whitespace() {
            let word_w: f32 = word
                .chars()
                .map(|c| conservative_char_width_px(c, font_px))
                .sum();
            if first_word {
                first_word = false;
                if word_w <= max_width_px {
                    cur_w = word_w;
                } else {
                    let extra = (word_w / max_width_px).ceil() as usize;
                    total_lines += extra.saturating_sub(1);
                    cur_w = word_w - (extra.saturating_sub(1) as f32) * max_width_px;
                }
            } else if cur_w + space_w + word_w <= max_width_px {
                cur_w += space_w + word_w;
            } else {
                total_lines += 1;
                if word_w <= max_width_px {
                    cur_w = word_w;
                } else {
                    let extra = (word_w / max_width_px).ceil() as usize;
                    total_lines += extra.saturating_sub(1);
                    cur_w = word_w - (extra.saturating_sub(1) as f32) * max_width_px;
                }
            }
        }
    }
    Some(total_lines)
}

fn text_extent_px(
    text: &str,
    axis: ScrollAxis,
    budget_px: f32,
    text_ctx: TextContainmentCtx,
    cross_avail_px: Option<f32>,
    used_cross_bound: &mut bool,
) -> Option<f32> {
    match axis {
        ScrollAxis::Vertical => {
            let line_h = text_ctx.line_height_px();
            if !line_h.is_finite() || line_h < 0.0 {
                return None;
            }
            let hard_lines = 1 + text.as_bytes().iter().filter(|&&b| b == b'\n').count();
            let lines = if text_ctx.white_space == WhiteSpace::Nowrap {
                hard_lines
            } else if let Some(clamp) = text_ctx.line_clamp {
                let avail_w = cross_avail_px?;
                *used_cross_bound = true;
                let wrapped = wrap_lines_upper_bound(text, text_ctx.font_px(), avail_w)?;
                wrapped.min(clamp.max(hard_lines))
            } else {
                let avail_w = cross_avail_px?;
                *used_cross_bound = true;
                wrap_lines_upper_bound(text, text_ctx.font_px(), avail_w)?
            };
            let ext = lines as f32 * line_h;
            if ext <= budget_px { Some(ext) } else { None }
        }
        ScrollAxis::Horizontal => {
            let font_px = text_ctx.font_px();
            if !font_px.is_finite() || font_px < 0.0 {
                return None;
            }
            let max_w: f32 = if text_ctx.white_space == WhiteSpace::Nowrap {
                text.split('\n')
                    .map(|line| {
                        line.chars()
                            .map(|c| conservative_char_width_px(c, font_px))
                            .sum::<f32>()
                    })
                    .fold(0.0f32, f32::max)
            } else {
                text.split_whitespace()
                    .map(|word| {
                        word.chars()
                            .map(|c| conservative_char_width_px(c, font_px))
                            .sum::<f32>()
                    })
                    .fold(0.0f32, f32::max)
            };
            if max_w <= budget_px {
                Some(max_w)
            } else {
                None
            }
        }
    }
}

fn leaf_styled_extent(
    s: &crate::StyleRefinement,
    axis: ScrollAxis,
    basis_px: Option<f32>,
    budget_px: f32,
    text_ctx: TextContainmentCtx,
) -> Option<f32> {
    let (sz, min_sz, m_start, m_end) = match axis {
        ScrollAxis::Vertical => (
            s.size.height,
            s.min_size.height,
            s.margin.top,
            s.margin.bottom,
        ),
        ScrollAxis::Horizontal => (
            s.size.width,
            s.min_size.width,
            s.margin.left,
            s.margin.right,
        ),
    };
    let margin_sum = resolve_nonneg_abs_len_opt(m_start, text_ctx)?
        + resolve_nonneg_abs_len_opt(m_end, text_ctx)?;
    let size_px = resolve_len_opt_px(sz, basis_px, text_ctx)??;
    let min_px = resolve_len_opt_px(min_sz, basis_px, text_ctx)?.unwrap_or(0.0);
    let total = size_px.max(min_px) + margin_sum;
    if total <= budget_px {
        Some(total)
    } else {
        None
    }
}

fn definite_horizontal_outer_px(
    elem: &mut AnyElement,
    parent_width: Option<f32>,
    text_ctx: TextContainmentCtx,
) -> Option<f32> {
    let inner = elem.0.inner_element();
    let tid = (*inner).type_id();
    if tid == std::any::TypeId::of::<Div>() {
        return definite_div_horizontal_outer_px(
            inner.downcast_mut::<Div>().unwrap(),
            parent_width,
            text_ctx,
        );
    }
    if tid == std::any::TypeId::of::<Stateful<Div>>() {
        return definite_div_horizontal_outer_px(
            &mut inner.downcast_mut::<Stateful<Div>>().unwrap().element,
            parent_width,
            text_ctx,
        );
    }
    if tid == std::any::TypeId::of::<crate::Img>() {
        let img = inner.downcast_ref::<crate::Img>().unwrap();
        if let Some(sz) = img.fast_size_only() {
            return resolve_len_opt_px(sz.width, parent_width, text_ctx)?;
        }
        let s = img.existing_base_style()?;
        if s.flex_basis.is_some() && !matches!(s.flex_basis, Some(Length::Auto)) {
            return None;
        }
        let w = resolve_len_opt_px(s.size.width, parent_width, text_ctx)??;
        let min_w = resolve_len_opt_px(s.min_size.width, parent_width, text_ctx)?.unwrap_or(0.0);
        let m = resolve_nonneg_abs_len_opt(s.margin.left, text_ctx)?
            + resolve_nonneg_abs_len_opt(s.margin.right, text_ctx)?;
        return Some(w.max(min_w) + m);
    }
    if tid == std::any::TypeId::of::<crate::Svg>() {
        let s = &inner
            .downcast_mut::<crate::Svg>()
            .unwrap()
            .interactivity()
            .base_style;
        if s.flex_basis.is_some() && !matches!(s.flex_basis, Some(Length::Auto)) {
            return None;
        }
        let w = resolve_len_opt_px(s.size.width, parent_width, text_ctx)??;
        let min_w = resolve_len_opt_px(s.min_size.width, parent_width, text_ctx)?.unwrap_or(0.0);
        let m = resolve_nonneg_abs_len_opt(s.margin.left, text_ctx)?
            + resolve_nonneg_abs_len_opt(s.margin.right, text_ctx)?;
        return Some(w.max(min_w) + m);
    }
    if tid == std::any::TypeId::of::<crate::Empty>() {
        return Some(0.0);
    }
    None
}

fn definite_div_horizontal_outer_px(
    div: &Div,
    parent_width: Option<f32>,
    text_ctx: TextContainmentCtx,
) -> Option<f32> {
    if let Some(interactivity) = div
        .extra
        .0
        .as_deref()
        .and_then(|e| e.interactivity.as_deref())
    {
        let s = &interactivity.base_style;
        if s.flex_basis.is_some() && !matches!(s.flex_basis, Some(Length::Auto)) {
            return None;
        }
        let w = resolve_len_opt_px(s.size.width, parent_width, text_ctx)??;
        let min_w = resolve_len_opt_px(s.min_size.width, parent_width, text_ctx)?.unwrap_or(0.0);
        let m = resolve_nonneg_abs_len_opt(s.margin.left, text_ctx)?
            + resolve_nonneg_abs_len_opt(s.margin.right, text_ctx)?;
        Some(w.max(min_w) + m)
    } else {
        let layout = &div.fast.layout;
        if layout.bits & FAST_BIT_WIDTH == 0 {
            return None;
        }
        resolve_compact_len_px(layout.width_len(), parent_width, text_ctx)?
    }
}

fn div_inner_width_px(
    div: &Div,
    parent_width: Option<f32>,
    text_ctx: TextContainmentCtx,
) -> Option<f32> {
    if let Some(interactivity) = div
        .extra
        .0
        .as_deref()
        .and_then(|e| e.interactivity.as_deref())
    {
        let s = &interactivity.base_style;
        let m = resolve_nonneg_abs_len_opt(s.margin.left, text_ctx)?
            + resolve_nonneg_abs_len_opt(s.margin.right, text_ctx)?;
        let pb = resolve_nonneg_def_len_opt(s.padding.left, text_ctx)?
            + resolve_nonneg_def_len_opt(s.padding.right, text_ctx)?
            + resolve_nonneg_border_opt(s.border_widths.left, text_ctx)?
            + resolve_nonneg_border_opt(s.border_widths.right, text_ctx)?;
        let outer = match resolve_len_opt_px(s.size.width, parent_width, text_ctx)? {
            Some(w) => w,
            None => (parent_width? - m).max(0.0),
        };
        let outer = match resolve_len_opt_px(s.max_size.width, parent_width, text_ctx)? {
            Some(max_w) => outer.min(max_w),
            None => outer,
        };
        let outer = match resolve_len_opt_px(s.min_size.width, parent_width, text_ctx)? {
            Some(min_w) => outer.max(min_w),
            None => outer,
        };
        Some((outer - pb).max(0.0))
    } else {
        let layout = &div.fast.layout;
        let border_sides = inline_border_1_sides(div).unwrap_or(0);
        let pad_sum = if layout.bits & FAST_BIT_PAD_X != 0 {
            resolve_compact_nonneg_abs(layout.pad_x_len(), text_ctx)? * 2.0
        } else {
            0.0
        };
        let border_count = ((border_sides & BORDER_LEFT_1 != 0) as u8)
            + ((border_sides & BORDER_RIGHT_1 != 0) as u8);
        let pb = pad_sum + text_ctx.snap_stroke_px(1.0) * border_count as f32;
        let outer = if layout.bits & FAST_BIT_WIDTH != 0 {
            match resolve_compact_len_px(layout.width_len(), parent_width, text_ctx)? {
                Some(w) => w,
                None => parent_width?,
            }
        } else {
            parent_width?
        };
        Some((outer - pb).max(0.0))
    }
}

fn div_horizontal_gap_px(div: &Div, text_ctx: TextContainmentCtx) -> Option<f32> {
    if let Some(interactivity) = div
        .extra
        .0
        .as_deref()
        .and_then(|e| e.interactivity.as_deref())
    {
        resolve_nonneg_def_len_opt(interactivity.base_style.gap.width, text_ctx)
    } else if div.fast.layout.bits & FAST_BIT_GAP != 0 {
        resolve_compact_nonneg_abs(div.fast.layout.gap_len(), text_ctx)
    } else {
        Some(0.0)
    }
}

fn any_element_extent(
    elem: &mut AnyElement,
    axis: ScrollAxis,
    basis_px: Option<f32>,
    budget_px: f32,
    text_ctx: TextContainmentCtx,
    cross_avail_px: Option<f32>,
    used_cross_bound: &mut bool,
) -> Option<f32> {
    let inner = elem.0.inner_element();
    let tid = (*inner).type_id();
    if tid == std::any::TypeId::of::<Div>() {
        return div_subtree_extent(
            inner.downcast_mut::<Div>().unwrap(),
            axis,
            basis_px,
            budget_px,
            text_ctx,
            cross_avail_px,
            used_cross_bound,
            false,
        );
    }
    if tid == std::any::TypeId::of::<Stateful<Div>>() {
        return div_subtree_extent(
            &mut inner.downcast_mut::<Stateful<Div>>().unwrap().element,
            axis,
            basis_px,
            budget_px,
            text_ctx,
            cross_avail_px,
            used_cross_bound,
            false,
        );
    }
    if tid == std::any::TypeId::of::<crate::Img>() {
        let img = inner.downcast_ref::<crate::Img>().unwrap();
        if let Some(sz) = img.fast_size_only() {
            let len = match axis {
                ScrollAxis::Vertical => sz.height,
                ScrollAxis::Horizontal => sz.width,
            };
            let size_px = resolve_len_opt_px(len, basis_px, text_ctx)??;
            return if size_px <= budget_px {
                Some(size_px)
            } else {
                None
            };
        }
        let s = img.existing_base_style()?;
        return leaf_styled_extent(s, axis, basis_px, budget_px, text_ctx);
    }
    if tid == std::any::TypeId::of::<crate::Svg>() {
        return None;
    }
    if tid == std::any::TypeId::of::<SharedString>() {
        let s = inner.downcast_ref::<SharedString>().unwrap();
        return text_extent_px(
            s.as_ref(),
            axis,
            budget_px,
            text_ctx,
            cross_avail_px,
            used_cross_bound,
        );
    }
    if tid == std::any::TypeId::of::<&'static str>() {
        let s = inner.downcast_ref::<&'static str>().unwrap();
        return text_extent_px(
            s,
            axis,
            budget_px,
            text_ctx,
            cross_avail_px,
            used_cross_bound,
        );
    }
    if tid == std::any::TypeId::of::<crate::Empty>() {
        return Some(0.0);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn div_subtree_extent(
    div: &mut Div,
    axis: ScrollAxis,
    basis_px: Option<f32>,
    budget_px: f32,
    parent_text: TextContainmentCtx,
    cross_avail_px: Option<f32>,
    used_cross_bound: &mut bool,
    is_root: bool,
) -> Option<f32> {
    if !budget_px.is_finite() || budget_px < 0.0 {
        return None;
    }
    let text_ctx = parent_text.refine_from_div(div);
    let clips = div_clips_axis(div, axis);

    if is_root && clips {
        return Some(budget_px);
    }

    let (margin_sum, pb_sum, size_px, min_px, stacks, gap_px) = if let Some(interactivity) = div
        .extra
        .0
        .as_deref()
        .and_then(|e| e.interactivity.as_deref())
    {
        let s = &interactivity.base_style;
        if s.display == Some(Display::Grid)
            || matches!(s.flex_wrap, Some(FlexWrap::Wrap | FlexWrap::WrapReverse))
            || (!is_root && s.flex_basis.is_some() && !matches!(s.flex_basis, Some(Length::Auto)))
        {
            return None;
        }
        let (sz, min_sz, m_start, m_end, p_start, p_end, b_start, b_end, gap_len) = match axis {
            ScrollAxis::Vertical => (
                s.size.height,
                s.min_size.height,
                s.margin.top,
                s.margin.bottom,
                s.padding.top,
                s.padding.bottom,
                s.border_widths.top,
                s.border_widths.bottom,
                s.gap.height,
            ),
            ScrollAxis::Horizontal => (
                s.size.width,
                s.min_size.width,
                s.margin.left,
                s.margin.right,
                s.padding.left,
                s.padding.right,
                s.border_widths.left,
                s.border_widths.right,
                s.gap.width,
            ),
        };
        let margin_sum = if is_root {
            0.0
        } else {
            resolve_nonneg_abs_len_opt(m_start, text_ctx)?
                + resolve_nonneg_abs_len_opt(m_end, text_ctx)?
        };
        let pb_sum = resolve_nonneg_def_len_opt(p_start, text_ctx)?
            + resolve_nonneg_def_len_opt(p_end, text_ctx)?
            + resolve_nonneg_border_opt(b_start, text_ctx)?
            + resolve_nonneg_border_opt(b_end, text_ctx)?;
        let size_px = if is_root {
            Some(budget_px)
        } else {
            resolve_len_opt_px(sz, basis_px, text_ctx)?
        };
        let min_px = if is_root {
            0.0
        } else {
            resolve_len_opt_px(min_sz, basis_px, text_ctx)?.unwrap_or(0.0)
        };
        let stacks = match s.display.unwrap_or(Display::Block) {
            Display::Block => axis == ScrollAxis::Vertical,
            Display::Flex => match s.flex_direction.unwrap_or(FlexDirection::Row) {
                FlexDirection::Column | FlexDirection::ColumnReverse => {
                    axis == ScrollAxis::Vertical
                }
                FlexDirection::Row | FlexDirection::RowReverse => axis == ScrollAxis::Horizontal,
            },
            Display::None => return Some(0.0),
            Display::Grid => return None,
        };
        let gap_px = if stacks {
            resolve_nonneg_def_len_opt(gap_len, text_ctx)?
        } else {
            0.0
        };
        (margin_sum, pb_sum, size_px, min_px, stacks, gap_px)
    } else {
        let layout = &div.fast.layout;
        if layout.bits & FAST_BIT_DISPLAY != 0 && layout.display == Display::None {
            return Some(0.0);
        }
        if layout.bits & FAST_BIT_DISPLAY != 0 && layout.display == Display::Grid {
            return None;
        }
        if layout.bits & FAST_BIT_FLEX_WRAP != 0
            && matches!(layout.flex_wrap, FlexWrap::Wrap | FlexWrap::WrapReverse)
        {
            return None;
        }
        let border_sides = inline_border_1_sides(div).unwrap_or(0);
        let (size_bit, size_len, pad_bit, pad_len, border_count) = match axis {
            ScrollAxis::Vertical => (
                FAST_BIT_HEIGHT,
                layout.height_len(),
                FAST_BIT_PAD_Y,
                layout.pad_y_len(),
                ((border_sides & BORDER_TOP_1 != 0) as u8)
                    + ((border_sides & BORDER_BOTTOM_1 != 0) as u8),
            ),
            ScrollAxis::Horizontal => (
                FAST_BIT_WIDTH,
                layout.width_len(),
                FAST_BIT_PAD_X,
                layout.pad_x_len(),
                ((border_sides & BORDER_LEFT_1 != 0) as u8)
                    + ((border_sides & BORDER_RIGHT_1 != 0) as u8),
            ),
        };
        let pad_sum = if layout.bits & pad_bit != 0 {
            resolve_compact_nonneg_abs(pad_len, text_ctx)? * 2.0
        } else {
            0.0
        };
        let pb_sum = pad_sum + text_ctx.snap_stroke_px(1.0) * border_count as f32;
        let size_px = if is_root {
            Some(budget_px)
        } else if layout.bits & size_bit != 0 {
            resolve_compact_len_px(size_len, basis_px, text_ctx)?
        } else {
            None
        };
        let display = if layout.bits & FAST_BIT_DISPLAY != 0 {
            layout.display
        } else {
            Display::Block
        };
        let flex_dir = if layout.bits & FAST_BIT_FLEX_DIR != 0 {
            layout.flex_direction
        } else {
            FlexDirection::Row
        };
        let stacks = match display {
            Display::Block => axis == ScrollAxis::Vertical,
            Display::Flex => match flex_dir {
                FlexDirection::Column | FlexDirection::ColumnReverse => {
                    axis == ScrollAxis::Vertical
                }
                FlexDirection::Row | FlexDirection::RowReverse => axis == ScrollAxis::Horizontal,
            },
            Display::None => return Some(0.0),
            Display::Grid => return None,
        };
        let gap_px = if stacks && layout.bits & FAST_BIT_GAP != 0 {
            resolve_compact_nonneg_abs(layout.gap_len(), text_ctx)?
        } else {
            0.0
        };
        (0.0, pb_sum, size_px, 0.0, stacks, gap_px)
    };

    let own_min = size_px.unwrap_or(0.0).max(min_px);
    if !is_root && own_min + margin_sum > budget_px {
        return None;
    }
    if clips && size_px.is_some() {
        return Some(if is_root {
            budget_px
        } else {
            own_min + margin_sum
        });
    }

    let box_limit = if is_root {
        budget_px
    } else {
        size_px.unwrap_or(budget_px - margin_sum).max(own_min)
    };
    if !is_root && box_limit + margin_sum > budget_px {
        return None;
    }
    let inner_avail = box_limit - pb_sum;
    if inner_avail < 0.0 {
        return None;
    }
    let child_basis = if is_root {
        Some(inner_avail)
    } else {
        size_px.map(|s| (s.max(min_px) - pb_sum).max(0.0))
    };

    let inner_width = if axis == ScrollAxis::Vertical {
        div_inner_width_px(div, cross_avail_px, text_ctx)
    } else {
        None
    };
    let h_gap_px = if axis == ScrollAxis::Vertical && !stacks {
        div_horizontal_gap_px(div, text_ctx).unwrap_or(0.0)
    } else {
        0.0
    };

    let children_extent = match &mut div.children {
        DivChildren::Empty => 0.0,
        DivChildren::Text(text) => text_extent_px(
            text.text.as_ref(),
            axis,
            inner_avail,
            text_ctx,
            inner_width,
            used_cross_bound,
        )?,
        DivChildren::One(child) => any_element_extent(
            child,
            axis,
            child_basis,
            inner_avail,
            text_ctx,
            inner_width,
            used_cross_bound,
        )?,
        DivChildren::Many(children) => {
            if stacks {
                let count = children.0.len();
                let mut sum = if count > 1 {
                    gap_px * (count - 1) as f32
                } else {
                    0.0
                };
                if sum > inner_avail {
                    return None;
                }
                for child in &mut children.0 {
                    let rem = inner_avail - sum;
                    sum += any_element_extent(
                        child,
                        axis,
                        child_basis,
                        rem,
                        text_ctx,
                        inner_width,
                        used_cross_bound,
                    )?;
                    if sum > inner_avail {
                        return None;
                    }
                }
                sum
            } else {
                let auto_child_width = if axis == ScrollAxis::Vertical {
                    inner_width.and_then(|total_w| {
                        let count = children.0.len();
                        let mut fixed_sum = if count > 1 {
                            h_gap_px * (count - 1) as f32
                        } else {
                            0.0
                        };
                        let mut auto_count = 0usize;
                        for child in &mut children.0 {
                            if let Some(w) =
                                definite_horizontal_outer_px(child, Some(total_w), text_ctx)
                            {
                                fixed_sum += w;
                            } else {
                                auto_count += 1;
                            }
                        }
                        if auto_count <= 1 {
                            Some((total_w - fixed_sum).max(0.0))
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };
                let mut max_ext = 0.0f32;
                for child in &mut children.0 {
                    let child_w = if axis == ScrollAxis::Vertical {
                        definite_horizontal_outer_px(child, inner_width, text_ctx)
                            .or(auto_child_width)
                    } else {
                        None
                    };
                    let ext = any_element_extent(
                        child,
                        axis,
                        child_basis,
                        inner_avail,
                        text_ctx,
                        child_w,
                        used_cross_bound,
                    )?;
                    if ext > inner_avail {
                        return None;
                    }
                    max_ext = max_ext.max(ext);
                }
                max_ext
            }
        }
        DivChildren::Divs(divs) => {
            if stacks {
                let count = divs.0.len();
                let mut sum = if count > 1 {
                    gap_px * (count - 1) as f32
                } else {
                    0.0
                };
                if sum > inner_avail {
                    return None;
                }
                for child in &mut divs.0 {
                    let rem = inner_avail - sum;
                    sum += div_subtree_extent(
                        &mut child.div,
                        axis,
                        child_basis,
                        rem,
                        text_ctx,
                        inner_width,
                        used_cross_bound,
                        false,
                    )?;
                    if sum > inner_avail {
                        return None;
                    }
                }
                sum
            } else {
                let auto_child_width = if axis == ScrollAxis::Vertical {
                    inner_width.and_then(|total_w| {
                        let count = divs.0.len();
                        let mut fixed_sum = if count > 1 {
                            h_gap_px * (count - 1) as f32
                        } else {
                            0.0
                        };
                        let mut auto_count = 0usize;
                        for child in &divs.0 {
                            if let Some(w) = definite_div_horizontal_outer_px(
                                &child.div,
                                Some(total_w),
                                text_ctx,
                            ) {
                                fixed_sum += w;
                            } else {
                                auto_count += 1;
                            }
                        }
                        if auto_count <= 1 {
                            Some((total_w - fixed_sum).max(0.0))
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };
                let mut max_ext = 0.0f32;
                for child in &mut divs.0 {
                    let child_w = if axis == ScrollAxis::Vertical {
                        definite_div_horizontal_outer_px(&child.div, inner_width, text_ctx)
                            .or(auto_child_width)
                    } else {
                        None
                    };
                    let ext = div_subtree_extent(
                        &mut child.div,
                        axis,
                        child_basis,
                        inner_avail,
                        text_ctx,
                        child_w,
                        used_cross_bound,
                        false,
                    )?;
                    if ext > inner_avail {
                        return None;
                    }
                    max_ext = max_ext.max(ext);
                }
                max_ext
            }
        }
    };

    if children_extent > inner_avail {
        return None;
    }
    let total_box = own_min.max(children_extent + pb_sum);
    if is_root {
        if total_box > budget_px {
            return None;
        }
        Some(budget_px)
    } else {
        let total = total_box + margin_sum;
        if total > budget_px { None } else { Some(total) }
    }
}

fn div_descendants_contained(
    div: &mut Div,
    axis: ScrollAxis,
    max_px: f32,
    text_ctx: TextContainmentCtx,
    cross_avail_px: Option<f32>,
    used_cross_bound: &mut bool,
) -> bool {
    div_subtree_extent(
        div,
        axis,
        Some(max_px),
        max_px,
        text_ctx,
        cross_avail_px,
        used_cross_bound,
        true,
    )
    .is_some()
}

fn child_contained_for_cull(
    children: &mut DivChildren,
    idx: usize,
    bounds: Bounds<Pixels>,
    check_y: bool,
    check_x: bool,
    text_ctx: TextContainmentCtx,
) -> bool {
    let check_div = |div: &mut Div| {
        let mut ignored = false;
        (!check_y
            || div_descendants_contained(
                div,
                ScrollAxis::Vertical,
                bounds.size.height.0,
                text_ctx,
                Some(bounds.size.width.0),
                &mut ignored,
            ))
            && (!check_x
                || div_descendants_contained(
                    div,
                    ScrollAxis::Horizontal,
                    bounds.size.width.0,
                    text_ctx,
                    Some(bounds.size.height.0),
                    &mut ignored,
                ))
    };
    match children {
        DivChildren::Empty | DivChildren::Text(_) => true,
        DivChildren::Divs(divs) => check_div(&mut divs.0[idx].div),
        DivChildren::One(child) => {
            let inner = child.0.inner_element();
            if let Some(div) = inner.downcast_mut::<Div>() {
                check_div(div)
            } else if let Some(stateful) = inner.downcast_mut::<Stateful<Div>>() {
                check_div(&mut stateful.element)
            } else {
                true
            }
        }
        DivChildren::Many(many) => {
            let inner = many.0[idx].0.inner_element();
            if let Some(div) = inner.downcast_mut::<Div>() {
                check_div(div)
            } else if let Some(stateful) = inner.downcast_mut::<Stateful<Div>>() {
                check_div(&mut stateful.element)
            } else {
                true
            }
        }
    }
}

#[inline]
pub(crate) fn is_pure_div_subtree(div: &mut Div) -> bool {
    if let Some(extra) = div.extra.0.as_deref() {
        if extra.element_id.is_some() || extra.hover_bg.is_some() || extra.rare.is_some() {
            return false;
        }
        if let Some(interactivity) = extra.interactivity.as_deref()
            && !is_pure_interactivity(interactivity)
        {
            return false;
        }
    } else if div.fast.layout.bits & FAST_BIT_HOVER_BG != 0 {
        return false;
    }
    is_pure_children(&mut div.children)
}

#[inline]
fn is_pure_any_element(elem: &mut AnyElement) -> bool {
    let inner = elem.0.inner_element();
    let tid = (*inner).type_id();
    if tid == std::any::TypeId::of::<Div>() {
        return is_pure_div_subtree(inner.downcast_mut::<Div>().unwrap());
    }
    if tid == std::any::TypeId::of::<crate::Img>() {
        let img = inner.downcast_ref::<crate::Img>().unwrap();
        if !img.is_pure_render_source() {
            return false;
        }
        if let Some(interactivity) = img.existing_interactivity() {
            return is_pure_interactivity(interactivity);
        }
        if let Some(s) = img.existing_base_style() {
            if s.position == Some(Position::Absolute)
                || !inset_is_empty(&s.inset)
                || s.overflow.x == Some(Overflow::Scroll)
                || s.overflow.y == Some(Overflow::Scroll)
                || s.box_shadow.as_ref().is_some_and(|v| !v.is_empty())
                || s.scale.is_some()
                || s.scale_xy.is_some()
                || s.rotation.is_some()
                || s.mouse_cursor.is_some()
                || !margins_are_nonneg_or_unset(&s.margin)
            {
                return false;
            }
            #[cfg(debug_assertions)]
            if s.debug == Some(true) || s.debug_below == Some(true) {
                return false;
            }
        }
        return true;
    }
    if tid == std::any::TypeId::of::<SharedString>()
        || tid == std::any::TypeId::of::<&'static str>()
        || tid == std::any::TypeId::of::<crate::Empty>()
    {
        return true;
    }
    if tid == std::any::TypeId::of::<Stateful<Div>>() {
        return is_pure_div_subtree(&mut inner.downcast_mut::<Stateful<Div>>().unwrap().element);
    }
    if tid == std::any::TypeId::of::<crate::Svg>() {
        let svg = inner.downcast_mut::<crate::Svg>().unwrap();
        if !svg.is_pure_inline_svg() {
            return false;
        }
        return is_pure_interactivity(svg.interactivity());
    }
    false
}

fn analyze_container(
    style: &Style,
    rem_size: Pixels,
    scale_factor: f32,
) -> Option<ContainerAxisLayout> {
    if style.visibility == crate::Visibility::Hidden
        || style.scale.is_some()
        || style.scale_xy.is_some()
        || style.rotation.is_some()
        || style.scrollbar_width.to_pixels(rem_size).0 != 0.0
    {
        return None;
    }
    let mut uses_rems = matches!(style.scrollbar_width, AbsoluteLength::Rems(_));
    let (axis, is_block, scroll_cross, gap_dp) = match style.display {
        Display::Block => {
            if style.overflow.y != Overflow::Scroll || style.align_content.is_some() {
                return None;
            }
            (
                ScrollAxis::Vertical,
                true,
                style.overflow.x == Overflow::Scroll,
                0.0,
            )
        }
        Display::Flex => {
            if style.flex_wrap != FlexWrap::NoWrap {
                return None;
            }
            if !matches!(
                style.justify_content,
                None | Some(JustifyContent::Start | JustifyContent::FlexStart)
            ) {
                return None;
            }
            if !matches!(
                style.align_content,
                None | Some(AlignContent::Start | AlignContent::FlexStart | AlignContent::Stretch)
            ) {
                return None;
            }
            match style.flex_direction {
                FlexDirection::Column if style.overflow.y == Overflow::Scroll => {
                    let gap_dp = resolve_definite_absolute_dp(
                        style.gap.height,
                        rem_size,
                        scale_factor,
                        &mut uses_rems,
                    )?;
                    if gap_dp < 0.0 {
                        return None;
                    }
                    (
                        ScrollAxis::Vertical,
                        false,
                        style.overflow.x == Overflow::Scroll,
                        gap_dp,
                    )
                }
                FlexDirection::Row if style.overflow.x == Overflow::Scroll => {
                    let gap_dp = resolve_definite_absolute_dp(
                        style.gap.width,
                        rem_size,
                        scale_factor,
                        &mut uses_rems,
                    )?;
                    if gap_dp < 0.0 {
                        return None;
                    }
                    (
                        ScrollAxis::Horizontal,
                        false,
                        style.overflow.y == Overflow::Scroll,
                        gap_dp,
                    )
                }
                _ => return None,
            }
        }
        Display::None | Display::Grid => return None,
    };

    let (
        pad_start,
        pad_end,
        border_start,
        cross_pad_start,
        cross_pad_end,
        cross_border_start,
        cross_border_end,
        main_size,
        cross_size,
    ) = match axis {
        ScrollAxis::Vertical => (
            style.padding.top,
            style.padding.bottom,
            style.border_widths.top,
            style.padding.left,
            style.padding.right,
            style.border_widths.left,
            style.border_widths.right,
            style.size.height,
            style.size.width,
        ),
        ScrollAxis::Horizontal => (
            style.padding.left,
            style.padding.right,
            style.border_widths.left,
            style.padding.top,
            style.padding.bottom,
            style.border_widths.top,
            style.border_widths.bottom,
            style.size.width,
            style.size.height,
        ),
    };

    let pad_start_dp =
        resolve_definite_absolute_dp(pad_start, rem_size, scale_factor, &mut uses_rems)?;
    let pad_end_dp = resolve_definite_absolute_dp(pad_end, rem_size, scale_factor, &mut uses_rems)?;
    let cross_pad_start_dp =
        resolve_definite_absolute_dp(cross_pad_start, rem_size, scale_factor, &mut uses_rems)?;
    let cross_pad_end_dp =
        resolve_definite_absolute_dp(cross_pad_end, rem_size, scale_factor, &mut uses_rems)?;

    let border_start_dp =
        resolve_border_dp(Some(border_start), rem_size, scale_factor, &mut uses_rems);
    let cross_border_start_dp = resolve_border_dp(
        Some(cross_border_start),
        rem_size,
        scale_factor,
        &mut uses_rems,
    );
    let cross_border_end_dp = resolve_border_dp(
        Some(cross_border_end),
        rem_size,
        scale_factor,
        &mut uses_rems,
    );

    let definite_main_px = match main_size {
        Length::Definite(DefiniteLength::Absolute(a)) => {
            if matches!(a, AbsoluteLength::Rems(_)) {
                uses_rems = true;
            }
            let v = a.to_pixels(rem_size).0;
            (v.is_finite() && v > 0.0).then_some(v)
        }
        _ => None,
    };

    let definite_cross_px = match cross_size {
        Length::Definite(DefiniteLength::Absolute(a)) => {
            if matches!(a, AbsoluteLength::Rems(_)) {
                uses_rems = true;
            }
            let v = a.to_pixels(rem_size).0;
            (v.is_finite() && v > 0.0).then_some(v)
        }
        _ => None,
    };

    let container_cross_constrained = !matches!(cross_size, Length::Auto);

    Some(ContainerAxisLayout {
        axis,
        is_block,
        scroll_cross,
        gap_dp,
        pad_start_dp,
        pad_end_dp,
        border_start_dp,
        cross_pad_start_dp,
        cross_pad_end_dp,
        cross_border_start_dp,
        cross_border_end_dp,
        align_items: style.align_items,
        definite_main_px,
        definite_cross_px,
        container_cross_constrained,
        uses_rems,
    })
}

#[inline]
fn extract_compact_abs_dp(
    len: CompactLen,
    rem_size: Pixels,
    scale_factor: f32,
    uses_rems: &mut bool,
) -> Option<f32> {
    match len {
        CompactLen::Px(v) if v.is_finite() && v >= 0.0 => {
            Some(round_to_device_pixel(v, scale_factor))
        }
        CompactLen::Rem(r) if r.is_finite() && r >= 0.0 => {
            *uses_rems = true;
            Some(round_to_device_pixel(r * rem_size.0, scale_factor))
        }
        _ => None,
    }
}

#[inline]
fn inline_border_1_sides(div: &Div) -> Option<u8> {
    match div.extra.0.as_deref() {
        None => Some(0),
        Some(extra) => {
            if extra.interactivity.is_none()
                && extra.element_id.is_none()
                && extra.hover_bg.is_none()
                && extra.rare.is_none()
            {
                Some(extra.border_1_sides)
            } else {
                None
            }
        }
    }
}

#[inline]
fn extract_div_metrics(
    div: &mut Div,
    container: &ContainerAxisLayout,
    has_scroll_handle: bool,
    text_ctx: TextContainmentCtx,
    cross_avail_px: Option<f32>,
    used_cross_bound: &mut bool,
    scale_factor: f32,
) -> Option<ChildMainMetrics> {
    let rem_size = text_ctx.rem_size;
    if let Some(border_1_sides) = inline_border_1_sides(div) {
        let layout = &div.fast.layout;
        if layout.bits & FAST_BIT_HOVER_BG != 0 {
            return None;
        }
        if layout.bits & FAST_BIT_DISPLAY != 0 && layout.display == Display::None {
            return None;
        }
        if !container.is_block
            && (layout.bits & FAST_BIT_FLEX_PRESET == 0
                || layout.flex_preset.0 != FastFlex::SHRINK_0)
        {
            return None;
        }
        if !is_pure_children(&mut div.children) {
            return None;
        }
        let mut uses_rems = false;
        let (
            main_bit,
            main_len,
            main_pad_bit,
            main_pad_len,
            cross_bit,
            cross_len,
            cross_pad_bit,
            cross_pad_len,
            cross_overflow,
            main_border_count,
            cross_border_count,
        ) = match container.axis {
            ScrollAxis::Vertical => (
                FAST_BIT_HEIGHT,
                layout.height_len(),
                FAST_BIT_PAD_Y,
                layout.pad_y_len(),
                FAST_BIT_WIDTH,
                layout.width_len(),
                FAST_BIT_PAD_X,
                layout.pad_x_len(),
                if layout.bits & FAST_BIT_OVERFLOW_X != 0 {
                    layout.overflow_x
                } else {
                    Overflow::Visible
                },
                u32::from(border_1_sides & BORDER_TOP_1 != 0)
                    + u32::from(border_1_sides & BORDER_BOTTOM_1 != 0),
                u32::from(border_1_sides & BORDER_LEFT_1 != 0)
                    + u32::from(border_1_sides & BORDER_RIGHT_1 != 0),
            ),
            ScrollAxis::Horizontal => (
                FAST_BIT_WIDTH,
                layout.width_len(),
                FAST_BIT_PAD_X,
                layout.pad_x_len(),
                FAST_BIT_HEIGHT,
                layout.height_len(),
                FAST_BIT_PAD_Y,
                layout.pad_y_len(),
                if layout.bits & FAST_BIT_OVERFLOW_Y != 0 {
                    layout.overflow_y
                } else {
                    Overflow::Visible
                },
                u32::from(border_1_sides & BORDER_LEFT_1 != 0)
                    + u32::from(border_1_sides & BORDER_RIGHT_1 != 0),
                u32::from(border_1_sides & BORDER_TOP_1 != 0)
                    + u32::from(border_1_sides & BORDER_BOTTOM_1 != 0),
            ),
        };
        if layout.bits & main_bit == 0 {
            return None;
        }
        let size_dp = extract_compact_abs_dp(main_len, rem_size, scale_factor, &mut uses_rems)?;
        let border_one_dp = if border_1_sides != 0 {
            round_stroke_to_device_pixel(1.0, scale_factor)
        } else {
            0.0
        };
        let pb_main_dp = if layout.bits & main_pad_bit != 0 {
            extract_compact_abs_dp(main_pad_len, rem_size, scale_factor, &mut uses_rems)? * 2.0
        } else {
            0.0
        } + border_one_dp * main_border_count as f32;
        let main_dp = size_dp.max(pb_main_dp);

        let cross = if layout.bits & cross_bit == 0 {
            let allow_auto_full = container.is_block
                || (matches!(container.align_items, None | Some(AlignItems::Stretch))
                    && (cross_overflow != Overflow::Visible
                        || (!container.scroll_cross
                            && !has_scroll_handle
                            && container.container_cross_constrained)));
            if !allow_auto_full {
                return None;
            }
            ChildCross::Full
        } else {
            match cross_len {
                CompactLen::Frac(f) if (f - 1.0).abs() <= f32::EPSILON => ChildCross::Full,
                CompactLen::Px(_) | CompactLen::Rem(_) => {
                    let cross_size_dp =
                        extract_compact_abs_dp(cross_len, rem_size, scale_factor, &mut uses_rems)?;
                    let pb_cross_dp = if layout.bits & cross_pad_bit != 0 {
                        extract_compact_abs_dp(
                            cross_pad_len,
                            rem_size,
                            scale_factor,
                            &mut uses_rems,
                        )? * 2.0
                    } else {
                        0.0
                    } + border_one_dp * cross_border_count as f32;
                    ChildCross::FixedDp {
                        dp: cross_size_dp.max(pb_cross_dp),
                        m_start_dp: 0.0,
                        m_end_dp: 0.0,
                    }
                }
                CompactLen::Auto => {
                    let allow_auto_full = container.is_block
                        || (matches!(container.align_items, None | Some(AlignItems::Stretch))
                            && (cross_overflow != Overflow::Visible
                                || (!container.scroll_cross
                                    && !has_scroll_handle
                                    && container.container_cross_constrained)));
                    if !allow_auto_full {
                        return None;
                    }
                    ChildCross::Full
                }
                CompactLen::Frac(_) => return None,
            }
        };

        if !div_descendants_contained(
            div,
            container.axis,
            main_dp / scale_factor,
            text_ctx,
            cross_avail_px,
            used_cross_bound,
        ) {
            return None;
        }

        return Some(ChildMainMetrics {
            m_start_dp: 0.0,
            main_dp,
            m_end_dp: 0.0,
            cross,
            uses_rems,
        });
    }

    extract_div_metrics_extra(
        div,
        container,
        has_scroll_handle,
        text_ctx,
        cross_avail_px,
        used_cross_bound,
        scale_factor,
    )
}

fn extract_div_metrics_extra(
    div: &mut Div,
    container: &ContainerAxisLayout,
    has_scroll_handle: bool,
    text_ctx: TextContainmentCtx,
    cross_avail_px: Option<f32>,
    used_cross_bound: &mut bool,
    scale_factor: f32,
) -> Option<ChildMainMetrics> {
    let rem_size = text_ctx.rem_size;
    if !is_pure_div_subtree(div) {
        return None;
    }
    let extra = div.extra.0.as_deref()?;
    let interactivity = extra.interactivity.as_deref()?;
    let s = &interactivity.base_style;

    if s.display == Some(Display::None) || s.aspect_ratio.is_some() {
        return None;
    }
    if s.align_self.is_some() && !matches!(s.align_self, Some(AlignSelf::Stretch)) {
        return None;
    }

    let mut uses_rems = false;
    let (
        main_size,
        main_min,
        main_max,
        main_m_start,
        main_m_end,
        main_pad_start,
        main_pad_end,
        main_border_start,
        main_border_end,
        cross_size,
        cross_min,
        cross_max,
        cross_m_start,
        cross_m_end,
        cross_pad_start,
        cross_pad_end,
        cross_border_start,
        cross_border_end,
        cross_overflow,
    ) = match container.axis {
        ScrollAxis::Vertical => (
            s.size.height,
            s.min_size.height,
            s.max_size.height,
            s.margin.top,
            s.margin.bottom,
            s.padding.top,
            s.padding.bottom,
            s.border_widths.top,
            s.border_widths.bottom,
            s.size.width,
            s.min_size.width,
            s.max_size.width,
            s.margin.left,
            s.margin.right,
            s.padding.left,
            s.padding.right,
            s.border_widths.left,
            s.border_widths.right,
            s.overflow.x.unwrap_or(Overflow::Visible),
        ),
        ScrollAxis::Horizontal => (
            s.size.width,
            s.min_size.width,
            s.max_size.width,
            s.margin.left,
            s.margin.right,
            s.padding.left,
            s.padding.right,
            s.border_widths.left,
            s.border_widths.right,
            s.size.height,
            s.min_size.height,
            s.max_size.height,
            s.margin.top,
            s.margin.bottom,
            s.padding.top,
            s.padding.bottom,
            s.border_widths.top,
            s.border_widths.bottom,
            s.overflow.y.unwrap_or(Overflow::Visible),
        ),
    };

    let size_dp = match main_size {
        Some(Length::Definite(DefiniteLength::Absolute(a))) => {
            let v = a.to_pixels(rem_size).0;
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            if matches!(a, AbsoluteLength::Rems(_)) {
                uses_rems = true;
            }
            round_to_device_pixel(v, scale_factor)
        }
        _ => return None,
    };

    let pad_start_dp =
        resolve_padding_opt_dp(main_pad_start, rem_size, scale_factor, &mut uses_rems)?;
    let pad_end_dp = resolve_padding_opt_dp(main_pad_end, rem_size, scale_factor, &mut uses_rems)?;
    let border_start_dp =
        resolve_border_dp(main_border_start, rem_size, scale_factor, &mut uses_rems);
    let border_end_dp = resolve_border_dp(main_border_end, rem_size, scale_factor, &mut uses_rems);
    let pb_main_dp = pad_start_dp + pad_end_dp + border_start_dp + border_end_dp;

    let min_main_dp = match main_min {
        None | Some(Length::Auto) => None,
        Some(Length::Definite(DefiniteLength::Absolute(a))) => {
            let v = a.to_pixels(rem_size).0;
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            if matches!(a, AbsoluteLength::Rems(_)) {
                uses_rems = true;
            }
            Some(round_to_device_pixel(v, scale_factor))
        }
        Some(Length::Definite(DefiniteLength::Fraction(_))) => return None,
    };
    let max_main_dp = match main_max {
        None | Some(Length::Auto) => None,
        Some(Length::Definite(DefiniteLength::Absolute(a))) => {
            let v = a.to_pixels(rem_size).0;
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            if matches!(a, AbsoluteLength::Rems(_)) {
                uses_rems = true;
            }
            Some(round_to_device_pixel(v, scale_factor))
        }
        Some(Length::Definite(DefiniteLength::Fraction(_))) => return None,
    };

    let mut main_dp = size_dp;
    if let Some(max_dp) = max_main_dp {
        main_dp = main_dp.min(max_dp);
    }
    if let Some(min_dp) = min_main_dp {
        main_dp = main_dp.max(min_dp);
    }
    main_dp = main_dp.max(pb_main_dp);

    if !container.is_block {
        if s.flex_grow.unwrap_or(0.0) != 0.0 {
            return None;
        }
        if !matches!(s.flex_basis, None | Some(Length::Auto)) {
            return None;
        }
        let shrink = s.flex_shrink.unwrap_or(1.0);
        if shrink != 0.0 && min_main_dp.is_none_or(|min_dp| min_dp < main_dp) {
            return None;
        }
    }

    let m_start_dp =
        resolve_nonneg_margin_dp(main_m_start, rem_size, scale_factor, &mut uses_rems)?;
    let m_end_dp = resolve_nonneg_margin_dp(main_m_end, rem_size, scale_factor, &mut uses_rems)?;
    if container.is_block && (m_start_dp != 0.0 || m_end_dp != 0.0) {
        return None;
    }

    if !matches!(cross_min, None | Some(Length::Auto))
        || !matches!(cross_max, None | Some(Length::Auto))
    {
        return None;
    }
    let cm_start_dp =
        resolve_nonneg_margin_dp(cross_m_start, rem_size, scale_factor, &mut uses_rems)?;
    let cm_end_dp = resolve_nonneg_margin_dp(cross_m_end, rem_size, scale_factor, &mut uses_rems)?;

    let cross = match cross_size {
        Some(Length::Definite(DefiniteLength::Fraction(f)))
            if (f - 1.0).abs() <= f32::EPSILON && cm_start_dp == 0.0 && cm_end_dp == 0.0 =>
        {
            ChildCross::Full
        }
        Some(Length::Definite(DefiniteLength::Absolute(a))) => {
            let v = a.to_pixels(rem_size).0;
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            if matches!(a, AbsoluteLength::Rems(_)) {
                uses_rems = true;
            }
            let cross_size_dp = round_to_device_pixel(v, scale_factor);
            let cp_start =
                resolve_padding_opt_dp(cross_pad_start, rem_size, scale_factor, &mut uses_rems)?;
            let cp_end =
                resolve_padding_opt_dp(cross_pad_end, rem_size, scale_factor, &mut uses_rems)?;
            let cb_start =
                resolve_border_dp(cross_border_start, rem_size, scale_factor, &mut uses_rems);
            let cb_end =
                resolve_border_dp(cross_border_end, rem_size, scale_factor, &mut uses_rems);
            ChildCross::FixedDp {
                dp: cross_size_dp.max(cp_start + cp_end + cb_start + cb_end),
                m_start_dp: cm_start_dp,
                m_end_dp: cm_end_dp,
            }
        }
        None | Some(Length::Auto) if cm_start_dp == 0.0 && cm_end_dp == 0.0 => {
            let allow_auto_full = container.is_block
                || (matches!(container.align_items, None | Some(AlignItems::Stretch))
                    && (cross_overflow != Overflow::Visible
                        || (!container.scroll_cross
                            && !has_scroll_handle
                            && container.container_cross_constrained)));
            if !allow_auto_full {
                return None;
            }
            ChildCross::Full
        }
        _ => return None,
    };

    if !div_descendants_contained(
        div,
        container.axis,
        main_dp / scale_factor,
        text_ctx,
        cross_avail_px,
        used_cross_bound,
    ) {
        return None;
    }

    Some(ChildMainMetrics {
        m_start_dp,
        main_dp,
        m_end_dp,
        cross,
        uses_rems,
    })
}

#[derive(Clone, Copy, PartialEq)]
struct FastLayoutCacheKey {
    bits: u32,
    len_tags: u16,
    border_1_sides: u8,
    display: Display,
    flex_preset: FastFlex,
    overflow_x: Overflow,
    overflow_y: Overflow,
    width: u32,
    height: u32,
    pad_x: u32,
    pad_y: u32,
}

impl FastLayoutCacheKey {
    #[inline(always)]
    fn from_layout(layout: &crate::style::FastLayoutData, border_1_sides: u8) -> Self {
        Self {
            bits: layout.bits & !crate::style::FAST_BIT_BG,
            len_tags: layout.len_tags,
            border_1_sides,
            display: layout.display,
            flex_preset: layout.flex_preset,
            overflow_x: layout.overflow_x,
            overflow_y: layout.overflow_y,
            width: layout.width.to_bits(),
            height: layout.height.to_bits(),
            pad_x: layout.pad_x.to_bits(),
            pad_y: layout.pad_y.to_bits(),
        }
    }
}

fn scan_children(
    children: &mut DivChildren,
    container: &ContainerAxisLayout,
    has_scroll_handle: bool,
    text_ctx: TextContainmentCtx,
    cross_avail_px: Option<f32>,
    used_cross_bound: &mut bool,
    scale_factor: f32,
) -> Option<(ChildPositions, CrossSummary, bool)> {
    let n = children.len();
    if n < LAZY_LAYOUT_MIN_CHILDREN {
        return None;
    }

    let mut positions: Option<ChildPositions> = None;
    let mut running_start_dp = 0.0f32;
    let mut first_cross: Option<ChildCross> = None;
    let mut cross_uniform = true;
    let mut any_full = false;
    let mut max_fixed_dp = 0.0f32;
    let mut uniform_fixed_margin: Option<(f32, f32)> = None;
    let mut fixed_margin_mixed = false;
    let mut per_child_cross: Option<Vec<ChildCross>> = None;
    let mut any_rems = container.uses_rems;

    let mut push_metric = |i: usize, m: ChildMainMetrics| -> bool {
        any_rems |= m.uses_rems;
        let outer = m.m_start_dp + m.main_dp + m.m_end_dp;
        if running_start_dp + outer > MAX_EXACT_DP {
            return false;
        }
        match &mut positions {
            None => {
                positions = Some(ChildPositions::Uniform {
                    count: 1,
                    m_start_dp: m.m_start_dp,
                    main_dp: m.main_dp,
                    m_end_dp: m.m_end_dp,
                    stride_dp: outer + container.gap_dp,
                });
            }
            Some(ChildPositions::Uniform {
                count,
                m_start_dp,
                main_dp,
                m_end_dp,
                stride_dp,
            }) => {
                if *m_start_dp == m.m_start_dp && *main_dp == m.main_dp && *m_end_dp == m.m_end_dp {
                    *count += 1;
                } else {
                    let prev_count = *count;
                    let prev_m_start = *m_start_dp;
                    let prev_main = *main_dp;
                    let prev_m_end = *m_end_dp;
                    let prev_stride = *stride_dp;
                    let mut starts_dp = Vec::with_capacity(n);
                    let mut m_starts_dp = Vec::with_capacity(n);
                    let mut mains_dp = Vec::with_capacity(n);
                    let mut m_ends_dp = Vec::with_capacity(n);
                    for j in 0..prev_count {
                        starts_dp.push(j as f32 * prev_stride);
                        m_starts_dp.push(prev_m_start);
                        mains_dp.push(prev_main);
                        m_ends_dp.push(prev_m_end);
                    }
                    starts_dp.push(running_start_dp);
                    m_starts_dp.push(m.m_start_dp);
                    mains_dp.push(m.main_dp);
                    m_ends_dp.push(m.m_end_dp);
                    positions = Some(ChildPositions::Variable {
                        starts_dp,
                        m_starts_dp,
                        mains_dp,
                        m_ends_dp,
                    });
                }
            }
            Some(ChildPositions::Variable {
                starts_dp,
                m_starts_dp,
                mains_dp,
                m_ends_dp,
            }) => {
                starts_dp.push(running_start_dp);
                m_starts_dp.push(m.m_start_dp);
                mains_dp.push(m.main_dp);
                m_ends_dp.push(m.m_end_dp);
            }
        }
        running_start_dp += outer + container.gap_dp;

        match m.cross {
            ChildCross::Full => {
                any_full = true;
            }
            ChildCross::FixedDp {
                dp,
                m_start_dp,
                m_end_dp,
            } => {
                if dp > max_fixed_dp {
                    max_fixed_dp = dp;
                }
                match uniform_fixed_margin {
                    None => uniform_fixed_margin = Some((m_start_dp, m_end_dp)),
                    Some(prev) if prev != (m_start_dp, m_end_dp) => {
                        fixed_margin_mixed = true;
                    }
                    Some(_) => {}
                }
            }
        }

        match first_cross {
            None => first_cross = Some(m.cross),
            Some(first) => {
                if cross_uniform && first != m.cross {
                    cross_uniform = false;
                    if has_scroll_handle {
                        let mut vec = Vec::with_capacity(n);
                        vec.resize(i, first);
                        vec.push(m.cross);
                        per_child_cross = Some(vec);
                    }
                } else if let Some(vec) = &mut per_child_cross {
                    vec.push(m.cross);
                }
            }
        }
        true
    };

    match children {
        DivChildren::Divs(divs) => {
            if let Some(first_border) = inline_border_1_sides(&divs.0[0].div) {
                let first_key =
                    FastLayoutCacheKey::from_layout(&divs.0[0].div.fast.layout, first_border);
                let first_m = extract_div_metrics(
                    &mut divs.0[0].div,
                    container,
                    has_scroll_handle,
                    text_ctx,
                    cross_avail_px,
                    used_cross_bound,
                    scale_factor,
                )?;
                let first_clips = div_clips_axis(&divs.0[0].div, container.axis);
                let first_main_px = first_m.main_dp / scale_factor;
                let outer = first_m.m_start_dp + first_m.main_dp + first_m.m_end_dp;
                let stride_dp = outer + container.gap_dp;
                let mut matched = 1usize;
                if first_border == 0
                    && matches!(
                        divs.0[0].div.children,
                        DivChildren::Empty | DivChildren::Text(_)
                    )
                {
                    for child in &mut divs.0[1..] {
                        if child.div.extra.0.is_none()
                            && matches!(
                                child.div.children,
                                DivChildren::Empty | DivChildren::Text(_)
                            )
                            && FastLayoutCacheKey::from_layout(&child.div.fast.layout, 0)
                                == first_key
                            && (first_clips
                                || div_descendants_contained(
                                    &mut child.div,
                                    container.axis,
                                    first_main_px,
                                    text_ctx,
                                    cross_avail_px,
                                    used_cross_bound,
                                ))
                        {
                            matched += 1;
                        } else {
                            break;
                        }
                    }
                } else {
                    for child in &mut divs.0[1..] {
                        if inline_border_1_sides(&child.div) == Some(first_border)
                            && FastLayoutCacheKey::from_layout(&child.div.fast.layout, first_border)
                                == first_key
                            && is_pure_children(&mut child.div.children)
                            && (first_clips
                                || div_descendants_contained(
                                    &mut child.div,
                                    container.axis,
                                    first_main_px,
                                    text_ctx,
                                    cross_avail_px,
                                    used_cross_bound,
                                ))
                        {
                            matched += 1;
                        } else {
                            break;
                        }
                    }
                }
                if matched == n {
                    let last_end_dp = (n - 1) as f32 * stride_dp + outer;
                    if last_end_dp > MAX_EXACT_DP {
                        return None;
                    }
                    return Some((
                        ChildPositions::Uniform {
                            count: n,
                            m_start_dp: first_m.m_start_dp,
                            main_dp: first_m.main_dp,
                            m_end_dp: first_m.m_end_dp,
                            stride_dp,
                        },
                        CrossSummary::Uniform(first_m.cross),
                        any_rems || first_m.uses_rems,
                    ));
                }
                for i in 0..matched {
                    if !push_metric(i, first_m) {
                        return None;
                    }
                }
                let mut cached_fast = Some((first_key, first_m));
                for (i, child) in divs.0.iter_mut().enumerate().skip(matched) {
                    let m = if let Some(border_sides) = inline_border_1_sides(&child.div) {
                        let key =
                            FastLayoutCacheKey::from_layout(&child.div.fast.layout, border_sides);
                        if let Some((prev_key, prev_metrics)) = cached_fast
                            && prev_key == key
                            && is_pure_children(&mut child.div.children)
                            && div_descendants_contained(
                                &mut child.div,
                                container.axis,
                                prev_metrics.main_dp / scale_factor,
                                text_ctx,
                                cross_avail_px,
                                used_cross_bound,
                            )
                        {
                            prev_metrics
                        } else {
                            let extracted = extract_div_metrics(
                                &mut child.div,
                                container,
                                has_scroll_handle,
                                text_ctx,
                                cross_avail_px,
                                used_cross_bound,
                                scale_factor,
                            )?;
                            cached_fast = Some((key, extracted));
                            extracted
                        }
                    } else {
                        extract_div_metrics(
                            &mut child.div,
                            container,
                            has_scroll_handle,
                            text_ctx,
                            cross_avail_px,
                            used_cross_bound,
                            scale_factor,
                        )?
                    };
                    if !push_metric(i, m) {
                        return None;
                    }
                }
            } else {
                let mut cached_fast: Option<(FastLayoutCacheKey, ChildMainMetrics)> = None;
                for (i, child) in divs.0.iter_mut().enumerate() {
                    let m = if let Some(border_sides) = inline_border_1_sides(&child.div) {
                        let key =
                            FastLayoutCacheKey::from_layout(&child.div.fast.layout, border_sides);
                        if let Some((prev_key, prev_metrics)) = cached_fast
                            && prev_key == key
                            && is_pure_children(&mut child.div.children)
                            && div_descendants_contained(
                                &mut child.div,
                                container.axis,
                                prev_metrics.main_dp / scale_factor,
                                text_ctx,
                                cross_avail_px,
                                used_cross_bound,
                            )
                        {
                            prev_metrics
                        } else {
                            let extracted = extract_div_metrics(
                                &mut child.div,
                                container,
                                has_scroll_handle,
                                text_ctx,
                                cross_avail_px,
                                used_cross_bound,
                                scale_factor,
                            )?;
                            cached_fast = Some((key, extracted));
                            extracted
                        }
                    } else {
                        extract_div_metrics(
                            &mut child.div,
                            container,
                            has_scroll_handle,
                            text_ctx,
                            cross_avail_px,
                            used_cross_bound,
                            scale_factor,
                        )?
                    };
                    if !push_metric(i, m) {
                        return None;
                    }
                }
            }
        }
        DivChildren::Many(many) => {
            for (i, child) in many.0.iter_mut().enumerate() {
                let inner = child.0.inner_element();
                let div = if let Some(div) = inner.downcast_mut::<Div>() {
                    div
                } else {
                    &mut inner.downcast_mut::<Stateful<Div>>()?.element
                };
                let m = extract_div_metrics(
                    div,
                    container,
                    has_scroll_handle,
                    text_ctx,
                    cross_avail_px,
                    used_cross_bound,
                    scale_factor,
                )?;
                if !push_metric(i, m) {
                    return None;
                }
            }
        }
        _ => return None,
    }

    if fixed_margin_mixed {
        return None;
    }
    if any_full && uniform_fixed_margin.is_some_and(|(s, e)| s != 0.0 || e != 0.0) {
        return None;
    }

    let positions = positions?;
    let cross = if cross_uniform {
        CrossSummary::Uniform(first_cross?)
    } else {
        CrossSummary::Mixed {
            any_full,
            max_fixed_dp,
            uniform_fixed_margin: if fixed_margin_mixed {
                None
            } else {
                uniform_fixed_margin
            },
            per_child: per_child_cross,
        }
    };
    Some((positions, cross, any_rems))
}

fn needs_layer_overscan(window: &Window, cx: &App, id: &GlobalElementId) -> bool {
    if !crate::fast::layers::active(window, cx) || crate::fast::layers::paint::inside_layer(window)
    {
        return false;
    }
    #[cfg(any(test, feature = "test-support"))]
    if matches!(
        window.fast_layers.forced_decision,
        Some(crate::fast::layers::policy::Decision::Repaint)
    ) {
        return true;
    }
    let Some(layer) = window.fast_layers.layers.get(id) else {
        return false;
    };
    if layer
        .policy
        .demoted_until
        .is_some_and(|until| window.fast_layers.frame < until)
    {
        return false;
    }
    if layer.record.is_some() {
        return true;
    }
    let scrolled = crate::fast::layers::invalidate::scrolled(window, id);
    layer.policy.scrolled_streak >= 1 && scrolled
}

fn build_spacer_style(
    axis: ScrollAxis,
    is_block: bool,
    spec: SpacerSpec,
    cross: &CrossSummary,
    scale_factor: f32,
) -> Style {
    let mut style = Style::default();
    if !is_block {
        style.flex_shrink = 0.0;
        style.flex_grow = 0.0;
    }
    let main_len = Length::Definite(px(spec.size_dp / scale_factor).into());
    let m_start = Length::Definite(px(spec.m_start_dp / scale_factor).into());
    let m_end = Length::Definite(px(spec.m_end_dp / scale_factor).into());
    let (any_full, max_fixed_dp, (cm_start_dp, cm_end_dp)) = cross.spacer_cross();

    let (cross_len, cross_min, cm_start_dp, cm_end_dp) = if any_full && max_fixed_dp > 0.0 {
        (
            Length::Definite(DefiniteLength::Fraction(1.0)),
            Length::Definite(px(max_fixed_dp / scale_factor).into()),
            0.0,
            0.0,
        )
    } else if any_full {
        (
            Length::Definite(DefiniteLength::Fraction(1.0)),
            Length::Auto,
            0.0,
            0.0,
        )
    } else if max_fixed_dp > 0.0 {
        (
            Length::Definite(px(max_fixed_dp / scale_factor).into()),
            Length::Auto,
            cm_start_dp,
            cm_end_dp,
        )
    } else {
        (Length::Auto, Length::Auto, cm_start_dp, cm_end_dp)
    };
    let cm_start = Length::Definite(px(cm_start_dp / scale_factor).into());
    let cm_end = Length::Definite(px(cm_end_dp / scale_factor).into());

    match axis {
        ScrollAxis::Vertical => {
            style.size.height = main_len;
            style.margin.top = m_start;
            style.margin.bottom = m_end;
            style.size.width = cross_len;
            style.min_size.width = cross_min;
            style.margin.left = cm_start;
            style.margin.right = cm_end;
        }
        ScrollAxis::Horizontal => {
            style.size.width = main_len;
            style.margin.left = m_start;
            style.margin.right = m_end;
            style.size.height = cross_len;
            style.min_size.height = cross_min;
            style.margin.top = cm_start;
            style.margin.bottom = cm_end;
        }
    }
    style
}

fn leading_spacer_spec(
    positions: &ChildPositions,
    vis_start: usize,
    gap_dp: f32,
) -> Option<SpacerSpec> {
    if vis_start == 0 {
        return None;
    }
    let m_start_dp = positions.margin_start_dp(0);
    let size_dp = (positions.outer_end_dp(vis_start - 1) - m_start_dp).max(0.0);
    let _ = gap_dp;
    Some(SpacerSpec {
        size_dp,
        m_start_dp,
        m_end_dp: 0.0,
    })
}

fn trailing_spacer_spec(positions: &ChildPositions, vis_end: usize) -> Option<SpacerSpec> {
    let n = positions.len();
    if vis_end >= n {
        return None;
    }
    let m_end_dp = positions.margin_end_dp(n - 1);
    let size_dp =
        (positions.outer_end_dp(n - 1) - positions.outer_start_dp(vis_end) - m_end_dp).max(0.0);
    Some(SpacerSpec {
        size_dp,
        m_start_dp: 0.0,
        m_end_dp,
    })
}

fn middle_spacer_spec(positions: &ChildPositions, start: usize, end: usize) -> Option<SpacerSpec> {
    if start >= end {
        return None;
    }
    let size_dp = (positions.outer_end_dp(end - 1) - positions.outer_start_dp(start)).max(0.0);
    Some(SpacerSpec {
        size_dp,
        m_start_dp: 0.0,
        m_end_dp: 0.0,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn try_request_lazy_layout(
    children: &mut DivChildren,
    style: &Style,
    global_id: &GlobalElementId,
    scroll_offset: &RefCell<Point<Pixels>>,
    last_scroll_viewport: Option<Size<Pixels>>,
    tracked_scroll_handle: Option<&ScrollHandle>,
    window: &mut Window,
    cx: &mut App,
) -> Option<(LayoutId, PooledLayoutIds, ScrollCullBox)> {
    if !is_enabled() {
        return None;
    }
    let rem_size = window.current_rem_size();
    let scale_factor = window.scale_factor();
    let text_ctx = TextContainmentCtx::from_window_and_style(window, style);
    let container = analyze_container(style, rem_size, scale_factor)?;
    let window_vp = window.viewport_size();
    let cross_bp_px = (container.cross_border_start_dp
        + container.cross_border_end_dp
        + container.cross_pad_start_dp
        + container.cross_pad_end_dp)
        / scale_factor;
    let fallback_cross_outer_px = container.definite_cross_px.unwrap_or(match container.axis {
        ScrollAxis::Vertical => window_vp.width.0,
        ScrollAxis::Horizontal => window_vp.height.0,
    });
    let estimated_cross_outer_px = match last_scroll_viewport {
        Some(sz) => match container.axis {
            ScrollAxis::Vertical if sz.width.0 > 0.0 => sz.width.0,
            ScrollAxis::Horizontal if sz.height.0 > 0.0 => sz.height.0,
            _ => fallback_cross_outer_px,
        },
        None => fallback_cross_outer_px,
    };
    let estimated_inner_cross_px = (estimated_cross_outer_px - cross_bp_px).max(0.0);
    let mut used_cross_bound = false;
    let has_scroll_handle = tracked_scroll_handle.is_some();
    let (positions, cross, any_rems) = scan_children(
        children,
        &container,
        has_scroll_handle,
        text_ctx,
        Some(estimated_inner_cross_px),
        &mut used_cross_bound,
        scale_factor,
    )?;
    if any_rems {
        crate::geometry::note_rems_read();
    }

    let n = positions.len();
    let fallback_vp_main_px = container.definite_main_px.unwrap_or(match container.axis {
        ScrollAxis::Vertical => window_vp.height.0,
        ScrollAxis::Horizontal => window_vp.width.0,
    });
    let estimated_vp_main_px = match last_scroll_viewport {
        Some(sz) => match container.axis {
            ScrollAxis::Vertical if sz.height.0 > 0.0 => sz.height.0,
            ScrollAxis::Horizontal if sz.width.0 > 0.0 => sz.width.0,
            _ => fallback_vp_main_px,
        },
        None => fallback_vp_main_px,
    }
    .max(0.0);
    let estimated_vp_dp = estimated_vp_main_px * scale_factor;

    let padded_content_dp =
        positions.content_span_dp() + container.pad_start_dp + container.pad_end_dp;
    let predicted_max_scroll_dp = (padded_content_dp - estimated_vp_dp).max(0.0);

    let raw_offset = *scroll_offset.borrow();
    let mut predicted_offset_dp = match container.axis {
        ScrollAxis::Vertical => raw_offset.y.0 * scale_factor,
        ScrollAxis::Horizontal => raw_offset.x.0 * scale_factor,
    };

    if let Some(handle) = tracked_scroll_handle {
        let state = handle.0.borrow();
        if container.axis == ScrollAxis::Vertical && state.scroll_to_bottom {
            predicted_offset_dp = -predicted_max_scroll_dp;
        } else if let Some((active_index, align_top)) = state.pending_active_item()
            && active_index < n
        {
            let (child_start, child_end) = positions.border_range_dp(active_index);
            let child_start = child_start + container.border_start_dp + container.pad_start_dp;
            let child_end = child_end + container.border_start_dp + container.pad_start_dp;
            let child_size = child_end - child_start;
            if (align_top && container.axis == ScrollAxis::Vertical)
                || child_size > estimated_vp_dp
                || child_start + predicted_offset_dp < 0.0
            {
                predicted_offset_dp = -child_start;
            } else if child_end + predicted_offset_dp > estimated_vp_dp {
                predicted_offset_dp = estimated_vp_dp - child_end;
            }
        }
    }

    let clamped_offset_dp = predicted_offset_dp.clamp(-predicted_max_scroll_dp, 0.0);
    let overscan_px = if needs_layer_overscan(window, cx, global_id) {
        estimated_vp_main_px * crate::fast::layers::paint::OVERSCAN_VIEWPORTS + DEFAULT_OVERSCAN_PX
    } else {
        DEFAULT_OVERSCAN_PX
    };
    let overscan_dp = overscan_px * scale_factor;
    let content_shift_dp = container.border_start_dp + container.pad_start_dp;
    let vis_min_dp = -clamped_offset_dp - content_shift_dp - overscan_dp;
    let vis_max_dp = -clamped_offset_dp + estimated_vp_dp - content_shift_dp + overscan_dp;

    let mut laid_out_range = positions.visible_range_dp(vis_min_dp, vis_max_dp);
    if laid_out_range.is_empty() {
        let clamped_idx = if vis_min_dp <= 0.0 { 0 } else { n - 1 };
        laid_out_range = clamped_idx..(clamped_idx + 1);
    }
    if laid_out_range.start == 0 && laid_out_range.end == n {
        return None;
    }

    let leading = leading_spacer_spec(&positions, laid_out_range.start, container.gap_dp);
    let trailing = trailing_spacer_spec(&positions, laid_out_range.end);

    let mut ids = PooledLayoutIds(take_layout_ids_vec(laid_out_range.len() + 2));

    if let Some(spec) = leading {
        let spacer_style = build_spacer_style(
            container.axis,
            container.is_block,
            spec,
            &cross,
            scale_factor,
        );
        let key = ElementId::NamedInteger(SharedString::new_static("gpui::scroll_cull_spacer"), 0);
        crate::fast::layout_key::push_layout_key(window, Some(&key));
        let id = crate::fast::layout::request_layout(window, &spacer_style, &[]);
        crate::fast::layout_key::pop_layout_key(window);
        ids.0.push(id);
    }

    for idx in laid_out_range.clone() {
        let id = window.with_list_item_layout_key(idx, |window| {
            Div::request_child_at(children, idx, window, cx)
        });
        ids.0.push(id);
    }

    if let Some(spec) = trailing {
        let spacer_style = build_spacer_style(
            container.axis,
            container.is_block,
            spec,
            &cross,
            scale_factor,
        );
        let key = ElementId::NamedInteger(SharedString::new_static("gpui::scroll_cull_spacer"), 1);
        crate::fast::layout_key::push_layout_key(window, Some(&key));
        let id = crate::fast::layout::request_layout(window, &spacer_style, &[]);
        crate::fast::layout_key::pop_layout_key(window);
        ids.0.push(id);
    }

    let container_id = crate::fast::layout::request_layout(window, style, &ids.0);
    let plan = LazyLayoutPlan {
        axis: container.axis,
        is_block: container.is_block,
        scale_factor,
        gap_dp: container.gap_dp,
        pad_start_dp: container.pad_start_dp,
        border_start_dp: container.border_start_dp,
        cross_pad_start_dp: container.cross_pad_start_dp,
        cross_pad_end_dp: container.cross_pad_end_dp,
        cross_border_start_dp: container.cross_border_start_dp,
        cross_border_end_dp: container.cross_border_end_dp,
        align_items: container.align_items,
        positions,
        cross,
        laid_out_range,
        has_leading_spacer: leading.is_some(),
        prepainted_range: 0..0,
        verified_cross_px: used_cross_bound.then_some(estimated_inner_cross_px),
    };

    Some((
        container_id,
        ids,
        ScrollCullBox::new(ScrollCullState::Lazy(Box::new(plan))),
    ))
}

impl LazyLayoutPlan {
    pub(crate) fn populate_scroll_handle_bounds(
        &self,
        child_layout_ids: &[LayoutId],
        container_bounds: Bounds<Pixels>,
        scroll_handle: &ScrollHandle,
        window: &mut Window,
    ) -> (Point<Pixels>, Size<Pixels>) {
        let n = self.positions.len();
        let scale = self.scale_factor;
        let mut child_min = point(Pixels::MAX, Pixels::MAX);
        let mut child_max = Point::default();

        let (container_main_origin_dp, container_cross_origin_dp, container_cross_size_dp) =
            match self.axis {
                ScrollAxis::Vertical => (
                    container_bounds.origin.y.0 * scale,
                    container_bounds.origin.x.0 * scale,
                    container_bounds.size.width.0 * scale,
                ),
                ScrollAxis::Horizontal => (
                    container_bounds.origin.x.0 * scale,
                    container_bounds.origin.y.0 * scale,
                    container_bounds.size.height.0 * scale,
                ),
            };
        let main_origin_dp = container_main_origin_dp + self.border_start_dp + self.pad_start_dp;
        let inner_cross_start_dp =
            container_cross_origin_dp + self.cross_border_start_dp + self.cross_pad_start_dp;
        let inner_cross_size_dp = (container_cross_size_dp
            - self.cross_border_start_dp
            - self.cross_border_end_dp
            - self.cross_pad_start_dp
            - self.cross_pad_end_dp)
            .max(0.0);

        let layout_offset = usize::from(self.has_leading_spacer);
        let synthesize = |i: usize| -> Bounds<Pixels> {
            let (b_start_dp, b_end_dp) = self.positions.border_range_dp(i);
            let m0 = round_half_toward_zero(main_origin_dp + b_start_dp);
            let m1 = round_half_toward_zero(main_origin_dp + b_end_dp);
            let (c0, c1) = match self.cross.child_cross(i) {
                ChildCross::Full => (
                    round_half_toward_zero(inner_cross_start_dp),
                    round_half_toward_zero(inner_cross_start_dp + inner_cross_size_dp),
                ),
                ChildCross::FixedDp {
                    dp,
                    m_start_dp,
                    m_end_dp,
                } => {
                    let c_start = match self.align_items {
                        Some(AlignItems::Center) if !self.is_block => {
                            inner_cross_start_dp
                                + (inner_cross_size_dp - (dp + m_start_dp + m_end_dp)) * 0.5
                                + m_start_dp
                        }
                        Some(AlignItems::End | AlignItems::FlexEnd) if !self.is_block => {
                            inner_cross_start_dp + inner_cross_size_dp - dp - m_end_dp
                        }
                        _ => inner_cross_start_dp + m_start_dp,
                    };
                    (
                        round_half_toward_zero(c_start),
                        round_half_toward_zero(c_start + dp),
                    )
                }
            };
            match self.axis {
                ScrollAxis::Vertical => Bounds::new(
                    point(px(c0 / scale), px(m0 / scale)),
                    size(px((c1 - c0) / scale), px((m1 - m0) / scale)),
                ),
                ScrollAxis::Horizontal => Bounds::new(
                    point(px(m0 / scale), px(c0 / scale)),
                    size(px((m1 - m0) / scale), px((c1 - c0) / scale)),
                ),
            }
        };

        let mut state = scroll_handle.0.borrow_mut();
        let is_uniform = matches!(self.positions, ChildPositions::Uniform { .. })
            && matches!(self.cross, CrossSummary::Uniform(_));
        if n > 0 && is_uniform && state.bounds_are_uniform && state.child_bounds.len() == n {
            let first = if self.laid_out_range.contains(&0) {
                window.layout_bounds(child_layout_ids[layout_offset - self.laid_out_range.start])
            } else {
                synthesize(0)
            };
            let last_idx = n - 1;
            let last = if self.laid_out_range.contains(&last_idx) {
                window.layout_bounds(
                    child_layout_ids[layout_offset + (last_idx - self.laid_out_range.start)],
                )
            } else {
                synthesize(last_idx)
            };
            if state.child_bounds[0] == first && state.child_bounds[last_idx] == last {
                let mut exact = true;
                for i in self.laid_out_range.clone() {
                    let id_idx = layout_offset + (i - self.laid_out_range.start);
                    let actual = window.layout_bounds(child_layout_ids[id_idx]);
                    if state.child_bounds[i] != actual {
                        state.child_bounds[i] = actual;
                        exact = false;
                    }
                }
                if exact {
                    child_min = first.origin.min(&last.origin);
                    child_max = first.bottom_right().max(&last.bottom_right());
                    return (child_min, (child_max - child_min).into());
                }
            }
        }

        state.child_bounds.clear();
        state.child_bounds.reserve(n);

        for i in 0..n {
            let bounds = if self.laid_out_range.contains(&i) {
                let id_idx = layout_offset + (i - self.laid_out_range.start);
                window.layout_bounds(child_layout_ids[id_idx])
            } else {
                synthesize(i)
            };
            child_min = child_min.min(&bounds.origin);
            child_max = child_max.max(&bounds.bottom_right());
            state.child_bounds.push(bounds);
        }
        state.bounds_are_uniform = is_uniform;

        (child_min, (child_max - child_min).into())
    }

    pub(crate) fn prepaint(
        &mut self,
        children: &mut DivChildren,
        style: &Style,
        bounds: Bounds<Pixels>,
        taffy_origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mask = window.content_mask().bounds;
        if mask.size.width <= Pixels::ZERO || mask.size.height <= Pixels::ZERO {
            self.prepainted_range = 0..0;
            return;
        }
        if let Some(verified_cross_px) = self.verified_cross_px {
            let cross_bp_px = (self.cross_border_start_dp
                + self.cross_border_end_dp
                + self.cross_pad_start_dp
                + self.cross_pad_end_dp)
                / self.scale_factor;
            let actual_outer_cross_px = match self.axis {
                ScrollAxis::Vertical => bounds.size.width.0,
                ScrollAxis::Horizontal => bounds.size.height.0,
            };
            let actual_inner_cross_px = (actual_outer_cross_px - cross_bp_px).max(0.0);
            if actual_inner_cross_px < verified_cross_px {
                let full_range = 0..self.positions.len();
                self.prepaint_with_relayout_missing(
                    children,
                    style,
                    bounds,
                    taffy_origin,
                    full_range,
                    window,
                    cx,
                );
                return;
            }
        }
        let scale = self.scale_factor;
        let scrolled_origin = taffy_origin + window.pixel_snap_point(window.element_offset());
        let (content_origin_dp, mask_min_px, mask_max_px) = match self.axis {
            ScrollAxis::Vertical => (
                scrolled_origin.y.0 * scale + self.border_start_dp + self.pad_start_dp,
                mask.top().0 - PREPAINT_BLEED_PX,
                mask.bottom().0 + PREPAINT_BLEED_PX,
            ),
            ScrollAxis::Horizontal => (
                scrolled_origin.x.0 * scale + self.border_start_dp + self.pad_start_dp,
                mask.left().0 - PREPAINT_BLEED_PX,
                mask.right().0 + PREPAINT_BLEED_PX,
            ),
        };
        let req_min_dp = mask_min_px * scale - content_origin_dp;
        let req_max_dp = mask_max_px * scale - content_origin_dp;
        let req_range = self.positions.visible_range_dp(req_min_dp, req_max_dp);
        if req_range.is_empty() {
            self.prepainted_range = 0..0;
            return;
        }

        if req_range.start >= self.laid_out_range.start && req_range.end <= self.laid_out_range.end
        {
            for idx in req_range.clone() {
                Div::prepaint_child_at(children, idx, window, cx);
            }
            self.prepainted_range = req_range;
            return;
        }

        self.prepaint_with_relayout_missing(
            children,
            style,
            bounds,
            taffy_origin,
            req_range,
            window,
            cx,
        );
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn prepaint_with_relayout_missing(
        &mut self,
        children: &mut DivChildren,
        style: &Style,
        bounds: Bounds<Pixels>,
        taffy_origin: Point<Pixels>,
        req_range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scale = self.scale_factor;
        let laid = self.laid_out_range.clone();
        let ov_start = req_range.start.max(laid.start);
        let ov_end = req_range.end.min(laid.end);
        let has_overlap = ov_start < ov_end;

        let mut temp_ids = PooledLayoutIds(take_layout_ids_vec(req_range.len() + 3));

        let push_spacer =
            |ids: &mut Vec<LayoutId>, spec: SpacerSpec, window: &mut Window, cx: &mut App| {
                let spacer_style =
                    build_spacer_style(self.axis, self.is_block, spec, &self.cross, scale);
                let id = window.request_layout(spacer_style, None, cx);
                ids.push(id);
            };

        if let Some(spec) = leading_spacer_spec(&self.positions, req_range.start, self.gap_dp) {
            push_spacer(&mut temp_ids.0, spec, window, cx);
        }

        if has_overlap {
            for idx in req_range.start..ov_start {
                let id = window.with_layout_key_of_prepainting_element(|window| {
                    window.with_list_item_layout_key(idx, |window| {
                        Div::request_child_at(children, idx, window, cx)
                    })
                });
                temp_ids.0.push(id);
            }
            if let Some(spec) = middle_spacer_spec(&self.positions, ov_start, ov_end) {
                push_spacer(&mut temp_ids.0, spec, window, cx);
            }
            for idx in ov_end..req_range.end {
                let id = window.with_layout_key_of_prepainting_element(|window| {
                    window.with_list_item_layout_key(idx, |window| {
                        Div::request_child_at(children, idx, window, cx)
                    })
                });
                temp_ids.0.push(id);
            }
        } else {
            for idx in req_range.clone() {
                let id = window.with_layout_key_of_prepainting_element(|window| {
                    window.with_list_item_layout_key(idx, |window| {
                        Div::request_child_at(children, idx, window, cx)
                    })
                });
                temp_ids.0.push(id);
            }
        }

        if let Some(spec) = trailing_spacer_spec(&self.positions, req_range.end) {
            push_spacer(&mut temp_ids.0, spec, window, cx);
        }

        let mut temp_style = style.clone();
        temp_style.size = size(
            Length::Definite(bounds.size.width.into()),
            Length::Definite(bounds.size.height.into()),
        );
        temp_style.min_size = temp_style.size;
        temp_style.max_size = temp_style.size;
        temp_style.margin = Edges::default();

        let temp_container_id = window.request_layout(temp_style, temp_ids.0.iter().copied(), cx);
        window.compute_layout(
            temp_container_id,
            size(
                AvailableSpace::Definite(bounds.size.width),
                AvailableSpace::Definite(bounds.size.height),
            ),
            cx,
        );

        for idx in req_range.clone() {
            if laid.contains(&idx) {
                Div::prepaint_child_at(children, idx, window, cx);
            } else {
                window.with_element_offset(taffy_origin, |window| {
                    Div::prepaint_child_at(children, idx, window, cx);
                });
            }
        }
        self.prepainted_range = req_range;
    }
}

#[inline]
fn is_child_pure_at(children: &mut DivChildren, idx: usize) -> bool {
    match children {
        DivChildren::Divs(divs) => is_pure_div_subtree(&mut divs.0[idx].div),
        DivChildren::Many(many) => is_pure_any_element(&mut many.0[idx]),
        DivChildren::Text(_) | DivChildren::Empty => true,
        DivChildren::One(child) => is_pure_any_element(child),
    }
}

#[inline]
fn all_children_pure(children: &mut DivChildren) -> bool {
    match children {
        DivChildren::Empty | DivChildren::Text(_) => true,
        DivChildren::One(child) => is_pure_any_element(child),
        DivChildren::Divs(divs) => divs.0.iter_mut().all(|c| is_pure_div_subtree(&mut c.div)),
        DivChildren::Many(many) => many.0.iter_mut().all(is_pure_any_element),
    }
}

fn binary_search_vertical(
    child_layout_ids: &[LayoutId],
    min_y: Pixels,
    max_y: Pixels,
    window: &mut Window,
) -> Range<usize> {
    let n = child_layout_ids.len();
    let mut lo = 0usize;
    let mut hi = n;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if window.layout_bounds(child_layout_ids[mid]).bottom() <= min_y {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let start = lo;
    let mut end_lo = start;
    let mut end_hi = n;
    while end_lo < end_hi {
        let mid = end_lo + (end_hi - end_lo) / 2;
        if window.layout_bounds(child_layout_ids[mid]).top() < max_y {
            end_lo = mid + 1;
        } else {
            end_hi = mid;
        }
    }
    start..end_lo
}

fn binary_search_horizontal(
    child_layout_ids: &[LayoutId],
    min_x: Pixels,
    max_x: Pixels,
    window: &mut Window,
) -> Range<usize> {
    let n = child_layout_ids.len();
    let mut lo = 0usize;
    let mut hi = n;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if window.layout_bounds(child_layout_ids[mid]).right() <= min_x {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let start = lo;
    let mut end_lo = start;
    let mut end_hi = n;
    while end_lo < end_hi {
        let mid = end_lo + (end_hi - end_lo) / 2;
        if window.layout_bounds(child_layout_ids[mid]).left() < max_x {
            end_lo = mid + 1;
        } else {
            end_hi = mid;
        }
    }
    start..end_lo
}

pub(crate) fn prepaint_culled(
    children: &mut DivChildren,
    child_layout_ids: &[LayoutId],
    style: &Style,
    monotonic_y: bool,
    monotonic_x: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<ScrollCullBox> {
    if !is_enabled() {
        return None;
    }
    let n = children.len();
    if n < PREPAINT_CULL_MIN_CHILDREN || child_layout_ids.len() != n {
        return None;
    }
    let mask = window.content_mask().bounds;
    let expanded = if mask.size.width <= Pixels::ZERO || mask.size.height <= Pixels::ZERO {
        Bounds::default()
    } else {
        Bounds::new(
            point(
                mask.origin.x - px(PREPAINT_BLEED_PX),
                mask.origin.y - px(PREPAINT_BLEED_PX),
            ),
            size(
                mask.size.width + px(PREPAINT_BLEED_PX * 2.0),
                mask.size.height + px(PREPAINT_BLEED_PX * 2.0),
            ),
        )
    };
    let mask_empty = expanded.size.width <= Pixels::ZERO || expanded.size.height <= Pixels::ZERO;

    let vertical_only =
        style.overflow.y == Overflow::Scroll && style.overflow.x != Overflow::Scroll;
    let horizontal_only =
        style.overflow.x == Overflow::Scroll && style.overflow.y != Overflow::Scroll;

    let check_y = style.overflow.y == Overflow::Scroll;
    let check_x = style.overflow.x == Overflow::Scroll;
    let text_ctx = TextContainmentCtx::from_window_and_style(window, style);
    let all_cullable = all_children_pure(children)
        && (0..n).all(|idx| {
            let b = window.layout_bounds(child_layout_ids[idx]);
            child_contained_for_cull(children, idx, b, check_y, check_x, text_ctx)
        });
    if all_cullable {
        if mask_empty {
            return Some(ScrollCullBox::new(ScrollCullState::PrepaintRange(0..0)));
        }
        if monotonic_y && style.overflow.y == Overflow::Scroll {
            let range =
                binary_search_vertical(child_layout_ids, expanded.top(), expanded.bottom(), window);
            if vertical_only {
                for idx in range.clone() {
                    Div::prepaint_child_at(children, idx, window, cx);
                }
                return Some(ScrollCullBox::new(ScrollCullState::PrepaintRange(range)));
            }
            let mut indices = Vec::with_capacity(range.len());
            for idx in range {
                let b = window.layout_bounds(child_layout_ids[idx]);
                if b.right() > expanded.left() && b.left() < expanded.right() {
                    Div::prepaint_child_at(children, idx, window, cx);
                    indices.push(idx);
                }
            }
            return Some(ScrollCullBox::new(ScrollCullState::PrepaintIndices(
                indices,
            )));
        }
        if monotonic_x && style.overflow.x == Overflow::Scroll {
            let range = binary_search_horizontal(
                child_layout_ids,
                expanded.left(),
                expanded.right(),
                window,
            );
            if horizontal_only {
                for idx in range.clone() {
                    Div::prepaint_child_at(children, idx, window, cx);
                }
                return Some(ScrollCullBox::new(ScrollCullState::PrepaintRange(range)));
            }
            let mut indices = Vec::with_capacity(range.len());
            for idx in range {
                let b = window.layout_bounds(child_layout_ids[idx]);
                if b.bottom() > expanded.top() && b.top() < expanded.bottom() {
                    Div::prepaint_child_at(children, idx, window, cx);
                    indices.push(idx);
                }
            }
            return Some(ScrollCullBox::new(ScrollCullState::PrepaintIndices(
                indices,
            )));
        }
    }

    let mut indices = Vec::with_capacity(32);
    for (idx, &layout_id) in child_layout_ids.iter().enumerate() {
        let b = window.layout_bounds(layout_id);
        let visible = !mask_empty
            && (!check_x || (b.right() > expanded.left() && b.left() < expanded.right()))
            && (!check_y || (b.bottom() > expanded.top() && b.top() < expanded.bottom()));
        if visible
            || !is_child_pure_at(children, idx)
            || !child_contained_for_cull(children, idx, b, check_y, check_x, text_ctx)
        {
            Div::prepaint_child_at(children, idx, window, cx);
            indices.push(idx);
        }
    }
    Some(ScrollCullBox::new(ScrollCullState::PrepaintIndices(
        indices,
    )))
}

impl ScrollCullState {
    pub(crate) fn paint(&self, children: &mut DivChildren, window: &mut Window, cx: &mut App) {
        match self {
            Self::Empty => {}
            Self::Lazy(plan) => {
                for idx in plan.prepainted_range.clone() {
                    Div::paint_child_at(children, idx, window, cx);
                }
            }
            Self::PrepaintRange(range) => {
                for idx in range.clone() {
                    Div::paint_child_at(children, idx, window, cx);
                }
            }
            Self::PrepaintIndices(indices) => {
                for &idx in indices {
                    Div::paint_child_at(children, idx, window, cx);
                }
            }
        }
    }
}

#[inline(always)]
pub(crate) fn update_monotonic(
    child_bounds: Bounds<Pixels>,
    prev_top: &mut Pixels,
    prev_bottom: &mut Pixels,
    prev_left: &mut Pixels,
    prev_right: &mut Pixels,
    monotonic_y: &mut bool,
    monotonic_x: &mut bool,
) {
    let top = child_bounds.top();
    let bottom = child_bounds.bottom();
    let left = child_bounds.left();
    let right = child_bounds.right();
    if top < *prev_top || bottom < *prev_bottom {
        *monotonic_y = false;
    }
    if left < *prev_left || right < *prev_right {
        *monotonic_x = false;
    }
    *prev_top = top;
    *prev_bottom = bottom;
    *prev_left = left;
    *prev_right = right;
}

#[inline(always)]
pub(crate) fn as_lazy_mut(state: &mut ScrollCullState) -> Option<&mut LazyLayoutPlan> {
    match state {
        ScrollCullState::Lazy(plan) => Some(plan),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AnyWindowHandle, AppContext as _, Context, DevicePixels, Font, FontId, FontMetrics,
        FontRun, GlyphId, ImageSource, InputEvent as _, IntoElement as _, KeyDownEvent, Keystroke,
        LineLayout, NoopTextSystem, ParentElement as _, PlatformInput, PlatformTextSystem, Render,
        RenderGlyphParams, RenderImage, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _,
        Styled as _, TestAppContext, TextRenderingMode, TouchPhase, div, img, rgb,
    };
    use std::{
        borrow::Cow,
        cell::Cell,
        rc::Rc,
        sync::Arc,
        time::{Duration, Instant},
    };

    struct GlyphTestTextSystem(NoopTextSystem);

    impl PlatformTextSystem for GlyphTestTextSystem {
        fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> crate::Result<()> {
            self.0.add_fonts(fonts)
        }

        fn all_font_names(&self) -> Vec<String> {
            self.0.all_font_names()
        }

        fn font_id(&self, descriptor: &Font) -> crate::Result<FontId> {
            self.0.font_id(descriptor)
        }

        fn font_metrics(&self, font_id: FontId) -> FontMetrics {
            self.0.font_metrics(font_id)
        }

        fn typographic_bounds(
            &self,
            font_id: FontId,
            glyph_id: GlyphId,
        ) -> crate::Result<Bounds<f32>> {
            self.0.typographic_bounds(font_id, glyph_id)
        }

        fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> crate::Result<Size<f32>> {
            self.0.advance(font_id, glyph_id)
        }

        fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
            self.0.glyph_for_char(font_id, ch)
        }

        fn glyph_raster_bounds(
            &self,
            _params: &RenderGlyphParams,
        ) -> crate::Result<Bounds<DevicePixels>> {
            Ok(Bounds {
                origin: point(DevicePixels(0), DevicePixels(-8)),
                size: size(DevicePixels(5), DevicePixels(9)),
            })
        }

        fn rasterize_glyph(
            &self,
            _params: &RenderGlyphParams,
            raster_bounds: Bounds<DevicePixels>,
        ) -> crate::Result<(Size<DevicePixels>, Vec<u8>)> {
            let area = raster_bounds.size.width.0 * raster_bounds.size.height.0;
            Ok((raster_bounds.size, vec![u8::MAX; area as usize]))
        }

        fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
            self.0.layout_line(text, font_size, runs)
        }

        fn recommended_rendering_mode(
            &self,
            font_id: FontId,
            font_size: Pixels,
        ) -> TextRenderingMode {
            self.0.recommended_rendering_mode(font_id, font_size)
        }
    }

    fn with_cull_enabled<R>(enabled: bool, f: impl FnOnce() -> R) -> R {
        struct Guard(bool);
        impl Drop for Guard {
            fn drop(&mut self) {
                SCROLL_CULL_ENABLED.with(|flag| flag.set(self.0));
            }
        }
        let prev = SCROLL_CULL_ENABLED.with(|flag| flag.replace(enabled));
        let _guard = Guard(prev);
        f()
    }

    fn new_test_context() -> TestAppContext {
        TestAppContext::with_text_system(Arc::new(GlyphTestTextSystem(NoopTextSystem::new())))
    }

    fn open_sized_window<V: Render + 'static>(
        cx: &mut TestAppContext,
        width: f32,
        height: f32,
        cull_enabled: bool,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) -> crate::WindowHandle<V> {
        with_cull_enabled(cull_enabled, || {
            cx.open_window(size(px(width), px(height)), |window, cx| build(window, cx))
        })
    }

    fn notify_view<V: Render + 'static>(
        cx: &mut TestAppContext,
        win: crate::WindowHandle<V>,
        cull_enabled: bool,
        f: impl FnOnce(&mut V, &mut Window, &mut Context<V>),
    ) {
        with_cull_enabled(cull_enabled, || {
            win.update(cx, |view, window, cx| {
                f(view, window, cx);
                cx.notify();
            })
            .unwrap();
        });
    }

    fn draw_scene(
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        cull_enabled: bool,
    ) -> (Vec<String>, usize) {
        with_cull_enabled(cull_enabled, || {
            cx.update_window(window, |_, window, cx| {
                let before = window.layout_stats();
                window.draw(cx).clear(cx);
                let after = window.layout_stats();
                let nodes = ((after.nodes_created - before.nodes_created)
                    + (after.nodes_reused - before.nodes_reused))
                    as usize;
                let drawn = crate::fast::layers::verify::drawn(&window.rendered_frame.scene);
                (drawn, nodes)
            })
            .unwrap()
        })
    }

    struct ScrollAppView {
        rows: usize,
        scroll: ScrollHandle,
        with_bg: bool,
    }

    impl Render for ScrollAppView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            let mut container = div()
                .id("rows")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .text_size(px(14.0))
                .line_height(px(24.0))
                .text_color(rgb(0x000000));
            if self.with_bg {
                container = container.bg(rgb(0xffffff));
            }
            container.children((1..=self.rows).map(|number| {
                div()
                    .w(px(960.0))
                    .h(px(48.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .p(px(12.0))
                    .bg(rgb(if number % 2 == 1 { 0xf5f5f5 } else { 0xe6e6e6 }))
                    .child(format!("Item {number}"))
            }))
        }
    }

    #[test]
    fn scroll_app_7000_exact_parity_top_middle_bottom_and_resize() {
        for scale in [1.0f32, 1.25f32] {
            let mut cx_fast = new_test_context();
            let mut cx_base = new_test_context();
            let scroll_fast = ScrollHandle::new();
            let scroll_base = ScrollHandle::new();
            let win_fast = open_sized_window(&mut cx_fast, 1000.0, 700.0, true, {
                let scroll = scroll_fast.clone();
                move |window, _| {
                    window.set_scale_factor(scale);
                    window.set_scroll_layers(false);
                    ScrollAppView {
                        rows: 7000,
                        scroll,
                        with_bg: false,
                    }
                }
            });
            let win_base = open_sized_window(&mut cx_base, 1000.0, 700.0, false, {
                let scroll = scroll_base.clone();
                move |window, _| {
                    window.set_scale_factor(scale);
                    window.set_scroll_layers(false);
                    ScrollAppView {
                        rows: 7000,
                        scroll,
                        with_bg: false,
                    }
                }
            });

            let h_fast: AnyWindowHandle = win_fast.into();
            let h_base: AnyWindowHandle = win_base.into();

            let check_step = |cx_fast: &mut TestAppContext,
                              cx_base: &mut TestAppContext,
                              scroll_fast: &ScrollHandle,
                              scroll_base: &ScrollHandle,
                              label: &str| {
                let (drawn_fast, nodes_fast) = draw_scene(cx_fast, h_fast, true);
                let (drawn_base, nodes_base) = draw_scene(cx_base, h_base, false);
                assert_eq!(
                    drawn_fast, drawn_base,
                    "scene mismatch at {label} scale={scale}"
                );
                assert_eq!(
                    scroll_fast.max_offset(),
                    scroll_base.max_offset(),
                    "max_offset mismatch at {label} scale={scale}"
                );
                assert_eq!(
                    scroll_fast.offset(),
                    scroll_base.offset(),
                    "offset mismatch at {label} scale={scale}"
                );
                assert_eq!(scroll_fast.children_count(), 7000);
                assert_eq!(scroll_fast.children_count(), scroll_base.children_count());
                for probe in [0, 1, 15, 3500, 6998, 6999] {
                    assert_eq!(
                        scroll_fast.bounds_for_item(probe),
                        scroll_base.bounds_for_item(probe),
                        "bounds mismatch for item {probe} at {label} scale={scale}"
                    );
                }
                assert_eq!(scroll_fast.top_item(), scroll_base.top_item());
                assert_eq!(scroll_fast.bottom_item(), scroll_base.bottom_item());
                assert!(
                    nodes_fast < 120 && nodes_base > 10_000,
                    "expected lazy layout nodes ({nodes_fast}) << full ({nodes_base}) at {label}"
                );
            };

            check_step(
                &mut cx_fast,
                &mut cx_base,
                &scroll_fast,
                &scroll_base,
                "top",
            );

            for (label, offset_y) in [
                ("middle", -168_000.0),
                ("bottom", -335_300.0),
                ("overshot_bottom", -999_999.0),
                ("overshot_top", 500.0),
                ("near_middle", -100_024.0),
            ] {
                scroll_fast.set_offset(point(px(0.0), px(offset_y)));
                scroll_base.set_offset(point(px(0.0), px(offset_y)));
                notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
                notify_view(&mut cx_base, win_base, false, |_, _, _| {});
                check_step(
                    &mut cx_fast,
                    &mut cx_base,
                    &scroll_fast,
                    &scroll_base,
                    label,
                );
            }

            with_cull_enabled(true, || {
                cx_fast.simulate_window_resize(h_fast, size(px(1000.0), px(350.0)));
            });
            with_cull_enabled(false, || {
                cx_base.simulate_window_resize(h_base, size(px(1000.0), px(350.0)));
            });
            check_step(
                &mut cx_fast,
                &mut cx_base,
                &scroll_fast,
                &scroll_base,
                "resize_smaller",
            );

            with_cull_enabled(true, || {
                cx_fast.simulate_window_resize(h_fast, size(px(1000.0), px(950.0)));
            });
            with_cull_enabled(false, || {
                cx_base.simulate_window_resize(h_base, size(px(1000.0), px(950.0)));
            });
            check_step(
                &mut cx_fast,
                &mut cx_base,
                &scroll_fast,
                &scroll_base,
                "resize_larger",
            );
        }
    }

    struct HeterogeneousFlexView {
        rows: usize,
        scroll: ScrollHandle,
    }

    impl Render for HeterogeneousFlexView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            div()
                .id("hetero")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .gap(px(10.0))
                .p(px(16.0))
                .border_1()
                .border_color(rgb(0x444444))
                .bg(rgb(0xffffff))
                .children((0..self.rows).map(|i| {
                    let h = match i % 3 {
                        0 => 40.0,
                        1 => 64.0,
                        _ => 88.0,
                    };
                    div()
                        .w(px(500.0))
                        .h(px(h))
                        .flex_shrink_0()
                        .my(px(6.0))
                        .mx(px(8.0))
                        .p(px(4.0))
                        .bg(rgb(if i % 2 == 0 { 0xeeeeee } else { 0xdcdcdc }))
                        .child(format!("Row {i}"))
                }))
        }
    }

    #[test]
    fn scroll_app_gap_padding_margins_and_border_parity() {
        for scale in [1.0f32, 1.25f32] {
            let mut cx_fast = new_test_context();
            let mut cx_base = new_test_context();
            let scroll_fast = ScrollHandle::new();
            let scroll_base = ScrollHandle::new();
            let win_fast = open_sized_window(&mut cx_fast, 800.0, 400.0, true, {
                let scroll = scroll_fast.clone();
                move |window, _| {
                    window.set_scale_factor(scale);
                    window.set_scroll_layers(false);
                    HeterogeneousFlexView { rows: 300, scroll }
                }
            });
            let win_base = open_sized_window(&mut cx_base, 800.0, 400.0, false, {
                let scroll = scroll_base.clone();
                move |window, _| {
                    window.set_scale_factor(scale);
                    window.set_scroll_layers(false);
                    HeterogeneousFlexView { rows: 300, scroll }
                }
            });
            let h_fast: AnyWindowHandle = win_fast.into();
            let h_base: AnyWindowHandle = win_base.into();

            for offset_y in [0.0, -500.0, -10_000.0, -50_000.0] {
                scroll_fast.set_offset(point(px(0.0), px(offset_y)));
                scroll_base.set_offset(point(px(0.0), px(offset_y)));
                notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
                notify_view(&mut cx_base, win_base, false, |_, _, _| {});
                let (drawn_fast, nodes_fast) = draw_scene(&mut cx_fast, h_fast, true);
                let (drawn_base, nodes_base) = draw_scene(&mut cx_base, h_base, false);
                assert_eq!(drawn_fast, drawn_base, "offset={offset_y} scale={scale}");
                assert_eq!(scroll_fast.max_offset(), scroll_base.max_offset());
                for probe in [0, 1, 50, 150, 299] {
                    assert_eq!(
                        scroll_fast.bounds_for_item(probe),
                        scroll_base.bounds_for_item(probe),
                        "item {probe} offset={offset_y} scale={scale}"
                    );
                }
                assert!(nodes_fast < 120 && nodes_base > 500);
            }
        }
    }

    fn make_dashboard_images() -> Vec<Arc<RenderImage>> {
        (0..10)
            .map(|i| {
                let r = (40 + i * 20) as u8;
                let g = (180 - i * 12) as u8;
                let b = (90 + i * 15) as u8;
                let frame = image::Frame::new(image::RgbaImage::from_pixel(
                    4,
                    4,
                    image::Rgba([r, g, b, 255]),
                ));
                Arc::new(RenderImage::new(smallvec::smallvec![frame]))
            })
            .collect()
    }

    struct DashboardTestView {
        rows: usize,
        refresh_count: usize,
        enabled: bool,
        scroll: ScrollHandle,
        images: Vec<Arc<RenderImage>>,
    }

    impl Render for DashboardTestView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            div()
                .size_full()
                .bg(rgb(0xffffff))
                .flex()
                .flex_col()
                .text_color(rgb(0x202124))
                .child(
                    div()
                        .h(px(70.0))
                        .flex_shrink_0()
                        .px(px(24.0))
                        .flex()
                        .items_center()
                        .text_size(px(22.0))
                        .child("Project dashboard"),
                )
                .child(
                    div()
                        .h(px(56.0))
                        .flex_shrink_0()
                        .px(px(24.0))
                        .flex()
                        .items_center()
                        .gap(px(32.0))
                        .child(div().w(px(360.0)).h(px(40.0)).child("Project notes"))
                        .child(
                            div()
                                .id("refresh")
                                .w(px(160.0))
                                .h(px(40.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(0xe5e7eb))
                                .child("Refresh"),
                        )
                        .child(
                            div()
                                .id("toggle")
                                .ml(px(16.0))
                                .w(px(160.0))
                                .h(px(40.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(if self.enabled { 0xc8e6c9 } else { 0xe5e7eb }))
                                .child(if self.enabled { "Enabled" } else { "Disabled" }),
                        ),
                )
                .child(
                    div()
                        .h(px(54.0))
                        .flex_shrink_0()
                        .px(px(24.0))
                        .flex()
                        .items_center()
                        .text_size(px(13.0))
                        .text_color(rgb(0x555555))
                        .child(format!(
                            "Status: {} | Refresh count: {}",
                            if self.enabled { "enabled" } else { "disabled" },
                            self.refresh_count
                        )),
                )
                .child(
                    div()
                        .id("project-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .px(px(24.0))
                        .children((1..=self.rows).map(|number| {
                            let image = self.images[(number - 1) % self.images.len()].clone();
                            div()
                                .h(px(92.0))
                                .w_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(16.0))
                                .border_b_1()
                                .border_color(rgb(0xdddddd))
                                .px(px(8.0))
                                .child(img(ImageSource::Render(image)).size(px(64.0)))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(16.0))
                                                .child(format!("Project {number}")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .text_color(rgb(0x666666))
                                                .child(format!(
                                                    "Project {number} includes planning notes, recent activity, and team status."
                                                )),
                                        ),
                                )
                        })),
                )
        }
    }

    #[test]
    fn dashboard_app_1000_refresh_toggle_scroll_parity() {
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let images = make_dashboard_images();
        let win_fast = open_sized_window(&mut cx_fast, 1000.0, 700.0, true, {
            let scroll = scroll_fast.clone();
            let images = images.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                DashboardTestView {
                    rows: 1000,
                    refresh_count: 0,
                    enabled: true,
                    scroll,
                    images,
                }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 1000.0, 700.0, false, {
            let scroll = scroll_base.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                DashboardTestView {
                    rows: 1000,
                    refresh_count: 0,
                    enabled: true,
                    scroll,
                    images,
                }
            }
        });
        let h_fast: AnyWindowHandle = win_fast.into();
        let h_base: AnyWindowHandle = win_base.into();

        let (d1, n_fast) = draw_scene(&mut cx_fast, h_fast, true);
        let (d2, n_base) = draw_scene(&mut cx_base, h_base, false);
        assert_eq!(d1, d2);
        assert_eq!(scroll_fast.max_offset(), scroll_base.max_offset());
        assert!(
            n_fast < 150 && n_base > 6000,
            "dashboard lazy nodes ({n_fast}) must be << full ({n_base})"
        );

        notify_view(&mut cx_fast, win_fast, true, |v, _, _| {
            v.refresh_count += 1;
        });
        notify_view(&mut cx_base, win_base, false, |v, _, _| {
            v.refresh_count += 1;
        });
        let (d1, n_fast) = draw_scene(&mut cx_fast, h_fast, true);
        let (d2, n_base) = draw_scene(&mut cx_base, h_base, false);
        assert_eq!(d1, d2);
        assert!(n_fast < 150 && n_base > 6000);

        notify_view(&mut cx_fast, win_fast, true, |v, _, _| {
            v.enabled = !v.enabled;
        });
        notify_view(&mut cx_base, win_base, false, |v, _, _| {
            v.enabled = !v.enabled;
        });
        let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
        let (d2, _) = draw_scene(&mut cx_base, h_base, false);
        assert_eq!(d1, d2);

        for offset_y in [-4600.0, -45_000.0, -200_000.0] {
            scroll_fast.set_offset(point(px(0.0), px(offset_y)));
            scroll_base.set_offset(point(px(0.0), px(offset_y)));
            notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
            notify_view(&mut cx_base, win_base, false, |_, _, _| {});
            let (d1, n_fast) = draw_scene(&mut cx_fast, h_fast, true);
            let (d2, n_base) = draw_scene(&mut cx_base, h_base, false);
            assert_eq!(d1, d2, "dashboard scroll mismatch at {offset_y}");
            assert_eq!(scroll_fast.max_offset(), scroll_base.max_offset());
            assert_eq!(scroll_fast.offset(), scroll_base.offset());
            assert!(n_fast < 150 && n_base > 6000);
        }
    }

    struct HorizontalScrollView {
        items: usize,
        scroll: ScrollHandle,
    }

    impl Render for HorizontalScrollView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            div()
                .id("h-scroll")
                .size_full()
                .flex()
                .flex_row()
                .overflow_x_scroll()
                .track_scroll(&self.scroll)
                .gap(px(8.0))
                .p(px(12.0))
                .bg(rgb(0xffffff))
                .children((0..self.items).map(|i| {
                    div()
                        .w(px(120.0))
                        .h(px(80.0))
                        .flex_shrink_0()
                        .bg(rgb(if i % 2 == 0 { 0xe0f2fe } else { 0xbae6fd }))
                        .child(format!("Card {i}"))
                }))
        }
    }

    #[test]
    fn flex_row_horizontal_scroll_parity() {
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 600.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                HorizontalScrollView { items: 500, scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 600.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                HorizontalScrollView { items: 500, scroll }
            }
        });
        let h_fast: AnyWindowHandle = win_fast.into();
        let h_base: AnyWindowHandle = win_base.into();

        for offset_x in [0.0, -12_000.0, -90_000.0, 100.0] {
            scroll_fast.set_offset(point(px(offset_x), px(0.0)));
            scroll_base.set_offset(point(px(offset_x), px(0.0)));
            notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
            notify_view(&mut cx_base, win_base, false, |_, _, _| {});
            let (d1, n_fast) = draw_scene(&mut cx_fast, h_fast, true);
            let (d2, n_base) = draw_scene(&mut cx_base, h_base, false);
            assert_eq!(d1, d2, "horizontal mismatch at {offset_x}");
            assert_eq!(scroll_fast.max_offset(), scroll_base.max_offset());
            assert_eq!(scroll_fast.offset(), scroll_base.offset());
            assert!(n_fast < 80 && n_base > 900);
        }
    }

    struct AbsoluteChildScrollView {
        scroll: ScrollHandle,
    }

    impl Render for AbsoluteChildScrollView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            div()
                .id("abs-scroll")
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .bg(rgb(0xffffff))
                .children((0..120).map(|i| {
                    div()
                        .h(px(40.0))
                        .w_full()
                        .flex_shrink_0()
                        .bg(rgb(if i % 2 == 0 { 0xf3f4f6 } else { 0xe5e7eb }))
                        .child(format!("Row {i}"))
                }))
                .child(
                    div()
                        .absolute()
                        .top(px(50.0))
                        .left(px(50.0))
                        .size(px(40.0))
                        .bg(rgb(0xff0000)),
                )
        }
    }

    #[test]
    fn absolute_children_inside_scrollable_div_never_dropped() {
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 500.0, 300.0, true, {
            let scroll = scroll_fast.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                AbsoluteChildScrollView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 500.0, 300.0, false, {
            let scroll = scroll_base.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                AbsoluteChildScrollView { scroll }
            }
        });
        let h_fast: AnyWindowHandle = win_fast.into();
        let h_base: AnyWindowHandle = win_base.into();

        for offset_y in [0.0, -30.0, -1200.0, -4500.0] {
            scroll_fast.set_offset(point(px(0.0), px(offset_y)));
            scroll_base.set_offset(point(px(0.0), px(offset_y)));
            notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
            notify_view(&mut cx_base, win_base, false, |_, _, _| {});
            let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
            let (d2, _) = draw_scene(&mut cx_base, h_base, false);
            assert_eq!(d1, d2, "absolute child mismatch at {offset_y}");
        }
    }

    struct VariableHeightScrollView {
        scroll: ScrollHandle,
    }

    impl Render for VariableHeightScrollView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            div()
                .id("var-height")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .bg(rgb(0xffffff))
                .children((0..300).map(|i| {
                    let text = if i % 3 == 0 {
                        format!("Row {i} short")
                    } else if i % 3 == 1 {
                        format!("Row {i} medium length line with wrapping content across width")
                    } else {
                        format!(
                            "Row {i} long paragraph content repeated multiple times to force several wrapped lines inside the variable height container"
                        )
                    };
                    div()
                        .w(px(240.0))
                        .flex_shrink_0()
                        .p(px(8.0))
                        .bg(rgb(if i % 2 == 0 { 0xfef3c7 } else { 0xfde68a }))
                        .child(text)
                }))
        }
    }

    #[test]
    fn variable_height_children_fallback_culls_prepaint_and_paint() {
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 300.0, 400.0, true, {
            let scroll = scroll_fast.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                VariableHeightScrollView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 300.0, 400.0, false, {
            let scroll = scroll_base.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                VariableHeightScrollView { scroll }
            }
        });
        let h_fast: AnyWindowHandle = win_fast.into();
        let h_base: AnyWindowHandle = win_base.into();

        for offset_y in [0.0, -800.0, -4000.0, -50_000.0] {
            scroll_fast.set_offset(point(px(0.0), px(offset_y)));
            scroll_base.set_offset(point(px(0.0), px(offset_y)));
            notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
            notify_view(&mut cx_base, win_base, false, |_, _, _| {});
            let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
            let (d2, _) = draw_scene(&mut cx_base, h_base, false);
            assert_eq!(d1, d2, "variable height mismatch at {offset_y}");
            assert_eq!(scroll_fast.max_offset(), scroll_base.max_offset());
        }
    }

    struct FocusableOffscreenView {
        focus: crate::FocusHandle,
        scroll: ScrollHandle,
        keys_seen: Rc<Cell<usize>>,
    }

    impl Render for FocusableOffscreenView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            let keys_seen = self.keys_seen.clone();
            div()
                .id("focus-scroll")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    div()
                        .id("focusable-row-0")
                        .h(px(40.0))
                        .w_full()
                        .flex_shrink_0()
                        .track_focus(&self.focus)
                        .on_key_down(move |_: &KeyDownEvent, _, _| {
                            keys_seen.set(keys_seen.get() + 1);
                        })
                        .child("Focused row"),
                )
                .children((1..200).map(|i| {
                    div()
                        .h(px(40.0))
                        .w_full()
                        .flex_shrink_0()
                        .child(format!("Plain row {i}"))
                }))
        }
    }

    #[test]
    fn focusable_offscreen_child_keeps_keyboard_events() {
        let mut cx = new_test_context();
        let scroll = ScrollHandle::new();
        let keys_seen = Rc::new(Cell::new(0));
        let win = open_sized_window(&mut cx, 400.0, 200.0, true, {
            let scroll = scroll.clone();
            let keys_seen = keys_seen.clone();
            move |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                FocusableOffscreenView {
                    focus,
                    scroll,
                    keys_seen,
                }
            }
        });
        let handle: AnyWindowHandle = win.into();

        draw_scene(&mut cx, handle, true);
        scroll.set_offset(point(px(0.0), px(-4000.0)));
        win.update(&mut cx, |_, _, cx| cx.notify()).unwrap();
        draw_scene(&mut cx, handle, true);

        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                KeyDownEvent {
                    keystroke: Keystroke::parse("a").unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();

        assert_eq!(keys_seen.get(), 1);
    }

    struct OverflowHiddenVsScrollView {
        scrollable: bool,
    }

    impl Render for OverflowHiddenVsScrollView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            let children = (0..100).map(|i| {
                div()
                    .h(px(40.0))
                    .w_full()
                    .flex_shrink_0()
                    .bg(rgb(if i % 2 == 0 { 0xdbeafe } else { 0xbfdbfe }))
                    .child(format!("Row {i}"))
            });
            if self.scrollable {
                div()
                    .id("mode-box")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(children)
                    .into_any_element()
            } else {
                div()
                    .id("mode-box")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .children(children)
                    .into_any_element()
            }
        }
    }

    #[test]
    fn overflow_hidden_vs_overflow_scroll() {
        for scrollable in [false, true] {
            let mut cx_fast = new_test_context();
            let mut cx_base = new_test_context();
            let win_fast = open_sized_window(&mut cx_fast, 400.0, 200.0, true, move |window, _| {
                window.set_scroll_layers(false);
                OverflowHiddenVsScrollView { scrollable }
            });
            let win_base =
                open_sized_window(&mut cx_base, 400.0, 200.0, false, move |window, _| {
                    window.set_scroll_layers(false);
                    OverflowHiddenVsScrollView { scrollable }
                });
            let (d1, n_fast) = draw_scene(&mut cx_fast, win_fast.into(), true);
            let (d2, n_base) = draw_scene(&mut cx_base, win_base.into(), false);
            assert_eq!(d1, d2);
            if scrollable {
                assert!(n_fast < 50 && n_base > 150);
            } else {
                assert_eq!(n_fast, n_base);
            }
        }
    }

    struct NestedScrollView {
        outer: ScrollHandle,
        inner: ScrollHandle,
    }

    impl Render for NestedScrollView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl crate::IntoElement {
            div()
                .id("outer-scroll")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.outer)
                .bg(rgb(0xffffff))
                .children((0..30).map(|i| {
                    div()
                        .h(px(40.0))
                        .w_full()
                        .flex_shrink_0()
                        .bg(rgb(0xf1f5f9))
                        .child(format!("Outer top {i}"))
                }))
                .child(
                    div()
                        .id("inner-scroll")
                        .h(px(240.0))
                        .w_full()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&self.inner)
                        .bg(rgb(0xe2e8f0))
                        .children((0..200).map(|i| {
                            div()
                                .h(px(36.0))
                                .w_full()
                                .flex_shrink_0()
                                .bg(rgb(if i % 2 == 0 { 0xcbd5e1 } else { 0x94a3b8 }))
                                .child(format!("Inner {i}"))
                        })),
                )
                .children((0..30).map(|i| {
                    div()
                        .h(px(40.0))
                        .w_full()
                        .flex_shrink_0()
                        .bg(rgb(0xf8fafc))
                        .child(format!("Outer bottom {i}"))
                }))
        }
    }

    #[test]
    fn nested_scrollable_divs_parity() {
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let outer_fast = ScrollHandle::new();
        let inner_fast = ScrollHandle::new();
        let outer_base = ScrollHandle::new();
        let inner_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 500.0, 400.0, true, {
            let outer = outer_fast.clone();
            let inner = inner_fast.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                NestedScrollView { outer, inner }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 500.0, 400.0, false, {
            let outer = outer_base.clone();
            let inner = inner_base.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                NestedScrollView { outer, inner }
            }
        });
        let h_fast: AnyWindowHandle = win_fast.into();
        let h_base: AnyWindowHandle = win_base.into();

        for (oy, iy) in [(0.0, 0.0), (-1100.0, -360.0), (-1200.0, -5000.0)] {
            outer_fast.set_offset(point(px(0.0), px(oy)));
            inner_fast.set_offset(point(px(0.0), px(iy)));
            outer_base.set_offset(point(px(0.0), px(oy)));
            inner_base.set_offset(point(px(0.0), px(iy)));
            notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
            notify_view(&mut cx_base, win_base, false, |_, _, _| {});
            let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
            let (d2, _) = draw_scene(&mut cx_base, h_base, false);
            assert_eq!(d1, d2, "nested mismatch at outer={oy} inner={iy}");
            assert_eq!(inner_fast.max_offset(), inner_base.max_offset());
            assert_eq!(outer_fast.max_offset(), outer_base.max_offset());
        }
    }

    #[test]
    fn scroll_to_item_and_scroll_to_bottom_same_frame_parity() {
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 1000.0, 700.0, true, {
            let scroll = scroll_fast.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                ScrollAppView {
                    rows: 1000,
                    scroll,
                    with_bg: true,
                }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 1000.0, 700.0, false, {
            let scroll = scroll_base.clone();
            move |window, _| {
                window.set_scroll_layers(false);
                ScrollAppView {
                    rows: 1000,
                    scroll,
                    with_bg: true,
                }
            }
        });
        let h_fast: AnyWindowHandle = win_fast.into();
        let h_base: AnyWindowHandle = win_base.into();

        let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
        let (d2, _) = draw_scene(&mut cx_base, h_base, false);
        assert_eq!(d1, d2);

        scroll_fast.scroll_to_item(600);
        scroll_base.scroll_to_item(600);
        notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
        notify_view(&mut cx_base, win_base, false, |_, _, _| {});
        let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
        let (d2, _) = draw_scene(&mut cx_base, h_base, false);
        assert_eq!(d1, d2);
        assert_eq!(scroll_fast.offset(), scroll_base.offset());

        scroll_fast.scroll_to_top_of_item(800);
        scroll_base.scroll_to_top_of_item(800);
        notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
        notify_view(&mut cx_base, win_base, false, |_, _, _| {});
        let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
        let (d2, _) = draw_scene(&mut cx_base, h_base, false);
        assert_eq!(d1, d2);
        assert_eq!(scroll_fast.offset(), scroll_base.offset());

        scroll_fast.scroll_to_bottom();
        scroll_base.scroll_to_bottom();
        notify_view(&mut cx_fast, win_fast, true, |_, _, _| {});
        notify_view(&mut cx_base, win_base, false, |_, _, _| {});
        let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
        let (d2, _) = draw_scene(&mut cx_base, h_base, false);
        assert_eq!(d1, d2);
        assert_eq!(scroll_fast.offset(), scroll_base.offset());
    }

    #[test]
    fn scroll_wheel_event_and_scroll_layers_integration() {
        for with_bg in [false, true] {
            let mut cx_fast = new_test_context();
            let mut cx_base = new_test_context();
            let scroll_fast = ScrollHandle::new();
            let scroll_base = ScrollHandle::new();
            let win_fast = open_sized_window(&mut cx_fast, 1000.0, 700.0, true, {
                let scroll = scroll_fast.clone();
                move |window, _| {
                    window.set_scroll_layers(true);
                    ScrollAppView {
                        rows: 2000,
                        scroll,
                        with_bg,
                    }
                }
            });
            let win_base = open_sized_window(&mut cx_base, 1000.0, 700.0, false, {
                let scroll = scroll_base.clone();
                move |window, _| {
                    window.set_scroll_layers(false);
                    ScrollAppView {
                        rows: 2000,
                        scroll,
                        with_bg,
                    }
                }
            });
            let h_fast: AnyWindowHandle = win_fast.into();
            let h_base: AnyWindowHandle = win_base.into();

            let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
            let (d2, _) = draw_scene(&mut cx_base, h_base, false);
            assert_eq!(d1, d2);

            for step in 0..12 {
                let dy = if step < 8 { -180.0 } else { -600.0 };
                let event = PlatformInput::Scroll(ScrollEvent {
                    position: point(px(100.0), px(100.0)),
                    delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
                    modifiers: Default::default(),
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                });
                with_cull_enabled(true, || {
                    cx_fast
                        .update_window(h_fast, |_, window, cx| {
                            window.dispatch_event(event.clone(), cx);
                        })
                        .unwrap();
                });
                with_cull_enabled(false, || {
                    cx_base
                        .update_window(h_base, |_, window, cx| {
                            window.dispatch_event(event, cx);
                        })
                        .unwrap();
                });

                let (d1, _) = draw_scene(&mut cx_fast, h_fast, true);
                let (d2, _) = draw_scene(&mut cx_base, h_base, false);
                assert_eq!(d1, d2, "wheel step {step} with_bg={with_bg}");
                assert_eq!(scroll_fast.offset(), scroll_base.offset());
            }
        }
    }

    #[test]
    #[ignore]
    fn scroll_cull_perf_benchmark() {
        let measure_scroll = |label: &str,
                              cull: bool,
                              with_bg: bool,
                              layers: bool,
                              step_dy: f32,
                              frames: usize|
         -> Duration {
            let mut cx = new_test_context();
            let scroll = ScrollHandle::new();
            let win = open_sized_window(&mut cx, 1000.0, 700.0, cull, {
                let scroll = scroll.clone();
                move |window, _| {
                    window.set_scroll_layers(layers);
                    ScrollAppView {
                        rows: 7000,
                        scroll,
                        with_bg,
                    }
                }
            });
            let handle: AnyWindowHandle = win.into();
            with_cull_enabled(cull, || {
                for _ in 0..4 {
                    cx.update_window(handle, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        window.dispatch_event(
                            PlatformInput::Scroll(ScrollEvent {
                                position: point(px(100.0), px(100.0)),
                                delta: ScrollDelta::Pixels(point(px(0.0), px(step_dy))),
                                modifiers: Default::default(),
                                touch_phase: TouchPhase::Moved,
                                ..Default::default()
                            }),
                            cx,
                        );
                    })
                    .unwrap();
                }
                let before_stats = cx
                    .update_window(handle, |_, window, _| window.layout_stats())
                    .unwrap();
                let mut samples = Vec::with_capacity(frames);
                let start = Instant::now();
                for _ in 0..frames {
                    let frame_start = Instant::now();
                    cx.update_window(handle, |_, window, cx| {
                        window.dispatch_event(
                            PlatformInput::Scroll(ScrollEvent {
                                position: point(px(100.0), px(100.0)),
                                delta: ScrollDelta::Pixels(point(px(0.0), px(step_dy))),
                                modifiers: Default::default(),
                                touch_phase: TouchPhase::Moved,
                                ..Default::default()
                            }),
                            cx,
                        );
                        window.draw(cx).clear(cx);
                    })
                    .unwrap();
                    samples.push(frame_start.elapsed());
                }
                let elapsed = start.elapsed() / frames as u32;
                samples.sort_unstable();
                let p50 = samples[samples.len() / 2];
                let after_stats = cx
                    .update_window(handle, |_, window, _| window.layout_stats())
                    .unwrap();
                let nodes_per_frame = ((after_stats.nodes_created - before_stats.nodes_created)
                    + (after_stats.nodes_reused - before_stats.nodes_reused))
                    / frames as u64;
                eprintln!(
                    "  [{label}] avg={:.1}us p50={:.1}us | nodes/frame={} | views_built={} layer_comp={} repaint={}",
                    elapsed.as_secs_f64() * 1e6,
                    p50.as_secs_f64() * 1e6,
                    nodes_per_frame,
                    after_stats.views_built - before_stats.views_built,
                    after_stats.layer_frames_composited - before_stats.layer_frames_composited,
                    after_stats.layer_frames_repainted - before_stats.layer_frames_repainted,
                );
                elapsed
            })
        };

        let measure_dashboard = |label: &str, cull: bool, frames: usize| -> Duration {
            let mut cx = new_test_context();
            let scroll = ScrollHandle::new();
            let images = make_dashboard_images();
            let win = open_sized_window(&mut cx, 1000.0, 700.0, cull, move |window, _| {
                window.set_scroll_layers(false);
                DashboardTestView {
                    rows: 1000,
                    refresh_count: 0,
                    enabled: true,
                    scroll,
                    images,
                }
            });
            let handle: AnyWindowHandle = win.into();
            with_cull_enabled(cull, || {
                cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
                let before_stats = cx
                    .update_window(handle, |_, window, _| window.layout_stats())
                    .unwrap();
                let start = Instant::now();
                for _ in 0..frames {
                    win.update(&mut cx, |v, _, cx| {
                        v.refresh_count += 1;
                        v.enabled = !v.enabled;
                        cx.notify();
                    })
                    .unwrap();
                    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                }
                let elapsed = start.elapsed() / frames as u32;
                let after_stats = cx
                    .update_window(handle, |_, window, _| window.layout_stats())
                    .unwrap();
                let nodes_per_frame = ((after_stats.nodes_created - before_stats.nodes_created)
                    + (after_stats.nodes_reused - before_stats.nodes_reused))
                    / frames as u64;
                eprintln!(
                    "  [{label}] avg={:.1}us | nodes/frame={}",
                    elapsed.as_secs_f64() * 1e6,
                    nodes_per_frame,
                );
                elapsed
            })
        };

        let scroll_before = measure_scroll("scroll-7000-before", false, false, false, -36.0, 5);
        let scroll_after_full =
            measure_scroll("scroll-7000-after-full", true, false, false, -36.0, 30);
        let scroll_after_layer_direct =
            measure_scroll("scroll-7000-layer-direct", true, true, true, -4.0, 40);
        let scroll_after_layer =
            measure_scroll("scroll-7000-layer-mixed", true, true, true, -36.0, 100);
        let dash_before = measure_dashboard("dash-1000-before", false, 5);
        let dash_after = measure_dashboard("dash-1000-after", true, 30);

        eprintln!(
            "SCROLL 7000 before={:.1}us | after_full_rerender={:.1}us ({:.1}x) | layer_direct={:.1}us ({:.1}x) | layer_mixed={:.1}us ({:.1}x)",
            scroll_before.as_secs_f64() * 1e6,
            scroll_after_full.as_secs_f64() * 1e6,
            scroll_before.as_secs_f64() / scroll_after_full.as_secs_f64(),
            scroll_after_layer_direct.as_secs_f64() * 1e6,
            scroll_before.as_secs_f64() / scroll_after_layer_direct.as_secs_f64(),
            scroll_after_layer.as_secs_f64() * 1e6,
            scroll_before.as_secs_f64() / scroll_after_layer.as_secs_f64(),
        );
        eprintln!(
            "DASHBOARD 1000 refresh/toggle before={:.1}us | after={:.1}us ({:.1}x)",
            dash_before.as_secs_f64() * 1e6,
            dash_after.as_secs_f64() * 1e6,
            dash_before.as_secs_f64() / dash_after.as_secs_f64(),
        );

        let _ = (scroll_before, scroll_after_full, dash_before, dash_after);
    }

    #[test]
    fn mixed_rows_keep_overflow_visible_across_the_scroll_axis() {
        struct MixedRows;

        impl Render for MixedRows {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div()
                    .id("mixed-rows")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .ml(px(220.0))
                            .size(px(20.0))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .w(px(120.0))
                                    .h(px(20.0))
                                    .flex_shrink_0()
                                    .bg(rgb(0xff0000)),
                            ),
                    )
                    .child(div().id("interactive-row"))
                    .children((0..20).map(|_| div().h(px(20.0)).flex_shrink_0()))
            }
        }

        let paint = |enabled| {
            let mut cx = new_test_context();
            let win = open_sized_window(&mut cx, 200.0, 200.0, enabled, |window, _| {
                window.set_scroll_layers(false);
                MixedRows
            });
            draw_scene(&mut cx, win.into(), enabled).0
        };
        let baseline = paint(false);
        assert!(!baseline.is_empty());
        assert_eq!(paint(true), baseline);
    }

    #[test]
    fn stacked_children_overflowing_unclipped_row_still_paint() {
        struct StackedOverflowView {
            scroll: ScrollHandle,
        }
        impl Render for StackedOverflowView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div()
                    .id("stacked-overflow")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children((0..24).map(|i| {
                        let mut row = div().h(px(20.0)).w_full().flex_shrink_0().flex().flex_col();
                        if i == 0 {
                            row = row
                                .child(div().h(px(20.0)).w_full().flex_shrink_0().bg(rgb(0x111111)))
                                .child(
                                    div().h(px(20.0)).w_full().flex_shrink_0().bg(rgb(0xff0000)),
                                );
                        } else {
                            row = row.child(
                                div().h(px(10.0)).w_full().flex_shrink_0().bg(rgb(0x222222)),
                            );
                        }
                        row
                    }))
            }
        }
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 200.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                StackedOverflowView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 200.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                StackedOverflowView { scroll }
            }
        });
        scroll_fast.set_offset(point(px(0.0), px(-30.0)));
        scroll_base.set_offset(point(px(0.0), px(-30.0)));
        let (d1, _) = draw_scene(&mut cx_fast, win_fast.into(), true);
        let (d2, _) = draw_scene(&mut cx_base, win_base.into(), false);
        assert_eq!(d1, d2);
    }

    #[test]
    fn cached_row_metrics_recheck_descendant_containment() {
        struct CachedOverflowView {
            scroll: ScrollHandle,
        }
        impl Render for CachedOverflowView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div()
                    .id("cached-overflow")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children((0..24).map(|i| {
                        let child_h = if i == 1 { 100.0 } else { 10.0 };
                        div()
                            .h(px(20.0))
                            .w_full()
                            .flex_shrink_0()
                            .child(div().h(px(child_h)).w_full().bg(rgb(0x00ff00)))
                    }))
            }
        }
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 200.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                CachedOverflowView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 200.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                CachedOverflowView { scroll }
            }
        });
        scroll_fast.set_offset(point(px(0.0), px(-60.0)));
        scroll_base.set_offset(point(px(0.0), px(-60.0)));
        let (d1, _) = draw_scene(&mut cx_fast, win_fast.into(), true);
        let (d2, _) = draw_scene(&mut cx_base, win_base.into(), false);
        assert_eq!(d1, d2);
    }

    #[test]
    fn mixed_full_and_fixed_row_end_margin_horizontal_scroll_parity() {
        struct MixedEndMarginView {
            scroll: ScrollHandle,
        }
        impl Render for MixedEndMarginView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div()
                    .id("mixed-end-margin")
                    .w(px(200.0))
                    .h(px(200.0))
                    .flex()
                    .flex_col()
                    .items_start()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .children((0..20).map(|i| {
                        if i == 19 {
                            div()
                                .w(px(40.0))
                                .h(px(40.0))
                                .mr(px(200.0))
                                .flex_shrink_0()
                                .bg(rgb(0xffaa00))
                        } else {
                            div().w_full().h(px(40.0)).flex_shrink_0().bg(rgb(0xcccccc))
                        }
                    }))
            }
        }
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 200.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                MixedEndMarginView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 200.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                MixedEndMarginView { scroll }
            }
        });
        let (d1, _) = draw_scene(&mut cx_fast, win_fast.into(), true);
        let (d2, _) = draw_scene(&mut cx_base, win_base.into(), false);
        assert_eq!(d1, d2);
        assert_eq!(scroll_fast.max_offset(), scroll_base.max_offset());
    }

    #[test]
    fn mixed_full_and_zero_width_start_margin_horizontal_scroll_parity() {
        struct MixedZeroWidthStartMarginView {
            scroll: ScrollHandle,
        }
        impl Render for MixedZeroWidthStartMarginView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div()
                    .id("mixed-zero-start-margin")
                    .w(px(200.0))
                    .h(px(200.0))
                    .flex()
                    .flex_col()
                    .items_start()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .children((0..20).map(|i| {
                        if i == 19 {
                            div()
                                .w(px(0.0))
                                .h(px(40.0))
                                .ml(px(240.0))
                                .flex_shrink_0()
                                .bg(rgb(0xffaa00))
                        } else {
                            div().w_full().h(px(40.0)).flex_shrink_0().bg(rgb(0xcccccc))
                        }
                    }))
            }
        }
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 200.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                MixedZeroWidthStartMarginView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 200.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                MixedZeroWidthStartMarginView { scroll }
            }
        });
        let (d1, _) = draw_scene(&mut cx_fast, win_fast.into(), true);
        let (d2, _) = draw_scene(&mut cx_base, win_base.into(), false);
        assert_eq!(d1, d2);
        assert_eq!(scroll_fast.max_offset(), scroll_base.max_offset());
    }

    #[test]
    fn subpixel_stacked_children_snapping_overflow_still_paints() {
        struct SubpixelStackView {
            scroll: ScrollHandle,
        }
        impl Render for SubpixelStackView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div()
                    .id("subpixel-stack")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children((0..30).map(|i| {
                        let mut row = div().h(px(12.0)).w_full().flex_shrink_0().flex().flex_col();
                        if i == 0 {
                            for j in 0..20 {
                                row = row.child(
                                    div()
                                        .h(px(0.6))
                                        .w_full()
                                        .flex_shrink_0()
                                        .bg(rgb(if j == 19 { 0xff0000 } else { 0x333333 })),
                                );
                            }
                        } else {
                            row = row
                                .child(div().h(px(6.0)).w_full().flex_shrink_0().bg(rgb(0x222222)));
                        }
                        row
                    }))
            }
        }
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 200.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                SubpixelStackView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 200.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                SubpixelStackView { scroll }
            }
        });
        scroll_fast.set_offset(point(px(0.0), px(-18.0)));
        scroll_base.set_offset(point(px(0.0), px(-18.0)));
        let (d1, _) = draw_scene(&mut cx_fast, win_fast.into(), true);
        let (d2, _) = draw_scene(&mut cx_base, win_base.into(), false);
        assert_eq!(d1, d2);
    }

    #[test]
    fn percent_sized_stacked_children_overflow_still_paints() {
        struct PercentStackView {
            scroll: ScrollHandle,
        }
        impl Render for PercentStackView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div()
                    .id("percent-stack")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children((0..24).map(|i| {
                        let mut row = div()
                            .h(px(100.0))
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_col();
                        if i == 0 {
                            row = row
                                .child(
                                    div()
                                        .h(crate::relative(0.6))
                                        .w_full()
                                        .flex_shrink_0()
                                        .bg(rgb(0x111111)),
                                )
                                .child(
                                    div()
                                        .h(crate::relative(0.6))
                                        .w_full()
                                        .flex_shrink_0()
                                        .bg(rgb(0xff0000)),
                                );
                        } else {
                            row = row.child(
                                div().h(px(20.0)).w_full().flex_shrink_0().bg(rgb(0x222222)),
                            );
                        }
                        row
                    }))
            }
        }
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 200.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                PercentStackView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 200.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                PercentStackView { scroll }
            }
        });
        scroll_fast.set_offset(point(px(0.0), px(-110.0)));
        scroll_base.set_offset(point(px(0.0), px(-110.0)));
        let (d1, _) = draw_scene(&mut cx_fast, win_fast.into(), true);
        let (d2, _) = draw_scene(&mut cx_base, win_base.into(), false);
        assert_eq!(d1, d2);
    }

    #[test]
    fn soft_wrapped_text_overflowing_unclipped_row_still_paints() {
        struct WrappedTextOverflowView {
            scroll: ScrollHandle,
        }
        impl Render for WrappedTextOverflowView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl crate::IntoElement {
                div().w(px(1000.0)).h(px(200.0)).flex().child(
                    div()
                        .id("wrapped-text-overflow")
                        .w(px(80.0))
                        .h_full()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children((0..24).map(|i| {
                            let label = if i == 0 {
                                "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda"
                                    .to_string()
                            } else {
                                format!("R{i}")
                            };
                            div()
                                .h(px(40.0))
                                .w_full()
                                .flex_shrink_0()
                                .text_size(px(14.0))
                                .child(label)
                        })),
                )
            }
        }
        let mut cx_fast = new_test_context();
        let mut cx_base = new_test_context();
        let scroll_fast = ScrollHandle::new();
        let scroll_base = ScrollHandle::new();
        let win_fast = open_sized_window(&mut cx_fast, 1000.0, 200.0, true, {
            let scroll = scroll_fast.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                WrappedTextOverflowView { scroll }
            }
        });
        let win_base = open_sized_window(&mut cx_base, 1000.0, 200.0, false, {
            let scroll = scroll_base.clone();
            move |w, _| {
                w.set_scroll_layers(false);
                WrappedTextOverflowView { scroll }
            }
        });
        scroll_fast.set_offset(point(px(0.0), px(-50.0)));
        scroll_base.set_offset(point(px(0.0), px(-50.0)));
        let (d1, _) = draw_scene(&mut cx_fast, win_fast.into(), true);
        let (d2, _) = draw_scene(&mut cx_base, win_base.into(), false);
        assert_eq!(d1, d2);
    }
}
