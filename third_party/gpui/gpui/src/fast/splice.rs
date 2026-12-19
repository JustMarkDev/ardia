//! Drawing a view again from last frame around the views nested in it that
//! have to be built again.
//!
//! Notifying a view marks every view around it dirty, because they have to be
//! walked to reach it. Upstream builds them all again; a retained view that is
//! dirty only because something nested in it is — it was not notified, and
//! nothing it read itself changed — is instead drawn again from last frame,
//! stretch by stretch, with the nested views that changed built again in the
//! gaps where they were drawn:
//!
//! - its layout is last frame's, and each nested view that changed is laid
//!   out again at its own nodes. If one of them asks for another layout — a
//!   node created, a style or a child list rewritten, a measurement that no
//!   longer stands — the view around it is built after all, as before;
//! - its prepaint and paint are copied from last frame up to where each
//!   nested view began, the nested view is prepainted and painted where it
//!   was, with what it inherited there, and the copy goes on after it.
//!
//! A nested view can be built on its own only if it can be rendered without
//! the view around it: [`RebuildHandle`] holds it as an [`AnyView`] when it
//! was placed as an entity or an `AnyView`, and [`Rebuild`] what it inherited.

use crate::fast::dependencies::{RenderDependencies, StateVersion};
use crate::fast::layers::invalidate::{OffsetReads, offset_read_changed};
use crate::fast::retained::{EnclosingRetained, OpenPaint};
use crate::fast::retained::{
    PaintStatus, RetainedLayout, RetainedSubtree, ViewLayoutState, ViewPrepaint, ViewPrepaintState,
};
use crate::fast::text_style::TextStyleStack;
use crate::key_dispatch::{DispatchNodeId, DispatchTree};
use crate::window::DeferredDraw;
use crate::window::{PaintIndex, PrepaintStateIndex};
use crate::{
    AnyView, App, Bounds, ContentMask, ElementId, EntityId, FocusId, GlobalElementId, HitboxId,
    LayoutId, Pixels, Point, StyleRefinement, View, ViewElement, Window,
};
use collections::FxHashSet;
use smallvec::SmallVec;
use std::{any::TypeId, mem, ops::Range, rc::Rc};

/// The view a [`ViewElement`] renders, kept so that it can be built again on
/// its own. Empty for a view that is not an entity or an [`AnyView`].
#[derive(Default)]
pub(crate) struct RebuildHandle(Option<AnyView>);

/// `view` drawn as a cached view laid out at `style`, as
/// [`AnyView::cached`](crate::AnyView::cached) and
/// [`Entity::cached`](crate::Entity::cached) draw it, kept as `any` so that it
/// can be built again on its own.
#[inline(always)]
pub(crate) fn cached<V: View>(view: V, any: AnyView, style: StyleRefinement) -> ViewElement<V> {
    rebuildable(view, any).cached(style)
}

/// `view` drawn as a view that can be built again on its own, kept as `any`,
/// as [`Entity::into_element`](crate::IntoElement::into_element) and
/// [`AnyView::into_element`](crate::IntoElement::into_element) draw it.
#[inline(always)]
pub(crate) fn rebuildable<V: View>(view: V, any: AnyView) -> ViewElement<V> {
    let view_type_name = any.view_type_name;
    ViewElement::with_type_name(view, view_type_name).rebuildable(any)
}

impl<V: View> ViewElement<V> {
    /// Keeps `view`, which renders what this element does, to build it again
    /// on its own. See [`crate::fast::splice`].
    pub(crate) fn rebuildable(mut self, view: AnyView) -> Self {
        self.rebuild = RebuildHandle(Some(view));
        self
    }
}

/// What it takes to build a view again on its own, where it was drawn.
pub(crate) struct Rebuild {
    view: AnyView,
    parent_layout_key: u64,
    text_style_stack: TextStyleStack,
    element_offset: Point<Pixels>,
    rem_size: Pixels,
    cached_style: Option<Box<StyleRefinement>>,
    image_cache_stack: SmallVec<[crate::AnyImageCache; 1]>,
}

impl Rebuild {
    pub(crate) fn parent_layout_key(&self) -> u64 {
        self.parent_layout_key
    }

    pub(crate) fn is_cached(&self) -> bool {
        self.cached_style.is_some()
    }
}

impl Window {
    #[allow(clippy::borrowed_box)]
    pub(crate) fn rebuild_here(
        &self,
        handle: &RebuildHandle,
        cached_style: Option<&Box<StyleRefinement>>,
        parent_layout_key: Option<u64>,
    ) -> Option<Rebuild> {
        Some(Rebuild {
            view: handle.0.clone()?,
            parent_layout_key: parent_layout_key?,
            text_style_stack: self.text_style_stack.clone(),
            element_offset: self.element_offset(),
            rem_size: self.current_rem_size(),
            cached_style: cached_style.cloned(),
            image_cache_stack: self.image_cache_stack.iter().cloned().collect(),
        })
    }
}

/// A nested view built again inside a view drawn from last frame, drawn the
/// way its element would be inside the view around it.
pub(crate) struct Gap {
    /// Its record in the last frame.
    record: usize,
    global_id: GlobalElementId,
    view: ViewElement<AnyView>,
    layout: ViewLayoutState,
    layout_id: LayoutId,
    /// Where a cached view nested in a cached view is drawn: it is laid out on
    /// its own, at the bounds it had, not at a node of the view around it.
    bounds: Option<Bounds<Pixels>>,
    layout_key: u64,
    /// The layout nodes it claimed.
    claimed: Vec<u64>,
    /// The element states it used and what it read while its layout was
    /// requested, which the view around it takes over if it is built after
    /// all.
    element_states: Vec<(GlobalElementId, std::any::TypeId)>,
    dependencies: RenderDependencies,
    /// Its dispatch node and what its prepaint left, once prepainted.
    prepainted: Option<(DispatchNodeId, ViewPrepaintState)>,
}

impl Gap {
    fn element_id(&self) -> ElementId {
        self.global_id
            .ids
            .last()
            .cloned()
            .expect("a view has an id")
    }
}

/// A nested view built for a splice that did not happen, with what the view
/// around it takes over from it. See [`Window::take_prebuilt`].
pub(crate) struct PrebuiltGap {
    prebuilt: Prebuilt,
    layout_id: LayoutId,
    claimed: Vec<u64>,
    element_states: Vec<(GlobalElementId, std::any::TypeId)>,
    dependencies: RenderDependencies,
}

/// A nested view built for a view that could not be drawn around it after
/// all, taken over by its element when the view around it is built.
pub(crate) struct Prebuilt {
    view: ViewElement<AnyView>,
    layout: ViewLayoutState,
}

impl Prebuilt {
    pub(crate) fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        bounds: crate::Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> ViewPrepaintState {
        crate::fast::retained::prepaint_view(
            &mut self.view,
            global_id,
            bounds,
            &mut self.layout,
            window,
            cx,
        )
    }

    pub(crate) fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        prepaint: &mut ViewPrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        crate::fast::retained::paint_view(&mut self.view, global_id, prepaint, window, cx)
    }
}

/// How a gap built again asked to be laid out, against last frame.
enum GapLayout {
    /// As it was.
    Unchanged,
    /// At the node it had, with something inside it laid out differently.
    Changed,
    /// At another node.
    NewRoot,
}

/// A view drawn from last frame around the nested views built again in it.
pub(crate) struct Splice {
    previous: usize,
    kept_states: Rc<[(StateVersion, u64)]>,
    entity_updates: u64,
    layout_writes: Range<u64>,
    copied_offsets: OffsetReads,
    gaps: Vec<Gap>,
    layout: Option<Rc<RetainedLayout>>,
    held: Vec<(LayoutId, taffy::Layout)>,
}

impl Splice {
    pub(crate) fn previous(&self) -> usize {
        self.previous
    }
}

pub(crate) struct SplicedPrepaint {
    previous: usize,
    index: usize,
    gap_writes: [Range<u64>; 2],
    copied_offsets: OffsetReads,
    entity_updates: u64,
    gaps: Vec<Gap>,
    copied: Vec<(usize, usize)>,
}

impl SplicedPrepaint {
    pub(crate) fn index(&self) -> usize {
        self.index
    }
}

#[derive(Default)]
pub(crate) struct SpliceScratch {
    gaps: Vec<Gap>,
    held: Vec<(LayoutId, taffy::Layout)>,
    text: Option<TextStyleStack>,
    dispatch: OpenDispatchCopy,
    copied: Vec<(usize, usize)>,
    masks: Vec<ContentMask<Pixels>>,
    offsets: Vec<Point<Pixels>>,
    segments: Vec<(PaintIndex, PaintIndex)>,
    hovers: Vec<(HitboxId, bool)>,
    image_caches: Vec<crate::AnyImageCache>,
    kept_keys: Vec<u64>,
}

enum SavedElementIds {
    Pushed(usize),
    Replaced(Box<crate::window::ElementIdStack>),
}

struct Inherited {
    element_id_stack: SavedElementIds,
    text_style_stack: TextStyleStack,
    content_mask_stack: Vec<ContentMask<Pixels>>,
    element_offset_stack: Vec<Point<Pixels>>,
    rem_size_override_stack: Option<SmallVec<[Pixels; 8]>>,
    image_cache_stack: Option<Vec<crate::AnyImageCache>>,
    element_opacity: f32,
    composition_surface: crate::fast::composition::GapSurface,
    popup_band: crate::fast::beyond_window::bands::GapBand,
}

impl Window {
    fn enter_gap(
        &mut self,
        id: &GlobalElementId,
        rebuild: &Rebuild,
        content_mask: ContentMask<Pixels>,
        opacity: f32,
        composition_surface: Option<crate::fast::composition::CompositionSurfaceId>,
        popup_band: u32,
    ) -> Inherited {
        let parent_ids = &id.ids[..id.ids.len() - 1];
        let element_id_stack = if parent_ids.starts_with(&self.element_id_stack) {
            let pushed = parent_ids.len() - self.element_id_stack.len();
            for id in &parent_ids[self.element_id_stack.len()..] {
                self.element_id_stack.push(id.clone());
            }
            SavedElementIds::Pushed(pushed)
        } else {
            let mut stack = crate::window::ElementIdStack::default();
            for id in parent_ids {
                stack.push(id.clone());
            }
            SavedElementIds::Replaced(Box::new(mem::replace(&mut self.element_id_stack, stack)))
        };
        let rem_size_override_stack = if self.current_rem_size() == rebuild.rem_size {
            None
        } else {
            Some(mem::replace(
                &mut self.rem_size_override_stack,
                SmallVec::from_slice(&[rebuild.rem_size]),
            ))
        };
        let image_cache_stack =
            if self.image_cache_stack.is_empty() && rebuild.image_cache_stack.is_empty() {
                None
            } else {
                let mut image_caches = mem::take(&mut self.splice_scratch.image_caches);
                image_caches.extend(rebuild.image_cache_stack.iter().cloned());
                Some(mem::replace(&mut self.image_cache_stack, image_caches))
            };
        let scratch = &mut self.splice_scratch;
        let mut text = scratch.text.take().unwrap_or_default();
        text.clone_from(&rebuild.text_style_stack);
        let mut masks = mem::take(&mut scratch.masks);
        masks.push(content_mask);
        let mut offsets = mem::take(&mut scratch.offsets);
        offsets.push(rebuild.element_offset);
        Inherited {
            composition_surface: crate::fast::composition::enter_gap(self, composition_surface),
            popup_band: crate::fast::beyond_window::bands::enter_gap(self, popup_band),
            element_id_stack,
            text_style_stack: mem::replace(&mut self.text_style_stack, text),
            content_mask_stack: mem::replace(&mut self.content_mask_stack, masks),
            element_offset_stack: mem::replace(&mut self.element_offset_stack, offsets),
            rem_size_override_stack,
            image_cache_stack,
            element_opacity: mem::replace(&mut self.element_opacity, opacity),
        }
    }

