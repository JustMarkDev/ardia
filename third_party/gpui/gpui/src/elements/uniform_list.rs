//! A scrollable list of elements with uniform height, optimized for large lists.
//! Rather than use the full taffy layout system, uniform_list simply measures
//! the first element and then lays out all remaining elements in a line based on that
//! measurement. This is much faster than the full layout system, but only works for
//! elements with uniform height.

use crate::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, DefiniteLength, Display, Edges, Element,
    ElementId, Entity, GlobalElementId, Hitbox, InspectorElementId, InteractiveElement,
    Interactivity, IntoElement, IsZero, LayoutId, Length, ListSizingBehavior, Overflow, Pixels,
    Point, ScrollHandle, Size, StyleRefinement, Styled, Window, point, px, size,
};
use smallvec::SmallVec;
use std::{
    cell::RefCell,
    cmp,
    ops::{Deref, DerefMut, Range},
    rc::Rc,
};

use super::{Div, ListHorizontalSizingBehavior, Stateful};

type RenderItemsFn = dyn for<'a> Fn(Range<usize>, &'a mut Window, &'a mut App, &'a mut RowStorage);

enum RenderItems {
    Heap(Box<RenderItemsFn>),
}

impl RenderItems {
    #[inline]
    fn call(&self, range: Range<usize>, window: &mut Window, cx: &mut App, out: &mut RowStorage) {
        match self {
            Self::Heap(f) => f(range, window, cx, out),
        }
    }
}

struct DirectDivPaint {
    id: ElementId,
    node_id: crate::DispatchNodeId,
    bounds: Bounds<Pixels>,
    request_layout: super::DivFrameState,
    prepaint: Option<Hitbox>,
}

enum DirectRowState {
    Skipped,
    Direct(DirectDivPaint),
    Any(AnyElement),
}

enum RowStorage {
    Any(PooledItems),
    StatefulDivs(PooledStatefulDivs),
}

impl crate::fast::layers::lists::RenderedRows for RowStorage {
    fn len(&self) -> usize {
        RowStorage::len(self)
    }

    fn root_view(&self, ix: usize) -> Option<crate::fast::layers::lists::RowView> {
        match self {
            Self::Any(items) => items
                .get(ix)
                .and_then(crate::fast::layers::lists::root_view),
            Self::StatefulDivs(_) => None,
        }
    }

    fn retain_rows(&mut self, keep: &mut dyn FnMut(usize) -> bool) {
        let mut ix = 0;
        let mut keep_next = || {
            let kept = keep(ix);
            ix += 1;
            kept
        };
        match self {
            Self::Any(items) => items.retain(|_| keep_next()),
            Self::StatefulDivs(divs) => divs.retain(|_| keep_next()),
        }
    }
}

impl RowStorage {
    fn clear(&mut self) {
        match self {
            Self::Any(items) => items.clear(),
            Self::StatefulDivs(divs) => divs.clear(),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Any(items) => items.len(),
            Self::StatefulDivs(divs) => divs.len(),
        }
    }

    fn reverse(&mut self) {
        match self {
            Self::Any(items) => items.reverse(),
            Self::StatefulDivs(divs) => divs.reverse(),
        }
    }

    fn pop_any(&mut self) -> Option<AnyElement> {
        match self {
            Self::Any(items) => items.pop(),
            Self::StatefulDivs(divs) => divs.pop().map(IntoElement::into_any_element),
        }
    }

    fn fixed_height_at(
        &mut self,
        index: usize,
        rem_size: Pixels,
        scale_factor: f32,
    ) -> Option<Pixels> {
        match self {
            Self::Any(items) => items
                .get_mut(index)
                .and_then(|item| fixed_item_height(item, rem_size, scale_factor)),
            Self::StatefulDivs(divs) => divs
                .get_mut(index)
                .and_then(|div| fixed_div_height(&mut div.element, rem_size, scale_factor)),
        }
    }

    fn as_any_mut(&mut self) -> &mut Vec<AnyElement> {
        if let Self::StatefulDivs(divs) = self {
            let mut items = PooledItems(take_item_buffer());
            items.reserve(divs.len());
            for d in divs.drain(..) {
                items.push(d.into_any_element());
            }
            *self = Self::Any(items);
        }
        match self {
            Self::Any(items) => items,
            Self::StatefulDivs(_) => unreachable!(),
        }
    }

    fn as_stateful_divs_mut(&mut self) -> &mut Vec<Stateful<Div>> {
        if let Self::Any(items) = self
            && items.is_empty()
        {
            *self = Self::StatefulDivs(PooledStatefulDivs(take_div_buffer()));
        }
        match self {
            Self::StatefulDivs(divs) => divs,
            Self::Any(_) => unreachable!(),
        }
    }
}

thread_local! {
    static UNIFORM_LIST_STYLES: RefCell<Vec<Box<StyleRefinement>>> =
        const { RefCell::new(Vec::new()) };
    static UNIFORM_LIST_ITEM_BUFFERS: RefCell<Vec<Vec<AnyElement>>> =
        const { RefCell::new(Vec::new()) };
    static UNIFORM_LIST_DIV_BUFFERS: RefCell<Vec<Vec<Stateful<Div>>>> =
        const { RefCell::new(Vec::new()) };
    static UNIFORM_LIST_DIRECT_STATE_BUFFERS: RefCell<Vec<Vec<DirectRowState>>> =
        const { RefCell::new(Vec::new()) };
    static UNIFORM_LIST_PLAN_BUFFERS: RefCell<Vec<Vec<crate::fast::layers::row_paint::RowPaintPlan>>> =
        const { RefCell::new(Vec::new()) };
    static MEASURE_HEIGHT_HINTS: RefCell<[(u64, usize, f32, u32, f32); 8]> =
        const { RefCell::new([(0, 0, 0., 0, 0.); 8]) };
}

