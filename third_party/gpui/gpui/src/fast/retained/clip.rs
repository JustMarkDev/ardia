use super::*;
use crate::{AnyView, Element, InspectorElementId, IntoElement, SceneSnapshot};

#[cfg(test)]
mod tests;

pub(super) struct ClipSeed {
    epoch: (u64, u64),
    scale: u32,
    masks: Box<[(HitboxId, ContentMask<Pixels>)]>,
    scene: SceneSnapshot,
}

struct Capture<'a> {
    window: &'a mut Window,
    layers: bool,
    parent: Option<crate::Scene>,
}

impl<'a> Capture<'a> {
    fn begin(window: &'a mut Window, paint: bool) -> Self {
        window.view_cache_disabled += 1;
        let layers = mem::take(&mut window.fast_layers.enabled);
        let parent = paint.then(|| mem::take(&mut window.next_frame.scene));
        Self {
            window,
            layers,
            parent,
        }
    }
}

impl Drop for Capture<'_> {
    fn drop(&mut self) {
        self.window.view_cache_disabled -= 1;
        self.window.fast_layers.enabled = self.layers;
        if let Some(parent) = self.parent.take() {
            self.window.next_frame.scene = parent;
        }
    }
}

struct Stationary {
    view: AnyView,
    clip: ContentMask<Pixels>,
    fresh: bool,
}

enum Content {
    Reused(usize, Rc<ClipSeed>),
    Built {
        record: Option<usize>,
        element: AnyElement,
        masks: Box<[(HitboxId, ContentMask<Pixels>)]>,
        pending: u64,
        capture: bool,
    },
}

impl AnyView {
    #[allow(missing_docs)]
    pub fn stationary_clip(self, clip: Bounds<Pixels>, fresh: bool) -> AnyElement {
        Stationary {
            view: self,
            clip: ContentMask { bounds: clip },
            fresh,
        }
        .into_any_element()
    }
}

impl Stationary {
    fn seed(
        &self,
        window: &Window,
        cx: &App,
        id: &GlobalElementId,
        bounds: Bounds<Pixels>,
    ) -> Option<(usize, Rc<ClipSeed>)> {
        if self.fresh || window.dirty_views.contains(&self.view.entity_id()) {
            return None;
        }
        let previous = window.reusable_cached(id, cx)?;
        let frame = &window.rendered_frame;
        let (index, seed) = frame.retained.stationary.as_ref()?;
        if previous != *index
            || seed.epoch != window.scene_snapshot_epoch()
            || seed.scale != window.scale_factor().to_bits()
            || !window.retained_context_matches(previous, bounds)
        {
            return None;
        }
        let record = &frame.retained.records[previous];
        if record.nested != 0 || !matches!(record.paint, PaintStatus::Painted { .. }) {
            return None;
        }
        let range = &record.prepaint_range;
        let hits = frame
            .hitboxes
            .get(range.start.hitboxes_index..range.end.hitboxes_index)?;
        let pointer = window.mouse_position();
        if hits.len() != seed.masks.len()
            || hits.iter().zip(&seed.masks).any(|(hit, (id, mask))| {
                hit.id != *id
                    || (hit.bounds.contains(&pointer)
                        && hit.content_mask.bounds.contains(&pointer)
                            != mask.intersect(&self.clip).bounds.contains(&pointer))
            })
        {
            return None;
        }
        Some((previous, seed.clone()))
    }

    fn build(
        &self,
        window: &mut Window,
        cx: &mut App,
        id: &GlobalElementId,
        bounds: Bounds<Pixels>,
        capture: bool,
    ) -> Content {
        let pending = window.pending_asset_loads();
        let start = window.prepaint_index();
        let recording = window.begin_retained(id, cx);
        let guard = Capture::begin(window, false);
        let mut element = crate::view::render_view(self.view.clone(), guard.window, cx);
        element.layout_as_root(bounds.size.into(), guard.window, cx);
        element.prepaint_at(bounds.origin, guard.window, cx);
        drop(guard);
        let record = window.finish_retained_prepaint(recording, bounds, None, None, None, cx);
        for draw in &mut window.next_frame.deferred_draws[start.deferred_draws_index..] {
            draw.content_mask = Some(
                draw.content_mask
                    .map_or(self.clip, |mask| mask.intersect(&self.clip)),
            );
        }
        let hits = &mut window.next_frame.hitboxes[start.hitboxes_index..];
        let masks = hits
            .iter_mut()
            .map(|hit| {
                let mask = hit.content_mask;
                hit.content_mask = mask.intersect(&self.clip);
                (hit.id, mask)
            })
            .collect();
        let end = window.prepaint_index();
        let capture = capture
            && start.deferred_draws_index == end.deferred_draws_index
            && start.tooltips_index == end.tooltips_index;
        Content::Built {
            record,
            element,
            masks,
            pending,
            capture,
        }
    }
}

