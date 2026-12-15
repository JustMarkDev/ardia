use super::{Layer, input::LayerInput, invalidate, paint};
use crate::{
    App, Bounds, GlobalElementId, Pixels, Point, ScaledPixels, Scene, Window,
    fast::{dependencies::change_count, rounded_clip::ClipOperation, splice::view_entity},
    scene::{PaintOperation, Primitive},
};
use std::ops::Range;

#[derive(Default)]
pub(crate) struct DirectScroll {
    candidate: Option<Candidate>,
    rows: Option<Box<Scene>>,
    row_meta: super::scene::RowBatchMeta,
    static_frame: Option<StaticFrame>,
}

struct StaticFrame {
    root_entity: crate::EntityId,
    changes: u64,
    updates: u64,
    frame_demand: usize,
    scale_factor: f32,
    rem_size: Pixels,
    appearance: crate::WindowAppearance,
    mouse_position: Point<Pixels>,
    keyboard_input: bool,
    touch_input: bool,
    pointer_exited: bool,
    image_drops: usize,
    font_generation: usize,
    frozen: bool,
}

struct Candidate {
    id: GlobalElementId,
    span: Range<usize>,
    viewport: Bounds<ScaledPixels>,
    translation: Point<ScaledPixels>,
    frame_demand: usize,
    changes: u64,
    frozen: bool,
    prefix: usize,
    order: u32,
    depth: usize,
}

impl DirectScroll {
    pub(crate) fn clear(&mut self) {
        self.candidate = None;
        self.static_frame = None;
    }
}

pub(super) fn record(
    window: &mut Window,
    id: &GlobalElementId,
    start: usize,
    viewport: Bounds<ScaledPixels>,
    translation: Point<ScaledPixels>,
) {
    let end = window.next_frame.scene.len();
    if start != end && window.fast_layers.layers.len() == 1 {
        window.fast_layers.direct.candidate = Some(Candidate {
            id: id.clone(),
            span: start..end,
            viewport,
            translation,
            frame_demand: 0,
            changes: 0,
            frozen: false,
            prefix: 0,
            order: 0,
            depth: 0,
        });
    }
}

fn target(mut scene: &mut Scene, depth: usize) -> Option<&mut Scene> {
    for _ in 0..depth {
        let child = scene
            .layers
            .frames
            .iter_mut()
            .find(|frame| frame.tile_size == 0 && frame.key.0 != u32::MAX)?;
        scene = child.content.scene_mut()?;
    }
    Some(scene)
}

fn simple(operation: &PaintOperation) -> bool {
    match operation {
        PaintOperation::StartLayer(_) | PaintOperation::EndLayer => true,
        PaintOperation::Primitive(Primitive::Quad(_)) => true,
        PaintOperation::Primitive(Primitive::MonochromeSprite(s)) => {
            s.transformation == crate::TransformationMatrix::unit()
                && s.animation == crate::SpriteAnimationId::NONE
        }
        PaintOperation::Primitive(Primitive::SubpixelSprite(s)) => {
            s.transformation == crate::TransformationMatrix::unit()
        }
        PaintOperation::Primitive(Primitive::PolychromeSprite(s)) => {
            s.tile.texture_id.index < super::scene::LAYER_TILE_TEXTURE_BASE
        }
        _ => false,
    }
}

