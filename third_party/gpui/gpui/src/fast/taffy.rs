//! gpui-fast's `taffy.rs`, redirected from `gpui.rs` with
//! `#[path = "fast/taffy.rs"]`; upstream's `crates/gpui/src/taffy.rs` stays as
//! upstream has it, unused.
//!
//! Upstream keeps layout nodes between frames by element id path and keys
//! measured leaves by what they depend on (zed#67222, zed#67223). gpui-fast
//! has retained layout nodes of its own (`fast::layout`: layout keys, measure
//! logs replayed before layout, carried text measurements), which every
//! retained element, list row and scroll layer builds on, so this file keeps
//! the engine forwarding to it and serves upstream's new entry points
//! (`request_keyed_measure`, `clear_layout_cache`,
//! `clear_if_scale_factor_changed`) from it. When syncing, port upstream's
//! changes to `taffy.rs` outside its layout cache here by hand.

use crate::{
    AbsoluteLength, App, Bounds, DefiniteLength, Edges, GridTemplate, Length, Pixels, Point, Size,
    Style, Window, size,
    util::{
        ceil_to_device_pixel, round_half_toward_zero, round_stroke_to_device_pixel,
        round_to_device_pixel,
    },
};
use collections::FxHashMap;
use std::{fmt::Debug, ops::Range, rc::Rc};
use taffy::{
    geometry::{Point as TaffyPoint, Rect as TaffyRect, Size as TaffySize},
    prelude::{max_content, min_content},
    style::AvailableSpace as TaffyAvailableSpace,
    tree::NodeId,
};

#[cfg(feature = "stacker")]
pub(crate) type StackSafe<T> = stacksafe::StackSafe<T>;
#[cfg(not(feature = "stacker"))]
pub(crate) type StackSafe<T> = T;

pub(crate) type MeasureFn =
    dyn FnMut(Size<Option<Pixels>>, Size<AvailableSpace>, &mut Window, &mut App) -> Size<Pixels>;
pub(crate) type NodeContext = StackSafe<Box<MeasureFn>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SlotId(u32);

impl SlotId {
    #[inline]
    fn of(id: NodeId) -> Self {
        Self(u64::from(id) as u32)
    }

    #[inline]
    fn index(self) -> usize {
        self.0 as usize
    }

    #[inline]
    fn node_id(self, generation: u32) -> NodeId {
        NodeId::new((u64::from(generation) << 32) | u64::from(self.0))
    }
}

#[derive(Clone, Copy, Default)]
struct ChildSpan {
    start: u32,
    len: u32,
    capacity: u32,
}

impl ChildSpan {
    #[inline]
    fn range(self) -> Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

#[derive(Default)]
struct ChildArena {
    ids: Vec<NodeId>,
    free: [Vec<u32>; 32],
}

impl ChildArena {
    fn release(&mut self, span: ChildSpan) {
        if span.capacity != 0 {
            self.free[span.capacity.trailing_zeros() as usize].push(span.start);
        }
    }

    fn replace(&mut self, span: &mut ChildSpan, ids: &[NodeId]) {
        let len = u32::try_from(ids.len()).expect("too many layout children");
        if len == 0 {
            self.release(std::mem::take(span));
            return;
        }
        let capacity = len
            .checked_next_power_of_two()
            .expect("too many layout children");
        if span.capacity != capacity {
            self.release(*span);
            span.capacity = capacity;
            span.start = self.free[capacity.trailing_zeros() as usize]
                .pop()
                .unwrap_or_else(|| {
                    let start = self.ids.len() as u32;
                    let end = start
                        .checked_add(capacity)
                        .expect("layout child arena exhausted");
                    self.ids.resize(end as usize, NodeId::new(0));
                    start
                });
        }
        span.len = len;
        self.ids[span.range()].copy_from_slice(ids);
    }

    fn detach(&mut self, span: &mut ChildSpan, child: NodeId) {
        let children = &mut self.ids[span.range()];
        let index = children
            .iter()
            .position(|&id| id == child)
            .expect("attached layout child");
        children.copy_within(index + 1.., index);
        span.len -= 1;
        if span.len == 0 {
            self.release(std::mem::take(span));
        }
    }
}

struct LayoutNode {
    generation: u32,
    computed: bool,
    parent: Option<SlotId>,
    children: ChildSpan,
    style: CompactStyle,
    layout: taffy::Layout,
    root_cache: Option<(TaffySize<TaffyAvailableSpace>, f32)>,
    context: Option<NodeContext>,
}

#[derive(Default)]
pub(crate) struct LayoutArena {
    nodes: Vec<LayoutNode>,
    caches: Vec<taffy::Cache>,
    free: Vec<SlotId>,
    children: ChildArena,
    hoisted: FxHashMap<SlotId, smallvec::SmallVec<[NodeId; 2]>>,
    grid_info: FxHashMap<SlotId, taffy::DetailedLayoutInfo>,
}

impl LayoutArena {
    #[inline]
    fn slot(&self, id: NodeId) -> taffy::TaffyResult<SlotId> {
        let slot = SlotId::of(id);
        match self.nodes.get(slot.index()) {
            Some(node) if node.generation & 1 == 1 && slot.node_id(node.generation) == id => {
                Ok(slot)
            }
            _ => Err(taffy::TaffyError::InvalidInputNode(id)),
        }
    }

    #[inline]
    fn id(&self, slot: SlotId) -> NodeId {
        slot.node_id(self.nodes[slot.index()].generation)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn total_node_count(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    pub(crate) fn new_leaf(&mut self, style: CompactStyle, context: Option<NodeContext>) -> NodeId {
        if let Some(slot) = self.free.pop() {
            let node = &mut self.nodes[slot.index()];
            node.generation = node.generation.wrapping_add(1);
            node.computed = false;
            node.style = style;
            node.context = context;
            node.layout = taffy::Layout::new();
            node.root_cache = None;
            return slot.node_id(node.generation);
        }
        let slot = SlotId(u32::try_from(self.nodes.len()).expect("layout node arena exhausted"));
        self.nodes.push(LayoutNode {
            generation: 1,
            computed: false,
            parent: None,
            children: ChildSpan::default(),
            style,
            layout: taffy::Layout::new(),
            root_cache: None,
            context,
        });
        self.caches.push(taffy::Cache::new());
        slot.node_id(1)
    }

    #[inline]
    pub(crate) fn children(&self, id: NodeId) -> taffy::TaffyResult<&[NodeId]> {
        let slot = self.slot(id)?;
        Ok(&self.children.ids[self.nodes[slot.index()].children.range()])
    }

    #[inline]
    pub(crate) fn parent(&self, id: NodeId) -> Option<NodeId> {
        let slot = self.slot(id).ok()?;
        self.nodes[slot.index()].parent.map(|p| self.id(p))
    }

    pub(crate) fn layout(&self, id: NodeId) -> taffy::TaffyResult<&taffy::Layout> {
        Ok(&self.nodes[self.slot(id)?.index()].layout)
    }

    pub(crate) fn style(&self, id: NodeId) -> taffy::TaffyResult<&CompactStyle> {
        Ok(&self.nodes[self.slot(id)?.index()].style)
    }

    pub(crate) fn set_style(&mut self, id: NodeId, style: CompactStyle) -> taffy::TaffyResult<()> {
        let slot = self.slot(id)?;
        self.nodes[slot.index()].style = style;
        self.invalidate(slot);
        Ok(())
    }

    #[inline]
    pub(crate) fn has_context(&self, id: NodeId) -> bool {
        self.slot(id)
            .is_ok_and(|slot| self.nodes[slot.index()].context.is_some())
    }

    pub(crate) fn get_node_context_mut(&mut self, id: NodeId) -> Option<&mut NodeContext> {
        let slot = self.slot(id).ok()?;
        self.nodes[slot.index()].context.as_mut()
    }

    pub(crate) fn set_node_context(
        &mut self,
        id: NodeId,
        context: Option<NodeContext>,
    ) -> taffy::TaffyResult<()> {
        let slot = self.slot(id)?;
        self.nodes[slot.index()].context = context;
        self.invalidate(slot);
        Ok(())
    }

    pub(crate) fn dirty(&self, id: NodeId) -> taffy::TaffyResult<bool> {
        Ok(self.caches[self.slot(id)?.index()].is_empty())
    }

    pub(crate) fn mark_dirty(&mut self, id: NodeId) -> taffy::TaffyResult<()> {
        self.invalidate(self.slot(id)?);
        Ok(())
    }

    #[inline]
    fn invalidate(&mut self, mut slot: SlotId) {
        loop {
            let idx = slot.index();
            let cleared = matches!(self.caches[idx].clear(), taffy::ClearState::Cleared);
            let had_root = self.nodes[idx].root_cache.take().is_some();
            if !cleared && !had_root {
                break;
            }
            let Some(parent) = self.nodes[idx].parent else {
                break;
            };
            slot = parent;
        }
    }

    fn detach(&mut self, parent: SlotId, child: NodeId) {
        self.children
            .detach(&mut self.nodes[parent.index()].children, child);
        self.invalidate(parent);
    }

    fn orphan_children(&mut self, parent: SlotId) {
        let span = self.nodes[parent.index()].children;
        for &id in &self.children.ids[span.range()] {
            self.nodes[SlotId::of(id).index()].parent = None;
        }
    }

    pub(crate) fn set_children(
        &mut self,
        id: NodeId,
        children: &[NodeId],
        mut reparented: impl FnMut(NodeId, NodeId),
    ) {
        let parent = self.slot(id).expect(EXPECT_MESSAGE);
        self.orphan_children(parent);
        for &child in children {
            let slot = self.slot(child).expect(EXPECT_MESSAGE);
            if let Some(old) = self.nodes[slot.index()].parent {
                assert_ne!(old, parent, "duplicate layout child");
                reparented(self.id(old), child);
                self.detach(old, child);
            }
            self.nodes[slot.index()].parent = Some(parent);
            self.nodes[slot.index()].root_cache = None;
        }
        self.children
            .replace(&mut self.nodes[parent.index()].children, children);
        self.invalidate(parent);
    }

    pub(crate) fn remove(&mut self, id: NodeId) {
        let slot = self.slot(id).expect(EXPECT_MESSAGE);
        if let Some(parent) = self.nodes[slot.index()].parent.take() {
            self.detach(parent, id);
        }
        self.orphan_children(slot);
        let node = &mut self.nodes[slot.index()];
        self.children.release(std::mem::take(&mut node.children));
        node.context = None;
        node.style.rare = None;
        node.root_cache = None;
        node.generation = node.generation.wrapping_add(1);
        self.caches[slot.index()].clear();
        self.hoisted.remove(&slot);
        self.grid_info.remove(&slot);
        self.free.push(slot);
    }
}

type MeasureLeaf<'a> = dyn FnMut(
        NodeId,
        &mut NodeContext,
        TaffySize<Option<f32>>,
        TaffySize<TaffyAvailableSpace>,
    ) -> TaffySize<f32>
    + 'a;

struct CompactLayoutStore<'a> {
    arena: &'a mut LayoutArena,
    measure: &'a mut MeasureLeaf<'a>,
    rounded: Vec<taffy::Layout>,
}

impl<'a> CompactLayoutStore<'a> {
    fn new(arena: &'a mut LayoutArena, measure: &'a mut MeasureLeaf<'a>) -> Self {
        Self {
            arena,
            measure,
            rounded: Vec::new(),
        }
    }

    #[inline(always)]
    fn node(&self, id: NodeId) -> &LayoutNode {
        let slot = SlotId::of(id);
        let node = &self.arena.nodes[slot.index()];
        debug_assert_eq!(slot.node_id(node.generation), id);
        node
    }

    fn compute(
        &mut self,
        id: NodeId,
        inputs: taffy::LayoutInput,
        block: Option<&mut taffy::BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        use taffy::{Display, RunMode};
        if inputs.run_mode == RunMode::PerformHiddenLayout {
            return taffy::compute_hidden_layout(self, id);
        }
        taffy::compute_cached_layout(self, id, inputs, |tree, id, inputs| {
            let slot = SlotId::of(id).index();
            let display = tree.arena.nodes[slot].style.display;
            let child_len = tree.arena.nodes[slot].children.len;
            let mut output = match (display, child_len) {
                (Display::None, _) => taffy::compute_hidden_layout(tree, id),
                (_, 0) => {
                    let leaf = &mut tree.arena.nodes[slot];
                    if leaf.context.is_none()
                        && let Some(fast) = try_compute_simple_leaf(&leaf.style, inputs)
                    {
                        fast
                    } else {
                        taffy::compute_leaf_layout(
                            inputs,
                            &leaf.style,
                            |_, _| 0.,
                            |known, available| match &mut leaf.context {
                                Some(context) => (tree.measure)(id, context, known, available),
                                None => TaffySize::ZERO,
                            },
                        )
                    }
                }
                (Display::Block, 1) if block.is_none() => {
                    if let Some(fast) = tree.try_compute_simple_block_single(id, inputs) {
                        fast
                    } else {
                        taffy::compute_block_layout(tree, id, inputs, None)
                    }
                }
                (Display::Block, _) => taffy::compute_block_layout(tree, id, inputs, block),
                (Display::FlowRoot, _) => taffy::compute_block_layout(tree, id, inputs, None),
                (Display::Flex, 1..=32) => {
                    if let Some(fast) = tree.try_compute_simple_flex(id, inputs) {
                        fast
                    } else {
                        taffy::compute_flexbox_layout(tree, id, inputs)
                    }
                }
                (Display::Flex, _) => taffy::compute_flexbox_layout(tree, id, inputs),
                (Display::Grid, _) => taffy::compute_grid_layout(tree, id, inputs),
            };
            if inputs.run_mode == RunMode::PerformLayout
                && (!output.oof_candidates.is_empty() || !tree.arena.hoisted.is_empty())
            {
                taffy::compute_oof_layout(tree, id, &mut output);
            }
            output
        })
    }