    fn leave_gap(&mut self, inherited: Inherited) {
        match inherited.element_id_stack {
            SavedElementIds::Pushed(count) => {
                for _ in 0..count {
                    self.element_id_stack.pop();
                }
            }
            SavedElementIds::Replaced(stack) => {
                self.element_id_stack = *stack;
            }
        }
        let scratch = &mut self.splice_scratch;
        scratch.text = Some(mem::replace(
            &mut self.text_style_stack,
            inherited.text_style_stack,
        ));
        scratch.masks = mem::replace(&mut self.content_mask_stack, inherited.content_mask_stack);
        scratch.masks.clear();
        scratch.offsets = mem::replace(
            &mut self.element_offset_stack,
            inherited.element_offset_stack,
        );
        scratch.offsets.clear();
        if let Some(image_caches) = inherited.image_cache_stack {
            scratch.image_caches = mem::replace(&mut self.image_cache_stack, image_caches);
            scratch.image_caches.clear();
        }
        if let Some(rem_size_override_stack) = inherited.rem_size_override_stack {
            self.rem_size_override_stack = rem_size_override_stack;
        }
        self.element_opacity = inherited.element_opacity;
        crate::fast::composition::leave_gap(self, inherited.composition_surface);
        crate::fast::beyond_window::bands::leave_gap(self, inherited.popup_band);
    }

    pub(crate) fn splice_layout(&mut self, id: &GlobalElementId, cx: &mut App) -> Option<Splice> {
        if self.refreshing
            || crate::fast::a11y::stale(&self.a11y)
            || self.fonts_stale()
            || self.is_inspector_picking(cx)
            || self.retained_state.dirty_subtrees.contains(id)
            || self.next_frame.retained.by_id.contains_key(id)
            || crate::fast::layers::paint::inside_layer(self)
        {
            return None;
        }
        let entity = view_entity(id)?;
        if self.retained_state.notified_entities.contains(&entity)
            || self.retained_state.strict_view_stale(entity)
        {
            return None;
        }
        let previous = self.rendered_frame.retained.find(id)?;
        let records = &self.rendered_frame.retained.records;
        let record = &records[previous];
        let layout = record.layout.as_ref()?;
        if offset_read_changed(self, &record.own_dependencies)
            || layout.rem_size != self.current_rem_size()
            || layout.text_style != self.text_style()
            || cx.dependencies_changed(&record.own_dependencies, self.inside_notified_view())
            || !self.hovers_unchanged(&record.own_hovers)
        {
            return None;
        }

        let mut gaps = SmallVec::<[usize; 8]>::new();
        let mut index = previous + 1;
        while index <= previous + record.nested {
            let nested = &records[index];
            if self.nested_record_needs_rebuild(nested, nested.cached, cx) {
                if nested.rebuild.is_none()
                    || nested.layout.is_none()
                    || !matches!(nested.paint, PaintStatus::Painted { .. })
                {
                    return None;
                }
                if !self
                    .layout_engine
                    .as_ref()
                    .unwrap()
                    .layout_reaches(layout.root, nested.layout.as_ref().unwrap().root)
                {
                    return None;
                }
                gaps.push(index);
            }
            index += nested.nested + 1;
        }
        if gaps.is_empty() {
            return None;
        }

        let copied_offsets = self.copied_offset_reads(previous, &gaps)?;

        let gap_key_slices: SmallVec<[&[u64]; 8]> = gaps
            .iter()
            .map(|&gap| records[gap].layout.as_ref().unwrap().keys.as_slice())
            .collect();
        let kept_tail = tail_gap_start(&layout.keys, &gap_key_slices);
        let mut scratch_kept = if kept_tail.is_none() {
            let mut buf = mem::take(&mut self.splice_scratch.kept_keys);
            kept_unique_keys_into(
                &layout.keys,
                &gap_key_slices,
                &mut self.retained_state.splice_keys,
                &mut buf,
            );
            buf
        } else {
            Vec::new()
        };
        drop(gap_key_slices);

        let any_gap_element_states = gaps.iter().any(|&gap| {
            !records[gap]
                .layout
                .as_ref()
                .unwrap()
                .element_states
                .is_empty()
        });
        let mut owned_element_states = if any_gap_element_states {
            Some(kept_element_states(
                &layout.element_states,
                gaps.iter().map(|&gap| {
                    records[gap]
                        .layout
                        .as_ref()
                        .unwrap()
                        .element_states
                        .as_slice()
                }),
            ))
        } else {
            None
        };

        let kept_states = record.dependencies.unchanged_states();
        let entity_updates = cx.entities.access_log.update_generation();
        let writes_at_layout = cx.entities.write_generation();
        let previous_layout = layout.clone();
        let kept_slice = match kept_tail {
            Some(tail_start) => &previous_layout.keys[..tail_start],
            None => scratch_kept.as_slice(),
        };
        let engine = self.layout_engine.as_mut().unwrap();
        let transient_before = engine.transient_count();
        if !engine.try_keep_retained(kept_slice) {
            if kept_tail.is_none() {
                scratch_kept.clear();
                self.splice_scratch.kept_keys = scratch_kept;
            }
            return None;
        }

        let mut built = mem::take(&mut self.splice_scratch.gaps);
        built.reserve(gaps.len());
        let mut unchanged = true;
        let mut rebuild_ancestor = false;
        for gap in gaps {
            if copied_offsets.changed(self) {
                rebuild_ancestor = true;
                break;
            }
            let Some((gap, gap_layout)) = self.lay_out_gap(gap, cx) else {
                self.layout_engine
                    .as_mut()
                    .unwrap()
                    .release_kept(kept_slice);
                self.stash_gaps(built);
                if kept_tail.is_none() {
                    scratch_kept.clear();
                    self.splice_scratch.kept_keys = scratch_kept;
                }
                return None;
            };
            built.push(gap);
            match gap_layout {
                GapLayout::Unchanged => {}
                GapLayout::Changed => unchanged = false,
                GapLayout::NewRoot => {
                    rebuild_ancestor = true;
                    break;
                }
            }
        }
        if rebuild_ancestor || self.fonts_stale() {
            self.layout_engine
                .as_mut()
                .unwrap()
                .release_kept(kept_slice);
            self.stash_gaps(built);
            if kept_tail.is_none() {
                scratch_kept.clear();
                self.splice_scratch.kept_keys = scratch_kept;
            }
            return None;
        }

        let kept_states_slice = owned_element_states
            .as_deref()
            .unwrap_or(&previous_layout.element_states);
        self.next_frame
            .accessed_element_states
            .extend(kept_states_slice.iter().cloned());
        cx.replay_with_states(
            &self.rendered_frame.retained.records[previous].dependencies,
            &kept_states,
            &copied_offsets,
        );
        let mut held = Vec::new();
        if !unchanged {
            held = mem::take(&mut self.splice_scratch.held);
            self.layout_engine
                .as_ref()
                .unwrap()
                .retained_layouts(kept_slice, &mut held);
        }

        let transient_unchanged =
            self.layout_engine.as_ref().unwrap().transient_count() == transient_before;
        let layout = if transient_unchanged {
            let rebuilt_has_states = built.iter().any(|gap| !gap.element_states.is_empty());
            let keys_unchanged = match kept_tail {
                Some(tail_start) => {
                    built_claimed_matches(&previous_layout.keys[tail_start..], &built)
                }
                None => false,
            };
            let states_unchanged = owned_element_states.is_none() && !rebuilt_has_states;
            if keys_unchanged && states_unchanged {
                Some(previous_layout)
            } else {
                let mut keys = match kept_tail {
                    Some(tail_start) => {
                        let extra: usize = built.iter().map(|gap| gap.claimed.len()).sum();
                        let mut v = Vec::with_capacity(tail_start + extra);
                        v.extend_from_slice(&previous_layout.keys[..tail_start]);
                        v
                    }
                    None => {
                        let extra: usize = built.iter().map(|gap| gap.claimed.len()).sum();
                        let mut v = Vec::with_capacity(scratch_kept.len() + extra);
                        v.extend_from_slice(&scratch_kept);
                        v
                    }
                };
                for gap in &built {
                    keys.extend_from_slice(&gap.claimed);
                }
                let mut element_states = owned_element_states
                    .take()
                    .unwrap_or_else(|| previous_layout.element_states.clone());
                for gap in &built {
                    element_states.extend_from_slice(&gap.element_states);
                }
                if keys == previous_layout.keys && element_states == previous_layout.element_states
                {
                    Some(previous_layout)
                } else {
                    Some(Rc::new(RetainedLayout {
                        root: previous_layout.root,
                        keys,
                        element_states,
                        text_style: previous_layout.text_style.clone(),
                        rem_size: previous_layout.rem_size,
                        parent_layout_key: previous_layout.parent_layout_key,
                    }))
                }
            }
        } else {
            None
        };

        if kept_tail.is_none() {
            scratch_kept.clear();
            self.splice_scratch.kept_keys = scratch_kept;
        }
        Some(Splice {
            previous,
            kept_states,
            entity_updates,
            layout_writes: writes_at_layout..cx.entities.write_generation(),
            copied_offsets,
            gaps: built,
            layout,
            held,
        })
    }