pub(crate) fn prepare(window: &mut Window, cx: &App) {
    window.fast_layers.direct.static_frame = prepare_static(window, cx);
    let Some(mut candidate) = window.fast_layers.direct.candidate.take() else {
        if window.fast_layers.layers.is_empty() {
            window.fast_layers.direct.rows = None;
            window.fast_layers.direct.row_meta.clear();
        }
        return;
    };
    let Some(layer) = window.fast_layers.layers.get(&candidate.id) else {
        return;
    };
    let Some(record) = layer.record.as_ref() else {
        return;
    };
    let frame = &window.rendered_frame;
    let [owner] = frame.retained.records.as_slice() else {
        return;
    };
    if layer.input.owner.as_ref() != Some(&owner.id)
        || layer.input.ranges_frame != window.fast_layers.frame.checked_sub(1)
        || !frame.deferred_draws.is_empty()
        || !frame.input_handlers.is_empty()
        || !frame.tooltip_requests.is_empty()
        || !frame.window_control_hitboxes.is_empty()
        || window.fast_layers.texture_dependencies.is_some()
        || !frame.scene.composites_without_effects()
        || !frame.scene.fast_popups.operations.is_empty()
        || !frame.scene.native_views.is_empty()
        || !frame.scene.animations.is_empty()
        || frame
            .scene
            .source_animations
            .as_ref()
            .is_some_and(|animations| !animations.is_empty())
        || frame
            .mouse_listeners
            .iter()
            .flatten()
            .filter(|listener| listener.event_type == std::any::TypeId::of::<crate::ScrollEvent>())
            .count()
            != 1
        || !record.overlay.is_empty()
        || record.has_paths
        || owner.paint_range.end.scene_index != frame.scene.len()
        || !record.views.is_empty()
        || layer.rows.repaints_shown_rows
        || (layer.rows.list && layer.rows.uniform.is_none())
    {
        return;
    }
    let tiled = !layer.rows.list && record.background.a != 0.;
    let scene = &frame.scene;
    let scopes = &scene.fast_rounded_clip.scopes;
    if candidate.span.end > scene.len()
        || !scene.paint_operations[candidate.span.end..]
            .iter()
            .all(|op| matches!(op, PaintOperation::FastRoundedClip(ClipOperation::End)))
        || !scopes.iter().all(|s| {
            s.operations.start < candidate.span.start && s.operations.end > candidate.span.end
        })
        || scene.len() != candidate.span.end + scopes.len()
    {
        return;
    }
    if !scopes.is_empty() {
        if !scene.fast_rounded_clip.compiled
            || scopes.last().unwrap().operations.start + 1 != candidate.span.start
        {
            return;
        }
        candidate.depth = scopes
            .iter()
            .enumerate()
            .filter(|(i, s)| !scopes[..*i].iter().any(|parent| parent.shape == s.shape))
            .count();
    } else {
        for op in &scene.paint_operations[..candidate.span.start] {
            let PaintOperation::Primitive(Primitive::Quad(quad)) = op else {
                return;
            };
            candidate.order = candidate.order.max(quad.order);
        }
        candidate.prefix = candidate.span.start;
    }
    if !tiled {
        if layer.rows.list {
            if !layer.rows.can_shift(frame, candidate.depth != 0) {
                return;
            }
            let direct = &mut window.fast_layers.direct;
            let rows = direct.rows.get_or_insert_with(Default::default);
            if !record.content.row_batches(rows, &mut direct.row_meta) {
                return;
            }
        } else {
            window.fast_layers.direct.row_meta.clear();
            if !record.content.operations().all(simple) {
                return;
            }
        }
    }
    candidate.changes = change_count(cx);
    candidate.frame_demand = window.invalidator.frame_demand();
    candidate.frozen = super::hover_freeze::frozen(window);
    let Some(dest) = target(&mut window.rendered_frame.scene, candidate.depth) else {
        return;
    };
    if dest.len() != candidate.prefix + candidate.span.len() || dest.quads.len() < candidate.prefix
    {
        return;
    }
    if !tiled {
        if candidate.prefix != 0
            && dest.quads[candidate.prefix..]
                .first()
                .is_some_and(|q| q.order <= candidate.order)
        {
            return;
        }
        let Some(source) = source_scene(layer, window.fast_layers.direct.rows.as_deref()) else {
            return;
        };
        dest.quads.reserve(source.quads.len());
        dest.monochrome_sprites
            .reserve(source.monochrome_sprites.len());
        dest.subpixel_sprites.reserve(source.subpixel_sprites.len());
        dest.polychrome_sprites
            .reserve(source.polychrome_sprites.len());
        let count = source.quads.len()
            + source.monochrome_sprites.len()
            + source.subpixel_sprites.len()
            + source.polychrome_sprites.len();
        dest.paint_operations.reserve(count);
        if candidate.depth != 0 {
            window.rendered_frame.scene.paint_operations.reserve(count);
        }
    }
    window.fast_layers.direct.candidate = Some(candidate);
}

fn prepare_static(window: &Window, cx: &App) -> Option<StaticFrame> {
    if !window.retained_state.view_retention
        || window.is_view_caching_disabled()
        || window.a11y.is_active()
        || !window.fast_layers.layers.is_empty()
        || window.fast_layers.texture_dependencies.is_some()
        || window.retained_state.installed_input_focus.is_some()
        || window.pending_atlas_sweep
        || window.has_deferred_atlas_drops
        || !cx.orphaned_images.is_empty()
    {
        return None;
    }
    #[cfg(any(feature = "inspector", debug_assertions))]
    if window.inspector.is_some() {
        return None;
    }
    let root_entity = window.root.as_ref()?.entity_id();
    let frame = &window.rendered_frame;
    let [owner] = frame.retained.records.as_slice() else {
        return None;
    };
    if view_entity(&owner.id) != Some(root_entity)
        || owner.is_cached()
        || !matches!(
            owner.paint,
            crate::fast::retained::PaintStatus::Painted { .. }
        )
        || owner.paint_range.start.scene_index != 0
        || owner.paint_range.end.scene_index != frame.scene.len()
        || !frame.deferred_draws.is_empty()
        || !frame.input_handlers.is_empty()
        || !frame.tooltip_requests.is_empty()
        || !frame.window_control_hitboxes.is_empty()
        || !frame.scene.animations.is_empty()
        || frame
            .scene
            .source_animations
            .as_ref()
            .is_some_and(|animations| !animations.is_empty())
        || !frame.scene.native_views.is_empty()
        || !frame.scene.layers.frames.is_empty()
    {
        return None;
    }
    let font_generation = window.text_system.layout_index().font_generation;
    if window.retained_state.font_generation != Some(font_generation) {
        return None;
    }
    Some(StaticFrame {
        root_entity,
        changes: change_count(cx),
        updates: cx.entities.access_log.update_generation(),
        frame_demand: window.invalidator.frame_demand(),
        scale_factor: window.scale_factor(),
        rem_size: window.rem_size(),
        appearance: window.appearance(),
        mouse_position: window.mouse_position,
        keyboard_input: window.last_input_was_keyboard(),
        touch_input: window.last_input_was_touch(),
        pointer_exited: window.pointer_exited(),
        image_drops: cx.last_image_drops,
        font_generation,
        frozen: super::hover_freeze::frozen(window),
    })
}

