use crate::{
    AbsoluteLength, AvailableSpace, Background, BackgroundTag, Bounds, CornersRefinement,
    ElementId, Fill, Hsla, MonochromeSprite, Pixels, Point, Quad, ScaledPixels, Size,
    SubpixelSprite, Visibility, Window,
    elements::{Div, InteractiveElement as _, Stateful},
    scene::{PaintOperation, Primitive},
};
use collections::FxHashMap;
use std::ops::Range;

#[derive(Default)]
pub(crate) struct RowPaintCache {
    lists: Vec<(u64, ListCache)>,
    pub(crate) uncarried_count: u64,
}

struct ListCache {
    scale_bits: u32,
    rem_bits: u32,
    font_generation: usize,
    available_space: Size<AvailableSpace>,
    text_style: std::rc::Rc<crate::TextStyle>,
    prev_frame: u64,
    last_frame: u64,
    rows: FxHashMap<ElementId, usize>,
    entries: Vec<CachedRow>,
    free: Vec<usize>,
    batch: BatchSnapshot,
}

#[derive(Clone, Copy, PartialEq)]
struct BatchRowKey {
    slot: usize,
    origin: Point<Pixels>,
    generation: u64,
}

#[derive(Default)]
struct BatchSnapshot {
    valid: bool,
    start_row: usize,
    clip: Bounds<ScaledPixels>,
    rows: Vec<BatchRowKey>,
    bounds_orders: Vec<(Bounds<ScaledPixels>, u32)>,
    row_has_quad: Vec<bool>,
    quads: Vec<Quad>,
    quad_row_indices: Vec<usize>,
    quad_op_indices: Vec<usize>,
    quads_order_monotonic: bool,
    layer_starts: Vec<Option<Bounds<ScaledPixels>>>,
    row_mono_ranges: Vec<Range<usize>>,
    row_subpixel_ranges: Vec<Range<usize>>,
    ops_mono: Vec<MonochromeSprite>,
    ops_subpixel: Vec<SubpixelSprite>,
    mono_sorted: Vec<MonochromeSprite>,
    subpixel_sorted: Vec<SubpixelSprite>,
    total_ops: usize,
    last_scene_frame: u64,
    last_prefix_ops: usize,
    last_prefix_quads: usize,
    last_end_ops: usize,
    last_end_quads: usize,
    last_prefix_ordered: bool,
}

struct CachedRow {
    id: ElementId,
    alive: bool,
    generation: u64,
    last_frame: u64,
    origin: Point<Pixels>,
    clip: Bounds<ScaledPixels>,
    fully_contained: bool,
    corner_radii: CornersRefinement<AbsoluteLength>,
    has_quad: bool,
    quad: Option<Quad>,
    quad_clipped: Bounds<ScaledPixels>,
    layer_bounds: Option<Bounds<ScaledPixels>>,
    sprites_bounds: Bounds<ScaledPixels>,
    mono: Vec<MonochromeSprite>,
    subpixel: Vec<SubpixelSprite>,
}

pub(crate) struct SimpleRowRef<'a> {
    pub(crate) id: &'a ElementId,
    pub(crate) bg: Option<Hsla>,
    pub(crate) corner_radii: &'a CornersRefinement<AbsoluteLength>,
}

pub(crate) enum RowPaintPlan {
    Normal,
    Replay {
        slot: usize,
        origin: Point<Pixels>,
        bg: Option<Hsla>,
        prepainted: bool,
    },
    Record {
        id: ElementId,
        origin: Point<Pixels>,
        clip: Bounds<ScaledPixels>,
        fully_contained: bool,
        corner_radii: CornersRefinement<AbsoluteLength>,
        has_quad: bool,
    },
}

#[inline]
fn contains_bounds(outer: Bounds<ScaledPixels>, inner: Bounds<ScaledPixels>) -> bool {
    inner.origin.x >= outer.origin.x
        && inner.origin.y >= outer.origin.y
        && inner.origin.x + inner.size.width <= outer.origin.x + outer.size.width
        && inner.origin.y + inner.size.height <= outer.origin.y + outer.size.height
}

#[inline]
fn translate_bounds(
    bounds: Bounds<ScaledPixels>,
    delta: Point<ScaledPixels>,
) -> Bounds<ScaledPixels> {
    Bounds {
        origin: bounds.origin + delta,
        size: bounds.size,
    }
}

pub(crate) fn inspect_simple_div<'a>(div: &'a mut Div) -> Option<SimpleRowRef<'a>> {
    if div.extra.0.as_deref().is_some_and(|e| e.rare.is_some()) {
        return None;
    }
    match &mut div.children {
        crate::elements::DivChildren::Empty | crate::elements::DivChildren::Text(_) => {}
        crate::elements::DivChildren::One(child) => {
            let tid = (*child.0.inner_element()).type_id();
            if tid != std::any::TypeId::of::<crate::SharedString>()
                && tid != std::any::TypeId::of::<&'static str>()
                && tid != std::any::TypeId::of::<crate::Empty>()
            {
                return None;
            }
        }
        _ => return None,
    }
    let i = div.interactivity();
    let id = i.element_id.as_ref()?;
    let base = i.base_style.as_ref();
    if i.focusable
        || i.tab_group
        || i.tab_stop
        || i.tracked_focus_handle.is_some()
        || i.tracked_scroll_handle.is_some()
        || i.scroll_offset.is_some()
        || i.scroll_anchor.is_some()
        || i.group.is_some()
        || i.key_context.is_some()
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
        || i.hitbox_behavior != crate::HitboxBehavior::Normal
        || !i.a11y_action_listeners.is_empty()
        || i.a11y_synthetic_children.is_some()
        || i.report_active_descendant_focus
        || i.override_role.is_some()
    {
        return None;
    }
    #[cfg(any(test, all(debug_assertions, feature = "test-support")))]
    if i.debug_selector.is_some() {
        return None;
    }
    if base.visibility == Some(Visibility::Hidden)
        || base.display == Some(crate::Display::None)
        || base.opacity.is_some()
        || base.opacity_group.is_some()
        || base.box_shadow.is_some()
        || base.border_color.is_some()
        || base.border_widths.top.is_some()
        || base.border_widths.right.is_some()
        || base.border_widths.bottom.is_some()
        || base.border_widths.left.is_some()
        || base.overflow.x.is_some()
        || base.overflow.y.is_some()
        || base.mouse_cursor.is_some()
        || base.scale.is_some()
        || base.scale_xy.is_some()
        || base.rotation.is_some()
        || base.text.is_some()
    {
        return None;
    }
    #[cfg(debug_assertions)]
    if base.debug.unwrap_or(false) || base.debug_below.unwrap_or(false) {
        return None;
    }
    let bg = match &base.background {
        None => None,
        Some(Fill::Color(color)) => {
            if color.tag != BackgroundTag::Solid {
                return None;
            }
            if color.is_transparent() {
                None
            } else {
                Some(color.solid)
            }
        }
    };
    Some(SimpleRowRef {
        id,
        bg,
        corner_radii: &base.corner_radii,
    })
}