    /// Draws the cached view `id` at `bounds` from last frame around the
    /// cached views nested in it that have to be built again, if it can be:
    /// it is dirty only because they are, nothing it read itself changed, it
    /// is drawn where and as it was, and every dirty view in it is a cached
    /// view. A cached view is laid out on its own at the bounds its style gave
    /// it, so building one again where it was leaves the view around it laid
    /// out as it was, and no layout has to be redone around it.
    pub(crate) fn splice_cached(
        &mut self,
        id: &GlobalElementId,
        bounds: Bounds<Pixels>,
        layout: Option<Rc<crate::fast::retained::RetainedLayout>>,
        cx: &mut App,
    ) -> Option<Splice> {
        if self.refreshing
            || crate::fast::a11y::stale(&self.a11y)
            || self.fonts_stale()
            || self.is_inspector_picking(cx)
            || self.retained_state.dirty_subtrees.contains(id)
            || self.next_frame.retained.by_id.contains_key(id)
            || crate::fast::layers::paint::inside_layer(self)
        {
            return None;
        }
        let entity = view_entity(id)?;
        if self.retained_state.notified_entities.contains(&entity)
            || self.retained_state.strict_view_stale(entity)
        {
            return None;
        }
        let previous = self.rendered_frame.retained.find(id)?;
        if !self.retained_context_matches(previous, bounds) {
            return None;
        }
        let records = &self.rendered_frame.retained.records;
        let record = &records[previous];
        if offset_read_changed(self, &record.own_dependencies)
            || cx.notified_dependencies_changed(
                &record.own_dependencies,
                self.retained_state.updates_at_frame_start,
            )
            || !self.hovers_unchanged(&record.own_hovers)
        {
            return None;
        }

        let mut gaps = SmallVec::<[usize; 8]>::new();
        let mut index = previous + 1;
        while index <= previous + record.nested {
            let nested = &records[index];
            if self.nested_record_needs_rebuild(nested, true, cx) {
                if !nested
                    .rebuild
                    .as_ref()
                    .is_some_and(|rebuild| rebuild.is_cached())
                    || !matches!(nested.paint, PaintStatus::Painted { .. })
                {
                    return None;
                }
                gaps.push(index);
            }
            index += nested.nested + 1;
        }
        if gaps.is_empty() {
            return None;
        }
        let copied_offsets = self.copied_offset_reads(previous, &gaps)?;

        let kept_states = record.dependencies.unchanged_states();
        let entity_updates = cx.entities.access_log.update_generation();
        let writes_at_layout = cx.entities.write_generation();
        let gaps = gaps
            .into_iter()
            .map(|gap| self.cached_gap(gap, cx))
            .collect::<Option<Vec<_>>>()?;
        cx.replay_with_states(
            &self.rendered_frame.retained.records[previous].dependencies,
            &kept_states,
            &copied_offsets,
        );
        Some(Splice {
            previous,
            kept_states,
            entity_updates,
            layout_writes: writes_at_layout..cx.entities.write_generation(),
            copied_offsets,
            gaps,
            layout,
            held: Vec::new(),
        })
    }

    fn copied_offset_reads(&self, previous: usize, gaps: &[usize]) -> Option<OffsetReads> {
        let records = &self.rendered_frame.retained.records;
        let record = &records[previous];
        let range = &record.prepaint_range;
        let mut cursor = range.start.deferred_draws_index;
        let has_deferred = cursor != range.end.deferred_draws_index;
        if !has_deferred
            && (record.dependencies.offset_reads.is_empty()
                || gaps
                    .iter()
                    .all(|&gap| records[gap].dependencies.offset_reads.is_empty()))
        {
            return Some(record.dependencies.offset_reads.clone());
        }

        let mut reads = SmallVec::<[&OffsetReads; 4]>::new();
        if has_deferred {
            for &gap in gaps {
                let gap_range = &records[gap].prepaint_range;
                self.collect_deferred_offsets(
                    cursor..gap_range.start.deferred_draws_index,
                    &mut reads,
                )?;
                cursor = gap_range.end.deferred_draws_index;
            }
            self.collect_deferred_offsets(cursor..range.end.deferred_draws_index, &mut reads)?;
        }

        if !record.dependencies.offset_reads.is_empty() {
            if !record.own_dependencies.offset_reads.is_empty() {
                reads.push(&record.own_dependencies.offset_reads);
            }
            let mut gaps = gaps.iter().copied().peekable();
            let mut index = previous + 1;
            while index <= previous + record.nested {
                let nested = &records[index];
                if gaps.peek() == Some(&index) {
                    gaps.next();
                } else if !nested.dependencies.offset_reads.is_empty() {
                    reads.push(&nested.dependencies.offset_reads);
                }
                index += nested.nested + 1;
            }
        }
        Some(OffsetReads::combine(&reads))
    }

    fn nested_record_needs_rebuild(
        &self,
        nested: &RetainedSubtree,
        cached: bool,
        cx: &App,
    ) -> bool {
        if view_entity(&nested.id).is_some_and(|entity| self.dirty_views.contains(&entity))
            || self.retained_state.dirty_subtrees.contains(&nested.id)
            || offset_read_changed(self, &nested.dependencies)
            || !self.hovers_unchanged(&nested.hover_dependencies)
        {
            return true;
        }
        if cached {
            cx.notified_dependencies_changed(
                &nested.dependencies,
                self.retained_state.updates_at_frame_start,
            )
        } else {
            cx.dependencies_changed(&nested.dependencies, self.inside_notified_view())
        }
    }

    fn collect_deferred_offsets<'a>(
        &'a self,
        draws: Range<usize>,
        reads: &mut SmallVec<[&'a OffsetReads; 4]>,
    ) -> Option<()> {
        let frame = &self.rendered_frame;
        for draw in &frame.deferred_draws[draws] {
            let range = &draw.prepaint_range;
            let dispatch = range.start.dispatch_tree_index..range.end.dispatch_tree_index;
            if frame.dispatch_tree.nodes[dispatch].iter().any(|node| {
                node.view_id
                    .is_some_and(|view| self.dirty_views.contains(&view))
            }) {
                return None;
            }
            let records = &draw.retained_records.0;
            let mut index = records.start;
            while index < records.end {
                let record = &frame.retained.records[index];
                if !record.dependencies.offset_reads.is_empty() {
                    reads.push(&record.dependencies.offset_reads);
                }
                index += record.nested + 1;
            }
            self.collect_deferred_offsets(
                range.start.deferred_draws_index..range.end.deferred_draws_index,
                reads,
            )?;
        }
        Some(())
    }

    /// The cached view last frame's record `record` stands for, to be built
    /// again where it was, at the bounds it had.
    fn cached_gap(&mut self, record: usize, cx: &mut App) -> Option<Gap> {
        let nested = &self.rendered_frame.retained.records[record];
        let rebuild = nested.rebuild.clone()?;
        let previous_layout = nested.layout.clone();
        let global_id = nested.id.clone();
        let bounds = nested.context.bounds;
        let element_id = global_id.ids.last().cloned()?;
        let layout_id = previous_layout.as_ref()?.root;
        let layout_key = self.with_parent_layout_key(rebuild.parent_layout_key, |window| {
            let key = crate::fast::layout_key::push_layout_key(window, Some(&element_id));
            crate::fast::layout_key::pop_layout_key(window);
            key
        });
        // Named for the view's type, as where it was first drawn (see [`rebuildable`]),
        // so the profiler's view timings do not call every view built again on its own
        // `AnyView`.
        let mut view = rebuildable(rebuild.view.clone(), rebuild.view.clone());
        view.cached_style = rebuild.cached_style.clone();
        // Nothing is read laying it out, but what it reads from here on is
        // checked from now.
        let recording = cx.begin_recording_dependencies();
        let dependencies = cx.finish_recording_dependencies(recording);
        let read = dependencies.all.clone();
        Some(Gap {
            record,
            global_id,
            view,
            layout: crate::fast::retained::cached_layout_state(previous_layout, dependencies),
            layout_id,
            bounds: Some(bounds),
            layout_key,
            claimed: Vec::new(),
            element_states: Vec::new(),
            dependencies: read,
            prepainted: None,
        })
    }

    /// Whether the view `splice` draws around its gaps came out of this
    /// frame's layout as it did last frame, so that what it drew around them
    /// still stands. Checked once layout is computed, when a gap was laid out
    /// differently.
    pub(crate) fn splice_layout_holds(&self, splice: &Splice) -> bool {
        !self.fonts_stale()
            && self
                .layout_engine
                .as_ref()
                .unwrap()
                .layouts_unchanged(&splice.held)
    }

    /// Builds the view last frame's record `record` stands for again, where
    /// it was, and lays it out, returning it and how its layout compares with
    /// the one it had.
    fn lay_out_gap(&mut self, record: usize, cx: &mut App) -> Option<(Gap, GapLayout)> {
        let nested = &self.rendered_frame.retained.records[record];
        let rebuild = nested.rebuild.clone()?;
        let root = nested.layout.as_ref()?.root;
        let global_id = nested.id.clone();
        let context = nested.context.clone();
        let element_id = global_id.ids.last().cloned()?;

        let engine = self.layout_engine.as_ref().unwrap();
        let (changes, remeasures, transient) = (
            engine.layout_changes(),
            engine.remeasures(),
            engine.transient_count(),
        );
        let recording = self.record_claimed_layout_keys();
        let element_states_start = self.next_frame.accessed_element_states.len();
        let dependency_recording = cx.begin_recording_dependencies();
        let inherited = self.enter_gap(
            &global_id,
            &rebuild,
            context.content_mask,
            context.opacity,
            context.composition_surface,
            context.popup_band,
        );
        // Named for the view's type, as where it was first drawn (see [`rebuildable`]),
        // so the profiler's view timings do not call every view built again on its own
        // `AnyView`.
        let mut view = rebuildable(rebuild.view.clone(), rebuild.view.clone());
        view.cached_style = rebuild.cached_style.clone();
        // What its element's request for layout does, inside the view around
        // it.
        let (layout_id, layout, layout_key) =
            self.with_parent_layout_key(rebuild.parent_layout_key, |window| {
                let layout_key =
                    crate::fast::layout_key::push_layout_key(window, Some(&element_id));
                window.element_id_stack.push(element_id.clone());
                let (layout_id, layout) = crate::fast::retained::request_view_layout(
                    &mut view,
                    Some(&global_id),
                    window,
                    cx,
                );
                window.element_id_stack.pop();
                crate::fast::layout_key::pop_layout_key(window);
                (layout_id, layout, layout_key)
            });
        self.leave_gap(inherited);
        let dependencies = cx.finish_recording_dependencies(dependency_recording).all;
        let element_states =
            self.next_frame.accessed_element_states[element_states_start..].to_vec();
        let claimed = self.finish_recording_claimed_layout_keys(recording);

        let engine = self.layout_engine.as_ref().unwrap();
        let gap_layout = if layout_id != root {
            GapLayout::NewRoot
        } else if engine.layout_changes() == changes
            && engine.remeasures() == remeasures
            && engine.transient_count() == transient
        {
            GapLayout::Unchanged
        } else {
            GapLayout::Changed
        };
        Some((
            Gap {
                record,
                global_id,
                view,
                layout,
                layout_id,
                bounds: None,
                layout_key,
                claimed,
                element_states,
                dependencies,
                prepainted: None,
            },
            gap_layout,
        ))
    }

    /// Keeps views built for a splice that did not happen, for their elements
    /// to take over. See [`Window::take_prebuilt`].
    fn stash_gaps(&mut self, gaps: Vec<Gap>) {
        for gap in gaps {
            self.retained_state.prebuilt.insert(
                gap.global_id,
                PrebuiltGap {
                    prebuilt: Prebuilt {
                        view: gap.view,
                        layout: gap.layout,
                    },
                    layout_id: gap.layout_id,
                    claimed: gap.claimed,
                    element_states: gap.element_states,
                    dependencies: gap.dependencies,
                },
            );
        }
    }