    fn try_compute_simple_block_single(
        &mut self,
        id: NodeId,
        inputs: taffy::LayoutInput,
    ) -> Option<taffy::LayoutOutput> {
        use taffy::{Display, Overflow, Position, RequestedAxis, RunMode, SizingMode};
        if inputs.sizing_mode != SizingMode::InherentSize {
            return None;
        }
        let slot = SlotId::of(id).index();
        let style = &self.arena.nodes[slot].style;
        if style.position != Position::Relative
            || style.rare.is_some()
            || style.align_content != taffy::AlignContent::NORMAL
            || style.overflow.x != Overflow::Visible
            || style.overflow.y != Overflow::Visible
            || !style.min_size.width.is_auto()
            || !style.min_size.height.is_auto()
            || !style.max_size.width.is_auto()
            || !style.max_size.height.is_auto()
            || !is_zero_lpa_rect(style.margin)
        {
            return None;
        }
        let padding = resolve_lp_rect_lengths(style.padding)?;
        let border = resolve_lp_rect_lengths(style.border)?;
        let pb_w = padding.left + padding.right + border.left + border.right;
        let pb_h = padding.top + padding.bottom + border.top + border.bottom;
        let style_w = resolve_dim_opt(style.size.width, inputs.parent_size.width)?;
        let style_h = resolve_dim_opt(style.size.height, inputs.parent_size.height)?;
        let w = inputs.known_dimensions.width.or(style_w)?;
        let opt_h = inputs.known_dimensions.height.or(style_h);
        if w < pb_w || opt_h.is_some_and(|h| h < pb_h) {
            return None;
        }
        if inputs.run_mode == RunMode::ComputeSize {
            if let Some(h) = opt_h {
                return Some(taffy::LayoutOutput::from_outer_size(TaffySize {
                    width: w,
                    height: h,
                }));
            }
            if inputs.axis == RequestedAxis::Horizontal {
                return Some(taffy::LayoutOutput::from_outer_size(TaffySize {
                    width: w,
                    height: 0.0,
                }));
            }
        }
        let child_start = self.arena.nodes[slot].children.start as usize;
        let child_id = self.arena.children.ids[child_start];
        let child_slot = SlotId::of(child_id).index();
        let child = &self.arena.nodes[child_slot];
        if child.children.len != 0 {
            return None;
        }
        let cstyle = &child.style;
        if cstyle.display != Display::Block
            || cstyle.position != Position::Relative
            || cstyle.rare.is_some()
            || cstyle.overflow.x != Overflow::Visible
            || cstyle.overflow.y != Overflow::Visible
            || cstyle.align_self.is_some()
            || !cstyle.size.width.is_auto()
            || !cstyle.size.height.is_auto()
            || !cstyle.min_size.width.is_auto()
            || !cstyle.min_size.height.is_auto()
            || !cstyle.max_size.width.is_auto()
            || !cstyle.max_size.height.is_auto()
            || !is_zero_lpa_rect(cstyle.margin)
            || !is_auto_lpa_rect(cstyle.inset)
            || !is_zero_lp_rect(cstyle.padding)
            || !is_zero_lp_rect(cstyle.border)
        {
            return None;
        }
        let inner_w = (w - pb_w).max(0.0);
        let parent_h = opt_h.map(|h| h - pb_h);
        let child_inputs = taffy::LayoutInput {
            run_mode: inputs.run_mode,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: TaffySize {
                width: Some(inner_w),
                height: None,
            },
            known_dimensions_are_definite: TaffySize {
                width: true,
                height: true,
            },
            parent_size: TaffySize {
                width: Some(inner_w),
                height: parent_h,
            },
            available_space: TaffySize {
                width: TaffyAvailableSpace::Definite(inner_w),
                height: TaffyAvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: taffy::Line::TRUE,
        };
        let child_out = self.compute(child_id, child_inputs, None);
        let final_h = opt_h.unwrap_or_else(|| (child_out.size.height + pb_h).max(pb_h));
        let pb_left = padding.left + border.left;
        let pb_top = padding.top + border.top;
        let location = TaffyPoint {
            x: pb_left,
            y: pb_top,
        };
        let first_baseline = child_out.baselines.first.map(|b| location.y + b);
        let can_collapse = pb_top == 0.0
            && padding.bottom + border.bottom == 0.0
            && final_h == 0.0
            && child_out.margins_can_collapse_through;
        if inputs.run_mode == RunMode::ComputeSize {
            return Some(taffy::LayoutOutput {
                size: TaffySize {
                    width: w,
                    height: final_h,
                },
                scrollable_overflow_rect: TaffyRect::ZERO,
                baselines: taffy::Baselines::from_first(first_baseline),
                top_margin: taffy::CollapsibleMarginSet::ZERO,
                bottom_margin: taffy::CollapsibleMarginSet::ZERO,
                margins_can_collapse_through: can_collapse,
                oof_candidates: taffy::OofCandidates::NONE,
                oof_positioning_area: None,
            });
        }
        self.arena.nodes[child_slot].layout = taffy::Layout {
            order: 0,
            location,
            size: child_out.size,
            scrollable_overflow_rect: child_out.scrollable_overflow_rect,
            scrollbar_size: TaffySize::ZERO,
            border: TaffyRect::ZERO,
            padding: TaffyRect::ZERO,
            margin: TaffyRect::ZERO,
        };
        let contribution_loc = TaffyPoint {
            x: location.x - border.left,
            y: location.y - border.top,
        };
        let overflow_rect = TaffyRect::ZERO.union(fast_overflow_contribution(
            contribution_loc,
            child_out.size,
            child_out.scrollable_overflow_rect,
            TaffyPoint {
                x: Overflow::Visible,
                y: Overflow::Visible,
            },
            false,
        ));
        let area = TaffySize {
            width: w - (border.left + border.right),
            height: final_h - (border.top + border.bottom),
        };
        Some(taffy::LayoutOutput {
            size: TaffySize {
                width: w,
                height: final_h,
            },
            scrollable_overflow_rect: overflow_rect,
            baselines: taffy::Baselines::from_first(first_baseline),
            top_margin: taffy::CollapsibleMarginSet::ZERO,
            bottom_margin: taffy::CollapsibleMarginSet::ZERO,
            margins_can_collapse_through: can_collapse,
            oof_candidates: taffy::OofCandidates::NONE,
            oof_positioning_area: Some(taffy::OofPositioningArea {
                size: area,
                offset: TaffyPoint {
                    x: border.left,
                    y: border.top,
                },
            }),
        })
    }

    fn try_compute_simple_flex(
        &mut self,
        id: NodeId,
        inputs: taffy::LayoutInput,
    ) -> Option<taffy::LayoutOutput> {
        use taffy::{
            AlignContent, AlignItems, Display, FlexDirection, FlexWrap, Overflow, Position,
            RequestedAxis, RunMode, SizingMode,
        };
        if inputs.sizing_mode != SizingMode::InherentSize {
            return None;
        }
        let slot = SlotId::of(id).index();
        let style = &self.arena.nodes[slot].style;
        let is_row = match style.flex_direction {
            FlexDirection::Row => true,
            FlexDirection::Column => false,
            _ => return None,
        };
        if style.position != Position::Relative
            || style.rare.is_some()
            || style.flex_wrap != FlexWrap::NoWrap
            || style.align_content != AlignContent::NORMAL
            || style.overflow.x == Overflow::Scroll
            || style.overflow.y == Overflow::Scroll
            || !style.min_size.width.is_auto()
            || !style.min_size.height.is_auto()
            || !style.max_size.width.is_auto()
            || !style.max_size.height.is_auto()
        {
            return None;
        }
        let align_items = style.align_items;
        let is_stretch_cross =
            align_items == AlignItems::NORMAL || align_items == AlignItems::STRETCH;
        if !is_stretch_cross
            && align_items != AlignItems::START
            && align_items != AlignItems::FLEX_START
            && align_items != AlignItems::CENTER
            && align_items != AlignItems::END
            && align_items != AlignItems::FLEX_END
        {
            return None;
        }
        let justify_content = style.justify_content;
        if justify_content != AlignContent::NORMAL
            && justify_content != AlignContent::START
            && justify_content != AlignContent::FLEX_START
            && justify_content != AlignContent::CENTER
            && justify_content != AlignContent::END
            && justify_content != AlignContent::FLEX_END
            && justify_content != AlignContent::SPACE_BETWEEN
        {
            return None;
        }
        let padding = resolve_lp_rect_lengths(style.padding)?;
        let border = resolve_lp_rect_lengths(style.border)?;
        let gap_w = resolve_lp_length(style.gap.width)?;
        let gap_h = resolve_lp_length(style.gap.height)?;
        let is_scroll_container =
            style.overflow.x.is_scroll_container() || style.overflow.y.is_scroll_container();
        let pb_w = padding.left + padding.right + border.left + border.right;
        let pb_h = padding.top + padding.bottom + border.top + border.bottom;
        let style_w = resolve_dim_opt(style.size.width, inputs.parent_size.width)?;
        let style_h = resolve_dim_opt(style.size.height, inputs.parent_size.height)?;
        let container_w = inputs.known_dimensions.width.or(style_w)?;
        let container_h = inputs.known_dimensions.height.or(style_h)?;
        if container_w < pb_w || container_h < pb_h {
            return None;
        }
        if inputs.run_mode == RunMode::ComputeSize {
            return Some(taffy::LayoutOutput::from_outer_size(TaffySize {
                width: container_w,
                height: container_h,
            }));
        }
        let w_definite =
            inputs.known_dimensions.width.is_none() || inputs.known_dimensions_are_definite.width;
        let h_definite =
            inputs.known_dimensions.height.is_none() || inputs.known_dimensions_are_definite.height;
        if !w_definite || !h_definite {
            return None;
        }

        let inner_w = (container_w - pb_w).max(0.0);
        let inner_h = (container_h - pb_h).max(0.0);
        let inner_main = if is_row { inner_w } else { inner_h };
        let inner_cross = if is_row { inner_h } else { inner_w };
        let gap_main = if is_row { gap_w } else { gap_h };
        let span = self.arena.nodes[slot].children;
        let count = span.len as usize;
        debug_assert!((1..=32).contains(&count));

        #[derive(Clone, Copy)]
        struct FastFlexSlot {
            node: NodeId,
            overflow: TaffyPoint<Overflow>,
            padding: TaffyRect<f32>,
            border: TaffyRect<f32>,
            main_size: f32,
            cross_size: f32,
            explicit_main: Option<f32>,
            explicit_cross: Option<f32>,
            pb_cross: f32,
        }

        let zero_slot = FastFlexSlot {
            node: NodeId::new(0),
            overflow: TaffyPoint {
                x: Overflow::Visible,
                y: Overflow::Visible,
            },
            padding: TaffyRect::ZERO,
            border: TaffyRect::ZERO,
            main_size: 0.0,
            cross_size: 0.0,
            explicit_main: None,
            explicit_cross: None,
            pb_cross: 0.0,
        };
        let mut slots = [zero_slot; 32];

        for i in 0..count {
            let child_id = self.arena.children.ids[span.start as usize + i];
            let cstyle = &self.arena.nodes[SlotId::of(child_id).index()].style;
            if cstyle.display == Display::None
                || cstyle.position != Position::Relative
                || cstyle.rare.is_some()
                || cstyle.flex_grow != 0.0
                || !cstyle.flex_basis.is_auto()
                || cstyle.align_self.is_some()
                || cstyle.overflow.x == Overflow::Scroll
                || cstyle.overflow.y == Overflow::Scroll
                || !cstyle.min_size.width.is_auto()
                || !cstyle.min_size.height.is_auto()
                || !cstyle.max_size.width.is_auto()
                || !cstyle.max_size.height.is_auto()
                || !is_zero_lpa_rect(cstyle.margin)
                || !is_auto_lpa_rect(cstyle.inset)
            {
                return None;
            }
            let cpad = resolve_lp_rect_lengths(cstyle.padding)?;
            let cborder = resolve_lp_rect_lengths(cstyle.border)?;
            let cw = resolve_dim_opt(cstyle.size.width, Some(inner_w))?;
            let ch = resolve_dim_opt(cstyle.size.height, Some(inner_h))?;
            let cpb_w = cpad.left + cpad.right + cborder.left + cborder.right;
            let cpb_h = cpad.top + cpad.bottom + cborder.top + cborder.bottom;
            let (explicit_main, explicit_cross, pb_main, pb_cross) = if is_row {
                (cw, ch, cpb_w, cpb_h)
            } else {
                (ch, cw, cpb_h, cpb_w)
            };
            slots[i] = FastFlexSlot {
                node: child_id,
                overflow: cstyle.overflow,
                padding: cpad,
                border: cborder,
                main_size: explicit_main.map_or(0.0, |v| v.max(pb_main)),
                cross_size: explicit_cross.map_or(0.0, |v| v.max(pb_cross)),
                explicit_main,
                explicit_cross,
                pb_cross,
            };
        }

        let mut total_main = gap_main * (count - 1) as f32;
        for item in &mut slots[..count] {
            if item.explicit_main.is_none() {
                return None;
            }
            total_main += item.main_size;
        }

        if total_main > inner_main {
            return None;
        }

        let parent_inner = TaffySize {
            width: Some(inner_w),
            height: Some(inner_h),
        };
        for item in &mut slots[..count] {
            if item.explicit_cross.is_none() {
                if is_stretch_cross {
                    item.cross_size = inner_cross.max(item.pb_cross);
                } else {
                    let cross_def = !is_row;
                    let child_inputs = taffy::LayoutInput {
                        run_mode: RunMode::ComputeSize,
                        sizing_mode: SizingMode::ContentSize,
                        axis: if is_row {
                            RequestedAxis::Vertical
                        } else {
                            RequestedAxis::Horizontal
                        },
                        known_dimensions: if is_row {
                            TaffySize {
                                width: Some(item.main_size),
                                height: None,
                            }
                        } else {
                            TaffySize {
                                width: None,
                                height: Some(item.main_size),
                            }
                        },
                        known_dimensions_are_definite: if is_row {
                            TaffySize {
                                width: true,
                                height: cross_def,
                            }
                        } else {
                            TaffySize {
                                width: cross_def,
                                height: true,
                            }
                        },
                        parent_size: parent_inner,
                        available_space: TaffySize {
                            width: TaffyAvailableSpace::Definite(inner_w),
                            height: TaffyAvailableSpace::Definite(inner_h),
                        },
                        vertical_margins_are_collapsible: taffy::Line::FALSE,
                    };
                    let measured = self.compute(item.node, child_inputs, None).size;
                    let c = if is_row {
                        measured.height
                    } else {
                        measured.width
                    };
                    item.cross_size = c.max(item.pb_cross);
                }
            }
        }

        let free_main = inner_main - total_main;
        let pb_left = padding.left + border.left;
        let pb_top = padding.top + border.top;
        let main_start = if is_row { pb_left } else { pb_top };
        let cross_start = if is_row { pb_top } else { pb_left };
        let (mut cursor_main, step_gap) = match justify_content {
            AlignContent::CENTER => (main_start + free_main / 2.0, gap_main),
            AlignContent::END | AlignContent::FLEX_END => (main_start + free_main, gap_main),
            AlignContent::SPACE_BETWEEN if count > 1 && free_main > 0.0 => {
                (main_start, gap_main + free_main / (count - 1) as f32)
            }
            _ => (main_start, gap_main),
        };

        let container_size = TaffySize {
            width: container_w,
            height: container_h,
        };
        let avail_for_final = TaffySize {
            width: TaffyAvailableSpace::Definite(container_w),
            height: TaffyAvailableSpace::Definite(container_h),
        };
        let mut overflow_rect = TaffyRect::ZERO;
        let mut candidates = taffy::OofCandidates::NONE;
        let mut first_baseline = None;

        for (order, item) in slots[..count].iter().enumerate() {
            let cross_def = item.explicit_cross.is_some() || is_stretch_cross || !is_row;
            let (target_size, def_flags) = if is_row {
                (
                    TaffySize {
                        width: item.main_size,
                        height: item.cross_size,
                    },
                    TaffySize {
                        width: true,
                        height: cross_def,
                    },
                )
            } else {
                (
                    TaffySize {
                        width: item.cross_size,
                        height: item.main_size,
                    },
                    TaffySize {
                        width: cross_def,
                        height: true,
                    },
                )
            };
            let mut out = self.compute(
                item.node,
                taffy::LayoutInput {
                    run_mode: RunMode::PerformLayout,
                    sizing_mode: SizingMode::ContentSize,
                    axis: RequestedAxis::Both,
                    known_dimensions: TaffySize {
                        width: Some(target_size.width),
                        height: Some(target_size.height),
                    },
                    known_dimensions_are_definite: def_flags,
                    parent_size: parent_inner,
                    available_space: avail_for_final,
                    vertical_margins_are_collapsible: taffy::Line::FALSE,
                },
                None,
            );
            let free_cross = inner_cross - item.cross_size;
            let offset_cross = match align_items {
                AlignItems::CENTER => cross_start + free_cross / 2.0,
                AlignItems::END | AlignItems::FLEX_END => cross_start + free_cross,
                _ => cross_start,
            };
            let location = if is_row {
                TaffyPoint {
                    x: cursor_main,
                    y: offset_cross,
                }
            } else {
                TaffyPoint {
                    x: offset_cross,
                    y: cursor_main,
                }
            };
            if order == 0 {
                let inner_baseline = if is_row && item.overflow.y.is_scroll_container() {
                    out.baselines
                        .first
                        .unwrap_or(out.size.height)
                        .min(out.size.height)
                        .max(0.0)
                } else {
                    out.baselines.first.unwrap_or(out.size.height)
                };
                first_baseline = Some(location.y + inner_baseline);
            }
            self.arena.nodes[SlotId::of(item.node).index()].layout = taffy::Layout {
                order: order as u32,
                size: out.size,
                scrollable_overflow_rect: out.scrollable_overflow_rect,
                scrollbar_size: TaffySize::ZERO,
                location,
                padding: item.padding,
                border: item.border,
                margin: TaffyRect::ZERO,
            };
            if !out.oof_candidates.is_empty() {
                let mut child_oofs = out.oof_candidates.take();
                child_oofs.translate(location);
                candidates.append(&mut child_oofs);
            }
            let contribution_loc = TaffyPoint {
                x: location.x - border.left,
                y: location.y - border.top,
            };
            overflow_rect = overflow_rect.union(fast_overflow_contribution(
                contribution_loc,
                out.size,
                out.scrollable_overflow_rect,
                item.overflow,
                is_scroll_container,
            ));
            let advance = if is_row {
                out.size.width
            } else {
                out.size.height
            };
            cursor_main += advance + step_gap;
        }

        if is_scroll_container {
            overflow_rect.right += padding.right;
            overflow_rect.bottom += padding.bottom;
        }
        let area = TaffySize {
            width: container_w - (border.left + border.right),
            height: container_h - (border.top + border.bottom),
        };
        let mut output = taffy::LayoutOutput::from_sizes_and_baselines(
            container_size,
            overflow_rect,
            taffy::Baselines::from_first(first_baseline),
        );
        output.oof_candidates = candidates;
        output.oof_positioning_area = Some(taffy::OofPositioningArea {
            size: area,
            offset: TaffyPoint {
                x: border.left,
                y: border.top,
            },
        });
        Some(output)
    }
}

#[inline(always)]
fn resolve_lp_length(lp: taffy::LengthPercentage) -> Option<f32> {
    match lp.expand() {
        taffy::style::ExpandedLengthPercentage::Length(v) => Some(v),
        _ => None,
    }
}

#[inline(always)]
fn resolve_lp_rect_lengths(r: TaffyRect<taffy::LengthPercentage>) -> Option<TaffyRect<f32>> {
    Some(TaffyRect {
        top: resolve_lp_length(r.top)?,
        right: resolve_lp_length(r.right)?,
        bottom: resolve_lp_length(r.bottom)?,
        left: resolve_lp_length(r.left)?,
    })
}

#[inline(always)]
fn is_zero_lp_rect(r: TaffyRect<taffy::LengthPercentage>) -> bool {
    matches!(r.top.expand(), taffy::style::ExpandedLengthPercentage::Length(v) if v == 0.0)
        && matches!(r.right.expand(), taffy::style::ExpandedLengthPercentage::Length(v) if v == 0.0)
        && matches!(r.bottom.expand(), taffy::style::ExpandedLengthPercentage::Length(v) if v == 0.0)
        && matches!(r.left.expand(), taffy::style::ExpandedLengthPercentage::Length(v) if v == 0.0)
}

#[inline(always)]
fn is_zero_lpa_rect(r: TaffyRect<taffy::LengthPercentageAuto>) -> bool {
    matches!(r.top.expand(), taffy::style::ExpandedLengthPercentageAuto::Length(v) if v == 0.0)
        && matches!(r.right.expand(), taffy::style::ExpandedLengthPercentageAuto::Length(v) if v == 0.0)
        && matches!(r.bottom.expand(), taffy::style::ExpandedLengthPercentageAuto::Length(v) if v == 0.0)
        && matches!(r.left.expand(), taffy::style::ExpandedLengthPercentageAuto::Length(v) if v == 0.0)
}

#[inline(always)]
fn is_auto_lpa_rect(r: TaffyRect<taffy::LengthPercentageAuto>) -> bool {
    r.top.is_auto() && r.right.is_auto() && r.bottom.is_auto() && r.left.is_auto()
}

#[inline(always)]
fn resolve_dim_opt(dim: taffy::Dimension, parent: Option<f32>) -> Option<Option<f32>> {
    match dim.expand() {
        taffy::style::ExpandedDimension::Auto => Some(None),
        taffy::style::ExpandedDimension::Length(v) => Some(Some(v)),
        taffy::style::ExpandedDimension::Percent(p) => Some(parent.map(|pv| pv * p)),
        _ => None,
    }
}

#[inline(always)]
fn fast_overflow_contribution(
    location: TaffyPoint<f32>,
    size: TaffySize<f32>,
    scrollable_overflow_rect: TaffyRect<f32>,
    overflow: TaffyPoint<taffy::Overflow>,
    parent_is_scroll_container: bool,
) -> TaffyRect<f32> {
    let is_scroll = overflow.x.is_scroll_container() || overflow.y.is_scroll_container();
    let prop_x = !is_scroll && overflow.x == taffy::Overflow::Visible;
    let prop_y = !is_scroll && overflow.y == taffy::Overflow::Visible;
    let end_w = if prop_x {
        size.width.max(scrollable_overflow_rect.right)
    } else {
        size.width
    };
    let end_h = if prop_y {
        size.height.max(scrollable_overflow_rect.bottom)
    } else {
        size.height
    };
    if end_w <= 0.0 || end_h <= 0.0 {
        return TaffyRect::ZERO;
    }
    let start_x = if prop_x {
        0.0f32.min(scrollable_overflow_rect.left)
    } else {
        0.0
    };
    let start_y = if prop_y {
        0.0f32.min(scrollable_overflow_rect.top)
    } else {
        0.0
    };
    let contribution = TaffyRect {
        left: location.x + start_x,
        right: location.x + end_w,
        top: location.y + start_y,
        bottom: location.y + end_h,
    };
    if parent_is_scroll_container && (contribution.right <= 0.0 || contribution.bottom <= 0.0) {
        TaffyRect::ZERO
    } else {
        contribution
    }
}

#[inline]
fn try_compute_simple_leaf(
    style: &CompactStyle,
    inputs: taffy::LayoutInput,
) -> Option<taffy::LayoutOutput> {
    use taffy::{Display, Overflow, SizingMode};
    if style.rare.is_some()
        || !style.min_size.width.is_auto()
        || !style.min_size.height.is_auto()
        || !style.max_size.width.is_auto()
        || !style.max_size.height.is_auto()
        || style.overflow.x == Overflow::Scroll
        || style.overflow.y == Overflow::Scroll
        || !is_zero_lp_rect(style.padding)
        || !is_zero_lp_rect(style.border)
    {
        return None;
    }
    let (width, height) = match inputs.sizing_mode {
        SizingMode::ContentSize => (
            inputs.known_dimensions.width.unwrap_or(0.0).max(0.0),
            inputs.known_dimensions.height.unwrap_or(0.0).max(0.0),
        ),
        SizingMode::InherentSize => {
            let sw = resolve_dim_opt(style.size.width, inputs.parent_size.width)?;
            let sh = resolve_dim_opt(style.size.height, inputs.parent_size.height)?;
            (
                inputs.known_dimensions.width.or(sw).unwrap_or(0.0).max(0.0),
                inputs
                    .known_dimensions
                    .height
                    .or(sh)
                    .unwrap_or(0.0)
                    .max(0.0),
            )
        }
    };
    let prevents_collapse = style.display != Display::Block
        || style.overflow.x.is_scroll_container()
        || style.overflow.y.is_scroll_container()
        || style.position.is_out_of_flow()
        || height > 0.0;
    Some(taffy::LayoutOutput {
        size: TaffySize { width, height },
        scrollable_overflow_rect: TaffyRect::ZERO,
        baselines: taffy::Baselines::NONE,
        top_margin: taffy::CollapsibleMarginSet::ZERO,
        bottom_margin: taffy::CollapsibleMarginSet::ZERO,
        margins_can_collapse_through: !prevents_collapse && height == 0.0,
        oof_candidates: taffy::OofCandidates::NONE,
        oof_positioning_area: None,
    })
}

impl taffy::TraversePartialTree for CompactLayoutStore<'_> {
    type ChildIter<'a>
        = std::iter::Copied<std::slice::Iter<'a, NodeId>>
    where
        Self: 'a;