fn present_static(window: &mut Window, cx: &App) -> bool {
    if window.fast_layers.direct.static_frame.is_none() {
        return false;
    }
    window.a11y.sync_active_flag();
    let Some(sf) = window.fast_layers.direct.static_frame.as_ref() else {
        return false;
    };
    let frame = &window.rendered_frame;
    if !window.retained_state.view_retention
        || window.is_view_caching_disabled()
        || window.refreshing
        || window.a11y.is_active()
        || crate::fast::a11y::stale(&window.a11y)
        || window.fonts_stale()
        || cx.has_active_drag()
        || window.is_inspector_picking(cx)
        || window.captured_hitbox.is_some()
        || window.viewport_size != frame.viewport_size
        || window.active.get() != frame.window_active
        || window.focus != frame.focus
        || window.scale_factor() != sf.scale_factor
        || frame.scene.client_corner_radii
            != window
                .client_corner_radii
                .map(|radius| radius.scale(window.scale_factor()))
        || window.rem_size() != sf.rem_size
        || window.appearance() != sf.appearance
        || window.mouse_position != sf.mouse_position
        || window.last_input_was_keyboard() != sf.keyboard_input
        || window.last_input_was_touch() != sf.touch_input
        || window.pointer_exited() != sf.pointer_exited
        || window.root.as_ref().map(|r| r.entity_id()) != Some(sf.root_entity)
        || window.retained_state.installed_input_focus.is_some()
        || window.pending_atlas_sweep
        || window.has_deferred_atlas_drops
        || cx.last_image_drops != sf.image_drops
        || !cx.orphaned_images.is_empty()
        || window.text_system.layout_index().font_generation != sf.font_generation
        || window.fast_layers.texture_dependencies.is_some()
        || !window.fast_layers.layers.is_empty()
        || !window.fast_layers.scrolls.scrolled.is_empty()
        || !window.fast_layers.scrolls.has_no_pending_offsets()
        || !window.next_frame_callbacks.borrow().is_empty()
        || !window.dirty_views.is_empty()
        || !window.retained_state.dirty_subtrees.is_empty()
        || !window.retained_state.subtrees_dirty_next_frame.is_empty()
        || !window.invalidator.inner.borrow().dirty_views.is_empty()
        || window.invalidator.is_dirty()
        || window.invalidator.frame_demand() != sf.frame_demand
        || change_count(cx) != sf.changes
        || cx.entities.access_log.update_generation() != sf.updates
        || super::hover_freeze::frozen(window) != sf.frozen
    {
        return false;
    }
    #[cfg(any(feature = "inspector", debug_assertions))]
    if window.inspector.is_some() {
        return false;
    }
    let Some(owner) = frame.retained.records.first() else {
        return false;
    };
    if invalidate::offset_read_changed(window, &owner.dependencies)
        || cx.dependencies_changed(&owner.dependencies, false)
        || !window.hovers_unchanged(&owner.hover_dependencies)
    {
        return false;
    }
    window.retained_state.notified_entities.clear();
    let count = frame.retained.records.len() as u64;
    let nodes =
        (owner.layout_keys.len() + owner.layout.as_ref().map_or(0, |l| l.keys.len())) as u64;
    window.rendered_frame.retained.reused_any = true;
    if let Some(engine) = window.layout_engine.as_mut() {
        engine.retention.stats.views_reused += count;
        engine.retention.stats.nodes_reused += nodes;
    }
    super::finish_frame(window);
    true
}

fn source_scene<'a>(layer: &'a Layer, rows: Option<&'a Scene>) -> Option<&'a Scene> {
    if layer.rows.list {
        rows
    } else {
        layer.record.as_ref()?.content.scene()
    }
}