    /// The view built for the element `id` by a splice that did not happen,
    /// if there is one, with the layout it requested. The view being built
    /// around it takes over its nodes, the element states it used and what it
    /// read, as though it had built it itself.
    pub(crate) fn take_prebuilt(
        &mut self,
        id: &GlobalElementId,
        cx: &mut App,
    ) -> Option<(Prebuilt, LayoutId)> {
        let gap = self.retained_state.prebuilt.remove(id)?;
        self.layout_engine
            .as_mut()
            .unwrap()
            .adopt_claimed(&gap.claimed);
        self.next_frame
            .accessed_element_states
            .extend(gap.element_states);
        cx.replay_dependencies(&gap.dependencies);
        Some((gap.prebuilt, gap.layout_id))
    }

    pub(crate) fn abandon_splice(&mut self, splice: Splice) {
        self.stash_gaps(splice.gaps);
    }

    fn stash_unpainted_layout_gaps(&mut self, mut gaps: Vec<Gap>) {
        gaps.retain(|gap| gap.bounds.is_none() && gap.prepainted.is_none());
        self.stash_gaps(gaps);
    }

    pub(crate) fn keep_splice_replay_source(
        &mut self,
        range: &Range<PrepaintStateIndex>,
        start: &PrepaintStateIndex,
    ) {
        if !self.retained_state.retryable_splice {
            return;
        }
        let from = range.start.dispatch_tree_index..range.end.dispatch_tree_index;
        let to = start.dispatch_tree_index..start.dispatch_tree_index + from.len();
        for (source, target) in self.rendered_frame.dispatch_tree.nodes[from]
            .iter_mut()
            .zip(&self.next_frame.dispatch_tree.nodes[to])
        {
            source.key_listeners.clone_from(&target.key_listeners);
            source.action_listeners.clone_from(&target.action_listeners);
            source
                .modifiers_changed_listeners
                .clone_from(&target.modifiers_changed_listeners);
        }
        let to = start.tooltips_index..self.next_frame.tooltip_requests.len();
        let from = range.start.tooltips_index..range.start.tooltips_index + to.len();
        self.rendered_frame.tooltip_requests[from]
            .clone_from_slice(&self.next_frame.tooltip_requests[to]);
    }

    pub(crate) fn splice_prepaint(
        &mut self,
        id: &GlobalElementId,
        splice: Splice,
        cx: &mut App,
    ) -> Option<ViewPrepaint> {
        if splice.copied_offsets.is_empty() {
            return self.try_splice_prepaint(id, splice, cx).ok();
        }
        if splice.copied_offsets.changed(self) {
            self.stash_unpainted_layout_gaps(splice.gaps);
            return None;
        }

        let reused_any = self.next_frame.retained.reused_any;
        let views_reused = self
            .layout_engine
            .as_ref()
            .unwrap()
            .retention
            .stats
            .views_reused;
        let focus = self.next_frame.focus;
        let bands = self.next_frame.scene.fast_popups.hitboxes.clone();
        let keys = self.record_claimed_layout_keys();
        let layer_start = self.retained_state.splice_layer_undo.len();
        let retryable = mem::replace(&mut self.retained_state.retryable_splice, true);
        let result = self.transact(|window| window.try_splice_prepaint(id, splice, cx));
        self.retained_state.retryable_splice = retryable;
        let keys = self.finish_recording_claimed_layout_keys(keys);
        match result {
            Ok(prepaint) => {
                if !retryable {
                    self.retained_state.splice_layer_undo.clear();
                }
                Some(prepaint)
            }
            Err(gaps) => {
                let carries = self.retained_state.splice_layer_undo.drain(layer_start..);
                for (id, restore) in carries.rev() {
                    if let Some(layer) = self.fast_layers.layers.get_mut(&id) {
                        restore(layer);
                    }
                }
                self.next_frame.retained.reused_any = reused_any;
                self.next_frame.focus = focus;
                self.next_frame.scene.fast_popups.hitboxes = bands;
                let dispatch = &mut self.next_frame.dispatch_tree;
                for (index, node) in dispatch.nodes.iter().enumerate() {
                    if let Some(focus) = node.focus_id {
                        dispatch
                            .focusable_node_ids
                            .insert(focus, DispatchNodeId(index));
                    }
                }
                let engine = self.layout_engine.as_mut().unwrap();
                engine.release_kept(&keys);
                engine.retention.stats.views_reused = views_reused;
                self.stash_unpainted_layout_gaps(gaps);
                None
            }
        }
    }

    fn try_splice_prepaint(
        &mut self,
        id: &GlobalElementId,
        splice: Splice,
        cx: &mut App,
    ) -> Result<ViewPrepaint, Vec<Gap>> {
        let Splice {
            previous,
            kept_states,
            mut gaps,
            layout,
            entity_updates,
            layout_writes,
            copied_offsets,
            mut held,
        } = splice;
        let writes_at_layout = layout_writes.start;
        let writes_now = cx.entities.write_generation();
        if held.capacity() > self.splice_scratch.held.capacity() {
            held.clear();
            self.splice_scratch.held = held;
        }
        let source = &self.rendered_frame.retained;
        let record = &source.records[previous];
        let prepaint_range = record.prepaint_range.clone();
        let last = previous + record.nested;
        let kept_layout_keys = if record.layout_keys.is_empty() {
            Vec::new()
        } else {
            kept_keys(
                &record.layout_keys,
                gaps.iter()
                    .map(|gap| &*source.records[gap.record].layout_keys),
                &mut self.retained_state.splice_keys,
            )
        };
        let mut own = copy_record(record, prepaint_range.clone(), 0, Some(writes_at_layout));
        own.layout = layout;
        own.paint = PaintStatus::Unpainted;
        if !kept_layout_keys.is_empty() {
            self.keep_retained_layout(&kept_layout_keys);
        }
        self.layout_engine
            .as_mut()
            .unwrap()
            .retention
            .stats
            .views_reused += 1;

        let target = &mut self.next_frame.retained;
        target.reused_any = true;
        let index = target.push(own);
        target.open.push(index);
        self.retained_state.subtree_stack.push(id.clone());

        let start = self.prepaint_index();
        let mut dispatch = mem::take(&mut self.splice_scratch.dispatch);
        let mut copied = mem::take(&mut self.splice_scratch.copied);
        let mut cursor = prepaint_range.start.clone();
        let mut next_record = previous + 1;
        for segment in 0..gaps.len() {
            let gap = &gaps[segment];
            let gap_record = &self.rendered_frame.retained.records[gap.record];
            let gap_range = gap_record.prepaint_range.clone();
            let gap_nested = gap_record.nested;
            let context = gap_record.context.clone();
            let rebuild = gap_record.rebuild.clone().unwrap();
            let gap_id = gap_record.id.clone();

            let seg_range = cursor.clone()..gap_range.start.clone();
            let segment_start = self.prepaint_index();
            let removed_states =
                self.copy_prepaint_segment(seg_range.clone(), &segment_start, &gaps, &mut dispatch);
            let segment_end = self.prepaint_index();
            if segment_end == seg_range.end.shifted(&seg_range.start, &segment_start) {
                crate::fast::layers::reuse::follow_prepaint(self, &seg_range, &segment_start);
            }
            self.copy_records(
                next_record..gap.record,
                &cursor,
                &segment_start,
                &removed_states,
                (segment, index),
                &mut copied,
            );

            let parent =
                self.rendered_frame.dispatch_tree.nodes[gap_range.start.dispatch_tree_index].parent;
            dispatch.unwind_to(parent, &mut self.next_frame.dispatch_tree);
            let copied_node = parent
                .and_then(|parent| dispatch.copied(parent))
                .filter(|&node| self.next_frame.dispatch_tree.active_node_id() == Some(node));
            let inherited = self.enter_gap(
                &gap_id,
                &rebuild,
                context.content_mask,
                context.opacity,
                context.composition_surface,
                context.popup_band,
            );
            let bounds = gap
                .bounds
                .unwrap_or_else(|| self.layout_bounds(gap.layout_id));
            self.element_id_stack.push(gap.element_id());
            let node = match copied_node {
                Some(node) => node,
                None => self.next_frame.dispatch_tree.push_node(),
            };
            let scope = crate::fast::layout_key::enter_prepaint_scope(self, gap.layout_key);
            let gap = &mut gaps[segment];
            let prepaint = crate::fast::retained::prepaint_view(
                &mut gap.view,
                Some(&gap.global_id),
                bounds,
                &mut gap.layout,
                self,
                cx,
            );
            crate::fast::layout_key::exit_prepaint_scope(self, scope);
            if copied_node.is_none() {
                self.next_frame.dispatch_tree.pop_node();
            }
            self.element_id_stack.pop();
            gap.prepainted = Some((node, prepaint));
            self.leave_gap(inherited);

            cursor = gap_range.end;
            next_record = gap.record + gap_nested + 1;
            if copied_offsets.changed(self) {
                dispatch.close(&mut self.next_frame.dispatch_tree);
                self.retained_state.subtree_stack.pop();
                self.next_frame.retained.open.pop();
                return Err(gaps);
            }
        }
        let segment = gaps.len();
        let seg_range = cursor.clone()..prepaint_range.end;
        let segment_start = self.prepaint_index();
        let removed_states =
            self.copy_prepaint_segment(seg_range.clone(), &segment_start, &gaps, &mut dispatch);
        let segment_end = self.prepaint_index();
        if segment_end == seg_range.end.shifted(&seg_range.start, &segment_start) {
            crate::fast::layers::reuse::follow_prepaint(self, &seg_range, &segment_start);
        }
        self.copy_records(
            next_record..last + 1,
            &cursor,
            &segment_start,
            &removed_states,
            (segment, index),
            &mut copied,
        );
        dispatch.close(&mut self.next_frame.dispatch_tree);
        dispatch.stretches.clear();
        self.splice_scratch.dispatch = dispatch;
        let end = self.prepaint_index();

        self.retained_state.subtree_stack.pop();
        let target = &mut self.next_frame.retained;
        debug_assert_eq!(target.open.last(), Some(&index));
        target.open.pop();
        let nested = target.records.len() - index - 1;

        let mut layout_keys = kept_layout_keys;
        let previous_record = &self.rendered_frame.retained.records[previous];
        let mut dependencies = if copied.is_empty() {
            previous_record.dependencies.written_up_to(writes_at_layout)
        } else {
            let mut deps = previous_record.dependencies.clone();
            deps.replace_writes(
                previous_record
                    .own_dependencies
                    .written_up_to(writes_at_layout)
                    .writes,
            );
            for &(copy_index, _) in &copied {
                deps.union_writes(&target.records[copy_index].dependencies);
            }
            deps
        };
        dependencies.offset_reads = copied_offsets.clone();
        dependencies.states = kept_states;
        dependencies.updates = entity_updates;
        dependencies.generation = self.retained_state.globals_at_frame_start;
        for gap in &gaps {
            let gap_id = &self.rendered_frame.retained.records[gap.record].id;
            if let Some(&gap_index) = target.by_id.get(gap_id) {
                let gap_record = &target.records[gap_index];
                if !gap_record.layout_keys.is_empty() {
                    layout_keys.extend(gap_record.layout_keys.iter().copied());
                }
                dependencies = dependencies.union(&gap_record.dependencies);
            }
        }
        let previous_dependencies = &self.rendered_frame.retained.records[previous].dependencies;
        if !dependencies.shares_entities_with(previous_dependencies) {
            dependencies = dependencies.without_released_entities(cx);
        }
        let record = &mut target.records[index];
        record.prepaint_range = start..end;
        record.nested = nested;
        if !layout_keys.is_empty() || !record.layout_keys.is_empty() {
            record.layout_keys = layout_keys.into();
        }
        let prepaint_writes = writes_now..cx.entities.write_generation();
        record.dependencies =
            dependencies.with_own_writes(prepaint_writes.start, prepaint_writes.end);

        Ok(ViewPrepaint::Spliced(SplicedPrepaint {
            previous,
            index,
            gap_writes: [layout_writes, prepaint_writes],
            copied_offsets,
            entity_updates,
            gaps,
            copied,
        }))
    }