    #[inline(always)]
    fn child_ids(&self, id: NodeId) -> Self::ChildIter<'_> {
        self.arena.children.ids[self.node(id).children.range()]
            .iter()
            .copied()
    }

    #[inline(always)]
    fn child_count(&self, id: NodeId) -> usize {
        self.node(id).children.len as usize
    }

    #[inline(always)]
    fn get_child_id(&self, id: NodeId, index: usize) -> NodeId {
        self.arena.children.ids[self.node(id).children.range()][index]
    }
}

impl taffy::TraverseTree for CompactLayoutStore<'_> {}

impl taffy::CacheTree for CompactLayoutStore<'_> {
    #[inline]
    fn cache_get(&mut self, id: NodeId, input: &taffy::LayoutInput) -> Option<taffy::LayoutOutput> {
        self.arena.caches[SlotId::of(id).index()].get(input)
    }

    #[inline]
    fn cache_store(&mut self, id: NodeId, input: &taffy::LayoutInput, output: taffy::LayoutOutput) {
        self.arena.caches[SlotId::of(id).index()].store(input, output);
    }

    fn cache_clear(&mut self, id: NodeId) {
        let idx = SlotId::of(id).index();
        self.arena.caches[idx].clear();
        self.arena.nodes[idx].root_cache = None;
    }
}