fn eligible(
    window: &Window,
    cx: &App,
    candidate: &Candidate,
    offset: Point<Pixels>,
    events: u64,
) -> bool {
    let Some(layer) = window.fast_layers.layers.get(&candidate.id) else {
        return false;
    };
    let Some(record) = layer.record.as_ref() else {
        return false;
    };
    let frame = &window.rendered_frame;
    let Some(owner) = frame.retained.records.first() else {
        return false;
    };
    let Some(view) = view_entity(&owner.id) else {
        return false;
    };
    let scrolls = &window.fast_layers.scrolls;
    let invalidator = window.invalidator.inner.borrow();
    let dirty = &window.retained_state.dirty_subtrees;
    if !super::active(window, cx)
        || frame.scene.client_corner_radii
            != window
                .client_corner_radii
                .map(|radius| radius.scale(window.scale_factor()))
        || window.a11y.is_active()
        || layer.input.rebuild
        || window.captured_hitbox.is_some()
        || layer.input.ranges_frame != window.fast_layers.frame.checked_sub(1)
        || window.viewport_size != frame.viewport_size
        || window.active.get() != frame.window_active
        || window.focus != frame.focus
        || !window.next_frame_callbacks.borrow().is_empty()
        || !window.dirty_views.is_empty()
        || !window.retained_state.subtrees_dirty_next_frame.is_empty()
        || dirty.len() != 1
        || !dirty.contains(&owner.id)
        || invalidator.dirty_views.len() != 1
        || !invalidator.dirty_views.contains(&view)
        || window
            .invalidator
            .frame_demand()
            .wrapping_sub(candidate.frame_demand)
            != events as usize
        || layer.policy.owner_notifies_since(view) != Some(events)
        || !scrolls.wheel_only(&candidate.id)
        || candidate.changes != change_count(cx)
        || candidate.frozen != super::hover_freeze::frozen(window)
        || !layer
            .policy
            .can_present(window, &candidate.id, layer, offset)
        || invalidate::offset_read_changed(window, &owner.dependencies)
        || invalidate::offset_read_changed(window, &record.dependencies)
        || cx.dependencies_changed(&owner.dependencies, true)
        || cx.dependencies_changed(&record.dependencies, true)
    {
        return false;
    }
    true
}

pub(crate) fn present(window: &mut Window, cx: &App) -> bool {
    let Some((offset, max, events)) = window.fast_layers.scrolls.wheel_offset else {
        return present_static(window, cx);
    };
    let Some(candidate) = window.fast_layers.direct.candidate.as_ref() else {
        return false;
    };
    if offset.x < -max.x || offset.y < -max.y || offset.x > Pixels::ZERO || offset.y > Pixels::ZERO
    {
        return false;
    }
    let offset = paint::snap_scroll_offset(window, offset);
    let translation = paint::translation(window, offset);
    if !eligible(window, cx, candidate, offset, events) {
        return false;
    }
    let scale = window.scale_factor();
    let layer = &window.fast_layers.layers[&candidate.id];
    let record = layer.record.as_ref().unwrap();
    let tiled = !layer.rows.list && record.background.a != 0.;
    let shown = if layer.rows.list {
        let Some(shown) = layer
            .rows
            .direct_range(window, cx, record, offset, translation)
        else {
            return false;
        };
        Some(shown)
    } else {
        if !record.hovers.is_empty() {
            return false;
        }
        None
    };
    let frame = &mut window.rendered_frame;
    let direct = &mut window.fast_layers.direct;
    let candidate = direct.candidate.as_mut().unwrap();
    let Some(dest) = target(&mut frame.scene, candidate.depth) else {
        return false;
    };
    let uniform_orders = if !tiled && layer.rows.list && direct.row_meta.y_ordered {
        Some((
            direct.row_meta.quad_order,
            direct.row_meta.mono_order,
            direct.row_meta.subpixel_order,
            direct.row_meta.poly_order,
        ))
    } else {
        None
    };
    if tiled {
        if !shift_tiles(dest, candidate, translation) {
            return false;
        }
    } else {
        let source = source_scene(layer, direct.rows.as_deref()).unwrap();
        let meta = (layer.rows.list && direct.row_meta.y_ordered).then_some(&direct.row_meta);
        fill_visible(source, meta, dest, candidate, translation);
        if let Some(shown) = &shown {
            layer.rows.apply_hover(dest, shown, translation);
        }
        if candidate.depth == 0 {
            write_operations(dest, candidate.prefix, None, uniform_orders);
        }
    }
    if candidate.depth > 0 {
        let root = &mut frame.scene;
        if tiled {
            move_tile_operations(
                &mut root.paint_operations[candidate.span.clone()],
                translation - candidate.translation,
            );
        } else {
            let mut root_ops = std::mem::take(&mut root.paint_operations);
            let leaf = target(root, candidate.depth).unwrap();
            write_operations(
                leaf,
                0,
                Some((&mut root_ops, candidate.span.start)),
                uniform_orders,
            );
            candidate.span.end = root_ops.len();
            root.paint_operations = root_ops;
        }
        if !tiled {
            for scope in root.fast_rounded_clip.scopes.iter_mut().rev() {
                root.paint_operations
                    .push(PaintOperation::FastRoundedClip(ClipOperation::End));
                scope.operations.end = root.paint_operations.len();
            }
        }
    }
    frame.retained.records[0].paint_range.end.scene_index = frame.scene.len();
    let moved = (translation - candidate.translation).map(|v| crate::px(v.0 / scale));
    candidate.translation = translation;
    let number = window.fast_layers.frame;
    let layer = window.fast_layers.layers.get_mut(&candidate.id).unwrap();
    let record = layer.record.as_ref().unwrap();
    if let Some(shown) = shown {
        layer.input.stale = layer.rows.shift(
            frame,
            translation,
            scale,
            record.viewport,
            number,
            shown.visible,
        );
    } else {
        let delta = offset - record.scroll_offset;
        shift_hitboxes(
            frame,
            &record.prepaint_range,
            &layer.input.hitboxes,
            delta,
            record.viewport,
        );
        layer.input.scrolled = moved;
        layer.input.stale = delta;
        layer.input.handle_offset.set(delta);
    }
    #[cfg(any(test, feature = "test-support"))]
    for (name, bounds) in &mut frame.debug_bounds_records
        [record.paint_range.start.debug_bounds_index..record.paint_range.end.debug_bounds_index]
    {
        bounds.origin += moved;
        if let Some(current) = frame.debug_bounds.get_mut(name) {
            *current = *bounds;
        }
    }
    layer.input.ranges_frame = Some(number);
    layer.policy.presented(number, offset);
    layer.last_composited_frame = number;
    candidate.frame_demand = window.invalidator.frame_demand();
    window.invalidator.inner.borrow_mut().dirty_views.clear();
    window.invalidator.set_dirty(false);
    window.retained_state.dirty_subtrees.clear();
    window.retained_state.notified_entities.clear();
    window
        .layout_engine
        .as_mut()
        .unwrap()
        .retention
        .stats
        .layer_frames_composited += 1;
    super::finish_frame(window);
    true
}