fn take_list_style() -> Box<StyleRefinement> {
    UNIFORM_LIST_STYLES
        .try_with(|styles| styles.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn take_item_buffer() -> Vec<AnyElement> {
    UNIFORM_LIST_ITEM_BUFFERS
        .try_with(|buffers| buffers.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn take_div_buffer() -> Vec<Stateful<Div>> {
    UNIFORM_LIST_DIV_BUFFERS
        .try_with(|buffers| buffers.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn take_direct_state_buffer() -> Vec<DirectRowState> {
    UNIFORM_LIST_DIRECT_STATE_BUFFERS
        .try_with(|buffers| buffers.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn take_plan_buffer() -> Vec<crate::fast::layers::row_paint::RowPaintPlan> {
    UNIFORM_LIST_PLAN_BUFFERS
        .try_with(|buffers| buffers.borrow_mut().pop())
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn lookup_height_hint(key: u64, item_ix: usize, rem_px: f32, scale_bits: u32) -> Option<Pixels> {
    MEASURE_HEIGHT_HINTS
        .try_with(|hints| {
            let hints = hints.borrow();
            for &(k, ix, r, s, h) in hints.iter() {
                if k == key && ix == item_ix && r == rem_px && s == scale_bits && h > 0. {
                    return Some(px(h));
                }
            }
            None
        })
        .ok()
        .flatten()
}

fn store_height_hint(key: u64, item_ix: usize, rem_px: f32, scale_bits: u32, height: Pixels) {
    if height <= Pixels::ZERO {
        return;
    }
    let _ = MEASURE_HEIGHT_HINTS.try_with(|hints| {
        let mut hints = hints.borrow_mut();
        for slot in hints.iter_mut() {
            if slot.0 == key && slot.1 == item_ix {
                *slot = (key, item_ix, rem_px, scale_bits, height.0);
                return;
            }
        }
        hints.rotate_right(1);
        hints[0] = (key, item_ix, rem_px, scale_bits, height.0);
    });
}

struct PooledListInteractivity(Option<Interactivity>);

impl PooledListInteractivity {
    fn new(id: ElementId) -> Self {
        let mut base_style = take_list_style();
        base_style.overflow.y = Some(Overflow::Scroll);
        Self(Some(Interactivity {
            element_id: Some(id),
            active: None,
            hovered: None,
            tooltip_id: None,
            content_size: Default::default(),
            key_context: None,
            focusable: false,
            tracked_focus_handle: None,
            tracked_scroll_handle: None,
            scroll_anchor: Default::default(),
            scroll_offset: None,
            ongoing_scroll: None,
            group: None,
            base_style,
            focus_style: None,
            in_focus_style: None,
            focus_visible_style: None,
            hover_style: None,
            group_hover_style: Default::default(),
            active_style: None,
            group_active_style: Default::default(),
            drag_over_styles: Default::default(),
            group_drag_over_styles: Default::default(),
            prepainted_transform: Default::default(),
            scroll_max: Default::default(),
            mouse_down_listeners: Default::default(),
            mouse_up_listeners: Default::default(),
            mouse_pressure_listeners: Default::default(),
            mouse_move_listeners: Default::default(),
            mouse_exit_listeners: Default::default(),
            file_drop_exit_listeners: Default::default(),
            scroll_listeners: Default::default(),
            pinch_listeners: Default::default(),
            back_gesture_listeners: Default::default(),
            key_down_listeners: Default::default(),
            key_up_listeners: Default::default(),
            modifiers_changed_listeners: Default::default(),
            action_listeners: Default::default(),
            drop_listeners: Default::default(),
            can_drop_predicate: Default::default(),
            click_listeners: Default::default(),
            aux_click_listeners: Default::default(),
            drag_listener: Default::default(),
            hover_listener: Default::default(),
            hover_listener_mode: Default::default(),
            tooltip_builder: Default::default(),
            tooltip_show_delay: None,
            window_control: None,
            hitbox_behavior: Default::default(),
            tab_index: None,
            tab_group: false,
            tab_stop: false,
            a11y_action_listeners: Default::default(),
            a11y_synthetic_children: Default::default(),
            report_active_descendant_focus: false,
            override_role: None,
            aria: Default::default(),
            #[cfg(any(feature = "inspector", debug_assertions))]
            source_location: None,
            #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
            debug_selector: None,
        }))
    }
}

impl Deref for PooledListInteractivity {
    type Target = Interactivity;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.0.as_ref().unwrap()
    }
}

impl DerefMut for PooledListInteractivity {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.as_mut().unwrap()
    }
}

impl Drop for PooledListInteractivity {
    fn drop(&mut self) {
        let Some(interactivity) = self.0.take() else {
            return;
        };
        let _ = UNIFORM_LIST_STYLES.try_with(|styles| {
            let mut styles = styles.borrow_mut();
            for mut style in
                std::iter::once(interactivity.base_style).chain(interactivity.hover_style)
            {
                if styles.len() < 128 {
                    *style = StyleRefinement::default();
                    styles.push(style);
                }
            }
        });
    }
}

struct PooledPlans(Vec<crate::fast::layers::row_paint::RowPaintPlan>);

impl Deref for PooledPlans {
    type Target = Vec<crate::fast::layers::row_paint::RowPaintPlan>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for PooledPlans {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for PooledPlans {
    fn drop(&mut self) {
        let mut plans = std::mem::take(&mut self.0);
        plans.clear();
        if plans.capacity() > 0 && plans.capacity() <= 512 {
            let _ = UNIFORM_LIST_PLAN_BUFFERS.try_with(|buffers| {
                let mut buffers = buffers.borrow_mut();
                if buffers.len() < 16 {
                    buffers.push(plans);
                }
            });
        }
    }
}

struct PooledItems(Vec<AnyElement>);

impl Deref for PooledItems {
    type Target = Vec<AnyElement>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for PooledItems {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for PooledItems {
    fn drop(&mut self) {
        let mut items = std::mem::take(&mut self.0);
        items.clear();
        if items.capacity() > 0 && items.capacity() <= 512 {
            let _ = UNIFORM_LIST_ITEM_BUFFERS.try_with(|buffers| {
                let mut buffers = buffers.borrow_mut();
                if buffers.len() < 16 {
                    buffers.push(items);
                }
            });
        }
    }
}

struct PooledStatefulDivs(Vec<Stateful<Div>>);

impl Deref for PooledStatefulDivs {
    type Target = Vec<Stateful<Div>>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for PooledStatefulDivs {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for PooledStatefulDivs {
    fn drop(&mut self) {
        let mut divs = std::mem::take(&mut self.0);
        divs.clear();
        if divs.capacity() > 0 && divs.capacity() <= 512 {
            let _ = UNIFORM_LIST_DIV_BUFFERS.try_with(|buffers| {
                let mut buffers = buffers.borrow_mut();
                if buffers.len() < 16 {
                    buffers.push(divs);
                }
            });
        }
    }
}

struct PooledDirectStates(Vec<DirectRowState>);

impl Deref for PooledDirectStates {
    type Target = Vec<DirectRowState>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for PooledDirectStates {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for PooledDirectStates {
    fn drop(&mut self) {
        let mut states = std::mem::take(&mut self.0);
        states.clear();
        if states.capacity() > 0 && states.capacity() <= 512 {
            let _ = UNIFORM_LIST_DIRECT_STATE_BUFFERS.try_with(|buffers| {
                let mut buffers = buffers.borrow_mut();
                if buffers.len() < 16 {
                    buffers.push(states);
                }
            });
        }
    }
}

fn prepaint_direct_div(
    div: &mut Div,
    id: ElementId,
    fast_layout_key: u64,
    layout_id: LayoutId,
    mut request_layout: super::DivFrameState,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> DirectDivPaint {
    let (id_back, node_id, bounds, prepaint) =
        window.with_absolute_element_offset(origin, |window| {
            window.element_id_stack.push(id);
            let bounds = window.layout_bounds(layout_id);
            let parent_layout_id = window.replace_prepaint_layout_id(Some(layout_id));
            let node_id = window.next_frame.dispatch_tree.push_node();
            let hitbox_owner = window.hitbox_owners.push(None);
            let scope = crate::fast::layout_key::enter_prepaint_scope(window, fast_layout_key);
            let prepaint = div.prepaint(None, None, bounds, &mut request_layout, window, cx);
            crate::fast::layout_key::exit_prepaint_scope(window, scope);
            window.replace_prepaint_layout_id(parent_layout_id);
            drop(hitbox_owner);
            window.next_frame.dispatch_tree.pop_node();
            let id_back = window.element_id_stack.pop().unwrap();
            (id_back, node_id, bounds, prepaint)
        });
    DirectDivPaint {
        id: id_back,
        node_id,
        bounds,
        request_layout,
        prepaint,
    }
}

fn paint_direct_div(div: &mut Div, state: &mut DirectDivPaint, window: &mut Window, cx: &mut App) {
    window.element_id_stack.push(state.id.clone());
    window
        .next_frame
        .dispatch_tree
        .set_active_node(state.node_id);
    div.paint(
        None,
        None,
        state.bounds,
        &mut state.request_layout,
        &mut state.prepaint,
        window,
        cx,
    );
    window.element_id_stack.pop();
}

fn style_affects_height(style: &StyleRefinement) -> bool {
    style.size.height.is_some()
        || style.min_size.height.is_some()
        || style.max_size.height.is_some()
        || style.padding.top.is_some()
        || style.padding.bottom.is_some()
        || style.border_widths.top.is_some()
        || style.border_widths.bottom.is_some()
        || style.margin.top.is_some()
        || style.margin.bottom.is_some()
        || style.display.is_some()
}

fn fixed_div_height(div: &mut Div, rem_size: Pixels, scale_factor: f32) -> Option<Pixels> {
    let interactivity = div.interactivity();
    let base = interactivity.base_style.as_ref();
    let Some(Length::Definite(DefiniteLength::Absolute(abs_h))) = base.size.height else {
        return None;
    };
    if base.display == Some(Display::None)
        || base.aspect_ratio.is_some()
        || base.min_size.height.is_some()
        || base.max_size.height.is_some()
        || base.padding.top.is_some()
        || base.padding.bottom.is_some()
        || base.border_widths.top.is_some()
        || base.border_widths.bottom.is_some()
        || base.margin.top.is_some()
        || base.margin.bottom.is_some()
        || interactivity
            .focus_style
            .as_deref()
            .is_some_and(style_affects_height)
        || interactivity
            .in_focus_style
            .as_deref()
            .is_some_and(style_affects_height)
        || interactivity
            .focus_visible_style
            .as_deref()
            .is_some_and(style_affects_height)
        || interactivity
            .hover_style
            .as_deref()
            .is_some_and(style_affects_height)
        || interactivity
            .active_style
            .as_deref()
            .is_some_and(style_affects_height)
        || interactivity.group_hover_style.is_some()
        || interactivity.group_active_style.is_some()
        || !interactivity.drag_over_styles.is_empty()
        || !interactivity.group_drag_over_styles.is_empty()
    {
        return None;
    }
    let height = abs_h.to_pixels(rem_size);
    if height <= Pixels::ZERO || (height.0 * scale_factor).fract() != 0. {
        return None;
    }
    Some(height)
}

fn fixed_item_height(item: &mut AnyElement, rem_size: Pixels, scale_factor: f32) -> Option<Pixels> {
    if let Some(stateful) = item.downcast_mut::<Stateful<Div>>() {
        return fixed_div_height(&mut stateful.element, rem_size, scale_factor);
    }
    if let Some(div) = item.downcast_mut::<Div>() {
        return fixed_div_height(div, rem_size, scale_factor);
    }
    None
}

fn inert_dispatch_nodes(window: &Window, from: usize, to: usize) -> bool {
    to >= from
        && to - from <= 2
        && window.next_frame.dispatch_tree.nodes[from..to]
            .iter()
            .all(|n| {
                n.context.is_none()
                    && n.focus_id.is_none()
                    && n.view_id.is_none()
                    && n.key_listeners.is_empty()
                    && n.action_listeners.is_empty()
                    && n.modifiers_changed_listeners.is_empty()
            })
}

fn has_no_insets(interactivity: &Interactivity) -> bool {
    let base = interactivity.base_style.as_ref();
    base.border_widths.top.is_none()
        && base.border_widths.right.is_none()
        && base.border_widths.bottom.is_none()
        && base.border_widths.left.is_none()
        && base.padding.top.is_none()
        && base.padding.right.is_none()
        && base.padding.bottom.is_none()
        && base.padding.left.is_none()
        && interactivity.focus_style.is_none()
        && interactivity.in_focus_style.is_none()
        && interactivity.focus_visible_style.is_none()
        && interactivity.hover_style.is_none()
        && interactivity.group_hover_style.is_none()
        && interactivity.active_style.is_none()
        && interactivity.group_active_style.is_none()
        && interactivity.drag_over_styles.is_empty()
        && interactivity.group_drag_over_styles.is_empty()
}

/// uniform_list provides lazy rendering for a set of items that are of uniform height.
/// When rendered into a container with overflow-y: hidden and a fixed (or max) height,
/// uniform_list will only render the visible subset of items.
#[track_caller]
pub fn uniform_list<R>(
    id: impl Into<ElementId>,
    item_count: usize,
    f: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
) -> UniformList
where
    R: IntoElement,
{
    let id = id.into();
    let render_range =
        move |range: Range<usize>, window: &mut Window, cx: &mut App, out: &mut RowStorage| {
            let rendered = f(range, window, cx);
            if std::any::TypeId::of::<R::Element>() == std::any::TypeId::of::<Stateful<Div>>() {
                let is_non_empty_any = matches!(out, RowStorage::Any(items) if !items.is_empty());
                if !is_non_empty_any {
                    let divs = out.as_stateful_divs_mut();
                    divs.reserve(rendered.len());
                    for component in rendered {
                        let mut elem = Some(component.into_element());
                        if let Some(div) = (&mut elem as &mut dyn std::any::Any)
                            .downcast_mut::<Option<Stateful<Div>>>()
                            .and_then(Option::take)
                        {
                            divs.push(div);
                        }
                    }
                    return;
                }
            }
            let items = out.as_any_mut();
            items.reserve(rendered.len());
            for component in rendered {
                items.push(component.into_any_element());
            }
        };
    let render_items = RenderItems::Heap(Box::new(render_range));

    UniformList {
        item_count,
        item_to_measure_index: 0,
        render_items,
        decorations: Vec::new(),
        interactivity: PooledListInteractivity::new(id),
        scroll_handle: None,
        sizing_behavior: ListSizingBehavior::default(),
        horizontal_sizing_behavior: ListHorizontalSizingBehavior::default(),
    }
}

/// A list element for efficiently laying out and displaying a list of uniform-height elements.
pub struct UniformList {
    item_count: usize,
    item_to_measure_index: usize,
    render_items: RenderItems,
    decorations: Vec<Box<dyn UniformListDecoration>>,
    interactivity: PooledListInteractivity,
    scroll_handle: Option<UniformListScrollHandle>,
    sizing_behavior: ListSizingBehavior,
    horizontal_sizing_behavior: ListHorizontalSizingBehavior,
}

/// Frame state used by the [UniformList].
pub struct UniformListFrameState {
    items: RowStorage,
    direct_states: PooledDirectStates,
    plans: PooledPlans,
    cache_list_key: Option<u64>,
    decorations: SmallVec<[AnyElement; 2]>,
}

/// A handle for controlling the scroll position of a uniform list.
/// This should be stored in your view and passed to the uniform_list on each frame.
#[derive(Clone, Debug, Default)]
pub struct UniformListScrollHandle(pub Rc<RefCell<UniformListScrollState>>);

/// Where to place the element scrolled to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollStrategy {
    /// Place the element at the top of the list's viewport.
    Top,
    /// Attempt to place the element in the middle of the list's viewport.
    /// May not be possible if there's not enough list items above the item scrolled to:
    /// in this case, the element will be placed at the closest possible position.
    Center,
    /// Attempt to place the element at the bottom of the list's viewport.
    /// May not be possible if there's not enough list items above the item scrolled to:
    /// in this case, the element will be placed at the closest possible position.
    Bottom,
    /// If the element is not visible attempt to place it at:
    /// - The top of the list's viewport if the target element is above currently visible elements.
    /// - The bottom of the list's viewport if the target element is above currently visible elements.
    Nearest,
}

#[derive(Clone, Copy, Debug)]
#[allow(missing_docs)]
pub struct DeferredScrollToItem {
    /// The item index to scroll to
    pub item_index: usize,
    /// The scroll strategy to use
    pub strategy: ScrollStrategy,
    /// The offset in number of items
    pub offset: usize,
    pub scroll_strict: bool,
}

#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct UniformListScrollState {
    pub base_handle: ScrollHandle,
    pub deferred_scroll_to_item: Option<DeferredScrollToItem>,
    /// Size of the item, captured during last layout.
    pub last_item_size: Option<ItemSize>,
    /// Whether the list was vertically flipped during last layout.
    pub y_flipped: bool,
}

#[derive(Copy, Clone, Debug, Default)]
/// The size of the item and its contents.
pub struct ItemSize {
    /// The size of the item.
    pub item: Size<Pixels>,
    /// The size of the item's contents, which may be larger than the item itself,
    /// if the item was bounded by a parent element.
    pub contents: Size<Pixels>,
}

impl UniformListScrollHandle {
    /// Create a new scroll handle to bind to a uniform list.
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(UniformListScrollState {
            base_handle: ScrollHandle::new(),
            deferred_scroll_to_item: None,
            last_item_size: None,
            y_flipped: false,
        })))
    }

    /// Scroll the list so that the given item index is visible.
    ///
    /// This uses non-strict scrolling: if the item is already fully visible, no scrolling occurs.
    /// If the item is out of view, it scrolls the minimum amount to bring it into view according
    /// to the strategy.
    pub fn scroll_to_item(&self, ix: usize, strategy: ScrollStrategy) {
        crate::fast::dependencies::scroll_handle_changed(&self.0.borrow().base_handle);
        self.0.borrow_mut().deferred_scroll_to_item = Some(DeferredScrollToItem {
            item_index: ix,
            strategy,
            offset: 0,
            scroll_strict: false,
        });
    }

    /// Scroll the list so that the given item index is at scroll strategy position.
    ///
    /// This uses strict scrolling: the item will always be scrolled to match the strategy position,
    /// even if it's already visible. Use this when you need precise positioning.
    pub fn scroll_to_item_strict(&self, ix: usize, strategy: ScrollStrategy) {
        crate::fast::dependencies::scroll_handle_changed(&self.0.borrow().base_handle);
        self.0.borrow_mut().deferred_scroll_to_item = Some(DeferredScrollToItem {
            item_index: ix,
            strategy,
            offset: 0,
            scroll_strict: true,
        });
    }

    /// Scroll the list to the given item index with an offset in number of items.
    ///
    /// This uses non-strict scrolling: if the item is already visible within the offset region,
    /// no scrolling occurs.
    ///
    /// The offset parameter shrinks the effective viewport by the specified number of items
    /// from the corresponding edge, then applies the scroll strategy within that reduced viewport:
    /// - `ScrollStrategy::Top`: Shrinks from top, positions item at the new top
    /// - `ScrollStrategy::Center`: Shrinks from top, centers item in the reduced viewport
    /// - `ScrollStrategy::Bottom`: Shrinks from bottom, positions item at the new bottom
    pub fn scroll_to_item_with_offset(&self, ix: usize, strategy: ScrollStrategy, offset: usize) {
        crate::fast::dependencies::scroll_handle_changed(&self.0.borrow().base_handle);
        self.0.borrow_mut().deferred_scroll_to_item = Some(DeferredScrollToItem {
            item_index: ix,
            strategy,
            offset,
            scroll_strict: false,
        });
    }

    /// Scroll the list so that the given item index is at the exact scroll strategy position with an offset.
    ///
    /// This uses strict scrolling: the item will always be scrolled to match the strategy position,
    /// even if it's already visible.
    ///
    /// The offset parameter shrinks the effective viewport by the specified number of items
    /// from the corresponding edge, then applies the scroll strategy within that reduced viewport:
    /// - `ScrollStrategy::Top`: Shrinks from top, positions item at the new top
    /// - `ScrollStrategy::Center`: Shrinks from top, centers item in the reduced viewport
    /// - `ScrollStrategy::Bottom`: Shrinks from bottom, positions item at the new bottom
    pub fn scroll_to_item_strict_with_offset(
        &self,
        ix: usize,
        strategy: ScrollStrategy,
        offset: usize,
    ) {
        crate::fast::dependencies::scroll_handle_changed(&self.0.borrow().base_handle);
        self.0.borrow_mut().deferred_scroll_to_item = Some(DeferredScrollToItem {
            item_index: ix,
            strategy,
            offset,
            scroll_strict: true,
        });
    }

    /// Check if the list is flipped vertically.
    pub fn y_flipped(&self) -> bool {
        self.0.borrow().y_flipped
    }

    /// Get the index of the topmost visible child.
    #[cfg(any(test, feature = "test-support"))]
    pub fn logical_scroll_top_index(&self) -> usize {
        let this = self.0.borrow();
        this.deferred_scroll_to_item
            .as_ref()
            .map(|deferred| deferred.item_index)
            .unwrap_or_else(|| this.base_handle.logical_scroll_top().0)
    }

    /// Checks if the list can be scrolled vertically.
    pub fn is_scrollable(&self) -> bool {
        if let Some(size) = self.0.borrow().last_item_size {
            size.contents.height > size.item.height
        } else {
            false
        }
    }

    /// Whether the list is scrolled to the end, or `None` if the list is
    /// not scrollable.
    pub fn is_scrolled_to_end(&self) -> Option<bool> {
        let state = self.0.borrow();
        let max_offset = state.base_handle.max_offset();
        if max_offset.y <= px(0.) {
            return None;
        }
        let offset = state.base_handle.offset();
        Some(-offset.y >= max_offset.y)
    }

    /// Scroll to the bottom of the list.
    pub fn scroll_to_bottom(&self) {
        self.scroll_to_item(usize::MAX, ScrollStrategy::Bottom);
    }
}

impl Styled for UniformList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl Element for UniformList {
    type RequestLayoutState = UniformListFrameState;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        self.interactivity.element_id.clone()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let max_items = self.item_count;
        let item_size = match self.sizing_behavior {
            ListSizingBehavior::Infer => Some(crate::fast::layers::lists::measure_item(
                window,
                cx,
                global_id,
                |window, cx| self.measure_item(None, window, cx),
            )),
            ListSizingBehavior::Auto => {
                if self.scroll_handle.is_none() {
                    self.measure_item(None, window, cx);
                }
                None
            }
        };
        let layout_id = self.interactivity.request_layout(
            global_id,
            inspector_id,
            window,
            cx,
            |style, window, cx| match item_size {
                Some(item_size) => window.with_text_style(style.text_style().cloned(), |window| {
                    window.request_keyed_measured_layout(
                        style,
                        (item_size, max_items),
                        move |known_dimensions, available_space, _window, _cx| {
                            let desired_height = item_size.height * max_items;
                            let width =
                                known_dimensions
                                    .width
                                    .unwrap_or(match available_space.width {
                                        AvailableSpace::Definite(x) => x,
                                        AvailableSpace::MinContent | AvailableSpace::MaxContent => {
                                            item_size.width
                                        }
                                    });
                            let height = match available_space.height {
                                AvailableSpace::Definite(height) => desired_height.min(height),
                                AvailableSpace::MinContent | AvailableSpace::MaxContent => {
                                    desired_height
                                }
                            };
                            size(width, height)
                        },
                    )
                }),
                None => window.with_text_style(style.text_style().cloned(), |window| {
                    window.request_layout(style, None, cx)
                }),
            },
        );

        (
            layout_id,
            UniformListFrameState {
                items: RowStorage::Any(PooledItems(take_item_buffer())),
                direct_states: PooledDirectStates(take_direct_state_buffer()),
                plans: PooledPlans(take_plan_buffer()),
                cache_list_key: None,
                decorations: SmallVec::new(),
            },
        )
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame_state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        let rem_size = window.current_rem_size();
        let (border, padding) = if has_no_insets(&self.interactivity) {
            (Edges::default(), Edges::default())
        } else {
            let style = self
                .interactivity
                .compute_style(global_id, None, window, cx);
            (
                style.border_widths.to_pixels(rem_size),
                window.element_padding(),
            )
        };

        let padded_bounds = Bounds::from_corners(
            bounds.origin + point(border.left + padding.left, border.top + padding.top),
            bounds.bottom_right()
                - point(border.right + padding.right, border.bottom + padding.bottom),
        );

        let can_scroll_horizontally = matches!(
            self.horizontal_sizing_behavior,
            ListHorizontalSizingBehavior::Unconstrained
        );

        let shared_scroll_offset = self.interactivity.scroll_offset.clone().unwrap();
        let y_flipped = if let Some(scroll_handle) = &self.scroll_handle {
            scroll_handle.0.borrow().y_flipped
        } else {
            false
        };
        let has_deferred_scroll = self
            .scroll_handle
            .as_ref()
            .is_some_and(|handle| handle.0.borrow().deferred_scroll_to_item.is_some());
        let has_layer = global_id.is_some_and(|id| window.fast_layers.layers.contains_key(id));
        let measure_ix = if self.item_count > 0 {
            cmp::min(self.item_to_measure_index, self.item_count - 1)
        } else {
            0
        };

        let scale_factor = window.scale_factor();
        let scale_bits = scale_factor.to_bits();
        let mut prerendered: Option<(Range<usize>, Pixels)> = None;
        let longest_item_size = if !can_scroll_horizontally
            && !y_flipped
            && !has_deferred_scroll
            && !has_layer
            && self.item_count > 0
            && padded_bounds.size.height > Pixels::ZERO
            && let Some(gid) = global_id
            && let Some(hint_height) =
                lookup_height_hint(gid.hash.as_u64(), measure_ix, rem_size.0, scale_bits)
        {
            let mut offset = *shared_scroll_offset.borrow();
            let content_height = hint_height * self.item_count;
            let max_scroll_offset = padded_bounds.size.height - content_height;
            if offset.y < max_scroll_offset {
                offset.y = max_scroll_offset.min(Pixels::ZERO);
            }
            if offset.y > Pixels::ZERO {
                offset.y = Pixels::ZERO;
            }
            let snapped = crate::fast::layers::lists::snap_item_offset(window, offset);
            let scroll_top = -snapped.y.to_f64();
            let item_h = hint_height.to_f64();
            let first = ((scroll_top - padding.top.to_f64()) / item_h).floor() as usize;
            let last = ((scroll_top + padded_bounds.size.height.to_f64()) / item_h).ceil() as usize;
            let predicted = first..cmp::min(last, self.item_count);
            if predicted.contains(&measure_ix) {
                frame_state.items.clear();
                self.render_items
                    .call(predicted.clone(), window, cx, &mut frame_state.items);
                let rel = measure_ix - predicted.start;
                if let Some(actual_height) =
                    frame_state
                        .items
                        .fixed_height_at(rel, rem_size, scale_factor)
                {
                    if actual_height == hint_height {
                        prerendered = Some((predicted, actual_height));
                        size(padded_bounds.size.width, actual_height)
                    } else {
                        frame_state.items.clear();
                        store_height_hint(
                            gid.hash.as_u64(),
                            measure_ix,
                            rem_size.0,
                            scale_bits,
                            actual_height,
                        );
                        size(padded_bounds.size.width, actual_height)
                    }
                } else {
                    frame_state.items.clear();
                    let measured = crate::fast::layers::lists::measure_item(
                        window,
                        cx,
                        global_id,
                        |window, cx| self.measure_item(None, window, cx),
                    );
                    store_height_hint(
                        gid.hash.as_u64(),
                        measure_ix,
                        rem_size.0,
                        scale_bits,
                        measured.height,
                    );
                    measured
                }
            } else {
                let measured = crate::fast::layers::lists::measure_item(
                    window,
                    cx,
                    global_id,
                    |window, cx| self.measure_item(None, window, cx),
                );
                store_height_hint(
                    gid.hash.as_u64(),
                    measure_ix,
                    rem_size.0,
                    scale_bits,
                    measured.height,
                );
                measured
            }
        } else {
            let measured =
                crate::fast::layers::lists::measure_item(window, cx, global_id, |window, cx| {
                    self.measure_item(None, window, cx)
                });
            if let Some(gid) = global_id {
                store_height_hint(
                    gid.hash.as_u64(),
                    measure_ix,
                    rem_size.0,
                    scale_bits,
                    measured.height,
                );
            }
            measured
        };
        let content_width = if can_scroll_horizontally {
            padded_bounds.size.width.max(longest_item_size.width)
        } else {
            padded_bounds.size.width
        };
        let content_size = Size {
            width: content_width,
            height: longest_item_size.height * self.item_count,
        };

        let item_height = longest_item_size.height;
        let shared_scroll_to_item = self.scroll_handle.as_mut().and_then(|handle| {
            let mut handle = handle.0.borrow_mut();
            handle.last_item_size = Some(ItemSize {
                item: padded_bounds.size,
                contents: content_size,
            });
            handle.deferred_scroll_to_item.take()
        });

        self.interactivity.prepaint(
            global_id,
            inspector_id,
            bounds,
            content_size,
            window,
            cx,
            |_style, mut scroll_offset, hitbox, window, cx| {
                if self.item_count > 0 {
                    let content_height = item_height * self.item_count;

                    let is_scrolled_vertically = !scroll_offset.y.is_zero();
                    let max_scroll_offset = padded_bounds.size.height - content_height;

                    if is_scrolled_vertically && scroll_offset.y < max_scroll_offset {
                        shared_scroll_offset.borrow_mut().y = max_scroll_offset;
                        scroll_offset.y = max_scroll_offset;
                    }

                    let content_width = content_size.width + padding.left + padding.right;
                    let is_scrolled_horizontally =
                        can_scroll_horizontally && !scroll_offset.x.is_zero();
                    if is_scrolled_horizontally && content_width <= padded_bounds.size.width {
                        shared_scroll_offset.borrow_mut().x = Pixels::ZERO;
                        scroll_offset.x = Pixels::ZERO;
                    }

                    if let Some(DeferredScrollToItem {
                        mut item_index,
                        mut strategy,
                        offset,
                        scroll_strict,
                    }) = shared_scroll_to_item
                    {
                        if y_flipped {
                            item_index = self.item_count.saturating_sub(item_index + 1);
                        }
                        let list_height = padded_bounds.size.height;
                        let mut updated_scroll_offset = shared_scroll_offset.borrow_mut();
                        let item_top = item_height * item_index;
                        let item_bottom = item_top + item_height;
                        let scroll_top = -updated_scroll_offset.y;
                        let offset_pixels = item_height * offset;

                        let is_above = item_top < scroll_top + offset_pixels;
                        let is_below = item_bottom > scroll_top + list_height;

                        if scroll_strict || is_above || is_below {
                            if strategy == ScrollStrategy::Nearest {
                                if is_above {
                                    strategy = ScrollStrategy::Top;
                                } else if is_below {
                                    strategy = ScrollStrategy::Bottom;
                                }
                            }

                            let max_scroll_offset =
                                (content_height - list_height).max(Pixels::ZERO);
                            match strategy {
                                ScrollStrategy::Top => {
                                    updated_scroll_offset.y = -(item_top - offset_pixels)
                                        .clamp(Pixels::ZERO, max_scroll_offset);
                                }
                                ScrollStrategy::Center => {
                                    let item_center = item_top + item_height / 2.0;

                                    let viewport_height = list_height - offset_pixels;
                                    let viewport_center = offset_pixels + viewport_height / 2.0;
                                    let target_scroll_top = item_center - viewport_center;
                                    updated_scroll_offset.y =
                                        -target_scroll_top.clamp(Pixels::ZERO, max_scroll_offset);
                                }
                                ScrollStrategy::Bottom => {
                                    updated_scroll_offset.y = -(item_bottom - list_height)
                                        .clamp(Pixels::ZERO, max_scroll_offset);
                                }
                                ScrollStrategy::Nearest => {}
                            }
                        }
                        scroll_offset = *updated_scroll_offset
                    }

                    let scroll_offset =
                        crate::fast::layers::lists::snap_item_offset(window, scroll_offset);
                    let scroll_top = -scroll_offset.y.to_f64();
                    let item_height_f64 = item_height.to_f64();
                    let first_visible_element_ix =
                        ((scroll_top - padding.top.to_f64()) / item_height_f64).floor() as usize;
                    let last_visible_element_ix = ((scroll_top
                        + padded_bounds.size.height.to_f64())
                        / item_height_f64)
                        .ceil() as usize;

                    let visible_range = first_visible_element_ix
                        ..cmp::min(last_visible_element_ix, self.item_count);
                    let mut fast_rows = crate::fast::layers::lists::begin_uniform_list(
                        window,
                        cx,
                        global_id,
                        padded_bounds,
                        scroll_offset,
                        item_height,
                        self.item_count,
                        &visible_range,
                        y_flipped,
                    );
                    if self.decorations.is_empty()
                        && !y_flipped
                        && padded_bounds == window.content_mask().bounds
                        && padding.top == Pixels::ZERO
                        && let Some(layer) =
                            global_id.and_then(|id| window.fast_layers.layers.get_mut(id))
                    {
                        layer.rows.uniform = Some((item_height, self.item_count));
                        layer.rows.tracked = self.scroll_handle.is_some();
                    }

                    let use_prerendered = matches!(
                        (&prerendered, &fast_rows),
                        (Some((range, _)), _)
                            if *range == visible_range
                                && matches!(
                                    crate::fast::layers::lists::row_indices(
                                        &fast_rows,
                                        visible_range.clone()
                                    ),
                                    crate::fast::layers::lists::RowIndices::Visible(_)
                                )
                    );
                    if !use_prerendered {
                        frame_state.items.clear();
                        if y_flipped {
                            let flipped_range = self.item_count.saturating_sub(visible_range.end)
                                ..self.item_count.saturating_sub(visible_range.start);
                            self.render_items
                                .call(flipped_range, window, cx, &mut frame_state.items);
                            frame_state.items.reverse();
                        } else {
                            crate::fast::layers::lists::render_rows_into(
                                &mut fast_rows,
                                visible_range.clone(),
                                &mut frame_state.items,
                                window,
                                cx,
                                |range, out, window, cx| {
                                    self.render_items.call(range, window, cx, out)
                                },
                            );
                        }
                    }

                    let fast_indices =
                        crate::fast::layers::lists::row_indices(&fast_rows, visible_range.clone());
                    let content_mask = ContentMask { bounds };
                    let available_width = if can_scroll_horizontally {
                        padded_bounds.size.width + scroll_offset.x.abs()
                    } else {
                        padded_bounds.size.width
                    };
                    let available_space = size(
                        AvailableSpace::Definite(available_width),
                        AvailableSpace::Definite(item_height),
                    );
                    let cache_list_key = if !fast_rows.is_active()
                        && !crate::fast::layers::paint::inside_layer(window)
                        && crate::fast::layers::row_paint::is_cache_window_eligible(window, cx)
                    {
                        global_id.map(|id| id.hash.as_u64())
                    } else {
                        None
                    };
                    frame_state.cache_list_key = cache_list_key;
                    frame_state.plans.clear();
                    frame_state.direct_states.clear();
                    window.with_content_mask(Some(content_mask), |window| {
                        if let Some(list_key) = cache_list_key {
                            let font_generation = window.text_system().font_generation();
                            let frame_num = window.fast_layers.frame;
                            let text_style = crate::fast::text_style::text_style(window);
                            let list_idx = window.fast_layers.row_paint.prepare_list(
                                list_key,
                                scale_factor,
                                rem_size,
                                font_generation,
                                available_space,
                                text_style,
                                frame_num,
                            );
                            let viewport_clip = window.snapped_content_mask().bounds;
                            let vp_bounds = window.content_mask().bounds;
                            frame_state.plans.reserve(frame_state.items.len());
                            match &mut frame_state.items {
                                RowStorage::StatefulDivs(divs) => {
                                    frame_state.direct_states.reserve(divs.len());
                                    crate::fast::layout::laying_out_list_row(window, |window| {
                                        for (row_pos, (div, ix)) in
                                            divs.iter_mut().zip(fast_indices).enumerate()
                                        {
                                            let item_top = item_height_f64 * ix as f64 - scroll_top;
                                            let item_origin = padded_bounds.origin
                                                + point(scroll_offset.x, Pixels::from(item_top));

                                            let inspected =
                                                crate::fast::layers::row_paint::inspect_simple_div(
                                                    &mut div.element,
                                                )
                                                .map(|meta| {
                                                    let candidate = window
                                                        .fast_layers
                                                        .row_paint
                                                        .lookup_candidate_at(
                                                            list_idx,
                                                            &meta,
                                                            row_pos,
                                                            item_origin,
                                                            viewport_clip,
                                                            scale_factor,
                                                            frame_num,
                                                        );
                                                    let id_owned = meta.id.clone();
                                                    let corner_radii = if candidate.is_none() {
                                                        Some(meta.corner_radii.clone())
                                                    } else {
                                                        None
                                                    };
                                                    (id_owned, meta.bg, candidate, corner_radii)
                                                });

                                            if let Some((id_owned, bg, candidate, mut corner_radii)) =
                                                inspected
                                            {
                                                let (nc0, nr0, sw0, cw0, mk0, mr0, mp0) = {
                                                    let s = &window
                                                        .layout_engine
                                                        .as_ref()
                                                        .unwrap()
                                                        .retention
                                                        .stats;
                                                    (
                                                        s.nodes_created,
                                                        s.nodes_reused,
                                                        s.style_writes,
                                                        s.children_writes,
                                                        s.measurements_kept,
                                                        s.measure_rebinds,
                                                        s.measurements_replayed,
                                                    )
                                                };
                                                let fast_layout_key =
                                                    crate::fast::layout_key::push_layout_key(
                                                        window,
                                                        Some(&id_owned),
                                                    );
                                                window.element_id_stack.push(id_owned);
                                                let (layout_id, div_state) =
                                                    div.element
                                                        .request_layout(None, None, window, cx);
                                                let id_owned =
                                                    window.element_id_stack.pop().unwrap();
                                                crate::fast::layout_key::pop_layout_key(window);

                                                if let Some((slot, can_skip_prepaint)) = candidate {
                                                    let exact_hit = {
                                                        let s = &window
                                                            .layout_engine
                                                            .as_ref()
                                                            .unwrap()
                                                            .retention
                                                            .stats;
                                                        s.nodes_created == nc0
                                                            && s.nodes_reused - nr0 == 2
                                                            && s.style_writes == sw0
                                                            && s.children_writes == cw0
                                                            && s.measurements_kept - mk0 == 1
                                                            && s.measure_rebinds == mr0
                                                            && s.measurements_replayed == mp0
                                                    };
                                                    if exact_hit {
                                                        if can_skip_prepaint {
                                                            frame_state.plans.push(
                                                                crate::fast::layers::row_paint::RowPaintPlan::Replay {
                                                                    slot,
                                                                    origin: item_origin,
                                                                    bg,
                                                                    prepainted: false,
                                                                },
                                                            );
                                                            frame_state
                                                                .direct_states
                                                                .push(DirectRowState::Skipped);
                                                            continue;
                                                        }
                                                        let pre_idx = window.prepaint_index();
                                                        let uncarried0 =
                                                            window.fast_layers.row_paint.uncarried_count;
                                                        let direct = prepaint_direct_div(
                                                            &mut div.element,
                                                            id_owned,
                                                            fast_layout_key,
                                                            layout_id,
                                                            div_state,
                                                            item_origin,
                                                            window,
                                                            cx,
                                                        );
                                                        let post_idx = window.prepaint_index();
                                                        let uncarried1 =
                                                            window.fast_layers.row_paint.uncarried_count;
                                                        frame_state
                                                            .direct_states
                                                            .push(DirectRowState::Direct(direct));
                                                        if uncarried1 == uncarried0
                                                            && post_idx.hitboxes_index
                                                                == pre_idx.hitboxes_index
                                                            && post_idx.tooltips_index
                                                                == pre_idx.tooltips_index
                                                            && post_idx.deferred_draws_index
                                                                == pre_idx.deferred_draws_index
                                                            && inert_dispatch_nodes(
                                                                window,
                                                                pre_idx.dispatch_tree_index,
                                                                post_idx.dispatch_tree_index,
                                                            )
                                                        {
                                                            frame_state.plans.push(
                                                                crate::fast::layers::row_paint::RowPaintPlan::Replay {
                                                                    slot,
                                                                    origin: item_origin,
                                                                    bg,
                                                                    prepainted: true,
                                                                },
                                                            );
                                                        } else {
                                                            frame_state.plans.push(
                                                                crate::fast::layers::row_paint::RowPaintPlan::Normal,
                                                            );
                                                        }
                                                        continue;
                                                    }
                                                    corner_radii = Some(
                                                        div.element
                                                            .interactivity()
                                                            .base_style
                                                            .corner_radii
                                                            .clone(),
                                                    );
                                                }
                                                window.compute_layout(
                                                    layout_id,
                                                    available_space,
                                                    cx,
                                                );
                                                let two_nodes = {
                                                    let s = &window
                                                        .layout_engine
                                                        .as_ref()
                                                        .unwrap()
                                                        .retention
                                                        .stats;
                                                    (s.nodes_created - nc0)
                                                        + (s.nodes_reused - nr0)
                                                        == 2
                                                };
                                                let pre_idx = window.prepaint_index();
                                                let uncarried0 =
                                                    window.fast_layers.row_paint.uncarried_count;
                                                let direct = prepaint_direct_div(
                                                    &mut div.element,
                                                    id_owned,
                                                    fast_layout_key,
                                                    layout_id,
                                                    div_state,
                                                    item_origin,
                                                    window,
                                                    cx,
                                                );
                                                let post_idx = window.prepaint_index();
                                                let uncarried1 =
                                                    window.fast_layers.row_paint.uncarried_count;
                                                let rec_id = direct.id.clone();
                                                frame_state
                                                    .direct_states
                                                    .push(DirectRowState::Direct(direct));
                                                if two_nodes
                                                    && uncarried1 == uncarried0
                                                    && post_idx.hitboxes_index
                                                        == pre_idx.hitboxes_index
                                                    && post_idx.tooltips_index
                                                        == pre_idx.tooltips_index
                                                    && post_idx.deferred_draws_index
                                                        == pre_idx.deferred_draws_index
                                                    && inert_dispatch_nodes(
                                                        window,
                                                        pre_idx.dispatch_tree_index,
                                                        post_idx.dispatch_tree_index,
                                                    )
                                                    && let Some(corner_radii) = corner_radii
                                                {
                                                    let fully_contained =
                                                        item_origin.x >= vp_bounds.origin.x
                                                            && item_origin.y >= vp_bounds.origin.y
                                                            && item_origin.x + available_width
                                                                <= vp_bounds.bottom_right().x
                                                            && item_origin.y + item_height
                                                                <= vp_bounds.bottom_right().y;
                                                    frame_state.plans.push(
                                                        crate::fast::layers::row_paint::RowPaintPlan::Record {
                                                            id: rec_id,
                                                            origin: item_origin,
                                                            clip: viewport_clip,
                                                            fully_contained,
                                                            corner_radii,
                                                            has_quad: bg.is_some(),
                                                        },
                                                    );
                                                } else {
                                                    frame_state.plans.push(
                                                        crate::fast::layers::row_paint::RowPaintPlan::Normal,
                                                    );
                                                }
                                            } else {
                                                let moved = std::mem::replace(
                                                    div,
                                                    Stateful {
                                                        element: super::div(),
                                                    },
                                                );
                                                let mut any = moved.into_any_element();
                                                crate::fast::layout_key::layout_as_list_item(
                                                    &mut any,
                                                    ix,
                                                    available_space,
                                                    window,
                                                    cx,
                                                );
                                                any.prepaint_at(item_origin, window, cx);
                                                frame_state
                                                    .direct_states
                                                    .push(DirectRowState::Any(any));
                                                frame_state.plans.push(
                                                    crate::fast::layers::row_paint::RowPaintPlan::Normal,
                                                );
                                            }
                                        }
                                    });
                                }
                                RowStorage::Any(items) => {
                                    for (row_pos, (item, ix)) in
                                        items.iter_mut().zip(fast_indices).enumerate()
                                    {
                                        let item_top = item_height_f64 * ix as f64 - scroll_top;
                                        let item_origin = padded_bounds.origin
                                            + point(scroll_offset.x, Pixels::from(item_top));

                                        let inspected =
                                            crate::fast::layers::row_paint::with_simple_row(
                                                item,
                                                |meta| {
                                                    let candidate = window
                                                        .fast_layers
                                                        .row_paint
                                                        .lookup_candidate_at(
                                                            list_idx,
                                                            &meta,
                                                            row_pos,
                                                            item_origin,
                                                            viewport_clip,
                                                            scale_factor,
                                                            frame_num,
                                                        );
                                                    if let Some((slot, can_skip_prepaint)) =
                                                        candidate
                                                    {
                                                        (
                                                            meta.bg,
                                                            Some((slot, can_skip_prepaint)),
                                                            None,
                                                        )
                                                    } else {
                                                        (
                                                            meta.bg,
                                                            None,
                                                            Some((
                                                                meta.id.clone(),
                                                                meta.corner_radii.clone(),
                                                            )),
                                                        )
                                                    }
                                                },
                                            );

                                        if let Some((bg, candidate, mut record_info)) = inspected {
                                            let (nc0, nr0, sw0, cw0, mk0, mr0, mp0) = {
                                                let s = &window
                                                    .layout_engine
                                                    .as_ref()
                                                    .unwrap()
                                                    .retention
                                                    .stats;
                                                (
                                                    s.nodes_created,
                                                    s.nodes_reused,
                                                    s.style_writes,
                                                    s.children_writes,
                                                    s.measurements_kept,
                                                    s.measure_rebinds,
                                                    s.measurements_replayed,
                                                )
                                            };
                                            if let Some((slot, can_skip_prepaint)) = candidate {
                                                crate::fast::layout::laying_out_list_row(
                                                    window,
                                                    |window| {
                                                        item.request_layout(window, cx);
                                                    },
                                                );
                                                let exact_hit = {
                                                    let s = &window
                                                        .layout_engine
                                                        .as_ref()
                                                        .unwrap()
                                                        .retention
                                                        .stats;
                                                    s.nodes_created == nc0
                                                        && s.nodes_reused - nr0 == 2
                                                        && s.style_writes == sw0
                                                        && s.children_writes == cw0
                                                        && s.measurements_kept - mk0 == 1
                                                        && s.measure_rebinds == mr0
                                                        && s.measurements_replayed == mp0
                                                };
                                                if exact_hit {
                                                    if can_skip_prepaint {
                                                        frame_state.plans.push(
                                                            crate::fast::layers::row_paint::RowPaintPlan::Replay {
                                                                slot,
                                                                origin: item_origin,
                                                                bg,
                                                                prepainted: false,
                                                            },
                                                        );
                                                        continue;
                                                    }
                                                    let pre_idx = window.prepaint_index();
                                                    let uncarried0 =
                                                        window.fast_layers.row_paint.uncarried_count;
                                                    item.prepaint_at(item_origin, window, cx);
                                                    let post_idx = window.prepaint_index();
                                                    let uncarried1 =
                                                        window.fast_layers.row_paint.uncarried_count;
                                                    if uncarried1 == uncarried0
                                                        && post_idx.hitboxes_index
                                                            == pre_idx.hitboxes_index
                                                        && post_idx.tooltips_index
                                                            == pre_idx.tooltips_index
                                                        && post_idx.deferred_draws_index
                                                            == pre_idx.deferred_draws_index
                                                        && inert_dispatch_nodes(
                                                            window,
                                                            pre_idx.dispatch_tree_index,
                                                            post_idx.dispatch_tree_index,
                                                        )
                                                    {
                                                        frame_state.plans.push(
                                                            crate::fast::layers::row_paint::RowPaintPlan::Replay {
                                                                slot,
                                                                origin: item_origin,
                                                                bg,
                                                                prepainted: true,
                                                            },
                                                        );
                                                    } else {
                                                        frame_state.plans.push(
                                                            crate::fast::layers::row_paint::RowPaintPlan::Normal,
                                                        );
                                                    }
                                                    continue;
                                                }
                                                if let Some(info) =
                                                    crate::fast::layers::row_paint::with_simple_row(
                                                        item,
                                                        |meta| {
                                                            (
                                                                meta.id.clone(),
                                                                meta.corner_radii.clone(),
                                                            )
                                                        },
                                                    )
                                                {
                                                    record_info = Some(info);
                                                }
                                                crate::fast::layout::laying_out_list_row(
                                                    window,
                                                    |window| {
                                                        item.layout_as_root(
                                                            available_space,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                );
                                            } else {
                                                crate::fast::layout_key::layout_as_list_item(
                                                    item,
                                                    ix,
                                                    available_space,
                                                    window,
                                                    cx,
                                                );
                                            }
                                            let two_nodes = {
                                                let s = &window
                                                    .layout_engine
                                                    .as_ref()
                                                    .unwrap()
                                                    .retention
                                                    .stats;
                                                (s.nodes_created - nc0) + (s.nodes_reused - nr0)
                                                    == 2
                                            };
                                            let pre_idx = window.prepaint_index();
                                            let uncarried0 =
                                                window.fast_layers.row_paint.uncarried_count;
                                            item.prepaint_at(item_origin, window, cx);
                                            let post_idx = window.prepaint_index();
                                            let uncarried1 =
                                                window.fast_layers.row_paint.uncarried_count;
                                            if two_nodes
                                                && uncarried1 == uncarried0
                                                && post_idx.hitboxes_index == pre_idx.hitboxes_index
                                                && post_idx.tooltips_index == pre_idx.tooltips_index
                                                && post_idx.deferred_draws_index
                                                    == pre_idx.deferred_draws_index
                                                && inert_dispatch_nodes(
                                                    window,
                                                    pre_idx.dispatch_tree_index,
                                                    post_idx.dispatch_tree_index,
                                                )
                                                && let Some((id, corner_radii)) = record_info
                                            {
                                                let fully_contained =
                                                    item_origin.x >= vp_bounds.origin.x
                                                        && item_origin.y >= vp_bounds.origin.y
                                                        && item_origin.x + available_width
                                                            <= vp_bounds.bottom_right().x
                                                        && item_origin.y + item_height
                                                            <= vp_bounds.bottom_right().y;
                                                frame_state.plans.push(
                                                    crate::fast::layers::row_paint::RowPaintPlan::Record {
                                                        id,
                                                        origin: item_origin,
                                                        clip: viewport_clip,
                                                        fully_contained,
                                                        corner_radii,
                                                        has_quad: bg.is_some(),
                                                    },
                                                );
                                            } else {
                                                frame_state.plans.push(
                                                    crate::fast::layers::row_paint::RowPaintPlan::Normal,
                                                );
                                            }
                                        } else {
                                            crate::fast::layout_key::layout_as_list_item(
                                                item,
                                                ix,
                                                available_space,
                                                window,
                                                cx,
                                            );
                                            item.prepaint_at(item_origin, window, cx);
                                            frame_state.plans.push(
                                                crate::fast::layers::row_paint::RowPaintPlan::Normal,
                                            );
                                        }
                                    }
                                }
                            }
                        } else {
                            let items = frame_state.items.as_any_mut();
                            for (item, ix) in items.iter_mut().zip(fast_indices) {
                                let item_top = item_height_f64 * ix as f64 - scroll_top;
                                let item_origin = padded_bounds.origin
                                    + point(scroll_offset.x, Pixels::from(item_top));

                                crate::fast::layout_key::layout_as_list_item(
                                    item,
                                    ix,
                                    available_space,
                                    window,
                                    cx,
                                );
                                crate::fast::layers::lists::prepaint_row(
                                    window,
                                    cx,
                                    ix,
                                    |window, cx| item.prepaint_at(item_origin, window, cx),
                                );
                            }
                        }
                        crate::fast::layers::lists::end_rows(window, cx, global_id, fast_rows);

                        let bounds =
                            Bounds::new(padded_bounds.origin + scroll_offset, padded_bounds.size);
                        for decoration in &self.decorations {
                            let mut decoration = decoration.as_ref().compute(
                                visible_range.clone(),
                                bounds,
                                scroll_offset,
                                item_height,
                                self.item_count,
                                window,
                                cx,
                            );
                            let available_space = size(
                                AvailableSpace::Definite(bounds.size.width),
                                AvailableSpace::Definite(bounds.size.height),
                            );
                            decoration.layout_as_root(available_space, window, cx);
                            decoration.prepaint_at(bounds.origin, window, cx);
                            frame_state.decorations.push(decoration);
                        }
                    });
                }

                hitbox
            },
        )
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<crate::Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.interactivity.paint(
            global_id,
            inspector_id,
            bounds,
            hitbox.as_ref(),
            window,
            cx,
            |_, window, cx| {
                if let Some(list_key) = request_layout.cache_list_key
                    && request_layout.plans.len() == request_layout.items.len()
                    && !request_layout.plans.is_empty()
                {
                    let clip = window.snapped_content_mask().bounds;
                    let scale_factor = window.scale_factor();
                    let opacity = window.element_opacity();
                    let frame_num = window.fast_layers.frame;
                    let can_record =
                        crate::fast::layers::row_paint::is_cache_window_eligible(window, cx);
                    let paint_row_at = |items: &mut RowStorage,
                                        direct_states: &mut [DirectRowState],
                                        k: usize,
                                        window: &mut Window,
                                        cx: &mut App| {
                        match items {
                            RowStorage::Any(items) => items[k].paint(window, cx),
                            RowStorage::StatefulDivs(divs) => match &mut direct_states[k] {
                                DirectRowState::Direct(state) => {
                                    paint_direct_div(&mut divs[k].element, state, window, cx);
                                }
                                DirectRowState::Any(any) => any.paint(window, cx),
                                DirectRowState::Skipped => {}
                            },
                        }
                    };
                    let mut idx = 0usize;
                    let len = request_layout.plans.len();
                    while idx < len {
                        if matches!(
                            request_layout.plans[idx],
                            crate::fast::layers::row_paint::RowPaintPlan::Replay { .. }
                        ) {
                            let start = idx;
                            idx += 1;
                            while idx < len
                                && matches!(
                                    request_layout.plans[idx],
                                    crate::fast::layers::row_paint::RowPaintPlan::Replay { .. }
                                )
                            {
                                idx += 1;
                            }
                            let can_steal = idx == len
                                && request_layout.decorations.is_empty()
                                && window.rendered_frame.retained.records.len() == 1
                                && window.next_frame.retained.records.len() == 1
                                && window.next_frame.retained.open.is_empty()
                                && window.next_frame.deferred_draws.is_empty()
                                && window.rendered_frame.deferred_draws.is_empty()
                                && window.next_frame.tooltip_requests.is_empty()
                                && window.rendered_frame.tooltip_requests.is_empty()
                                && window.next_frame.scene.fast_rounded_clip.scopes.is_empty();
                            let steal_prev = can_steal.then_some(&mut window.rendered_frame.scene);
                            if !window.fast_layers.row_paint.replay_fast_run(
                                list_key,
                                &request_layout.plans[start..idx],
                                start,
                                clip,
                                scale_factor,
                                opacity,
                                frame_num,
                                &mut window.next_frame.scene,
                                steal_prev,
                            ) {
                                for k in start..idx {
                                    if let crate::fast::layers::row_paint::RowPaintPlan::Replay {
                                        slot,
                                        origin,
                                        bg,
                                        prepainted,
                                    } = request_layout.plans[k]
                                        && !window.fast_layers.row_paint.replay_into_scene(
                                            list_key,
                                            slot,
                                            origin,
                                            bg,
                                            clip,
                                            scale_factor,
                                            opacity,
                                            frame_num,
                                            &mut window.next_frame.scene,
                                        )
                                        && prepainted
                                    {
                                        paint_row_at(
                                            &mut request_layout.items,
                                            &mut request_layout.direct_states,
                                            k,
                                            window,
                                            cx,
                                        );
                                    }
                                }
                            }
                            continue;
                        }
                        let plan = std::mem::replace(
                            &mut request_layout.plans[idx],
                            crate::fast::layers::row_paint::RowPaintPlan::Normal,
                        );
                        match plan {
                            crate::fast::layers::row_paint::RowPaintPlan::Record {
                                id,
                                origin,
                                clip: rec_clip,
                                fully_contained,
                                corner_radii,
                                has_quad,
                            } => {
                                if can_record {
                                    let p0 = window.paint_index();
                                    let a0 = window.next_frame.scene.animations.len();
                                    paint_row_at(
                                        &mut request_layout.items,
                                        &mut request_layout.direct_states,
                                        idx,
                                        window,
                                        cx,
                                    );
                                    let p1 = window.paint_index();
                                    let a1 = window.next_frame.scene.animations.len();
                                    #[cfg(any(test, feature = "test-support"))]
                                    let debug_clean =
                                        p1.debug_bounds_index == p0.debug_bounds_index;
                                    #[cfg(not(any(test, feature = "test-support")))]
                                    let debug_clean = true;
                                    if debug_clean
                                        && p1.mouse_listeners_index == p0.mouse_listeners_index
                                        && p1.input_handlers_index == p0.input_handlers_index
                                        && p1.cursor_styles_index == p0.cursor_styles_index
                                        && p1.tab_handle_index == p0.tab_handle_index
                                        && p1.fast.window_control_hitboxes
                                            == p0.fast.window_control_hitboxes
                                        && a1 == a0
                                    {
                                        let ops = &window.next_frame.scene.paint_operations
                                            [p0.scene_index..p1.scene_index];
                                        window.fast_layers.row_paint.record_from_scene(
                                            list_key,
                                            id,
                                            origin,
                                            rec_clip,
                                            fully_contained,
                                            corner_radii,
                                            has_quad,
                                            frame_num,
                                            ops,
                                        );
                                    }
                                } else {
                                    paint_row_at(
                                        &mut request_layout.items,
                                        &mut request_layout.direct_states,
                                        idx,
                                        window,
                                        cx,
                                    );
                                }
                            }
                            _ => {
                                paint_row_at(
                                    &mut request_layout.items,
                                    &mut request_layout.direct_states,
                                    idx,
                                    window,
                                    cx,
                                );
                            }
                        }
                        idx += 1;
                    }
                    request_layout.plans.clear();
                } else {
                    crate::fast::layers::lists::begin_paint_rows(window, cx, global_id);
                    for item in request_layout.items.as_any_mut().iter_mut() {
                        crate::fast::layers::lists::paint_row(window, cx, None, |window, cx| {
                            item.paint(window, cx)
                        });
                    }
                    crate::fast::layers::lists::end_paint_rows(window, cx, global_id);
                }
                for decoration in &mut request_layout.decorations {
                    decoration.paint(window, cx);
                }
            },
        );
    }
}

/// A decoration for a [`UniformList`]. This can be used for various things,
/// such as rendering indent guides, or other visual effects.
pub trait UniformListDecoration {
    /// Compute the decoration element, given the visible range of list items,
    /// the bounds of the list, and the height of each item.
    fn compute(
        &self,
        visible_range: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        item_height: Pixels,
        item_count: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
}

impl<T: UniformListDecoration + 'static> UniformListDecoration for Entity<T> {
    fn compute(
        &self,
        visible_range: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        item_height: Pixels,
        item_count: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.update(cx, |inner, cx| {
            inner.compute(
                visible_range,
                bounds,
                scroll_offset,
                item_height,
                item_count,
                window,
                cx,
            )
        })
    }
}

impl UniformList {
    /// Selects a specific list item for measurement.
    pub fn with_width_from_item(mut self, item_index: Option<usize>) -> Self {
        self.item_to_measure_index = item_index.unwrap_or(0);
        self
    }

    /// Sets the sizing behavior, similar to the `List` element.
    pub fn with_sizing_behavior(mut self, behavior: ListSizingBehavior) -> Self {
        self.sizing_behavior = behavior;
        self
    }

    /// Sets the horizontal sizing behavior, controlling the way list items laid out horizontally.
    /// With [`ListHorizontalSizingBehavior::Unconstrained`] behavior, every item and the list itself will
    /// have the size of the widest item and lay out pushing the `end_slot` to the right end.
    pub fn with_horizontal_sizing_behavior(
        mut self,
        behavior: ListHorizontalSizingBehavior,
    ) -> Self {
        self.horizontal_sizing_behavior = behavior;
        match behavior {
            ListHorizontalSizingBehavior::FitList => {
                self.interactivity.base_style.overflow.x = None;
            }
            ListHorizontalSizingBehavior::Unconstrained => {
                self.interactivity.base_style.overflow.x = Some(Overflow::Scroll);
            }
        }
        self
    }

    /// Adds a decoration element to the list.
    pub fn with_decoration(mut self, decoration: impl UniformListDecoration + 'static) -> Self {
        self.decorations.push(Box::new(decoration));
        self
    }

    fn measure_item(
        &self,
        list_width: Option<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Size<Pixels> {
        if self.item_count == 0 {
            return Size::default();
        }

        let item_ix = cmp::min(self.item_to_measure_index, self.item_count - 1);
        let mut items = RowStorage::Any(PooledItems(take_item_buffer()));
        self.render_items
            .call(item_ix..item_ix + 1, window, cx, &mut items);
        let Some(mut item_to_measure) = items.pop_any() else {
            return Size::default();
        };
        let available_space = size(
            list_width.map_or(AvailableSpace::MaxContent, |width| {
                AvailableSpace::Definite(width)
            }),
            AvailableSpace::MinContent,
        );
        let measure_scope = window
            .element_id_stack
            .hash()
            .as_u64()
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ 0x6c62_272e_07bb_0142;
        let enclosing = crate::fast::layout_key::enter_prepaint_scope(window, measure_scope);
        let measured = item_to_measure.layout_as_root(available_space, window, cx);
        crate::fast::layout_key::exit_prepaint_scope(window, enclosing);
        measured
    }

    /// Track and render scroll state of this list with reference to the given scroll handle.
    pub fn track_scroll(mut self, handle: &UniformListScrollHandle) -> Self {
        self.interactivity.tracked_scroll_handle = Some(handle.0.borrow().base_handle.clone());
        self.scroll_handle = Some(handle.clone());
        self
    }

    /// Sets whether the list is flipped vertically, such that item 0 appears at the bottom.
    pub fn y_flipped(self, y_flipped: bool) -> Self {
        if let Some(ref scroll_handle) = self.scroll_handle {
            let mut scroll_state = scroll_handle.0.borrow_mut();
            let base_handle = &scroll_state.base_handle;
            let offset = base_handle.offset();
            match scroll_state.last_item_size {
                Some(last_size) if scroll_state.y_flipped != y_flipped => {
                    let new_y_offset =
                        -(offset.y + last_size.contents.height - last_size.item.height);
                    base_handle.set_offset(point(offset.x, new_y_offset));
                    scroll_state.y_flipped = y_flipped;
                }
                // Handle case where list is initially flipped.
                None if y_flipped => {
                    base_handle.set_offset(point(offset.x, Pixels::MIN));
                    scroll_state.y_flipped = y_flipped;
                }
                _ => {}
            }
        }
        self
    }
}

impl InteractiveElement for UniformList {
    fn interactivity(&mut self) -> &mut crate::Interactivity {
        &mut self.interactivity
    }
}

#[cfg(test)]
mod test {
    use crate::TestAppContext;

    #[gpui::test]
    fn test_scroll_strategy_nearest(cx: &mut TestAppContext) {
        use crate::{
            Context, FocusHandle, ScrollStrategy, UniformListScrollHandle, Window, div, prelude::*,
            px, uniform_list,
        };
        use std::ops::Range;

        actions!(example, [SelectNext, SelectPrev]);

        struct TestView {
            index: usize,
            length: usize,
            scroll_handle: UniformListScrollHandle,
            focus_handle: FocusHandle,
            visible_range: Range<usize>,
        }

        impl TestView {
            pub fn select_next(
                &mut self,
                _: &SelectNext,
                window: &mut Window,
                _: &mut Context<Self>,
            ) {
                if self.index + 1 == self.length {
                    self.index = 0
                } else {
                    self.index += 1;
                }
                self.scroll_handle
                    .scroll_to_item(self.index, ScrollStrategy::Nearest);
                window.refresh();
            }

            pub fn select_previous(
                &mut self,
                _: &SelectPrev,
                window: &mut Window,
                _: &mut Context<Self>,
            ) {
                if self.index == 0 {
                    self.index = self.length - 1
                } else {
                    self.index -= 1;
                }
                self.scroll_handle
                    .scroll_to_item(self.index, ScrollStrategy::Nearest);
                window.refresh();
            }
        }

        impl Render for TestView {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .id("list-example")
                    .track_focus(&self.focus_handle)
                    .on_action(cx.listener(Self::select_next))
                    .on_action(cx.listener(Self::select_previous))
                    .size_full()
                    .child(
                        uniform_list(
                            "entries",
                            self.length,
                            cx.processor(|this, range: Range<usize>, _window, _cx| {
                                this.visible_range = range.clone();
                                range
                                    .map(|ix| div().id(ix).h(px(20.0)).child(format!("Item {ix}")))
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.scroll_handle)
                        .h(px(200.0)),
                    )
            }
        }

        let (view, cx) = cx.add_window_view(|window, cx| {
            let focus_handle = cx.focus_handle();
            window.focus(&focus_handle, cx);
            TestView {
                scroll_handle: UniformListScrollHandle::new(),
                index: 0,
                focus_handle,
                length: 47,
                visible_range: 0..0,
            }
        });

        // 10 out of 47 items are visible

        // First 9 times selecting next item does not scroll
        for ix in 1..10 {
            cx.dispatch_action(SelectNext);
            view.read_with(cx, |view, _| {
                assert_eq!(view.index, ix);
                assert_eq!(view.visible_range, 0..10);
            })
        }

        // Now each time the list scrolls down by 1
        for ix in 10..47 {
            cx.dispatch_action(SelectNext);
            view.read_with(cx, |view, _| {
                assert_eq!(view.index, ix);
                assert_eq!(view.visible_range, ix - 9..ix + 1);
            })
        }

        // After the last item we move back to the start
        cx.dispatch_action(SelectNext);
        view.read_with(cx, |view, _| {
            assert_eq!(view.index, 0);
            assert_eq!(view.visible_range, 0..10);
        });

        // Return to the last element
        cx.dispatch_action(SelectPrev);
        view.read_with(cx, |view, _| {
            assert_eq!(view.index, 46);
            assert_eq!(view.visible_range, 37..47);
        });

        // First 9 times selecting previous does not scroll
        for ix in (37..46).rev() {
            cx.dispatch_action(SelectPrev);
            view.read_with(cx, |view, _| {
                assert_eq!(view.index, ix);
                assert_eq!(view.visible_range, 37..47);
            })
        }

        // Now each time the list scrolls up by 1
        for ix in (0..37).rev() {
            cx.dispatch_action(SelectPrev);
            view.read_with(cx, |view, _| {
                assert_eq!(view.index, ix);
                assert_eq!(view.visible_range, ix..ix + 10);
            })
        }
    }

    #[gpui::test]
    fn test_item_positions_far_down_long_list(cx: &mut TestAppContext) {
        use crate::{
            Bounds, Context, Pixels, UniformListScrollHandle, Window, canvas, point, prelude::*,
            px, uniform_list,
        };
        use std::{cell::RefCell, ops::Range, rc::Rc};

        struct TestView {
            scroll_handle: UniformListScrollHandle,
            item_bounds: Rc<RefCell<Vec<(usize, Bounds<Pixels>)>>>,
        }

        impl Render for TestView {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let item_bounds = self.item_bounds.clone();
                uniform_list(
                    "entries",
                    10_000_000,
                    cx.processor(move |_, range: Range<usize>, _window, _cx| {
                        range
                            .map(|ix| {
                                let item_bounds = item_bounds.clone();
                                canvas(
                                    move |bounds, _, _| item_bounds.borrow_mut().push((ix, bounds)),
                                    |_, _, _, _| {},
                                )
                                .w_full()
                                .h(px(24.0))
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.scroll_handle)
                .h(px(200.0))
            }
        }

        let item_bounds = Rc::new(RefCell::new(Vec::new()));
        let (view, cx) = cx.add_window_view(|_, _| TestView {
            scroll_handle: UniformListScrollHandle::new(),
            item_bounds: item_bounds.clone(),
        });

        // Past 2^27px, f32 can only represent multiples of 16px. This offset is 16px into item
        // 9_000_002, and the items must still be laid out 24px apart from that point.
        item_bounds.borrow_mut().clear();
        view.update(cx, |view, cx| {
            view.scroll_handle
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.0), px(-216_000_064.0)));
            cx.notify();
        });
        cx.run_until_parked();

        let item_tops = item_bounds
            .borrow()
            .iter()
            .map(|(ix, bounds)| (*ix, bounds.origin.y))
            .collect::<Vec<_>>();
        let expected_tops = (9_000_002..9_000_011)
            .map(|ix| (ix, px(-16.0 + 24.0 * (ix - 9_000_002) as f32)))
            .collect::<Vec<_>>();
        assert_eq!(item_tops, expected_tops);
    }
}