impl taffy::LayoutPartialTree for CompactLayoutStore<'_> {
    type CoreContainerStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;
    type CustomIdent = String;

    #[inline(always)]
    fn get_core_container_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }

    #[inline(always)]
    fn set_unrounded_layout(&mut self, id: NodeId, layout: &taffy::Layout) {
        self.arena.nodes[SlotId::of(id).index()].layout = *layout;
    }

    #[inline]
    fn compute_child_layout(
        &mut self,
        id: NodeId,
        inputs: taffy::LayoutInput,
    ) -> taffy::LayoutOutput {
        self.compute(id, inputs, None)
    }
}

impl taffy::LayoutContainingBlock for CompactLayoutStore<'_> {
    type OofItemStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;

    fn get_oof_item_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }

    fn clear_hoisted_children(&mut self, id: NodeId) {
        if !self.arena.hoisted.is_empty() {
            self.arena.hoisted.remove(&SlotId::of(id));
        }
    }

    fn add_hoisted_children(&mut self, id: NodeId, children: &[NodeId]) {
        if !children.is_empty() {
            self.arena
                .hoisted
                .entry(SlotId::of(id))
                .or_default()
                .extend_from_slice(children);
        }
    }

    fn get_detailed_layout_info(&self, id: NodeId) -> &taffy::DetailedLayoutInfo {
        self.arena
            .grid_info
            .get(&SlotId::of(id))
            .unwrap_or(&taffy::DetailedLayoutInfo::None)
    }
}

impl taffy::LayoutFlexboxContainer for CompactLayoutStore<'_> {
    type FlexboxContainerStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;
    type FlexboxItemStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;

    #[inline(always)]
    fn get_flexbox_container_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }

    #[inline(always)]
    fn get_flexbox_child_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }
}

impl taffy::LayoutBlockContainer for CompactLayoutStore<'_> {
    type BlockContainerStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;
    type BlockItemStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;

    fn get_block_container_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }

    fn get_block_child_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }

    fn compute_block_child_layout(
        &mut self,
        id: NodeId,
        inputs: taffy::LayoutInput,
        block: Option<&mut taffy::BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        self.compute(id, inputs, block)
    }
}

impl taffy::LayoutGridContainer for CompactLayoutStore<'_> {
    type GridContainerStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;
    type GridItemStyle<'a>
        = &'a CompactStyle
    where
        Self: 'a;

    fn get_grid_container_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }

    fn get_grid_child_style(&self, id: NodeId) -> &CompactStyle {
        &self.node(id).style
    }

    fn set_detailed_grid_info(&mut self, id: NodeId, info: taffy::DetailedGridInfo) {
        self.arena.grid_info.insert(
            SlotId::of(id),
            taffy::DetailedLayoutInfo::Grid(Box::new(info)),
        );
    }
}

