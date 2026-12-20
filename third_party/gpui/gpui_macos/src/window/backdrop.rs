use super::{
    layout_writes::{self, Writer},
    liquid_glass::{
        appearance, new_layer, ns_color, pieces_around, same_appearance, set_layer_color,
        transparent_class, with_disabled_actions,
    },
};
use gpui::{
    BackdropAppearance, BackdropGradient, BackdropGradients, BackdropLayerSpec, DEFAULT_GRAIN_SEED,
    GrainLayer, GrainTexture, Rgba, VisualEffectLayers,
};
use objc2::{
    AnyThread, class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool},
};
use objc2_app_kit::{
    NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSAutoresizingMaskOptions, NSColor, NSImage, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow,
    CGBitmapContextGetData, CGColor, CGColorSpace, CGImageAlphaInfo,
    kCGColorSpaceExtendedDisplayP3, kCGColorSpaceExtendedSRGB, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};
use std::{
    cell::{Cell, RefCell},
    ops::Deref,
    ptr,
    sync::OnceLock,
};

const GRAIN_TILE: usize = 128;
const WOVEN_GRAIN_POINTS: f64 = 64.;
const FILM_GRAIN_POINTS: f64 = 128.;
const MAX_GRAIN_PIXELS: f64 = 4096.;
const SIZABLE_LAYER: u32 = (1 << 1) | (1 << 4);
const DARK_MATERIAL: isize = 29;
const LIGHT_MATERIAL: isize = 13;
const DARK_INACTIVE_FILL: Rgba = Rgba {
    r: 30. / 255.,
    g: 30. / 255.,
    b: 30. / 255.,
    a: 1.,
};

pub(super) fn may_need_backing(material: isize) -> bool {
    material == DARK_MATERIAL
}

pub(super) fn inactive_backing(material: isize, dark: bool) -> Option<Rgba> {
    (dark && may_need_backing(material)).then_some(DARK_INACTIVE_FILL)
}

pub(super) fn shows_inactive_look(state: NSVisualEffectState, looks_key: bool) -> bool {
    state == NSVisualEffectState::Inactive
        || (state == NSVisualEffectState::FollowsWindowActiveState && !looks_key)
}

pub(super) fn renders_dark(view: &NSView) -> bool {
    unsafe {
        let appearance: Retained<AnyObject> = msg_send![view, effectiveAppearance];
        let dark: &NSString = NSAppearanceNameDarkAqua;
        thread_local! {
            static NAMES: Retained<NSArray<NSString>> = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
        }
        let best: Option<Retained<NSString>> = NAMES
            .with(|names| msg_send![&*appearance, bestMatchFromAppearancesWithNames: &**names]);
        best.is_some_and(|best| *best == *dark)
    }
}

pub(super) fn effect_backing(effect: &NSVisualEffectView) -> Option<Rgba> {
    inactive_backing(effect.material().0, renders_dark(effect))
}

fn backdrop_material(appearance: BackdropAppearance) -> isize {
    match appearance {
        BackdropAppearance::Dark | BackdropAppearance::System => DARK_MATERIAL,
        BackdropAppearance::Light => LIGHT_MATERIAL,
    }
}

fn blur_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUIBackdropBlurView", class!(NSVisualEffectView)))
}

fn overlay_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUIBackdropHostView", class!(NSView)))
}

pub(super) struct Backdrop {
    blurs: Vec<Retained<NSVisualEffectView>>,
    holes: Vec<[f64; 4]>,
    last_host_size: [f64; 2],
    overlay: Option<Overlay>,
    fullscreen: bool,
}

struct Overlay {
    layers: LayerStack,
    spec: Option<BackdropLayerSpec>,
    gradients: BackdropGradients,
    size: [f64; 2],
    scale_factor: f64,
}

/// A layer-backed view holding a base tint, a gradient group and a grain, in
/// that order from the back, shared by the window backdrop and visual effects.
pub(super) struct LayerStack {
    pub(super) view: Retained<NSView>,
    pub(super) backing: Retained<AnyObject>,
    pub(super) content: Retained<AnyObject>,
    pub(super) base: Retained<AnyObject>,
    pub(super) gradient: Retained<AnyObject>,
    pub(super) overlay_gradient: Retained<AnyObject>,
    pub(super) gradient_group: Retained<AnyObject>,
    pub(super) grain: Retained<AnyObject>,
    last_content: Option<LayerContent>,
    last_scale: f64,
    grain_key: Option<(GrainTexture, u32, u64, bool)>,
    backing_fill: Cell<Option<Rgba>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LayerContent {
    pub(super) tint: Option<Rgba>,
    pub(super) base: Option<BackdropGradient>,
    pub(super) overlay: Option<BackdropGradient>,
    pub(super) group_opacity: f32,
    pub(super) grain: GrainLayer,
    pub(super) display_p3: bool,
    pub(super) dark: bool,
}

impl LayerContent {
    pub(super) fn for_effect(layers: &VisualEffectLayers, appearance: BackdropAppearance) -> Self {
        let gradients = layers.gradients.sanitized();
        let grain = layers.grain.unwrap_or(GrainLayer {
            texture: GrainTexture::Film,
            intensity: 0.,
            seed: DEFAULT_GRAIN_SEED,
        });
        Self {
            tint: layers.tint,
            base: gradients.base,
            overlay: gradients.overlay,
            group_opacity: gradients.opacity,
            grain: GrainLayer {
                intensity: if grain.intensity.is_finite() {
                    grain.intensity.clamp(0., 1.)
                } else {
                    0.
                },
                ..grain
            },
            display_p3: layers.display_p3,
            dark: appearance == BackdropAppearance::Dark,
        }
    }
}

const MAX_BLURS: usize = 8;

fn blur_frames([width, height]: [f64; 2], holes: &[[f64; 4]]) -> Vec<NSRect> {
    let full = [0., 0., width, height];
    let pieces = pieces_around(full, holes.iter().copied());
    let pieces = if pieces.len() > MAX_BLURS {
        vec![full]
    } else {
        pieces
    };
    pieces
        .into_iter()
        .map(|[x, y, right, top]| {
            let origin = NSPoint::new(x.floor(), y.floor());
            NSRect::new(
                origin,
                NSSize::new(right.ceil() - origin.x, top.ceil() - origin.y),
            )
        })
        .collect()
}

fn new_blur(frame: NSRect, state: NSVisualEffectState) -> Retained<NSVisualEffectView> {
    let blur: Retained<NSVisualEffectView> =
        unsafe { msg_send![msg_send![blur_class(), alloc], initWithFrame: frame] };
    blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    blur.setState(state);
    blur
}

impl Backdrop {
    pub(super) fn new(host: &NSView) -> Self {
        let bounds = host.bounds();
        let blur = new_blur(bounds, NSVisualEffectState::FollowsWindowActiveState);
        host.addSubview_positioned_relativeTo(&blur, NSWindowOrderingMode::Below, None);
        Self {
            blurs: vec![blur],
            holes: Vec::new(),
            last_host_size: [bounds.size.width, bounds.size.height],
            overlay: None,
            fullscreen: false,
        }
    }

    pub(super) fn holes_changed(&self, holes: &[[f64; 4]]) -> bool {
        self.holes != holes
    }

    pub(super) fn set_holes(&mut self, host: &NSView, holes: Vec<[f64; 4]>, is_key: bool) {
        let size = host.bounds().size;
        if !self.holes_changed(&holes) && self.last_host_size == [size.width, size.height] {
            return;
        }
        self.holes = holes;
        self.layout_blurs(host);
        self.sync_backing(is_key);
    }

    fn layout_blurs(&mut self, host: &NSView) {
        let size = host.bounds().size;
        self.last_host_size = [size.width, size.height];
        let frames = if self.fullscreen {
            Vec::new()
        } else {
            blur_frames(self.last_host_size, &self.holes)
        };
        while self.blurs.len() < frames.len() {
            let last = self.blurs.last().unwrap();
            let blur = new_blur(frames[self.blurs.len()], last.state());
            configure_blur(
                &blur,
                self.overlay
                    .as_ref()
                    .and_then(|overlay| overlay.spec.as_ref()),
            );
            host.addSubview_positioned_relativeTo(&blur, NSWindowOrderingMode::Above, Some(last));
            self.blurs.push(blur);
        }
        self.place_blurs(&frames);
    }

