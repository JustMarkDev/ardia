use super::{
    drawable_budget::{FRAME_DRAWABLE_WAIT, quantize_drawable_size},
    frame_drawable::{Acquisition, FrameRequest},
    layout_writes::{self, Writer},
    liquid_glass::{configure_glass, glass_class, new_glass_view, ns_color, transparent_class},
};
use gpui::{
    Bounds, CompositedGroup, DevicePixels, LiquidGlassRegion, LiquidGlassStyle, Rgba, ScaledPixels,
    Size,
};
use gpui_apple::metal_renderer::DrawablesInUse;
use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyClass, Bool, ProtocolObject},
};
use objc2_app_kit::{NSView, NSWindowOrderingMode};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_metal::{MTLPixelFormat, MTLTexture};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use std::{cell::Cell, sync::OnceLock, time::Instant};

const COMPOSITED_DRAWABLES: usize = 3;

fn container_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUICompositedGroupView", class!(NSView)))
}

fn content_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUICompositedContentView", class!(NSView)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PixelRect {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl PixelRect {
    pub(super) fn covering(
        bounds: Bounds<ScaledPixels>,
        window: Size<DevicePixels>,
    ) -> Option<Self> {
        let left = bounds.left().0.floor().max(0.);
        let top = bounds.top().0.floor().max(0.);
        let right = bounds.right().0.ceil().min(window.width.0 as f32);
        let bottom = bounds.bottom().0.ceil().min(window.height.0 as f32);
        (right.is_finite() && bottom.is_finite() && right > left && bottom > top).then_some(Self {
            x: left as u32,
            y: top as u32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        })
    }

    fn backing(self) -> (u32, u32) {
        quantize_drawable_size(self.width, self.height)
    }

    fn backing_size(self) -> NSSize {
        let (width, height) = self.backing();
        NSSize::new(f64::from(width), f64::from(height))
    }

    fn viewport(self) -> NSRect {
        let (width, height) = self.backing();
        NSRect::new(
            NSPoint::new(0., f64::from(height - self.height) / f64::from(height)),
            NSSize::new(
                f64::from(self.width) / f64::from(width),
                f64::from(self.height) / f64::from(height),
            ),
        )
    }

    pub(super) fn frame_in_host(self, scale_factor: f64, gpui_frame: [f64; 4]) -> [f64; 4] {
        let [gpui_x, gpui_y, _, _] = gpui_frame;
        let [x, y, width, height] = self.frame_in_gpui_view(scale_factor, gpui_frame[3]);
        [gpui_x + x, gpui_y + y, width, height]
    }

    pub(super) fn frame_in_gpui_view(self, scale_factor: f64, gpui_height: f64) -> [f64; 4] {
        let points = |pixels: u32| f64::from(pixels) / scale_factor;
        [
            points(self.x),
            gpui_height - points(self.y) - points(self.height),
            points(self.width),
            points(self.height),
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PreparedGroup {
    pub(super) group: CompositedGroup,
    pub(super) pixels: PixelRect,
}

pub(super) struct Prepared {
    pub(super) groups: Vec<PreparedGroup>,
    pub(super) targets: Vec<gpui_apple::metal_renderer::CompositedTarget>,
}

impl Prepared {
    pub(super) fn missing_visible_glass(
        &self,
        groups: &[CompositedGroup],
        window: Size<DevicePixels>,
    ) -> bool {
        groups.iter().any(|group| {
            group.glass.is_some()
                && PixelRect::covering(group.bounds, window).is_some()
                && !self
                    .groups
                    .iter()
                    .any(|ready| ready.group.index == group.index)
        })
    }

    pub(super) fn none() -> Self {
        Self {
            groups: Vec::new(),
            targets: Vec::new(),
        }
    }
}

pub(super) struct GroupLayer {
    group: PreparedGroup,
    in_use: DrawablesInUse,
    format: MTLPixelFormat,
    request: FrameRequest,
    deadline: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SurfaceGlass {
    pub(super) corner_radius: f64,
    pub(super) tint: Option<Rgba>,
    pub(super) style: LiquidGlassStyle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ChildGlass {
    pub(super) id: u64,
    pub(super) frame: [f64; 4],
    pub(super) look: SurfaceGlass,
    pub(super) alpha: f64,
}

impl ChildGlass {
    fn on(
        region: &LiquidGlassRegion,
        pixels: PixelRect,
        stage_origin: [f64; 2],
        scale_factor: f64,
    ) -> Self {
        let points = |value: f32| f64::from(value) / scale_factor;
        let width = points(region.bounds.size.width.0);
        let height = points(region.bounds.size.height.0);
        let top = points(region.bounds.origin.y.0) - f64::from(pixels.y) / scale_factor;
        Self {
            id: region.id,
            frame: [
                points(region.bounds.origin.x.0)
                    - f64::from(pixels.x) / scale_factor
                    - stage_origin[0],
                f64::from(pixels.height) / scale_factor - top - height - stage_origin[1],
                width,
                height,
            ],
            look: SurfaceGlass {
                corner_radius: points(region.corner_radius.0),
                tint: region.tint,
                style: region.style,
            },
            alpha: f64::from(region.alpha).clamp(0., 1.),
        }
    }
}

fn surface_frame_in_container(
    surface: &gpui::NativeGlassSurface,
    pixels: PixelRect,
    scale_factor: f64,
) -> [f64; 4] {
    let points = |value: f32| f64::from(value) / scale_factor;
    let width = points(surface.bounds.size.width.0);
    let height = points(surface.bounds.size.height.0);
    let top = points(surface.bounds.origin.y.0) - f64::from(pixels.y) / scale_factor;
    [
        points(surface.bounds.origin.x.0) - f64::from(pixels.x) / scale_factor,
        f64::from(pixels.height) / scale_factor - top - height,
        width,
        height,
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ContainerPlacement {
    pub(super) key: u64,
    pub(super) frame: [f64; 4],
    viewport: NSRect,
    pub(super) effect_origin: [f64; 2],
    pub(super) alpha: f64,
    pub(super) glass: Option<SurfaceGlass>,
    pub(super) glass_frame: Option<[f64; 4]>,
    pub(super) clipped: bool,
    pub(super) children: Vec<ChildGlass>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CompositedLayout {
    pub(super) containers: Vec<ContainerPlacement>,
    pub(super) planned_after: u64,
}

impl CompositedLayout {
    pub(super) fn new(
        groups: &[PreparedGroup],
        scale_factor: f64,
        gpui_frame: [f64; 4],
        planned_after: u64,
        to_host: impl Fn([f64; 4]) -> [f64; 4],
    ) -> Self {
        Self {
            planned_after,
            containers: groups
                .iter()
                .map(|prepared| {
                    let [x, y, _, _] = prepared.pixels.frame_in_host(scale_factor, gpui_frame);
                    let frame = to_host(
                        prepared
                            .pixels
                            .frame_in_gpui_view(scale_factor, gpui_frame[3]),
                    );
                    let glass_frame = prepared.group.glass.as_ref().map(|surface| {
                        surface_frame_in_container(surface, prepared.pixels, scale_factor)
                    });
                    let clipped = glass_frame.is_some_and(|[gx, gy, gw, gh]| {
                        gx.abs() > 0.25
                            || gy.abs() > 0.25
                            || (gw - frame[2]).abs() > 0.25
                            || (gh - frame[3]).abs() > 0.25
                    });
                    let stage_origin = glass_frame.map_or([0., 0.], |[gx, gy, _, _]| [gx, gy]);
                    ContainerPlacement {
                        key: prepared.group.key,
                        viewport: prepared.pixels.viewport(),
                        frame,
                        effect_origin: [x, y],
                        alpha: f64::from(prepared.group.alpha).clamp(0., 1.),
                        glass: prepared.group.glass.map(|surface| SurfaceGlass {
                            corner_radius: f64::from(surface.corner_radius.0) / scale_factor,
                            tint: surface.tint,
                            style: surface.style,
                        }),
                        glass_frame,
                        clipped,
                        children: prepared
                            .group
                            .glass_children
                            .iter()
                            .map(|region| {
                                ChildGlass::on(region, prepared.pixels, stage_origin, scale_factor)
                            })
                            .collect(),
                    }
                })
                .collect(),
        }
    }

    pub(super) fn container(&self, key: u64) -> Option<&ContainerPlacement> {
        self.containers
            .iter()
            .find(|container| container.key == key)
    }
}

struct CompositedLayer {
    key: u64,
    container: Retained<NSView>,
    glass: Option<Retained<NSView>>,
    stage: Option<Retained<NSView>>,
    stage_hosted: bool,
    children: Vec<(u64, Retained<NSView>)>,
    content: Retained<NSView>,
    layer: Retained<CAMetalLayer>,
    in_use: DrawablesInUse,
    acquisition: Acquisition,
    applied: Option<ContainerPlacement>,
    below: Option<u64>,
    prepared: u64,
}

impl CompositedLayer {
    fn new(key: u64, like: &CAMetalLayer, glass: bool) -> Self {
        let zero = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        let layer = CAMetalLayer::new();
        layer.setDevice(like.device().as_deref());
        layer.setPixelFormat(like.pixelFormat());
        layer.setColorspace(like.colorspace().as_deref());
        layer.setWantsExtendedDynamicRangeContent(like.wantsExtendedDynamicRangeContent());
        layer.setFramebufferOnly(like.framebufferOnly());
        layer.setOpaque(false);
        layer.setMaximumDrawableCount(COMPOSITED_DRAWABLES);
        layer.setAllowsNextDrawableTimeout(true);

        let content: Retained<NSView> =
            unsafe { msg_send![msg_send![content_class(), alloc], initWithFrame: zero] };
        unsafe {
            let _: () = msg_send![&*content, setLayer: &*layer];
        }
        content.setWantsLayer(true);
        let container: Retained<NSView> =
            unsafe { msg_send![msg_send![container_class(), alloc], initWithFrame: zero] };
        container.setWantsLayer(true);
        let glass = glass.then(|| {
            let view = new_glass_view(glass_class(), zero);
            view.setWantsLayer(true);
            container.addSubview(&view);
            let stage: Retained<NSView> =
                unsafe { msg_send![msg_send![content_class(), alloc], initWithFrame: zero] };
            stage.setWantsLayer(true);
            stage.addSubview(&content);
            let hosts_content: bool =
                unsafe { msg_send![&*view, respondsToSelector: objc2::sel!(setContentView:)] };
            if hosts_content {
                unsafe {
                    let _: () = msg_send![&*view, setContentView: &*stage];
                }
            } else {
                container.addSubview(&stage);
            }
            (view, stage, hosts_content)
        });
        let (glass, stage, stage_hosted) = match glass {
            Some((view, stage, hosted)) => (Some(view), Some(stage), hosted),
            None => (None, None, false),
        };
        if glass.is_none() {
            unsafe {
                let backing: Option<Retained<objc2::runtime::AnyObject>> =
                    msg_send![&*container, layer];
                if let Some(backing) = backing {
                    let _: () = msg_send![&*backing, setAllowsGroupOpacity: Bool::YES];
                }
            }
            container.addSubview(&content);
        }
        Self {
            key,
            container,
            glass,
            stage,
            stage_hosted,
            children: Vec::new(),
            content,
            layer,
            in_use: DrawablesInUse::default(),
            acquisition: Acquisition::default(),
            applied: None,
            below: None,
            prepared: 0,
        }
    }

    fn place(
        &mut self,
        placement: ContainerPlacement,
        host: &NSView,
        below: &NSView,
        reorder: bool,
    ) {
        if reorder
            || unsafe { self.container.superview() }
                .is_none_or(|superview| !std::ptr::eq(&*superview, host))
        {
            super::native_views::anchor_to_metal(&self.container, true);
            host.addSubview_positioned_relativeTo(
                &self.container,
                NSWindowOrderingMode::Above,
                Some(below),
            );
        }
        let [x, y, width, height] = placement.frame;
        let container_frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
        if self.applied.as_ref() == Some(&placement) && self.container.frame() == container_frame {
            return;
        }
        if self.container.frame() != container_frame {
            layout_writes::record_in_view(Writer::VisualEffect, &self.container);
            self.container.setFrame(container_frame);
        }
        let [gx, gy, gw, gh] = placement.glass_frame.unwrap_or([0., 0., width, height]);
        let glass_rect = NSRect::new(NSPoint::new(gx, gy), NSSize::new(gw, gh));
        let stage_origin = if self.stage_hosted {
            NSPoint::new(0., 0.)
        } else {
            NSPoint::new(gx, gy)
        };
        let stage_rect = NSRect::new(stage_origin, NSSize::new(gw, gh));
        let content_frame = if self.stage.is_some() {
            NSRect::new(NSPoint::new(-gx, -gy), NSSize::new(width, height))
        } else {
            NSRect::new(NSPoint::new(0., 0.), NSSize::new(width, height))
        };
        if self.applied.as_ref().map(|applied| applied.clipped) != Some(placement.clipped) {
            unsafe {
                let backing: Option<Retained<objc2::runtime::AnyObject>> =
                    msg_send![&*self.container, layer];
                if let Some(backing) = backing {
                    let _: () =
                        msg_send![&*backing, setMasksToBounds: Bool::new(placement.clipped)];
                }
            }
        }
        if let Some(glass) = &self.glass {
            if glass.frame() != glass_rect {
                layout_writes::record_in_view(Writer::VisualEffect, &self.container);
                glass.setFrame(glass_rect);
            }
            if let Some(look) = placement.glass
                && self.applied.as_ref().and_then(|applied| applied.glass) != Some(look)
            {
                look.apply(glass);
            }
        }
        if let Some(stage) = &self.stage {
            if stage.frame() != stage_rect {
                stage.setFrame(stage_rect);
            }
            place_children(
                &mut self.children,
                &placement.children,
                self.applied
                    .as_ref()
                    .map(|applied| applied.children.as_slice()),
                stage,
                &self.content,
            );
        }
        if self.content.frame() != content_frame {
            layout_writes::record_in_view(Writer::VisualEffect, &self.container);
            self.content.setFrame(content_frame);
        }
        if self.layer.contentsRect() != placement.viewport {
            self.layer.setContentsRect(placement.viewport);
        }
        if self.container.alphaValue() != placement.alpha {
            self.container.setAlphaValue(placement.alpha);
        }
        if self
            .applied
            .as_ref()
            .is_some_and(|old| old.frame != placement.frame)
            && self.in_use.has_free_drawable(COMPOSITED_DRAWABLES)
        {
            self.acquisition.prefetch(&self.layer);
        }
        self.applied = Some(placement);
    }

    fn remove(self) {
        self.container.removeFromSuperview();
    }
}

#[cfg(test)]
thread_local! {
    static GLASS_STYLE_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl SurfaceGlass {
    fn apply(&self, view: &NSView) {
        #[cfg(test)]
        GLASS_STYLE_WRITES.set(GLASS_STYLE_WRITES.get() + 1);
        let tint = self.tint.map(|tint| ns_color(tint, false));
        configure_glass(view, self.corner_radius, tint.as_deref(), self.style);
    }
}

fn place_children(
    shown: &mut Vec<(u64, Retained<NSView>)>,
    wanted: &[ChildGlass],
    previous: Option<&[ChildGlass]>,
    stage: &NSView,
    content: &NSView,
) {
    if previous == Some(wanted) {
        return;
    }
    shown.retain(|(id, view)| {
        let kept = wanted.iter().any(|child| child.id == *id);
        if !kept {
            view.removeFromSuperview();
        }
        kept
    });
    for (index, child) in wanted.iter().enumerate() {
        let applied = previous
            .and_then(|children| children.get(index))
            .filter(|previous| previous.id == child.id);
        if applied == Some(child) {
            continue;
        }
        let view = match shown.iter().find(|(id, _)| *id == child.id) {
            Some((_, view)) => view.clone(),
            None => {
                let zero = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
                let view = new_glass_view(glass_class(), zero);
                view.setWantsLayer(true);
                stage.addSubview_positioned_relativeTo(
                    &view,
                    NSWindowOrderingMode::Below,
                    Some(content),
                );
                shown.push((child.id, view.clone()));
                view
            }
        };
        let [x, y, width, height] = child.frame;
        let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
        if view.frame() != frame {
            view.setFrame(frame);
        }
        if applied.is_none_or(|previous| previous.look != child.look) {
            child.look.apply(&view);
        }
        if view.alphaValue() != child.alpha {
            view.setAlphaValue(child.alpha);
        }
    }
}

impl CompositedLayer {
    fn withdraw(&mut self) {
        if unsafe { self.container.superview() }.is_some() {
            self.container.removeFromSuperview();
        }
        self.below = None;
        self.applied = None;
    }
}

pub(super) struct Container<'a> {
    pub(super) key: u64,
    pub(super) view: &'a NSView,
    pub(super) content: &'a NSView,
}

#[derive(Default)]
pub(super) struct ShownSurfaces {
    pub(super) groups: Vec<PreparedGroup>,
    pub(super) scale: f64,
    pub(super) frame: [f64; 4],
}

impl ShownSurfaces {
    pub(super) fn changes(&self, groups: &[CompositedGroup], scale: f64, frame: [f64; 4]) -> bool {
        self.groups.len() != groups.len()
            || (!groups.is_empty() && (self.scale != scale || self.frame != frame))
            || self.groups.iter().zip(groups).any(|(shown, next)| {
                let old = &shown.group;
                !next.effects.is_empty()
                    || !old.effects.is_empty()
                    || old.key != next.key
                    || old.bounds != next.bounds
                    || old.alpha != next.alpha
                    || old.glass != next.glass
                    || old.glass_children.len() != next.glass_children.len()
                    || old
                        .glass_children
                        .iter()
                        .zip(&next.glass_children)
                        .any(|(old, next)| {
                            LiquidGlassRegion {
                                order: next.order,
                                ..*old
                            } != *next
                        })
            })
    }
}

#[derive(Default)]
pub(super) struct CompositedHost {
    pub(super) surfaces: ShownSurfaces,
    deadline: Cell<Option<Instant>>,
    incoming: Cell<Vec<CompositedLayer>>,
    layers: Vec<CompositedLayer>,
    preparations: u64,
    shown: u64,
    torn_down: u64,
}

impl CompositedHost {
    pub(super) fn set_deadline(&self, deadline: Instant, continuing_gesture: bool) {
        let previous = self.deadline.get().filter(|_| continuing_gesture);
        self.deadline
            .set(Some(previous.map_or(deadline, |first| first.min(deadline))));
    }

    pub(super) fn is_idle(&self) -> bool {
        self.layers.is_empty()
    }

    pub(super) fn keys(&self) -> Vec<u64> {
        self.layers.iter().map(|layer| layer.key).collect()
    }

    pub(super) fn placed_keys(&self) -> Vec<u64> {
        self.layers
            .iter()
            .filter(|layer| layer.applied.is_some())
            .map(|layer| layer.key)
            .collect()
    }

    pub(super) fn preparations(&self) -> u64 {
        self.preparations
    }

    pub(super) fn shown(&self) -> u64 {
        self.shown
    }

    pub(super) fn torn_down(&self) -> u64 {
        self.torn_down
    }

    pub(super) fn prefetch(&self, groups: &[CompositedGroup], main: &CAMetalLayer) {
        let size = main.drawableSize();
        let window = gpui::size(
            DevicePixels(size.width as i32),
            DevicePixels(size.height as i32),
        );
        let mut incoming = self.incoming.take();
        incoming.retain(|surface| {
            groups.iter().any(|group| {
                group.key == surface.key && group.glass.is_some() == surface.glass.is_some()
            })
        });
        for group in groups {
            if self.layers.iter().any(|surface| surface.key == group.key) {
                continue;
            }
            let Some(pixels) = PixelRect::covering(group.bounds, window) else {
                continue;
            };
            let surface = match incoming.iter().position(|layer| layer.key == group.key) {
                Some(index) => &incoming[index],
                None => {
                    incoming.push(CompositedLayer::new(group.key, main, group.glass.is_some()));
                    incoming.last().unwrap()
                }
            };
            let backing = pixels.backing_size();
            if surface.layer.drawableSize() != backing {
                surface.acquisition.cancel_prefetch();
                surface.layer.setDrawableSize(backing);
            }
            surface.acquisition.prefetch(&surface.layer);
        }
        self.incoming.set(incoming);
        for layer in &self.layers {
            if layer.in_use.has_free_drawable(COMPOSITED_DRAWABLES)
                && let Some(group) = groups.iter().find(|group| group.key == layer.key)
                && group.glass.is_some() == layer.glass.is_some()
                && let Some(pixels) = PixelRect::covering(group.bounds, window)
                && layer.layer.pixelFormat() == main.pixelFormat()
                && layer.layer.drawableSize() == pixels.backing_size()
            {
                layer.acquisition.prefetch(&layer.layer);
            } else {
                layer.acquisition.cancel_prefetch();
            }
        }
    }

    pub(super) fn cancel_prefetch(&self) {
        self.incoming.take();
        for layer in &self.layers {
            layer.acquisition.cancel_prefetch();
        }
    }

    pub(super) fn park_drawables(&self) {
        self.cancel_prefetch();
        let parked = NSSize::new(1., 1.);
        for layer in &self.layers {
            if layer.layer.drawableSize() != parked {
                layer.layer.setDrawableSize(parked);
            }
        }
    }

    pub(super) fn layers_for(
        &mut self,
        groups: &[CompositedGroup],
        like: &CAMetalLayer,
        scale_factor: f64,
        window: Size<DevicePixels>,
    ) -> Vec<GroupLayer> {
        self.layers.append(self.incoming.get_mut());
        let deadline = self
            .deadline
            .take()
            .unwrap_or_else(|| Instant::now() + FRAME_DRAWABLE_WAIT);
        self.preparations += 1;
        let preparation = self.preparations;
        groups
            .iter()
            .filter_map(|group| {
                let pixels = PixelRect::covering(group.bounds, window)?;
                let glass = group.glass.is_some();
                let index = match self.layers.iter().position(|layer| layer.key == group.key) {
                    Some(index) if self.layers[index].glass.is_some() == glass => index,
                    Some(index) => {
                        self.surfaces.groups.clear();
                        let stale = std::mem::replace(
                            &mut self.layers[index],
                            CompositedLayer::new(group.key, like, glass),
                        );
                        stale.remove();
                        index
                    }
                    None => {
                        self.layers
                            .push(CompositedLayer::new(group.key, like, glass));
                        self.layers.len() - 1
                    }
                };
                self.layers[index].prepared = preparation;
                let surface = &self.layers[index];
                let layer = &surface.layer;
                if layer.presentsWithTransaction() != like.presentsWithTransaction() {
                    layer.setPresentsWithTransaction(like.presentsWithTransaction());
                }
                if layer.pixelFormat() != like.pixelFormat() {
                    surface.acquisition.cancel_prefetch();
                    layer.setPixelFormat(like.pixelFormat());
                    layer.setColorspace(like.colorspace().as_deref());
                }
                let size = pixels.backing_size();
                if layer.drawableSize() != size {
                    surface.acquisition.cancel_prefetch();
                    layer.setDrawableSize(size);
                }
                if layer.contentsScale() != scale_factor {
                    layer.setContentsScale(scale_factor);
                }
                if !surface.in_use.has_free_drawable(COMPOSITED_DRAWABLES) {
                    surface.acquisition.cancel_prefetch();
                    return None;
                }
                let request = surface.acquisition.frame_request(layer)?;
                Some(GroupLayer {
                    group: PreparedGroup {
                        group: group.clone(),
                        pixels,
                    },
                    request,
                    format: layer.pixelFormat(),
                    deadline,
                    in_use: surface.in_use.clone(),
                })
            })
            .collect()
    }

    pub(super) fn place(
        &mut self,
        layout: &CompositedLayout,
        host: &NSView,
        gpui_view: &NSView,
    ) -> Vec<Container<'_>> {
        let mut previous = None;
        let mut reorder = false;
        for placement in &layout.containers {
            let Some(layer) = self
                .layers
                .iter_mut()
                .find(|layer| layer.key == placement.key)
            else {
                continue;
            };
            if layer.applied.is_none() {
                self.shown += 1;
            }
            let below = previous.as_ref().map(|(key, _)| *key);
            reorder |= layer.below != below || layer.applied.is_none();
            layer.below = below;
            let anchor = previous
                .as_ref()
                .map_or(gpui_view, |(_, view): &(u64, Retained<NSView>)| &**view);
            layer.place(placement.clone(), host, anchor, reorder);
            previous = Some((layer.key, layer.container.clone()));
        }
        self.layers
            .iter()
            .filter(|layer| layout.container(layer.key).is_some())
            .map(|layer| Container {
                key: layer.key,
                view: &layer.container,
                content: &layer.content,
            })
            .collect()
    }

    pub(super) fn retire_unplaced(&mut self, layout: &CompositedLayout) {
        let mut index = 0;
        while index < self.layers.len() {
            let layer = &mut self.layers[index];
            if layout.container(layer.key).is_some() {
                index += 1;
            } else if layer.prepared > layout.planned_after {
                layer.withdraw();
                index += 1;
            } else {
                self.layers.remove(index).remove();
                self.torn_down += 1;
            }
        }
    }

    pub(super) fn remove(self) {
        for layer in self.layers {
            layer.remove();
        }
    }
}

pub(super) fn moves_groups(placed: &[u64], drawn: &[PreparedGroup]) -> bool {
    placed.len() != drawn.len()
        || drawn
            .iter()
            .any(|prepared| !placed.contains(&prepared.group.key))
}

fn drawable_fits(
    texture: &ProtocolObject<dyn MTLTexture>,
    pixels: PixelRect,
    format: MTLPixelFormat,
) -> bool {
    let (width, height) = pixels.backing();
    texture.width() == width as usize
        && texture.height() == height as usize
        && texture.pixelFormat() == format
}

pub(super) fn prepare(
    groups: &[CompositedGroup],
    acquire: impl FnOnce(&[CompositedGroup]) -> Vec<GroupLayer>,
) -> Prepared {
    if groups.is_empty() {
        return Prepared::none();
    }
    let layers = acquire(groups);
    let mut prepared = Prepared::none();
    for GroupLayer {
        group,
        request,
        format,
        deadline,
        in_use,
    } in layers
    {
        let Some(drawable) = request.drawable(deadline) else {
            continue;
        };
        let texture = drawable.texture();
        if !drawable_fits(&texture, group.pixels, format) {
            continue;
        }
        prepared
            .targets
            .push(gpui_apple::metal_renderer::CompositedTarget {
                index: group.group.index,
                origin: [group.pixels.x as f32, group.pixels.y as f32],
                drawable,
                texture,
                lease: in_use.lease(),
            });
        prepared.groups.push(group);
    }
    prepared
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn a_gesture_callback_cannot_restart_the_main_drawable_budget() {
        let host = CompositedHost::default();
        let first = Instant::now() + FRAME_DRAWABLE_WAIT;
        let next = first + FRAME_DRAWABLE_WAIT;
        host.set_deadline(first, false);
        host.set_deadline(next, true);
        assert_eq!(host.deadline.get(), Some(first));
        host.set_deadline(next, false);
        assert_eq!(host.deadline.get(), Some(next));
    }

    fn scaled(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        }
    }

    fn test_glass_group() -> CompositedGroup {
        let bounds = scaled(20., 20., 200., 100.);
        CompositedGroup {
            index: 0,
            key: 9,
            bounds,
            alpha: 1.,
            effects: Vec::new(),
            glass: Some(gpui::NativeGlassSurface {
                id: 9,
                bounds,
                content_mask: bounds,
                corner_radius: ScaledPixels(24.),
                style: LiquidGlassStyle::Regular,
                tint: None,
            }),
            glass_children: Vec::new(),
        }
    }

    #[test]
    fn only_missing_visible_glass_requires_another_drawable() {
        let window = size(DevicePixels(800), DevicePixels(600));
        let group = test_glass_group();
        let mut prepared = Prepared::none();
        let mut plain = group.clone();
        plain.glass = None;
        plain.index = 1;
        assert!(!prepared.missing_visible_glass(std::slice::from_ref(&plain), window));
        assert!(!prepared.missing_visible_glass(
            std::slice::from_ref(&group),
            size(DevicePixels(10), DevicePixels(10))
        ));
        assert!(prepared.missing_visible_glass(std::slice::from_ref(&group), window));
        prepared.groups.push(PreparedGroup {
            group: group.clone(),
            pixels: PixelRect::covering(group.bounds, window).unwrap(),
        });
        assert!(!prepared.missing_visible_glass(&[group, plain], window));
    }

    #[test]
    fn only_native_surface_changes_require_a_transaction() {
        let group = test_glass_group();
        let bounds = group.bounds;
        let frame = [0., 0., 400., 300.];
        assert!(ShownSurfaces::default().changes(std::slice::from_ref(&group), 2., frame));
        let shown = ShownSurfaces {
            groups: vec![PreparedGroup {
                group: group.clone(),
                pixels: PixelRect::covering(bounds, size(DevicePixels(800), DevicePixels(600)))
                    .unwrap(),
            }],
            scale: 2.,
            frame,
        };
        let changes = |next| shown.changes(&[next], 2., frame);
        for index in 0..5 {
            assert!(!changes(CompositedGroup {
                index,
                ..group.clone()
            }));
        }
        assert!(changes(CompositedGroup {
            bounds: scaled(21., 20., 200., 100.),
            ..group.clone()
        }));
        assert!(changes(CompositedGroup {
            bounds: scaled(20., 20., 201., 100.),
            ..group.clone()
        }));
        assert!(changes(CompositedGroup {
            alpha: 0.5,
            ..group.clone()
        }));
        let mut styled = group.clone();
        styled.glass.as_mut().unwrap().corner_radius = ScaledPixels(12.);
        assert!(changes(styled));
        assert!(shown.changes(&[], 2., frame));
        let mut upper = shown.groups[0].clone();
        upper.group.key = 10;
        upper.group.glass = None;
        let mut stacked = shown;
        stacked.groups.push(upper.clone());
        assert!(!stacked.changes(&[group.clone(), upper.group.clone()], 2., frame));
        assert!(stacked.changes(&[upper.group, group], 2., frame));
    }

    #[test]
    fn a_group_covers_whole_device_pixels_within_the_window() {
        let window = size(DevicePixels(400), DevicePixels(300));
        assert_eq!(
            PixelRect::covering(scaled(10.5, 20.25, 100., 50.), window),
            Some(PixelRect {
                x: 10,
                y: 20,
                width: 101,
                height: 51,
            })
        );
        assert_eq!(
            PixelRect::covering(scaled(-8., -4., 20., 10.), window),
            Some(PixelRect {
                x: 0,
                y: 0,
                width: 12,
                height: 6,
            })
        );
        assert_eq!(
            PixelRect::covering(scaled(500., 0., 20., 10.), window),
            None
        );
    }

    fn drawn(keys: &[u64]) -> Vec<PreparedGroup> {
        keys.iter()
            .enumerate()
            .map(|(index, &key)| PreparedGroup {
                group: CompositedGroup {
                    index,
                    key,
                    bounds: scaled(20., 20., 200., 100.),
                    alpha: 0.5,
                    effects: vec![key],
                    glass: None,
                    glass_children: Vec::new(),
                },
                pixels: PixelRect {
                    x: 20,
                    y: 20,
                    width: 200,
                    height: 100,
                },
            })
            .collect()
    }

    #[test]
    fn a_frame_moves_groups_only_when_it_places_or_withdraws_a_layer() {
        assert!(!moves_groups(&[], &drawn(&[])));
        assert!(!moves_groups(&[7], &drawn(&[7])));
        assert!(!moves_groups(&[7, 9], &drawn(&[9, 7])));
        assert!(moves_groups(&[7], &drawn(&[])), "the fade ends inline");
        assert!(
            moves_groups(&[], &drawn(&[7])),
            "the fade starts in its layer"
        );
        assert!(moves_groups(&[7], &drawn(&[9])));
        assert!(moves_groups(&[7, 9], &drawn(&[7])));
    }

    #[test]
    fn a_withdrawn_container_no_longer_counts_as_placed() {
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let like = CAMetalLayer::new();
        like.setDevice(Some(&device));
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let gpui_view: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        host.addSubview(&gpui_view);
        let window = size(DevicePixels(800), DevicePixels(600));
        let group = CompositedGroup {
            index: 0,
            key: 7,
            bounds: scaled(20., 20., 200., 100.),
            alpha: 0.5,
            effects: vec![7],
            glass: None,
            glass_children: Vec::new(),
        };
        let mut composited = CompositedHost::default();
        like.setDrawableSize(NSSize::new(800., 600.));
        composited.prefetch(std::slice::from_ref(&group), &like);
        assert!(composited.layers.is_empty());
        let warming = composited.incoming.get_mut()[0].layer.clone();
        composited.prefetch(std::slice::from_ref(&group), &like);
        let prepared = composited.layers_for(std::slice::from_ref(&group), &like, 2., window);
        assert!(composited.incoming.get_mut().is_empty());
        assert!(std::ptr::eq(&*warming, &*composited.layers[0].layer));
        let groups = prepared
            .into_iter()
            .map(|layer| layer.group)
            .collect::<Vec<_>>();
        let shown = CompositedLayout::new(
            &groups,
            2.,
            [0., 0., 400., 300.],
            composited.preparations(),
            |rect| rect,
        );
        drop(composited.place(&shown, &host, &gpui_view));
        assert_eq!(composited.placed_keys(), vec![7]);
        let planned_before_the_next_fade = composited.preparations();
        composited.layers_for(std::slice::from_ref(&group), &like, 2., window);
        let without = CompositedLayout {
            planned_after: planned_before_the_next_fade,
            ..CompositedLayout::default()
        };
        composited.retire_unplaced(&without);
        assert_eq!(composited.keys(), vec![7], "the later fade keeps its layer");
        assert!(
            composited.placed_keys().is_empty(),
            "a withdrawn container is out of the window, so the stacking must be redone"
        );
        assert_eq!(host.subviews().len(), 1);
    }

    #[test]
    fn a_glass_surface_puts_its_content_on_glass_above_gpui_and_lets_hits_through() {
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let like = CAMetalLayer::new();
        like.setDevice(Some(&device));
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let gpui_view: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        host.addSubview(&gpui_view);
        let group = CompositedGroup {
            index: 0,
            key: 9,
            bounds: scaled(20., 20., 200., 100.),
            alpha: 1.,
            effects: Vec::new(),
            glass: Some(gpui::NativeGlassSurface {
                id: 9,
                bounds: scaled(20., 20., 200., 100.),
                content_mask: scaled(20., 20., 200., 100.),
                corner_radius: ScaledPixels(24.),
                style: LiquidGlassStyle::Regular,
                tint: None,
            }),
            glass_children: vec![LiquidGlassRegion {
                id: 4,
                order: 0,
                bounds: scaled(40., 60., 40., 20.),
                content_mask: scaled(40., 60., 40., 20.),
                corner_radius: ScaledPixels(8.),
                tint: None,
                style: LiquidGlassStyle::InteractiveClear,
                group_id: None,
                alpha: 0.4,
                triangle: None,
            }],
        };
        let mut composited = CompositedHost::default();
        let groups = composited
            .layers_for(
                std::slice::from_ref(&group),
                &like,
                2.,
                size(DevicePixels(800), DevicePixels(600)),
            )
            .into_iter()
            .map(|layer| layer.group)
            .collect::<Vec<_>>();
        let layout = CompositedLayout::new(
            &groups,
            2.,
            [0., 0., 400., 300.],
            composited.preparations(),
            |rect| rect,
        );
        assert_eq!(layout.containers[0].glass.unwrap().corner_radius, 12.);
        let containers = composited.place(&layout, &host, &gpui_view);
        let container = containers[0].view;
        let content = containers[0].content;
        let subviews = host.subviews();
        assert!(std::ptr::eq(&*subviews.objectAtIndex(1), container));
        let glass = container.subviews().objectAtIndex(0);
        assert!(!std::ptr::eq(&*glass, content));
        assert_eq!(glass.frame().size, NSSize::new(100., 50.));
        assert_eq!(content.frame().size, NSSize::new(100., 50.));
        let stage = unsafe { content.superview() }.expect("content is on the glass");
        assert!(!std::ptr::eq(&*stage, &*host) && !std::ptr::eq(&*stage, container));
        let staged = stage.subviews();
        assert_eq!(staged.len(), 2, "the tile's glass and then the content");
        let tile = staged.objectAtIndex(0);
        assert!(std::ptr::eq(&*staged.objectAtIndex(1), content));
        crate::window::liquid_glass::assert_adaptive_appearance_off(&glass);
        crate::window::liquid_glass::assert_adaptive_appearance_off(&tile);
        assert_eq!(
            tile.frame(),
            NSRect::new(NSPoint::new(10., 20.), NSSize::new(20., 10.)),
            "the tile sits where it was painted on the surface"
        );
        assert!((tile.alphaValue() - 0.4).abs() < 1e-6);
        let inside = NSPoint::new(50., 260.);
        assert_eq!(
            container.frame(),
            NSRect::new(NSPoint::new(10., 240.), NSSize::new(100., 50.))
        );
        let hit: Option<Retained<NSView>> = unsafe { msg_send![&*host, hitTest: inside] };
        assert!(hit.is_some_and(|hit| std::ptr::eq(&*hit, &*gpui_view)));

        let mut moved = layout.clone();
        let writes = GLASS_STYLE_WRITES.get();
        moved.containers[0].alpha = 0.8;
        composited.place(&moved, &host, &gpui_view);
        moved.containers[0].children[0].frame[0] = 12.;
        moved.containers[0].children[0].alpha = 0.75;
        composited.place(&moved, &host, &gpui_view);
        assert_eq!(tile.frame().origin.x, 12.);
        assert_eq!(tile.alphaValue(), 0.75);
        assert_eq!(GLASS_STYLE_WRITES.get(), writes);
        moved.containers[0].children[0].look.corner_radius += 1.;
        composited.place(&moved, &host, &gpui_view);
        assert_eq!(GLASS_STYLE_WRITES.get(), writes + 1);
    }

    #[test]
    fn later_overlap_is_above_glass_and_passes_hits_to_gpui() {
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let like = CAMetalLayer::new();
        like.setDevice(Some(&device));
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let gpui_view: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        host.addSubview(&gpui_view);
        let mut scene = gpui::Scene::default();
        let quad = |x| {
            let bounds = scaled(x, 40., 40., 20.);
            gpui::Quad {
                bounds,
                content_mask: gpui::ContentMask { bounds },
                background: gpui::red().into(),
                ..Default::default()
            }
        };
        scene.insert_primitive(quad(30.));
        scene.push_group(0.5);
        scene.push_glass_surface(
            gpui::NativeGlassSurface {
                id: 9,
                bounds: scaled(20., 20., 200., 100.),
                content_mask: scaled(20., 20., 200., 100.),
                corner_radius: ScaledPixels(24.),
                style: LiquidGlassStyle::Regular,
                tint: None,
            },
            1.,
        );
        scene.pop_group();
        scene.pop_group();
        scene.insert_primitive(quad(40.));
        scene.insert_primitive(quad(260.));
        scene.finish();
        assert_eq!(
            scene.quads.iter().map(|q| q.bounds).collect::<Vec<_>>(),
            [quad(30.).bounds, quad(260.).bounds]
        );
        let mut composited = CompositedHost::default();
        let groups = composited
            .layers_for(
                &scene.composited_groups(),
                &like,
                2.,
                size(DevicePixels(800), DevicePixels(600)),
            )
            .into_iter()
            .map(|layer| layer.group)
            .collect::<Vec<_>>();
        let layout = CompositedLayout::new(
            &groups,
            2.,
            [0., 0., 400., 300.],
            composited.preparations(),
            |rect| rect,
        );
        assert_eq!(layout.containers.len(), 2);
        let mut reversed = layout.clone();
        reversed.containers.reverse();
        drop(composited.place(&reversed, &host, &gpui_view));
        let containers = composited.place(&layout, &host, &gpui_view);
        let subviews = host.subviews();
        assert!(std::ptr::eq(
            &*subviews.objectAtIndex(1),
            containers[0].view
        ));
        assert!(std::ptr::eq(
            &*subviews.objectAtIndex(2),
            containers[1].view
        ));
        assert_eq!(containers[0].view.alphaValue(), 0.5);
        assert_eq!(containers[1].view.alphaValue(), 1.);
        assert_eq!(containers[1].view.frame().size, NSSize::new(20., 10.));
        let hit: Option<Retained<NSView>> =
            unsafe { msg_send![&*host, hitTest: NSPoint::new(25., 275.)] };
        assert!(hit.is_some_and(|hit| std::ptr::eq(&*hit, &*gpui_view)));
    }

    #[test]
    fn bucket_padding_below_and_right_of_the_top_left_viewport_is_cropped() {
        for width in 1..=2048 {
            let pixels = PixelRect {
                x: 7,
                y: 9,
                width,
                height: 2049 - width,
            };
            let (w, h) = pixels.backing();
            let viewport = pixels.viewport();
            assert_eq!(viewport.origin.x, 0.);
            assert_eq!(
                (viewport.origin.y * f64::from(h)).round() as u32,
                h - pixels.height
            );
            assert_eq!(
                ((viewport.origin.y + viewport.size.height) * f64::from(h)).round() as u32,
                h
            );
            assert_eq!((viewport.size.width * f64::from(w)).round() as u32, width);
            assert_eq!(
                (viewport.size.height * f64::from(h)).round() as u32,
                pixels.height
            );
        }
    }

    #[test]
    fn a_group_drawable_of_another_format_is_not_drawn_into() {
        use objc2_metal::MTLDevice as _;
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let pixels = PixelRect {
            x: 0,
            y: 0,
            width: 64,
            height: 32,
        };
        let texture = |format: MTLPixelFormat, width: usize| {
            let descriptor = objc2_metal::MTLTextureDescriptor::new();
            unsafe {
                descriptor.setWidth(width);
                descriptor.setHeight(32);
            }
            descriptor.setPixelFormat(format);
            descriptor.setUsage(objc2_metal::MTLTextureUsage::RenderTarget);
            device
                .newTextureWithDescriptor(&descriptor)
                .expect("a texture")
        };
        let eight_bit = texture(MTLPixelFormat::BGRA8Unorm, 64);
        let deep = texture(MTLPixelFormat::RGBA16Float, 64);
        let narrow = texture(MTLPixelFormat::RGBA16Float, 32);
        assert!(drawable_fits(&deep, pixels, MTLPixelFormat::RGBA16Float));
        assert!(!drawable_fits(
            &eight_bit,
            pixels,
            MTLPixelFormat::RGBA16Float
        ));
        assert!(!drawable_fits(&deep, pixels, MTLPixelFormat::BGRA8Unorm));
        assert!(!drawable_fits(&narrow, pixels, MTLPixelFormat::RGBA16Float));
    }

    #[test]
    fn a_container_sits_where_its_pixels_are_in_the_host() {
        let pixels = PixelRect {
            x: 20,
            y: 40,
            width: 200,
            height: 100,
        };
        assert_eq!(
            pixels.frame_in_host(2., [0., 0., 400., 300.]),
            [10., 300. - 20. - 50., 100., 50.]
        );
        assert_eq!(
            pixels.frame_in_host(2., [30., 12., 400., 300.]),
            [40., 12. + 300. - 20. - 50., 100., 50.]
        );
        assert_eq!(pixels.frame_in_gpui_view(2., 300.), [10., 230., 100., 50.]);
    }

    #[test]
    fn clipped_glass_surface_masks_container_and_preserves_full_glass_frame() {
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let like = CAMetalLayer::new();
        like.setDevice(Some(&device));
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let gpui_view: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        host.addSubview(&gpui_view);
        let group = CompositedGroup {
            index: 0,
            key: 17,
            bounds: scaled(20., 60., 200., 60.),
            alpha: 1.,
            effects: Vec::new(),
            glass: Some(gpui::NativeGlassSurface {
                id: 17,
                bounds: scaled(20., 20., 200., 100.),
                content_mask: scaled(20., 60., 200., 200.),
                corner_radius: ScaledPixels(24.),
                style: LiquidGlassStyle::Regular,
                tint: None,
            }),
            glass_children: Vec::new(),
        };
        let mut composited = CompositedHost::default();
        let groups = composited
            .layers_for(
                std::slice::from_ref(&group),
                &like,
                2.,
                size(DevicePixels(800), DevicePixels(600)),
            )
            .into_iter()
            .map(|layer| layer.group)
            .collect::<Vec<_>>();
        let layout = CompositedLayout::new(
            &groups,
            2.,
            [0., 0., 400., 300.],
            composited.preparations(),
            |rect| rect,
        );
        assert!(layout.containers[0].clipped);
        let containers = composited.place(&layout, &host, &gpui_view);
        let container = containers[0].view;
        let glass = container.subviews().objectAtIndex(0);
        let masks: Bool = unsafe {
            let layer: Retained<objc2::runtime::AnyObject> = msg_send![container, layer];
            msg_send![&*layer, masksToBounds]
        };
        assert!(masks.as_bool());
        assert_eq!(container.frame().size, NSSize::new(100., 30.));
        assert_eq!(
            glass.frame(),
            NSRect::new(NSPoint::new(0., 0.), NSSize::new(100., 50.))
        );
    }
}