impl taffy::RoundTree for CompactLayoutStore<'_> {
    fn get_unrounded_layout(&self, id: NodeId) -> taffy::Layout {
        self.node(id).layout
    }

    fn set_final_layout(&mut self, id: NodeId, layout: &taffy::Layout) {
        if self.rounded.is_empty() {
            self.rounded
                .resize(self.arena.nodes.len(), taffy::Layout::new());
        }
        self.rounded[SlotId::of(id).index()] = *layout;
    }

    fn is_out_of_flow(&self, id: NodeId) -> bool {
        let style = &self.node(id).style;
        style.position.is_out_of_flow() && style.display != taffy::Display::None
    }

    fn hoisted_child_count(&self, id: NodeId) -> usize {
        self.arena
            .hoisted
            .get(&SlotId::of(id))
            .map_or(0, |children| children.len())
    }

    fn get_hoisted_child_id(&self, id: NodeId, index: usize) -> NodeId {
        self.arena.hoisted[&SlotId::of(id)][index]
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CachedLayoutBounds {
    pub(crate) outer_origin: Point<f32>,
    pub(crate) bounds: Bounds<Pixels>,
}

pub struct TaffyLayoutEngine {
    pub(crate) taffy: LayoutArena,
    pub(crate) retention: crate::fast::layout::LayoutRetention,
    pub(crate) cached_bounds: crate::fast::layout_bounds::LayoutIdMap<CachedLayoutBounds>,
    cached_bounds_scale: f32,
    computed_layouts: Vec<SlotId>,
    pub(crate) layout_bounds_scratch_space: Vec<LayoutId>,
    pub(crate) requested_this_frame: usize,
    requested_last_frame: usize,
}

const EXPECT_MESSAGE: &str = "we should avoid taffy layout errors by construction if possible";

impl TaffyLayoutEngine {
    pub fn new() -> Self {
        TaffyLayoutEngine {
            taffy: LayoutArena::default(),
            retention: crate::fast::layout::LayoutRetention::default(),
            cached_bounds: crate::fast::layout_bounds::LayoutIdMap::default(),
            cached_bounds_scale: 0.0,
            computed_layouts: Vec::new(),
            layout_bounds_scratch_space: Vec::new(),
            requested_this_frame: 0,
            requested_last_frame: 0,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn nodes_requested_last_frame(&self) -> usize {
        self.requested_last_frame
    }

    pub fn clear(&mut self) {
        self.requested_last_frame = std::mem::take(&mut self.requested_this_frame);
        for slot in self.computed_layouts.drain(..) {
            self.taffy.nodes[slot.index()].computed = false;
        }
        crate::fast::layout::release_unclaimed_nodes(self);
    }

    pub fn request_layout(
        &mut self,
        fast_key: Option<u64>,
        style: &Style,
        rem_size: Pixels,
        scale_factor: f32,
        children: &[LayoutId],
    ) -> LayoutId {
        crate::fast::layout::request_retained_layout(
            self,
            fast_key,
            style,
            rem_size,
            scale_factor,
            children,
        )
    }

    /// Upstream's keyed measure (zed#67223), served by gpui-fast's retained
    /// measured leaves: the node is the one retained under `fast_key`, and a
    /// reused node's new closure is replayed against the constraints Taffy
    /// measured it under, dirtying it only when a size changes (see
    /// [`crate::fast::layout::request_retained_measured_layout`]). That
    /// already keeps an unchanged measurement without comparing keys, so
    /// `reuse` is not consulted, and every measurement is treated as final.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn request_keyed_measure<K, F>(
        &mut self,
        fast_key: Option<u64>,
        style: &Style,
        rem_size: Pixels,
        scale_factor: f32,
        key: K,
        reuse: fn(&mut K, &mut K) -> bool,
        measure: F,
    ) -> LayoutId
    where
        K: 'static,
        F: FnMut(
                &K,
                Size<Option<Pixels>>,
                Size<AvailableSpace>,
                bool,
                &mut Window,
                &mut App,
            ) -> Size<Pixels>
            + 'static,
    {
        crate::fast::layout::request_retained_keyed_measure(
            self,
            fast_key,
            style,
            rem_size,
            scale_factor,
            key,
            reuse,
            measure,
        )
    }

    /// Upstream drops its kept layout nodes when the scale factor changes
    /// (zed#67222). gpui-fast's retained nodes are keyed by a fingerprint of
    /// their style that includes the rem size and the scale factor, so a node
    /// requested at a new scale factor is restyled and laid out again; there
    /// is nothing to drop.
    pub(crate) fn clear_layout_cache(&mut self) {
        self.cached_bounds.clear();
    }

    /// See [`Self::clear_layout_cache`].
    pub(crate) fn clear_if_scale_factor_changed(&mut self, scale_factor: f32) {
        if self.cached_bounds_scale != scale_factor {
            self.cached_bounds.clear();
            self.cached_bounds_scale = scale_factor;
        }
    }

    fn invalidate_subtree_bounds(&mut self, id: LayoutId) {
        let stack = &mut self.layout_bounds_scratch_space;
        stack.push(id);
        while let Some(node_id) = stack.pop() {
            self.cached_bounds.remove(&node_id);
            stack.extend(
                self.taffy
                    .children(node_id.into())
                    .expect(EXPECT_MESSAGE)
                    .iter()
                    .copied()
                    .map(LayoutId::from),
            );
        }
    }

    /// Treats any `auto` dimension of the given node's style as filling `size`.
    ///
    /// This is applied to window roots before layout so they behave like the
    /// root element on the web, which stretches to fill the initial containing
    /// block (the viewport) unless given an explicit size. Explicitly styled
    /// dimensions are preserved.
    pub fn stretch_auto_size_to_fill(
        &mut self,
        id: LayoutId,
        size: Size<Pixels>,
        scale_factor: f32,
    ) {
        crate::fast::layout::stretch_retained_auto_size_to_fill(self, id, size, scale_factor);
    }

    // Used to understand performance
    #[allow(dead_code)]
    fn count_all_children(&self, parent: LayoutId) -> anyhow::Result<u32> {
        let mut count = 0;

        for &child in self.taffy.children(parent.0)? {
            // Count this child.
            count += 1;

            // Count all of this child's children.
            count += self.count_all_children(LayoutId(child))?
        }

        Ok(count)
    }

    // Used to understand performance
    #[allow(dead_code)]
    fn max_depth(&self, depth: u32, parent: LayoutId) -> anyhow::Result<u32> {
        println!(
            "{parent:?} at depth {depth} has {} children",
            self.taffy.children(parent.0)?.len()
        );

        let mut max_child_depth = 0;

        for &child in self.taffy.children(parent.0)? {
            max_child_depth = std::cmp::max(max_child_depth, self.max_depth(0, LayoutId(child))?);
        }

        Ok(depth + 1 + max_child_depth)
    }

    // Used to understand performance
    #[allow(dead_code)]
    fn get_edges(&self, parent: LayoutId) -> anyhow::Result<Vec<(LayoutId, LayoutId)>> {
        let mut edges = Vec::new();

        for &child in self.taffy.children(parent.0)? {
            edges.push((parent, LayoutId(child)));

            edges.extend(self.get_edges(LayoutId(child))?);
        }

        Ok(edges)
    }

    #[cfg_attr(feature = "stacker", stacksafe::stacksafe)]
    pub fn compute_layout(
        &mut self,
        id: LayoutId,
        available_space: Size<AvailableSpace>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Leaving this here until we have a better instrumentation approach.
        // println!("Laying out {} children", self.count_all_children(id)?);
        // println!("Max layout depth: {}", self.max_depth(0, id)?);

        // Output the edges (branches) of the tree in Mermaid format for visualization.
        // println!("Edges:");
        // for (a, b) in self.get_edges(id)? {
        //     println!("N{} --> N{}", u64::from(a), u64::from(b));
        // }
        //

        let slot = self.taffy.slot(id.into()).expect(EXPECT_MESSAGE);
        let scale_factor = window.scale_factor();
        if self.cached_bounds_scale != scale_factor {
            self.cached_bounds.clear();
            self.cached_bounds_scale = scale_factor;
        }

        let transform = |v: AvailableSpace| match v {
            AvailableSpace::Definite(pixels) => {
                AvailableSpace::Definite(Pixels(pixels.0 * scale_factor))
            }
            AvailableSpace::MinContent => AvailableSpace::MinContent,
            AvailableSpace::MaxContent => AvailableSpace::MaxContent,
        };
        let available_space = size(
            transform(available_space.width),
            transform(available_space.height),
        );
        let taffy_available: TaffySize<TaffyAvailableSpace> = available_space.into();
        let root_key = (taffy_available, scale_factor);

        if self.retention.can_skip_clean_root_compute()
            && self.taffy.hoisted.is_empty()
            && self.taffy.nodes[slot.index()].root_cache == Some(root_key)
        {
            if !self.taffy.nodes[slot.index()].computed {
                self.taffy.nodes[slot.index()].computed = true;
                self.computed_layouts.push(slot);
            }
            self.retention.stats.compute_layout_calls += 1;
            return;
        }

        let computed = &mut self.taffy.nodes[slot.index()].computed;
        if !*computed {
            *computed = true;
            self.computed_layouts.push(slot);
        }
        self.invalidate_subtree_bounds(id);
        if let Some(parent) = self.taffy.nodes[slot.index()].parent {
            self.taffy.invalidate(parent);
        }

        crate::fast::layout::replay_pending_measures(self, window, cx);
        let mut measures = crate::fast::stats::begin_measure_tally(self);
        let mut measure =
            |id,
             context: &mut NodeContext,
             known_dimensions: TaffySize<Option<f32>>,
             available_space: TaffySize<TaffyAvailableSpace>| {
                let started = crate::fast::stats::MeasureTally::start(&measures);

                let known_dimensions = Size {
                    width: known_dimensions.width.map(|e| Pixels(e / scale_factor)),
                    height: known_dimensions.height.map(|e| Pixels(e / scale_factor)),
                };

                let available_space: Size<AvailableSpace> = available_space.into();
                let untransform = |ev: AvailableSpace| match ev {
                    AvailableSpace::Definite(pixels) => {
                        AvailableSpace::Definite(Pixels(pixels.0 / scale_factor))
                    }
                    AvailableSpace::MinContent => AvailableSpace::MinContent,
                    AvailableSpace::MaxContent => AvailableSpace::MaxContent,
                };
                let available_space = size(
                    untransform(available_space.width),
                    untransform(available_space.height),
                );

                let measured_size: Size<Pixels> =
                    context(known_dimensions, available_space, window, cx);
                crate::fast::stats::MeasureTally::measured(
                    &mut measures,
                    started,
                    id,
                    known_dimensions,
                    available_space,
                );
                snap_measured_size_to_device_pixels(measured_size, scale_factor).into()
            };
        let mut store = CompactLayoutStore::new(&mut self.taffy, &mut measure);
        taffy::compute_root_layout(&mut store, id.into(), taffy_available);
        crate::fast::stats::finish_measure_tally(self, measures);
        crate::fast::layout::settle_measured_leaves(self, id.into(), window, cx);
        if self.taffy.hoisted.is_empty()
            && self.taffy.nodes[slot.index()].parent.is_none()
            && !self.taffy.caches[slot.index()].is_empty()
        {
            self.taffy.nodes[slot.index()].root_cache = Some(root_key);
        }
    }

    // Pixel snapping
    //
    // Painting primitives at non-integer pixel coordinates produces blurry
    // output. Pixel snapping converts layout coordinates into integer
    // device-pixel coordinates so painted edges land exactly on physical
    // pixel boundaries.
    //
    // Non-integer coordinates can arise for several reasons, including:
    //   - flex distribution, percentages, centering, and text measurement
    //     can produce fractional element sizes and positions;
    //   - at fractional scale factors (for example 125% or 150%), integer
    //     logical-pixel values can map to non-integer device-pixel values.
    //
    // We pixel-snap by rounding in device-pixel space, after multiplying
    // by `scale_factor`, so that snapping targets physical pixels. Bounds
    // are divided by `scale_factor` before being returned to GPUI.
    //
    // Midpoints are rounded toward zero. This is a stylistic choice: a
    // 1-logical-pixel line at 150% scale should render as 1 dp rather than
    // 2 dp.
    //
    // Pixel snapping is done in two phases:
    //
    //  1. Pre-layout metric snapping. Before Taffy computes layout, all
    //     authored absolute lengths are rounded in `to_taffy`. This
    //     includes borders, padding, gaps, and explicit sizes.
    //     Custom-measured leaf nodes have their measured sizes rounded up
    //     to integer device-pixel lengths.
    //
    //  2. Post-layout edge snapping. After Taffy resolves the tree, layout
    //     relationships such as flex shares, grid tracks, percentages, and
    //     centering can produce new fractional edge positions. Boxes now
    //     have edges in absolute coordinates, and snapping must decide
    //     where those edges land on the device-pixel grid.
    //
    // Ideally, post-layout snapping would satisfy:
    //
    //  - Edge closure. Two raw layout edges at the same absolute position
    //    should snap to the same pixel column.
    //  - Translation stability. A component's internal geometry should not
    //    change when it moves to a new absolute position.
    //
    // These goals are in tension because rounding is not associative.
    // The simple local schemes make different tradeoffs:
    //
    //  - Absolute edge rounding gives each window coordinate one answer,
    //    so coincident edges always close globally. But a span's snapped
    //    length is `round(far) - round(near)`, which may change by 1 dp
    //    as its absolute origin moves.
    //
    //  - Parent-relative edge rounding rounds each child inside its
    //    parent's coordinate space. This guarantees translation stability,
    //    but a shared edge reached through different parents can
    //    accumulate different rounding, causing non-closure between
    //    cousins.
    //
    //  - Length rounding rounds each width, height, and thickness
    //    independently and then places boxes from those rounded lengths.
    //    Sizes stay stable under translation, but neighboring boxes derive
    //    their shared boundary from different sources, so closure is not
    //    guaranteed.
    //
    // We apply absolute edge rounding for each element's outer box in
    // post-layout rounding to preserve closure. Border and padding widths
    // are not touched by post-layout rounding; they keep their pre-layout
    // rounded value so that they remain stable under translation.
    //
    // This gives both closure and translation stability in the case that
    // all local metrics are integer device-pixel lengths. Pre-layout
    // rounding covers that in most cases. The exception is metrics
    // resolved by layout relationships, such as percentages. Outer box
    // edges will still close globally, and painted border widths are still
    // snapped independently, but the raw content-box origin can carry a
    // 1dp residual into descendants.

    #[inline]
    pub fn layout_bounds(&mut self, id: LayoutId, scale_factor: f32) -> Bounds<Pixels> {
        if self.cached_bounds_scale != scale_factor {
            self.cached_bounds.clear();
            self.cached_bounds_scale = scale_factor;
        }
        if let Some(cached) = self.cached_bounds.get(&id) {
            return cached.bounds;
        }

        let slot = self.taffy.slot(id.into()).expect(EXPECT_MESSAGE);
        let node = &self.taffy.nodes[slot.index()];
        let layout_location = node.layout.location;
        let layout_size = node.layout.size;
        let parent = node.parent.map(|slot| self.taffy.id(slot));

        let absolute_outer_origin = match parent {
            Some(parent_id) => {
                let parent_id = LayoutId::from(parent_id);
                let parent_origin = match self.cached_bounds.get(&parent_id) {
                    Some(entry) => entry.outer_origin,
                    None => {
                        self.layout_bounds(parent_id, scale_factor);
                        self.cached_bounds
                            .get(&parent_id)
                            .expect("parent absolute outer origin should be cached")
                            .outer_origin
                    }
                };
                parent_origin + Point::from(layout_location)
            }
            None => Point::from(layout_location),
        };

        let absolute_far = absolute_outer_origin + Point::from(Size::from(layout_size));
        let snapped_bounds = Bounds::from_corners(
            absolute_outer_origin.map(round_half_toward_zero),
            absolute_far.map(round_half_toward_zero),
        );

        let bounds = (snapped_bounds / scale_factor).map(Pixels);
        self.cached_bounds.insert(
            id,
            CachedLayoutBounds {
                outer_origin: absolute_outer_origin,
                bounds,
            },
        );
        bounds
    }

    pub(crate) fn snapped_padding(&mut self, id: LayoutId, scale_factor: f32) -> Edges<Pixels> {
        self.layout_bounds(id, scale_factor);
        let origin = self
            .cached_bounds
            .get(&id)
            .expect("absolute outer origin should be cached")
            .outer_origin;
        let slot = self.taffy.slot(id.into()).expect(EXPECT_MESSAGE);
        let layout = &self.taffy.nodes[slot.index()].layout;
        let far = origin + Point::from(Size::from(layout.size));
        let padding = layout.padding;
        let span = |start: f32, end: f32| {
            Pixels((round_half_toward_zero(end) - round_half_toward_zero(start)) / scale_factor)
        };
        Edges {
            top: span(origin.y, origin.y + padding.top),
            right: span(far.x - padding.right, far.x),
            bottom: span(far.y - padding.bottom, far.y),
            left: span(origin.x, origin.x + padding.left),
        }
    }
}

/// A unique identifier for a layout node, generated when requesting a layout from Taffy
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
#[repr(transparent)]
pub struct LayoutId(NodeId);

impl LayoutId {
    pub(crate) fn to_taffy_slice(node_ids: &[Self]) -> &[taffy::NodeId] {
        // SAFETY: LayoutId is repr(transparent) to taffy::tree::NodeId.
        unsafe { std::mem::transmute::<&[LayoutId], &[taffy::NodeId]>(node_ids) }
    }
}

impl std::hash::Hash for LayoutId {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        u64::from(self.0).hash(state);
    }
}

impl From<NodeId> for LayoutId {
    fn from(node_id: NodeId) -> Self {
        Self(node_id)
    }
}

impl From<LayoutId> for NodeId {
    fn from(layout_id: LayoutId) -> NodeId {
        layout_id.0
    }
}

fn snap_measured_size_to_device_pixels(size: Size<Pixels>, scale_factor: f32) -> Size<f32> {
    size.map(|d| ceil_to_device_pixel(d.0.max(0.0), scale_factor))
}

fn border_widths_to_taffy(
    widths: &Edges<AbsoluteLength>,
    rem_size: Pixels,
    scale_factor: f32,
) -> TaffyRect<taffy::style::LengthPercentage> {
    let snap = |w: &AbsoluteLength| {
        taffy::style::LengthPercentage::length(round_stroke_to_device_pixel(
            w.to_pixels(rem_size).0,
            scale_factor,
        ))
    };
    TaffyRect {
        top: snap(&widths.top),
        right: snap(&widths.right),
        bottom: snap(&widths.bottom),
        left: snap(&widths.left),
    }
}

pub(crate) trait ToTaffy<Output> {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> Output;
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CompactStyle {
    display: taffy::Display,
    overflow: TaffyPoint<taffy::Overflow>,
    scrollbar_width: f32,
    position: taffy::Position,
    inset: TaffyRect<taffy::LengthPercentageAuto>,
    pub(crate) size: TaffySize<taffy::Dimension>,
    pub(crate) min_size: TaffySize<taffy::LengthPercentageAuto>,
    pub(crate) max_size: TaffySize<taffy::LengthPercentageAuto>,
    margin: TaffyRect<taffy::LengthPercentageAuto>,
    padding: TaffyRect<taffy::LengthPercentage>,
    border: TaffyRect<taffy::LengthPercentage>,
    align_items: taffy::AlignItems,
    align_self: Option<taffy::AlignSelf>,
    align_content: taffy::AlignContent,
    justify_content: taffy::JustifyContent,
    gap: TaffySize<taffy::LengthPercentage>,
    flex_direction: taffy::FlexDirection,
    flex_wrap: taffy::FlexWrap,
    flex_basis: taffy::Dimension,
    flex_grow: f32,
    flex_shrink: f32,
    rare: Option<Rc<RareStyle>>,
}

#[derive(Debug, PartialEq)]
struct RareStyle {
    aspect_ratio: Option<f32>,
    rows: Vec<taffy::GridTemplateComponent<String>>,
    columns: Vec<taffy::GridTemplateComponent<String>>,
    location: Option<crate::GridLocation>,
}

macro_rules! style_fields {
    ($($field:ident: $ty:ty),* $(,)?) => {
        $(
            #[inline(always)]
            fn $field(&self) -> $ty {
                self.$field
            }
        )*
    };
}

impl taffy::CoreStyle for CompactStyle {
    type CustomIdent = String;

    fn box_generation_mode(&self) -> taffy::BoxGenerationMode {
        match self.display {
            taffy::Display::None => taffy::BoxGenerationMode::None,
            _ => taffy::BoxGenerationMode::Normal,
        }
    }

    fn is_block(&self) -> bool {
        self.display == taffy::Display::Block
    }

    fn aspect_ratio(&self) -> Option<f32> {
        self.rare.as_ref()?.aspect_ratio
    }

    style_fields! {
        overflow: TaffyPoint<taffy::Overflow>,
        scrollbar_width: f32,
        position: taffy::Position,
        inset: TaffyRect<taffy::LengthPercentageAuto>,
        size: TaffySize<taffy::Dimension>,
        min_size: TaffySize<taffy::LengthPercentageAuto>,
        max_size: TaffySize<taffy::LengthPercentageAuto>,
        margin: TaffyRect<taffy::LengthPercentageAuto>,
        padding: TaffyRect<taffy::LengthPercentage>,
        border: TaffyRect<taffy::LengthPercentage>,
    }
}

impl taffy::FlexboxContainerStyle for CompactStyle {
    style_fields! {
        flex_direction: taffy::FlexDirection,
        flex_wrap: taffy::FlexWrap,
        align_items: taffy::AlignItems,
        align_content: taffy::AlignContent,
        justify_content: taffy::JustifyContent,
        gap: TaffySize<taffy::LengthPercentage>,
    }
}

impl taffy::FlexboxItemStyle for CompactStyle {
    style_fields! {
        flex_basis: taffy::Dimension,
        flex_grow: f32,
        flex_shrink: f32,
        align_self: Option<taffy::AlignSelf>,
    }
}

impl taffy::BlockContainerStyle for CompactStyle {
    style_fields! { align_content: taffy::AlignContent }
}

impl taffy::BlockItemStyle for CompactStyle {
    style_fields! {
        align_content: taffy::AlignContent,
        align_self: Option<taffy::AlignSelf>,
    }
}

impl taffy::GridContainerStyle for CompactStyle {
    type Repetition<'a> = &'a taffy::GridTemplateRepetition<String>;
    type TemplateTrackList<'a> = <taffy::Style as taffy::GridContainerStyle>::TemplateTrackList<'a>;
    type AutoTrackList<'a> = std::iter::Empty<taffy::TrackSizingFunction>;
    type TemplateLineNames<'a> = <taffy::Style as taffy::GridContainerStyle>::TemplateLineNames<'a>;
    type GridTemplateAreas<'a> = std::iter::Empty<taffy::GridTemplateArea<String>>;

    fn grid_template_rows(&self) -> Option<Self::TemplateTrackList<'_>> {
        let rows = self
            .rare
            .as_ref()
            .map_or(&[][..], |rare| rare.rows.as_slice());
        Some(rows.iter().map(|track| track.as_component_ref()))
    }

    fn grid_template_columns(&self) -> Option<Self::TemplateTrackList<'_>> {
        let cols = self
            .rare
            .as_ref()
            .map_or(&[][..], |rare| rare.columns.as_slice());
        Some(cols.iter().map(|track| track.as_component_ref()))
    }

    fn grid_auto_rows(&self) -> Self::AutoTrackList<'_> {
        std::iter::empty()
    }

    fn grid_auto_columns(&self) -> Self::AutoTrackList<'_> {
        std::iter::empty()
    }

    fn grid_template_areas(&self) -> Option<Self::GridTemplateAreas<'_>> {
        None
    }

    fn grid_template_column_names(&self) -> Option<Self::TemplateLineNames<'_>> {
        None
    }

    fn grid_template_row_names(&self) -> Option<Self::TemplateLineNames<'_>> {
        None
    }

    style_fields! {
        align_items: taffy::AlignItems,
        align_content: taffy::AlignContent,
        justify_content: taffy::JustifyContent,
        gap: TaffySize<taffy::LengthPercentage>,
    }
}