    pub(super) fn resize_blurs(&mut self, size: NSSize) {
        if self.last_host_size == [size.width, size.height] {
            return;
        }
        let dy = size.height - self.last_host_size[1];
        for [_, bottom, _, _] in &mut self.holes {
            *bottom += dy;
        }
        self.last_host_size = [size.width, size.height];
        if self.fullscreen {
            return;
        }
        with_disabled_actions(|| {
            if !self.holes.is_empty() {
                let frames = blur_frames(self.last_host_size, &self.holes);
                if frames.len() <= self.blurs.len() {
                    return self.place_blurs(&frames);
                }
                self.holes.clear();
            }
            self.place_blurs(&[NSRect::new(NSPoint::ZERO, size)]);
        });
    }

    fn place_blurs(&self, frames: &[NSRect]) {
        for (index, blur) in self.blurs.iter().enumerate() {
            let frame = frames.get(index);
            if let Some(frame) = frame
                && blur.frame() != *frame
            {
                blur.setFrame(*frame);
            }
            if blur.isHidden() != frame.is_none() {
                blur.setHidden(frame.is_none());
            }
        }
    }

    pub(super) fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub(super) fn update(
        &mut self,
        host: &NSView,
        spec: Option<&BackdropLayerSpec>,
        gradients: &BackdropGradients,
        scale_factor: f64,
        is_key: bool,
        fullscreen: bool,
    ) {
        with_disabled_actions(|| {
            let changed = self.fullscreen != fullscreen;
            self.fullscreen = fullscreen;
            for blur in &self.blurs {
                configure_blur(blur, spec);
            }
            if spec.is_none() && !fullscreen {
                if let Some(overlay) = self.overlay.take() {
                    overlay.layers.view.removeFromSuperview();
                }
            } else {
                let overlay = self
                    .overlay
                    .get_or_insert_with(|| Overlay::new(host, self.blurs.last().unwrap()));
                overlay.gradients = *gradients;
                overlay.apply(spec.copied(), host.bounds().size, scale_factor, is_key);
                self.sync_backing(is_key);
            }
            if changed {
                self.layout_blurs(host);
            }
        });
    }

    pub(super) fn relayout(&mut self, size: NSSize, scale_factor: f64, is_key: bool) {
        if let Some(overlay) = &mut self.overlay
            && (overlay.size != [size.width, size.height] || overlay.scale_factor != scale_factor)
        {
            let spec = overlay.spec;
            with_disabled_actions(|| overlay.apply(spec, size, scale_factor, is_key));
        }
    }

    pub(super) fn set_key(&self, is_key: bool) {
        if let Some(overlay) = &self.overlay {
            overlay.layers.set_content_opacity(overlay.opacity(is_key));
        }
        self.sync_backing(is_key);
    }

    pub(super) fn sync_backing(&self, is_key: bool) {
        if let Some(overlay) = &self.overlay {
            overlay
                .layers
                .sync_effect_backing(&self.blurs[0], is_key, self.fullscreen);
        }
    }

    pub(super) fn set_keeps_key(&self, keeps_key: bool) {
        let state = if keeps_key {
            NSVisualEffectState::Active
        } else {
            NSVisualEffectState::FollowsWindowActiveState
        };
        for blur in &self.blurs {
            if blur.state() != state {
                blur.setState(state);
            }
        }
    }

    pub(super) fn views(&self) -> impl Iterator<Item = &NSView> {
        self.blurs
            .iter()
            .map(|blur| &***blur)
            .chain(self.overlay.as_ref().map(|overlay| &*overlay.layers.view))
    }

    pub(super) fn remove(self) {
        for blur in self.blurs {
            blur.removeFromSuperview();
        }
        if let Some(overlay) = self.overlay {
            overlay.layers.view.removeFromSuperview();
        }
    }
}

fn configure_blur(blur: &NSVisualEffectView, spec: Option<&BackdropLayerSpec>) {
    let (material, emphasized, target_appearance) = match spec {
        Some(spec) => (
            NSVisualEffectMaterial(backdrop_material(spec.appearance)),
            true,
            appearance(Some(spec.appearance)),
        ),
        None => (NSVisualEffectMaterial::Sidebar, false, None),
    };
    if blur.material() != material {
        blur.setMaterial(material);
    }
    if blur.isEmphasized() != emphasized {
        blur.setEmphasized(emphasized);
    }
    if !same_appearance(blur.appearance().as_deref(), target_appearance.as_deref()) {
        layout_writes::record_in_view(Writer::Appearance, blur);
        blur.setAppearance(target_appearance.as_deref());
    }
}

impl Overlay {
    fn new(host: &NSView, blur: &NSView) -> Self {
        let layers = LayerStack::new(host.bounds());
        host.addSubview_positioned_relativeTo(
            &layers.view,
            NSWindowOrderingMode::Above,
            Some(blur),
        );
        Self {
            layers,
            spec: None,
            gradients: BackdropGradients::default(),
            size: [0., 0.],
            scale_factor: 0.,
        }
    }

    fn opacity(&self, is_key: bool) -> f32 {
        self.spec.map_or(1., |spec| {
            if is_key {
                spec.active_opacity
            } else {
                spec.inactive_opacity
            }
        })
    }

    fn apply(
        &mut self,
        spec: Option<BackdropLayerSpec>,
        size: NSSize,
        scale_factor: f64,
        is_key: bool,
    ) {
        if self.spec.is_some() != spec.is_some() {
            unsafe {
                let _: () = msg_send![&*self.layers.content, setHidden: Bool::new(spec.is_none())];
            }
        }
        self.spec = spec;
        if std::mem::replace(&mut self.size, [size.width, size.height]) != self.size {
            self.layers.set_size(size);
        }
        self.scale_factor = scale_factor;
        let Some(spec) = spec else { return };
        let (start, end) = gradient_points(spec.gradient_angle, size.width, size.height);
        let base = self.gradients.base.unwrap_or_else(|| {
            BackdropGradient::new(
                [spec.top, spec.mid, spec.bottom]
                    .into_iter()
                    .zip(spec.gradient_stops),
                [start[0] as f32, start[1] as f32],
                [end[0] as f32, end[1] as f32],
            )
        });
        self.layers.set_content(
            &LayerContent {
                tint: Some(spec.base_tint),
                base: Some(base),
                overlay: self.gradients.overlay,
                group_opacity: self.gradients.opacity,
                grain: GrainLayer {
                    texture: spec.grain_texture,
                    intensity: spec.grain_intensity,
                    seed: spec.grain_seed,
                },
                display_p3: spec.display_p3,
                dark: spec.appearance == BackdropAppearance::Dark,
            },
            scale_factor,
        );
        self.layers.set_content_opacity(self.opacity(is_key));
    }
}

impl LayerStack {
    pub(super) fn new(frame: NSRect) -> Self {
        let view: Retained<NSView> =
            unsafe { msg_send![msg_send![overlay_class(), alloc], initWithFrame: frame] };
        view.setWantsLayer(true);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![&*view, layer] };
        let backing = unsafe { new_layer() };
        unsafe {
            let _: () = msg_send![&*backing, setHidden: Bool::YES];
        }
        let content = unsafe { new_layer() };
        let base = unsafe { new_layer() };
        let gradient: Retained<AnyObject> = unsafe { msg_send![class!(CAGradientLayer), layer] };
        let overlay_gradient: Retained<AnyObject> =
            unsafe { msg_send![class!(CAGradientLayer), layer] };
        let gradient_group = unsafe { new_layer() };
        let grain = unsafe { new_layer() };
        for sublayer in [&gradient, &overlay_gradient] {
            unsafe {
                let _: () = msg_send![&**sublayer, setAutoresizingMask: SIZABLE_LAYER];
                let _: () = msg_send![&*gradient_group, addSublayer: &**sublayer];
            }
        }
        for sublayer in [&base, &gradient_group, &grain] {
            unsafe {
                let _: () = msg_send![&**sublayer, setAutoresizingMask: SIZABLE_LAYER];
                let _: () = msg_send![&*content, addSublayer: &**sublayer];
            }
        }
        for sublayer in [&backing, &content] {
            unsafe {
                let _: () = msg_send![&**sublayer, setAutoresizingMask: SIZABLE_LAYER];
                if let Some(layer) = &layer {
                    let _: () = msg_send![&**layer, addSublayer: &**sublayer];
                }
            }
        }
        Self {
            view,
            backing,
            content,
            base,
            gradient,
            overlay_gradient,
            gradient_group,
            grain,
            last_content: None,
            last_scale: 0.,
            grain_key: None,
            backing_fill: Cell::new(None),
        }
    }