    /// Copies last frame's prepaint of `range` as [`Window::reuse_prepaint`]
    /// does, but leaves the dispatch nodes it enters open in `dispatch`, for
    /// what follows to hang off them.
    fn copy_prepaint_segment(
        &mut self,
        range: Range<PrepaintStateIndex>,
        start: &PrepaintStateIndex,
        gaps: &[Gap],
        dispatch: &mut OpenDispatchCopy,
    ) -> Vec<usize> {
        crate::fast::a11y::reuse_prepaint(self, &range);
        crate::fast::beyond_window::bands::reuse_prepaint(self, &range);
        self.next_frame.hitboxes.extend(
            self.rendered_frame.hitboxes[range.start.hitboxes_index..range.end.hitboxes_index]
                .iter()
                .cloned(),
        );
        self.next_frame.tooltip_requests.extend(
            self.rendered_frame.tooltip_requests
                [range.start.tooltips_index..range.end.tooltips_index]
                .iter_mut()
                .map(|request| request.take()),
        );
        let removed_states = copy_splice_state_accesses(
            self,
            range.start.accessed_element_states_index..range.end.accessed_element_states_index,
            gaps,
        );
        self.text_system().reuse_layouts(
            range.start.line_layout_index.clone()..range.end.line_layout_index.clone(),
        );

        let contains_focus = dispatch.copy(
            range.start.dispatch_tree_index..range.end.dispatch_tree_index,
            &mut self.rendered_frame.dispatch_tree,
            &mut self.next_frame.dispatch_tree,
            self.focus,
        );
        self.keep_splice_replay_source(&range, start);
        if contains_focus {
            self.next_frame.focus = self.focus;
        }

        for deferred_draw in &self.rendered_frame.deferred_draws
            [range.start.deferred_draws_index..range.end.deferred_draws_index]
        {
            self.next_frame.deferred_draws.push(DeferredDraw {
                current_view: deferred_draw.current_view,
                parent_node: dispatch.refresh(deferred_draw.parent_node),
                element_id_stack: deferred_draw.element_id_stack.clone(),
                text_style_stack: deferred_draw.text_style_stack.clone(),
                content_mask: deferred_draw.content_mask,
                rem_size: deferred_draw.rem_size,
                priority: self
                    .active_deferred_priority
                    .map_or(deferred_draw.priority, |min| {
                        deferred_draw.priority.max(min)
                    }),
                element: None,
                absolute_offset: deferred_draw.absolute_offset,
                paint_transform: deferred_draw.paint_transform,
                hitbox_parent: deferred_draw.hitbox_parent,
                prepaint_range: deferred_draw.prepaint_range.clone(),
                paint_range: deferred_draw.paint_range.clone(),
                accessed_entities: deferred_draw.accessed_entities.clone(),
                rem_dependent: deferred_draw.rem_dependent,
                enclosing_retained: EnclosingRetained::default(),
                retained_records: deferred_draw.retained_records.clone(),
                fast_beyond_window: deferred_draw.fast_beyond_window,
                a11y_ids: Vec::new(),
                guard: self
                    .guard_stack
                    .last()
                    .cloned()
                    .or_else(|| deferred_draw.guard.clone()),
                caught_token: None,
                paint_hook: self
                    .deferred_paint_stack
                    .last()
                    .cloned()
                    .or_else(|| deferred_draw.paint_hook.clone()),
            });
        }
        removed_states
    }

    /// Copies last frame's records `records`, whose prepaint was copied from
    /// `from` on to `to`, into this frame inside the spliced view `anchor`,
    /// adding to `copied` where they went and `segment`, for their paint to
    /// be shifted by it.
    #[allow(clippy::too_many_arguments)]
    fn copy_records(
        &mut self,
        records: Range<usize>,
        from: &PrepaintStateIndex,
        to: &PrepaintStateIndex,
        removed_states: &[usize],
        (segment, anchor): (usize, usize),
        copied: &mut Vec<(usize, usize)>,
    ) {
        let mut copied_hits = smallvec::SmallVec::<[EntityId; 4]>::new();
        let source = &self.rendered_frame.retained;
        let target = &mut self.next_frame.retained;
        copied.reserve(records.len());
        for index in records {
            let record = &source.records[index];
            let mut prepaint_range = record.prepaint_range.start.shifted(from, to)
                ..record.prepaint_range.end.shifted(from, to);
            if !removed_states.is_empty() {
                prepaint_range.start.accessed_element_states_index -= removed_states
                    .partition_point(|&removed| {
                        removed < record.prepaint_range.start.accessed_element_states_index
                    });
                prepaint_range.end.accessed_element_states_index -=
                    removed_states.partition_point(|&removed| {
                        removed < record.prepaint_range.end.accessed_element_states_index
                    });
            }
            let painted = matches!(record.paint, PaintStatus::Painted { .. });
            if record.cached
                && let Some(entity) = view_entity(&record.id)
            {
                copied_hits.push(entity);
            }
            let mut copy = copy_record(record, prepaint_range, anchor, None);
            if !painted {
                copy.paint = PaintStatus::Unpainted;
            }
            copied.push((target.push(copy), segment));
        }
        for entity in copied_hits {
            crate::fast::retained::note_view_cache_hit(self, entity);
        }
    }

    pub(crate) fn splice_paint(
        &mut self,
        id: &GlobalElementId,
        spliced: &mut SplicedPrepaint,
        cx: &mut App,
    ) {
        let SplicedPrepaint {
            previous,
            index,
            gap_writes: [layout_writes, prepaint_writes],
            copied_offsets,
            entity_updates,
            gaps,
            copied,
        } = spliced;
        let writes_before = cx.entities.write_generation();
        let record = &self.rendered_frame.retained.records[*previous];
        let paint_range = record.paint_range.clone();
        let own_hovers = record.own_hovers.clone();

        self.retained_state.subtree_stack.push(id.clone());
        self.retained_state
            .open_paints
            .push(OpenPaint { nested: Vec::new() });
        let hovers_start = self.retained_state.hover_dependencies.len();
        let start = self.paint_index();
        let mut segments = mem::take(&mut self.splice_scratch.segments);
        segments.reserve(gaps.len() + 1);
        let mut cursor = paint_range.start.clone();
        for gap in gaps.iter_mut() {
            let gap_record = &self.rendered_frame.retained.records[gap.record];
            let gap_range = gap_record.paint_range.clone();
            let context = gap_record.context.clone();
            let rebuild = gap_record.rebuild.clone().unwrap();
            let gap_id = gap_record.id.clone();

            let seg_range = cursor.clone()..gap_range.start.clone();
            let seg_start = self.paint_index();
            segments.push((cursor.clone(), seg_start.clone()));
            self.reuse_paint(seg_range.clone());
            let seg_end = self.paint_index();
            if seg_end == seg_range.end.shifted(&seg_range.start, &seg_start)
                && self.scene_replay_drift.is_empty()
            {
                crate::fast::layers::reuse::follow_paint(self, &seg_range, &seg_start);
            }
            let inherited = self.enter_gap(
                &gap_id,
                &rebuild,
                context.content_mask,
                context.opacity,
                context.composition_surface,
                context.popup_band,
            );
            let element_id = gap.element_id();
            if let Some((node, prepaint)) = gap.prepainted.as_mut() {
                self.element_id_stack.push(element_id);
                self.next_frame.dispatch_tree.set_active_node(*node);
                crate::fast::retained::paint_view(
                    &mut gap.view,
                    Some(&gap.global_id),
                    prepaint,
                    self,
                    cx,
                );
                self.element_id_stack.pop();
            }
            self.leave_gap(inherited);
            cursor = gap_range.end;
        }
        let seg_range = cursor.clone()..paint_range.end;
        let seg_start = self.paint_index();
        segments.push((cursor, seg_start.clone()));
        self.reuse_paint(seg_range.clone());
        let seg_end = self.paint_index();
        if seg_end == seg_range.end.shifted(&seg_range.start, &seg_start)
            && self.scene_replay_drift.is_empty()
        {
            crate::fast::layers::reuse::follow_paint(self, &seg_range, &seg_start);
        }
        let end = self.paint_index();

        let previous_record = &self.rendered_frame.retained.records[*previous];
        let mut dependencies = if copied.is_empty() {
            previous_record
                .dependencies
                .written_up_to(layout_writes.start)
        } else {
            let mut deps = previous_record.dependencies.clone();
            deps.replace_writes(
                previous_record
                    .own_dependencies
                    .written_up_to(layout_writes.start)
                    .writes,
            );
            for &(copy_index, _) in copied.iter() {
                deps.union_writes(&self.next_frame.retained.records[copy_index].dependencies);
            }
            deps
        };
        dependencies.offset_reads = copied_offsets.clone();
        dependencies.states = self.next_frame.retained.records[*index]
            .dependencies
            .states
            .clone();
        dependencies.updates = *entity_updates;
        dependencies.generation = self.retained_state.globals_at_frame_start;
        for gap in gaps.iter() {
            let gap_id = &self.rendered_frame.retained.records[gap.record].id;
            if let Some(&gap_index) = self.next_frame.retained.by_id.get(gap_id) {
                let gap_record = &self.next_frame.retained.records[gap_index];
                dependencies = dependencies.union(&gap_record.dependencies);
            }
        }
        let previous_dependencies = &self.rendered_frame.retained.records[*previous].dependencies;
        if !dependencies.shares_entities_with(previous_dependencies) {
            dependencies = dependencies.without_released_entities(cx);
        }

        let mut hovers = mem::take(&mut self.splice_scratch.hovers);
        hovers.extend_from_slice(&own_hovers);
        for &(copy, segment) in copied.iter() {
            let (from, to) = &segments[segment];
            let record = &mut self.next_frame.retained.records[copy];
            if let PaintStatus::Pending { .. } = record.paint {
                record.paint_range = record.paint_range.start.shifted(from, to)
                    ..record.paint_range.end.shifted(from, to);
                record.paint = PaintStatus::Painted { source: None };
                hovers.extend_from_slice(&record.hover_dependencies);
            }
        }

        let copied_end = hovers.len();
        hovers.extend_from_slice(&self.retained_state.hover_dependencies[hovers_start..]);
        let hover_dependencies = if hovers.as_slice()
            == &*self.rendered_frame.retained.records[*previous].hover_dependencies
        {
            self.rendered_frame.retained.records[*previous]
                .hover_dependencies
                .clone()
        } else {
            hovers.as_slice().into()
        };
        let record = &mut self.next_frame.retained.records[*index];
        record.paint_range = start..end;
        record.paint = PaintStatus::Painted { source: None };
        record.hover_dependencies = hover_dependencies;
        let writes_now = cx.entities.write_generation();
        record.own_dependencies = record
            .own_dependencies
            .with_own_writes(layout_writes.start, layout_writes.end)
            .with_own_writes(prepaint_writes.start, prepaint_writes.end)
            .with_own_writes(writes_before, writes_now);
        record.dependencies = dependencies
            .with_own_writes(layout_writes.start, layout_writes.end)
            .with_own_writes(prepaint_writes.start, prepaint_writes.end)
            .with_own_writes(writes_before, writes_now);
        self.retained_state.open_paints.pop();
        self.retained_state.subtree_stack.pop();

        let unchanged = self.hovers_unchanged(&hovers[..copied_end]);
        copied.clear();
        self.splice_scratch.copied = mem::take(copied);
        hovers.clear();
        self.splice_scratch.hovers = hovers;
        segments.clear();
        self.splice_scratch.segments = segments;
        gaps.clear();
        if gaps.capacity() > self.splice_scratch.gaps.capacity() {
            self.splice_scratch.gaps = mem::take(gaps);
        }
        if !unchanged || copied_offsets.changed(self) {
            self.retained_state
                .subtrees_dirty_next_frame
                .extend(self.retained_state.subtree_stack.iter().cloned());
            self.retained_state
                .subtrees_dirty_next_frame
                .insert(id.clone());
            self.request_animation_frame();
        }
        self.retained_state
            .hover_dependencies
            .truncate(hovers_start);
        let all = self.next_frame.retained.records[*index]
            .hover_dependencies
            .clone();
        self.add_nested_hovers(&all);
    }
}