fn to_grid_line(placement: &Range<crate::GridPlacement>) -> taffy::Line<taffy::GridPlacement> {
    taffy::Line {
        start: placement.start.into(),
        end: placement.end.into(),
    }
}

impl taffy::GridItemStyle for CompactStyle {
    fn grid_row(&self) -> taffy::Line<taffy::GridPlacement> {
        self.rare
            .as_ref()
            .and_then(|rare| rare.location.as_ref())
            .map(|location| to_grid_line(&location.row))
            .unwrap_or_default()
    }

    fn grid_column(&self) -> taffy::Line<taffy::GridPlacement> {
        self.rare
            .as_ref()
            .and_then(|rare| rare.location.as_ref())
            .map(|location| to_grid_line(&location.column))
            .unwrap_or_default()
    }

    style_fields! { align_self: Option<taffy::AlignSelf> }
}

impl taffy::OofItemStyle for CompactStyle {
    fn grid_row(&self) -> taffy::Line<taffy::GridPlacement> {
        taffy::GridItemStyle::grid_row(self)
    }

    fn grid_column(&self) -> taffy::Line<taffy::GridPlacement> {
        taffy::GridItemStyle::grid_column(self)
    }

    style_fields! { align_self: Option<taffy::AlignSelf> }
}

impl crate::style::FastLayoutData {
    #[inline]
    #[allow(clippy::wrong_self_convention)]
    pub(crate) fn to_compact_style(
        &self,
        rem_size: Pixels,
        scale_factor: f32,
    ) -> (CompactStyle, bool) {
        use crate::style::{
            CompactLen, FAST_BIT_GAP, FAST_BIT_PAD_X, FAST_BIT_PAD_Y, FAST_LAYOUT_EXTENDED_BITS,
        };
        let mut uses_rems = false;
        let dim = |len: CompactLen, uses_rems: &mut bool| -> taffy::style::Dimension {
            match len {
                CompactLen::Auto => taffy::style::Dimension::auto(),
                CompactLen::Px(v) => {
                    taffy::style::Dimension::length(round_to_device_pixel(v, scale_factor))
                }
                CompactLen::Rem(v) => {
                    *uses_rems = true;
                    taffy::style::Dimension::length(round_to_device_pixel(
                        v * rem_size.0,
                        scale_factor,
                    ))
                }
                CompactLen::Frac(v) => taffy::style::Dimension::percent(v),
            }
        };
        let lp = |len: CompactLen, uses_rems: &mut bool| -> taffy::style::LengthPercentage {
            match len {
                CompactLen::Auto => taffy::style::LengthPercentage::length(0.),
                CompactLen::Px(v) => {
                    taffy::style::LengthPercentage::length(round_to_device_pixel(v, scale_factor))
                }
                CompactLen::Rem(v) => {
                    *uses_rems = true;
                    taffy::style::LengthPercentage::length(round_to_device_pixel(
                        v * rem_size.0,
                        scale_factor,
                    ))
                }
                CompactLen::Frac(v) => taffy::style::LengthPercentage::percent(v),
            }
        };
        let size = TaffySize {
            width: dim(self.width_len(), &mut uses_rems),
            height: dim(self.height_len(), &mut uses_rems),
        };
        let zero_lp = taffy::style::LengthPercentage::length(0.);
        let zero_lpa = taffy::style::LengthPercentageAuto::length(0.);
        let auto_lpa = taffy::style::LengthPercentageAuto::auto();
        let (padding, gap, flex_basis, flex_grow, flex_shrink) =
            if self.bits & FAST_LAYOUT_EXTENDED_BITS == 0 {
                (
                    TaffyRect {
                        top: zero_lp,
                        right: zero_lp,
                        bottom: zero_lp,
                        left: zero_lp,
                    },
                    TaffySize {
                        width: zero_lp,
                        height: zero_lp,
                    },
                    taffy::style::Dimension::auto(),
                    0.0,
                    1.0,
                )
            } else {
                let px = if self.bits & FAST_BIT_PAD_X != 0 {
                    lp(self.pad_x_len(), &mut uses_rems)
                } else {
                    zero_lp
                };
                let py = if self.bits & FAST_BIT_PAD_Y != 0 {
                    lp(self.pad_y_len(), &mut uses_rems)
                } else {
                    zero_lp
                };
                let g = if self.bits & FAST_BIT_GAP != 0 {
                    lp(self.gap_len(), &mut uses_rems)
                } else {
                    zero_lp
                };
                let basis = if self.flex_preset.0 & crate::style::FastFlex::BASIS_ZERO != 0 {
                    taffy::style::Dimension::percent(0.0)
                } else {
                    taffy::style::Dimension::auto()
                };
                (
                    TaffyRect {
                        top: py,
                        right: px,
                        bottom: py,
                        left: px,
                    },
                    TaffySize {
                        width: g,
                        height: g,
                    },
                    basis,
                    self.flex_preset.grow(),
                    self.flex_preset.shrink(),
                )
            };
        if uses_rems {
            crate::geometry::note_rems_read();
        }
        (
            CompactStyle {
                display: self.display.into(),
                overflow: TaffyPoint {
                    x: self.overflow_x.into(),
                    y: self.overflow_y.into(),
                },
                scrollbar_width: 0.,
                position: taffy::Position::Relative,
                inset: TaffyRect {
                    top: auto_lpa,
                    right: auto_lpa,
                    bottom: auto_lpa,
                    left: auto_lpa,
                },
                size,
                min_size: TaffySize {
                    width: auto_lpa,
                    height: auto_lpa,
                },
                max_size: TaffySize {
                    width: auto_lpa,
                    height: auto_lpa,
                },
                margin: TaffyRect {
                    top: zero_lpa,
                    right: zero_lpa,
                    bottom: zero_lpa,
                    left: zero_lpa,
                },
                padding,
                border: TaffyRect {
                    top: zero_lp,
                    right: zero_lp,
                    bottom: zero_lp,
                    left: zero_lp,
                },
                align_items: self.align_items.map(Into::into).unwrap_or_default(),
                align_self: None,
                align_content: taffy::AlignContent::default(),
                justify_content: self.justify_content.map(Into::into).unwrap_or_default(),
                gap,
                flex_direction: self.flex_direction.into(),
                flex_wrap: self.flex_wrap.into(),
                flex_basis,
                flex_grow,
                flex_shrink,
                rare: None,
            },
            uses_rems,
        )
    }
}

impl ToTaffy<CompactStyle> for Style {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> CompactStyle {
        use taffy::style_helpers::{fr, length, minmax, repeat};

        fn to_grid_repeat<T: taffy::style::CheapCloneStr>(
            unit: &Option<GridTemplate>,
        ) -> Vec<taffy::GridTemplateComponent<T>> {
            unit.map(|template| {
                match template.min_size {
                    // grid-template-*: repeat(<number>, minmax(0, 1fr));
                    crate::GridTemplateMinSize::Zero => {
                        vec![repeat(
                            template.repeat,
                            vec![minmax(length(0.0_f32), fr(1.0_f32))],
                        )]
                    }
                    // grid-template-*: repeat(<number>, minmax(min-content, 1fr));
                    crate::GridTemplateMinSize::MinContent => {
                        vec![repeat(
                            template.repeat,
                            vec![minmax(min_content(), fr(1.0_f32))],
                        )]
                    }
                    // grid-template-*: repeat(<number>, minmax(0, max-content))
                    crate::GridTemplateMinSize::MaxContent => {
                        vec![repeat(
                            template.repeat,
                            vec![minmax(length(0.0_f32), max_content())],
                        )]
                    }
                }
            })
            .unwrap_or_default()
        }

        CompactStyle {
            display: self.display.into(),
            overflow: self.overflow.into(),
            scrollbar_width: self.scrollbar_width.to_taffy(rem_size, scale_factor),
            position: self.position.into(),
            inset: self.inset.to_taffy(rem_size, scale_factor),
            size: self.size.to_taffy(rem_size, scale_factor),
            min_size: self.min_size.to_taffy(rem_size, scale_factor),
            max_size: self.max_size.to_taffy(rem_size, scale_factor),
            margin: self.margin.to_taffy(rem_size, scale_factor),
            padding: self.padding.to_taffy(rem_size, scale_factor),
            border: border_widths_to_taffy(&self.border_widths, rem_size, scale_factor),
            align_items: self.align_items.map(Into::into).unwrap_or_default(),
            align_self: self.align_self.map(|x| x.into()),
            align_content: self.align_content.map(Into::into).unwrap_or_default(),
            justify_content: self.justify_content.map(Into::into).unwrap_or_default(),
            gap: self.gap.to_taffy(rem_size, scale_factor),
            flex_direction: self.flex_direction.into(),
            flex_wrap: self.flex_wrap.into(),
            flex_basis: self.flex_basis.to_taffy(rem_size, scale_factor),
            flex_grow: self.flex_grow,
            flex_shrink: self.flex_shrink,
            rare: (self.aspect_ratio.is_some()
                || self.grid_cols.is_some()
                || self.grid_rows.is_some()
                || self.grid_location.is_some())
            .then(|| {
                Rc::new(RareStyle {
                    aspect_ratio: self.aspect_ratio,
                    rows: to_grid_repeat(&self.grid_rows),
                    columns: to_grid_repeat(&self.grid_cols),
                    location: self.grid_location.clone(),
                })
            }),
        }
    }
}