    pub(super) fn sync_effect_backing(
        &self,
        effect: &NSVisualEffectView,
        looks_key: bool,
        opaque_behind_window: bool,
    ) {
        if opaque_behind_window && effect.blendingMode() == NSVisualEffectBlendingMode::BehindWindow
        {
            let appearance = if renders_dark(effect) {
                BackdropAppearance::Dark
            } else {
                BackdropAppearance::Light
            };
            self.set_backing(Some(appearance.opaque_material()));
        } else {
            self.sync_backing(effect, looks_key);
        }
    }

    pub(super) fn sync_backing(&self, effect: &NSVisualEffectView, looks_key: bool) {
        let fill = if shows_inactive_look(effect.state(), looks_key) {
            effect_backing(effect)
        } else {
            None
        };
        self.set_backing(fill);
    }

    fn set_backing(&self, fill: Option<Rgba>) {
        if self.backing_fill.get() == fill {
            return;
        }
        with_disabled_actions(|| unsafe {
            set_layer_color(
                &self.backing,
                fill.map(|fill| ns_color(fill, false)).as_deref(),
            );
            let _: () = msg_send![&*self.backing, setHidden: Bool::new(fill.is_none())];
            self.backing_fill.set(fill);
        });
    }

    pub(super) fn set_content_opacity(&self, opacity: f32) {
        with_disabled_actions(|| unsafe {
            let _: () = msg_send![&*self.content, setOpacity: opacity];
        });
    }

    pub(super) fn set_size(&self, size: NSSize) {
        let bounds = NSRect::new(NSPoint::new(0., 0.), size);
        for sublayer in [
            &self.backing,
            &self.content,
            &self.base,
            &self.gradient_group,
            &self.gradient,
            &self.overlay_gradient,
            &self.grain,
        ] {
            unsafe {
                let _: () = msg_send![&**sublayer, setFrame: bounds];
            }
        }
    }

    pub(super) fn set_content(&mut self, content: &LayerContent, scale_factor: f64) {
        let changed = self.last_content.as_ref() != Some(content);
        if !changed && self.last_scale == scale_factor {
            return;
        }
        self.last_scale = scale_factor;
        if changed {
            let previous = self.last_content.replace(*content);
            let gradient_changed = |gradient: fn(&LayerContent) -> Option<BackdropGradient>| {
                previous.is_none_or(|previous| {
                    previous.display_p3 != content.display_p3
                        || gradient(&previous) != gradient(content)
                })
            };
            unsafe {
                if previous.is_none_or(|previous| previous.group_opacity != content.group_opacity) {
                    let _: () = msg_send![&*self.gradient_group, setOpacity: content.group_opacity];
                }
                if previous.is_none_or(|previous| previous.tint != content.tint) {
                    set_layer_color(
                        &self.base,
                        content.tint.map(|tint| ns_color(tint, false)).as_deref(),
                    );
                }
                if gradient_changed(|content| content.base) {
                    set_gradient(&self.gradient, content.base.as_ref(), content.display_p3);
                }
                if gradient_changed(|content| content.overlay) {
                    set_gradient(
                        &self.overlay_gradient,
                        content.overlay.as_ref(),
                        content.display_p3,
                    );
                }
            }
        }
        let grain = content.grain;
        let grain_key = (
            grain.texture,
            grain.seed,
            scale_factor.to_bits(),
            content.dark,
        );
        if grain.intensity > 0. && self.grain_key != Some(grain_key) {
            let pattern =
                cached_grain_pattern(grain.texture, grain.seed, scale_factor, content.dark);
            unsafe { set_layer_color(&self.grain, pattern.as_deref()) };
            self.grain_key = Some(grain_key);
        }
        unsafe {
            let _: () = msg_send![&*self.grain, setOpacity: grain.intensity];
            let _: () = msg_send![&*self.grain, setHidden: Bool::new(grain.intensity <= 0.)];
        }
    }
}

fn cached_grain_pattern(
    texture: GrainTexture,
    seed: u32,
    scale_factor: f64,
    dark: bool,
) -> Option<Retained<NSColor>> {
    const CACHED_PATTERNS: usize = 16;
    type Patterns = Vec<((GrainTexture, u32, u64, bool), Retained<NSColor>)>;
    thread_local! {
        static PATTERNS: RefCell<Patterns> = const { RefCell::new(Vec::new()) };
    }
    let key = (texture, seed, scale_factor.to_bits(), dark);
    PATTERNS.with_borrow_mut(|patterns| {
        if let Some(index) = patterns.iter().position(|(cached, _)| *cached == key) {
            let entry = patterns.remove(index);
            let pattern = entry.1.clone();
            patterns.push(entry);
            return Some(pattern);
        }
        let pattern = grain_pattern(texture, seed, scale_factor, dark)?;
        if patterns.len() >= CACHED_PATTERNS {
            patterns.remove(0);
        }
        patterns.push((key, pattern.clone()));
        Some(pattern)
    })
}

unsafe fn set_gradient(layer: &AnyObject, gradient: Option<&BackdropGradient>, display_p3: bool) {
    unsafe {
        let Some(gradient) = gradient.filter(|gradient| !gradient.is_empty()) else {
            let _: () = msg_send![layer, setHidden: Bool::YES];
            return;
        };
        let colors: Retained<AnyObject> = msg_send![class!(NSMutableArray), array];
        let locations: Retained<AnyObject> = msg_send![class!(NSMutableArray), array];
        for (color, location) in gradient.colors().iter().zip(gradient.locations()) {
            let Some(color) = gradient_color(*color, display_p3) else {
                continue;
            };
            let color: *const CGColor = &*color;
            let _: () = msg_send![&*colors, addObject: color.cast::<AnyObject>()];
            let location: Retained<AnyObject> =
                msg_send![class!(NSNumber), numberWithDouble: f64::from(*location)];
            let _: () = msg_send![&*locations, addObject: &*location];
        }
        let [start_x, start_y] = gradient.start_point().map(f64::from);
        let [end_x, end_y] = gradient.end_point().map(f64::from);
        let _: () = msg_send![layer, setColors: &*colors];
        let _: () = msg_send![layer, setLocations: &*locations];
        let _: () = msg_send![layer, setStartPoint: NSPoint::new(start_x, start_y)];
        let _: () = msg_send![layer, setEndPoint: NSPoint::new(end_x, end_y)];
        let _: () = msg_send![layer, setHidden: Bool::NO];
    }
}

fn gradient_color(color: Rgba, display_p3: bool) -> Option<impl Deref<Target = CGColor>> {
    type Space = Option<Box<dyn Deref<Target = CGColorSpace>>>;
    thread_local! {
        static SRGB: Space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceExtendedSRGB })).map(|space| Box::new(space) as _);
        static P3: Space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceExtendedDisplayP3 })).map(|space| Box::new(space) as _);
    }
    let finite = |value: f32| {
        if value.is_finite() {
            f64::from(value)
        } else {
            0.
        }
    };
    let components = [
        finite(color.r),
        finite(color.g),
        finite(color.b),
        finite(color.a).clamp(0., 1.),
    ];
    let space = if display_p3 { &P3 } else { &SRGB };
    space
        .with(|space| unsafe { CGColor::new(Some(space.as_deref()?.deref()), components.as_ptr()) })
}