fn copy_splice_state_accesses(
    window: &mut Window,
    range: Range<usize>,
    gaps: &[Gap],
) -> Vec<usize> {
    if range.is_empty() {
        return Vec::new();
    }
    let source = &window.rendered_frame;
    let states = &source.accessed_element_states[range.clone()];
    let target = &mut window.next_frame;
    if gaps.is_empty() {
        target.accessed_element_states.extend_from_slice(states);
        Vec::new()
    } else {
        match gaps {
            [gap] => {
                let prefix = &gap.global_id.ids;
                let depth = prefix.len() - 1;
                let view = &prefix[depth];
                copy_state_accesses(
                    states,
                    &mut target.accessed_element_states,
                    range.start,
                    |id| id.ids.get(depth) == Some(view) && id.ids.starts_with(prefix),
                )
            }
            _ => copy_state_accesses(
                states,
                &mut target.accessed_element_states,
                range.start,
                |id| {
                    gaps.iter().any(|gap| {
                        let prefix = &gap.global_id.ids;
                        id.ids.get(prefix.len() - 1) == prefix.last() && id.ids.starts_with(prefix)
                    })
                },
            ),
        }
    }
}

/// A gap's state accesses may occur anywhere, including in another view's
/// prepaint. Only the actual accesses prove that a copied stretch needs no
/// filtering. Copy its clean prefix in bulk, then filter after the first match.
fn copy_state_accesses(
    states: &[(GlobalElementId, TypeId)],
    target: &mut Vec<(GlobalElementId, TypeId)>,
    start: usize,
    in_gap: impl Fn(&GlobalElementId) -> bool,
) -> Vec<usize> {
    let Some(first) = states.iter().position(|(id, _)| in_gap(id)) else {
        target.extend_from_slice(states);
        return Vec::new();
    };
    target.extend_from_slice(&states[..first]);
    let mut removed = vec![start + first];
    target.extend(states[first + 1..].iter().enumerate().filter_map(
        |(offset, state @ (id, _))| {
            if in_gap(id) {
                removed.push(start + first + 1 + offset);
                None
            } else {
                Some(state.clone())
            }
        },
    ));
    removed
}

/// A copy of `record`, with its prepaint at `prepaint_range` in this frame and
/// its paint to be placed once `anchor`, the view it was copied along with,
/// is painted. A spliced view places it itself; if it is never painted, the
/// copy is forgotten at the end of the frame.
fn copy_record(
    record: &RetainedSubtree,
    prepaint_range: Range<PrepaintStateIndex>,
    anchor: usize,
    writes_now: Option<u64>,
) -> RetainedSubtree {
    RetainedSubtree {
        id: record.id.clone(),
        prepaint_range,
        paint_range: record.paint_range.clone(),
        paint: PaintStatus::Pending { anchor },
        nested: record.nested,
        context: record.context.clone(),
        dependencies: match writes_now {
            Some(writes_now) => record.dependencies.written_up_to(writes_now),
            None => record.dependencies.clone(),
        },
        own_dependencies: match writes_now {
            Some(writes_now) => record.own_dependencies.written_up_to(writes_now),
            None => record.own_dependencies.clone(),
        },
        render_offset_reads: record.render_offset_reads.clone(),
        render_dependencies: match writes_now {
            Some(writes_now) => record
                .render_dependencies
                .as_ref()
                .map(|render| render.written_up_to(writes_now)),
            None => record.render_dependencies.clone(),
        },
        hover_dependencies: record.hover_dependencies.clone(),
        own_hovers: record.own_hovers.clone(),
        layout_keys: record.layout_keys.clone(),
        layout: record.layout.clone(),
        rebuild: record.rebuild.clone(),
        rem_dependent: record.rem_dependent,
        cached: record.cached,
    }
}

/// The entity of the view whose element has the id `id`.
#[inline(always)]
pub(crate) fn view_entity(id: &GlobalElementId) -> Option<EntityId> {
    match id.ids.last()? {
        ElementId::View(entity) => Some(*entity),
        _ => None,
    }
}

/// Last frame's dispatch nodes copied stretch by stretch, with the nodes the
/// copy is inside of left open between stretches.
#[derive(Default)]
struct OpenDispatchCopy {
    /// Last frame's nodes the copy is inside of, innermost last.
    open: Vec<DispatchNodeId>,
    /// Each stretch copied, and where it landed.
    stretches: Vec<(Range<usize>, usize)>,
}

impl OpenDispatchCopy {
    /// Copies the nodes `range` of `source` into `target`, returning whether
    /// one of them holds `focus`.
    fn copy(
        &mut self,
        range: Range<usize>,
        source: &mut DispatchTree,
        target: &mut DispatchTree,
        focus: Option<FocusId>,
    ) -> bool {
        self.stretches.push((range.clone(), target.len()));
        crate::fast::dispatch::copy_nodes(target, source, range, Some(&mut self.open), focus)
    }

    /// Closes open nodes until the innermost is `parent`, or none is.
    fn unwind_to(&mut self, parent: Option<DispatchNodeId>, target: &mut DispatchTree) {
        while let Some(&open) = self.open.last() {
            if Some(open) == parent {
                break;
            }
            self.open.pop();
            target.pop_node();
        }
    }

    fn close(&mut self, target: &mut DispatchTree) {
        self.unwind_to(None, target);
    }

    /// Where last frame's node `node`, which was copied, is now.
    fn refresh(&self, node: DispatchNodeId) -> DispatchNodeId {
        self.copied(node)
            .expect("a copied deferred draw hangs off a copied node")
    }

    /// Where last frame's node `node` is now, if it was copied.
    fn copied(&self, node: DispatchNodeId) -> Option<DispatchNodeId> {
        let (range, start) = self
            .stretches
            .iter()
            .find(|(range, _)| range.contains(&node.0))?;
        Some(DispatchNodeId(node.0 - range.start + start))
    }
}

/// `keys` without the keys of `gaps`, in their order: the layout nodes a view
/// drawn from last frame keeps, besides those of the nested views built
/// again in it.
///
/// Keys are recorded in the order they are claimed, so a nested view's keys
/// usually lie in the view's in one stretch, and the gaps' stretches follow
/// one another as the gaps do. When they do, only the keys outside those
/// stretches can be kept, and only those are looked up; when the stretches
/// cover every key, none is kept and nothing is looked up. Otherwise the
/// gaps' keys are gathered into `scratch`, which keeps its room from one
/// splice to the next.
/// The element states a view drawn around `gaps` keeps from last frame: those
/// it used itself. Its record lists every state used while its layout was
/// requested, the nested views' included, and a nested view built again in
/// its gap uses its own states anew; one it no longer uses, such as the state
/// of an element it no longer has, is dropped at the end of the frame, as
/// upstream drops the state of every element a frame does not draw.
pub(crate) fn kept_element_states<'a>(
    element_states: &[(GlobalElementId, std::any::TypeId)],
    gaps: impl Iterator<Item = &'a [(GlobalElementId, std::any::TypeId)]>,
) -> Vec<(GlobalElementId, std::any::TypeId)> {
    if element_states.is_empty() {
        return Vec::new();
    }
    let in_gaps: FxHashSet<&(GlobalElementId, std::any::TypeId)> = gaps.flatten().collect();
    element_states
        .iter()
        .filter(|state| !in_gaps.contains(state))
        .cloned()
        .collect()
}

fn tail_gap_start(keys: &[u64], gaps: &[&[u64]]) -> Option<usize> {
    let tail_len: usize = gaps.iter().map(|gap| gap.len()).sum();
    if tail_len > keys.len() {
        return None;
    }
    let start = keys.len() - tail_len;
    let mut cursor = start;
    for gap in gaps {
        if &keys[cursor..cursor + gap.len()] != *gap {
            return None;
        }
        cursor += gap.len();
    }
    let prefix = &keys[..start];
    let tail = &keys[start..];
    if !prefix.is_empty()
        && !tail.is_empty()
        && (prefix.len().saturating_mul(tail.len()) > 256
            || prefix.iter().any(|key| tail.contains(key)))
    {
        return None;
    }
    Some(start)
}

fn built_claimed_matches(tail: &[u64], built: &[Gap]) -> bool {
    let total: usize = built.iter().map(|gap| gap.claimed.len()).sum();
    if total != tail.len() {
        return false;
    }
    let mut cursor = 0;
    for gap in built {
        let len = gap.claimed.len();
        if &tail[cursor..cursor + len] != gap.claimed.as_slice() {
            return false;
        }
        cursor += len;
    }
    true
}