impl ToTaffy<f32> for AbsoluteLength {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> f32 {
        round_to_device_pixel(self.to_pixels(rem_size).0, scale_factor)
    }
}

impl ToTaffy<taffy::style::LengthPercentageAuto> for Length {
    fn to_taffy(
        &self,
        rem_size: Pixels,
        scale_factor: f32,
    ) -> taffy::prelude::LengthPercentageAuto {
        match self {
            Length::Definite(length) => length.to_taffy(rem_size, scale_factor),
            Length::Auto => taffy::prelude::LengthPercentageAuto::auto(),
        }
    }
}

impl ToTaffy<taffy::style::Dimension> for Length {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> taffy::prelude::Dimension {
        match self {
            Length::Definite(length) => length.to_taffy(rem_size, scale_factor),
            Length::Auto => taffy::prelude::Dimension::auto(),
        }
    }
}

impl ToTaffy<taffy::style::LengthPercentage> for DefiniteLength {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> taffy::style::LengthPercentage {
        match self {
            DefiniteLength::Absolute(length) => length.to_taffy(rem_size, scale_factor),
            DefiniteLength::Fraction(fraction) => {
                taffy::style::LengthPercentage::percent(*fraction)
            }
        }
    }
}

impl ToTaffy<taffy::style::LengthPercentageAuto> for DefiniteLength {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> taffy::style::LengthPercentageAuto {
        match self {
            DefiniteLength::Absolute(length) => length.to_taffy(rem_size, scale_factor),
            DefiniteLength::Fraction(fraction) => {
                taffy::style::LengthPercentageAuto::percent(*fraction)
            }
        }
    }
}

impl ToTaffy<taffy::style::Dimension> for DefiniteLength {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> taffy::style::Dimension {
        match self {
            DefiniteLength::Absolute(length) => length.to_taffy(rem_size, scale_factor),
            DefiniteLength::Fraction(fraction) => taffy::style::Dimension::percent(*fraction),
        }
    }
}

impl ToTaffy<taffy::style::LengthPercentage> for AbsoluteLength {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> taffy::style::LengthPercentage {
        taffy::style::LengthPercentage::length(self.to_taffy(rem_size, scale_factor))
    }
}

impl ToTaffy<taffy::style::LengthPercentageAuto> for AbsoluteLength {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> taffy::style::LengthPercentageAuto {
        taffy::style::LengthPercentageAuto::length(self.to_taffy(rem_size, scale_factor))
    }
}

impl ToTaffy<taffy::style::Dimension> for AbsoluteLength {
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> taffy::style::Dimension {
        taffy::style::Dimension::length(self.to_taffy(rem_size, scale_factor))
    }
}

impl<T, T2> From<TaffyPoint<T>> for Point<T2>
where
    T: Into<T2>,
    T2: Clone + Debug + Default + PartialEq,
{
    fn from(point: TaffyPoint<T>) -> Point<T2> {
        Point {
            x: point.x.into(),
            y: point.y.into(),
        }
    }
}

impl<T, T2> From<Point<T>> for TaffyPoint<T2>
where
    T: Into<T2> + Clone + Debug + Default + PartialEq,
{
    fn from(val: Point<T>) -> Self {
        TaffyPoint {
            x: val.x.into(),
            y: val.y.into(),
        }
    }
}

impl<T, U> ToTaffy<TaffySize<U>> for Size<T>
where
    T: ToTaffy<U> + Clone + Debug + Default + PartialEq,
{
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> TaffySize<U> {
        TaffySize {
            width: self.width.to_taffy(rem_size, scale_factor),
            height: self.height.to_taffy(rem_size, scale_factor),
        }
    }
}

impl<T, U> ToTaffy<TaffyRect<U>> for Edges<T>
where
    T: ToTaffy<U> + Clone + Debug + Default + PartialEq,
{
    fn to_taffy(&self, rem_size: Pixels, scale_factor: f32) -> TaffyRect<U> {
        TaffyRect {
            top: self.top.to_taffy(rem_size, scale_factor),
            right: self.right.to_taffy(rem_size, scale_factor),
            bottom: self.bottom.to_taffy(rem_size, scale_factor),
            left: self.left.to_taffy(rem_size, scale_factor),
        }
    }
}

impl<T, U> From<TaffySize<T>> for Size<U>
where
    T: Into<U>,
    U: Clone + Debug + Default + PartialEq,
{
    fn from(taffy_size: TaffySize<T>) -> Self {
        Size {
            width: taffy_size.width.into(),
            height: taffy_size.height.into(),
        }
    }
}

impl<T, U> From<Size<T>> for TaffySize<U>
where
    T: Into<U> + Clone + Debug + Default + PartialEq,
{
    fn from(size: Size<T>) -> Self {
        TaffySize {
            width: size.width.into(),
            height: size.height.into(),
        }
    }
}

/// The space available for an element to be laid out in
#[derive(Copy, Clone, Default, Debug, Eq, PartialEq)]
pub enum AvailableSpace {
    /// The amount of space available is the specified number of pixels
    Definite(Pixels),
    /// The amount of space available is indefinite and the node should be laid out under a min-content constraint
    #[default]
    MinContent,
    /// The amount of space available is indefinite and the node should be laid out under a max-content constraint
    MaxContent,
}

impl AvailableSpace {
    /// Returns a `Size` with both width and height set to `AvailableSpace::MinContent`.
    ///
    /// This function is useful when you want to create a `Size` with the minimum content constraints
    /// for both dimensions.
    ///
    /// # Examples
    ///
    /// ```
    /// use gpui::AvailableSpace;
    /// let min_content_size = AvailableSpace::min_size();
    /// assert_eq!(min_content_size.width, AvailableSpace::MinContent);
    /// assert_eq!(min_content_size.height, AvailableSpace::MinContent);
    /// ```
    pub const fn min_size() -> Size<Self> {
        Size {
            width: Self::MinContent,
            height: Self::MinContent,
        }
    }
}

impl From<AvailableSpace> for TaffyAvailableSpace {
    fn from(space: AvailableSpace) -> TaffyAvailableSpace {
        match space {
            AvailableSpace::Definite(Pixels(value)) => TaffyAvailableSpace::Definite(value),
            AvailableSpace::MinContent => TaffyAvailableSpace::MinContent,
            AvailableSpace::MaxContent => TaffyAvailableSpace::MaxContent,
        }
    }
}

impl From<TaffyAvailableSpace> for AvailableSpace {
    fn from(space: TaffyAvailableSpace) -> AvailableSpace {
        match space {
            TaffyAvailableSpace::Definite(value) => AvailableSpace::Definite(Pixels(value)),
            TaffyAvailableSpace::MinContent => AvailableSpace::MinContent,
            TaffyAvailableSpace::MaxContent => AvailableSpace::MaxContent,
        }
    }
}

impl From<Pixels> for AvailableSpace {
    fn from(pixels: Pixels) -> Self {
        AvailableSpace::Definite(pixels)
    }
}

impl From<Size<Pixels>> for Size<AvailableSpace> {
    fn from(size: Size<Pixels>) -> Self {
        Size {
            width: AvailableSpace::Definite(size.width),
            height: AvailableSpace::Definite(size.height),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Edges, Pixels, border_widths_to_taffy};

    #[test]
    fn border_widths_to_taffy_use_stroke_snapping() {
        let border_widths = Edges {
            top: Pixels(0.0).into(),
            right: Pixels(0.4).into(),
            bottom: Pixels(0.5).into(),
            left: Pixels(1.6).into(),
        };
        let taffy_border = border_widths_to_taffy(&border_widths, Pixels(16.0), 1.0);

        assert_eq!(
            taffy_border.top,
            taffy::style::LengthPercentage::length(0.0)
        );
        assert_eq!(
            taffy_border.right,
            taffy::style::LengthPercentage::length(1.0)
        );
        assert_eq!(
            taffy_border.bottom,
            taffy::style::LengthPercentage::length(1.0)
        );
        assert_eq!(
            taffy_border.left,
            taffy::style::LengthPercentage::length(2.0)
        );
    }
}

#[cfg(all(test, feature = "bench-support"))]
mod layout_profile {
    use super::*;
    use crate::{FlexDirection, TestAppContext, px};
    use bench_metrics::{CountingAllocator, allocation_stats};
    use std::{alloc::System, time::Instant};

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator::new(System);

    const ROWS: usize = 1023;
    const NODES: usize = 4 * ROWS + 1;

    #[test]
    #[ignore = "run alone with --release --features bench-support -- --ignored --nocapture"]
    fn retained_layout_profile() {
        let mut cx = TestAppContext::single();
        cx.add_empty_window().update(|window, cx| {
            let mut rows = Vec::with_capacity(ROWS);
            let mut leaf = Style::default();
            leaf.size.height = px(16.).into();
            let mut row = Style::default();
            row.display = crate::Display::Flex;
            row.size.height = px(24.).into();
            row.size.width = px(640.).into();
            row.gap.width = px(4.).into();
            let mut column = Style::default();
            column.display = crate::Display::Flex;
            column.flex_direction = FlexDirection::Column;
            column.size.width = row.size.width;
            let space = size(px(640.).into(), AvailableSpace::MaxContent);
            let mut engine = TaffyLayoutEngine::new();
            for (name, stride) in [("cold", 1), ("retained", 8), ("all_dirty", 1)] {
                let mut times = Vec::with_capacity(41);
                for frame in 0..45 {
                    if name == "cold" {
                        engine = TaffyLayoutEngine::new();
                    } else {
                        engine.clear();
                    }
                    rows.clear();
                    let before = allocation_stats().unwrap();
                    let start = Instant::now();
                    for i in 0..ROWS {
                        let key = i as u64 * 4;
                        let children = std::array::from_fn::<_, 3, _>(|j| {
                            let change = if i % stride == 0 { frame % 2 } else { 0 };
                            leaf.size.width = px((20 + 10 * j + change) as f32).into();
                            engine.request_layout(Some(key + j as u64), &leaf, px(16.), 1., &[])
                        });
                        rows.push(engine.request_layout(Some(key + 3), &row, px(16.), 1., &children));
                    }
                    let root = engine.request_layout(Some(u64::MAX), &column, px(16.), 1., &rows);
                    let built = Instant::now();
                    engine.compute_layout(root, space, window, cx);
                    let end = Instant::now();
                    let after = allocation_stats().unwrap();
                    assert_eq!(engine.node_count(), NODES);
                    std::hint::black_box(engine.taffy.layout(root.into()).unwrap());
                    if frame >= 4 {
                        times.push(((built - start).as_nanos(), (end - built).as_nanos(), after.allocations - before.allocations));
                    }
                }
                times.sort_unstable_by_key(|sample| sample.0);
                let build = times[times.len() / 2].0;
                times.sort_unstable_by_key(|sample| sample.1);
                let layout = times[times.len() / 2].1;
                times.sort_unstable_by_key(|sample| sample.2);
                let allocations = times[times.len() / 2].2;
                println!("{name} nodes={NODES} build_ns={build} compute_layout_ns={layout} allocations={allocations}");
            }
            let before = allocation_stats().unwrap();
            drop(engine.taffy);
            let store = before.live_bytes() - allocation_stats().unwrap().live_bytes();
            println!("store_bytes={store} bytes_per_node={:.2}", store as f64 / NODES as f64);
        });
    }
}

#[cfg(test)]
mod store_tests {
    use super::*;
    use crate::{
        Display, GridLocation, GridPlacement, GridTemplateMinSize, Position, px, relative,
    };
    use taffy::prelude::TaffyGridLine as _;
    use taffy::style_helpers::{fr, length, minmax, percent, repeat};