impl Element for Stationary {
    type RequestLayoutState = ();
    type PrepaintState = Content;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::View(self.view.entity_id()))
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = crate::relative(1.).into();
        style.size.height = crate::relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Content {
        let entity = self.view.entity_id();
        let id = id.expect("stationary view id");
        window.set_view_id(entity);
        self.clip = self.clip.intersect(&window.content_mask());
        window.with_rendered_view(entity, |window| {
            let capture = window.retained_state.view_retention
                && !window.is_a11y_active()
                && !window.is_inspector_picking(cx)
                && !window.is_view_caching_disabled()
                && !cx.has_active_drag()
                && !crate::fast::layers::paint::inside_layer(window)
                && !window.next_frame.scene.effects_active()
                && window.next_frame.retained.stationary.is_none();
            if !capture {
                return window.with_content_mask(Some(self.clip), |window| {
                    self.build(window, cx, id, bounds, false)
                });
            }
            if let Some((previous, seed)) = self.seed(window, cx, id, bounds) {
                let first = window.next_frame.hitboxes.len();
                let index = window.reuse_retained_prepaint(previous, false, cx);
                for (hit, (_, mask)) in window.next_frame.hitboxes[first..]
                    .iter_mut()
                    .zip(&seed.masks)
                {
                    hit.content_mask = mask.intersect(&self.clip);
                }
                note_view_cache_hit(window, entity);
                Content::Reused(index, seed)
            } else {
                self.build(window, cx, id, bounds, true)
            }
        })
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        content: &mut Content,
        window: &mut Window,
        cx: &mut App,
    ) {
        let clip = self.clip;
        let device_clip = window.cover_bounds(clip.bounds);
        let id = id.expect("stationary view id");
        window.with_rendered_view(self.view.entity_id(), |window| match content {
            Content::Reused(index, seed) => {
                window.replay_retained_paint(*index, Some((&seed.scene, device_clip)));
                window.next_frame.retained.stationary = Some((*index, seed.clone()));
            }
            Content::Built {
                record,
                element,
                masks,
                pending,
                capture,
            } => {
                let recording = window.begin_retained_paint(*record, id, cx);
                let guard = Capture::begin(window, *capture);
                if *capture {
                    let controls = guard.window.next_frame.window_control_hitboxes.len();
                    let inputs = guard.window.next_frame.input_handlers.len();
                    element.paint(guard.window, cx);
                    let scene = mem::take(&mut guard.window.next_frame.scene);
                    drop(guard);
                    let added = &mut window.next_frame.window_control_hitboxes[controls..];
                    for (_, hit) in added.iter_mut() {
                        hit.content_mask = hit.content_mask.intersect(&clip);
                    }
                    let eligible = added.is_empty()
                        && window.next_frame.input_handlers.len() == inputs
                        && scene.attached_native_views().next().is_none()
                        && scene.fast_rounded_clip.scopes.is_empty()
                        && scene.surfaces.is_empty()
                        && scene.animations.is_empty()
                        && scene.layers.frames.is_empty()
                        && !window.next_frame.scene.effects_active();
                    let scene = scene.into_snapshot();
                    window.next_frame.scene.replay_snapshot_translated(
                        &scene,
                        crate::Point::default(),
                        device_clip,
                    );
                    if eligible
                        && let Some(index) = *record
                        && *pending == window.pending_asset_loads()
                    {
                        window.next_frame.retained.stationary = Some((
                            index,
                            Rc::new(ClipSeed {
                                epoch: window.scene_snapshot_epoch(),
                                scale: window.scale_factor().to_bits(),
                                masks: mem::take(masks),
                                scene,
                            }),
                        ));
                    }
                } else {
                    guard
                        .window
                        .with_content_mask(Some(clip), |window| element.paint(window, cx));
                    drop(guard);
                }
                window.finish_retained_paint(recording, cx);
            }
        });
    }
}