fn kept_unique_keys_into(
    keys: &[u64],
    gaps: &[&[u64]],
    scratch: &mut FxHashSet<u64>,
    out: &mut Vec<u64>,
) {
    out.clear();
    let mut outside: SmallVec<[Range<usize>; 4]> = SmallVec::new();
    let mut cursor = 0;
    let mut in_stretches = true;
    for gap in gaps {
        let Some(&first) = gap.first() else {
            continue;
        };
        let start = keys[cursor..]
            .iter()
            .position(|&key| key == first)
            .map(|offset| cursor + offset);
        match start {
            Some(start) if keys.get(start..start + gap.len()) == Some(*gap) => {
                if start > cursor {
                    outside.push(cursor..start);
                }
                cursor = start + gap.len();
            }
            _ => {
                in_stretches = false;
                break;
            }
        }
    }
    let gap_total: usize = gaps.iter().map(|gap| gap.len()).sum();
    if in_stretches {
        if cursor < keys.len() {
            outside.push(cursor..keys.len());
        }
        if outside.is_empty() {
            return;
        }
        let len: usize = outside.iter().map(Range::len).sum();
        out.reserve(len);
        if gap_total <= 16 {
            let mut small = SmallVec::<[u64; 16]>::new();
            for gap in gaps {
                small.extend_from_slice(gap);
            }
            out.extend(
                outside
                    .iter()
                    .flat_map(|range| keys[range.clone()].iter().copied())
                    .filter(|key| !small.contains(key)),
            );
            return;
        }
        scratch.clear();
        scratch.extend(gaps.iter().flat_map(|gap| gap.iter().copied()));
        out.extend(
            outside
                .iter()
                .flat_map(|range| keys[range.clone()].iter().copied())
                .filter(|key| !scratch.contains(key)),
        );
        scratch.clear();
        return;
    }
    if gap_total <= 16 {
        let mut small = SmallVec::<[u64; 16]>::new();
        for gap in gaps {
            small.extend_from_slice(gap);
        }
        out.reserve(keys.len());
        out.extend(keys.iter().copied().filter(|key| !small.contains(key)));
        return;
    }
    scratch.clear();
    scratch.extend(gaps.iter().flat_map(|gap| gap.iter().copied()));
    out.reserve(keys.len());
    out.extend(keys.iter().copied().filter(|key| !scratch.contains(key)));
    scratch.clear();
}

pub(crate) fn kept_keys<'a>(
    keys: &[u64],
    gaps: impl Iterator<Item = &'a [u64]> + Clone,
    scratch: &mut FxHashSet<u64>,
) -> Vec<u64> {
    scratch.clear();
    let mut outside: SmallVec<[Range<usize>; 4]> = SmallVec::new();
    let mut cursor = 0;
    let mut in_stretches = true;
    let mut gap_total = 0usize;
    for gap in gaps.clone() {
        gap_total += gap.len();
        let Some(&first) = gap.first() else {
            continue;
        };
        let start = keys[cursor..]
            .iter()
            .position(|&key| key == first)
            .map(|offset| cursor + offset);
        match start {
            Some(start) if keys.get(start..start + gap.len()) == Some(gap) => {
                if start > cursor {
                    outside.push(cursor..start);
                }
                cursor = start + gap.len();
            }
            _ => {
                in_stretches = false;
                break;
            }
        }
    }

    if cursor < keys.len() {
        outside.push(cursor..keys.len());
    }
    if in_stretches && outside.is_empty() {
        return Vec::new();
    }
    let mut kept = Vec::with_capacity(keys.len());
    if !in_stretches {
        let gap_total: usize = gaps.clone().map(|gap| gap.len()).sum();
        if gap_total <= 16 {
            let mut small = SmallVec::<[u64; 16]>::new();
            for gap in gaps {
                small.extend_from_slice(gap);
            }
            kept.extend(keys.iter().copied().filter(|key| !small.contains(key)));
            return kept;
        }
        scratch.extend(gaps.flatten().copied());
        kept.extend(keys.iter().copied().filter(|key| !scratch.contains(key)));
        scratch.clear();
        return kept;
    }
    if gap_total <= 16 {
        let mut small = SmallVec::<[u64; 16]>::new();
        for gap in gaps {
            small.extend_from_slice(gap);
        }
        kept.extend(
            outside
                .iter()
                .flat_map(|range| keys[range.clone()].iter().copied())
                .filter(|key| !small.contains(key)),
        );
        return kept;
    }
    if outside.iter().map(Range::len).sum::<usize>() > keys.len() / 2 {
        scratch.extend(gaps.flatten().copied());
        kept.extend(keys.iter().copied().filter(|key| !scratch.contains(key)));
        scratch.clear();
        return kept;
    }
    scratch.extend(
        outside
            .iter()
            .flat_map(|range| keys[range.clone()].iter().copied()),
    );
    for key in gaps.flatten() {
        scratch.remove(key);
        if scratch.is_empty() {
            break;
        }
    }
    kept.extend(
        outside
            .iter()
            .flat_map(|range| keys[range.clone()].iter().copied())
            .filter(|key| scratch.contains(key)),
    );
    scratch.clear();
    kept
}

#[cfg(test)]
mod dashboard_splice_tests {
    use crate::TextAlign;
    use crate::{
        App, AppContext as _, Bounds, Context, CursorStyle, Element, ElementId,
        ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId,
        InspectorElementId, InteractiveElement as _, IntoElement, LayoutId, MouseButton, PaintQuad,
        ParentElement as _, Pixels, Point, Render, ShapedLine, SharedString,
        StatefulInteractiveElement as _, Style, Styled as _, TestAppContext, TextRun,
        UTF16Selection, Window, div, fill, hsla, img, point, px, relative, rgb, rgba, size, white,
    };
    use std::{
        cell::Cell,
        ops::Range,
        path::PathBuf,
        rc::Rc,
        sync::atomic::{AtomicU64, Ordering},
        time::Instant,
    };

    struct BenchTextInput {
        focus_handle: FocusHandle,
        content: SharedString,
        placeholder: SharedString,
        selected_range: Range<usize>,
        last_layout: Option<ShapedLine>,
        last_bounds: Option<Bounds<Pixels>>,
        renders: Rc<Cell<usize>>,
    }

    impl BenchTextInput {
        fn new(initial: &str, renders: Rc<Cell<usize>>, cx: &mut Context<Self>) -> Self {
            let end = initial.len();
            Self {
                focus_handle: cx.focus_handle(),
                content: initial.to_string().into(),
                placeholder: SharedString::default(),
                selected_range: end..end,
                last_layout: None,
                last_bounds: None,
                renders,
            }
        }

        fn type_char(&mut self, ch: &str, cx: &mut Context<Self>) {
            let end = self.selected_range.end;
            let mut next = self.content[..self.selected_range.start].to_owned();
            next.push_str(ch);
            next.push_str(&self.content[end..]);
            let cursor = self.selected_range.start + ch.len();
            self.content = next.into();
            self.selected_range = cursor..cursor;
            cx.notify();
        }

        fn backspace(&mut self, cx: &mut Context<Self>) {
            if self.content.is_empty() {
                return;
            }
            let prev = self.content[..self.selected_range.end]
                .char_indices()
                .next_back()
                .map_or(0, |(idx, _)| idx);
            let mut next = self.content[..prev].to_owned();
            next.push_str(&self.content[self.selected_range.end..]);
            self.content = next.into();
            self.selected_range = prev..prev;
            cx.notify();
        }
    }

    impl Focusable for BenchTextInput {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl EntityInputHandler for BenchTextInput {
        fn text_for_range(
            &mut self,
            range_utf16: Range<usize>,
            actual_range: &mut Option<Range<usize>>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<String> {
            let start = range_utf16.start.min(self.content.len());
            let end = range_utf16.end.min(self.content.len());
            *actual_range = Some(start..end);
            Some(self.content[start..end].to_string())
        }

        fn selected_text_range(
            &mut self,
            _: bool,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<UTF16Selection> {
            Some(UTF16Selection {
                range: self.selected_range.clone(),
                reversed: false,
            })
        }

        fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
            None
        }

        fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

        fn replace_text_in_range(
            &mut self,
            range_utf16: Option<Range<usize>>,
            new_text: &str,
            _: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let range = range_utf16.unwrap_or_else(|| self.selected_range.clone());
            let mut next = self.content[..range.start].to_owned();
            next.push_str(new_text);
            next.push_str(&self.content[range.end..]);
            let cursor = range.start + new_text.len();
            self.content = next.into();
            self.selected_range = cursor..cursor;
            cx.notify();
        }

        fn replace_and_mark_text_in_range(
            &mut self,
            range_utf16: Option<Range<usize>>,
            new_text: &str,
            _: Option<Range<usize>>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            self.replace_text_in_range(range_utf16, new_text, window, cx);
        }

        fn bounds_for_range(
            &mut self,
            range_utf16: Range<usize>,
            bounds: Bounds<Pixels>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<Bounds<Pixels>> {
            let last_layout = self.last_layout.as_ref()?;
            Some(Bounds::from_corners(
                point(
                    bounds.left() + last_layout.x_for_index(range_utf16.start),
                    bounds.top(),
                ),
                point(
                    bounds.left() + last_layout.x_for_index(range_utf16.end),
                    bounds.bottom(),
                ),
            ))
        }

        fn character_index_for_point(
            &mut self,
            point: Point<Pixels>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<usize> {
            let line_point = self.last_bounds?.localize(&point)?;
            let last_layout = self.last_layout.as_ref()?;
            last_layout.index_for_x(point.x - line_point.x)
        }
    }

    struct BenchTextElement {
        input: Entity<BenchTextInput>,
    }

    struct BenchPrepaintState {
        line: Option<ShapedLine>,
        cursor: Option<PaintQuad>,
        selection: Option<PaintQuad>,
    }

    impl Element for BenchTextElement {
        type RequestLayoutState = ();
        type PrepaintState = BenchPrepaintState;

        fn id(&self) -> Option<ElementId> {
            None
        }

        fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, Self::RequestLayoutState) {
            let mut style = Style::default();
            style.size.width = relative(1.).into();
            style.size.height = window.line_height().into();
            (window.request_layout(style, [], cx), ())
        }

        fn prepaint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            _: &mut Self::RequestLayoutState,
            window: &mut Window,
            cx: &mut App,
        ) -> Self::PrepaintState {
            let input = self.input.read(cx);
            let content = input.content.clone();
            let selected_range = input.selected_range.clone();
            let cursor = selected_range.end;
            let style = window.text_style();
            let (display_text, text_color) = if content.is_empty() {
                (input.placeholder.clone(), hsla(0., 0., 0., 0.2))
            } else {
                (content, style.color)
            };
            let runs = vec![TextRun {
                len: display_text.len(),
                font: style.font(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let font_size = style.font_size.to_pixels(window.rem_size());
            let line = window
                .text_system()
                .shape_line(display_text, font_size, &runs, None);
            let cursor_pos = line.x_for_index(cursor);
            let (selection, cursor) = if selected_range.is_empty() {
                (
                    None,
                    Some(fill(
                        Bounds::new(
                            point(bounds.left() + cursor_pos, bounds.top()),
                            size(px(2.), bounds.bottom() - bounds.top()),
                        ),
                        crate::blue(),
                    )),
                )
            } else {
                (
                    Some(fill(
                        Bounds::from_corners(
                            point(
                                bounds.left() + line.x_for_index(selected_range.start),
                                bounds.top(),
                            ),
                            point(
                                bounds.left() + line.x_for_index(selected_range.end),
                                bounds.bottom(),
                            ),
                        ),
                        rgba(0x3311ff30),
                    )),
                    None,
                )
            };
            BenchPrepaintState {
                line: Some(line),
                cursor,
                selection,
            }
        }

        fn paint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            _: &mut Self::RequestLayoutState,
            prepaint: &mut Self::PrepaintState,
            window: &mut Window,
            cx: &mut App,
        ) {
            let focus_handle = self.input.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection);
            }
            let Some(line) = prepaint.line.take() else {
                return;
            };
            if line
                .paint(
                    bounds.origin,
                    window.line_height(),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .is_err()
            {
                return;
            }
            if focus_handle.is_focused(window)
                && let Some(cursor) = prepaint.cursor.take()
            {
                window.paint_quad(cursor);
            }
            self.input.update(cx, |input, _| {
                input.last_layout = Some(line);
                input.last_bounds = Some(bounds);
            });
        }
    }

    impl Render for BenchTextInput {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div()
                .w_full()
                .h(px(32.))
                .border_1()
                .border_color(rgb(0xaaaaaa))
                .flex()
                .key_context("TextInput")
                .track_focus(&self.focus_handle(cx))
                .cursor(CursorStyle::IBeam)
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, _| {}))
                .on_mouse_up(MouseButton::Left, cx.listener(|_, _, _, _| {}))
                .on_mouse_up_out(MouseButton::Left, cx.listener(|_, _, _, _| {}))
                .on_mouse_move(cx.listener(|_, _, _, _| {}))
                .bg(rgb(0xeeeeee))
                .text_color(rgb(0x202124))
                .line_height(px(22.))
                .text_size(px(14.))
                .child(
                    div()
                        .h(px(30.))
                        .w_full()
                        .p(px(4.))
                        .bg(white())
                        .child(BenchTextElement { input: cx.entity() }),
                )
        }
    }