pub(super) fn shift_hitboxes(
    frame: &mut crate::Frame,
    range: &Range<crate::PrepaintStateIndex>,
    hitboxes: &[crate::Hitbox],
    delta: Point<Pixels>,
    viewport: Bounds<Pixels>,
) {
    let targets = &mut frame.hitboxes[range.start.hitboxes_index..range.end.hitboxes_index];
    for (dst, src) in targets
        .iter_mut()
        .zip(LayerInput::hitboxes_at(hitboxes, delta, viewport))
    {
        *dst = src;
    }
}

fn fill_visible(
    source: &Scene,
    meta: Option<&super::scene::RowBatchMeta>,
    dest: &mut Scene,
    candidate: &Candidate,
    translation: Point<ScaledPixels>,
) {
    let viewport = candidate.viewport;
    let local = Bounds {
        origin: viewport.origin - translation,
        size: viewport.size,
    };
    let local_left = local.origin.x;
    let local_top = local.origin.y;
    let local_right = local_left + local.size.width;
    let local_bottom = local_top + local.size.height;
    let vp_left = viewport.origin.x;
    let vp_top = viewport.origin.y;
    let vp_right = vp_left + viewport.size.width;
    let vp_bottom = vp_top + viewport.size.height;
    dest.quads.truncate(candidate.prefix);
    dest.monochrome_sprites.clear();
    dest.subpixel_sprites.clear();
    dest.polychrome_sprites.clear();
    macro_rules! copy_visible {
        ($slice:expr, $field:ident) => {
            for p in $slice {
                let by = p.bounds.origin.y;
                if by >= local_bottom || by + p.bounds.size.height <= local_top {
                    continue;
                }
                let bx = p.bounds.origin.x;
                if bx >= local_right || bx + p.bounds.size.width <= local_left {
                    continue;
                }
                let mut p = *p;
                p.bounds.origin += translation;
                let mx = p.content_mask.bounds.origin.x + translation.x;
                let my = p.content_mask.bounds.origin.y + translation.y;
                let mw = p.content_mask.bounds.size.width;
                let mh = p.content_mask.bounds.size.height;
                if mx <= vp_left && my <= vp_top && mx + mw >= vp_right && my + mh >= vp_bottom {
                    p.content_mask.bounds = viewport;
                    p.order += candidate.order;
                    dest.$field.push(p);
                } else {
                    p.content_mask.bounds.origin.x = mx;
                    p.content_mask.bounds.origin.y = my;
                    p.content_mask.bounds = p.content_mask.bounds.intersect(&viewport);
                    if !p.bounds.intersect(&p.content_mask.bounds).is_empty() {
                        p.order += candidate.order;
                        dest.$field.push(p);
                    }
                }
            }
        };
    }
    macro_rules! copy_interior {
        ($slice:expr, $field:ident) => {
            dest.$field.extend($slice.iter().map(|p| {
                let mut p = *p;
                p.bounds.origin += translation;
                p.content_mask.bounds = viewport;
                p.order += candidate.order;
                p
            }));
        };
    }
    if let Some(meta) = meta {
        let spans = &meta.spans;
        let first = spans.partition_point(|span| span.bottom <= local_top);
        let mut last = first;
        while last < spans.len() && spans[last].top < local_bottom {
            last += 1;
        }
        if first >= last {
            return;
        }
        let is_interior = |s: &super::scene::RowBatchSpan| {
            s.top >= local_top
                && s.bottom <= local_bottom
                && s.left >= local_left
                && s.right <= local_right
                && s.mask_left <= local_left
                && s.mask_top <= local_top
                && s.mask_right >= local_right
                && s.mask_bottom >= local_bottom
        };
        let mut int_start = first;
        while int_start < last && !is_interior(&spans[int_start]) {
            int_start += 1;
        }
        let mut int_end = int_start;
        while int_end < last && is_interior(&spans[int_end]) {
            int_end += 1;
        }
        if first < int_start {
            let a = &spans[first];
            let b = &spans[int_start - 1];
            copy_visible!(&source.quads[a.quads.start..b.quads.end], quads);
            copy_visible!(
                &source.monochrome_sprites[a.mono.start..b.mono.end],
                monochrome_sprites
            );
            copy_visible!(
                &source.subpixel_sprites[a.subpixel.start..b.subpixel.end],
                subpixel_sprites
            );
            copy_visible!(
                &source.polychrome_sprites[a.poly.start..b.poly.end],
                polychrome_sprites
            );
        }
        if int_start < int_end {
            let a = &spans[int_start];
            let b = &spans[int_end - 1];
            copy_interior!(&source.quads[a.quads.start..b.quads.end], quads);
            copy_interior!(
                &source.monochrome_sprites[a.mono.start..b.mono.end],
                monochrome_sprites
            );
            copy_interior!(
                &source.subpixel_sprites[a.subpixel.start..b.subpixel.end],
                subpixel_sprites
            );
            copy_interior!(
                &source.polychrome_sprites[a.poly.start..b.poly.end],
                polychrome_sprites
            );
        }
        if int_end < last {
            let a = &spans[int_end];
            let b = &spans[last - 1];
            copy_visible!(&source.quads[a.quads.start..b.quads.end], quads);
            copy_visible!(
                &source.monochrome_sprites[a.mono.start..b.mono.end],
                monochrome_sprites
            );
            copy_visible!(
                &source.subpixel_sprites[a.subpixel.start..b.subpixel.end],
                subpixel_sprites
            );
            copy_visible!(
                &source.polychrome_sprites[a.poly.start..b.poly.end],
                polychrome_sprites
            );
        }
        return;
    }
    copy_visible!(&source.quads[..], quads);
    copy_visible!(&source.monochrome_sprites[..], monochrome_sprites);
    copy_visible!(&source.subpixel_sprites[..], subpixel_sprites);
    copy_visible!(&source.polychrome_sprites[..], polychrome_sprites);
}

