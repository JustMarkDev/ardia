use super::{
    backdrop::{LayerContent, LayerStack, may_need_backing},
    composited_groups::{CompositedLayout, Container, PreparedGroup},
    layout_writes::{self, Writer},
    liquid_glass::{
        Pool, PoolOps, appearance, holes_within, new_layer, pieces_around, pieces_path,
        same_appearance, set_layer_color, transparent_class,
    },
    native_views::set_rounded_path,
};
use gpui::{
    BackdropAppearance, Bounds, DrawOrder, ScaledPixels, VisualEffectBlending, VisualEffectLayers,
    VisualEffectMaterial, VisualEffectRegion, VisualEffectState,
};
use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool},
};
use objc2_app_kit::{
    NSAppearanceCustomization, NSColor, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode,
};
use objc2_core_graphics::{CGMutablePath, CGPath};
#[cfg(test)]
use objc2_foundation::NSString;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::{
    cell::RefCell,
    ptr,
    rc::Rc,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

const FALLBACK_MATERIAL: NSVisualEffectMaterial = NSVisualEffectMaterial::HUDWindow;

fn effect_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUIVisualEffectView", class!(NSVisualEffectView)))
}

pub(super) fn ns_material(material: VisualEffectMaterial) -> NSVisualEffectMaterial {
    match material {
        VisualEffectMaterial::Titlebar => NSVisualEffectMaterial::Titlebar,
        VisualEffectMaterial::Selection => NSVisualEffectMaterial::Selection,
        VisualEffectMaterial::Menu => NSVisualEffectMaterial::Menu,
        VisualEffectMaterial::Popover => NSVisualEffectMaterial::Popover,
        VisualEffectMaterial::Sidebar => NSVisualEffectMaterial::Sidebar,
        VisualEffectMaterial::HeaderView => NSVisualEffectMaterial::HeaderView,
        VisualEffectMaterial::Sheet => NSVisualEffectMaterial::Sheet,
        VisualEffectMaterial::WindowBackground => NSVisualEffectMaterial::WindowBackground,
        VisualEffectMaterial::HudWindow => NSVisualEffectMaterial::HUDWindow,
        VisualEffectMaterial::FullScreenUi => NSVisualEffectMaterial::FullScreenUI,
        VisualEffectMaterial::ToolTip => NSVisualEffectMaterial::ToolTip,
        VisualEffectMaterial::ContentBackground => NSVisualEffectMaterial::ContentBackground,
        VisualEffectMaterial::UnderWindowBackground => {
            NSVisualEffectMaterial::UnderWindowBackground
        }
        VisualEffectMaterial::UnderPageBackground => NSVisualEffectMaterial::UnderPageBackground,
        VisualEffectMaterial::Raw(raw) => NSVisualEffectMaterial(raw as isize),
    }
}

/// The material to show once AppKit has been asked for `requested` and
/// reports `read_back`: the requested one if it was kept, and the heads-up
/// display material otherwise.
pub(super) fn material_after_read_back(requested: isize, read_back: isize) -> isize {
    if read_back == requested {
        requested
    } else {
        FALLBACK_MATERIAL.0
    }
}

fn set_material(effect: &NSVisualEffectView, material: VisualEffectMaterial) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    let requested = ns_material(material).0;
    effect.setMaterial(NSVisualEffectMaterial(requested));
    let read_back = effect.material().0;
    let shown = material_after_read_back(requested, read_back);
    if shown != requested {
        if read_back != shown {
            effect.setMaterial(NSVisualEffectMaterial(shown));
        }
        if !WARNED.swap(true, Ordering::Relaxed) {
            log::warn!(
                "NSVisualEffectView kept material {read_back} for {requested}; showing {shown}"
            );
        }
    }
}

pub(super) fn ns_blending(blending: VisualEffectBlending) -> NSVisualEffectBlendingMode {
    match blending {
        VisualEffectBlending::BehindWindow => NSVisualEffectBlendingMode::BehindWindow,
        VisualEffectBlending::WithinWindow => NSVisualEffectBlendingMode::WithinWindow,
    }
}

pub(super) fn ns_state(state: VisualEffectState) -> NSVisualEffectState {
    match state {
        VisualEffectState::FollowsWindowActiveState => {
            NSVisualEffectState::FollowsWindowActiveState
        }
        VisualEffectState::Active => NSVisualEffectState::Active,
        VisualEffectState::Inactive => NSVisualEffectState::Inactive,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum EffectMask {
    Square,
    Rounded {
        radius: f64,
        corners: usize,
        continuous: bool,
    },
    Shaped {
        clip: [f64; 4],
        size: [f64; 2],
        radii: [f64; 4],
        continuous: bool,
        triangle: Option<[[f64; 2]; 3]>,
    },
}

impl EffectMask {
    pub(super) fn new(
        size: [f64; 2],
        clip: Option<[f64; 4]>,
        radii: [f64; 4],
        continuous: bool,
        triangle: Option<[[f32; 2]; 3]>,
    ) -> Self {
        let [width, height] = size;
        if let Some(corners) = triangle {
            return Self::Shaped {
                clip: clip.unwrap_or([0., 0., width, height]),
                size,
                radii: [0.; 4],
                continuous: false,
                triangle: Some(
                    corners.map(|[x, y]| [width * f64::from(x), height * (1. - f64::from(y))]),
                ),
            };
        }
        let limit = (width.min(height) / 2.).max(0.);
        let radii = radii.map(|radius| {
            if radius.is_finite() {
                radius.clamp(0., limit)
            } else {
                0.
            }
        });
        let radius = radii.into_iter().fold(0., f64::max);
        let uniform = radii
            .iter()
            .all(|corner| *corner == 0. || *corner == radius);
        match clip {
            None if radius == 0. => Self::Square,
            None if uniform => Self::Rounded {
                radius,
                corners: rounded_corners(radii),
                continuous,
            },
            clip => Self::Shaped {
                clip: clip.unwrap_or([0., 0., width, height]),
                size,
                radii,
                continuous: continuous && uniform,
                triangle: None,
            },
        }
    }

    fn shown(self, [width, height]: [f64; 2]) -> [f64; 4] {
        match self {
            Self::Shaped {
                clip: [x, y, w, h], ..
            } => [x, y, x + w, y + h],
            _ => [0., 0., width, height],
        }
    }

    fn apply(self, view: &NSView, size: [f64; 2], holes: &[[f64; 4]]) {
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![view, layer] };
        let Some(layer) = layer else {
            return;
        };
        let cut = (!holes.is_empty()).then(|| {
            let pieces = pieces_around(self.shown(size), holes.iter().copied());
            let [width, height] = size;
            let layer = &layer;
            move |frame_origin: [f64; 2]| unsafe {
                let cut: Retained<AnyObject> = if matches!(self, Self::Shaped { .. }) {
                    msg_send![class!(CAShapeLayer), layer]
                } else {
                    super::liquid_glass::mask_layer(layer, true)
                };
                let [x, y] = frame_origin;
                let _: () = msg_send![&*cut, setFrame: rect([x, y, width, height])];
                let path = pieces_path(&pieces);
                let path: *const objc2_core_graphics::CGPath = &**path;
                let _: () = msg_send![&*cut, setPath: path];
                cut
            }
        });
        unsafe {
            let (radius, corners, curve, mask) = match self {
                Self::Square => (0., 15, false, cut.map(|cut| cut([0., 0.]))),
                Self::Rounded {
                    radius,
                    corners,
                    continuous,
                } => (radius, corners, continuous, cut.map(|cut| cut([0., 0.]))),
                Self::Shaped {
                    clip,
                    size,
                    radii,
                    continuous,
                    triangle,
                } => {
                    let mask = new_layer();
                    let _: () = msg_send![&*mask, setFrame: rect(clip)];
                    let _: () = msg_send![&*mask, setMasksToBounds: Bool::YES];
                    let inside_clip = [-clip[0], -clip[1]];
                    if triangle.is_none() && radii.iter().all(|radius| *radius == 0.) {
                        match &cut {
                            Some(cut) => {
                                let _: () = msg_send![&*mask, addSublayer: &*cut(inside_clip)];
                            }
                            None => set_layer_color(&mask, Some(&NSColor::blackColor())),
                        }
                    } else {
                        let shape: Retained<AnyObject> = if continuous {
                            new_layer()
                        } else {
                            msg_send![class!(CAShapeLayer), layer]
                        };
                        let [width, height] = size;
                        let _: () = msg_send![
                            &*shape,
                            setFrame: rect([-clip[0], -clip[1], width, height])
                        ];
                        match triangle {
                            Some(corners) => set_triangle_path(&shape, corners),
                            None if continuous => {
                                set_layer_color(&shape, Some(&NSColor::blackColor()));
                                let radius = radii.into_iter().fold(0., f64::max);
                                let _: () = msg_send![&*shape, setCornerRadius: radius];
                                let _: () = msg_send![&*shape, setCornerCurve: corner_curve(true)];
                                let _: () =
                                    msg_send![&*shape, setMaskedCorners: rounded_corners(radii)];
                            }
                            None => set_rounded_path(&shape, [0., 0., width, height], radii),
                        }
                        if let Some(cut) = &cut {
                            let _: () = msg_send![&*shape, setMask: &*cut([0., 0.])];
                        }
                        let _: () = msg_send![&*mask, addSublayer: &*shape];
                    }
                    (0., 15, false, Some(mask))
                }
            };
            let _: () = msg_send![&*layer, setCornerRadius: radius];
            let _: () = msg_send![&*layer, setCornerCurve: corner_curve(curve)];
            let _: () = msg_send![&*layer, setMaskedCorners: corners];
            let _: () = msg_send![&*layer, setMasksToBounds: Bool::new(radius > 0.)];
            let _: () = msg_send![&*layer, setMask: mask.as_deref()];
        }
    }
}

fn rounded_corners(radii: [f64; 4]) -> usize {
    radii
        .into_iter()
        .zip([4, 8, 2, 1])
        .filter(|(corner, _)| *corner > 0.)
        .fold(0, |corners, (_, corner)| corners | corner)
}

fn corner_curve(continuous: bool) -> &'static objc2_foundation::NSString {
    if continuous {
        objc2_foundation::ns_string!("continuous")
    } else {
        objc2_foundation::ns_string!("circular")
    }
}