    struct BenchDashboard {
        notes: Entity<BenchTextInput>,
        refresh_count: usize,
        enabled: bool,
        image_paths: Vec<PathBuf>,
        renders: Rc<Cell<usize>>,
    }

    impl Render for BenchDashboard {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div()
                .size_full()
                .bg(rgb(0xffffff))
                .flex()
                .flex_col()
                .text_color(rgb(0x202124))
                .child(
                    div()
                        .h(px(70.))
                        .flex_shrink_0()
                        .px(px(24.))
                        .flex()
                        .items_center()
                        .text_size(px(22.))
                        .child("Project dashboard"),
                )
                .child(
                    div()
                        .h(px(56.))
                        .flex_shrink_0()
                        .px(px(24.))
                        .flex()
                        .items_center()
                        .gap(px(32.))
                        .child(div().w(px(360.)).h(px(40.)).child(self.notes.clone()))
                        .child(
                            div()
                                .id("refresh")
                                .w(px(160.))
                                .h(px(40.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(0xe5e7eb))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_count += 1;
                                    cx.notify();
                                }))
                                .child("Refresh"),
                        )
                        .child(
                            div()
                                .id("toggle")
                                .ml(px(16.))
                                .w(px(160.))
                                .h(px(40.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(if self.enabled { 0xc8e6c9 } else { 0xe5e7eb }))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.enabled = !this.enabled;
                                    cx.notify();
                                }))
                                .child(if self.enabled { "Enabled" } else { "Disabled" }),
                        ),
                )
                .child(
                    div()
                        .h(px(54.))
                        .flex_shrink_0()
                        .px(px(24.))
                        .flex()
                        .items_center()
                        .text_size(px(13.))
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
                        .px(px(24.))
                        .children((1..=1000).map(|number| {
                            let path = self.image_paths[(number - 1) % self.image_paths.len()].clone();
                            div()
                                .h(px(92.))
                                .w_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(16.))
                                .border_b_1()
                                .border_color(rgb(0xdddddd))
                                .px(px(8.))
                                .child(img(path).size(px(64.)))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(div().text_size(px(16.)).child(format!("Project {number}")))
                                        .child(
                                            div()
                                                .text_size(px(13.))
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

    struct TempPngDir(PathBuf);

    impl Drop for TempPngDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_test_pngs(count: usize) -> (TempPngDir, Vec<PathBuf>) {
        static NEXT_DIR: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("gpui-splice-dashboard-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let mut paths = Vec::with_capacity(count);
        for index in 0..count {
            let path = dir.join(format!("dashboard-{index}.png"));
            let image = image::RgbaImage::from_pixel(
                64,
                64,
                image::Rgba([(index * 23) as u8, (index * 47) as u8, 180, 255]),
            );
            image.save(&path).expect("save png");
            paths.push(path);
        }
        (TempPngDir(dir), paths)
    }

    #[crate::test]
    fn dashboard_text_input_splices_clean_parent_and_survives_idle_frames(cx: &mut TestAppContext) {
        let (_dir, paths) = write_test_pngs(10);
        let parent_renders = Rc::new(Cell::new(0));
        let input_renders = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let parent_renders = parent_renders.clone();
            let input_renders = input_renders.clone();
            move |window, cx| {
                window.viewport_size = size(px(1000.), px(700.));
                let notes = cx.new(|cx| BenchTextInput::new("Project notes", input_renders, cx));
                BenchDashboard {
                    notes,
                    refresh_count: 0,
                    enabled: true,
                    image_paths: paths,
                    renders: parent_renders,
                }
            }
        });
        let any_window: crate::AnyWindowHandle = window.into();
        let dashboard = window.entity(cx).unwrap();
        let notes = cx.read(|cx| dashboard.read(cx).notes.clone());

        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(any_window, |_, window, cx| {
            let focus = notes.read(cx).focus_handle.clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();

        let baseline_parent_renders = parent_renders.get();
        let baseline_input_renders = input_renders.get();

        let mut typing_us = Vec::with_capacity(40);
        for step in 0..40 {
            let elapsed = cx
                .update_window(any_window, |_, window, cx| {
                    notes.update(cx, |input, cx| {
                        if step % 2 == 0 {
                            input.type_char("a", cx);
                        } else {
                            input.backspace(cx);
                        }
                    });
                    let start = Instant::now();
                    window.draw(cx).clear(cx);
                    start.elapsed().as_micros()
                })
                .unwrap();
            typing_us.push(elapsed);
        }
        typing_us.sort_unstable();
        let parent_after_typing = parent_renders.get() - baseline_parent_renders;
        let input_after_typing = input_renders.get() - baseline_input_renders;

        let before_idle = parent_renders.get();
        let idle_us = cx
            .update_window(any_window, |_, window, cx| {
                let start = Instant::now();
                window.draw(cx).clear(cx);
                start.elapsed().as_micros()
            })
            .unwrap();
        let idle_after_splice_parent_renders = parent_renders.get() - before_idle;

        let spliced_scene = cx
            .update_window(any_window, |_, window, _| window.describe_rendered_frame())
            .unwrap();
        cx.update_window(any_window, |_, window, cx| {
            window.forget_retained_state();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let full_redraw_scene = cx
            .update_window(any_window, |_, window, _| window.describe_rendered_frame())
            .unwrap();

        let mut refresh_us = Vec::with_capacity(10);
        let refresh_renders_before = parent_renders.get();
        for _ in 0..10 {
            let elapsed = cx
                .update_window(any_window, |_, window, cx| {
                    dashboard.update(cx, |this, cx| {
                        this.refresh_count += 1;
                        cx.notify();
                    });
                    let start = Instant::now();
                    window.draw(cx).clear(cx);
                    start.elapsed().as_micros()
                })
                .unwrap();
            refresh_us.push(elapsed);
        }
        let refresh_renders = parent_renders.get() - refresh_renders_before;
        refresh_us.sort_unstable();

        assert_eq!(spliced_scene, full_redraw_scene);
        assert_eq!(parent_after_typing, 0);
        assert_eq!(input_after_typing, 40);
        assert_eq!(idle_after_splice_parent_renders, 0);
        assert_eq!(refresh_renders, 10);
        let _ = (idle_us, &typing_us, &refresh_us);
        if std::env::var_os("GPUI_BENCH_SPLICE").is_some() {
            eprintln!(
                "SPLICE_BENCH: typing_min={}us typing_median={}us typing_p95={}us idle={}us refresh_median={}us refresh_p95={}us",
                typing_us[0],
                typing_us[typing_us.len() / 2],
                typing_us[typing_us.len() * 95 / 100],
                idle_us,
                refresh_us[refresh_us.len() / 2],
                refresh_us[refresh_us.len() * 95 / 100],
            );
        }
    }

    #[crate::test]
    fn clean_parent_splices_child_inside_image_cache_element(cx: &mut TestAppContext) {
        let parent_renders = Rc::new(Cell::new(0));
        let input_renders = Rc::new(Cell::new(0));
        let cache_loads = Rc::new(Cell::new(0));
        struct SpyImageCache {
            loads: Rc<Cell<usize>>,
        }
        impl crate::ImageCache for SpyImageCache {
            fn load(
                &mut self,
                _: &crate::Resource,
                _: &mut Window,
                _: &mut App,
            ) -> Option<
                std::result::Result<std::sync::Arc<crate::RenderImage>, crate::ImageCacheError>,
            > {
                self.loads.set(self.loads.get() + 1);
                None
            }
        }
        struct ImageChild {
            step: usize,
            notes: Entity<BenchTextInput>,
        }
        impl Render for ImageChild {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .w(px(360.))
                    .h(px(40.))
                    .child(self.notes.clone())
                    .child(
                        crate::img(crate::ImageSource::Resource(crate::Resource::Embedded(
                            format!("splice-test-{}.png", self.step).into(),
                        )))
                        .w(px(16.))
                        .h(px(16.)),
                    )
            }
        }
        struct CachedImageParent {
            cache: Entity<SpyImageCache>,
            child: Entity<ImageChild>,
            renders: Rc<Cell<usize>>,
        }
        impl Render for CachedImageParent {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.renders.set(self.renders.get() + 1);
                crate::image_cache(self.cache.clone())
                    .size_full()
                    .child(div().w(px(360.)).h(px(40.)).child(self.child.clone()))
            }
        }
        let window = cx.add_window({
            let parent_renders = parent_renders.clone();
            let input_renders = input_renders.clone();
            let cache_loads = cache_loads.clone();
            move |window, cx| {
                window.viewport_size = size(px(800.), px(600.));
                let notes = cx.new(|cx| BenchTextInput::new("hello", input_renders, cx));
                CachedImageParent {
                    cache: cx.new(|_| SpyImageCache { loads: cache_loads }),
                    child: cx.new(|_| ImageChild { step: 0, notes }),
                    renders: parent_renders,
                }
            }
        });
        let any_window: crate::AnyWindowHandle = window.into();
        let parent = window.entity(cx).unwrap();
        let child = cx.read(|cx| parent.read(cx).child.clone());
        let notes = cx.read(|cx| child.read(cx).notes.clone());
        cx.update_window(any_window, |_, window, cx| {
            let focus = notes.read(cx).focus_handle.clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let baseline = parent_renders.get();
        let loads_before = cache_loads.get();
        assert!(loads_before > 0);
        for step in 1..=6 {
            cx.update_window(any_window, |_, window, cx| {
                child.update(cx, |child, cx| {
                    child.step = step;
                    cx.notify();
                });
                notes.update(cx, |input, cx| {
                    if step % 2 == 0 {
                        input.type_char("x", cx);
                    } else {
                        input.backspace(cx);
                    }
                });
                window.draw(cx).clear(cx);
            })
            .unwrap();
        }
        cx.update_window(any_window, |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert_eq!(parent_renders.get(), baseline);
        assert!(cache_loads.get() > loads_before);
    }
}