fn write_operations(
    dest: &mut Scene,
    prefix: usize,
    mut root: Option<(&mut Vec<PaintOperation>, usize)>,
    uniform_orders: Option<(Option<u32>, Option<u32>, Option<u32>, Option<u32>)>,
) {
    let ops = &mut dest.paint_operations;
    let quads = &dest.quads[prefix..];
    let mono = &dest.monochrome_sprites;
    let subpixel = &dest.subpixel_sprites;
    let poly = &dest.polychrome_sprites;
    if let Some((qo, mo, so, po)) = uniform_orders {
        let mut groups: [(u32, u8); 4] = [
            (qo.unwrap_or(u32::MAX), 0),
            (mo.unwrap_or(u32::MAX), 1),
            (so.unwrap_or(u32::MAX), 2),
            (po.unwrap_or(u32::MAX), 3),
        ];
        groups.sort_unstable();
        let total = quads.len() + mono.len() + subpixel.len() + poly.len();
        ops.truncate(prefix);
        ops.reserve(total);
        if let Some((parent, start)) = &mut root {
            parent.truncate(*start);
            parent.reserve(total);
        }
        macro_rules! push_all {
            ($slice:expr, $kind:ident) => {
                if let Some((parent, _)) = &mut root {
                    for &p in $slice {
                        ops.push(PaintOperation::Primitive(Primitive::$kind(p)));
                        parent.push(PaintOperation::Primitive(Primitive::$kind(p)));
                    }
                } else {
                    ops.extend(
                        $slice
                            .iter()
                            .map(|&p| PaintOperation::Primitive(Primitive::$kind(p))),
                    );
                }
            };
        }
        for (ord, kind) in groups {
            if ord == u32::MAX {
                break;
            }
            match kind {
                0 => push_all!(quads, Quad),
                1 => push_all!(mono, MonochromeSprite),
                2 => push_all!(subpixel, SubpixelSprite),
                _ => push_all!(poly, PolychromeSprite),
            }
        }
        return;
    }
    let (mut qi, mut mi, mut si, mut pi) = (0usize, 0usize, 0usize, 0usize);
    let mut index = 0usize;
    loop {
        let qo = quads.get(qi).map_or(u32::MAX, |p| p.order);
        let mo = mono.get(mi).map_or(u32::MAX, |p| p.order);
        let so = subpixel.get(si).map_or(u32::MAX, |p| p.order);
        let po = poly.get(pi).map_or(u32::MAX, |p| p.order);
        let order = qo.min(mo).min(so).min(po);
        if order == u32::MAX {
            break;
        }
        macro_rules! write_order {
            ($slice:ident, $cursor:ident, $kind:ident) => {
                while $cursor < $slice.len() && $slice[$cursor].order == order {
                    let p = $slice[$cursor];
                    $cursor += 1;
                    let write =
                        |operations: &mut Vec<PaintOperation>, at| match operations.get_mut(at) {
                            Some(PaintOperation::Primitive(Primitive::$kind(slot))) => *slot = p,
                            Some(slot) => *slot = PaintOperation::Primitive(Primitive::$kind(p)),
                            None => operations.push(PaintOperation::Primitive(Primitive::$kind(p))),
                        };
                    write(ops, prefix + index);
                    if let Some((parent, start)) = &mut root {
                        write(parent, *start + index);
                    }
                    index += 1;
                }
            };
        }
        if qo == order {
            write_order!(quads, qi, Quad);
        }
        if mo == order {
            write_order!(mono, mi, MonochromeSprite);
        }
        if so == order {
            write_order!(subpixel, si, SubpixelSprite);
        }
        if po == order {
            write_order!(poly, pi, PolychromeSprite);
        }
    }
    ops.truncate(prefix + index);
    if let Some((parent, start)) = root {
        parent.truncate(start + index);
    }
}