fn gradient_points(angle: f32, width: f64, height: f64) -> ([f64; 2], [f64; 2]) {
    let radians = f64::from(angle).to_radians();
    let (dx, dy) = (radians.sin(), radians.cos());
    let (reach_x, reach_y) = if width > 0. && height > 0. {
        let half = (width * dx.abs() + height * dy.abs()) / 2.;
        (dx * half / width, dy * half / height)
    } else {
        (dx / 2., dy / 2.)
    };
    (
        [0.5 - reach_x, 0.5 - reach_y],
        [0.5 + reach_x, 0.5 + reach_y],
    )
}

fn grain_points(texture: GrainTexture) -> f64 {
    match texture {
        GrainTexture::Film => FILM_GRAIN_POINTS,
        _ => WOVEN_GRAIN_POINTS,
    }
}

fn grain_dark_pivot(alpha: &[u8]) -> u8 {
    if alpha.is_empty() {
        return 0;
    }
    let min = *alpha.iter().min().unwrap_or(&0);
    let sum: u64 = alpha.iter().map(|&value| u64::from(value)).sum();
    let mean = (sum / alpha.len() as u64) as u8;
    min.max(mean / 3)
}

fn grain_pattern(
    texture: GrainTexture,
    seed: u32,
    scale_factor: f64,
    dark: bool,
) -> Option<Retained<NSColor>> {
    let alpha = grain_alpha(texture, seed);
    let pivot = if dark { grain_dark_pivot(&alpha) } else { 0 };
    let points = grain_points(texture);
    let side = (points * scale_factor).round().clamp(1., MAX_GRAIN_PIXELS) as usize;
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let context = unsafe {
        CGBitmapContextCreate(
            ptr::null_mut(),
            side,
            side,
            8,
            side * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    let row = CGBitmapContextGetBytesPerRow(Some(&context));
    if data.is_null() || row < side * 4 {
        return None;
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(data, row * side) };
    for y in 0..side {
        for x in 0..side {
            let texel = (y * GRAIN_TILE / side) * GRAIN_TILE + x * GRAIN_TILE / side;
            let pixel = y * row + x * 4;
            let a = alpha[texel];
            let rgb = if dark { a.saturating_sub(pivot) } else { 0 };
            pixels[pixel] = rgb;
            pixels[pixel + 1] = rgb;
            pixels[pixel + 2] = rgb;
            pixels[pixel + 3] = a;
        }
    }
    let image = CGBitmapContextCreateImage(Some(&context))?;
    let image: Retained<NSImage> = unsafe {
        msg_send![
            NSImage::alloc(),
            initWithCGImage: &*image,
            size: NSSize::new(points, points)
        ]
    };
    Some(NSColor::colorWithPatternImage(&image))
}

fn grain_alpha(texture: GrainTexture, seed: u32) -> Vec<u8> {
    match texture {
        GrainTexture::Film => film_grain(seed),
        texture => woven_grain(texture, seed),
    }
}

fn film_grain(seed: u32) -> Vec<u8> {
    let offset = seed.wrapping_sub(DEFAULT_GRAIN_SEED);
    let (shift_x, shift_y) = ((offset & 0xffff) as f32, (offset >> 16) as f32);
    let fract = |value: f32| value - value.floor();
    (0..GRAIN_TILE * GRAIN_TILE)
        .map(|index| {
            let x = (index % GRAIN_TILE) as f32 + shift_x;
            let y = (index / GRAIN_TILE) as f32 + shift_y;
            let (mut p0, mut p1, mut p2) =
                (fract(x * 0.1031), fract(y * 0.1031), fract(x * 0.1031));
            let d = p0 * (p1 + 33.33) + p1 * (p2 + 33.33) + p2 * (p0 + 33.33);
            p0 += d;
            p1 += d;
            p2 += d;
            ((1. - fract((p0 + p1) * p2)) * 255.)
                .round()
                .clamp(0., 255.) as u8
        })
        .collect()
}

fn woven_grain(texture: GrainTexture, seed: u32) -> Vec<u8> {
    const SIDE: i64 = GRAIN_TILE as i64;
    let mut state = if seed == 0 { DEFAULT_GRAIN_SEED } else { seed };
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state % 10_000) as f32 / 10_000.
    };
    let mut alpha = vec![0f32; GRAIN_TILE * GRAIN_TILE];
    let add = |alpha: &mut [f32], x: i64, y: i64, value: f32| {
        let index = (y.rem_euclid(SIDE) * SIDE + x.rem_euclid(SIDE)) as usize;
        alpha[index] = (alpha[index] + value).min(1.);
    };
    let (gain, floor) = match texture {
        GrainTexture::Sand => {
            for value in &mut alpha {
                *value = random() * 0.25;
            }
            for _ in 0..(SIDE * SIDE / 18) {
                let x = (random() * SIDE as f32) as i64;
                let y = (random() * SIDE as f32) as i64;
                let value = 0.5 + random() * 0.5;
                add(&mut alpha, x, y, value);
                add(&mut alpha, x + 1, y, value * 0.6);
                add(&mut alpha, x, y + 1, value * 0.6);
                add(&mut alpha, x + 1, y + 1, value * 0.4);
            }
            (0.937, 0.132)
        }
        GrainTexture::Denim => {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let twill = if (x + y) % 4 < 2 { 0.75 } else { 0.15 };
                    let weft = if y % 2 == 0 { 0.08 } else { 0. };
                    alpha[(y * SIDE + x) as usize] =
                        (twill * (0.6 + random() * 0.4) + weft).min(1.);
                }
            }
            (0.226, 0.068)
        }
        GrainTexture::Tweed => {
            for value in &mut alpha {
                *value = random() * 0.15;
            }
            for _ in 0..(SIDE * SIDE / 40) {
                let x = (random() * SIDE as f32) as i64;
                let y = (random() * SIDE as f32) as i64;
                let value = 0.4 + random() * 0.6;
                let horizontal = random() < 0.5;
                let run = 3 + (random() * 4.) as i64;
                for step in 0..run {
                    if horizontal {
                        add(&mut alpha, x + step, y, value);
                    } else {
                        add(&mut alpha, x, y + step, value);
                    }
                }
            }
            (0.23, 0.261)
        }
        GrainTexture::Grain | GrainTexture::Film => {
            for value in &mut alpha {
                let sample = random();
                *value = sample * sample;
            }
            (0.211, 0.)
        }
    };
    alpha
        .iter()
        .map(|value| ((floor + gain * value).clamp(0., 1.) * 255.) as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(first: ([f64; 2], [f64; 2]), second: ([f64; 2], [f64; 2])) -> bool {
        let values = |(start, end): ([f64; 2], [f64; 2])| [start[0], start[1], end[0], end[1]];
        values(first)
            .iter()
            .zip(values(second))
            .all(|(first, second)| (first - second).abs() < 1e-9)
    }

    #[test]
    fn only_the_dark_material_needs_an_opaque_backing_while_it_looks_inactive() {
        assert_eq!(
            inactive_backing(DARK_MATERIAL, true),
            Some(DARK_INACTIVE_FILL)
        );
        assert_eq!(DARK_INACTIVE_FILL.a, 1.);
        assert_eq!(inactive_backing(DARK_MATERIAL, false), None);
        assert_eq!(inactive_backing(LIGHT_MATERIAL, true), None);
        assert_eq!(inactive_backing(LIGHT_MATERIAL, false), None);
        assert_eq!(
            inactive_backing(NSVisualEffectMaterial::Sidebar.0, true),
            None
        );
        let follows = NSVisualEffectState::FollowsWindowActiveState;
        assert!(shows_inactive_look(follows, false));
        assert!(!shows_inactive_look(follows, true));
        assert!(shows_inactive_look(NSVisualEffectState::Inactive, true));
        assert!(!shows_inactive_look(NSVisualEffectState::Active, false));
    }

    #[test]
    fn an_unfocused_dark_backdrop_sits_on_an_opaque_backing() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let backing_shown = |backdrop: &Backdrop| {
            let layers = &backdrop.overlay.as_ref().unwrap().layers;
            let hidden: Bool = unsafe { msg_send![&*layers.backing, isHidden] };
            let bounds: NSRect = unsafe { msg_send![&*layers.backing, bounds] };
            assert_eq!(bounds.size, frame.size, "the backing fills the window");
            !hidden.as_bool()
        };
        let dark = BackdropLayerSpec::default();
        assert_eq!(dark.appearance, BackdropAppearance::Dark);
        let light = BackdropLayerSpec::treatment(BackdropAppearance::Light, gpui::rgba(0xb25b6b5c));
        let mut backdrop = Backdrop::new(&host);

        backdrop.update(
            &host,
            Some(&dark),
            &BackdropGradients::default(),
            2.,
            false,
            false,
        );
        assert!(backing_shown(&backdrop), "unfocused dark window");
        let layers = &backdrop.overlay.as_ref().unwrap().layers;
        let color: *const CGColor = unsafe { msg_send![&*layers.backing, backgroundColor] };
        assert!(!color.is_null());
        assert_eq!(
            unsafe { CGColor::alpha(Some(&*color)) },
            1.,
            "the backing is opaque"
        );

        backdrop.set_key(true);
        assert!(
            !backing_shown(&backdrop),
            "a key window shows its live blur"
        );
        backdrop.set_key(false);
        assert!(backing_shown(&backdrop), "resigning key brings it back");

        backdrop.set_keeps_key(true);
        backdrop.set_key(false);
        assert!(
            !backing_shown(&backdrop),
            "a window keeping its key look keeps its live blur"
        );
        backdrop.set_keeps_key(false);
        backdrop.set_key(false);
        assert!(backing_shown(&backdrop));

        backdrop.update(
            &host,
            Some(&light),
            &BackdropGradients::default(),
            2.,
            false,
            false,
        );
        assert!(
            !backing_shown(&backdrop),
            "the light material is already opaque while inactive"
        );
        backdrop.update(
            &host,
            Some(&dark),
            &BackdropGradients::default(),
            2.,
            false,
            false,
        );
        assert!(backing_shown(&backdrop));
        backdrop.remove();
    }

    fn backing_is_opaque_and_shown(backdrop: &Backdrop) -> bool {
        let layers = &backdrop.overlay.as_ref().unwrap().layers;
        unsafe {
            let hidden: Bool = msg_send![&*layers.backing, isHidden];
            let color: *const CGColor = msg_send![&*layers.backing, backgroundColor];
            !hidden.as_bool() && !color.is_null() && CGColor::alpha(Some(&*color)) == 1.
        }
    }

    #[test]
    fn split_panes_leave_the_divider_and_fall_back_when_fragmented() {
        let size = [200., 100.];
        let full = NSRect::new(NSPoint::new(0., 0.), NSSize::new(200., 100.));
        assert_eq!(
            blur_frames(size, &[[0., 0., 96., 100.], [104., 0., 96., 100.]]),
            [NSRect::new(NSPoint::new(96., 0.), NSSize::new(8., 100.))]
        );
        let holes = (0..8)
            .map(|i| [10. + 20. * f64::from(i), 0., 10., 100.])
            .collect::<Vec<_>>();
        assert_eq!(blur_frames(size, &holes[..7]).len(), MAX_BLURS);
        assert_eq!(blur_frames(size, &holes), [full]);
        assert!(blur_frames(size, &[[0., 0., 200., 100.]]).is_empty());
    }

    #[test]
    fn resizing_tracks_top_anchored_pages_until_the_next_scene() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let mut backdrop = Backdrop::new(&host);
        backdrop.set_holes(&host, vec![[200., 20., 580., 520.]], true);
        let shown = |backdrop: &Backdrop| {
            backdrop
                .blurs
                .iter()
                .filter(|blur| !blur.isHidden())
                .map(|blur| blur.frame())
                .collect::<Vec<_>>()
        };
        for (width, height) in [(900., 625.), (720., 555.), (800., 600.)] {
            host.setFrameSize(NSSize::new(width, height));
            backdrop.resize_blurs(host.bounds().size);
            assert_eq!(
                shown(&backdrop),
                blur_frames([width, height], &[[200., height - 580., 580., 520.]])
            );
        }
        backdrop.remove();
    }

    #[test]
    fn growing_a_covered_window_reuses_one_blur_until_layout_can_add_more() {
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(800., 600.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let mut backdrop = Backdrop::new(&host);
        backdrop.set_holes(&host, vec![[0., 0., 800., 600.]], true);
        assert!(backdrop.blurs[0].isHidden());
        host.setFrameSize(NSSize::new(880., 625.));
        backdrop.resize_blurs(host.bounds().size);
        assert_eq!(backdrop.blurs.len(), 1);
        assert!(!backdrop.blurs[0].isHidden());
        assert_eq!(backdrop.blurs[0].frame(), host.bounds());
        backdrop.set_holes(&host, vec![[0., 25., 800., 600.]], true);
        assert_eq!(backdrop.blurs.len(), 2);
        assert!(backdrop.blurs.iter().all(|blur| !blur.isHidden()));
        backdrop.remove();
    }

    #[test]
    fn backdrop_reuses_perimeter_blurs_and_skips_unchanged_layouts() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(200., 100.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let mut backdrop = Backdrop::new(&host);
        backdrop.update(
            &host,
            Some(&BackdropLayerSpec::default()),
            &BackdropGradients::default(),
            1.,
            true,
            false,
        );
        backdrop.set_keeps_key(true);
        let holes = vec![[10., 10., 180., 80.]];
        backdrop.set_holes(&host, holes.clone(), true);
        assert_eq!(backdrop.blurs.len(), 4);
        assert!(
            backdrop
                .blurs
                .iter()
                .all(|blur| !blur.isHidden() && blur.state() == NSVisualEffectState::Active)
        );
        assert_eq!(
            backdrop.views().map(ptr::from_ref).collect::<Vec<_>>(),
            host.subviews()
                .iter()
                .map(|view| Retained::as_ptr(&view))
                .collect::<Vec<_>>()
        );
        let storage = backdrop.holes.as_ptr();
        backdrop.set_holes(&host, holes.clone(), true);
        assert_eq!(storage, backdrop.holes.as_ptr());
        host.setFrameSize(NSSize::new(210., 100.));
        backdrop.set_holes(&host, holes, true);
        assert_eq!(backdrop.blurs[0].frame().size.width, 210.);
        backdrop.set_holes(&host, vec![[0., 0., 210., 100.]], true);
        assert!(backdrop.blurs.iter().all(|blur| blur.isHidden()));
        backdrop.set_holes(&host, vec![], true);
        assert_eq!(
            backdrop
                .blurs
                .iter()
                .filter(|blur| !blur.isHidden())
                .count(),
            1
        );
        backdrop.remove();
        assert_eq!(host.subviews().len(), 0);
    }

    unsafe fn first_stop(layer: &AnyObject) -> Vec<f64> {
        unsafe {
            let colors: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
                msg_send![layer, colors];
            let first = colors
                .and_then(|colors| colors.firstObject())
                .expect("a gradient stop");
            let color: *const CGColor = Retained::as_ptr(&first).cast();
            let color = color.as_ref().expect("a colour");
            let count = CGColor::number_of_components(Some(color));
            std::slice::from_raw_parts(CGColor::components(Some(color)), count).to_vec()
        }
    }

    #[test]
    fn every_swipe_frames_gradient_reaches_the_layer_while_the_spec_holds_still() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let mut backdrop = Backdrop::new(&host);
        let spec = BackdropLayerSpec::default();
        let mut last_red = f64::INFINITY;
        for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            let leading = gpui::Rgba {
                r: 1. - t,
                g: 0.2,
                b: t,
                a: 1.,
            };
            let gradients = BackdropGradients {
                base: Some(BackdropGradient::even(
                    &[leading, gpui::rgba(0x336699ff)],
                    [0., 0.],
                    [320., 180.],
                )),
                overlay: None,
                opacity: 1.,
            };
            backdrop.update(&host, Some(&spec), &gradients, 2., true, false);
            let overlay = backdrop.overlay.as_ref().expect("a themed overlay");
            let stop = unsafe { first_stop(&overlay.layers.gradient) };
            let (red, blue) = (stop[0], stop[2]);
            assert!(
                (red - f64::from(1. - t)).abs() < 0.01 && (blue - f64::from(t)).abs() < 0.01,
                "at {t} the gradient layer shows the frame's own first stop, got {stop:?}"
            );
            assert!(
                red < last_red,
                "at {t} the layer moved on from the last frame"
            );
            last_red = red;
        }
        backdrop.remove();
    }

    #[test]
    fn fullscreen_has_a_backing_before_a_theme_is_set() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let mut backdrop = Backdrop::new(&host);
        let gradients = BackdropGradients::default();
        backdrop.update(&host, None, &gradients, 2., true, true);
        assert!(backdrop.blurs[0].isHidden());
        assert!(backing_is_opaque_and_shown(&backdrop));
        backdrop.update(&host, None, &gradients, 2., true, false);
        assert!(!backdrop.blurs[0].isHidden());
        assert!(backdrop.overlay.is_none());
        backdrop.remove();
    }

    #[test]
    fn a_system_backdrop_takes_the_backing_its_window_appearance_needs() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let system =
            BackdropLayerSpec::treatment(BackdropAppearance::System, gpui::rgba(0x7f7f7f5c));
        let mut backdrop = Backdrop::new(&host);
        host.setAppearance(appearance(Some(BackdropAppearance::Dark)).as_deref());
        backdrop.update(
            &host,
            Some(&system),
            &BackdropGradients::default(),
            2.,
            false,
            false,
        );
        assert_eq!(backdrop.blurs[0].material().0, DARK_MATERIAL);
        assert!(
            backing_is_opaque_and_shown(&backdrop),
            "a system backdrop in a dark window shows the dark material's backing"
        );
        host.setAppearance(appearance(Some(BackdropAppearance::Light)).as_deref());
        backdrop.sync_backing(false);
        assert!(
            !backing_is_opaque_and_shown(&backdrop),
            "the same backdrop in a light window shows the opaque light material"
        );
        host.setAppearance(appearance(Some(BackdropAppearance::Dark)).as_deref());
        backdrop.sync_backing(false);
        assert!(backing_is_opaque_and_shown(&backdrop));
        backdrop.remove();
    }

    #[test]
    fn an_inactive_opacity_fades_the_theme_but_never_the_backing() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let faded = BackdropLayerSpec {
            inactive_opacity: 0.5,
            ..BackdropLayerSpec::default()
        };
        let mut backdrop = Backdrop::new(&host);
        backdrop.update(
            &host,
            Some(&faded),
            &BackdropGradients::default(),
            2.,
            false,
            false,
        );
        let layers = &backdrop.overlay.as_ref().unwrap().layers;
        unsafe {
            let content: f32 = msg_send![&*layers.content, opacity];
            assert_eq!(content, 0.5, "the theme layers fade while inactive");
            let backing: f32 = msg_send![&*layers.backing, opacity];
            assert_eq!(backing, 1.);
            let parent: *mut AnyObject = msg_send![&*layers.backing, superlayer];
            let root: Retained<AnyObject> = msg_send![&*layers.view, layer];
            assert_eq!(parent, Retained::as_ptr(&root).cast_mut());
        }
        assert_eq!(
            layers.view.alphaValue(),
            1.,
            "the stack's view stays opaque"
        );
        assert!(backing_is_opaque_and_shown(&backdrop));
        backdrop.set_key(true);
        let layers = &backdrop.overlay.as_ref().unwrap().layers;
        let content: f32 = unsafe { msg_send![&*layers.content, opacity] };
        assert_eq!(content, 1.);
        assert!(!backing_is_opaque_and_shown(&backdrop));
        backdrop.remove();
    }

    #[test]
    fn theme_gradients_share_one_group_layer_and_its_opacity() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(200., 100.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let blur: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        host.addSubview(&blur);
        let mut overlay = Overlay::new(&host, &blur);
        overlay.gradients = BackdropGradients::arc(
            135.,
            &[
                gpui::rgba(0xff0000ff),
                gpui::rgba(0x00ff00ff),
                gpui::rgba(0x0000ffff),
            ],
            [200., 100.],
        )
        .opacity(0.65);
        overlay.apply(Some(BackdropLayerSpec::default()), frame.size, 2., true);
        unsafe {
            for layer in [&overlay.layers.gradient, &overlay.layers.overlay_gradient] {
                let parent: *mut AnyObject = msg_send![&**layer, superlayer];
                assert_eq!(
                    parent,
                    Retained::as_ptr(&overlay.layers.gradient_group).cast_mut()
                );
                let opacity: f32 = msg_send![&**layer, opacity];
                assert_eq!(opacity, 1.);
            }
            let opacity: f32 = msg_send![&*overlay.layers.gradient_group, opacity];
            assert_eq!(opacity, 0.65);
            let root: Retained<AnyObject> = msg_send![&*overlay.layers.view, layer];
            let sublayers: Retained<objc2_foundation::NSArray<AnyObject>> =
                msg_send![&*root, sublayers];
            let order: Vec<*const AnyObject> = sublayers
                .iter()
                .map(|layer| Retained::as_ptr(&layer))
                .collect();
            assert_eq!(
                order,
                [
                    Retained::as_ptr(&overlay.layers.backing),
                    Retained::as_ptr(&overlay.layers.content),
                ]
            );
            let content: Retained<objc2_foundation::NSArray<AnyObject>> =
                msg_send![&*overlay.layers.content, sublayers];
            let content: Vec<*const AnyObject> = content
                .iter()
                .map(|layer| Retained::as_ptr(&layer))
                .collect();
            assert_eq!(
                content,
                [
                    Retained::as_ptr(&overlay.layers.base),
                    Retained::as_ptr(&overlay.layers.gradient_group),
                    Retained::as_ptr(&overlay.layers.grain),
                ]
            );
        }
        overlay.gradients = BackdropGradients::default();
        overlay.apply(Some(BackdropLayerSpec::default()), frame.size, 2., true);
        let opacity: f32 = unsafe { msg_send![&*overlay.layers.gradient_group, opacity] };
        assert_eq!(opacity, 1.);
    }

    unsafe fn describe_layer(layer: &AnyObject) -> String {
        unsafe {
            let frame: NSRect = msg_send![layer, frame];
            let opacity: f32 = msg_send![layer, opacity];
            let hidden: Bool = msg_send![layer, isHidden];
            let color: *const CGColor = msg_send![layer, backgroundColor];
            let mut text = format!(
                "frame={:?} opacity={opacity} hidden={} color={}",
                (
                    frame.origin.x,
                    frame.origin.y,
                    frame.size.width,
                    frame.size.height
                ),
                hidden.as_bool(),
                describe_color(color),
            );
            let responds: Bool = msg_send![layer, respondsToSelector: objc2::sel!(colors)];
            if responds.as_bool() {
                let colors: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
                    msg_send![layer, colors];
                let locations: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
                    msg_send![layer, locations];
                let start: NSPoint = msg_send![layer, startPoint];
                let end: NSPoint = msg_send![layer, endPoint];
                for color in colors.iter().flat_map(|colors| colors.iter()) {
                    let color: *const AnyObject = Retained::as_ptr(&color);
                    text += &format!(" stop={}", describe_color(color.cast()));
                }
                for location in locations.iter().flat_map(|locations| locations.iter()) {
                    let value: f64 = msg_send![&*location, doubleValue];
                    text += &format!(" at={value}");
                }
                text += &format!(" from={:?} to={:?}", (start.x, start.y), (end.x, end.y));
            }
            text
        }
    }

    unsafe fn describe_color(color: *const CGColor) -> String {
        let Some(color) = (unsafe { color.as_ref() }) else {
            return "none".into();
        };
        let count = CGColor::number_of_components(Some(color));
        let components = CGColor::components(Some(color));
        if components.is_null() {
            return format!("pattern/{count}");
        }
        let values = unsafe { std::slice::from_raw_parts(components, count) };
        format!("{values:?}")
    }

    fn describe_overlay(overlay: &Overlay) -> String {
        unsafe {
            let opacity: f32 = msg_send![&*overlay.layers.content, opacity];
            let mut text = format!("alpha={opacity}\n");
            for layer in [
                &overlay.layers.base,
                &overlay.layers.gradient_group,
                &overlay.layers.gradient,
                &overlay.layers.overlay_gradient,
                &overlay.layers.grain,
            ] {
                text += &describe_layer(layer);
                text.push('\n');
            }
            text
        }
    }

    #[test]
    fn window_backdrop_layers_keep_their_output() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let blur: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        host.addSubview(&blur);
        let plain = BackdropLayerSpec::default();
        let textured = BackdropLayerSpec {
            grain_intensity: 0.4,
            grain_seed: 7,
            grain_texture: GrainTexture::Tweed,
            display_p3: false,
            inactive_opacity: 0.5,
            gradient_angle: 135.,
            ..BackdropLayerSpec::treatment(BackdropAppearance::Light, gpui::rgba(0xb25b6b5c))
        };
        let gradients = BackdropGradients::arc(
            200.,
            &[
                gpui::rgba(0xff0000ff),
                gpui::rgba(0x00ff0080),
                gpui::rgba(0x0000ffff),
            ],
            [320., 180.],
        )
        .opacity(0.65);
        let mut overlay = Overlay::new(&host, &blur);
        let mut output = String::new();
        for (spec, gradients, size, is_key) in [
            (plain, BackdropGradients::default(), frame.size, true),
            (textured, BackdropGradients::default(), frame.size, false),
            (textured, gradients, NSSize::new(640., 90.), true),
            (plain, gradients, frame.size, false),
            (plain, BackdropGradients::default(), frame.size, true),
        ] {
            overlay.gradients = gradients;
            overlay.apply(Some(spec), size, 2., is_key);
            output += &describe_overlay(&overlay);
        }
        assert_eq!(
            checksum(output.as_bytes()),
            3_169_252_038_952_092_685,
            "{output}"
        );
    }

    #[test]
    fn an_unchanged_size_and_gradient_write_no_layer_frames_or_stops() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let blur: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        host.addSubview(&blur);
        let spec = BackdropLayerSpec::treatment(BackdropAppearance::Light, gpui::rgba(0xb25b6b5c));
        let stops = [gpui::rgba(0xff0000ff), gpui::rgba(0x0000ffff)];
        let mut overlay = Overlay::new(&host, &blur);
        overlay.gradients = BackdropGradients::arc(200., &stops, [320., 180.]);
        overlay.apply(Some(spec), frame.size, 2., true);
        let marker = NSRect::new(NSPoint::new(3., 4.), NSSize::new(5., 6.));
        let marked = NSPoint::new(0.25, 0.75);
        unsafe {
            let _: () = msg_send![&*overlay.layers.grain, setFrame: marker];
            let _: () = msg_send![&*overlay.layers.gradient, setStartPoint: marked];
        }
        let frame_of = |layer: &AnyObject| -> NSRect { unsafe { msg_send![layer, frame] } };
        let start_of = |layer: &AnyObject| -> NSPoint { unsafe { msg_send![layer, startPoint] } };

        overlay.gradients = overlay.gradients.opacity(0.5);
        overlay.apply(Some(spec), frame.size, 2., true);
        assert_eq!(frame_of(&overlay.layers.grain), marker);
        assert_eq!(start_of(&overlay.layers.gradient), marked);
        let group_opacity: f32 = unsafe { msg_send![&*overlay.layers.gradient_group, opacity] };
        assert_eq!(group_opacity, 0.5);

        overlay.apply(Some(spec), NSSize::new(640., 90.), 2., true);
        assert_eq!(frame_of(&overlay.layers.grain).size, NSSize::new(640., 90.));

        overlay.gradients = BackdropGradients::arc(90., &stops, [640., 90.]);
        overlay.apply(Some(spec), NSSize::new(640., 90.), 2., true);
        assert_ne!(start_of(&overlay.layers.gradient), marked);
    }

    #[test]
    fn a_backing_scale_change_at_the_same_size_rebuilds_the_grain() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let spec = BackdropLayerSpec {
            grain_intensity: 0.4,
            grain_texture: GrainTexture::Tweed,
            ..BackdropLayerSpec::default()
        };
        let mut backdrop = Backdrop::new(&host);
        backdrop.update(
            &host,
            Some(&spec),
            &BackdropGradients::default(),
            1.,
            true,
            false,
        );
        let grain = |backdrop: &Backdrop| {
            let layers = &backdrop.overlay.as_ref().unwrap().layers;
            let color: *const CGColor = unsafe { msg_send![&*layers.grain, backgroundColor] };
            (
                layers
                    .grain_key
                    .map(|(_, _, scale, _)| f64::from_bits(scale)),
                color,
            )
        };
        let (scale, at_1x) = grain(&backdrop);
        assert_eq!(scale, Some(1.));

        backdrop.relayout(frame.size, 1., true);
        assert_eq!(grain(&backdrop), (Some(1.), at_1x));

        backdrop.relayout(frame.size, 2., true);
        let (scale, at_2x) = grain(&backdrop);
        assert_eq!(scale, Some(2.));
        assert_ne!(at_2x, at_1x);
        backdrop.remove();
    }

    #[test]
    fn gradient_points_follow_css_angles_in_unit_space() {
        assert!(close(
            gradient_points(180., 300., 900.),
            ([0.5, 1.], [0.5, 0.])
        ));
        assert!(close(
            gradient_points(0., 300., 900.),
            ([0.5, 0.], [0.5, 1.])
        ));
        assert!(close(
            gradient_points(90., 300., 900.),
            ([0., 0.5], [1., 0.5])
        ));
        assert!(close(
            gradient_points(135., 400., 400.),
            ([0., 1.], [1., 0.])
        ));
        assert!(close(gradient_points(180., 0., 0.), ([0.5, 1.], [0.5, 0.])));
    }

    #[test]
    fn diagonal_gradients_reach_the_far_corners_of_wide_bounds() {
        let (start, end) = gradient_points(135., 800., 200.);
        let along = |point: [f64; 2]| {
            let (dx, dy) = (135f64.to_radians().sin(), 135f64.to_radians().cos());
            (point[0] - 0.5) * 800. * dx + (point[1] - 0.5) * 200. * dy
        };
        let top_left = along([0., 1.]);
        let bottom_right = along([1., 0.]);
        assert!((along(start) - top_left).abs() < 1e-9);
        assert!((along(end) - bottom_right).abs() < 1e-9);
    }

    #[test]
    fn film_grain_matches_the_shipping_texture_for_the_default_seed() {
        let alpha = grain_alpha(GrainTexture::Film, DEFAULT_GRAIN_SEED);
        assert_eq!(alpha.len(), GRAIN_TILE * GRAIN_TILE);
        assert_eq!(&alpha[..4], &[255, 26, 56, 147]);
        assert_ne!(alpha, grain_alpha(GrainTexture::Film, 7));
    }

    fn checksum(alpha: &[u8]) -> u64 {
        alpha.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn default_tiles_match_the_theme_grain_byte_for_byte() {
        let theme = [
            (GrainTexture::Grain, 0xdc94_3905_589e_af3d, 64.),
            (GrainTexture::Sand, 0x3d97_d8ac_4a24_fdd9, 64.),
            (GrainTexture::Denim, 0xccf9_2f28_21ea_abb6, 64.),
            (GrainTexture::Tweed, 0xd716_9350_ff1b_fcc1, 64.),
            (GrainTexture::Film, 0xdaff_7f3d_b39d_5c08, 128.),
        ];
        for (texture, sum, points) in theme {
            let alpha = grain_alpha(texture, DEFAULT_GRAIN_SEED);
            assert_eq!(alpha.len(), GRAIN_TILE * GRAIN_TILE);
            assert_eq!(checksum(&alpha), sum, "{texture:?}");
            assert_eq!(grain_points(texture), points, "{texture:?}");
        }
    }

    #[test]
    fn woven_textures_are_deterministic_and_distinct() {
        let textures = [
            GrainTexture::Grain,
            GrainTexture::Sand,
            GrainTexture::Denim,
            GrainTexture::Tweed,
        ];
        let tiles = textures.map(|texture| grain_alpha(texture, DEFAULT_GRAIN_SEED));
        for (texture, tile) in textures.iter().zip(&tiles) {
            assert_eq!(*tile, grain_alpha(*texture, DEFAULT_GRAIN_SEED));
            assert_ne!(*tile, grain_alpha(*texture, 42));
        }
        for (index, tile) in tiles.iter().enumerate() {
            for other in &tiles[index + 1..] {
                assert_ne!(tile, other);
            }
        }
        let floor = |tile: &[u8]| *tile.iter().min().unwrap_or(&0);
        assert!(floor(&tiles[2]) >= (0.068f32 * 255.) as u8);
        assert!(floor(&tiles[3]) >= (0.261f32 * 255.) as u8);
        assert_eq!(grain_alpha(GrainTexture::Grain, 0), tiles[0]);
    }

    fn render_grain_pixels(layer: &AnyObject, side: usize) -> Vec<u8> {
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB");
        let context = unsafe {
            CGBitmapContextCreate(
                ptr::null_mut(),
                side,
                side,
                8,
                side * 4,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .expect("bitmap context");
        unsafe {
            let _: () = msg_send![layer, renderInContext: &*context];
        }
        let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
        let row = CGBitmapContextGetBytesPerRow(Some(&context));
        let raw = unsafe { std::slice::from_raw_parts(data, row * side) };
        let mut pixels = Vec::with_capacity(side * side * 4);
        for y in 0..side {
            pixels.extend_from_slice(&raw[y * row..y * row + side * 4]);
        }
        pixels
    }

    #[test]
    fn dark_backdrop_rebuilds_grain_pattern_and_keeps_key_activates_blur() {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 180.));
        let host: Retained<NSView> =
            unsafe { msg_send![msg_send![class!(NSView), alloc], initWithFrame: frame] };
        let light = BackdropLayerSpec {
            grain_intensity: 0.8,
            grain_texture: GrainTexture::Grain,
            appearance: BackdropAppearance::Light,
            ..BackdropLayerSpec::default()
        };
        let dark = BackdropLayerSpec {
            appearance: BackdropAppearance::Dark,
            ..light
        };
        let mut backdrop = Backdrop::new(&host);
        backdrop.update(
            &host,
            Some(&light),
            &BackdropGradients::default(),
            2.,
            true,
            false,
        );
        let grain = |backdrop: &Backdrop| {
            let layers = &backdrop.overlay.as_ref().unwrap().layers;
            let color: *const CGColor = unsafe { msg_send![&*layers.grain, backgroundColor] };
            (layers.grain_key.map(|(_, _, _, is_dark)| is_dark), color)
        };
        let (is_dark, light_color) = grain(&backdrop);
        assert_eq!(is_dark, Some(false));
        assert!(!light_color.is_null());
        let light_pixels =
            render_grain_pixels(&backdrop.overlay.as_ref().unwrap().layers.grain, 64);
        assert!(
            light_pixels
                .chunks_exact(4)
                .all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0),
            "light grain paints pure black darkening"
        );
        assert!(
            light_pixels.chunks_exact(4).any(|px| px[3] > 0),
            "light grain carries non-zero alpha"
        );

        backdrop.update(
            &host,
            Some(&dark),
            &BackdropGradients::default(),
            2.,
            true,
            false,
        );
        let (is_dark, dark_color) = grain(&backdrop);
        assert_eq!(is_dark, Some(true));
        assert_ne!(dark_color, light_color);
        let dark_pixels = render_grain_pixels(&backdrop.overlay.as_ref().unwrap().layers.grain, 64);
        let max_rgb = dark_pixels
            .chunks_exact(4)
            .map(|px| px[0].max(px[1]).max(px[2]))
            .max()
            .unwrap_or(0);
        let min_rgb = dark_pixels
            .chunks_exact(4)
            .map(|px| px[0].min(px[1]).min(px[2]))
            .min()
            .unwrap_or(255);
        assert!(
            max_rgb >= 15 && min_rgb == 0,
            "dark grain paints luminous highlights over dark valleys: min={min_rgb} max={max_rgb}"
        );
        assert!(
            dark_pixels
                .chunks_exact(4)
                .all(|px| px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]),
            "dark grain pixels remain valid premultiplied RGBA"
        );

        backdrop.set_keeps_key(true);
        backdrop.set_keeps_key(true);
        assert_eq!(backdrop.blurs[0].state(), NSVisualEffectState::Active);
        backdrop.set_keeps_key(false);
        backdrop.set_keeps_key(false);
        assert_eq!(
            backdrop.blurs[0].state(),
            NSVisualEffectState::FollowsWindowActiveState
        );
        backdrop.remove();
    }

    #[test]
    fn configure_blur_skips_redundant_material_and_appearance_writes() {
        use objc2::{
            runtime::{ClassBuilder, Sel},
            sel,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};

        static APPEARANCE_WRITES: AtomicUsize = AtomicUsize::new(0);
        static MATERIAL_WRITES: AtomicUsize = AtomicUsize::new(0);

        extern "C" fn set_appearance(this: &AnyObject, _: Sel, value: *mut AnyObject) {
            APPEARANCE_WRITES.fetch_add(1, Ordering::SeqCst);
            unsafe {
                let _: () =
                    msg_send![super(this, class!(NSVisualEffectView)), setAppearance: value];
            }
        }

        extern "C" fn set_material(this: &AnyObject, _: Sel, value: NSVisualEffectMaterial) {
            MATERIAL_WRITES.fetch_add(1, Ordering::SeqCst);
            unsafe {
                let _: () = msg_send![super(this, class!(NSVisualEffectView)), setMaterial: value];
            }
        }

        let class = {
            static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
            *CLASS.get_or_init(|| {
                let name = c"GPUITestCountingBlurView";
                let Some(mut builder) = ClassBuilder::new(name, class!(NSVisualEffectView)) else {
                    return AnyClass::get(name).unwrap_or(class!(NSVisualEffectView));
                };
                unsafe {
                    builder.add_method(
                        sel!(setAppearance:),
                        set_appearance as extern "C" fn(_, Sel, *mut AnyObject),
                    );
                    builder.add_method(
                        sel!(setMaterial:),
                        set_material as extern "C" fn(_, Sel, NSVisualEffectMaterial),
                    );
                }
                builder.register()
            })
        };

        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(100., 100.));
        let blur: Retained<NSVisualEffectView> =
            unsafe { msg_send![msg_send![class, alloc], initWithFrame: frame] };
        let dark = BackdropLayerSpec::default();
        let light = BackdropLayerSpec::treatment(BackdropAppearance::Light, gpui::rgba(0xb25b6b5c));

        APPEARANCE_WRITES.store(0, Ordering::SeqCst);
        MATERIAL_WRITES.store(0, Ordering::SeqCst);
        configure_blur(&blur, Some(&dark));
        assert_eq!(APPEARANCE_WRITES.load(Ordering::SeqCst), 1);
        assert_eq!(MATERIAL_WRITES.load(Ordering::SeqCst), 1);

        configure_blur(&blur, Some(&dark));
        assert_eq!(
            APPEARANCE_WRITES.load(Ordering::SeqCst),
            1,
            "unchanged spec must not re-set appearance"
        );
        assert_eq!(
            MATERIAL_WRITES.load(Ordering::SeqCst),
            1,
            "unchanged spec must not re-set material"
        );

        configure_blur(&blur, Some(&light));
        assert_eq!(APPEARANCE_WRITES.load(Ordering::SeqCst), 2);
        assert_eq!(MATERIAL_WRITES.load(Ordering::SeqCst), 2);
    }
}