pub(crate) fn with_simple_row<R>(
    item: &mut crate::AnyElement,
    f: impl FnOnce(SimpleRowRef<'_>) -> R,
) -> Option<R> {
    if let Some(stateful) = item.downcast_mut::<Stateful<Div>>() {
        return inspect_simple_div(&mut stateful.element).map(f);
    }
    if let Some(div) = item.downcast_mut::<Div>() {
        return inspect_simple_div(div).map(f);
    }
    None
}

#[inline]
fn apply_bg(q: &mut Quad, bg: Option<Hsla>) {
    if let Some(color) = bg {
        let b: Background = color.into();
        if q.background != b {
            q.background = b;
            q.border_color = color;
            q.border_color.a = 0.;
        }
    }
}

fn emit_batch(batch: &BatchSnapshot, scene: &mut crate::Scene) {
    scene.quads.extend_from_slice(&batch.quads);
    scene
        .monochrome_sprites
        .extend_from_slice(&batch.mono_sorted);
    if !batch.subpixel_sorted.is_empty() {
        scene
            .subpixel_sprites
            .extend_from_slice(&batch.subpixel_sorted);
    }
    scene.paint_operations.reserve(batch.total_ops);
    let mut qi = 0usize;
    if batch.subpixel_sorted.is_empty() {
        for row_ix in 0..batch.rows.len() {
            if batch.row_has_quad[row_ix] {
                let q = batch.quads[qi];
                qi += 1;
                scene
                    .paint_operations
                    .push(PaintOperation::Primitive(Primitive::Quad(q)));
            }
            if let Some(lb) = batch.layer_starts[row_ix] {
                scene.paint_operations.push(PaintOperation::StartLayer(lb));
                let mr = batch.row_mono_ranges[row_ix].clone();
                scene.paint_operations.extend(
                    batch.ops_mono[mr]
                        .iter()
                        .map(|&s| PaintOperation::Primitive(Primitive::MonochromeSprite(s))),
                );
                scene.paint_operations.push(PaintOperation::EndLayer);
            }
        }
    } else {
        for row_ix in 0..batch.rows.len() {
            if batch.row_has_quad[row_ix] {
                let q = batch.quads[qi];
                qi += 1;
                scene
                    .paint_operations
                    .push(PaintOperation::Primitive(Primitive::Quad(q)));
            }
            if let Some(lb) = batch.layer_starts[row_ix] {
                scene.paint_operations.push(PaintOperation::StartLayer(lb));
                let mr = batch.row_mono_ranges[row_ix].clone();
                if !mr.is_empty() {
                    scene.paint_operations.extend(
                        batch.ops_mono[mr]
                            .iter()
                            .map(|&s| PaintOperation::Primitive(Primitive::MonochromeSprite(s))),
                    );
                }
                let sr = batch.row_subpixel_ranges[row_ix].clone();
                if !sr.is_empty() {
                    scene.paint_operations.extend(
                        batch.ops_subpixel[sr]
                            .iter()
                            .map(|&s| PaintOperation::Primitive(Primitive::SubpixelSprite(s))),
                    );
                }
                scene.paint_operations.push(PaintOperation::EndLayer);
            }
        }
    }
}

fn prefix_quads_ordered(scene_quads: &[Quad], batch_quads: &[Quad]) -> bool {
    let limit = batch_quads.first().map_or(u32::MAX, |q| q.order);
    let mut prev_o = 0u32;
    for q in scene_quads {
        if q.order < prev_o || q.order > limit {
            return false;
        }
        prev_o = q.order;
    }
    true
}

fn try_steal_previous_scene(
    batch: &mut BatchSnapshot,
    prev_frame: u64,
    plans: &[RowPaintPlan],
    frame: u64,
    scene: &mut crate::Scene,
    prev_scene: &mut crate::Scene,
) -> bool {
    let pq = batch.last_prefix_quads;
    let po = batch.last_prefix_ops;
    let steal_sprites = scene.monochrome_sprites.is_empty() && scene.subpixel_sprites.is_empty();
    if batch.last_scene_frame != prev_frame
        || !batch.quads_order_monotonic
        || !batch.last_prefix_ordered
        || scene.paint_operations.len() != po
        || scene.quads.len() != pq
        || !scene.polychrome_sprites.is_empty()
        || !scene.shadows.is_empty()
        || !scene.paths.is_empty()
        || !scene.underlines.is_empty()
        || !scene.surfaces.is_empty()
        || !scene.native_views.is_empty()
        || !scene.animations.is_empty()
        || !scene.layers.frames.is_empty()
        || prev_scene.paint_operations.len() != batch.last_end_ops
        || prev_scene.quads.len() != batch.last_end_quads
        || (steal_sprites
            && (prev_scene.monochrome_sprites.len() != batch.mono_sorted.len()
                || prev_scene.subpixel_sprites.len() != batch.subpixel_sorted.len()))
        || !prev_scene.polychrome_sprites.is_empty()
        || !prev_scene.shadows.is_empty()
        || !prev_scene.paths.is_empty()
        || !prev_scene.underlines.is_empty()
        || !prev_scene.surfaces.is_empty()
        || !prev_scene.native_views.is_empty()
        || !prev_scene.animations.is_empty()
        || !prev_scene.layers.frames.is_empty()
        || !prev_scene.composites_without_effects()
        || !prev_scene.fast_rounded_clip.scopes.is_empty()
        || !prev_scene.fast_popups.operations.is_empty()
        || !prefix_quads_ordered(&scene.quads, &batch.quads)
    {
        return false;
    }
    prev_scene.quads[..pq].copy_from_slice(&scene.quads[..pq]);
    for (dst, src) in prev_scene.paint_operations[..po]
        .iter_mut()
        .zip(scene.paint_operations.drain(..))
    {
        *dst = src;
    }
    for (qi, (&row_ix, &op_idx)) in batch
        .quad_row_indices
        .iter()
        .zip(batch.quad_op_indices.iter())
        .enumerate()
    {
        if let RowPaintPlan::Replay {
            bg: Some(color), ..
        } = plans[row_ix]
        {
            let b: Background = color.into();
            let q = &mut prev_scene.quads[pq + qi];
            if q.background != b {
                q.background = b;
                q.border_color = color;
                q.border_color.a = 0.;
                if let PaintOperation::Primitive(Primitive::Quad(op_q)) =
                    &mut prev_scene.paint_operations[po + op_idx]
                {
                    op_q.background = b;
                    op_q.border_color = q.border_color;
                }
            }
        }
    }
    std::mem::swap(&mut scene.quads, &mut prev_scene.quads);
    if steal_sprites {
        std::mem::swap(
            &mut scene.monochrome_sprites,
            &mut prev_scene.monochrome_sprites,
        );
        std::mem::swap(
            &mut scene.subpixel_sprites,
            &mut prev_scene.subpixel_sprites,
        );
    } else {
        scene
            .monochrome_sprites
            .extend_from_slice(&batch.mono_sorted);
        if !batch.subpixel_sorted.is_empty() {
            scene
                .subpixel_sprites
                .extend_from_slice(&batch.subpixel_sorted);
        }
    }
    std::mem::swap(
        &mut scene.paint_operations,
        &mut prev_scene.paint_operations,
    );
    prev_scene.quads.clear();
    batch.last_scene_frame = frame;
    true
}

fn replay_stationary_batch(
    list: &mut ListCache,
    plans: &[RowPaintPlan],
    start_row: usize,
    clip: Bounds<ScaledPixels>,
    frame: u64,
    scene: &mut crate::Scene,
    steal_prev: Option<&mut crate::Scene>,
) {
    let prev_frame = list.prev_frame;
    let entries = &mut list.entries;
    let batch = &mut list.batch;
    let mut hit = batch.valid && batch.clip == clip && batch.rows.len() == plans.len();
    if hit {
        for (key, plan) in batch.rows.iter().zip(plans.iter()) {
            let RowPaintPlan::Replay { slot, origin, .. } = *plan else {
                hit = false;
                break;
            };
            if key.slot != slot
                || key.origin != origin
                || key.generation != entries[slot].generation
            {
                hit = false;
                break;
            }
        }
    }
    if hit {
        let mut mismatch_at = None;
        for (idx, (b, expected)) in batch.bounds_orders.iter_mut().enumerate() {
            let actual = scene.primitive_bounds.insert(*b);
            if actual != *expected {
                *expected = actual;
                mismatch_at = Some(idx);
                break;
            }
        }
        if mismatch_at.is_none()
            && let Some(prev_scene) = steal_prev
            && try_steal_previous_scene(batch, prev_frame, plans, frame, scene, prev_scene)
        {
            for key in &batch.rows {
                entries[key.slot].last_frame = frame;
            }
            return;
        }
        if let Some(start) = mismatch_at {
            for (b, expected) in &mut batch.bounds_orders[start + 1..] {
                *expected = scene.primitive_bounds.insert(*b);
            }
            let mut bi = 0usize;
            let mut qi = 0usize;
            let mut prev_q_order = 0u32;
            batch.quads_order_monotonic = true;
            batch.mono_sorted.clear();
            batch.subpixel_sorted.clear();
            for row_ix in 0..batch.rows.len() {
                if batch.row_has_quad[row_ix] {
                    let q_order = batch.bounds_orders[bi].1;
                    bi += 1;
                    batch.quads_order_monotonic &= q_order >= prev_q_order;
                    prev_q_order = q_order;
                    batch.quads[qi].order = q_order;
                    qi += 1;
                }
                let mr = batch.row_mono_ranges[row_ix].clone();
                let sr = batch.row_subpixel_ranges[row_ix].clone();
                if !mr.is_empty() || !sr.is_empty() {
                    let s_order = batch.bounds_orders[bi].1;
                    bi += 1;
                    for s in &mut batch.ops_mono[mr.clone()] {
                        s.order = s_order;
                    }
                    batch.mono_sorted.extend_from_slice(&batch.ops_mono[mr]);
                    for s in &mut batch.ops_subpixel[sr.clone()] {
                        s.order = s_order;
                    }
                    batch
                        .subpixel_sorted
                        .extend_from_slice(&batch.ops_subpixel[sr]);
                }
            }
            batch
                .mono_sorted
                .sort_by_key(|s| (s.order, s.tile.texture_id.index, s.tile.tile_id.0));
            batch
                .subpixel_sorted
                .sort_by_key(|s| (s.order, s.tile.texture_id.index, s.tile.tile_id.0));
        }
        for (&row_ix, q) in batch.quad_row_indices.iter().zip(batch.quads.iter_mut()) {
            if let RowPaintPlan::Replay { bg, .. } = plans[row_ix] {
                apply_bg(q, bg);
            }
        }
        batch.last_prefix_ordered = prefix_quads_ordered(&scene.quads, &batch.quads);
        batch.last_prefix_ops = scene.paint_operations.len();
        batch.last_prefix_quads = scene.quads.len();
        emit_batch(batch, scene);
        batch.last_end_ops = scene.paint_operations.len();
        batch.last_end_quads = scene.quads.len();
        batch.last_scene_frame = frame;
        for key in &batch.rows {
            entries[key.slot].last_frame = frame;
        }
        return;
    }

    batch.valid = false;
    batch.start_row = start_row;
    batch.clip = clip;
    batch.rows.clear();
    batch.bounds_orders.clear();
    batch.row_has_quad.clear();
    batch.quads.clear();
    batch.quad_row_indices.clear();
    batch.quad_op_indices.clear();
    batch.quads_order_monotonic = true;
    batch.layer_starts.clear();
    batch.row_mono_ranges.clear();
    batch.row_subpixel_ranges.clear();
    batch.ops_mono.clear();
    batch.ops_subpixel.clear();
    batch.mono_sorted.clear();
    batch.subpixel_sorted.clear();
    batch.total_ops = 0;
    let mut prev_q_order = 0u32;

    for (row_ix, plan) in plans.iter().enumerate() {
        let RowPaintPlan::Replay {
            slot, origin, bg, ..
        } = *plan
        else {
            continue;
        };
        let entry = &mut entries[slot];
        entry.last_frame = frame;
        batch.rows.push(BatchRowKey {
            slot,
            origin,
            generation: entry.generation,
        });
        if let Some(mut q) = entry.quad {
            let q_clipped = if entry.clip == clip {
                entry.quad_clipped
            } else {
                q.bounds.intersect(&clip)
            };
            if !q_clipped.is_empty() {
                let q_order = scene.primitive_bounds.insert(q_clipped);
                batch.quads_order_monotonic &= q_order >= prev_q_order;
                prev_q_order = q_order;
                batch.bounds_orders.push((q_clipped, q_order));
                q.order = q_order;
                q.content_mask.bounds = clip;
                apply_bg(&mut q, bg);
                batch.row_has_quad.push(true);
                batch.quad_row_indices.push(row_ix);
                batch.quad_op_indices.push(batch.total_ops);
                batch.quads.push(q);
                batch.total_ops += 1;
            } else {
                batch.row_has_quad.push(false);
            }
        } else {
            batch.row_has_quad.push(false);
        }
        if !entry.mono.is_empty() || !entry.subpixel.is_empty() {
            let lb = entry.layer_bounds.unwrap();
            let s_order = scene.primitive_bounds.insert(entry.sprites_bounds);
            batch.bounds_orders.push((entry.sprites_bounds, s_order));
            batch.layer_starts.push(Some(lb));
            let m0 = batch.ops_mono.len();
            for &s in &entry.mono {
                let mut s = s;
                s.order = s_order;
                s.content_mask.bounds = clip;
                batch.ops_mono.push(s);
            }
            let m1 = batch.ops_mono.len();
            batch.row_mono_ranges.push(m0..m1);
            batch.mono_sorted.extend_from_slice(&batch.ops_mono[m0..m1]);
            let s0 = batch.ops_subpixel.len();
            for &s in &entry.subpixel {
                let mut s = s;
                s.order = s_order;
                s.content_mask.bounds = clip;
                batch.ops_subpixel.push(s);
            }
            let s1 = batch.ops_subpixel.len();
            batch.row_subpixel_ranges.push(s0..s1);
            batch
                .subpixel_sorted
                .extend_from_slice(&batch.ops_subpixel[s0..s1]);
            batch.total_ops += 2 + (m1 - m0) + (s1 - s0);
        } else if let Some(lb) = entry.layer_bounds {
            batch.layer_starts.push(Some(lb));
            batch.row_mono_ranges.push(0..0);
            batch.row_subpixel_ranges.push(0..0);
            batch.total_ops += 2;
        } else {
            batch.layer_starts.push(None);
            batch.row_mono_ranges.push(0..0);
            batch.row_subpixel_ranges.push(0..0);
        }
    }
    batch
        .mono_sorted
        .sort_by_key(|s| (s.order, s.tile.texture_id.index, s.tile.tile_id.0));
    batch
        .subpixel_sorted
        .sort_by_key(|s| (s.order, s.tile.texture_id.index, s.tile.tile_id.0));
    batch.valid = true;
    batch.last_prefix_ordered = prefix_quads_ordered(&scene.quads, &batch.quads);
    batch.last_prefix_ops = scene.paint_operations.len();
    batch.last_prefix_quads = scene.quads.len();
    emit_batch(batch, scene);
    batch.last_end_ops = scene.paint_operations.len();
    batch.last_end_quads = scene.quads.len();
    batch.last_scene_frame = frame;
}

fn replay_row_direct(
    entry: &mut CachedRow,
    origin: Point<Pixels>,
    bg: Option<Hsla>,
    clip: Bounds<ScaledPixels>,
    scale_factor: f32,
    frame: u64,
    scene: &mut crate::Scene,
) {
    let delta = if origin == entry.origin {
        Point::default()
    } else {
        (origin - entry.origin).scale(scale_factor)
    };
    let moved = delta != Point::default();
    if let Some(mut q) = entry.quad {
        if moved {
            q.bounds.origin += delta;
        }
        q.content_mask.bounds = clip;
        apply_bg(&mut q, bg);
        let q_clipped = if !moved && entry.clip == clip {
            entry.quad_clipped
        } else if entry.fully_contained && contains_bounds(clip, q.bounds) {
            q.bounds
        } else {
            q.bounds.intersect(&clip)
        };
        if !q_clipped.is_empty() {
            let q_order = scene.primitive_bounds.insert(q_clipped);
            q.order = q_order;
            scene.quads.push(q);
            scene
                .paint_operations
                .push(PaintOperation::Primitive(Primitive::Quad(q)));
        }
    }
    if !entry.mono.is_empty() || !entry.subpixel.is_empty() {
        let mut lb = entry.layer_bounds.unwrap();
        if moved {
            lb.origin += delta;
        }
        let s_bounds = if moved {
            translate_bounds(entry.sprites_bounds, delta)
        } else {
            entry.sprites_bounds
        };
        let all_in_clip = (!moved && entry.clip == clip)
            || (entry.fully_contained && contains_bounds(clip, s_bounds));
        if all_in_clip {
            let s_order = scene.primitive_bounds.insert(s_bounds);
            scene.paint_operations.push(PaintOperation::StartLayer(lb));
            if !entry.mono.is_empty() {
                scene.monochrome_sprites.reserve(entry.mono.len());
                scene.paint_operations.reserve(entry.mono.len() + 1);
                for &s in &entry.mono {
                    let mut s = s;
                    s.order = s_order;
                    if moved {
                        s.bounds.origin += delta;
                    }
                    s.content_mask.bounds = clip;
                    scene.monochrome_sprites.push(s);
                    scene
                        .paint_operations
                        .push(PaintOperation::Primitive(Primitive::MonochromeSprite(s)));
                }
            }
            if !entry.subpixel.is_empty() {
                scene.subpixel_sprites.reserve(entry.subpixel.len());
                scene.paint_operations.reserve(entry.subpixel.len() + 1);
                for &s in &entry.subpixel {
                    let mut s = s;
                    s.order = s_order;
                    if moved {
                        s.bounds.origin += delta;
                    }
                    s.content_mask.bounds = clip;
                    scene.subpixel_sprites.push(s);
                    scene
                        .paint_operations
                        .push(PaintOperation::Primitive(Primitive::SubpixelSprite(s)));
                }
            }
            scene.paint_operations.push(PaintOperation::EndLayer);
        } else {
            scene.push_layer(lb);
            for &s in &entry.mono {
                let mut s = s;
                s.order = 0;
                if moved {
                    s.bounds.origin += delta;
                }
                s.content_mask.bounds = clip;
                scene.insert_primitive(s);
            }
            for &s in &entry.subpixel {
                let mut s = s;
                s.order = 0;
                if moved {
                    s.bounds.origin += delta;
                }
                s.content_mask.bounds = clip;
                scene.insert_primitive(s);
            }
            scene.pop_layer();
        }
    } else if let Some(mut lb) = entry.layer_bounds {
        if moved {
            lb.origin += delta;
        }
        scene.paint_operations.push(PaintOperation::StartLayer(lb));
        scene.paint_operations.push(PaintOperation::EndLayer);
    }
    entry.last_frame = frame;
}

impl RowPaintCache {
    #[inline]
    fn list_mut(&mut self, list_key: u64) -> Option<&mut ListCache> {
        self.lists
            .iter_mut()
            .find(|(k, _)| *k == list_key)
            .map(|(_, l)| l)
    }

    pub(crate) fn collect_live_atlas_tiles(
        &self,
        live: &mut collections::FxHashSet<(crate::AtlasTextureId, u32)>,
    ) {
        for (_, list) in &self.lists {
            for entry in &list.entries {
                if !entry.alive {
                    continue;
                }
                for sprite in &entry.mono {
                    live.insert((sprite.tile.texture_id, sprite.tile.tile_id.0));
                }
            }
        }
    }

    pub(crate) fn prepare_list(
        &mut self,
        list_key: u64,
        scale_factor: f32,
        rem_size: Pixels,
        font_generation: usize,
        available_space: Size<AvailableSpace>,
        text_style: std::rc::Rc<crate::TextStyle>,
        frame: u64,
    ) -> usize {
        let scale_bits = scale_factor.to_bits();
        let rem_bits = rem_size.0.to_bits();
        if let Some(pos) = self.lists.iter().position(|(k, _)| *k == list_key) {
            let list = &mut self.lists[pos].1;
            let text_changed = !std::rc::Rc::ptr_eq(&list.text_style, &text_style)
                && *list.text_style != *text_style;
            if list.scale_bits != scale_bits
                || list.rem_bits != rem_bits
                || list.font_generation != font_generation
                || list.available_space != available_space
                || text_changed
            {
                list.scale_bits = scale_bits;
                list.rem_bits = rem_bits;
                list.font_generation = font_generation;
                list.available_space = available_space;
                list.text_style = text_style;
                list.rows.clear();
                list.free.clear();
                list.batch.valid = false;
                for (slot, entry) in list.entries.iter_mut().enumerate() {
                    entry.alive = false;
                    entry.generation = entry.generation.wrapping_add(1);
                    entry.mono.clear();
                    entry.subpixel.clear();
                    list.free.push(slot);
                }
            }
            if list.last_frame != frame {
                list.prev_frame = list.last_frame;
                list.last_frame = frame;
            }
            pos
        } else {
            let pos = self.lists.len();
            self.lists.push((
                list_key,
                ListCache {
                    scale_bits,
                    rem_bits,
                    font_generation,
                    available_space,
                    text_style,
                    prev_frame: u64::MAX,
                    last_frame: frame,
                    rows: FxHashMap::default(),
                    entries: Vec::new(),
                    free: Vec::new(),
                    batch: BatchSnapshot::default(),
                },
            ));
            pos
        }
    }

    pub(crate) fn lookup_candidate_at(
        &self,
        list_idx: usize,
        meta: &SimpleRowRef<'_>,
        hint_row: usize,
        origin: Point<Pixels>,
        clip: Bounds<ScaledPixels>,
        scale_factor: f32,
        frame: u64,
    ) -> Option<(usize, bool)> {
        let list = &self.lists.get(list_idx)?.1;
        let slot = if let Some(rel) = hint_row.checked_sub(list.batch.start_row)
            && let Some(key) = list.batch.rows.get(rel)
            && let Some(e) = list.entries.get(key.slot)
            && e.alive
            && &e.id == meta.id
        {
            key.slot
        } else {
            *list.rows.get(meta.id)?
        };
        let entry = &list.entries[slot];
        if !entry.alive
            || entry.last_frame != list.prev_frame
            || frame.saturating_sub(entry.last_frame) > 4
            || &entry.corner_radii != meta.corner_radii
            || entry.has_quad != meta.bg.is_some()
        {
            return None;
        }
        if !entry.fully_contained && (origin != entry.origin || !contains_bounds(entry.clip, clip))
        {
            return None;
        }
        let delta = if origin == entry.origin {
            Point::default()
        } else {
            let d = (origin - entry.origin).scale(scale_factor);
            if d.x.0.fract() != 0. || d.y.0.fract() != 0. {
                return None;
            }
            d
        };
        let can_skip_prepaint = if entry.fully_contained {
            entry
                .quad
                .is_none_or(|q| contains_bounds(clip, translate_bounds(q.bounds, delta)))
                && ((entry.mono.is_empty() && entry.subpixel.is_empty())
                    || contains_bounds(clip, translate_bounds(entry.sprites_bounds, delta)))
        } else {
            origin == entry.origin && clip == entry.clip
        };
        Some((slot, can_skip_prepaint))
    }

    pub(crate) fn replay_fast_run(
        &mut self,
        list_key: u64,
        plans: &[RowPaintPlan],
        run_start_row: usize,
        clip: Bounds<ScaledPixels>,
        scale_factor: f32,
        opacity: f32,
        frame: u64,
        scene: &mut crate::Scene,
        mut steal_prev: Option<&mut crate::Scene>,
    ) -> bool {
        if opacity != 1.
            || !scene.fast_top_level()
            || scene.fast_quad_pieces.is_some()
            || !scene.fast_popups.operations.is_empty()
            || scene.fast_popups.forced.is_some()
            || !scene.composites_without_effects()
            || !scene.native_views.is_empty()
        {
            return false;
        }
        let Some(list) = self.list_mut(list_key) else {
            return false;
        };
        for plan in plans {
            let RowPaintPlan::Replay { slot, origin, .. } = *plan else {
                return false;
            };
            let Some(entry) = list.entries.get(slot) else {
                return false;
            };
            if !entry.alive {
                return false;
            }
            if !entry.fully_contained
                && (origin != entry.origin || !contains_bounds(entry.clip, clip))
            {
                return false;
            }
            if origin != entry.origin {
                let d = (origin - entry.origin).scale(scale_factor);
                if d.x.0.fract() != 0. || d.y.0.fract() != 0. {
                    return false;
                }
            }
        }
        let mut i = 0usize;
        while i < plans.len() {
            let RowPaintPlan::Replay {
                slot, origin, bg, ..
            } = plans[i]
            else {
                i += 1;
                continue;
            };
            let is_stationary = |plan: &RowPaintPlan, entries: &[CachedRow]| {
                if let RowPaintPlan::Replay { slot, origin, .. } = *plan {
                    let e = &entries[slot];
                    origin == e.origin
                        && (e.clip == clip
                            || (e.fully_contained
                                && ((e.mono.is_empty() && e.subpixel.is_empty())
                                    || contains_bounds(clip, e.sprites_bounds))))
                } else {
                    false
                }
            };
            if is_stationary(&plans[i], &list.entries) {
                let mut j = i + 1;
                while j < plans.len() && is_stationary(&plans[j], &list.entries) {
                    j += 1;
                }
                if j - i >= 4 {
                    let steal = if j == plans.len() {
                        steal_prev.take()
                    } else {
                        None
                    };
                    replay_stationary_batch(
                        list,
                        &plans[i..j],
                        run_start_row + i,
                        clip,
                        frame,
                        scene,
                        steal,
                    );
                } else {
                    for plan in &plans[i..j] {
                        if let RowPaintPlan::Replay {
                            slot, origin, bg, ..
                        } = *plan
                        {
                            replay_row_direct(
                                &mut list.entries[slot],
                                origin,
                                bg,
                                clip,
                                scale_factor,
                                frame,
                                scene,
                            );
                        }
                    }
                }
                i = j;
            } else {
                replay_row_direct(
                    &mut list.entries[slot],
                    origin,
                    bg,
                    clip,
                    scale_factor,
                    frame,
                    scene,
                );
                i += 1;
            }
        }
        true
    }

    pub(crate) fn replay_into_scene(
        &mut self,
        list_key: u64,
        slot: usize,
        origin: Point<Pixels>,
        bg: Option<Hsla>,
        clip: Bounds<ScaledPixels>,
        scale_factor: f32,
        opacity: f32,
        frame: u64,
        scene: &mut crate::Scene,
    ) -> bool {
        let Some(list) = self.list_mut(list_key) else {
            return false;
        };
        let Some(entry) = list.entries.get_mut(slot) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        if !entry.fully_contained && (origin != entry.origin || !contains_bounds(entry.clip, clip))
        {
            return false;
        }
        let delta = if origin == entry.origin {
            Point::default()
        } else {
            let d = (origin - entry.origin).scale(scale_factor);
            if d.x.0.fract() != 0. || d.y.0.fract() != 0. {
                return false;
            }
            d
        };
        let moved = delta != Point::default();
        if let Some(mut q) = entry.quad {
            q.order = 0;
            if moved {
                q.bounds.origin += delta;
            }
            q.content_mask.bounds = clip;
            apply_bg(&mut q, bg);
            if opacity != 1. {
                q.background = q.background.opacity(opacity);
                q.border_color = q.border_color.opacity(opacity);
            }
            if !q.background.is_transparent() {
                scene.insert_primitive(q);
            }
        }
        if !entry.mono.is_empty() || !entry.subpixel.is_empty() {
            if let Some(mut lb) = entry.layer_bounds {
                if moved {
                    lb.origin += delta;
                }
                scene.push_layer(lb);
            }
            for &s in &entry.mono {
                let mut s = s;
                s.order = 0;
                if moved {
                    s.bounds.origin += delta;
                }
                s.content_mask.bounds = clip;
                if opacity != 1. {
                    s.color = s.color.opacity(opacity);
                }
                scene.insert_primitive(s);
            }
            for &s in &entry.subpixel {
                let mut s = s;
                s.order = 0;
                if moved {
                    s.bounds.origin += delta;
                }
                s.content_mask.bounds = clip;
                if opacity != 1. {
                    s.color = s.color.opacity(opacity);
                }
                scene.insert_primitive(s);
            }
            if entry.layer_bounds.is_some() {
                scene.pop_layer();
            }
        } else if let Some(mut lb) = entry.layer_bounds {
            if moved {
                lb.origin += delta;
            }
            scene.push_layer(lb);
            scene.pop_layer();
        }
        entry.last_frame = frame;
        true
    }

    pub(crate) fn record_from_scene(
        &mut self,
        list_key: u64,
        id: ElementId,
        origin: Point<Pixels>,
        clip: Bounds<ScaledPixels>,
        fully_contained: bool,
        corner_radii: CornersRefinement<AbsoluteLength>,
        has_quad: bool,
        frame: u64,
        ops: &[PaintOperation],
    ) {
        let Some(list) = self.list_mut(list_key) else {
            return;
        };
        let expected_text_color = list.text_style.color;
        let mut quad: Option<Quad> = None;
        let mut quad_clipped = Bounds::default();
        let mut layer_bounds: Option<Bounds<ScaledPixels>> = None;
        let mut sprites_bounds: Option<Bounds<ScaledPixels>> = None;
        let mut layer_depth = 0usize;
        let mut layer_count = 0usize;
        let mut mono_count = 0usize;
        let mut subpixel_count = 0usize;
        let mut all_contained = fully_contained;
        for op in ops {
            match op {
                PaintOperation::Primitive(Primitive::Quad(q)) => {
                    if quad.is_some() || layer_depth != 0 || !has_quad {
                        return;
                    }
                    if q.content_mask.bounds != clip {
                        return;
                    }
                    all_contained &= contains_bounds(clip, q.bounds);
                    quad_clipped = q.bounds.intersect(&q.content_mask.bounds);
                    quad = Some(*q);
                }
                PaintOperation::StartLayer(bounds) => {
                    if layer_depth != 0 || layer_count != 0 {
                        return;
                    }
                    layer_depth = 1;
                    layer_count = 1;
                    layer_bounds = Some(*bounds);
                }
                PaintOperation::EndLayer => {
                    if layer_depth != 1 {
                        return;
                    }
                    layer_depth = 0;
                }
                PaintOperation::Primitive(Primitive::MonochromeSprite(s)) => {
                    if layer_depth != 1
                        || s.content_mask.bounds != clip
                        || s.transformation != crate::TransformationMatrix::unit()
                        || s.animation != crate::SpriteAnimationId::NONE
                        || s.color != expected_text_color
                    {
                        return;
                    }
                    all_contained &= contains_bounds(clip, s.bounds);
                    let cb = s.bounds.intersect(&s.content_mask.bounds);
                    sprites_bounds = Some(match sprites_bounds {
                        Some(acc) => acc.join(&cb),
                        None => cb,
                    });
                    mono_count += 1;
                }
                PaintOperation::Primitive(Primitive::SubpixelSprite(s)) => {
                    if layer_depth != 1
                        || s.content_mask.bounds != clip
                        || s.transformation != crate::TransformationMatrix::unit()
                        || s.color != expected_text_color
                    {
                        return;
                    }
                    all_contained &= contains_bounds(clip, s.bounds);
                    let cb = s.bounds.intersect(&s.content_mask.bounds);
                    sprites_bounds = Some(match sprites_bounds {
                        Some(acc) => acc.join(&cb),
                        None => cb,
                    });
                    subpixel_count += 1;
                }
                _ => return,
            }
        }
        if layer_depth != 0
            || (has_quad && quad.is_none())
            || (mono_count > 0 && subpixel_count > 0)
            || ((mono_count > 0 || subpixel_count > 0) && layer_bounds.is_none())
        {
            return;
        }
        let slot = if let Some(&existing) = list.rows.get(&id) {
            existing
        } else if let Some(slot) = list.free.pop() {
            list.rows.insert(id.clone(), slot);
            slot
        } else {
            let slot = list.entries.len();
            list.entries.push(CachedRow {
                id: id.clone(),
                alive: false,
                generation: 0,
                last_frame: 0,
                origin: Point::default(),
                clip: Bounds::default(),
                fully_contained: false,
                corner_radii: CornersRefinement::default(),
                has_quad: false,
                quad: None,
                quad_clipped: Bounds::default(),
                layer_bounds: None,
                sprites_bounds: Bounds::default(),
                mono: Vec::with_capacity(mono_count),
                subpixel: Vec::with_capacity(subpixel_count),
            });
            list.rows.insert(id.clone(), slot);
            slot
        };
        let entry = &mut list.entries[slot];
        entry.id = id;
        entry.alive = true;
        entry.generation = entry.generation.wrapping_add(1);
        entry.last_frame = frame;
        entry.origin = origin;
        entry.clip = clip;
        entry.fully_contained = all_contained;
        entry.corner_radii = corner_radii;
        entry.has_quad = has_quad;
        entry.quad = quad;
        entry.quad_clipped = quad_clipped;
        entry.layer_bounds = layer_bounds;
        entry.sprites_bounds = sprites_bounds.unwrap_or_default();
        entry.mono.clear();
        entry.subpixel.clear();
        for op in ops {
            match op {
                PaintOperation::Primitive(Primitive::MonochromeSprite(s)) => entry.mono.push(*s),
                PaintOperation::Primitive(Primitive::SubpixelSprite(s)) => entry.subpixel.push(*s),
                _ => {}
            }
        }
    }

    pub(crate) fn sweep(&mut self, frame: u64) {
        self.lists.retain_mut(|(_, list)| {
            if frame.saturating_sub(list.last_frame) > 4 {
                return false;
            }
            if list.last_frame == frame {
                for (slot, entry) in list.entries.iter_mut().enumerate() {
                    if entry.alive && frame.saturating_sub(entry.last_frame) > 0 {
                        entry.alive = false;
                        entry.generation = entry.generation.wrapping_add(1);
                        list.rows.remove(&entry.id);
                        list.free.push(slot);
                    }
                }
            }
            true
        });
    }
}

pub(crate) fn is_cache_window_eligible(window: &Window, cx: &crate::App) -> bool {
    window.retained_state.view_retention
        && !window.is_view_caching_disabled()
        && !window.a11y.is_active()
        && !cx.has_active_drag()
        && !window.is_inspector_picking(cx)
        && window.element_opacity() == 1.
        && !window.next_frame.scene.effects_active()
        && window.next_frame.scene.fast_quad_pieces.is_none()
        && {
            #[cfg(any(feature = "inspector", debug_assertions))]
            {
                window.inspector.is_none()
            }
            #[cfg(not(any(feature = "inspector", debug_assertions)))]
            {
                true
            }
        }
}

#[cfg(test)]
mod tests {
    use crate::{
        AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
        SharedString, Styled as _, TestAppContext, UniformListScrollHandle, Window, div, hsla, px,
        uniform_list,
    };

    struct RebuildListView {
        labels: Vec<SharedString>,
        generation: usize,
        handle: UniformListScrollHandle,
    }

    impl Render for RebuildListView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let count = self.labels.len();
            let gen_flag = self.generation & 1;
            div().size_full().bg(hsla(0.6, 0.1, 0.1, 1.0)).child(
                uniform_list(
                    "list-50k-test",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|ix| {
                                div()
                                    .id(("r50k", ix))
                                    .h(px(28.0))
                                    .w_full()
                                    .px_2()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .bg(if (ix + gen_flag) % 2 == 0 {
                                        hsla(0.6, 0.1, 0.15, 1.0)
                                    } else {
                                        hsla(0.6, 0.1, 0.13, 1.0)
                                    })
                                    .child(this.labels[ix].clone())
                            })
                            .collect()
                    }),
                )
                .size_full()
                .track_scroll(&self.handle),
            )
        }
    }

    #[crate::test]
    fn row_paint_cache_hits_and_matches_fresh_render(cx: &mut TestAppContext) {
        let labels: Vec<SharedString> = (0..100)
            .map(|i| SharedString::from(format!("Item #{i:05} — entry")))
            .collect();
        let cached_win = cx.add_window({
            let labels = labels.clone();
            move |_, _| RebuildListView {
                labels,
                generation: 0,
                handle: UniformListScrollHandle::new(),
            }
        });
        let plain_win = cx.add_window(move |_, _| RebuildListView {
            labels,
            generation: 0,
            handle: UniformListScrollHandle::new(),
        });
        cx.update_window(plain_win.into(), |_, w, _| w.set_view_retention(false))
            .unwrap();
        for step in 0..6 {
            let _ = cached_win.update(cx, |v, _, cx| {
                v.generation = step;
                cx.notify();
            });
            let _ = plain_win.update(cx, |v, _, cx| {
                v.generation = step;
                cx.notify();
            });
            let (cached_drawn, cache_rows) = cx
                .update_window(cached_win.into(), |_, w, cx| {
                    w.draw(cx).clear(cx);
                    let rows: usize = w
                        .fast_layers
                        .row_paint
                        .lists
                        .iter()
                        .map(|(_, l)| l.rows.len())
                        .sum();
                    (
                        crate::fast::layers::verify::drawn(&w.rendered_frame.scene),
                        rows,
                    )
                })
                .unwrap();
            let plain_drawn = cx
                .update_window(plain_win.into(), |_, w, cx| {
                    w.draw(cx).clear(cx);
                    crate::fast::layers::verify::drawn(&w.rendered_frame.scene)
                })
                .unwrap();
            assert_eq!(cached_drawn, plain_drawn, "mismatch at step {step}");
            if step >= 1 {
                assert!(
                    cache_rows >= 20,
                    "expected >=20 cached rows at step {step}, got {cache_rows}"
                );
            }
        }
    }

    #[crate::test]
    fn row_paint_cache_churn_matches_fresh_render(cx: &mut TestAppContext) {
        struct ChurnView {
            items: Vec<(u64, SharedString)>,
            next_id: u64,
            handle: UniformListScrollHandle,
        }

        impl ChurnView {
            fn new() -> Self {
                let items = (0..100u64)
                    .map(|id| (id, SharedString::from(format!("Row id={id:05}"))))
                    .collect();
                Self {
                    items,
                    next_id: 100,
                    handle: UniformListScrollHandle::new(),
                }
            }

            fn churn(&mut self) {
                self.items.remove(3);
                let id = self.next_id;
                self.next_id += 1;
                self.items
                    .insert(1, (id, SharedString::from(format!("New id={id:05}"))));
            }
        }

        impl Render for ChurnView {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let count = self.items.len();
                div().size_full().bg(hsla(0.6, 0.1, 0.1, 1.0)).child(
                    uniform_list(
                        "churn-test",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                            range
                                .map(|ix| {
                                    let (id, ref label) = this.items[ix];
                                    div()
                                        .id(("churn", id as usize))
                                        .h(px(30.0))
                                        .w_full()
                                        .px_2()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .bg(hsla(0.6, 0.1, 0.16, 1.0))
                                        .child(label.clone())
                                })
                                .collect()
                        }),
                    )
                    .size_full()
                    .track_scroll(&self.handle),
                )
            }
        }

        let cached_win = cx.add_window(|_, _| ChurnView::new());
        let plain_win = cx.add_window(|_, _| ChurnView::new());
        cx.update_window(plain_win.into(), |_, w, _| w.set_view_retention(false))
            .unwrap();
        for step in 0..10 {
            let _ = cached_win.update(cx, |v, _, cx| {
                v.churn();
                cx.notify();
            });
            let _ = plain_win.update(cx, |v, _, cx| {
                v.churn();
                cx.notify();
            });
            let (cached_drawn, cached_desc) = cx
                .update_window(cached_win.into(), |_, w, cx| {
                    w.draw(cx).clear(cx);
                    (
                        crate::fast::layers::verify::drawn(&w.rendered_frame.scene),
                        w.rendered_frame.scene.describe(),
                    )
                })
                .unwrap();
            let (plain_drawn, plain_desc) = cx
                .update_window(plain_win.into(), |_, w, cx| {
                    w.draw(cx).clear(cx);
                    (
                        crate::fast::layers::verify::drawn(&w.rendered_frame.scene),
                        w.rendered_frame.scene.describe(),
                    )
                })
                .unwrap();
            assert_eq!(cached_drawn, plain_drawn, "drawn mismatch at step {step}");
            assert_eq!(cached_desc, plain_desc, "describe mismatch at step {step}");
        }
    }

    #[crate::test]
    fn row_paint_cache_handles_text_color_opacity_and_prepaint_listener(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};

        struct EdgeView {
            labels: Vec<SharedString>,
            text_color: crate::Hsla,
            opacity: f32,
            with_listener: bool,
            listener_hits: Rc<Cell<usize>>,
            handle: UniformListScrollHandle,
        }

        impl Render for EdgeView {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let count = self.labels.len();
                let with_listener = self.with_listener;
                let hits = self.listener_hits.clone();
                div()
                    .size_full()
                    .bg(hsla(0.6, 0.1, 0.1, 1.0))
                    .text_color(self.text_color)
                    .opacity(self.opacity)
                    .child(
                        uniform_list(
                            "edge-test",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                                range
                                    .map(|ix| {
                                        let mut row = div()
                                            .id(("edge", ix))
                                            .h(px(28.0))
                                            .w_full()
                                            .px_2()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .bg(hsla(0.6, 0.1, 0.15, 1.0))
                                            .child(this.labels[ix].clone());
                                        if with_listener && ix == 0 {
                                            let hits = hits.clone();
                                            row.element = row.element.on_children_prepainted(
                                                move |_, _, _| {
                                                    hits.set(hits.get() + 1);
                                                },
                                            );
                                        }
                                        row
                                    })
                                    .collect()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.handle),
                    )
            }
        }

        let make_labels = || -> Vec<SharedString> {
            (0..40)
                .map(|i| SharedString::from(format!("Row #{i:03}")))
                .collect()
        };
        let cached_hits = Rc::new(Cell::new(0));
        let plain_hits = Rc::new(Cell::new(0));
        let cached_win = cx.add_window({
            let hits = cached_hits.clone();
            move |_, _| EdgeView {
                labels: make_labels(),
                text_color: hsla(0.0, 0.0, 1.0, 1.0),
                opacity: 1.0,
                with_listener: true,
                listener_hits: hits,
                handle: UniformListScrollHandle::new(),
            }
        });
        let plain_win = cx.add_window({
            let hits = plain_hits.clone();
            move |_, _| EdgeView {
                labels: make_labels(),
                text_color: hsla(0.0, 0.0, 1.0, 1.0),
                opacity: 1.0,
                with_listener: true,
                listener_hits: hits,
                handle: UniformListScrollHandle::new(),
            }
        });
        cx.update_window(plain_win.into(), |_, w, _| w.set_view_retention(false))
            .unwrap();

        for step in 0..6 {
            let apply = move |v: &mut EdgeView, cx: &mut Context<EdgeView>| {
                match step {
                    1 => {}
                    2 => v.labels[2] = SharedString::from("Changed text on row 2"),
                    3 => v.text_color = hsla(0.3, 0.8, 0.6, 1.0),
                    4 => v.opacity = 0.5,
                    5 => {
                        v.opacity = 1.0;
                        v.labels[2] = SharedString::from("Restored row 2");
                    }
                    _ => {}
                }
                cx.notify();
            };
            let before_cached = cached_hits.get();
            let before_plain = plain_hits.get();
            let _ = cached_win.update(cx, |v, _, cx| apply(v, cx));
            let _ = plain_win.update(cx, |v, _, cx| apply(v, cx));
            assert_eq!(
                cached_hits.get(),
                before_cached + 1,
                "prepaint listener skipped on dirty step {step}"
            );
            assert_eq!(plain_hits.get(), before_plain + 1);
            let (cached_drawn, cached_desc, cache_rows) = cx
                .update_window(cached_win.into(), |_, w, cx| {
                    w.draw(cx).clear(cx);
                    let rows: usize = w
                        .fast_layers
                        .row_paint
                        .lists
                        .iter()
                        .map(|(_, l)| l.rows.len())
                        .sum();
                    (
                        crate::fast::layers::verify::drawn(&w.rendered_frame.scene),
                        w.rendered_frame.scene.describe(),
                        rows,
                    )
                })
                .unwrap();
            let (plain_drawn, plain_desc) = cx
                .update_window(plain_win.into(), |_, w, cx| {
                    w.draw(cx).clear(cx);
                    (
                        crate::fast::layers::verify::drawn(&w.rendered_frame.scene),
                        w.rendered_frame.scene.describe(),
                    )
                })
                .unwrap();
            assert_eq!(cached_drawn, plain_drawn, "mismatch at edge step {step}");
            assert_eq!(
                cached_desc, plain_desc,
                "describe mismatch at edge step {step}"
            );
            if step == 1 {
                assert!(
                    cache_rows >= 15,
                    "expected sibling rows cached at step 1, got {cache_rows}"
                );
            }
        }
        assert!(cached_hits.get() >= 7);
    }
}