fn shift_tiles(dest: &mut Scene, candidate: &Candidate, translation: Point<ScaledPixels>) -> bool {
    let delta = translation - candidate.translation;
    let side = paint::TILE_SIZE as f32;
    let cells = |shift: Point<ScaledPixels>| {
        let low = candidate.viewport.origin - shift;
        let high = candidate.viewport.bottom_right() - shift;
        [
            (low.x.0 / side).floor(),
            (low.y.0 / side).floor(),
            (high.x.0 / side).ceil(),
            (high.y.0 / side).ceil(),
        ]
    };
    if cells(translation) != cells(candidate.translation) {
        return false;
    }
    for sprite in &mut dest.polychrome_sprites {
        sprite.bounds.origin += delta;
    }
    move_tile_operations(&mut dest.paint_operations[candidate.prefix..], delta);
    true
}

fn move_tile_operations(operations: &mut [PaintOperation], delta: Point<ScaledPixels>) {
    for op in operations {
        if let PaintOperation::Primitive(Primitive::PolychromeSprite(sprite)) = op {
            sprite.bounds.origin += delta;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
        PlatformInput, Render, ScrollDelta, ScrollEvent, ScrollHandle,
        StatefulInteractiveElement as _, Styled as _, TestAppContext, TouchPhase, Window, div,
        point, px, rgb, uniform_list,
    };
    use std::{cell::Cell, rc::Rc};

    struct Page {
        builds: Rc<Cell<usize>>,
        list: bool,
        read: bool,
        handle: ScrollHandle,
        list_handle: crate::UniformListScrollHandle,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.builds.set(self.builds.get() + 1);
            if self.read {
                self.handle.offset();
            }
            let outer = div().size_full().bg(rgb(0xffffff));
            if self.list {
                outer.child(
                    div()
                        .w(px(200.))
                        .h(px(100.))
                        .rounded_lg()
                        .overflow_hidden()
                        .bg(rgb(0x112233))
                        .child(
                            uniform_list(
                                "rows",
                                100,
                                cx.processor(|_, range: std::ops::Range<usize>, _, _| {
                                    range
                                        .map(|ix| {
                                            div()
                                                .id(("row", ix))
                                                .w_full()
                                                .h(px(20.))
                                                .bg(rgb(0x200000 + ix as u32))
                                                .hover(|s| s.bg(rgb(0xff0000)))
                                                .child("label")
                                        })
                                        .collect()
                                }),
                            )
                            .size_full()
                            .track_scroll(&self.list_handle),
                        ),
                )
            } else {
                outer.child(
                    div()
                        .id("scroller")
                        .overflow_y_scroll()
                        .rounded_lg()
                        .track_scroll(&self.handle)
                        .w(px(200.))
                        .h(px(100.))
                        .bg(rgb(0x112233))
                        .p_1()
                        .children(
                            (0..100).map(|ix| div().w(px(180.)).h(px(20.)).bg(rgb(0x200000 + ix))),
                        ),
                )
            }
        }
    }

    fn scroll(cx: &mut TestAppContext, list: bool, read: bool) -> usize {
        let builds = Rc::new(Cell::new(0));
        let windows = [true, false].map(|layers| {
            let count = if layers {
                builds.clone()
            } else {
                Rc::default()
            };
            let window = cx.add_window(move |_, _| Page {
                builds: count,
                list,
                read,
                handle: ScrollHandle::new(),
                list_handle: crate::UniformListScrollHandle::new(),
            });
            cx.update_window(window.into(), |_, window, cx| {
                window.set_scroll_layers(layers);
                window.draw(cx).clear(cx);
            })
            .unwrap();
            window
        });
        let mut direct = 0;
        let [layered, plain] = [true, false].map(|layers| {
            let handle = windows[usize::from(!layers)];
            (0..55)
                .map(|step| {
                    let before = builds.get();
                    let frame = cx
                        .update_window(handle.into(), |view, window, cx| {
                            window.dispatch_event(
                                PlatformInput::Scroll(ScrollEvent {
                                    position: point(px(20.), px(30.)),
                                    delta: ScrollDelta::Pixels(point(
                                        px(0.),
                                        if step < 40 { px(-7.) } else { px(5.) },
                                    )),
                                    touch_phase: TouchPhase::Moved,
                                    ..Default::default()
                                }),
                                cx,
                            );
                            if step == 12 {
                                cx.notify(view.entity_id());
                            }
                            window.draw(cx).clear(cx);
                            let mut scene = &window.rendered_frame.scene;
                            while let Some(clip) = scene
                                .layers
                                .frames
                                .iter()
                                .find(|layer| layer.tile_size == 0 && layer.key.0 != u32::MAX)
                            {
                                scene = clip.content.scene().unwrap();
                            }
                            let hits = window
                                .rendered_frame
                                .hitboxes
                                .iter()
                                .filter(|hit| {
                                    hit.bounds
                                        .intersect(&hit.content_mask.bounds)
                                        .contains(&window.mouse_position)
                                })
                                .map(|hit| hit.bounds)
                                .collect::<Vec<_>>();
                            (crate::fast::layers::verify::drawn(scene), hits)
                        })
                        .unwrap();
                    if layers && builds.get() == before {
                        assert_ne!(step, 12);
                        direct += 1;
                    }
                    frame
                })
                .collect::<Vec<_>>()
        });
        for (step, (shifted, redrawn)) in layered.iter().zip(&plain).enumerate() {
            assert_eq!(shifted, redrawn, "step {step}");
        }
        direct
    }

    #[crate::test]
    fn retained_div_moves_without_rendering_and_repaints_at_overscan(cx: &mut TestAppContext) {
        assert!(scroll(cx, false, false) > 30);
    }

    #[crate::test]
    fn retained_uniform_rows_move_hitboxes_and_hover_with_their_contents(cx: &mut TestAppContext) {
        assert!(scroll(cx, true, false) > 30);
    }

    #[crate::test]
    fn a_render_offset_read_requires_a_fresh_render(cx: &mut TestAppContext) {
        assert_eq!(scroll(cx, false, true), 0);
    }

    struct ShelfPage {
        builds: Rc<Cell<usize>>,
        thumbs: Vec<std::sync::Arc<crate::RenderImage>>,
        handle: crate::UniformListScrollHandle,
    }

    impl Render for ShelfPage {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.builds.set(self.builds.get() + 1);
            div().size_full().bg(rgb(0x112233)).child(
                uniform_list(
                    "shelf-direct",
                    500,
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|ix| {
                                let thumb = this.thumbs[ix % this.thumbs.len()].clone();
                                div()
                                    .id(("shelf", ix))
                                    .h(px(40.))
                                    .w_full()
                                    .px_2()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .rounded_md()
                                    .bg(rgb(0x223344))
                                    .child(
                                        crate::img(crate::ImageSource::Render(thumb)).size(px(28.)),
                                    )
                                    .child("Photo_00001.png")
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
    fn shelf_with_render_images_scrolls_directly(cx: &mut TestAppContext) {
        let builds = Rc::new(Cell::new(0));
        let thumbs: Vec<_> = (0..4)
            .map(|seed| {
                let mut buf = vec![0u8; 16 * 16 * 4];
                for chunk in buf.chunks_exact_mut(4) {
                    chunk[0] = seed * 40;
                    chunk[1] = 120;
                    chunk[2] = 200;
                    chunk[3] = 255;
                }
                let rgba = image::RgbaImage::from_raw(16, 16, buf).unwrap();
                std::sync::Arc::new(crate::RenderImage::new(vec![image::Frame::new(rgba)]))
            })
            .collect();
        let builds_clone = builds.clone();
        let window = cx.add_window(move |_, _| ShelfPage {
            builds: builds_clone,
            thumbs,
            handle: crate::UniformListScrollHandle::new(),
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let mut direct = 0usize;
        for step in 0..40 {
            let before = builds.get();
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: point(px(100.), px(100.)),
                        delta: ScrollDelta::Pixels(point(
                            px(0.),
                            if step < 25 { px(-28.) } else { px(28.) },
                        )),
                        touch_phase: TouchPhase::Moved,
                        ..Default::default()
                    }),
                    cx,
                );
                window.draw(cx).clear(cx);
            })
            .unwrap();
            if builds.get() == before {
                direct += 1;
            }
        }
        assert!(
            direct > 20,
            "expected >20 direct frames, got {direct} (builds={})",
            builds.get()
        );
    }
}