pub(super) unsafe fn set_triangle_path(shape: &AnyObject, corners: [[f64; 2]; 3]) {
    let path = CGMutablePath::new();
    let no_transform = ptr::null();
    unsafe {
        let [[x, y], ..] = corners;
        CGMutablePath::move_to_point(Some(&path), no_transform, x, y);
        for [x, y] in &corners[1..] {
            CGMutablePath::add_line_to_point(Some(&path), no_transform, *x, *y);
        }
        CGMutablePath::close_subpath(Some(&path));
        let path: *const CGPath = &**path;
        let _: () = msg_send![shape, setPath: path];
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct EffectPlacement {
    pub(super) frame: [f64; 4],
    pub(super) mask: EffectMask,
    pub(super) material: VisualEffectMaterial,
    pub(super) blending: VisualEffectBlending,
    pub(super) state: VisualEffectState,
    pub(super) emphasized: bool,
    pub(super) appearance: BackdropAppearance,
    pub(super) layers: Option<Arc<VisualEffectLayers>>,
    pub(super) alpha: f64,
    pub(super) scale_factor: f64,
    pub(super) holes: Vec<[f64; 4]>,
    pub(super) layer: Option<u64>,
}

impl EffectPlacement {
    pub(super) fn new(
        region: &VisualEffectRegion,
        scale_factor: f64,
        gpui_frame: [f64; 4],
    ) -> Option<Self> {
        let points = |value: ScaledPixels| f64::from(value) / scale_factor;
        let [gpui_x, gpui_y, _, gpui_height] = gpui_frame;
        let bounds = region.bounds;
        let (x, top) = (points(bounds.origin.x), points(bounds.origin.y));
        let (width, height) = (points(bounds.size.width), points(bounds.size.height));
        let frame = [
            gpui_x + x,
            gpui_y + gpui_height - top - height,
            width,
            height,
        ];
        if !frame.iter().all(|value| value.is_finite()) || width <= 0. || height <= 0. {
            return None;
        }
        let clip = if region.is_clipped() {
            let visible = region.visible_bounds();
            let visible_width = points(visible.size.width);
            let visible_height = points(visible.size.height);
            let rect = [
                points(visible.origin.x) - x,
                top + height - points(visible.origin.y) - visible_height,
                visible_width,
                visible_height,
            ];
            if !rect.iter().all(|value| value.is_finite())
                || visible_width <= 0.
                || visible_height <= 0.
            {
                return None;
            }
            Some(rect)
        } else {
            None
        };
        let radii = region.corner_radii;
        let radii = [
            radii.top_left,
            radii.top_right,
            radii.bottom_right,
            radii.bottom_left,
        ]
        .map(points);
        Some(Self {
            frame,
            mask: EffectMask::new(
                [width, height],
                clip,
                radii,
                region.continuous,
                region.triangle,
            ),
            material: region.material,
            blending: region.blending,
            state: region.state,
            emphasized: region.emphasized,
            appearance: region.appearance,
            layers: region.layers.clone(),
            alpha: if region.alpha.is_nan() {
                1.
            } else {
                f64::from(region.alpha).clamp(0., 1.)
            },
            scale_factor,
            holes: Vec::new(),
            layer: None,
        })
    }

    fn size(&self) -> [f64; 2] {
        [self.frame[2], self.frame[3]]
    }
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct EffectLayout {
    regions: Vec<(u64, DrawOrder, EffectPlacement)>,
}

impl EffectLayout {
    pub(super) fn new(
        regions: &[VisualEffectRegion],
        scale_factor: f64,
        gpui_frame: [f64; 4],
    ) -> Self {
        Self {
            regions: regions
                .iter()
                .filter_map(|region| {
                    let placement = EffectPlacement::new(region, scale_factor, gpui_frame)?;
                    Some((region.id, region.order, placement))
                })
                .collect(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub(super) fn with_holes(
        mut self,
        holes: &[(DrawOrder, Bounds<ScaledPixels>)],
        scale_factor: f64,
        [gpui_x, gpui_y, _, gpui_height]: [f64; 4],
    ) -> Self {
        if holes.is_empty() {
            return self;
        }
        let points = |value: ScaledPixels| f64::from(value) / scale_factor;
        for (_, order, placement) in &mut self.regions {
            let [frame_x, frame_y, _, _] = placement.frame;
            let local = holes
                .iter()
                .filter(|(at, _)| at == order)
                .map(|(_, hole)| {
                    let height = points(hole.size.height);
                    [
                        gpui_x + points(hole.origin.x) - frame_x,
                        gpui_y + gpui_height - points(hole.origin.y) - height - frame_y,
                        points(hole.size.width),
                        height,
                    ]
                })
                .collect::<Vec<_>>();
            if !local.is_empty() {
                placement.holes = holes_within(placement.mask.shown(placement.size()), local);
            }
        }
        self
    }

    pub(super) fn composited(
        mut self,
        groups: &[PreparedGroup],
        containers: &CompositedLayout,
        regions: &[VisualEffectRegion],
    ) -> Self {
        if groups.is_empty() {
            return self;
        }
        for (id, _, placement) in &mut self.regions {
            let Some(group) = groups
                .iter()
                .map(|prepared| &prepared.group)
                .find(|group| group.effects.contains(id))
            else {
                continue;
            };
            let (Some(container), Some(region)) = (
                containers.container(group.key),
                regions.iter().find(|region| region.id == *id),
            ) else {
                continue;
            };
            let [x, y] = container.effect_origin;
            placement.frame[0] -= x;
            placement.frame[1] -= y;
            placement.alpha = f64::from(group.alpha_within(region));
            placement.holes.clear();
            placement.layer = Some(group.key);
        }
        self
    }

    fn wanted_views(&self) -> Vec<(u64, EffectPlacement)> {
        self.regions
            .iter()
            .map(|(id, _, placement)| (*id, placement.clone()))
            .collect()
    }

    pub(super) fn order_entries(&self) -> Vec<(DrawOrder, u64, [f64; 4])> {
        let mut entries = self
            .regions
            .iter()
            .filter(|(_, _, placement)| placement.layer.is_none())
            .map(|(id, order, placement)| {
                let visible = match placement.mask {
                    EffectMask::Shaped { clip, .. } => [
                        placement.frame[0] + clip[0],
                        placement.frame[1] + clip[1],
                        clip[2],
                        clip[3],
                    ],
                    _ => placement.frame,
                };
                (*order, *id, visible)
            })
            .collect::<Vec<_>>();
        entries.sort_by_key(|(order, ..)| *order);
        entries
    }
}

#[derive(Clone)]
pub(super) struct EffectView {
    view: Retained<NSView>,
    layers: Rc<RefCell<Option<LayerStack>>>,
}

#[derive(Default)]
pub(super) struct EffectHost {
    views: Pool<EffectView, u64, EffectPlacement>,
}

impl EffectHost {
    pub(super) fn invalidate_frames(&mut self) {
        self.views.invalidate_frames();
    }

    pub(super) fn changes_shown(&self, layout: &EffectLayout) -> bool {
        self.views
            .changes_where(&layout.wanted_views(), |prev, next| {
                prev.frame != next.frame
                    || prev.mask != next.mask
                    || prev.holes != next.holes
                    || prev.layer != next.layer
            })
    }

    pub(super) fn sync(
        &mut self,
        layout: &EffectLayout,
        host: &NSView,
        gpui_view: &NSView,
        containers: &[Container<'_>],
        fullscreen: bool,
    ) -> Vec<(DrawOrder, Retained<NSView>)> {
        let wanted = layout.wanted_views();
        let mut ops = EffectOps {
            host,
            gpui_view,
            containers,
            fullscreen,
            changed: Vec::new(),
        };
        let views = self.views.sync(&wanted, &mut ops);
        let mut seen: Vec<*const NSView> = Vec::new();
        for view in &ops.changed {
            let ptr = Retained::as_ptr(view);
            if !seen.contains(&ptr) {
                seen.push(ptr);
                layout_writes::layout_subtree(view, &[view]);
            }
        }
        layout
            .regions
            .iter()
            .zip(views)
            .map(|((_, order, _), view)| (*order, view.view))
            .collect()
    }

    pub(super) fn is_idle(&self) -> bool {
        self.views.is_idle()
    }

    pub(super) fn sync_or_defer_backings(
        effects: Option<&Self>,
        stale: &mut bool,
        looks_key: bool,
        fullscreen: bool,
    ) {
        match effects {
            Some(effects) => effects.sync_backings(looks_key, fullscreen),
            None => *stale = true,
        }
    }

    pub(super) fn flush_deferred_backings(
        effects: Option<&Self>,
        stale: &mut bool,
        looks_key: bool,
        fullscreen: bool,
    ) {
        if let Some(effects) = effects.filter(|_| *stale) {
            *stale = false;
            effects.sync_backings(looks_key, fullscreen);
        }
    }

    pub(super) fn sync_backings(&self, looks_key: bool, fullscreen: bool) {
        for view in self.views.views() {
            if let (Some(effect), Some(stack)) = (
                view.view.downcast_ref::<NSVisualEffectView>(),
                view.layers.borrow().as_ref(),
            ) {
                stack.sync_effect_backing(effect, looks_key, fullscreen);
            }
        }
    }

    pub(super) fn owned_views(&self) -> impl Iterator<Item = &Retained<NSView>> {
        self.views.views().map(|view| &view.view)
    }

    pub(super) fn remove(self) {
        for view in self.owned_views() {
            view.removeFromSuperview();
        }
    }
}

struct EffectOps<'a> {
    host: &'a NSView,
    gpui_view: &'a NSView,
    containers: &'a [Container<'a>],
    fullscreen: bool,
    changed: Vec<Retained<NSView>>,
}

impl EffectOps<'_> {
    fn container(&self, placement: &EffectPlacement) -> Option<&Container<'_>> {
        let key = placement.layer?;
        self.containers
            .iter()
            .find(|container| container.key == key)
    }

    fn parent(&self, placement: &EffectPlacement) -> &NSView {
        self.container(placement)
            .map_or(self.host, |container| container.view)
    }

    fn sync_backing(&self, effect_view: &EffectView) {
        if let (Some(effect), Some(stack)) = (
            effect_view.view.downcast_ref::<NSVisualEffectView>(),
            effect_view.layers.borrow().as_ref(),
        ) {
            stack.sync_effect_backing(
                effect,
                effect_view
                    .view
                    .window()
                    .is_some_and(|window| super::backdrop_looks_key_window(&window)),
                self.fullscreen,
            );
        }
    }
}

impl PoolOps<EffectView, EffectPlacement> for EffectOps<'_> {
    fn create(&mut self) -> EffectView {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        let view: Retained<NSView> =
            unsafe { msg_send![msg_send![effect_class(), alloc], initWithFrame: frame] };
        view.setWantsLayer(true);
        view.setHidden(true);
        EffectView {
            view,
            layers: Rc::default(),
        }
    }

    fn apply(
        &mut self,
        effect_view: &EffectView,
        placement: &EffectPlacement,
        previous: Option<&EffectPlacement>,
    ) {
        let view = &effect_view.view;
        let parent = self.parent(placement);
        let reparent =
            unsafe { view.superview() }.is_none_or(|superview| !std::ptr::eq(&*superview, parent));
        if reparent {
            super::native_views::anchor_to_metal(view, std::ptr::eq(parent, self.host));
            match self.container(placement) {
                Some(container) => container.view.addSubview_positioned_relativeTo(
                    view,
                    NSWindowOrderingMode::Below,
                    Some(container.content),
                ),
                None => self.host.addSubview_positioned_relativeTo(
                    view,
                    NSWindowOrderingMode::Below,
                    Some(self.gpui_view),
                ),
            }
        }
        if previous.is_none_or(|previous| previous.frame != placement.frame) {
            let target = rect(placement.frame);
            if view.frame() != target {
                layout_writes::record_in_view(Writer::VisualEffect, view);
                view.setFrame(target);
            }
        }
        if let Some(effect) = view.downcast_ref::<NSVisualEffectView>() {
            if previous.is_none_or(|previous| previous.material != placement.material) {
                set_material(effect, placement.material);
            }
            if previous.is_none_or(|previous| previous.blending != placement.blending) {
                effect.setBlendingMode(ns_blending(placement.blending));
            }
            if previous.is_none_or(|previous| previous.state != placement.state) {
                effect.setState(ns_state(placement.state));
            }
            if previous.is_none_or(|previous| previous.emphasized != placement.emphasized) {
                effect.setEmphasized(placement.emphasized);
            }
            if previous.is_none_or(|previous| previous.appearance != placement.appearance) {
                let target = appearance(Some(placement.appearance));
                if !same_appearance(effect.appearance().as_deref(), target.as_deref()) {
                    layout_writes::record_in_view(Writer::Appearance, effect);
                    effect.setAppearance(target.as_deref());
                }
            }
        }
        if previous.is_none_or(|previous| previous.alpha != placement.alpha) {
            view.setAlphaValue(placement.alpha);
        }
        if previous.is_none_or(|previous| {
            previous.mask != placement.mask
                || previous.holes != placement.holes
                || (!placement.holes.is_empty() && previous.size() != placement.size())
        }) {
            placement
                .mask
                .apply(view, placement.size(), &placement.holes);
        }
        apply_layers(effect_view, placement, previous);
        self.sync_backing(effect_view);
        if reparent
            || previous.is_none_or(|old| {
                old.frame != placement.frame
                    || old.mask != placement.mask
                    || old.holes != placement.holes
            })
        {
            self.changed.push(view.clone());
        }
    }

    fn placement_parent(&self, placement: &EffectPlacement) -> *const NSView {
        self.parent(placement)
    }

    fn show(&mut self, view: &EffectView) {
        self.sync_backing(view);
        view.view.setHidden(false);
        self.changed.push(view.view.clone());
    }

    fn hide(&mut self, view: &EffectView) {
        view.view.setHidden(true);
    }

    fn discard(&mut self, view: EffectView) {
        view.view.removeFromSuperview();
    }
}

fn apply_layers(
    effect_view: &EffectView,
    placement: &EffectPlacement,
    previous: Option<&EffectPlacement>,
) {
    let mut stack = effect_view.layers.borrow_mut();
    let bare = VisualEffectLayers::default();
    let shows_backing_material = effect_view
        .view
        .downcast_ref::<NSVisualEffectView>()
        .is_some_and(|effect| {
            may_need_backing(effect.material().0)
                || effect.blendingMode() == NSVisualEffectBlendingMode::BehindWindow
        });
    let layers = match placement.layers.as_deref() {
        Some(layers) => layers,
        None if shows_backing_material => &bare,
        None => {
            if let Some(stack) = stack.take() {
                stack.view.removeFromSuperview();
            }
            return;
        }
    };
    let [width, height] = placement.size();
    let size = NSSize::new(width, height);
    let created = stack.is_none();
    let stack = stack.get_or_insert_with(|| {
        let stack = LayerStack::new(NSRect::new(NSPoint::new(0., 0.), size));
        effect_view.view.addSubview_positioned_relativeTo(
            &stack.view,
            NSWindowOrderingMode::Below,
            None,
        );
        stack
    });
    let previous = previous.filter(|_| !created);
    if previous.is_none_or(|previous| previous.size() != placement.size()) {
        layout_writes::record_in_view(Writer::VisualEffect, &effect_view.view);
        stack.view.setFrame(NSRect::new(NSPoint::new(0., 0.), size));
        stack.set_size(size);
    }
    if previous.is_none_or(|previous| {
        previous.layers != placement.layers
            || previous.scale_factor != placement.scale_factor
            || previous.appearance != placement.appearance
    }) {
        stack.set_content(
            &LayerContent::for_effect(layers, placement.appearance),
            placement.scale_factor,
        );
    }
}

fn rect([x, y, width, height]: [f64; 4]) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        BackdropGradient, BackdropGradients, Bounds, Corners, GrainLayer, GrainTexture, point,
        rgba, size,
    };
    use objc2_app_kit::{NSAppearanceNameAqua, NSAppearanceNameDarkAqua};
    use objc2_core_graphics::CGColor;
    use objc2_foundation::NSArray;

    fn region(x: f32, radii: [f32; 4]) -> VisualEffectRegion {
        VisualEffectRegion {
            id: 1,
            order: 1,
            bounds: Bounds {
                origin: point(ScaledPixels(x), ScaledPixels(40.)),
                size: size(ScaledPixels(100.), ScaledPixels(60.)),
            },
            content_mask: Bounds {
                origin: point(ScaledPixels(0.), ScaledPixels(0.)),
                size: size(ScaledPixels(800.), ScaledPixels(600.)),
            },
            continuous: false,
            corner_radii: Corners {
                top_left: ScaledPixels(radii[0]),
                top_right: ScaledPixels(radii[1]),
                bottom_right: ScaledPixels(radii[2]),
                bottom_left: ScaledPixels(radii[3]),
            },
            material: VisualEffectMaterial::HudWindow,
            blending: VisualEffectBlending::WithinWindow,
            state: VisualEffectState::Active,
            emphasized: true,
            appearance: gpui::BackdropAppearance::System,
            layers: None,
            alpha: 1.,
            triangle: None,
        }
    }

    #[test]
    fn materials_blending_and_states_map_to_appkit_values() {
        let raw = VisualEffectMaterial::ALL.map(|material| ns_material(material).0);
        assert_eq!(raw, [3, 4, 5, 6, 7, 10, 11, 12, 13, 15, 17, 18, 21, 22]);
        assert_eq!(ns_blending(VisualEffectBlending::BehindWindow).0, 0);
        assert_eq!(ns_blending(VisualEffectBlending::WithinWindow).0, 1);
        assert_eq!(ns_state(VisualEffectState::FollowsWindowActiveState).0, 0);
        assert_eq!(ns_state(VisualEffectState::Active).0, 1);
        assert_eq!(ns_state(VisualEffectState::Inactive).0, 2);
    }

    #[test]
    fn placement_converts_device_pixels_to_flipped_points() {
        let placement =
            EffectPlacement::new(&region(60., [0.; 4]), 2., [0., 10., 400., 300.]).unwrap();
        assert_eq!(placement.frame, [30., 260., 50., 30.]);
        assert_eq!(placement.mask, EffectMask::Square);
        assert_eq!(placement.material, VisualEffectMaterial::HudWindow);
        assert!(placement.emphasized);

        let mut broken = region(60., [0.; 4]);
        broken.bounds.size.width = ScaledPixels(f32::NAN);
        assert_eq!(
            EffectPlacement::new(&broken, 2., [0., 0., 400., 300.]),
            None
        );
    }

    #[test]
    fn corner_masks_round_whole_views_and_shape_uneven_or_clipped_ones() {
        let rounded = EffectPlacement::new(&region(0., [20., 20., 0., 0.]), 2., [0.; 4]).unwrap();
        assert_eq!(
            rounded.mask,
            EffectMask::Rounded {
                radius: 10.,
                corners: 4 | 8,
                continuous: false,
            }
        );

        let uneven = EffectPlacement::new(&region(0., [20., 8., 400., 0.]), 2., [0.; 4]).unwrap();
        assert_eq!(
            uneven.mask,
            EffectMask::Shaped {
                clip: [0., 0., 50., 30.],
                size: [50., 30.],
                radii: [10., 4., 15., 0.],
                continuous: false,
                triangle: None,
            }
        );

        let mut clipped = region(60., [20.; 4]);
        clipped.content_mask = Bounds {
            origin: point(ScaledPixels(80.), ScaledPixels(60.)),
            size: size(ScaledPixels(800.), ScaledPixels(600.)),
        };
        let clipped = EffectPlacement::new(&clipped, 2., [0., 0., 400., 300.]).unwrap();
        assert_eq!(
            clipped.mask,
            EffectMask::Shaped {
                clip: [10., 0., 40., 20.],
                size: [50., 30.],
                radii: [10.; 4],
                continuous: false,
                triangle: None,
            }
        );

        assert_eq!(
            EffectMask::new([50., 30.], None, [f64::NAN, -3., 0., 0.], false, None),
            EffectMask::Square
        );
    }

    #[test]
    fn layout_skips_regions_it_cannot_place() {
        let mut broken = region(0., [0.; 4]);
        broken.bounds.origin.x = ScaledPixels(f32::INFINITY);
        let layout = EffectLayout::new(&[region(0., [0.; 4]), broken], 2., [0.; 4]);
        assert_eq!(layout.regions.len(), 1);
        assert!(!layout.is_empty());
        assert!(EffectLayout::new(&[], 2., [0.; 4]).is_empty());
    }

    fn new_view(frame: [f64; 4]) -> Retained<NSView> {
        unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: rect(frame)] }
    }

    struct Harness {
        host: Retained<NSView>,
        gpui_view: Retained<NSView>,
        view: EffectView,
        applied: Option<EffectPlacement>,
        fullscreen: bool,
    }

    impl Harness {
        fn new() -> Self {
            let host = new_view([0., 0., 800., 600.]);
            let gpui_view = new_view([0., 0., 800., 600.]);
            host.addSubview(&gpui_view);
            let view = EffectOps {
                host: &host,
                gpui_view: &gpui_view,
                containers: &[],
                fullscreen: false,
                changed: Vec::new(),
            }
            .create();
            Self {
                host,
                gpui_view,
                view,
                applied: None,
                fullscreen: false,
            }
        }

        fn apply(&mut self, placement: EffectPlacement) {
            EffectOps {
                host: &self.host,
                gpui_view: &self.gpui_view,
                containers: &[],
                fullscreen: self.fullscreen,
                changed: Vec::new(),
            }
            .apply(&self.view, &placement, self.applied.as_ref());
            self.applied = Some(placement);
        }

        fn effect(&self) -> &NSVisualEffectView {
            self.view
                .view
                .downcast_ref::<NSVisualEffectView>()
                .expect("an NSVisualEffectView")
        }
    }

    fn panel_layers() -> VisualEffectLayers {
        VisualEffectLayers {
            tint: Some(rgba(0x10101040)),
            gradients: BackdropGradients {
                base: Some(BackdropGradient::even(
                    &[rgba(0xff0000ff), rgba(0x0000ffff)],
                    [0.5, 1.],
                    [0.5, 0.],
                )),
                overlay: Some(BackdropGradient::even(
                    &[rgba(0x00ff0000), rgba(0x00ff00ff)],
                    [0., 0.],
                    [1., 1.],
                )),
                opacity: 0.6,
            },
            grain: Some(GrainLayer {
                texture: GrainTexture::Sand,
                intensity: 0.3,
                seed: 7,
            }),
            display_p3: true,
        }
    }

    fn panel(material: VisualEffectMaterial) -> EffectPlacement {
        let mut region = region(0., [0.; 4]);
        region.material = material;
        EffectPlacement::new(&region, 2., [0., 0., 800., 600.]).unwrap()
    }

    #[test]
    fn a_raw_material_reaches_appkit_unchanged_and_is_read_back() {
        let mut harness = Harness::new();
        harness.apply(panel(VisualEffectMaterial::Raw(29)));
        assert_eq!(harness.effect().material().0, 29);
        harness.apply(panel(VisualEffectMaterial::Menu));
        assert_eq!(harness.effect().material(), NSVisualEffectMaterial::Menu);
        harness.apply(panel(VisualEffectMaterial::Raw(13)));
        assert_eq!(
            harness.effect().material(),
            NSVisualEffectMaterial::HUDWindow
        );
        assert_eq!(ns_material(VisualEffectMaterial::Raw(-4)).0, -4);
    }

    #[test]
    fn a_raw_material_appkit_does_not_keep_falls_back_to_the_hud_material() {
        assert_eq!(material_after_read_back(29, 29), 29);
        assert_eq!(material_after_read_back(7, 7), 7);
        assert_eq!(material_after_read_back(999, 0), 13);
        assert_eq!(material_after_read_back(999, 13), 13);
        assert_eq!(material_after_read_back(-1, 12), 13);
    }

    #[test]
    fn appearance_overrides_the_window_appearance_or_follows_it() {
        let mut harness = Harness::new();
        let name = |harness: &Harness| {
            harness
                .effect()
                .appearance()
                .map(|appearance| appearance.name().to_string())
        };
        let mut placement = panel(VisualEffectMaterial::Raw(29));
        assert_eq!(placement.appearance, BackdropAppearance::System);
        harness.apply(placement.clone());
        assert_eq!(name(&harness), None);
        placement.appearance = BackdropAppearance::Dark;
        harness.apply(placement.clone());
        assert_eq!(
            name(&harness),
            Some(unsafe { NSAppearanceNameDarkAqua }.to_string())
        );
        placement.appearance = BackdropAppearance::Light;
        harness.apply(placement.clone());
        assert_eq!(
            name(&harness),
            Some(unsafe { NSAppearanceNameAqua }.to_string())
        );
        placement.appearance = BackdropAppearance::System;
        harness.apply(placement);
        assert_eq!(name(&harness), None);
    }

    #[test]
    fn a_rounded_material_curves_its_corners_like_the_hole_gpui_cuts_for_it() {
        let mut harness = Harness::new();
        let mut placement = panel(VisualEffectMaterial::Raw(29));
        placement.mask = EffectMask::Rounded {
            radius: 10.,
            corners: 15,
            continuous: false,
        };
        harness.apply(placement);
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![&*harness.view.view, layer] };
        let layer = layer.expect("a layer-backed view");
        let curve: Retained<NSString> = unsafe { msg_send![&*layer, cornerCurve] };
        let radius: f64 = unsafe { msg_send![&*layer, cornerRadius] };
        assert_eq!(radius, 10.);
        assert_eq!(
            curve.to_string(),
            "circular",
            "GPUI's rounded rects and the cutout above the material are circular arcs; a continuous \
             curve leaves slivers at each corner where the window's grey shows"
        );
    }

    #[test]
    fn a_continuous_material_keeps_its_curve_whole_and_while_it_slides_past_the_edge() {
        let curve_of = |layer: &AnyObject| -> (String, f64) {
            let curve: Retained<NSString> = unsafe { msg_send![layer, cornerCurve] };
            (curve.to_string(), unsafe { msg_send![layer, cornerRadius] })
        };
        let mut whole = region(0., [20.; 4]);
        whole.continuous = true;
        let mut harness = Harness::new();
        harness.apply(EffectPlacement::new(&whole, 2., [0., 0., 400., 300.]).unwrap());
        let layer: Retained<AnyObject> = unsafe { msg_send![&*harness.view.view, layer] };
        assert_eq!(curve_of(&layer), ("continuous".to_string(), 10.));

        let mut sliding = region(60., [20.; 4]);
        sliding.continuous = true;
        sliding.content_mask = Bounds {
            origin: point(ScaledPixels(80.), ScaledPixels(0.)),
            size: size(ScaledPixels(800.), ScaledPixels(600.)),
        };
        harness.apply(EffectPlacement::new(&sliding, 2., [0., 0., 400., 300.]).unwrap());
        let layer: Retained<AnyObject> = unsafe { msg_send![&*harness.view.view, layer] };
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("a clipped mask");
        let shapes: Retained<NSArray<AnyObject>> = unsafe { msg_send![&*mask, sublayers] };
        assert_eq!(
            curve_of(&shapes.objectAtIndex(0)),
            ("continuous".to_string(), 10.)
        );
    }

    fn sublayers(layer: &AnyObject) -> Vec<*const AnyObject> {
        let sublayers: Option<Retained<NSArray<AnyObject>>> =
            unsafe { msg_send![layer, sublayers] };
        sublayers
            .iter()
            .flat_map(|sublayers| sublayers.iter())
            .map(|layer| Retained::as_ptr(&layer))
            .collect()
    }

    fn color_of(layer: &AnyObject) -> *const CGColor {
        unsafe { msg_send![layer, backgroundColor] }
    }

    #[test]
    fn layers_stack_tint_then_gradient_group_then_grain_inside_the_effect_view() {
        let mut harness = Harness::new();
        let mut placement = panel(VisualEffectMaterial::Raw(29));
        placement.layers = Some(Arc::new(panel_layers()));
        harness.apply(placement.clone());

        let stack = harness.view.layers.borrow();
        let stack = stack.as_ref().expect("a layer stack");
        let subviews = harness.view.view.subviews();
        assert_eq!(subviews.len(), 1);
        assert_eq!(
            Retained::as_ptr(&subviews.objectAtIndex(0)),
            Retained::as_ptr(&stack.view)
        );
        unsafe {
            let stack_layer: Retained<AnyObject> = msg_send![&*stack.view, layer];
            assert_eq!(
                sublayers(&stack_layer),
                [
                    Retained::as_ptr(&stack.backing),
                    Retained::as_ptr(&stack.content),
                ]
            );
            assert_eq!(
                sublayers(&stack.content),
                [
                    Retained::as_ptr(&stack.base),
                    Retained::as_ptr(&stack.gradient_group),
                    Retained::as_ptr(&stack.grain),
                ]
            );
            assert_eq!(
                sublayers(&stack.gradient_group),
                [
                    Retained::as_ptr(&stack.gradient),
                    Retained::as_ptr(&stack.overlay_gradient),
                ]
            );
            let group_opacity: f32 = msg_send![&*stack.gradient_group, opacity];
            assert_eq!(group_opacity, 0.6);
            let grain_opacity: f32 = msg_send![&*stack.grain, opacity];
            assert_eq!(grain_opacity, 0.3);
            assert!(!color_of(&stack.base).is_null());
            let frame: NSRect = msg_send![&*stack.grain, frame];
            assert_eq!(frame.size, NSSize::new(50., 30.));
        }
    }

    #[test]
    fn a_dark_material_that_looks_inactive_sits_on_an_opaque_backing() {
        let mut harness = Harness::new();
        let backing_shown = |harness: &Harness| {
            let stack = harness.view.layers.borrow();
            let stack = stack.as_ref().expect("a layer stack");
            let hidden: Bool = unsafe { msg_send![&*stack.backing, isHidden] };
            !hidden.as_bool()
        };
        let mut placement = panel(VisualEffectMaterial::Raw(29));
        placement.layers = Some(Arc::new(panel_layers()));
        placement.appearance = BackdropAppearance::Dark;
        placement.state = VisualEffectState::FollowsWindowActiveState;
        harness.apply(placement.clone());
        assert!(
            backing_shown(&harness),
            "a windowless view never looks key, so it shows its inactive look"
        );
        if let Some(stack) = harness.view.layers.borrow().as_ref() {
            let color = color_of(&stack.backing);
            assert!(!color.is_null());
            assert_eq!(unsafe { CGColor::alpha(Some(&*color)) }, 1.);
            stack.sync_backing(harness.effect(), true);
        }
        assert!(!backing_shown(&harness), "a key window keeps its live blur");

        let active = EffectPlacement {
            state: VisualEffectState::Active,
            ..placement.clone()
        };
        harness.apply(active);
        assert!(
            !backing_shown(&harness),
            "an always-active material keeps its blur"
        );

        let inactive = EffectPlacement {
            state: VisualEffectState::Inactive,
            ..placement.clone()
        };
        harness.apply(inactive);
        assert!(backing_shown(&harness));

        let light = EffectPlacement {
            appearance: BackdropAppearance::Light,
            ..placement
        };
        harness.apply(light.clone());
        assert!(
            !backing_shown(&harness),
            "the light material is opaque while inactive"
        );

        let system = EffectPlacement {
            appearance: BackdropAppearance::System,
            ..light
        };
        harness
            .host
            .setAppearance(appearance(Some(BackdropAppearance::Dark)).as_deref());
        harness.apply(system);
        assert!(
            backing_shown(&harness),
            "a system region in a dark window draws the dark material"
        );
        harness
            .host
            .setAppearance(appearance(Some(BackdropAppearance::Light)).as_deref());
        if let Some(stack) = harness.view.layers.borrow().as_ref() {
            stack.sync_backing(harness.effect(), false);
        }
        assert!(
            !backing_shown(&harness),
            "the same region follows its window to the light material"
        );
    }

    fn gradient_space(harness: &Harness) -> String {
        let stack = harness.view.layers.borrow();
        let stack = stack.as_ref().expect("a layer stack");
        let colors: Option<Retained<NSArray<AnyObject>>> =
            unsafe { msg_send![&*stack.gradient, colors] };
        let first = colors
            .and_then(|colors| colors.firstObject())
            .expect("the base gradient has colours");
        let color: *const CGColor = Retained::as_ptr(&first).cast();
        let space = CGColor::color_space(unsafe { color.as_ref() }).expect("a colour space");
        objc2_core_graphics::CGColorSpace::name(Some(&space))
            .expect("a named colour space")
            .to_string()
    }

    #[test]
    fn effect_layers_paint_their_gradients_in_the_colour_space_they_were_given() {
        for (display_p3, space) in [
            (false, "kCGColorSpaceExtendedSRGB"),
            (true, "kCGColorSpaceExtendedDisplayP3"),
        ] {
            let mut harness = Harness::new();
            let mut placement = panel(VisualEffectMaterial::Raw(29));
            placement.layers = Some(Arc::new(VisualEffectLayers {
                display_p3,
                ..panel_layers()
            }));
            harness.apply(placement);
            assert_eq!(
                gradient_space(&harness),
                space,
                "a custom theme's sRGB colours stay sRGB in the hover sidebar"
            );
        }
    }

    #[test]
    fn a_frame_change_resizes_the_layers_without_rebuilding_their_contents() {
        let mut harness = Harness::new();
        let mut placement = panel(VisualEffectMaterial::Raw(29));
        placement.layers = Some(Arc::new(panel_layers()));
        harness.apply(placement.clone());
        let grain = {
            let stack = harness.view.layers.borrow();
            let stack = stack.as_ref().unwrap();
            (Retained::as_ptr(&stack.view), color_of(&stack.grain))
        };

        placement.frame = [10., 20., 90., 70.];
        placement.mask = EffectMask::new([90., 70.], None, [0.; 4], false, None);
        harness.apply(placement.clone());
        {
            let stack = harness.view.layers.borrow();
            let stack = stack.as_ref().unwrap();
            assert_eq!(Retained::as_ptr(&stack.view), grain.0);
            assert_eq!(color_of(&stack.grain), grain.1);
            let frame: NSRect = unsafe { msg_send![&*stack.gradient, frame] };
            assert_eq!(frame.size, NSSize::new(90., 70.));
            assert_eq!(stack.view.frame().size, NSSize::new(90., 70.));
        }

        let mut retinted = panel_layers();
        retinted.tint = Some(rgba(0xff000080));
        placement.layers = Some(Arc::new(retinted));
        harness.apply(placement.clone());
        {
            let stack = harness.view.layers.borrow();
            assert_eq!(color_of(&stack.as_ref().unwrap().grain), grain.1);
        }

        placement.layers = None;
        harness.apply(placement.clone());
        {
            let stack = harness.view.layers.borrow();
            let stack = stack
                .as_ref()
                .expect("the dark material keeps a stack for its backing");
            assert!(color_of(&stack.base).is_null(), "with no tint left");
            let grain_hidden: Bool = unsafe { msg_send![&*stack.grain, isHidden] };
            assert!(grain_hidden.as_bool());
        }

        placement.material = VisualEffectMaterial::Menu;
        harness.apply(placement);
        assert!(harness.view.layers.borrow().is_none());
        assert_eq!(harness.view.view.subviews().len(), 0);
    }

    #[test]
    fn a_bare_system_dark_material_still_gets_its_backing() {
        let mut harness = Harness::new();
        let backing_shown = |harness: &Harness| {
            let stack = harness.view.layers.borrow();
            let stack = stack.as_ref().expect("a stack for the backing");
            let hidden: Bool = unsafe { msg_send![&*stack.backing, isHidden] };
            !hidden.as_bool()
        };
        let mut placement = panel(VisualEffectMaterial::Raw(29));
        placement.layers = None;
        placement.appearance = BackdropAppearance::System;
        placement.state = VisualEffectState::FollowsWindowActiveState;
        harness
            .host
            .setAppearance(appearance(Some(BackdropAppearance::Light)).as_deref());
        harness.apply(placement);
        assert!(
            !backing_shown(&harness),
            "the light material is already opaque"
        );
        let resync = |harness: &Harness| {
            if let Some(stack) = harness.view.layers.borrow().as_ref() {
                stack.sync_backing(harness.effect(), false);
            }
        };
        harness
            .host
            .setAppearance(appearance(Some(BackdropAppearance::Dark)).as_deref());
        resync(&harness);
        assert!(
            backing_shown(&harness),
            "turning dark while unfocused brings the backing without a redraw"
        );
        harness
            .host
            .setAppearance(appearance(Some(BackdropAppearance::Light)).as_deref());
        resync(&harness);
        assert!(!backing_shown(&harness));
    }

    #[test]
    fn a_backing_sync_waits_for_a_checked_out_pool() {
        let mut stale = false;
        let effects = EffectHost::default();
        EffectHost::flush_deferred_backings(Some(&effects), &mut stale, false, false);
        assert!(!stale);
        EffectHost::sync_or_defer_backings(None, &mut stale, false, true);
        assert!(stale, "a sync while the pool is out is kept for later");
        EffectHost::flush_deferred_backings(None, &mut stale, false, true);
        assert!(stale, "it waits until the pool is back");
        EffectHost::flush_deferred_backings(Some(&effects), &mut stale, true, true);
        assert!(!stale, "restoring the pool runs it");
        EffectHost::sync_or_defer_backings(Some(&effects), &mut stale, false, false);
        assert!(!stale);
    }

    fn backing_rgba(stack: &LayerStack) -> Option<Vec<u8>> {
        unsafe {
            let hidden: Bool = msg_send![&*stack.backing, isHidden];
            let color = color_of(&stack.backing);
            (!hidden.as_bool() && !color.is_null()).then(|| {
                let count = CGColor::number_of_components(Some(&*color));
                let components = CGColor::components(Some(&*color));
                std::slice::from_raw_parts(components, count)
                    .iter()
                    .map(|channel| (channel * 255.).round() as u8)
                    .collect()
            })
        }
    }

    fn rgba_bytes(color: gpui::Rgba) -> Vec<u8> {
        [color.r, color.g, color.b, color.a]
            .into_iter()
            .map(|channel| (f64::from(channel) * 255.).round() as u8)
            .collect()
    }

    #[test]
    fn behind_window_effect_keeps_opaque_backing_in_fullscreen() {
        for (appearance_side, material) in [
            (BackdropAppearance::Dark, VisualEffectMaterial::Raw(29)),
            (BackdropAppearance::Light, VisualEffectMaterial::Raw(13)),
        ] {
            let mut harness = Harness::new();
            harness.fullscreen = true;
            let mut placement = panel(material);
            placement.blending = VisualEffectBlending::BehindWindow;
            placement.state = VisualEffectState::FollowsWindowActiveState;
            placement.appearance = appearance_side;
            placement.layers = Some(Arc::new(panel_layers()));
            harness.apply(placement);

            let expected = Some(rgba_bytes(appearance_side.opaque_material()));
            let read_backing =
                |harness: &Harness| harness.view.layers.borrow().as_ref().and_then(backing_rgba);
            assert_eq!(read_backing(&harness), expected);

            for looks_key in [true, false, true] {
                if let Some(stack) = harness.view.layers.borrow().as_ref() {
                    stack.sync_effect_backing(harness.effect(), looks_key, true);
                }
                assert_eq!(read_backing(&harness), expected);
            }

            if let Some(stack) = harness.view.layers.borrow().as_ref() {
                stack.sync_effect_backing(harness.effect(), true, false);
            }
            assert_eq!(read_backing(&harness), None);
        }
    }

    #[test]
    fn within_window_effect_keeps_vibrancy_in_fullscreen() {
        let mut harness = Harness::new();
        harness.fullscreen = true;
        let mut placement = panel(VisualEffectMaterial::Raw(29));
        placement.blending = VisualEffectBlending::WithinWindow;
        placement.state = VisualEffectState::FollowsWindowActiveState;
        placement.appearance = BackdropAppearance::Dark;
        placement.layers = Some(Arc::new(panel_layers()));
        harness.apply(placement);

        if let Some(stack) = harness.view.layers.borrow().as_ref() {
            stack.sync_effect_backing(harness.effect(), true, true);
            assert_eq!(backing_rgba(stack), None);
            stack.sync_effect_backing(harness.effect(), false, true);
            assert_eq!(backing_rgba(stack), Some(vec![30, 30, 30, 255]));
            stack.sync_effect_backing(harness.effect(), true, true);
            assert_eq!(backing_rgba(stack), None);
        }
    }

    #[test]
    fn effect_host_sync_applies_fullscreen_backing_on_first_frame_and_reuse() {
        let host = new_view([0., 0., 800., 600.]);
        let gpui_view = new_view([0., 0., 800., 600.]);
        host.addSubview(&gpui_view);
        let mut effects = EffectHost::default();
        let mut item = region(0., [0.; 4]);
        item.material = VisualEffectMaterial::Raw(13);
        item.blending = VisualEffectBlending::BehindWindow;
        item.state = VisualEffectState::Active;
        item.appearance = BackdropAppearance::Light;
        item.layers = Some(Arc::new(panel_layers()));
        let layout = EffectLayout::new(&[item], 2., [0., 0., 800., 600.]);
        let empty = EffectLayout::default();

        effects.sync(&layout, &host, &gpui_view, &[], false);
        let current_backing = |effects: &EffectHost| {
            effects
                .views
                .views()
                .next()
                .and_then(|view| view.layers.borrow().as_ref().and_then(backing_rgba))
        };
        assert_eq!(current_backing(&effects), None);

        effects.sync(&empty, &host, &gpui_view, &[], false);
        effects.sync(&layout, &host, &gpui_view, &[], true);
        assert_eq!(
            current_backing(&effects),
            Some(rgba_bytes(BackdropAppearance::Light.opaque_material())),
        );

        effects.sync_backings(true, false);
        assert_eq!(current_backing(&effects), None);
    }

    fn path_shows(layer: &AnyObject) -> impl Fn(f64, f64) -> bool {
        let path: *const objc2_core_graphics::CGPath = unsafe { msg_send![layer, path] };
        move |x, y| unsafe {
            objc2_core_graphics::CGPath::contains_point(
                path.as_ref(),
                std::ptr::null(),
                objc2_core_foundation::CGPoint::new(x, y),
                false,
            )
        }
    }

    fn left_strip() -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(40.)),
            size: size(ScaledPixels(40.), ScaledPixels(60.)),
        }
    }

    #[test]
    fn a_lifted_effect_view_keeps_its_rounded_corners_and_cuts_the_opaque_holes_above_it() {
        let frame = [0., 0., 400., 300.];
        let layout = EffectLayout::new(&[region(0., [20.; 4])], 2., frame).with_holes(
            &[(1, left_strip()), (9, left_strip())],
            2.,
            frame,
        );
        let placement = layout.regions[0].2.clone();
        assert_eq!(
            placement.mask,
            EffectMask::Rounded {
                radius: 10.,
                corners: 15,
                continuous: false,
            }
        );
        assert_eq!(placement.holes, vec![[0., 0., 20., 30.]]);

        let mut harness = Harness::new();
        harness.apply(placement);
        let layer: Retained<AnyObject> = unsafe { msg_send![&*harness.view.view, layer] };
        let radius: f64 = unsafe { msg_send![&*layer, cornerRadius] };
        let clips: Bool = unsafe { msg_send![&*layer, masksToBounds] };
        assert_eq!(radius, 10., "the corners stay round under the cut");
        assert!(clips.as_bool());
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("the holes cut a mask");
        let shows = path_shows(&mask);
        assert!(!shows(10., 15.), "no material under the opaque strip");
        assert!(shows(35., 15.), "material where nothing opaque covers it");

        harness.apply(
            EffectLayout::new(&[region(0., [20.; 4])], 2., frame).regions[0]
                .2
                .clone(),
        );
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        assert!(mask.is_none(), "no holes, no mask");
    }

    #[test]
    fn an_effect_view_under_many_holes_cuts_every_one() {
        let frame = [0., 0., 400., 300.];
        let strips = (0..10)
            .map(|index| {
                (
                    1,
                    Bounds {
                        origin: point(ScaledPixels(18. * index as f32), ScaledPixels(40.)),
                        size: size(ScaledPixels(6.), ScaledPixels(60.)),
                    },
                )
            })
            .collect::<Vec<_>>();
        let mut wide = region(0., [0.; 4]);
        wide.bounds.size.width = ScaledPixels(400.);
        let layout = EffectLayout::new(&[wide], 2., frame).with_holes(&strips, 2., frame);
        let placement = layout.regions[0].2.clone();
        assert_eq!(placement.holes.len(), 10);
        let mut harness = Harness::new();
        harness.apply(placement);
        let layer: Retained<AnyObject> = unsafe { msg_send![&*harness.view.view, layer] };
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("the holes cut a mask");
        let shows = path_shows(&mask);
        for index in 0..10 {
            let x = 9. * index as f64;
            assert!(!shows(x + 1.5, 15.), "strip {index} is cut");
            assert!(
                shows(x + 6., 15.),
                "the gap after strip {index} keeps its material"
            );
        }
    }

    #[test]
    fn a_clipped_uneven_effect_view_cuts_its_holes_inside_its_rounded_shape() {
        let frame = [0., 0., 400., 300.];
        let mut clipped = region(0., [20., 8., 20., 0.]);
        clipped.content_mask = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(50.)),
            size: size(ScaledPixels(800.), ScaledPixels(600.)),
        };
        let layout =
            EffectLayout::new(&[clipped], 2., frame).with_holes(&[(1, left_strip())], 2., frame);
        let placement = layout.regions[0].2.clone();
        let EffectMask::Shaped { clip, .. } = placement.mask else {
            panic!("a clipped view is shaped: {:?}", placement.mask);
        };
        assert_eq!(clip, [0., 0., 50., 25.]);
        assert_eq!(placement.holes, vec![[0., 0., 20., 25.]]);

        let mut harness = Harness::new();
        harness.apply(placement);
        let layer: Retained<AnyObject> = unsafe { msg_send![&*harness.view.view, layer] };
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("a shaped mask");
        let sublayers: Retained<objc2_foundation::NSArray<AnyObject>> =
            unsafe { msg_send![&*mask, sublayers] };
        let shape = sublayers.firstObject().expect("the rounded shape");
        assert!(!path_shows(&shape)(1., 29.), "the rounded corner stays cut");
        let cut: Option<Retained<AnyObject>> = unsafe { msg_send![&*shape, mask] };
        let cut = cut.expect("the holes cut the rounded shape");
        let shows = path_shows(&cut);
        assert!(!shows(10., 10.), "no material under the opaque strip");
        assert!(shows(35., 10.), "material beside it");
    }

    #[test]
    fn a_triangular_effect_view_shows_its_material_only_inside_the_triangle() {
        let mut caret = region(0., [20.; 4]);
        caret.triangle = Some([[0., 0.], [0.5, 1.], [1., 0.]]);
        let placement = EffectPlacement::new(&caret, 2., [0.; 4]).unwrap();
        assert_eq!(
            placement.mask,
            EffectMask::Shaped {
                clip: [0., 0., 50., 30.],
                size: [50., 30.],
                radii: [0.; 4],
                continuous: false,
                triangle: Some([[0., 30.], [25., 0.], [50., 30.]]),
            }
        );

        let mut harness = Harness::new();
        harness.apply(placement);
        let layer: Retained<AnyObject> = unsafe { msg_send![&*harness.view.view, layer] };
        let radius: f64 = unsafe { msg_send![&*layer, cornerRadius] };
        assert_eq!(radius, 0., "the corner radii give way to the triangle");
        let mask: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, mask] };
        let mask = mask.expect("a triangular mask");
        let sublayers: Retained<objc2_foundation::NSArray<AnyObject>> =
            unsafe { msg_send![&*mask, sublayers] };
        let shape = sublayers.firstObject().expect("the triangle");
        let shows = path_shows(&shape);
        assert!(shows(25., 25.), "material near the wide edge");
        assert!(shows(25., 2.), "material near the tip");
        assert!(!shows(3., 2.), "no material beside the tip on the left");
        assert!(!shows(47., 2.), "no material beside the tip on the right");
    }

    #[test]
    fn fading_sets_the_effect_view_alpha_and_opaque_resets_it() {
        let mut harness = Harness::new();
        let mut faded = region(0., [0.; 4]);
        faded.alpha = 0.35;
        let placement = EffectPlacement::new(&faded, 2., [0.; 4]).unwrap();
        harness.apply(placement);
        assert_eq!(harness.view.view.alphaValue(), f64::from(0.35f32));
        faded.alpha = 1.;
        harness.apply(EffectPlacement::new(&faded, 2., [0.; 4]).unwrap());
        assert_eq!(harness.view.view.alphaValue(), 1.);
        faded.alpha = f32::NAN;
        assert_eq!(EffectPlacement::new(&faded, 2., [0.; 4]).unwrap().alpha, 1.);
    }
}