    #[test]
    fn compact_tree_matches_taffy_through_intrinsic_layout_and_restyling() {
        let mut arena = LayoutArena::default();
        let mut reference = taffy::TaffyTree::<()>::new();
        let relative_style = taffy::Style {
            position: taffy::Position::Relative,
            ..Default::default()
        };
        let mut add = |style: Style, expected: taffy::Style| {
            let node = arena.new_leaf(style.to_taffy(px(16.), 1.), None);
            let original = reference.new_leaf(expected).unwrap();
            (node, original)
        };

        let mut leaf = Style::default();
        leaf.size.width = relative(0.6).into();
        leaf.aspect_ratio = Some(1.75);
        leaf.min_size.height = px(12.).into();
        let mut expected = relative_style.clone();
        expected.display = taffy::Display::Block;
        expected.size.width = percent(0.6);
        expected.aspect_ratio = Some(1.75);
        expected.min_size.height = length(12.);
        let item = add(leaf, expected);

        let mut flex = Style::default();
        flex.display = Display::Flex;
        flex.align_items = Some(crate::AlignItems::Center);
        flex.padding.left = px(5.).into();
        let mut expected = relative_style.clone();
        expected.align_items = taffy::AlignItems::CENTER;
        expected.padding.left = length(5.);
        let container = add(flex, expected);

        let mut absolute = Style::default();
        absolute.position = Position::Absolute;
        absolute.size = size(px(17.).into(), px(12.).into());
        absolute.inset.right = px(3.).into();
        absolute.grid_location = Some(GridLocation {
            row: GridPlacement::Auto..GridPlacement::Auto,
            column: GridPlacement::Line(2)..GridPlacement::Line(3),
        });
        let mut expected = relative_style.clone();
        expected.display = taffy::Display::Block;
        expected.position = taffy::Position::Absolute;
        expected.size = TaffySize {
            width: length(17.),
            height: length(12.),
        };
        expected.inset.right = length(3.);
        expected.grid_column = taffy::Line {
            start: taffy::GridPlacement::from_line_index(2),
            end: taffy::GridPlacement::from_line_index(3),
        };
        let overlay = add(absolute, expected);

        let mut grid = Style::default();
        grid.display = Display::Grid;
        grid.grid_cols = Some(GridTemplate {
            repeat: 3,
            min_size: GridTemplateMinSize::Zero,
        });
        grid.gap.width = px(7.).into();
        let mut grid_expected = relative_style.clone();
        grid_expected.display = taffy::Display::Grid;
        grid_expected.grid_template_columns = vec![repeat(3u16, vec![minmax(length(0.), fr(1.))])];
        grid_expected.gap.width = length(7.);
        let group = add(grid.clone(), grid_expected.clone());

        let mut block = relative_style;
        block.display = taffy::Display::Block;
        let root = add(Style::default(), block);
        for (parent, children) in [
            (container, &[item][..]),
            (group, &[container, overlay][..]),
            (root, &[group][..]),
        ] {
            arena.set_children(
                parent.0,
                &children.iter().map(|pair| pair.0).collect::<Vec<_>>(),
                |_, _| unreachable!(),
            );
            reference
                .set_children(
                    parent.1,
                    &children.iter().map(|pair| pair.1).collect::<Vec<_>>(),
                )
                .unwrap();
        }
        for display in [
            Display::Grid,
            Display::None,
            Display::Grid,
            Display::Block,
            Display::Flex,
        ] {
            grid.display = display;
            grid_expected.display = display.into();
            arena
                .set_style(group.0, grid.to_taffy(px(16.), 1.))
                .unwrap();
            reference.set_style(group.1, grid_expected.clone()).unwrap();
            for width in [
                TaffyAvailableSpace::MinContent,
                TaffyAvailableSpace::MaxContent,
                TaffyAvailableSpace::Definite(321.5),
                TaffyAvailableSpace::Definite(321.5),
            ] {
                let space = TaffySize {
                    width,
                    height: TaffyAvailableSpace::MaxContent,
                };
                let mut unmeasured =
                    |_, _: &mut NodeContext, _, _| -> TaffySize<f32> { unreachable!() };
                let mut store = CompactLayoutStore::new(&mut arena, &mut unmeasured);
                taffy::compute_root_layout(&mut store, root.0, space);
                taffy::round_layout(&mut store, root.0);
                reference.compute_layout(root.1, space).unwrap();
                for (id, original) in [root, group, container, item, overlay] {
                    assert_eq!(
                        store.arena.layout(id).unwrap(),
                        reference.unrounded_layout(original),
                        "{display:?} {width:?} {id:?}"
                    );
                    if display != Display::None {
                        assert_eq!(
                            &store.rounded[SlotId::of(id).index()],
                            reference.layout(original).unwrap(),
                            "{display:?} {width:?} {id:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn recycled_slots_drop_context_and_reject_stale_handles() {
        let mut arena = LayoutArena::default();
        let style: CompactStyle = Style::default().to_taffy(px(16.), 1.);
        assert!(style.rare.is_none());
        assert!(size_of::<CompactStyle>() < size_of::<taffy::Style>() / 2);
        let retained = Rc::new(());
        let captured = retained.clone();
        let measure: Box<MeasureFn> = Box::new(move |_, _, _, _| {
            let _ = &captured;
            Size::default()
        });
        #[cfg(feature = "stacker")]
        let measure = StackSafe::new(measure);
        let first = arena.new_leaf(style.clone(), Some(measure));
        let parent = arena.new_leaf(style.clone(), None);
        arena.set_children(parent, &[first], |_, _| unreachable!());
        arena.remove(first);
        assert_eq!(Rc::strong_count(&retained), 1);
        assert!(arena.children(parent).unwrap().is_empty());
        let second = arena.new_leaf(style, None);
        assert_eq!(SlotId::of(first), SlotId::of(second));
        assert_ne!(first, second);
        assert!(arena.mark_dirty(first).is_err());
        assert!(arena.layout(first).is_err());
        assert!(arena.get_node_context_mut(second).is_none());
        assert!(arena.parent(second).is_none());
    }

    #[test]
    fn child_ranges_are_reused_and_survive_reparenting() {
        let mut arena = LayoutArena::default();
        let style: CompactStyle = Style::default().to_taffy(px(16.), 1.);
        let children: Vec<_> = (0..127)
            .map(|_| arena.new_leaf(style.clone(), None))
            .collect();
        let left = arena.new_leaf(style.clone(), None);
        let right = arena.new_leaf(style, None);
        let mut high_water = 0;
        for round in 0..4 {
            for n in 0..=children.len() {
                arena.set_children(left, &children[..n], |_, _| {});
                arena.set_children(right, &children[n..], |_, _| {});
                assert_eq!(arena.children(left).unwrap(), &children[..n]);
                assert_eq!(arena.children(right).unwrap(), &children[n..]);
                for (index, child) in children.iter().enumerate() {
                    assert_eq!(
                        arena.parent(*child),
                        Some(if index < n { left } else { right })
                    );
                }
            }
            if round == 1 {
                high_water = arena.children.ids.len();
            } else if round > 1 {
                assert_eq!(arena.children.ids.len(), high_water);
            }
        }
    }

    #[test]
    fn fast_paths_match_taffy_bit_for_bit() {
        use crate::{AlignContent, AlignItems, FlexDirection, Overflow};

        let alignments = [
            (None, taffy::AlignItems::NORMAL),
            (Some(AlignItems::Stretch), taffy::AlignItems::STRETCH),
            (Some(AlignItems::FlexStart), taffy::AlignItems::FLEX_START),
            (Some(AlignItems::Center), taffy::AlignItems::CENTER),
            (Some(AlignItems::FlexEnd), taffy::AlignItems::FLEX_END),
        ];
        let justifies = [
            (None, taffy::AlignContent::NORMAL),
            (Some(AlignContent::Start), taffy::AlignContent::START),
            (Some(AlignContent::Center), taffy::AlignContent::CENTER),
            (Some(AlignContent::End), taffy::AlignContent::END),
            (
                Some(AlignContent::SpaceBetween),
                taffy::AlignContent::SPACE_BETWEEN,
            ),
        ];

        for &dir in &[FlexDirection::Row, FlexDirection::Column] {
            for &(gpui_align, taffy_align) in &alignments {
                for &(gpui_just, taffy_just) in &justifies {
                    let mut arena = LayoutArena::default();
                    let mut reference = taffy::TaffyTree::<()>::new();
                    let mut pairs = Vec::new();

                    let mut cell_ids = Vec::new();
                    let mut ref_cell_ids = Vec::new();
                    for i in 0..6usize {
                        let mut leaf = Style::default();
                        let mut rleaf = taffy::Style {
                            display: taffy::Display::Block,
                            position: taffy::Position::Relative,
                            ..Default::default()
                        };
                        if i % 2 == 0 {
                            leaf.size = size(px(54.).into(), px(20.).into());
                            rleaf.size = TaffySize {
                                width: length(54.),
                                height: length(20.),
                            };
                            let l = arena.new_leaf(leaf.to_taffy(px(16.), 1.), None);
                            let rl = reference.new_leaf(rleaf).unwrap();
                            cell_ids.push(l);
                            ref_cell_ids.push(rl);
                            pairs.push((l, rl));
                        } else {
                            let inner_text = arena.new_leaf(
                                Style::default().to_taffy(px(16.), 1.),
                                Some({
                                    let f: Box<MeasureFn> = Box::new(move |_, _, _, _| {
                                        size(px(36. + i as f32 * 4.), px(16.))
                                    });
                                    #[cfg(feature = "stacker")]
                                    let f = StackSafe::new(f);
                                    f
                                }),
                            );
                            let ref_text = reference
                                .new_leaf_with_context(
                                    taffy::Style {
                                        display: taffy::Display::Block,
                                        position: taffy::Position::Relative,
                                        ..Default::default()
                                    },
                                    (),
                                )
                                .unwrap();
                            let mut cell = Style::default();
                            cell.size = size(px(54.).into(), px(20.).into());
                            let mut rcell = taffy::Style {
                                display: taffy::Display::Block,
                                position: taffy::Position::Relative,
                                size: TaffySize {
                                    width: length(54.),
                                    height: length(20.),
                                },
                                ..Default::default()
                            };
                            if i == 5 {
                                cell.padding.left = px(4.).into();
                                cell.padding.right = px(4.).into();
                                rcell.padding.left = length(4.);
                                rcell.padding.right = length(4.);
                            }
                            let c = arena.new_leaf(cell.to_taffy(px(16.), 1.), None);
                            arena.set_children(c, &[inner_text], |_, _| unreachable!());
                            let rc = reference.new_with_children(rcell, &[ref_text]).unwrap();
                            cell_ids.push(c);
                            ref_cell_ids.push(rc);
                            pairs.push((inner_text, ref_text));
                            pairs.push((c, rc));
                        }
                    }

                    let mut row = Style::default();
                    row.display = Display::Flex;
                    row.flex_direction = dir;
                    row.align_items = gpui_align;
                    row.justify_content = gpui_just;
                    row.gap = size(px(6.).into(), px(6.).into());
                    row.padding.left = px(8.).into();
                    row.padding.right = px(8.).into();
                    row.padding.top = px(4.).into();
                    row.padding.bottom = px(4.).into();
                    row.overflow.x = Overflow::Hidden;
                    row.size = size(px(800.).into(), px(400.).into());

                    let rrow = taffy::Style {
                        display: taffy::Display::Flex,
                        position: taffy::Position::Relative,
                        flex_direction: dir.into(),
                        align_items: taffy_align,
                        justify_content: taffy_just,
                        gap: TaffySize {
                            width: length(6.),
                            height: length(6.),
                        },
                        padding: TaffyRect {
                            left: length(8.),
                            right: length(8.),
                            top: length(4.),
                            bottom: length(4.),
                        },
                        overflow: TaffyPoint {
                            x: taffy::Overflow::Hidden,
                            y: taffy::Overflow::Visible,
                        },
                        size: TaffySize {
                            width: length(800.),
                            height: length(400.),
                        },
                        ..Default::default()
                    };

                    let root = arena.new_leaf(row.to_taffy(px(16.), 1.), None);
                    arena.set_children(root, &cell_ids, |_, _| unreachable!());
                    let rroot = reference.new_with_children(rrow, &ref_cell_ids).unwrap();
                    pairs.push((root, rroot));

                    let space = TaffySize {
                        width: TaffyAvailableSpace::Definite(800.),
                        height: TaffyAvailableSpace::Definite(400.),
                    };
                    let mut measure_fn = |_: NodeId,
                                          _: &mut NodeContext,
                                          _: TaffySize<Option<f32>>,
                                          _: TaffySize<TaffyAvailableSpace>|
                     -> TaffySize<f32> {
                        TaffySize {
                            width: 44.,
                            height: 16.,
                        }
                    };
                    let mut store = CompactLayoutStore::new(&mut arena, &mut measure_fn);
                    taffy::compute_root_layout(&mut store, root, space);
                    reference
                        .compute_layout_with_measure(rroot, space, |inputs, _, ctx, style| {
                            taffy::compute_leaf_layout(
                                inputs,
                                style,
                                |_, _| 0.,
                                |_, _| {
                                    if ctx.is_some() {
                                        TaffySize {
                                            width: 44.,
                                            height: 16.,
                                        }
                                    } else {
                                        TaffySize::ZERO
                                    }
                                },
                            )
                        })
                        .unwrap();

                    for &(id, rid) in &pairs {
                        assert_eq!(
                            store.arena.layout(id).unwrap(),
                            reference.unrounded_layout(rid),
                            "dir={dir:?} align={gpui_align:?} just={gpui_just:?} id={id:?}"
                        );
                    }
                }
            }
        }
    }
}
