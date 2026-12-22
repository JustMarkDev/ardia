//! GPUI's focus decides which view receives keyboard input: the window's first
//! responder is the native view whose handle GPUI has focused, and GPUI's own
//! view otherwise. The overrides here keep AppKit from moving it anywhere else,
//! except when the user clicks into a native view.
//!
//! A native view with keyboard input sees each key press first. GPUI is only
//! offered a key ahead of it for a pending or reserved binding, and otherwise
//! receives the keys that no view used, as AppKit passes them back up.

use super::{
    MacWindowState,
    composited_groups::{CompositedLayout, PreparedGroup, ShownSurfaces},
    convert_mouse_position, current_capslock, current_modifiers,
    gesture_forwarding::GestureMonitor,
    layout_writes::{self, Writer},
    liquid_glass::{GlassLayout, new_layer, set_layer_color, with_disabled_actions},
    traffic_lights::TrafficLightRequest,
    underlay::Underlay,
    visual_effect::EffectLayout,
    window_state_if_set, with_input_handler,
};
use crate::events::platform_input_from_native;
use gpui::{
    Bounds, DrawOrder, KeyDownEvent, ModifiersChangedEvent, NativeViewId, PaintNativeView, Pixels,
    PlatformInput, Point, Rgba, ScaledPixels, Scene, WindowBackgroundAppearance,
};
use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{NSColor, NSEventType, NSView, NSWindow, NSWindowOrderingMode, NSWorkspace};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_foundation::{NSComparisonResult, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use parking_lot::Mutex;
use std::{
    any::Any,
    cell::RefCell,
    ffi::c_void,
    ptr::{self, NonNull},
    rc::{Rc, Weak},
    sync::OnceLock,
};

mod first_responder;
mod mesh;
mod staging;
mod warp_sheet;

use first_responder::{
    FIRST_RESPONDER_REQUESTS, Responder, holder_of, input_target_for_focus, may_take_input,
    reclaims_before_key_down,
};

pub(super) use staging::{cancel_pending, try_adopt};

type HitTestCallback = Box<dyn FnMut(Point<Pixels>) -> Option<NativeViewId>>;
type NativeViewInputObserver = fn(Option<&NSView>, &AnyObject);
type NativeViewHidingObserver = fn(&NSView);

thread_local! {
    static NATIVE_VIEW_INPUT_OBSERVER: std::cell::Cell<Option<NativeViewInputObserver>> =
        const { std::cell::Cell::new(None) };
    static NATIVE_VIEW_HIDING_OBSERVER: std::cell::Cell<Option<NativeViewHidingObserver>> =
        const { std::cell::Cell::new(None) };
}

pub fn observe_native_view_input(observer: Option<NativeViewInputObserver>) {
    NATIVE_VIEW_INPUT_OBSERVER.set(observer);
}

pub fn observe_native_view_hiding(observer: Option<NativeViewHidingObserver>) {
    NATIVE_VIEW_HIDING_OBSERVER.set(observer);
}

pub(super) fn note_native_view_hiding(view: &NSView) {
    if let Some(observer) = NATIVE_VIEW_HIDING_OBSERVER.get() {
        observer(view);
    }
}

fn note_native_view_input(
    state: &Rc<Mutex<MacWindowState>>,
    id: Option<NativeViewId>,
    event: &AnyObject,
) {
    let Some(observer) = NATIVE_VIEW_INPUT_OBSERVER.get() else {
        return;
    };
    let view = id.and_then(|id| {
        state
            .lock()
            .native_views
            .shown(id)
            .map(|view| view.view.clone())
    });
    observer(view.as_deref(), event);
}

#[derive(Default)]
pub(super) struct NativeViews {
    views: Vec<AttachedView>,
    /// The view GPUI has focused, which is the one that should be first responder.
    focused: Option<NativeViewId>,
    /// The view a mouse-down event is being delivered to, which may take
    /// first responder even though GPUI has not focused it yet.
    clicked: Option<NativeViewId>,
    /// The view that was asked to take keyboard input and didn't. It isn't
    /// asked again until it takes keyboard input itself or GPUI's focus moves,
    /// and the GPUI view has keyboard input in its place.
    declined: Option<NativeViewId>,
    /// Set while first responder is being matched to GPUI's focus, so that
    /// the requests this makes don't each start matching it again.
    reconciling: bool,
    /// The mouse buttons, by number, whose presses went to a native view. GPUI
    /// was told of each press, and is owed its release.
    buttons_pressed_in_view: Vec<isize>,
    /// The keys, by key code, whose presses GPUI took ahead of a native view.
    /// Their releases are GPUI's too, and not the view's, which never saw them
    /// pressed.
    keys_taken_before_view: Vec<u16>,
    /// Whether the pointer is over a native view, which then sets the cursor.
    pointer_over_view: bool,
    /// Whether a scene has been drawn since the pointer was last looked for.
    /// What is under a pointer that isn't moving can change with any scene.
    drew_since_pointer_check: bool,
    /// Set while the window routes a key equivalent between a native view and
    /// GPUI itself, so the GPUI view doesn't also handle it.
    routing_key_equivalent: bool,
    /// Set while a key press is delivered to a native view, which can ask the
    /// window to perform the same key as an equivalent before it has decided
    /// whether to use it.
    delivering_key_down: bool,
    /// The key equivalent GPUI was already offered once no view performed it.
    /// AppKit delivers it again as a key press, which must not reach GPUI twice.
    passed_up_key_equivalent: Option<Retained<AnyObject>>,
    stacked: Vec<*const NSView>,
    promoted: Vec<NativeViewId>,
    last_material_order: Rc<[(MaterialUnit, [f64; 4])]>,
    cached_layout: std::cell::Cell<Option<Layout>>,
    /// The color the window was last given behind its native views.
    pub(super) background: Option<Rgba>,
    pub(super) hit_test_callback: Option<HitTestCallback>,
    pub(super) focused_callback: Option<Box<dyn FnMut(NativeViewId)>>,
    pub(super) key_down_before_callback: Option<Box<dyn FnMut(KeyDownEvent) -> bool>>,
}

struct AttachedView {
    id: NativeViewId,
    view: Retained<NSView>,
    /// The view's superview, which clips it to its element's content mask.
    container: Retained<NSView>,
    /// Where the view was last placed, or `None` while it is hidden.
    placement: Option<Placement>,
    background: Option<Rgba>,
    /// Whether the last placement was applied while the view was outside its
    /// container, which leaves the view itself to be placed once it returns.
    placed_while_away: bool,
    warming: bool,
    corner_radii: [f64; 4],
    corners: CornerShape,
    responder: Option<*const AnyObject>,
    warp: WarpState,
    /// Keeps gestures over attached views reaching GPUI while any view is attached.
    _gesture_monitor: Option<Rc<GestureMonitor>>,
}

#[derive(Default)]
struct WarpState {
    wanted: Option<gpui::NativeViewWarp>,
    dirty: bool,
    shown: bool,
    image: Option<usize>,
}

enum WarpJob {
    Keep,
    Apply(gpui::NativeViewWarp, bool),
    Clear,
}

pub(super) fn warp_available() -> bool {
    mesh::available()
}

pub(super) fn set_warp(
    window_state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    warp: Option<gpui::NativeViewWarp>,
) {
    let mut lock = window_state.lock();
    if let Some(attached) = lock
        .native_views
        .views
        .iter_mut()
        .find(|attached| attached.id == id)
        && attached.warp.wanted != warp
    {
        attached.warp.wanted = warp;
        attached.warp.dirty = true;
    }
}

fn page_space(placement: &Placement, top_down: bool) -> warp_sheet::LayerSpace {
    let [container_x, container_y, _, _] = placement.container;
    let [view_x, view_y, view_width, view_height] = placement.view;
    warp_sheet::LayerSpace {
        origin: [container_x + view_x, container_y + view_y],
        size: [view_width, view_height],
        top_down,
    }
}

fn warp_vertices(
    placement: &Placement,
    warp: &gpui::NativeViewWarp,
    gpui_frame: [f64; 4],
    top_down: bool,
) -> Vec<mesh::MeshVertex> {
    warp_sheet::grid_vertices(
        &page_space(placement, top_down),
        gpui_frame,
        &warp.to,
        warp.rows,
        warp.columns,
    )
}

fn layer_is_top_down(view: &NSView) -> bool {
    let flipped = view.isFlipped();
    let Some(child) = view.subviews().firstObject() else {
        return flipped;
    };
    let child_layer: *mut AnyObject = unsafe { msg_send![&*child, layer] };
    if child_layer.is_null() {
        return flipped;
    }
    let layer_frame: NSRect = unsafe { msg_send![child_layer, frame] };
    let frame = child.frame();
    let height = view.bounds().size.height;
    let as_view = (layer_frame.origin.y - frame.origin.y).abs();
    let as_flipped = (layer_frame.origin.y - (height - frame.origin.y - frame.size.height)).abs();
    if as_view <= as_flipped {
        flipped
    } else {
        !flipped
    }
}

fn clear_view_warp(view: &NSView) {
    let layer: *mut AnyObject = unsafe { msg_send![view, layer] };
    let container = unsafe { view.superview() };
    with_disabled_actions(|| {
        mesh::clear(layer);
        if let Some(container) = container {
            warp_sheet::remove(unsafe { msg_send![&*container, layer] });
        }
    });
    if view.alphaValue() != 1. {
        view.setAlphaValue(1.);
    }
}

fn apply_warp_job(
    view: &NSView,
    container: &NSView,
    placement: &Placement,
    job: WarpJob,
    gpui_frame: [f64; 4],
) {
    match job {
        WarpJob::Keep => {}
        WarpJob::Apply(..) if !is_in_container(view, container) => {}
        WarpJob::Clear => {
            clear_view_warp(view);
            with_disabled_actions(|| warp_sheet::remove(unsafe { msg_send![container, layer] }));
        }
        WarpJob::Apply(warp, image_changed) => {
            let layer: *mut AnyObject = unsafe { msg_send![view, layer] };
            let vertices = warp_vertices(placement, &warp, gpui_frame, layer_is_top_down(view));
            let container_layer: *mut AnyObject = unsafe { msg_send![container, layer] };
            let alpha = f64::from(warp.opacity).clamp(0., 1.);
            with_disabled_actions(|| {
                match warp.underlay.as_ref() {
                    Some(underlay) => warp_sheet::place(
                        container_layer,
                        warp_sheet::SheetUnderlay {
                            underlay,
                            container: warp_sheet::LayerSpace {
                                origin: [placement.container[0], placement.container[1]],
                                size: placement.bounds,
                                top_down: layer_is_top_down(container),
                            },
                            gpui_frame,
                            rows: warp.rows,
                            columns: warp.columns,
                            opacity: alpha,
                            image_changed,
                        },
                    ),
                    None => warp_sheet::remove(container_layer),
                }
                mesh::apply(layer, &vertices, warp.rows, warp.columns)
            });
            if view.alphaValue() != alpha {
                view.setAlphaValue(alpha);
            }
        }
    }
}

/// Where a native view is shown, as `[x, y, width, height]` frames in points.
///
/// A scaled view is scaled through its container's bounds, along each axis,
/// which AppKit accounts for when it converts points and hit-tests, so the
/// view keeps its frame and lays nothing out again as the scale changes.
/// GPUI never turns a native view, so the container's frame is always where
/// GPUI hit-tests the view and where the renderer erases for it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    /// The visible part of the view, in the window's content view.
    container: [f64; 4],
    /// The size of the container's bounds: its frame's size, divided by the
    /// view's scale along each axis.
    bounds: [f64; 2],
    /// The whole view, in its container's bounds.
    view: [f64; 4],
    /// The container's alpha value.
    alpha: f64,
    layer: Option<LayerScale>,
    round_visible_clip: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LayerScale {
    scale: [f64; 2],
    center: [f64; 2],
    clip: [f64; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct LayerTransform([f64; 16]);

impl LayerTransform {
    const IDENTITY: Self = Self([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]);

    fn scaled_about(scale: [f64; 2], center: [f64; 2], anchor: [f64; 2]) -> Self {
        let [sx, sy] = scale;
        let shift = |axis: usize, s: f64| (1. - s) * center[axis] - anchor[axis] + s * anchor[axis];
        let mut matrix = Self::IDENTITY.0;
        matrix[0] = sx;
        matrix[5] = sy;
        matrix[12] = shift(0, sx);
        matrix[13] = shift(1, sy);
        Self(matrix)
    }
}

// SAFETY: The layout matches `CATransform3D`, sixteen `CGFloat`s.
unsafe impl objc2::Encode for LayerTransform {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CATransform3D", &[f64::ENCODING; 16]);
}

impl Placement {
    const HIDDEN: Self = Self {
        container: [0.; 4],
        bounds: [0.; 2],
        view: [0.; 4],
        alpha: 0.,
        layer: None,
        round_visible_clip: false,
    };

    fn warped(
        native_view: &PaintNativeView,
        stage: Bounds<Pixels>,
        scale_factor: f64,
        gpui_frame: [f64; 4],
    ) -> Option<Self> {
        if !scale_factor.is_finite()
            || scale_factor <= 0.
            || !gpui_frame.iter().all(|value| value.is_finite())
        {
            return None;
        }
        let [gpui_x, gpui_y, _, gpui_height] = gpui_frame;
        let stage = [
            f64::from(f32::from(stage.origin.x)),
            f64::from(f32::from(stage.origin.y)),
            f64::from(f32::from(stage.size.width)),
            f64::from(f32::from(stage.size.height)),
        ];
        let container = [
            gpui_x + stage[0],
            gpui_y + gpui_height - stage[1] - stage[3],
            stage[2],
            stage[3],
        ];
        let to_points = |value: ScaledPixels| f64::from(value) / scale_factor;
        let bounds = native_view.bounds;
        let height = to_points(bounds.size.height);
        let view = [
            gpui_x + to_points(bounds.origin.x) - container[0],
            gpui_y + gpui_height - to_points(bounds.origin.y) - height - container[1],
            to_points(bounds.size.width),
            height,
        ];
        if !container
            .iter()
            .chain(view.iter())
            .all(|value| value.is_finite())
            || container[2] <= 0.
            || container[3] <= 0.
            || view[2] <= 0.
            || view[3] <= 0.
        {
            return None;
        }
        Some(Self {
            container,
            bounds: [container[2], container[3]],
            view,
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        })
    }

    /// Places a view with the bounds and clip of `native_view`, both in
    /// device pixels from the top left of the GPUI view, whose frame is
    /// `gpui_frame`. Returns `None` if the clip leaves none of the view visible.
    fn new(native_view: &PaintNativeView, scale_factor: f64, gpui_frame: [f64; 4]) -> Option<Self> {
        if !scale_factor.is_finite()
            || scale_factor <= 0.
            || !gpui_frame.iter().all(|value| value.is_finite())
        {
            return None;
        }
        let bounds = native_view.bounds;
        let visible = bounds.intersect(&native_view.content_mask.bounds);
        if visible.is_empty() {
            return None;
        }
        let to_points = |value: ScaledPixels| f64::from(value) / scale_factor;
        let to_frame = |bounds: Bounds<ScaledPixels>| {
            let [gpui_x, gpui_y, _, gpui_height] = gpui_frame;
            let height = to_points(bounds.size.height);
            [
                gpui_x + to_points(bounds.origin.x),
                gpui_y + gpui_height - to_points(bounds.origin.y) - height,
                to_points(bounds.size.width),
                height,
            ]
        };
        let container = to_frame(visible);
        let [x, y, width, height] = to_frame(bounds);
        if !container.iter().all(|value| value.is_finite())
            || container[2] <= 0.
            || container[3] <= 0.
            || ![x, y, width, height].iter().all(|value| value.is_finite())
            || width < 0.
            || height < 0.
        {
            return None;
        }
        let alpha = f64::from(native_view.opacity).clamp(0., 1.);
        let alpha = if alpha.is_nan() { 1. } else { alpha };
        if !native_view.is_transformed() {
            let view = [x - container[0], y - container[1], width, height];
            if !view.iter().all(|value| value.is_finite()) {
                return None;
            }
            return Some(Self {
                container,
                bounds: [container[2], container[3]],
                view,
                alpha,
                layer: None,
                round_visible_clip: native_view.round_visible_clip,
            });
        }
        let positive_or_one = |scale: f32| {
            let scale = f64::from(scale);
            if scale.is_finite() && scale > 0. {
                scale
            } else {
                1.
            }
        };
        let scales = native_view.scales();
        let (scale_x, scale_y) = (positive_or_one(scales.x), positive_or_one(scales.y));
        let layout = native_view.layout_size;
        let (layout_width, layout_height) = (to_points(layout.width), to_points(layout.height));
        let center = [
            x + width / 2. - container[0],
            y + height / 2. - container[1],
        ];
        if native_view.scales_by_layer && scale_x == scale_y {
            let center_x = x + width / 2.;
            let center_y = y + height / 2.;
            let unscaled_x = center_x - layout_width / 2.;
            let unscaled_y = center_y - layout_height / 2.;
            let left = container[0].min(unscaled_x);
            let bottom = container[1].min(unscaled_y);
            let right = (container[0] + container[2]).max(unscaled_x + layout_width);
            let top = (container[1] + container[3]).max(unscaled_y + layout_height);
            let full = [left, bottom, right - left, top - bottom];
            let local_center = [center_x - left, center_y - bottom];
            let view = [
                unscaled_x - left,
                unscaled_y - bottom,
                layout_width,
                layout_height,
            ];
            let clip = if visible == bounds {
                view
            } else {
                [
                    local_center[0] + (container[0] - center_x) / scale_x,
                    local_center[1] + (container[1] - center_y) / scale_y,
                    container[2] / scale_x,
                    container[3] / scale_y,
                ]
            };
            if !full.iter().all(|value| value.is_finite())
                || full[2] <= 0.
                || full[3] <= 0.
                || !local_center.iter().all(|value| value.is_finite())
                || !view.iter().all(|value| value.is_finite())
                || view[2] < 0.
                || view[3] < 0.
                || !clip.iter().all(|value| value.is_finite())
                || clip[2] < 0.
                || clip[3] < 0.
            {
                return None;
            }
            return Some(Self {
                container: full,
                bounds: [full[2], full[3]],
                view,
                alpha,
                layer: Some(LayerScale {
                    scale: [scale_x, scale_y],
                    center: local_center,
                    clip,
                }),
                round_visible_clip: false,
            });
        }
        let bounds = [container[2] / scale_x, container[3] / scale_y];
        let view = [
            center[0] / scale_x - layout_width / 2.,
            center[1] / scale_y - layout_height / 2.,
            layout_width,
            layout_height,
        ];
        if !bounds.iter().all(|value| value.is_finite())
            || bounds[0] <= 0.
            || bounds[1] <= 0.
            || !view.iter().all(|value| value.is_finite())
            || view[2] < 0.
            || view[3] < 0.
        {
            return None;
        }
        Some(Self {
            container,
            bounds,
            view,
            alpha,
            layer: None,
            round_visible_clip: false,
        })
    }

    fn clip_rect(&self) -> [f64; 4] {
        self.layer
            .map_or([0., 0., self.bounds[0], self.bounds[1]], |layer| layer.clip)
    }

    fn mask_view(&self) -> [f64; 4] {
        if self.round_visible_clip {
            self.clip_rect()
        } else {
            self.view
        }
    }

    fn mask_radii(&self, radii: [f64; 4]) -> [f64; 4] {
        radii
    }

    /// Scales the container's bounds and fades it, or resets both to exactly
    /// none.
    fn transform_container(&self, container: &NSView, had_transform: bool) {
        let [width, height] = self.bounds;
        let bounds = container.bounds();
        if bounds.size.width != width || bounds.size.height != height {
            container.setBoundsSize(NSSize::new(width, height));
        }
        if bounds.origin.x != 0. || bounds.origin.y != 0. {
            container.setBoundsOrigin(NSPoint::new(0., 0.));
        }
        if container.alphaValue() != self.alpha {
            container.setAlphaValue(self.alpha);
        }
        if had_transform || self.layer.is_some() {
            self.transform_sublayers(container);
        }
    }

    fn transform_sublayers(&self, container: &NSView) {
        if self.layer.is_some() {
            container.setWantsLayer(true);
        }
        // SAFETY: The container is live and only touched on the main thread.
        let layer: *mut AnyObject = unsafe { msg_send![container, layer] };
        if layer.is_null() {
            return;
        }
        let wanted = match self.layer {
            Some(scale) => {
                let bounds: NSRect = unsafe { msg_send![layer, bounds] };
                let anchor: NSPoint = unsafe { msg_send![layer, anchorPoint] };
                LayerTransform::scaled_about(
                    scale.scale,
                    scale.center,
                    [
                        bounds.origin.x + anchor.x * bounds.size.width,
                        bounds.origin.y + anchor.y * bounds.size.height,
                    ],
                )
            }
            None => LayerTransform::IDENTITY,
        };
        let current: LayerTransform = unsafe { msg_send![layer, sublayerTransform] };
        if current != wanted {
            with_disabled_actions(|| unsafe {
                let _: () = msg_send![layer, setSublayerTransform: wanted];
            });
        }
    }
}

impl NativeViews {
    pub(super) fn detach_all(&mut self) -> Vec<Retained<NSView>> {
        self.focused = None;
        self.stacked.clear();
        self.promoted.clear();
        self.views
            .drain(..)
            .map(|attached| attached.container)
            .collect()
    }

    /// The view with `id` if it is on screen in this window, which is where
    /// input and focus can reach it.
    fn shown(&self, id: NativeViewId) -> Option<&AttachedView> {
        self.views
            .iter()
            .find(|attached| attached.id == id && attached.is_reachable())
    }

    fn keep_responder(&mut self, id: NativeViewId, responder: *mut AnyObject) {
        if let Some(attached) = self.views.iter_mut().find(|attached| attached.id == id) {
            attached.responder = (!responder.is_null()).then_some(responder.cast_const());
        }
    }

    fn forget_kept_responder(&mut self, id: NativeViewId, declined: *mut AnyObject) -> bool {
        let Some(attached) = self.views.iter_mut().find(|attached| attached.id == id) else {
            return false;
        };
        let kept = attached.responder == Some(declined.cast_const());
        if kept {
            attached.responder = None;
        }
        kept
    }

    fn input_responder(&self, id: NativeViewId) -> Option<Retained<NSView>> {
        let attached = self.shown(id)?;
        let kept = attached
            .responder
            .and_then(|responder| live_subview(&attached.view, responder))
            .filter(|responder| {
                let field_editor: bool =
                    unsafe { msg_send![&**responder, isKindOfClass: class!(NSText)] };
                !field_editor
            });
        Some(kept.unwrap_or_else(|| attached.view.clone()))
    }

    fn input_move_for_focus(&self, current: InputHolder) -> Option<InputMove> {
        match input_target_for_focus(self.focused(), current)? {
            InputTarget::NativeView(id) => self.input_responder(id).map(InputMove::ToView),
            InputTarget::GpuiView => Some(InputMove::ToGpuiView),
        }
    }

    fn note_input_request(
        &mut self,
        requested: NativeViewId,
        responder: *mut AnyObject,
        now: *mut AnyObject,
    ) -> bool {
        let took_input = self.containing(now) == Some(requested);
        if !took_input {
            if !self.forget_kept_responder(requested, responder) {
                self.declined = Some(requested);
            }
        } else {
            self.keep_responder(requested, now);
            if self.declined == Some(requested) {
                self.declined = None;
            }
        }
        took_input
    }

    fn focused(&self) -> Option<FocusedNativeView> {
        self.focused.map(|id| FocusedNativeView {
            id,
            shown: self.shown(id).is_some(),
            declined: self.declined == Some(id),
        })
    }

    fn is_showing_any(&self) -> bool {
        self.views.iter().any(AttachedView::is_reachable)
    }

    fn note_button_pressed_in_view(&mut self, button: isize) {
        if !self.buttons_pressed_in_view.contains(&button) {
            self.buttons_pressed_in_view.push(button);
        }
    }

    /// Returns whether GPUI is owed the release of `button`, which settles it.
    fn take_button_pressed_in_view(&mut self, button: isize) -> bool {
        let count = self.buttons_pressed_in_view.len();
        self.buttons_pressed_in_view
            .retain(|pressed| *pressed != button);
        self.buttons_pressed_in_view.len() != count
    }

    /// What `responder` is to the window whose own view is `gpui_view`.
    fn holder(
        &self,
        responder: *mut AnyObject,
        native_window: *mut AnyObject,
        gpui_view: *mut AnyObject,
    ) -> InputHolder {
        holder_of(if responder.is_null() {
            Responder::Nothing
        } else if responder == native_window {
            Responder::Window
        } else if responder == gpui_view {
            Responder::GpuiView
        } else if let Some(id) = self.containing(responder) {
            Responder::InsideNativeView(id)
        } else if encloses_gpui_view(responder, gpui_view) {
            Responder::EnclosingGpuiView
        } else {
            Responder::Unrelated
        })
    }

    /// The attached view that contains `responder`, if it is a view inside one.
    ///
    /// Attached views are assumed not to contain one another, which holds
    /// unless the app moves one after attaching it.
    fn containing(&self, responder: *mut AnyObject) -> Option<NativeViewId> {
        if responder.is_null() {
            return None;
        }
        // SAFETY: `responder` is a live object AppKit passed as a responder, and the
        // attached views are retained.
        unsafe {
            let is_view: bool = msg_send![responder, isKindOfClass: class!(NSView)];
            if !is_view {
                return None;
            }
            self.views.iter().find_map(|attached| {
                let inside: bool = msg_send![responder, isDescendantOf: &*attached.view];
                inside.then_some(attached.id)
            })
        }
    }
}

fn encloses_gpui_view(responder: *mut AnyObject, gpui_view: *mut AnyObject) -> bool {
    if responder.is_null() || gpui_view.is_null() {
        return false;
    }
    unsafe {
        let is_view: bool = msg_send![responder, isKindOfClass: class!(NSView)];
        is_view && msg_send![gpui_view, isDescendantOf: responder]
    }
}

struct Attachment {
    window_state: Weak<Mutex<MacWindowState>>,
    id: NativeViewId,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        let Some(window_state) = self.window_state.upgrade() else {
            return;
        };
        let (attached, native_window, gpui_view, foreground_executor, closed) = {
            let mut lock = window_state.lock();
            let Some(index) = lock
                .native_views
                .views
                .iter()
                .position(|attached| attached.id == self.id)
            else {
                return;
            };
            if lock.native_views.focused == Some(self.id) {
                lock.native_views.focused = None;
            }
            lock.native_views.promoted.retain(|id| *id != self.id);
            let attached = lock.native_views.views.remove(index);
            (
                attached,
                lock.native_window,
                lock.native_view.as_ptr(),
                lock.foreground_executor.clone(),
                lock.closed.clone(),
            )
        };
        note_native_view_hiding(&attached.view);
        if attached.warp.shown {
            clear_view_warp(&attached.view);
        }
        if layout_writes::in_layout_or_display_callback() {
            let window = unsafe { Retained::retain(native_window.cast::<NSWindow>()) };
            let gpui_view = unsafe { Retained::retain(gpui_view.cast::<NSView>()) };
            foreground_executor
                .spawn(async move {
                    layout_writes::after_callbacks().await;
                    layout_writes::record_in_view(Writer::PageView, &attached.container);
                    unsafe {
                        if !closed.load(std::sync::atomic::Ordering::Acquire)
                            && is_in_container(&attached.view, &attached.container)
                            && let (Some(window), Some(gpui_view)) = (window, gpui_view)
                        {
                            give_up_first_responder(
                                Retained::as_ptr(&window).cast_mut().cast(),
                                Retained::as_ptr(&gpui_view).cast_mut().cast(),
                                &attached.view,
                            );
                        }
                        detach_view(&attached.container, &attached.view);
                    }
                })
                .detach();
            return;
        }
        layout_writes::record_in_view(Writer::PageView, &attached.container);
        unsafe {
            give_up_first_responder(native_window, gpui_view, &attached.view);
            detach_view(&attached.container, &attached.view);
        }
    }
}

fn mount_container(
    container: &NSView,
    gpui_view: *mut AnyObject,
    placeholders: &[Retained<NSView>],
    held_elsewhere: bool,
) {
    unsafe {
        if container.superview().is_some() {
            return;
        }
        let content_view: *mut AnyObject = msg_send![gpui_view, superview];
        if content_view.is_null() {
            return;
        }
        let _: () = msg_send![
            content_view,
            addSubview: container,
            positioned: NSWindowOrderingMode::Below,
            relativeTo: gpui_view
        ];
        if held_elsewhere {
            register_placeholders(placeholders, container.window().as_deref());
        }
    }
}

fn mount_attached_container(
    window_state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    placeholders: Vec<Retained<NSView>>,
    held_elsewhere: bool,
) {
    let (container, gpui_view) = {
        let lock = window_state.lock();
        let Some(attached) = lock
            .native_views
            .views
            .iter()
            .find(|attached| attached.id == id)
        else {
            return;
        };
        layout_writes::record_in_window(Writer::PageView, lock.native_window());
        (attached.container.clone(), lock.native_view.as_ptr())
    };
    mount_container(&container, gpui_view, &placeholders, held_elsewhere);
}

fn new_container() -> Retained<NSView> {
    let container: Retained<NSView> = unsafe { msg_send![container_class(), new] };
    unsafe {
        let _: () = msg_send![&*container, setClipsToBounds: true];
        let _: () = msg_send![&*container, setAutoresizesSubviews: Bool::NO];
    }
    CornerShape::Square.apply(&container);
    anchor_to_metal(&container, true);
    container
}

pub(super) unsafe fn attach(
    window_state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    view: NonNull<c_void>,
) -> Option<Box<dyn Any>> {
    let view = unsafe { Retained::retain(view.as_ptr().cast::<NSView>()) }?;
    if unsafe { view.superview() }.is_some_and(|parent| ptr::eq(parent.class(), container_class()))
    {
        return try_adopt(window_state, id, NonNull::from(&*view).cast())
            .ok()
            .flatten();
    }
    let placeholders = take_held_placeholders(&view);
    let held_elsewhere = !placeholders.is_empty() && unsafe { view.superview() }.is_some();
    let defer_mount = layout_writes::in_layout_or_display_callback();
    let gpui_view = {
        let lock = window_state.lock();
        if !defer_mount {
            layout_writes::record_in_window(Writer::PageView, lock.native_window());
        }
        lock.native_view.as_ptr()
    };
    let container = {
        let container = new_container();
        container.setHidden(true);
        if held_elsewhere {
            for placeholder in &placeholders {
                container.addSubview(placeholder);
            }
        } else {
            container.addSubview(&view);
            fit_render_widget_layers(&view);
        }
        if !defer_mount {
            mount_container(&container, gpui_view, &placeholders, held_elsewhere);
        }
        container
    };
    let attachment = register_attachment(window_state, id, view, container, false);
    if defer_mount {
        super::after_window_callbacks(window_state, move |state| {
            mount_attached_container(state, id, placeholders, held_elsewhere);
        });
    }
    Some(attachment)
}

fn register_attachment(
    window_state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    view: Retained<NSView>,
    container: Retained<NSView>,
    warming: bool,
) -> Box<dyn Any> {
    clear_view_warp(&view);
    let attached = AttachedView {
        id,
        view,
        container,
        placement: None,
        background: None,
        placed_while_away: false,
        warming,
        corner_radii: [0.; 4],
        corners: CornerShape::Square,
        responder: None,
        warp: WarpState::default(),
        _gesture_monitor: GestureMonitor::acquire(),
    };
    let mut lock = window_state.lock();
    lock.native_views.stacked.clear();
    lock.native_views.views.push(attached);
    Box::new(Attachment {
        window_state: Rc::downgrade(window_state),
        id,
    })
}

/// The class of the view each native view is put inside.
pub(crate) fn container_class() -> &'static AnyClass {
    static CONTAINER_CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CONTAINER_CLASS.get_or_init(|| {
        super::ensure_classes();
        let name = c"GPUINativeViewContainer";
        let Some(mut decl) = ClassBuilder::new(name, class!(NSView)) else {
            // Another copy of GPUI in this process has registered the class.
            return AnyClass::get(name).unwrap_or(class!(NSView));
        };
        // SAFETY: The function signature matches the selector's Objective-C signature.
        unsafe {
            decl.add_method(
                sel!(hitTest:),
                container_hit_test as extern "C" fn(_, Sel, NSPoint) -> *mut AnyObject,
            );
            decl.add_method(
                sel!(performKeyEquivalent:),
                container_perform_key_equivalent as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
            );
        }
        staging::register(&mut decl);
        decl.register()
    })
}

extern "C" fn container_hit_test(this: &NSView, _: Sel, point: NSPoint) -> *mut AnyObject {
    if !this.isHidden()
        && let Some(superview) = unsafe { this.superview() }
        && let Some(gpui_view) = superview
            .subviews()
            .iter()
            .take_while(|sibling| !ptr::eq(&**sibling, this))
            .find(|sibling| sibling.isKindOfClass(class!(GPUIView)))
        && let Some(state) = unsafe { window_state_if_set(&gpui_view) }
    {
        let position_in_window = superview.convertPoint_toView(point, None);
        let covers = state.try_lock().is_some_and(|lock| {
            lock.native_views.views.iter().any(|attached| {
                ptr::eq(&*attached.container, this) && attached.covers(position_in_window)
            })
        });
        if covers
            && let Some((container, view)) = native_hit_target(&state, position_in_window)
            && ptr::eq(&*container, this)
        {
            return hit_test_container(&container, &view, point);
        }
    }
    ptr::null_mut()
}

/// Keeps a key equivalent from the native view inside, which AppKit would
/// otherwise offer it whether or not the view has keyboard input. The window
/// offers key equivalents to the view that has keyboard input itself.
extern "C" fn container_perform_key_equivalent(_: &AnyObject, _: Sel, _: *mut AnyObject) -> Bool {
    Bool::NO
}

/// Shows the scene's native view background behind the window's content.
///
/// A view's frame change reaches the screen a frame or two before the scene
/// that moves its opening, so the opening briefly uncovers whatever is behind
/// the views. That is the window's background, which is given the color the
/// scene asks for. Presenting scenes in step with AppKit would close the gap,
/// but costs every frame of a window that shows a native view.
///
/// The color stays until a scene without native views is drawn. The last
/// view's opening is still on screen when the view goes, and would show the
/// window's own black through it if the color went with the view.
pub(super) fn update_background(state: &mut MacWindowState, scene: &Scene) {
    // The background of a transparent or blurred window is meant to show through.
    if state.background_appearance != WindowBackgroundAppearance::Opaque {
        return;
    }
    let background = scene
        .attached_native_views()
        .rev()
        .map(|native_view| Rgba::from(native_view.background))
        .find(|background| background.a > 0.);
    if state.native_views.background == background {
        return;
    }
    state.native_views.background = background;
    // SAFETY: The window is live for as long as its state.
    unsafe {
        let _: () = msg_send![
            state.native_window,
            setBackgroundColor: &*background_color(background)
        ];
    }
}

/// The background of an opaque window, which is black unless a native view asks for a color.
fn background_color(color: Option<Rgba>) -> Retained<NSColor> {
    let Rgba { r, g, b, .. } = color.unwrap_or_default();
    NSColor::colorWithSRGBRed_green_blue_alpha(r as f64, g as f64, b as f64, 1.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MaterialUnit {
    Glass(u64, u32, u32, u32),
    Effect(u64),
    Attached(NativeViewId),
}

fn rects_overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[2] > 0.
        && a[3] > 0.
        && b[2] > 0.
        && b[3] > 0.
        && a[0] < b[0] + b[2]
        && b[0] < a[0] + a[2]
        && a[1] < b[1] + b[3]
        && b[1] < a[1] + a[3]
}

fn has_overlapping_restack(
    previous: &[(MaterialUnit, [f64; 4])],
    current: &[(MaterialUnit, [f64; 4])],
) -> bool {
    if previous == current {
        return false;
    }
    for (idx_a, (unit_a, rect_a)) in current.iter().enumerate() {
        for (unit_b, rect_b) in &current[idx_a + 1..] {
            if !rects_overlap(*rect_a, *rect_b) {
                continue;
            }
            let prev_a = previous.iter().position(|(unit, _)| unit == unit_a);
            let prev_b = previous.iter().position(|(unit, _)| unit == unit_b);
            if let (Some(prev_a), Some(prev_b)) = (prev_a, prev_b)
                && prev_a > prev_b
            {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq)]
struct MaterialView {
    id: NativeViewId,
    order: DrawOrder,
    visible: Bounds<ScaledPixels>,
    covered: bool,
}

fn material_views(scene: &Scene) -> impl Iterator<Item = MaterialView> {
    scene.attached_native_views().map(|view| {
        let visible = view.bounds.intersect(&view.content_mask.bounds);
        MaterialView {
            id: view.id,
            order: view.order,
            visible,
            covered: has_overlay_above(scene, view.order, visible),
        }
    })
}

struct Materials {
    appearance: gpui::BackdropAppearance,
    backdrop: bool,
    glass: Vec<gpui::LiquidGlassRegion>,
    effects: Vec<gpui::VisualEffectRegion>,
    holes: Vec<(DrawOrder, Bounds<ScaledPixels>)>,
    backings: Vec<(u64, Rgba, Bounds<ScaledPixels>)>,
    views: Vec<MaterialView>,
    attachments: Vec<(NativeViewId, [f64; 4], bool)>,
}

fn glass_backings(scene: &Scene) -> impl Iterator<Item = (u64, Rgba, Bounds<ScaledPixels>)> {
    scene.liquid_glass_regions.iter().filter_map(|region| {
        let (color, bounds) = scene.glass_backing(region)?;
        Some((region.id, color, bounds))
    })
}

impl Materials {
    fn matches_scene(&self, scene: &Scene, appearance: gpui::BackdropAppearance) -> bool {
        self.appearance == appearance
            && self.glass == scene.liquid_glass_regions
            && self.effects == scene.visual_effect_regions
            && self.holes == scene.native_holes
            && self.backings.iter().copied().eq(glass_backings(scene))
            && self.views.iter().copied().eq(material_views(scene))
    }

    fn matches_views(
        &self,
        state: &MacWindowState,
        scene: &Scene,
        scale: f64,
        frame: [f64; 4],
    ) -> bool {
        self.backdrop == state.backdrop.is_some()
            && self.attachments.len() == state.native_views.views.len()
            && self
                .attachments
                .iter()
                .zip(&state.native_views.views)
                .all(|(key, attached)| {
                    if *key
                        != (
                            attached.id,
                            attached.corner_radii,
                            attached.is_in_container(),
                        )
                    {
                        return false;
                    }
                    let placement = scene
                        .attached_native_views()
                        .find(|view| view.id == attached.id)
                        .and_then(|view| Placement::new(view, scale, frame).map(|p| (view, p)));
                    let background = placement.and_then(|(view, _)| {
                        let color = Rgba::from(view.background);
                        (color.a > 0.).then_some(color)
                    });
                    !attached.needs_placement(placement.map(|(_, p)| p))
                        && attached.background == background
                })
    }
}

/// What a scene changes about the window's attached views.
#[derive(Default)]
pub(super) struct Layout {
    materials: Option<Materials>,
    material_order: std::cell::OnceCell<Rc<[(MaterialUnit, [f64; 4])]>>,
    placements: Vec<(NativeViewId, Option<Placement>, Option<Rgba>)>,
    shown: Vec<(DrawOrder, NativeViewId)>,
    shown_rects: Vec<(DrawOrder, NativeViewId, [f64; 4])>,
    backdrop_holes: Vec<[f64; 4]>,
    promoted: Vec<NativeViewId>,
    glass: GlassLayout,
    effects: EffectLayout,
    composited: CompositedLayout,
    surfaces: ShownSurfaces,
    reuse_surfaces: bool,
    has_groups: bool,
    scale_factor: f64,
    gpui_frame: [f64; 4],
    pub(super) deferred_gesture: Option<crate::DeferredGesture>,
    pub(super) deferred_input: Option<crate::DeferredInput>,
    pub(super) traffic_light: Option<TrafficLightRequest>,
    idle: bool,
}

impl Layout {
    fn material_order(&self) -> Rc<[(MaterialUnit, [f64; 4])]> {
        let mut entries = self
            .glass
            .order_entries()
            .into_iter()
            .map(|(order, id, alpha, run, partition, rect)| {
                (order, MaterialUnit::Glass(id, alpha, run, partition), rect)
            })
            .chain(
                self.effects
                    .order_entries()
                    .into_iter()
                    .map(|(order, id, rect)| (order, MaterialUnit::Effect(id), rect)),
            )
            .chain(
                self.shown_rects
                    .iter()
                    .map(|(order, id, rect)| (*order, MaterialUnit::Attached(*id), *rect)),
            )
            .collect::<Vec<_>>();
        entries.sort_by_key(|(order, ..)| *order);
        entries
            .into_iter()
            .map(|(_, unit, rect)| (unit, rect))
            .collect()
    }

    fn forget_placement(&mut self, id: NativeViewId) {
        self.placements.retain(|(placed, _, _)| *placed != id);
    }

    pub(super) fn set_traffic_light(&mut self, request: Option<TrafficLightRequest>) {
        self.traffic_light = request;
        if request.is_some() {
            self.idle = false;
        }
    }

    pub(super) fn changes_composited_groups(&self, state: &MacWindowState) -> bool {
        !self.reuse_surfaces && (!state.composited_groups.is_idle() || self.has_groups)
    }

    pub(super) fn changes_shown_materials(&self, state: &MacWindowState) -> bool {
        if self.promoted != state.native_views.promoted
            || state
                .backdrop
                .as_ref()
                .is_some_and(|backdrop| backdrop.holes_changed(&self.backdrop_holes))
            || !self.placements.is_empty()
            || self.traffic_light.is_some()
            || self.changes_composited_groups(state)
        {
            return true;
        }
        if self.idle {
            return false;
        }
        let glass = state
            .liquid_glass
            .as_ref()
            .is_some_and(|glass| glass.changes_shown(&self.glass));
        let effects = state
            .visual_effects
            .as_ref()
            .is_some_and(|effects| effects.changes_shown(&self.effects));
        glass
            || effects
            || has_overlapping_restack(
                &state.native_views.last_material_order,
                self.material_order.get_or_init(|| self.material_order()),
            )
    }

    pub(super) fn apply_composited(
        &mut self,
        state: &MacWindowState,
        scene: &Scene,
        composited: Vec<PreparedGroup>,
    ) {
        if self.reuse_surfaces {
            let shown = &state.composited_groups.surfaces.groups;
            if shown
                .iter()
                .map(|g| (g.group.key, g.pixels))
                .eq(composited.iter().map(|g| (g.group.key, g.pixels)))
            {
                return;
            }
            self.materials = None;
            self.reuse_surfaces = false;
            self.idle = false;
        }
        if composited.is_empty() {
            return;
        }
        let containers = CompositedLayout::new(
            &composited,
            self.scale_factor,
            self.gpui_frame,
            state.composited_groups.preparations(),
            |[x, y, width, height]| {
                let rect = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
                let gpui_view = unsafe { &*state.native_view.as_ptr().cast::<NSView>() };
                let host = unsafe { gpui_view.superview() };
                let converted = gpui_view.convertRect_toView(rect, host.as_deref());
                [
                    converted.origin.x,
                    converted.origin.y,
                    converted.size.width,
                    converted.size.height,
                ]
            },
        );
        let effects = std::mem::take(&mut self.effects);
        self.material_order.take();
        self.effects = effects.composited(&composited, &containers, &scene.visual_effect_regions);
        self.surfaces = ShownSurfaces {
            groups: composited,
            scale: self.scale_factor,
            frame: self.gpui_frame,
        };
        self.composited = containers;
        self.idle = false;
    }
}

impl super::deferred_presents::Supersedes for Layout {
    fn over(mut self, older: Self) -> Self {
        let mut placements = older
            .placements
            .into_iter()
            .filter(|(id, _, _)| !self.placements.iter().any(|(newer, _, _)| newer == id))
            .collect::<Vec<_>>();
        placements.append(&mut self.placements);
        Layout {
            placements,
            deferred_input: crate::DeferredInput::merge(self.deferred_input, older.deferred_input),
            traffic_light: TrafficLightRequest::newer(self.traffic_light, older.traffic_light),
            idle: self.idle && older.idle,
            ..self
        }
    }
}

fn backdrop_hole([x, y, w, h]: [f64; 4], [tl, tr, br, bl]: [f64; 4]) -> Option<[f64; 4]> {
    let left = (x + tl.max(bl).ceil()).ceil();
    let right = (x + w - tr.max(br).ceil()).floor();
    let bottom = (y + bl.max(br).ceil()).ceil();
    let top = (y + h - tl.max(tr).ceil()).floor();
    (right > left && top > bottom).then_some([left, bottom, right - left, top - bottom])
}

fn has_overlay_above(scene: &Scene, order: DrawOrder, bounds: Bounds<ScaledPixels>) -> bool {
    scene.paints_above(order, bounds)
        || scene
            .liquid_glass_regions
            .iter()
            .any(|region| region.order > order && region.visible_bounds().intersects(&bounds))
        || scene
            .visual_effect_regions
            .iter()
            .any(|region| region.order > order && region.visible_bounds().intersects(&bounds))
        || scene.attached_native_views().any(|view| {
            view.order > order
                && view
                    .bounds
                    .intersect(&view.content_mask.bounds)
                    .intersects(&bounds)
        })
}

pub(super) fn anchor_to_metal(view: &NSView, in_host: bool) {
    use objc2_app_kit::NSAutoresizingMaskOptions;
    view.setAutoresizingMask(if in_host {
        NSAutoresizingMaskOptions::ViewMinYMargin
    } else {
        NSAutoresizingMaskOptions::empty()
    });
}

/// Works out which attached views the scene moves, shows, hides, or restacks.
pub(super) fn plan_layout(
    state: &MacWindowState,
    scene: &Scene,
    places_every_view: bool,
    groups: &[gpui::CompositedGroup],
) -> Layout {
    super::frame_drawable::prefetch(state, groups);
    let scale_factor = state.scale_factor() as f64;
    // SAFETY: The GPUI view is live for as long as the window state.
    let gpui_frame: NSRect = unsafe { msg_send![state.native_view.as_ptr(), frame] };
    let gpui_frame = [
        gpui_frame.origin.x,
        gpui_frame.origin.y,
        gpui_frame.size.width,
        gpui_frame.size.height,
    ];
    let has_groups = !groups.is_empty();
    let reuse_surfaces = has_groups
        && !places_every_view
        && !state
            .composited_groups
            .surfaces
            .changes(groups, scale_factor, gpui_frame);
    let appearance = state.glass_appearance();
    let cacheable = !places_every_view
        && (reuse_surfaces || !has_groups && state.composited_groups.is_idle())
        && (!state.native_views.views.is_empty()
            || !scene.liquid_glass_regions.is_empty()
            || !scene.visual_effect_regions.is_empty())
        && scene.liquid_glass_regions.iter().all(|r| r.alpha >= 1.)
        && scene.visual_effect_regions.iter().all(|r| r.alpha >= 1.)
        && scene.attached_native_views().all(|view| view.opacity >= 1.);
    if let Some(mut layout) = state.native_views.cached_layout.take()
        && cacheable
        && layout.scale_factor == scale_factor
        && layout.gpui_frame == gpui_frame
        && layout.materials.as_ref().is_some_and(|materials| {
            materials.matches_scene(scene, appearance)
                && materials.matches_views(state, scene, scale_factor, gpui_frame)
        })
    {
        layout.has_groups = has_groups;
        layout.reuse_surfaces = reuse_surfaces;
        layout.composited.planned_after = state.composited_groups.preparations();
        return layout;
    }
    let underlay = Underlay::for_layout(scene, || state.unpainted_base());
    let backings = underlay.glass_backings(&scene.liquid_glass_regions);
    let glass = GlassLayout::new(
        underlay
            .adjusted_glass()
            .as_deref()
            .unwrap_or(&scene.liquid_glass_regions),
        glass_occluders(scene),
        scale_factor,
        gpui_frame,
        appearance,
    )
    .with_holes(&scene.native_holes, scale_factor, gpui_frame)
    .with_backings(&backings, scale_factor, gpui_frame)
    .join_pointers(scale_factor);
    let glass_idle = state
        .liquid_glass
        .as_ref()
        .is_none_or(|glass| glass.is_idle());
    let effects = EffectLayout::new(
        underlay
            .adjusted_effects()
            .as_deref()
            .unwrap_or(&scene.visual_effect_regions),
        scale_factor,
        gpui_frame,
    )
    .with_holes(&scene.native_holes, scale_factor, gpui_frame);
    let containers = CompositedLayout {
        planned_after: state.composited_groups.preparations(),
        ..Default::default()
    };
    let effects_idle = state
        .visual_effects
        .as_ref()
        .is_none_or(|effects| effects.is_idle());
    if state.native_views.views.is_empty()
        && glass.is_empty()
        && glass_idle
        && effects.is_empty()
        && effects_idle
        && (reuse_surfaces || state.composited_groups.is_idle())
    {
        return Layout {
            scale_factor,
            gpui_frame,
            idle: true,
            reuse_surfaces,
            has_groups,
            ..Layout::default()
        };
    }
    let materials = cacheable.then(|| Materials {
        appearance,
        backdrop: state.backdrop.is_some(),
        glass: scene.liquid_glass_regions.clone(),
        effects: scene.visual_effect_regions.clone(),
        holes: scene.native_holes.clone(),
        backings,
        views: material_views(scene).collect(),
        attachments: state
            .native_views
            .views
            .iter()
            .map(|v| (v.id, v.corner_radii, v.is_in_container()))
            .collect(),
    });
    if state.native_views.views.is_empty() {
        return Layout {
            materials,
            glass,
            effects,
            composited: containers,
            reuse_surfaces,
            has_groups,
            scale_factor,
            gpui_frame,
            ..Layout::default()
        };
    }

    let mut placements = Vec::new();
    let mut shown_rects: Vec<(DrawOrder, NativeViewId, [f64; 4])> = Vec::new();
    let mut backdrop_holes = Vec::new();
    let mut promoted = Vec::new();
    for attached in &state.native_views.views {
        let warp = attached.warp.wanted.as_ref();
        let placement = scene
            .attached_native_views()
            .find(|native_view| native_view.id == attached.id)
            .and_then(|native_view| {
                match warp {
                    Some(warp) => {
                        Placement::warped(native_view, warp.stage, scale_factor, gpui_frame)
                    }
                    None => {
                        Placement::new(&underlay.native_view(native_view), scale_factor, gpui_frame)
                    }
                }
                .map(|placement| (native_view, placement))
            });
        let background = match warp {
            Some(warp) if placement.is_some() => Some(Rgba::from(warp.backdrop)),
            _ => placement.as_ref().and_then(|(view, _)| {
                let color = Rgba::from(view.background);
                (color.a > 0.).then_some(color)
            }),
        };
        if let Some((view, placement)) = placement {
            shown_rects.push((view.order, attached.id, placement.container));
            if placement.alpha >= 1.
                && view.opacity >= 1.
                && placement.layer.is_none()
                && warp.is_none()
                && attached.is_in_container()
            {
                let scale = (placement.container[2] / placement.bounds[0])
                    .max(placement.container[3] / placement.bounds[1]);
                if state.backdrop.is_some()
                    && background.is_some_and(|color| color.a >= 1.)
                    && let Some(hole) = backdrop_hole(
                        placement.container,
                        attached.corner_radii.map(|radius| radius * scale),
                    )
                {
                    backdrop_holes.push(hole);
                }
                let bounds = view.bounds.intersect(&view.content_mask.bounds);
                if !has_overlay_above(scene, view.order, bounds) {
                    promoted.push(attached.id);
                }
            }
        }
        let placement = placement.map(|(_, placement)| placement);
        if places_every_view
            || attached.needs_placement(placement)
            || attached.background != background
            || attached.warp.dirty
        {
            placements.push((attached.id, placement, background));
        }
    }

    // The scene's native views are sorted by draw order, so the ones painted
    // later, which belong in front, come last.
    let mut shown: Vec<(DrawOrder, NativeViewId)> = Vec::new();
    for native_view in scene.attached_native_views() {
        if !shown.iter().any(|(_, id)| *id == native_view.id) {
            shown.push((native_view.order, native_view.id));
        }
    }
    Layout {
        materials,
        material_order: Default::default(),
        placements,
        shown,
        shown_rects,
        backdrop_holes,
        promoted,
        glass,
        effects,
        composited: containers,
        reuse_surfaces,
        has_groups,
        surfaces: ShownSurfaces::default(),
        scale_factor,
        gpui_frame,
        deferred_gesture: None,
        deferred_input: None,
        traffic_light: None,
        idle: false,
    }
}

fn glass_occluders(scene: &Scene) -> Vec<(DrawOrder, Bounds<ScaledPixels>)> {
    if scene.liquid_glass_regions.is_empty() {
        return Vec::new();
    }
    let mut occluders = scene
        .attached_native_views()
        .map(|native_view| {
            (
                native_view.order,
                native_view
                    .bounds
                    .intersect(&native_view.content_mask.bounds),
            )
        })
        .chain(
            scene
                .visual_effect_regions
                .iter()
                .map(|region| (region.order, region.visible_bounds())),
        )
        .collect::<Vec<_>>();
    occluders.sort_by_key(|(order, _)| *order);
    occluders
}

/// Applies a planned layout. The window state must be unlocked, because AppKit
/// calls back into it when a view's frame or first responder changes.
pub(super) fn apply_layout(window_state: &Rc<Mutex<MacWindowState>>, layout: Layout) {
    with_disabled_actions(|| apply_frame_layout(window_state, layout));
}

pub(super) fn with_backdrop(
    window_state: &Rc<Mutex<MacWindowState>>,
    apply: impl FnOnce(&mut super::backdrop::Backdrop, &NSView, bool),
) {
    let backdrop = {
        let mut state = window_state.lock();
        state.backdrop.take().map(|backdrop| {
            (
                backdrop,
                state.host_view(),
                super::backdrop_looks_key_window(state.native_window()),
            )
        })
    };
    if let Some((mut backdrop, host, looks_key)) = backdrop {
        if let Some(host) = host {
            apply(&mut backdrop, &host, looks_key);
        }
        let stale = window_state.lock().backdrop.replace(backdrop);
        if let Some(stale) = stale {
            stale.remove();
        }
    }
}

fn apply_frame_layout(window_state: &Rc<Mutex<MacWindowState>>, mut layout: Layout) {
    with_backdrop(window_state, |backdrop, host, looks_key| {
        if layout.materials.is_none() || layout.backdrop_holes.is_empty() {
            backdrop.set_holes(host, std::mem::take(&mut layout.backdrop_holes), looks_key);
        } else if backdrop.holes_changed(&layout.backdrop_holes) {
            backdrop.set_holes(host, layout.backdrop_holes.clone(), looks_key);
        }
        backdrop.relayout(host.bounds().size, layout.scale_factor, looks_key);
    });
    if layout.idle {
        return;
    }
    if layout_writes::in_layout_or_display_callback() {
        super::after_window_callbacks(window_state, move |state| apply_layout(state, layout));
        return;
    }
    if let Some(request) = layout.traffic_light {
        window_state.lock().apply_traffic_light_request(request);
    }
    let mut layout = layout;
    let material_order = layout
        .material_order
        .get_or_init(|| layout.material_order())
        .clone();
    let (native_window, gpui_view, placements, shown, glass, effects) = {
        let mut lock = window_state.lock();
        if !layout.placements.is_empty() {
            lock.native_views.drew_since_pointer_check = true;
        }
        let mut placements = Vec::new();
        for (id, placement, background) in layout.placements.drain(..) {
            if let Some(attached) = lock
                .native_views
                .views
                .iter_mut()
                .find(|attached| attached.id == id)
            {
                let had_transform = attached.placement.is_none_or(|old| old.layer.is_some());
                attached.placement = placement;
                attached.background = background;
                attached.placed_while_away = !attached.is_in_container();
                let was_warming = attached.warming;
                attached.warming = still_warming(was_warming, placement.as_ref());
                let woke = was_warming && !attached.warming;
                let warped = attached.warp.wanted.is_some();
                let radii = if warped {
                    [0.; 4]
                } else {
                    attached.corner_radii
                };
                let corners = placement
                    .map(|placement| CornerShape::new(&placement, radii))
                    .filter(|corners| *corners != attached.corners);
                if let Some(corners) = corners {
                    attached.corners = corners;
                }
                let square = attached.corners == CornerShape::Square;
                let job = match (&attached.warp.wanted, placement) {
                    (Some(warp), Some(_)) => {
                        attached.warp.shown = true;
                        let image = warp
                            .underlay
                            .as_ref()
                            .map(|underlay| std::sync::Arc::as_ptr(&underlay.image) as usize);
                        let image_changed = attached.warp.image != image;
                        attached.warp.image = image;
                        WarpJob::Apply(warp.clone(), image_changed)
                    }
                    _ if attached.warp.shown => {
                        attached.warp.shown = false;
                        attached.warp.image = None;
                        WarpJob::Clear
                    }
                    _ => WarpJob::Keep,
                };
                attached.warp.dirty = false;
                placements.push((
                    attached.view.clone(),
                    attached.container.clone(),
                    placement,
                    background,
                    corners,
                    square,
                    woke,
                    had_transform,
                    job,
                ));
            }
        }
        let shown = layout
            .shown
            .iter()
            .filter_map(|(order, id)| {
                let attached = lock.native_views.views.iter().find(|view| view.id == *id)?;
                Some((*order, attached.container.clone()))
            })
            .collect::<Vec<_>>();
        (
            lock.native_window,
            lock.native_view.as_ptr(),
            placements,
            shown,
            lock.liquid_glass.take(),
            lock.visual_effects.take(),
        )
    };
    let placed_any = !placements.is_empty();
    let gpui_frame = layout.gpui_frame;
    for (view, container, placement, background, corners, square, woke, had_transform, job) in
        placements
    {
        if woke {
            set_accessibility_hidden(&container, false);
        }
        match placement {
            Some(placement) => {
                if unsafe { container.superview() }.is_none() {
                    mount_container(&container, gpui_view, &[], false);
                }
                place_in_window(
                    &view,
                    &container,
                    &placement,
                    Some(unsafe { &*native_window.cast::<NSWindow>() }),
                    had_transform,
                );
                if let Some(corners) = corners {
                    with_disabled_actions(|| corners.apply(&container));
                }
                apply_container_background(&container, background, square);
                apply_warp_job(&view, &container, &placement, job, gpui_frame);
                container.setHidden(false);
            }
            None => {
                apply_warp_job(&view, &container, &Placement::HIDDEN, job, gpui_frame);
                if !container.isHidden() {
                    note_native_view_hiding(&view);
                }
                unsafe { give_up_first_responder(native_window, gpui_view, &view) };
                container.setHidden(true);
            }
        }
    }
    let gpui_ns_view = unsafe { &*gpui_view.cast::<NSView>() };
    let glass = match glass {
        Some(glass) if layout.glass.is_empty() && glass.is_idle() => {
            window_state.lock().liquid_glass = Some(glass);
            None
        }
        glass => glass,
    };
    let host = unsafe { gpui_ns_view.superview() };
    let glass_units = match (host.as_deref(), glass) {
        (Some(host), Some(mut glass)) => {
            let units = with_disabled_actions(|| glass.sync(&layout.glass, host, gpui_ns_view));
            window_state.lock().liquid_glass = Some(glass);
            units
        }
        (_, glass) => {
            if glass.is_some() {
                window_state.lock().liquid_glass = glass;
            }
            Vec::new()
        }
    };
    let mut composited = std::mem::take(&mut window_state.lock().composited_groups);
    let composited_before = (!layout.reuse_surfaces).then(|| composited.placed_keys());
    let effect_units = match (host, effects) {
        (Some(host), Some(mut effects))
            if !(layout.effects.is_empty()
                && effects.is_idle()
                && (layout.reuse_surfaces || composited.is_idle())) =>
        {
            let units = with_disabled_actions(|| {
                if layout.reuse_surfaces {
                    return effects.sync(&layout.effects, &host, gpui_ns_view, &[]);
                }
                let containers = composited.place(&layout.composited, &host, gpui_ns_view);
                let units = effects.sync(&layout.effects, &host, gpui_ns_view, &containers);
                drop(containers);
                composited.retire_unplaced(&layout.composited);
                composited.surfaces = std::mem::take(&mut layout.surfaces);
                units
            });
            super::restore_visual_effects(window_state, Some(effects));
            units
        }
        (_, effects) => {
            if effects.is_some() {
                super::restore_visual_effects(window_state, effects);
            }
            Vec::new()
        }
    };
    let composited_changed =
        composited_before.is_some_and(|before| composited.placed_keys() != before);
    window_state.lock().composited_groups = composited;
    if composited_changed {
        window_state.lock().native_views.stacked.clear();
    }
    let glass_units = merge_units(effect_units, glass_units);
    let stacked = merge_by_order(glass_units, shown)
        .iter()
        .map(Retained::as_ptr)
        .collect::<Vec<_>>();
    let stacking = {
        let mut lock = window_state.lock();
        lock.native_views.last_material_order = material_order;
        let changed =
            lock.native_views.stacked != stacked || lock.native_views.promoted != layout.promoted;
        changed.then(|| {
            lock.native_views.promoted.clone_from(&layout.promoted);
            lock.native_views.stacked = stacked.clone();
            let mut attached = lock
                .native_views
                .views
                .iter()
                .map(|attached| Retained::as_ptr(&attached.container))
                .collect::<Vec<_>>();
            if let Some(glass) = &lock.liquid_glass {
                attached.extend(glass.owned_views().map(Retained::as_ptr));
            }
            if let Some(effects) = &lock.visual_effects {
                attached.extend(effects.owned_views().map(Retained::as_ptr));
            }
            Stacking {
                ranks: Default::default(),
                gpui_view: gpui_view.cast_const().cast(),
                promoted: lock
                    .native_views
                    .views
                    .iter()
                    .filter(|view| lock.native_views.promoted.contains(&view.id))
                    .map(|view| Retained::as_ptr(&view.container))
                    .collect(),
                front_to_back: stacked.iter().rev().copied().collect(),
                attached,
                back_layers: lock.back_layers(),
                current: Vec::new(),
            }
        })
    };
    if layout.materials.is_some() {
        layout.traffic_light = None;
        layout.deferred_gesture = None;
        layout.deferred_input = None;
        window_state
            .lock()
            .native_views
            .cached_layout
            .set(Some(layout));
    }
    let restacked = stacking.is_some();
    if let Some(mut stacking) = stacking {
        // SAFETY: The GPUI view is live and in the content view, the comparison
        // function only reads `stacking`, which outlives the call, and sorting
        // reorders the subviews in place, so none of them leaves the window.
        unsafe {
            let content_view: *mut NSView = msg_send![gpui_view, superview];
            if let Some(content_view) = content_view.as_ref() {
                stacking.current = content_view
                    .subviews()
                    .iter()
                    .map(|subview| Retained::as_ptr(&subview))
                    .collect();
                stacking.ranks = stacking
                    .current
                    .iter()
                    .copied()
                    .map(|view| (view, stacking.rank(view)))
                    .collect();
                if subviews_need_sort(&stacking) {
                    content_view.sortSubviewsUsingFunction_context(
                        compare_stacking,
                        (&raw mut stacking).cast(),
                    );
                }
            }
        }
    }
    // A view that GPUI focused while it was hidden can take keyboard input now.
    if placed_any || restacked {
        reconcile_first_responder(window_state);
    }
}

struct PlaceBehind {
    target: *const NSView,
    behind_pos: usize,
    current: Vec<*const NSView>,
}

impl PlaceBehind {
    fn rank(&self, view: *const NSView) -> usize {
        if view == self.target {
            return self.behind_pos * 2;
        }
        self.current
            .iter()
            .position(|current| *current == view)
            .unwrap_or(self.current.len())
            * 2
            + 1
    }
}

unsafe extern "C-unwind" fn compare_place_behind(
    first: NonNull<NSView>,
    second: NonNull<NSView>,
    context: *mut c_void,
) -> NSComparisonResult {
    let order = unsafe { &*context.cast::<PlaceBehind>() };
    match order.rank(first.as_ptr()).cmp(&order.rank(second.as_ptr())) {
        std::cmp::Ordering::Less => NSComparisonResult::Ascending,
        std::cmp::Ordering::Equal => NSComparisonResult::Same,
        std::cmp::Ordering::Greater => NSComparisonResult::Descending,
    }
}

pub(super) fn wake_behind(
    window_state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    behind: NativeViewId,
) -> bool {
    if id == behind || layout_writes::in_layout_or_display_callback() {
        return false;
    }
    let prepared = {
        let mut lock = window_state.lock();
        if lock.closed.load(std::sync::atomic::Ordering::Acquire) {
            return false;
        }
        let Some((mut placement, behind_ptr)) = lock
            .native_views
            .views
            .iter()
            .find(|attached| attached.id == behind)
            .filter(|attached| attached.is_in_container())
            .and_then(|attached| {
                attached
                    .placement
                    .filter(|placement| placement.layer.is_none())
                    .map(|placement| (placement, Retained::as_ptr(&attached.container)))
            })
        else {
            return false;
        };
        placement.alpha = 0.0;
        let Some(target) = lock
            .native_views
            .views
            .iter_mut()
            .find(|attached| attached.id == id)
            .filter(|attached| attached.placement.is_none() && attached.is_in_container())
        else {
            return false;
        };
        target.placement = Some(placement);
        target.placed_while_away = false;
        target.warming = true;
        let corners = CornerShape::new(&placement, target.corner_radii);
        let corners = (corners != target.corners).then(|| {
            target.corners = corners;
            corners
        });
        let view = target.view.clone();
        let container = target.container.clone();
        let gpui_view = lock.native_view.as_ptr();
        lock.native_views.stacked.clear();
        lock.native_views.drew_since_pointer_check = true;
        lock.deferred_presents
            .revise_layouts(|layout| layout.forget_placement(id));
        (gpui_view, view, container, behind_ptr, placement, corners)
    };
    let (gpui_view, view, container, behind_ptr, placement, corners) = prepared;
    unsafe {
        let content_view: *mut NSView = msg_send![gpui_view, superview];
        if let Some(content_view) = content_view.as_ref() {
            let current: Vec<*const NSView> = content_view
                .subviews()
                .iter()
                .map(|subview| Retained::as_ptr(&subview))
                .collect();
            let target_ptr = Retained::as_ptr(&container);
            if let (Some(target_pos), Some(behind_pos)) = (
                current.iter().position(|view| *view == target_ptr),
                current.iter().position(|view| *view == behind_ptr),
            ) && target_pos > behind_pos
            {
                let mut order = PlaceBehind {
                    target: target_ptr,
                    behind_pos,
                    current,
                };
                content_view.sortSubviewsUsingFunction_context(
                    compare_place_behind,
                    (&raw mut order).cast(),
                );
            }
        }
    }
    place_view(&view, &container, &placement);
    if let Some(corners) = corners {
        with_disabled_actions(|| corners.apply(&container));
    }
    set_accessibility_hidden(&container, true);
    container.setHidden(false);
    true
}

pub(super) fn reveal(window_state: &Rc<Mutex<MacWindowState>>, id: NativeViewId) -> bool {
    if layout_writes::in_layout_or_display_callback() {
        return false;
    }
    let prepared = {
        let mut lock = window_state.lock();
        if lock.closed.load(std::sync::atomic::Ordering::Acquire)
            || !lock.deferred_presents.is_empty()
        {
            return false;
        }
        let siblings: Vec<*const NSView> = lock
            .native_views
            .views
            .iter()
            .filter(|attached| attached.id != id)
            .map(|attached| Retained::as_ptr(&attached.container))
            .collect();
        let Some(target) = lock
            .native_views
            .views
            .iter_mut()
            .find(|attached| attached.id == id)
            .filter(|attached| attached.is_in_container())
        else {
            return false;
        };
        let Some(mut placement) = target
            .placement
            .filter(|placement| placement.layer.is_none())
        else {
            return false;
        };
        placement.alpha = 1.0;
        target.placement = Some(placement);
        target.warming = false;
        let view = target.view.clone();
        let container = target.container.clone();
        let gpui_view = lock.native_view.as_ptr();
        lock.native_views.stacked.clear();
        lock.native_views.drew_since_pointer_check = true;
        (gpui_view, view, container, siblings, placement)
    };
    let (gpui_view, view, container, siblings, placement) = prepared;
    unsafe {
        let content_view: *mut NSView = msg_send![gpui_view, superview];
        if let Some(content_view) = content_view.as_ref() {
            let current: Vec<*const NSView> = content_view
                .subviews()
                .iter()
                .map(|subview| Retained::as_ptr(&subview))
                .collect();
            let target_ptr = Retained::as_ptr(&container);
            let top_sibling = current.iter().rposition(|view| siblings.contains(view));
            if let (Some(target_pos), Some(top_pos)) = (
                current.iter().position(|view| *view == target_ptr),
                top_sibling,
            ) && target_pos < top_pos
            {
                let mut order = PlaceBehind {
                    target: target_ptr,
                    behind_pos: top_pos + 1,
                    current,
                };
                content_view.sortSubviewsUsingFunction_context(
                    compare_place_behind,
                    (&raw mut order).cast(),
                );
            }
        }
    }
    with_disabled_actions(|| {
        place_view(&view, &container, &placement);
        container.setAlphaValue(1.0);
    });
    set_accessibility_hidden(&container, false);
    container.setHidden(false);
    true
}

fn still_warming(was_warming: bool, placement: Option<&Placement>) -> bool {
    was_warming && placement.is_some_and(|placement| placement.alpha <= 0.0)
}

fn set_accessibility_hidden(container: &NSView, hidden: bool) {
    unsafe {
        let _: () = msg_send![container, setAccessibilityHidden: Bool::new(hidden)];
    }
}

fn is_in_container(view: &NSView, container: &NSView) -> bool {
    // SAFETY: The view is live, and views are only read on the main thread.
    unsafe { view.superview() }.is_some_and(|superview| ptr::eq(&*superview, container))
}

/// Places `container`, and `view` inside it if it is still there, returning
/// whether it was. A view another window has taken keeps the frame that
/// window gave it, and whatever was left in its place, such as WebKit's
/// full screen placeholder, is given the view's frame, so that the view comes
/// back at the size GPUI has since laid out.
fn place_view(view: &NSView, container: &NSView, placement: &Placement) -> bool {
    place_in_window(view, container, placement, None, true)
}

fn apply_container_background(container: &NSView, background: Option<Rgba>, square: bool) {
    container.setWantsLayer(true);
    let layer: Option<Retained<AnyObject>> = unsafe { msg_send![container, layer] };
    let Some(layer) = layer else {
        return;
    };
    let opaque = square && background.is_some_and(|color| color.a >= 1.);
    let color = background.map(|Rgba { r, g, b, a }| {
        NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(r),
            f64::from(g),
            f64::from(b),
            f64::from(a).clamp(0., 1.),
        )
    });
    with_disabled_actions(|| unsafe {
        set_layer_color(&layer, color.as_deref());
        let _: () = msg_send![&*layer, setOpaque: Bool::new(opaque)];
    });
}

fn place_in_window(
    view: &NSView,
    container: &NSView,
    placement: &Placement,
    window: Option<&NSWindow>,
    had_transform: bool,
) -> bool {
    let record = |target: &NSView| {
        if let Some(window) = window {
            layout_writes::record_in_window(Writer::PageView, window);
        } else {
            layout_writes::record_in_view(Writer::PageView, target);
        }
    };
    let to_rect = |[x, y, width, height]: [f64; 4]| {
        NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
    };
    let in_container = is_in_container(view, container);
    let container_frame = to_rect(placement.container);
    let frame = to_rect(placement.view);
    let resized = in_container && view.frame().size != frame.size;
    let widgets = if resized {
        fit_render_widget_layers(view)
    } else {
        Default::default()
    };
    if container.frame() != container_frame {
        record(container);
        container.setFrame(container_frame);
    }
    placement.transform_container(container, had_transform);
    if in_container {
        if view.frame() != frame {
            record(view);
            view.setFrame(frame);
        }
        for layer in widgets {
            fit_full_size_sublayers(&layer);
        }
        return true;
    }
    for placeholder in container.subviews().iter() {
        if placeholder.frame() != frame {
            record(&placeholder);
            placeholder.setFrame(frame);
        }
    }
    false
}

pub(super) const K_CALAYER_FULL_SIZE: u32 = (1 << 1) | (1 << 4);
const MAX_AUTORESIZING_DRIFT: f64 = 4.0;

thread_local! {
    static WIDGET_LAYER_FIT: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

fn widget_layer_fit_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let name = c"GPUIWidgetLayerFit";
        let Some(mut decl) = ClassBuilder::new(name, class!(NSObject)) else {
            return AnyClass::get(name).unwrap_or(class!(NSObject));
        };
        unsafe {
            decl.add_method(
                sel!(layoutSublayersOfLayer:),
                widget_layer_fit_layout_sublayers as extern "C" fn(_, Sel, *mut AnyObject),
            );
        }
        decl.register()
    })
}

fn widget_layer_fit_manager() -> Retained<AnyObject> {
    WIDGET_LAYER_FIT.with_borrow_mut(|slot| {
        slot.get_or_insert_with(|| unsafe { msg_send![widget_layer_fit_class(), new] })
            .clone()
    })
}

extern "C" fn widget_layer_fit_layout_sublayers(
    manager: &AnyObject,
    _: Sel,
    layer: *mut AnyObject,
) {
    let Some(layer) = (unsafe { layer.as_ref() }) else {
        return;
    };
    let current: *mut AnyObject = unsafe { msg_send![layer, layoutManager] };
    if ptr::eq(current, manager) {
        fit_full_size_sublayers(layer);
    }
}

fn is_full_bounds_sublayer(sublayer: &AnyObject, parent_bounds: NSRect) -> bool {
    let mask: u32 = unsafe { msg_send![sublayer, autoresizingMask] };
    if mask != K_CALAYER_FULL_SIZE {
        return false;
    }
    let flipped: Bool = unsafe { msg_send![sublayer, isGeometryFlipped] };
    let anchor: NSPoint = unsafe { msg_send![sublayer, anchorPoint] };
    let own_bounds: NSRect = unsafe { msg_send![sublayer, bounds] };
    let zero = NSPoint::new(0., 0.);
    if !flipped.as_bool() || anchor != zero || own_bounds.origin != zero {
        return false;
    }
    if is_marked_full_bounds(sublayer) {
        return true;
    }
    let frame: NSRect = unsafe { msg_send![sublayer, frame] };
    let within_drift = |a: f64, b: f64| (a - b).abs() <= MAX_AUTORESIZING_DRIFT;
    let matches_parent = within_drift(frame.origin.x, parent_bounds.origin.x)
        && within_drift(frame.origin.y, parent_bounds.origin.y)
        && frame.size == parent_bounds.size;
    if matches_parent {
        mark_full_bounds(sublayer);
    }
    matches_parent
}

fn full_bounds_mark_key() -> &'static NSString {
    objc2_foundation::ns_string!("gpuiFitsParentBounds")
}

fn is_marked_full_bounds(sublayer: &AnyObject) -> bool {
    let key = full_bounds_mark_key();
    let value: *mut AnyObject = unsafe { msg_send![sublayer, valueForKey: key] };
    let Some(value) = (unsafe { value.as_ref() }) else {
        return false;
    };
    let marked: Bool = unsafe { msg_send![value, boolValue] };
    marked.as_bool()
}

fn mark_full_bounds(sublayer: &AnyObject) {
    let key = full_bounds_mark_key();
    unsafe {
        let yes: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: Bool::YES];
        let _: () = msg_send![sublayer, setValue: &*yes, forKey: key];
    }
}

fn fit_full_size_sublayers(layer: &AnyObject) {
    let bounds: NSRect = unsafe { msg_send![layer, bounds] };
    let sublayers: Option<Retained<AnyObject>> = unsafe { msg_send![layer, sublayers] };
    let Some(sublayers) = sublayers else {
        return;
    };
    let count: usize = unsafe { msg_send![&*sublayers, count] };
    for index in 0..count {
        let sublayer: *mut AnyObject = unsafe { msg_send![&*sublayers, objectAtIndex: index] };
        let Some(sublayer) = (unsafe { sublayer.as_ref() }) else {
            continue;
        };
        if !is_full_bounds_sublayer(sublayer, bounds) {
            continue;
        }
        let frame: NSRect = unsafe { msg_send![sublayer, frame] };
        if frame != bounds {
            with_disabled_actions(|| unsafe {
                let _: () = msg_send![sublayer, setFrame: bounds];
            });
        }
    }
}

fn install_full_size_sublayer_fit(layer: &AnyObject) -> bool {
    let manager = widget_layer_fit_manager();
    let current: *mut AnyObject = unsafe { msg_send![layer, layoutManager] };
    if current.is_null() {
        unsafe {
            let _: () = msg_send![layer, setLayoutManager: &*manager];
        }
    } else if !ptr::eq(current, Retained::as_ptr(&manager)) {
        return false;
    }
    fit_full_size_sublayers(layer);
    true
}

fn fit_render_widget_layers(root: &NSView) -> smallvec::SmallVec<[Retained<AnyObject>; 2]> {
    static WIDGET: OnceLock<&'static AnyClass> = OnceLock::new();
    let mut layers = smallvec::SmallVec::new();
    let Some(widget_class) = WIDGET.get().copied().or_else(|| {
        let class = AnyClass::get(c"RenderWidgetHostViewCocoa")?;
        Some(*WIDGET.get_or_init(|| class))
    }) else {
        return layers;
    };
    let mut stack = smallvec::SmallVec::<[Retained<NSView>; 8]>::new();
    let mut visit = |view: &NSView, stack: &mut smallvec::SmallVec<[Retained<NSView>; 8]>| {
        let widget: Bool = unsafe { msg_send![view, isKindOfClass: widget_class] };
        if widget.as_bool() {
            let layer: Option<Retained<AnyObject>> = unsafe { msg_send![view, layer] };
            if let Some(layer) = layer
                && install_full_size_sublayer_fit(&layer)
            {
                layers.push(layer);
            }
        } else {
            stack.extend(view.subviews().iter());
        }
    };
    visit(root, &mut stack);
    while let Some(view) = stack.pop() {
        visit(&view, &mut stack);
    }
    layers
}

impl MacWindowState {
    pub(crate) fn native_view_tracks_button(&self, button: isize) -> bool {
        self.native_views.buttons_pressed_in_view.contains(&button)
    }
}

/// Takes `container` out of the window, with `view` if it is still inside.
///
/// A view another window has taken, such as for HTML full screen, is left
/// where it is: GPUI only lets go of it, and whatever owns that window decides
/// where it goes next.
fn detach_view(container: &NSView, view: &NSView) {
    let in_container = is_in_container(view, container);
    if !in_container {
        hold_placeholders(view, take_placeholders(container));
    }
    container.removeFromSuperview();
    if in_container {
        view.removeFromSuperview();
    }
}

type HeldPlaceholders = (objc2::rc::Weak<NSView>, Vec<Retained<NSView>>);

thread_local! {
    static HELD_PLACEHOLDERS: RefCell<Vec<HeldPlaceholders>> = const { RefCell::new(Vec::new()) };
}

fn is_full_screen_placeholder(view: &NSView) -> bool {
    view.class()
        .name()
        .to_bytes()
        .windows(b"FullScreenPlaceholder".len())
        .any(|name| name == b"FullScreenPlaceholder")
}

fn take_placeholders(container: &NSView) -> Vec<Retained<NSView>> {
    let placeholders = container
        .subviews()
        .iter()
        .filter(|subview| is_full_screen_placeholder(subview))
        .collect::<Vec<_>>();
    unregister_placeholders(&placeholders, container.window().as_deref());
    for placeholder in &placeholders {
        placeholder.removeFromSuperview();
    }
    placeholders
}

fn hold_placeholders(view: &NSView, placeholders: Vec<Retained<NSView>>) {
    HELD_PLACEHOLDERS.with_borrow_mut(|held| {
        held.retain(|(page, _)| page.load().is_some_and(|page| !ptr::eq(&*page, view)));
        if !placeholders.is_empty() {
            held.push((objc2::rc::Weak::new(view), placeholders));
        }
    });
}

fn take_held_placeholders(view: &NSView) -> Vec<Retained<NSView>> {
    HELD_PLACEHOLDERS.with_borrow_mut(|held| {
        held.retain(|(page, _)| page.load().is_some());
        held.iter()
            .position(|(page, _)| page.load().is_some_and(|page| ptr::eq(&*page, view)))
            .map(|index| held.swap_remove(index).1)
            .unwrap_or_default()
    })
}

fn register_placeholders(placeholders: &[Retained<NSView>], window: Option<&NSWindow>) {
    let selector = sel!(registerScrollViewSeparatorTrackingAdapter:);
    let Some(window) = window.filter(|window| window.respondsToSelector(selector)) else {
        return;
    };
    for placeholder in placeholders {
        let _: Bool = unsafe {
            msg_send![window, registerScrollViewSeparatorTrackingAdapter: &**placeholder]
        };
    }
}

fn unregister_placeholders(placeholders: &[Retained<NSView>], window: Option<&NSWindow>) {
    let selector = sel!(unregisterScrollViewSeparatorTrackingAdapter:);
    let Some(window) = window.filter(|window| window.respondsToSelector(selector)) else {
        return;
    };
    for placeholder in placeholders {
        let _: () = unsafe {
            msg_send![window, unregisterScrollViewSeparatorTrackingAdapter: &**placeholder]
        };
    }
}

fn merge_units<V>(first: Vec<(DrawOrder, V)>, second: Vec<(DrawOrder, V)>) -> Vec<(DrawOrder, V)> {
    let mut merged = first;
    merged.extend(second);
    merged.sort_by_key(|(order, _)| *order);
    merged
}

fn merge_by_order<V>(glass: Vec<(DrawOrder, V)>, native: Vec<(DrawOrder, V)>) -> Vec<V> {
    let mut merged = Vec::with_capacity(glass.len() + native.len());
    let mut glass = glass.into_iter().peekable();
    let mut native = native.into_iter().peekable();
    loop {
        let take_glass = match (glass.peek(), native.peek()) {
            (Some((glass_order, _)), Some((native_order, _))) => glass_order <= native_order,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        let next = if take_glass {
            glass.next()
        } else {
            native.next()
        };
        merged.extend(next.map(|(_, view)| view));
    }
    merged
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CornerShape {
    Square,
    Rounded {
        radius: f64,
        corners: usize,
    },
    Masked {
        frame: [f64; 4],
        radius: f64,
        corners: usize,
    },
    Shaped {
        container: [f64; 2],
        frame: [f64; 4],
        radii: [f64; 4],
    },
    Clipped {
        clip: [f64; 4],
        frame: [f64; 4],
        radii: [f64; 4],
    },
}

impl CornerShape {
    fn new(placement: &Placement, radii: [f64; 4]) -> Self {
        let shown = placement.mask_view();
        let [x, y, width, height] = shown;
        let clip = placement.clip_rect();
        let radii = clamped_radii(placement.mask_radii(radii), width, height);
        let mut corners = 0;
        let mut radius: f64 = 0.;
        for (corner_radius, corner) in radii.into_iter().zip([4, 8, 2, 1]) {
            if corner_radius > 0. {
                corners |= corner;
                radius = radius.max(corner_radius);
            }
        }
        let fills = |position: f64, length: f64, container: f64| {
            position.abs() < 1e-6 && (length - container).abs() < 1e-6
        };
        let [bounds_width, bounds_height] = placement.bounds;
        let clip_fills = placement.layer.is_none()
            && fills(clip[0], clip[2], bounds_width)
            && fills(clip[1], clip[3], bounds_height);
        let uneven = radii.iter().any(|corner| *corner > 0. && *corner != radius);
        if !clip_fills {
            let same = clip
                .into_iter()
                .zip(shown)
                .all(|(a, b)| (a - b).abs() < 1e-6);
            return if radius <= 0. {
                Self::Masked {
                    frame: clip,
                    radius: 0.,
                    corners: 15,
                }
            } else if same && !uneven {
                Self::Masked {
                    frame: clip,
                    radius,
                    corners,
                }
            } else if same {
                Self::Shaped {
                    container: placement.bounds,
                    frame: clip,
                    radii,
                }
            } else {
                Self::Clipped {
                    clip,
                    frame: [x - clip[0], y - clip[1], width, height],
                    radii,
                }
            };
        }
        if radius <= 0. {
            Self::Square
        } else if uneven {
            Self::Shaped {
                container: placement.bounds,
                frame: shown,
                radii,
            }
        } else if fills(x, width, bounds_width) && fills(y, height, bounds_height) {
            Self::Rounded { radius, corners }
        } else {
            Self::Masked {
                frame: shown,
                radius,
                corners,
            }
        }
    }

    fn apply(self, container: &NSView) {
        container.setWantsLayer(true);
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![container, layer] };
        let Some(layer) = layer else {
            return;
        };
        let continuous = objc2_foundation::ns_string!("continuous");
        unsafe {
            let _: () = msg_send![&*layer, setOpaque: Bool::new(self == Self::Square)];
            let (radius, corners, mask) = match self {
                Self::Square => (0., 15, None),
                Self::Rounded { radius, corners } => (radius, corners, None),
                Self::Masked {
                    frame,
                    radius,
                    corners,
                } => {
                    let mask = super::liquid_glass::mask_layer(&layer, false);
                    let [x, y, width, height] = frame;
                    let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
                    let _: () = msg_send![&*mask, setFrame: frame];
                    let _: () = msg_send![&*mask, setCornerRadius: radius];
                    let _: () = msg_send![&*mask, setCornerCurve: continuous];
                    let _: () = msg_send![&*mask, setMaskedCorners: corners];
                    set_layer_color(&mask, Some(&NSColor::blackColor()));
                    (0., 15, Some(mask))
                }
                Self::Shaped {
                    container: [width, height],
                    frame,
                    radii,
                } => {
                    let mask = super::liquid_glass::mask_layer(&layer, true);
                    let bounds = NSRect::new(NSPoint::new(0., 0.), NSSize::new(width, height));
                    let _: () = msg_send![&*mask, setFrame: bounds];
                    set_rounded_path(&mask, frame, radii);
                    (0., 15, Some(mask))
                }
                Self::Clipped { clip, frame, radii } => {
                    let mask = new_layer();
                    let [cx, cy, cw, ch] = clip;
                    let _: () = msg_send![
                        &*mask,
                        setFrame: NSRect::new(NSPoint::new(cx, cy), NSSize::new(cw, ch))
                    ];
                    let _: () = msg_send![&*mask, setMasksToBounds: Bool::YES];
                    let inner: Retained<AnyObject> = msg_send![class!(CAShapeLayer), layer];
                    let _: () = msg_send![
                        &*inner,
                        setFrame: NSRect::new(NSPoint::new(0., 0.), NSSize::new(cw, ch))
                    ];
                    set_rounded_path(&inner, frame, radii);
                    let _: () = msg_send![&*mask, addSublayer: &*inner];
                    (0., 15, Some(mask))
                }
            };
            let _: () = msg_send![&*layer, setCornerRadius: radius];
            let _: () = msg_send![&*layer, setCornerCurve: continuous];
            let _: () = msg_send![&*layer, setMaskedCorners: corners];
            if radius > 0. {
                let _: () = msg_send![&*layer, setMasksToBounds: Bool::YES];
            }
            let _: () = msg_send![&*layer, setMask: mask.as_deref()];
        }
    }
}

fn clamped_radii(radii: [f64; 4], width: f64, height: f64) -> [f64; 4] {
    let limit = width.min(height) / 2.;
    radii.map(|radius| radius.max(0.).min(limit))
}

pub(super) unsafe fn set_rounded_path(mask: &AnyObject, frame: [f64; 4], radii: [f64; 4]) {
    unsafe { set_panel_path(mask, frame, radii, None) }
}

pub(super) unsafe fn set_panel_path(
    mask: &AnyObject,
    [left, bottom, width, height]: [f64; 4],
    [top_left, top_right, bottom_right, bottom_left]: [f64; 4],
    pointer: Option<[[f64; 2]; 3]>,
) {
    let (right, top) = (left + width, bottom + height);
    let path = CGMutablePath::new();
    let no_transform = ptr::null();
    unsafe {
        CGMutablePath::move_to_point(Some(&path), no_transform, left + top_left, top);
        if let Some(points) = pointer.filter(|p| p[1][1] > top) {
            for [x, y] in points {
                CGMutablePath::add_line_to_point(Some(&path), no_transform, x, y);
            }
        }
        CGMutablePath::add_arc_to_point(
            Some(&path),
            no_transform,
            right,
            top,
            right,
            top - top_right,
            top_right,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            no_transform,
            right,
            bottom,
            right - bottom_right,
            bottom,
            bottom_right,
        );
        if let Some(points) = pointer.filter(|p| p[1][1] < bottom) {
            for [x, y] in points.into_iter().rev() {
                CGMutablePath::add_line_to_point(Some(&path), no_transform, x, y);
            }
        }
        CGMutablePath::add_arc_to_point(
            Some(&path),
            no_transform,
            left,
            bottom,
            left,
            bottom + bottom_left,
            bottom_left,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            no_transform,
            left,
            top,
            left + top_left,
            top,
            top_left,
        );
    }
    CGMutablePath::close_subpath(Some(&path));
    let path: *const CGPath = &**path;
    unsafe {
        let _: () = msg_send![mask, setPath: path];
    }
}

fn rounded_rect_contains([width, height]: [f64; 2], radii: [f64; 4], [x, y]: [f64; 2]) -> bool {
    if !((0. ..=width).contains(&x) && (0. ..=height).contains(&y)) {
        return false;
    }
    let [top_left, top_right, bottom_right, bottom_left] = clamped_radii(radii, width, height);
    [
        (top_left, [top_left, height - top_left], [-1., 1.]),
        (top_right, [width - top_right, height - top_right], [1., 1.]),
        (
            bottom_right,
            [width - bottom_right, bottom_right],
            [1., -1.],
        ),
        (bottom_left, [bottom_left, bottom_left], [-1., -1.]),
    ]
    .into_iter()
    .all(|(radius, [center_x, center_y], [side_x, side_y])| {
        let (dx, dy) = (x - center_x, y - center_y);
        dx * side_x <= 0. || dy * side_y <= 0. || dx * dx + dy * dy <= radius * radius
    })
}

impl AttachedView {
    fn is_reachable(&self) -> bool {
        self.placement.is_some() && !self.warming && self.is_in_container()
    }

    /// Whether the view is still inside its container. WebKit and Chromium
    /// move a page's view into their own window for HTML full screen, leaving
    /// a placeholder in the container, and put it back when full screen ends.
    fn is_in_container(&self) -> bool {
        is_in_container(&self.view, &self.container)
    }

    fn needs_placement(&self, placement: Option<Placement>) -> bool {
        self.placement != placement
            || (self.warming && placement.is_none())
            || (self.placed_while_away && self.is_in_container())
    }

    fn covers(&self, position_in_window: NSPoint) -> bool {
        let Some(placement) = self.placement.filter(|placement| placement.layer.is_none()) else {
            return false;
        };
        let point = self
            .container
            .convertPoint_fromView(position_in_window, None);
        let [x, y, width, height] = placement.mask_view();
        rounded_rect_contains(
            [width, height],
            placement.mask_radii(self.corner_radii),
            [point.x - x, point.y - y],
        )
    }
}

pub(super) fn set_corner_radius(
    window_state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    radii: gpui::Corners<Pixels>,
) {
    update_corner_radius(window_state, id, Some(radii));
}

fn update_corner_radius(
    window_state: &Rc<Mutex<MacWindowState>>,
    id: NativeViewId,
    radii: Option<gpui::Corners<Pixels>>,
) {
    let change = {
        let mut lock = window_state.lock();
        let Some(attached) = lock
            .native_views
            .views
            .iter_mut()
            .find(|attached| attached.id == id)
        else {
            return;
        };
        if let Some(radii) = radii {
            attached.corner_radii = [
                radii.top_left,
                radii.top_right,
                radii.bottom_right,
                radii.bottom_left,
            ]
            .map(|radius| radius.to_f64().max(0.));
        }
        if layout_writes::in_layout_or_display_callback() {
            drop(lock);
            super::after_window_callbacks(window_state, move |state| {
                update_corner_radius(state, id, None)
            });
            return;
        }
        let corners = attached.placement.map_or(CornerShape::Square, |placement| {
            CornerShape::new(&placement, attached.corner_radii)
        });
        (attached.corners != corners && attached.placement.is_some()).then(|| {
            attached.corners = corners;
            (attached.container.clone(), corners)
        })
    };
    if let Some((container, corners)) = change {
        window_state.lock().native_views.drew_since_pointer_check = true;
        with_disabled_actions(|| corners.apply(&container));
    }
}

/// The order to give the content view's subviews.
struct Stacking {
    promoted: Vec<*const NSView>,
    gpui_view: *const NSView,
    /// The containers of the views the scene shows, starting with the one painted last.
    front_to_back: Vec<*const NSView>,
    attached: Vec<*const NSView>,
    back_layers: Vec<*const NSView>,
    /// The subviews as they are ordered now, from the back. Those that aren't
    /// native views keep their places among themselves and their side of the
    /// GPUI view.
    current: Vec<*const NSView>,
    ranks: collections::FxHashMap<*const NSView, (u8, usize)>,
}

impl Stacking {
    /// How far forward a subview belongs, with greater values in front.
    fn rank(&self, view: *const NSView) -> (u8, usize) {
        if let Some(rank) = self.ranks.get(&view) {
            return *rank;
        }
        let place = |view| self.current.iter().position(|current| *current == view);
        if view == self.gpui_view {
            (3, 0)
        } else if let Some(index) = self.front_to_back.iter().position(|shown| *shown == view) {
            // Shown views sit above hidden ones, in the scene's order.
            (
                if self.promoted.contains(&view) { 4 } else { 2 },
                self.front_to_back.len() - index,
            )
        } else if self.attached.contains(&view) {
            (1, 0)
        } else if let Some(index) = self.back_layers.iter().position(|layer| *layer == view) {
            (0, index)
        } else if place(view) > place(self.gpui_view) {
            // A view the app put in front of GPUI's content stays there.
            (5, place(view).unwrap_or_default())
        } else {
            (0, self.back_layers.len() + place(view).unwrap_or_default())
        }
    }
}

fn subviews_need_sort(stacking: &Stacking) -> bool {
    stacking
        .current
        .windows(2)
        .any(|pair| stacking.rank(pair[0]) > stacking.rank(pair[1]))
}

unsafe extern "C-unwind" fn compare_stacking(
    first: NonNull<NSView>,
    second: NonNull<NSView>,
    stacking: *mut c_void,
) -> NSComparisonResult {
    // SAFETY: `apply_layout` passes a `Stacking` that outlives the sort.
    let stacking = unsafe { &*stacking.cast::<Stacking>() };
    match stacking
        .rank(first.as_ptr())
        .cmp(&stacking.rank(second.as_ptr()))
    {
        std::cmp::Ordering::Less => NSComparisonResult::Ascending,
        std::cmp::Ordering::Equal => NSComparisonResult::Same,
        std::cmp::Ordering::Greater => NSComparisonResult::Descending,
    }
}

type InputHolder = first_responder::InputHolder<NativeViewId>;
type FocusedNativeView = first_responder::FocusedNativeView<NativeViewId>;
type InputTarget = first_responder::InputTarget<NativeViewId>;

#[derive(Debug, PartialEq)]
enum InputMove {
    ToView(Retained<NSView>),
    ToGpuiView,
}

fn live_subview(view: &NSView, wanted: *const AnyObject) -> Option<Retained<NSView>> {
    view.subviews().iter().find_map(|subview| {
        if ptr::eq(Retained::as_ptr(&subview).cast::<AnyObject>(), wanted) {
            Some(subview)
        } else {
            live_subview(&subview, wanted)
        }
    })
}

/// Records the view GPUI has focused and gives it keyboard input.
pub(super) fn set_focused(window_state: &Rc<Mutex<MacWindowState>>, id: Option<NativeViewId>) {
    {
        let mut lock = window_state.lock();
        let views = &mut lock.native_views;
        if views.focused != id {
            views.declined = None;
        }
        views.focused = id;
    }
    reconcile_first_responder(window_state);
}

/// Makes the window's first responder match the view GPUI has focused.
///
/// A responder that is neither the window, the GPUI view, nor inside an
/// attached view is left with keyboard input, such as a control the app or
/// AppKit put in the titlebar. GPUI's focus says nothing about those.

pub(super) fn reconcile_first_responder(window_state: &Rc<Mutex<MacWindowState>>) {
    // The window is asked to move first responder, and reconciles again as it
    // does. This call sees to whatever those requests leave.
    if std::mem::replace(&mut window_state.lock().native_views.reconciling, true) {
        return;
    }
    for _ in 0..FIRST_RESPONDER_REQUESTS {
        if !request_first_responder_for_focus(window_state) {
            break;
        }
    }
    window_state.lock().native_views.reconciling = false;
}

/// Asks the window to make the view GPUI has focused first responder, and
/// returns whether there was anything to ask for.
fn request_first_responder_for_focus(window_state: &Rc<Mutex<MacWindowState>>) -> bool {
    // SAFETY: The window and views are live, and this runs on the main thread. The
    // window state is unlocked for `makeFirstResponder:` because AppKit calls back
    // into it synchronously, and the target is retained in case that detaches it.
    unsafe {
        let (native_window, target) = {
            let lock = window_state.lock();
            let native_window = lock.native_window;
            let gpui_view = lock.native_view.as_ptr();
            let current: *mut AnyObject = msg_send![native_window, firstResponder];
            let views = &lock.native_views;
            let current = views.holder(current, native_window, gpui_view);
            let target = match views.input_move_for_focus(current) {
                Some(InputMove::ToView(responder)) => Ok(responder),
                Some(InputMove::ToGpuiView) => Err(gpui_view),
                None => return false,
            };
            (native_window, target)
        };
        let _: Bool = match &target {
            Ok(view) => msg_send![native_window, makeFirstResponder: &**view],
            Err(gpui_view) => msg_send![native_window, makeFirstResponder: *gpui_view],
        };
        true
    }
}

/// Returns first responder to the GPUI view if it is inside `view`.
///
/// # Safety
///
/// All three objects must be live, and this must be called on the main thread
/// without the window state locked.
unsafe fn give_up_first_responder(
    native_window: *mut AnyObject,
    gpui_view: *mut AnyObject,
    view: &NSView,
) {
    unsafe {
        let current: *mut AnyObject = msg_send![native_window, firstResponder];
        let is_view: bool = !current.is_null() && msg_send![current, isKindOfClass: class!(NSView)];
        let inside: bool = is_view && msg_send![current, isDescendantOf: view];
        if inside {
            let _: Bool = msg_send![native_window, makeFirstResponder: gpui_view];
        }
    }
}

pub(super) fn add_window_methods(decl: &mut ClassBuilder) {
    // SAFETY: The function signatures match the selectors' Objective-C signatures.
    unsafe {
        decl.add_method(
            sel!(makeFirstResponder:),
            make_first_responder as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
        );
        decl.add_method(
            sel!(sendEvent:),
            send_event as extern "C" fn(_, Sel, *mut AnyObject),
        );
        decl.add_method(
            sel!(performKeyEquivalent:),
            window_perform_key_equivalent as extern "C" fn(_, Sel, *mut AnyObject) -> Bool,
        );
        decl.add_method(
            sel!(keyDown:),
            window_key_down as extern "C" fn(_, Sel, *mut AnyObject),
        );
    }
}

pub(super) fn add_view_methods(decl: &mut ClassBuilder) {
    // SAFETY: The function signatures match the selectors' Objective-C signatures.
    unsafe {
        decl.add_method(
            sel!(hitTest:),
            hit_test as extern "C" fn(_, Sel, NSPoint) -> *mut AnyObject,
        );
        decl.add_method(
            sel!(becomeFirstResponder),
            become_first_responder as extern "C" fn(_, Sel) -> Bool,
        );
        decl.add_method(
            sel!(resignFirstResponder),
            resign_first_responder as extern "C" fn(_, Sel) -> Bool,
        );
    }
}

/// GPUI windows subclass either `NSWindow` or `NSPanel`.
fn window_superclass(this: &AnyObject) -> &'static AnyClass {
    // SAFETY: `this` is a live window.
    let is_panel: bool = unsafe { msg_send![this, isKindOfClass: class!(NSPanel)] };
    if is_panel {
        class!(NSPanel)
    } else {
        class!(NSWindow)
    }
}

/// Asks GPUI which native view, if any, a point in window coordinates reaches.
pub(super) fn hit_test_native_view(
    window_state: &Rc<Mutex<MacWindowState>>,
    position_in_window: NSPoint,
) -> Option<NativeViewId> {
    // AppKit can hit-test while the state is locked for another call into it.
    let mut lock = window_state.try_lock()?;
    if !lock.native_views.is_showing_any() {
        return None;
    }
    let position = convert_mouse_position(position_in_window, lock.view_frame());
    let mut callback = lock.native_views.hit_test_callback.take()?;
    drop(lock);
    let id = callback(position);
    let mut lock = window_state.lock();
    lock.native_views.hit_test_callback = Some(callback);
    id.filter(|id| {
        lock.native_views.shown(*id).is_some_and(|attached| {
            !attached.container.isHidden() && attached.covers(position_in_window)
        })
    })
}

/// The view inside `container` that a point in the container's superview
/// reaches. GPUI's unsnapped bounds can take in an edge that AppKit leaves out,
/// so a miss is tried again just inside the container, and only then given to
/// the native view itself.
fn hit_test_container(container: &NSView, view: &NSView, point: NSPoint) -> *mut AnyObject {
    // SAFETY: The container is a live view.
    let hit: *mut AnyObject =
        unsafe { msg_send![super(container, class!(NSView)), hitTest: point] };
    if !hit.is_null() {
        return hit;
    }
    let frame = container.frame();
    let inside = |value: f64, origin: f64, length: f64| {
        if length.is_nan() || length <= 0. || !value.is_finite() {
            return origin;
        }
        let margin = (length / 2.).min(1. / 1024.);
        value.clamp(origin + margin, origin + length - margin)
    };
    let inner = NSPoint::new(
        inside(point.x, frame.origin.x, frame.size.width),
        inside(point.y, frame.origin.y, frame.size.height),
    );
    // SAFETY: The container is a live view.
    let hit: *mut AnyObject =
        unsafe { msg_send![super(container, class!(NSView)), hitTest: inner] };
    if hit.is_null() {
        view as *const NSView as *mut AnyObject
    } else {
        hit
    }
}

fn native_hit_target(
    window_state: &Rc<Mutex<MacWindowState>>,
    position_in_window: NSPoint,
) -> Option<(Retained<NSView>, Retained<NSView>)> {
    let id = hit_test_native_view(window_state, position_in_window)?;
    let lock = window_state.try_lock()?;
    let attached = lock.native_views.shown(id)?;
    Some((attached.container.clone(), attached.view.clone()))
}

/// The container of the native view GPUI routes a point in window coordinates
/// to, with the view inside it that the point reaches.
pub(super) fn native_view_hit_at(
    window_state: &Rc<Mutex<MacWindowState>>,
    position_in_window: NSPoint,
) -> Option<(Retained<NSView>, Retained<NSView>)> {
    let (container, view) = native_hit_target(window_state, position_in_window)?;
    let superview = unsafe { container.superview() }?;
    let point = superview.convertPoint_fromView(position_in_window, None);
    let hit = hit_test_container(&container, &view, point);
    let hit = unsafe { Retained::retain(hit.cast::<NSView>()) }?;
    Some((container, hit))
}

/// Lets mouse events that GPUI routes to a native view fall through to it.
extern "C" fn hit_test(this: &NSView, _: Sel, point: NSPoint) -> *mut AnyObject {
    if let Some(state) = unsafe { window_state_if_set(this) }
        && let Some(superview) = unsafe { this.superview() }
        && let Some((container, view)) =
            native_hit_target(&state, superview.convertPoint_toView(point, None))
    {
        let siblings = superview.subviews();
        let gpui_index = siblings.indexOfObjectIdenticalTo(this);
        if gpui_index != super::NSNotFound as usize
            && siblings.indexOfObjectIdenticalTo(&container) < gpui_index
        {
            return hit_test_container(&container, &view, point);
        }
        return ptr::null_mut();
    }
    unsafe { msg_send![super(this, class!(NSView)), hitTest: point] }
}

/// Notes which native view a mouse-down is headed for while AppKit delivers it,
/// which is the only time a native view may take first responder on its own, and
/// offers GPUI a key press ahead of the native view that would receive it.
///
/// GPUI is also given the mouse-down, which reaches nothing behind the view but
/// lets the window's own content notice a press outside it.
extern "C" fn send_event(this: &AnyObject, _: Sel, event: *mut AnyObject) {
    let superclass = window_superclass(this);
    // SAFETY: `this` is a live GPUI window and `event` a live `NSEvent`.
    unsafe {
        route_send_event(
            this,
            window_state_if_set(this),
            event,
            || msg_send![super(this, superclass), sendEvent: event],
        )
    }
}

pub(super) unsafe fn route_send_event(
    this: &AnyObject,
    window_state: Option<Rc<Mutex<MacWindowState>>>,
    event: *mut AnyObject,
    call_super: impl FnOnce(),
) {
    unsafe {
        let Some(window_state) = window_state else {
            return call_super();
        };
        reclaim_root_input_before_key_down(&window_state, this, event);
        if let Some(key_down) = key_down_for_native_view(&window_state, this, event) {
            let key_code: u16 = msg_send![event, keyCode];
            if native_editor_accepts_option(this, &key_down) {
                pass_input_to_gpui(&window_state, PlatformInput::KeySequenceInterrupted);
            } else if offer_key_down_before_native_view(&window_state, key_down) {
                note_key_taken_before_view(&window_state, key_code, true);
                return;
            }
            note_key_taken_before_view(&window_state, key_code, false);
            if NATIVE_VIEW_INPUT_OBSERVER.get().is_some()
                && let Some(event) = event.as_ref()
            {
                let focused = {
                    let first_responder: *mut AnyObject = msg_send![this, firstResponder];
                    window_state.lock().native_views.containing(first_responder)
                };
                note_native_view_input(&window_state, focused, event);
            }
            window_state.lock().native_views.delivering_key_down = true;
            call_super();
            window_state.lock().native_views.delivering_key_down = false;
            return;
        }

        let event_type: NSEventType = msg_send![event, type];
        if event_type == NSEventType::KeyUp {
            let key_code: u16 = msg_send![event, keyCode];
            let was_taken = window_state.try_lock().is_some_and(|mut lock| {
                let taken = &mut lock.native_views.keys_taken_before_view;
                let count = taken.len();
                taken.retain(|taken| *taken != key_code);
                taken.len() != count
            });
            if was_taken {
                if let Some(key_up) = platform_input_from_native(event, None) {
                    pass_input_to_gpui(&window_state, key_up);
                }
                return;
            }
        }
        if event_type == NSEventType::FlagsChanged {
            call_super();
            if let Some(modifiers_changed) = undelivered_modifier_change(&window_state, event) {
                pass_input_to_gpui(&window_state, modifiers_changed);
            }
            return;
        }
        if event_type == NSEventType::MouseMoved {
            let position: NSPoint = msg_send![event, locationInWindow];
            update_pointer_over_view(&window_state, position);
        }
        let clicked = if matches!(
            event_type,
            NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown
        ) {
            let position: NSPoint = msg_send![event, locationInWindow];
            // GPUI knows where its own content leaves a native view uncovered,
            // but not what else AppKit has in front of the view there.
            hit_test_native_view(&window_state, position)
                .and_then(|_| native_view_under_press(&window_state, this, position))
        } else {
            None
        };
        if NATIVE_VIEW_INPUT_OBSERVER.get().is_some()
            && matches!(
                event_type,
                NSEventType::LeftMouseDown | NSEventType::LeftMouseUp
            )
            && let Some(event) = event.as_ref()
        {
            let target = if event_type == NSEventType::LeftMouseDown {
                clicked
            } else {
                let position: NSPoint = msg_send![event, locationInWindow];
                hit_test_native_view(&window_state, position)
                    .and_then(|_| native_view_under_press(&window_state, this, position))
            };
            note_native_view_input(&window_state, target, event);
        }
        let mut call_super = Some(call_super);
        let mut call_super = move || {
            if let Some(call_super) = call_super.take() {
                call_super();
            }
        };
        if crate::fast::composition::send_event(
            this,
            event,
            &mut call_super,
            &window_state,
            clicked,
        ) {
            return;
        }
        if clicked.is_none() {
            let is_release = matches!(
                event_type,
                NSEventType::LeftMouseUp | NSEventType::RightMouseUp | NSEventType::OtherMouseUp
            );
            // GPUI was told of the press, so it is told of the release too, or
            // it would go on treating the button as held.
            let release = is_release
                .then(|| {
                    let button: isize = msg_send![event, buttonNumber];
                    let mut lock = window_state.try_lock()?;
                    lock.native_views
                        .take_button_pressed_in_view(button)
                        .then(|| lock.view_frame())
                })
                .flatten()
                .and_then(|view_frame| platform_input_from_native(event, Some(view_frame)));
            call_super();
            if let Some(release) = release {
                pass_input_to_gpui(&window_state, release);
            }
            return;
        }
        let button: isize = msg_send![event, buttonNumber];
        let view_frame = {
            let mut lock = window_state.lock();
            lock.native_views.clicked = clicked;
            lock.native_views.note_button_pressed_in_view(button);
            lock.view_frame()
        };
        // GPUI goes first, so that focus it moves in response, such as a dismissed
        // popover restoring focus, doesn't take keyboard input back from the view.
        if let Some(mouse_down) = platform_input_from_native(event, Some(view_frame)) {
            pass_input_to_gpui(&window_state, mouse_down);
        }
        call_super();
        window_state.lock().native_views.clicked = None;
    }
}

/// The native view that AppKit delivers a mouse press at this position to, if
/// it delivers it to one.
///
/// # Safety
///
/// `window` must be a live GPUI window, and the window state must be unlocked,
/// because hit-testing calls back into the GPUI view.
pub(super) unsafe fn native_view_under_press(
    window_state: &Rc<Mutex<MacWindowState>>,
    window: &AnyObject,
    position_in_window: NSPoint,
) -> Option<NativeViewId> {
    // SAFETY: The caller guarantees that `window` is live, and its views are live
    // while they are in it.
    let recipient: *mut AnyObject = unsafe {
        let content_view: *mut AnyObject = msg_send![window, contentView];
        if content_view.is_null() {
            return None;
        }
        // The view around the content view holds the titlebar's controls too.
        // It has no superview, so it is asked in the window's coordinates.
        let frame_view: *mut AnyObject = msg_send![content_view, superview];
        let root_view = if frame_view.is_null() {
            content_view
        } else {
            frame_view
        };
        msg_send![root_view, hitTest: position_in_window]
    };
    window_state.try_lock()?.native_views.containing(recipient)
}

/// Notes whether the pointer is over a native view, and has AppKit rebuild the
/// GPUI view's cursor rectangles when that changes.
fn update_pointer_over_view(window_state: &Rc<Mutex<MacWindowState>>, position_in_window: NSPoint) {
    let over_view = hit_test_native_view(window_state, position_in_window).is_some();
    let Some(mut lock) = window_state.try_lock() else {
        return;
    };
    if lock.native_views.pointer_over_view == over_view {
        return;
    }
    lock.native_views.pointer_over_view = over_view;
    let native_window = lock.native_window;
    let gpui_view = lock.native_view.as_ptr();
    drop(lock);
    // SAFETY: The window and the GPUI view are live, and events are sent on the main
    // thread. The state is unlocked in case AppKit rebuilds the rectangles at once,
    // which calls back into the view.
    unsafe {
        let _: () = msg_send![native_window, invalidateCursorRectsForView: gpui_view];
    }
}

/// Notes that a scene was drawn, after which [`check_pointer_after_frame`]
/// looks for the pointer again.
pub(super) fn scene_drawn(state: &mut MacWindowState, scene: &Scene) {
    let views = &mut state.native_views;
    // A scene that shows no view can only take the pointer off one.
    views.drew_since_pointer_check =
        views.pointer_over_view || scene.attached_native_views().next().is_some();
}

/// Looks again for whether the pointer is over a native view, if a scene was
/// drawn since it last moved: something GPUI drew may now be under it, or
/// may have gone from over the view.
///
/// This runs after a frame, not as its scene is drawn, because finding what
/// is under the pointer calls back into the window.
pub(super) fn check_pointer_after_frame(window_state: &Rc<Mutex<MacWindowState>>) {
    let native_window = {
        let Some(mut lock) = window_state.try_lock() else {
            return;
        };
        if !std::mem::take(&mut lock.native_views.drew_since_pointer_check) {
            return;
        }
        lock.native_window
    };
    // SAFETY: The window is live for as long as its state, and frames are
    // drawn on the main thread.
    let position: NSPoint = unsafe { msg_send![native_window, mouseLocationOutsideOfEventStream] };
    update_pointer_over_view(window_state, position);
}

/// Whether a native view sets the cursor, because the pointer is over it.
///
/// The GPUI view lies over every native view, so its own cursor would
/// otherwise replace the one the native view chooses.
pub(super) fn native_view_sets_cursor(state: &MacWindowState) -> bool {
    state.native_views.pointer_over_view && state.native_views.is_showing_any()
}

extern "C" fn make_first_responder(this: &AnyObject, _: Sel, responder: *mut AnyObject) -> Bool {
    let superclass = window_superclass(this);
    // SAFETY: `this` is a live GPUI window and `responder` is null or a live responder.
    unsafe {
        route_make_first_responder(
            this,
            window_state_if_set(this),
            responder,
            || msg_send![super(this, superclass), makeFirstResponder: responder],
        )
    }
}

pub(super) unsafe fn route_make_first_responder(
    this: &AnyObject,
    window_state: Option<Rc<Mutex<MacWindowState>>>,
    responder: *mut AnyObject,
    call_super: impl FnOnce() -> Bool,
) -> Bool {
    unsafe {
        let Some(window_state) = window_state else {
            return call_super();
        };
        // The state is locked while a window is still being set up, before it has native views.
        let Some(lock) = window_state.try_lock() else {
            return call_super();
        };
        let views = &lock.native_views;
        let gpui_view = lock.native_view.as_ptr();
        let native_window = lock.native_window;
        let current: *mut AnyObject = msg_send![this, firstResponder];
        let current = views.holder(current, native_window, gpui_view);
        let requested = views.holder(responder, native_window, gpui_view);
        let focused = views.focused();
        let clicked = views.clicked;
        let requested_is_shown =
            matches!(requested, InputHolder::NativeView(id) if views.shown(id).is_some());
        drop(lock);

        let voice_over_enabled: bool =
            msg_send![&*NSWorkspace::sharedWorkspace(), isVoiceOverEnabled];
        let voice_over_reaches_it = voice_over_enabled && requested_is_shown;
        if !may_take_input(requested, current, focused, clicked, voice_over_reaches_it) {
            return Bool::NO;
        }

        let accepted = call_super();
        if !accepted.as_bool() {
            return accepted;
        }

        if let InputHolder::NativeView(requested) = requested {
            // AppKit reports success even when the view declines to become first
            // responder, which leaves the window itself with keyboard input.
            let took_input = {
                let mut lock = window_state.lock();
                let current: *mut AnyObject = msg_send![this, firstResponder];
                lock.native_views
                    .note_input_request(requested, responder, current)
            };
            if took_input && focused.is_none_or(|focused| focused.id != requested) {
                let callback = window_state.lock().native_views.focused_callback.take();
                if let Some(mut callback) = callback {
                    callback(requested);
                    window_state.lock().native_views.focused_callback = Some(callback);
                }
            }
        }
        // GPUI records a view that took keyboard input as focused when it follows.
        // If it could not, such as while the window's focus is disabled, this takes
        // first responder back so the two never disagree. Anything else that moved
        // first responder away from the view GPUI has focused is undone too, such as
        // AppKit handing it to the window itself, or a full screen transition
        // restoring it to the GPUI view. A view that declined keyboard input isn't
        // asked again, and the GPUI view takes it.
        reconcile_first_responder(&window_state);
        accepted
    }
}

/// Returns the key press `event` describes, if a native view would receive it.
///
unsafe fn reclaim_root_input_before_key_down(
    window_state: &Rc<Mutex<MacWindowState>>,
    window: &AnyObject,
    event: *mut AnyObject,
) {
    unsafe {
        let event_type: NSEventType = msg_send![event, type];
        if event_type != NSEventType::KeyDown {
            return;
        }
        let root_holds_input = {
            let Some(lock) = window_state.try_lock() else {
                return;
            };
            let first_responder: *mut AnyObject = msg_send![window, firstResponder];
            reclaims_before_key_down(lock.native_views.holder(
                first_responder,
                lock.native_window,
                lock.native_view.as_ptr(),
            ))
        };
        if root_holds_input {
            reconcile_first_responder(window_state);
        }
    }
}

/// # Safety
///
/// `window` must be a live GPUI window and `event` a live `NSEvent`.
unsafe fn key_down_for_native_view(
    window_state: &Rc<Mutex<MacWindowState>>,
    window: &AnyObject,
    event: *mut AnyObject,
) -> Option<KeyDownEvent> {
    // SAFETY: The caller guarantees that `window` and `event` are live.
    unsafe {
        let event_type: NSEventType = msg_send![event, type];
        if event_type != NSEventType::KeyDown {
            return None;
        }
        let mut lock = window_state.try_lock()?;
        if lock.native_views.views.is_empty() {
            return None;
        }
        // AppKit can move first responder without asking the window, such as when
        // the responder leaves the view hierarchy. The press belongs to the view
        // GPUI has focused, so first responder is returned to it before routing.
        if lock
            .native_views
            .focused
            .is_some_and(|id| lock.native_views.shown(id).is_some())
        {
            drop(lock);
            reconcile_first_responder(window_state);
            lock = window_state.try_lock()?;
        }
        let first_responder: *mut AnyObject = msg_send![window, firstResponder];
        lock.native_views.containing(first_responder)?;
        let view_frame = lock.view_frame();
        drop(lock);
        match platform_input_from_native(event, Some(view_frame))? {
            PlatformInput::KeyDown(key_down) => Some(key_down),
            _ => None,
        }
    }
}

fn native_editor_accepts_option(window: &AnyObject, event: &KeyDownEvent) -> bool {
    let key = &event.keystroke;
    if !key.modifiers.alt || !crate::fast::ime_key::printable(key) {
        return false;
    }
    unsafe {
        let responder: *mut AnyObject = msg_send![window, firstResponder];
        let responds: Bool = msg_send![responder, respondsToSelector: sel!(inputContext)];
        if !responds.as_bool() {
            return false;
        }
        let context: *mut AnyObject = msg_send![responder, inputContext];
        !context.is_null()
    }
}

/// Records whether GPUI took the press of a key ahead of the native view,
/// which decides where the key's release goes.
fn note_key_taken_before_view(
    window_state: &Rc<Mutex<MacWindowState>>,
    key_code: u16,
    taken: bool,
) {
    let mut lock = window_state.lock();
    let keys = &mut lock.native_views.keys_taken_before_view;
    keys.retain(|key| *key != key_code);
    if taken {
        keys.push(key_code);
    }
}

unsafe fn undelivered_modifier_change(
    window_state: &Rc<Mutex<MacWindowState>>,
    event: *mut AnyObject,
) -> Option<PlatformInput> {
    unsafe {
        let mut lock = window_state.try_lock()?;
        lock.event_callback.as_ref()?;
        let input = platform_input_from_native(event, None)?;
        let PlatformInput::ModifiersChanged(current) = &input else {
            return None;
        };
        if let Some(PlatformInput::ModifiersChanged(previous)) =
            &lock.previous_modifiers_changed_event
            && previous.modifiers == current.modifiers
            && previous.capslock == current.capslock
        {
            return None;
        }
        lock.previous_modifiers_changed_event = Some(input.clone());
        Some(input)
    }
}

/// Offers GPUI a key press that a native view has not seen, and returns whether GPUI used it.
fn offer_key_down_before_native_view(
    window_state: &Rc<Mutex<MacWindowState>>,
    key_down: KeyDownEvent,
) -> bool {
    let Some(mut callback) = window_state
        .lock()
        .native_views
        .key_down_before_callback
        .take()
    else {
        return false;
    };
    let handled = callback(key_down);
    window_state.lock().native_views.key_down_before_callback = Some(callback);
    handled
}

/// Dispatches a key press that no native view used, and returns whether GPUI used it.
///
/// This skips the input method handling a key press gets when the GPUI view
/// has keyboard input, because the native view has already done its own.
fn pass_key_down_to_gpui(window_state: &Rc<Mutex<MacWindowState>>, key_down: KeyDownEvent) -> bool {
    pass_input_to_gpui(window_state, PlatformInput::KeyDown(key_down))
}

/// Dispatches input in GPUI, and returns whether GPUI used it.
fn pass_input_to_gpui(window_state: &Rc<Mutex<MacWindowState>>, input: PlatformInput) -> bool {
    let Some(mut callback) = window_state.lock().event_callback.take() else {
        return false;
    };
    let handled = !callback(input).propagate;
    window_state.lock().event_callback = Some(callback);
    handled
}

/// Lets the native view with keyboard input perform a key equivalent before GPUI.
///
/// AppKit otherwise asks the views in an order that doesn't depend on which
/// one has keyboard input, so that view is asked here, and the containers of
/// the native views keep AppKit's own search out of them.
extern "C" fn window_perform_key_equivalent(
    this: &AnyObject,
    _: Sel,
    event: *mut AnyObject,
) -> Bool {
    let superclass = window_superclass(this);
    // SAFETY: `this` is a live GPUI window and `event` a live `NSEvent`.
    unsafe {
        route_perform_key_equivalent(
            this,
            window_state_if_set(this),
            event,
            || msg_send![super(this, superclass), performKeyEquivalent: event],
        )
    }
}

pub(super) unsafe fn route_perform_key_equivalent(
    this: &AnyObject,
    window_state: Option<Rc<Mutex<MacWindowState>>>,
    event: *mut AnyObject,
    call_super: impl FnOnce() -> Bool,
) -> Bool {
    unsafe {
        let Some(window_state) = window_state else {
            return call_super();
        };
        let Some(key_down) = key_down_for_native_view(&window_state, this, event) else {
            return call_super();
        };
        let delivering_key_down = window_state.lock().native_views.delivering_key_down;
        let editing = native_editor_accepts_option(this, &key_down);
        if !delivering_key_down
            && !editing
            && offer_key_down_before_native_view(&window_state, key_down.clone())
        {
            let key_code: u16 = msg_send![event, keyCode];
            note_key_taken_before_view(&window_state, key_code, true);
            return Bool::YES;
        }

        let view = native_view_with_keyboard_input(&window_state, this);
        window_state.lock().native_views.routing_key_equivalent = true;
        let mut performed = match &view {
            Some(view) => msg_send![&**view, performKeyEquivalent: event],
            None => Bool::NO,
        };
        if !performed.as_bool() {
            // The rest of the window is asked next, such as a control in the titlebar.
            performed = call_super();
        }
        window_state.lock().native_views.routing_key_equivalent = false;
        if editing && performed.as_bool() && !delivering_key_down {
            pass_input_to_gpui(&window_state, PlatformInput::KeySequenceInterrupted);
        }
        if performed.as_bool() || delivering_key_down {
            return performed;
        }
        if editing {
            let _: () = msg_send![this, sendEvent: event];
            return Bool::YES;
        }

        // No view performed it. For a web view that means the page has already
        // seen the key and left it, since a web view claims every key equivalent
        // the first time and sends back the ones its page doesn't use.
        window_state.lock().native_views.passed_up_key_equivalent = Retained::retain(event);
        Bool::new(pass_key_down_to_gpui(&window_state, key_down))
    }
}

/// The attached view that first responder is, or is inside.
///
/// # Safety
///
/// `window` must be a live GPUI window.
pub(super) unsafe fn native_view_with_keyboard_input(
    window_state: &Rc<Mutex<MacWindowState>>,
    window: &AnyObject,
) -> Option<Retained<NSView>> {
    let lock = window_state.try_lock()?;
    // SAFETY: The caller guarantees that `window` is live.
    let first_responder: *mut AnyObject = unsafe { msg_send![window, firstResponder] };
    let id = lock.native_views.containing(first_responder)?;
    let attached = lock.native_views.views.iter().find(|view| view.id == id)?;
    Some(attached.view.clone())
}

/// Gives GPUI a key press that came back up the responder chain unused.
extern "C" fn window_key_down(this: &AnyObject, _: Sel, event: *mut AnyObject) {
    let superclass = window_superclass(this);
    // SAFETY: `this` is a live GPUI window and `event` a live `NSEvent`.
    unsafe {
        route_key_down(
            this,
            window_state_if_set(this),
            event,
            || msg_send![super(this, superclass), keyDown: event],
        )
    }
}

pub(super) unsafe fn route_key_down(
    this: &AnyObject,
    window_state: Option<Rc<Mutex<MacWindowState>>>,
    event: *mut AnyObject,
    call_super: impl FnOnce(),
) {
    unsafe {
        let Some(window_state) = window_state else {
            return call_super();
        };
        let Some(key_down) = key_down_for_native_view(&window_state, this, event) else {
            return call_super();
        };
        let passed_up = window_state
            .lock()
            .native_views
            .passed_up_key_equivalent
            .take();
        let already_passed_up =
            passed_up.is_some_and(|passed_up| ptr::eq(Retained::as_ptr(&passed_up), event));
        if !already_passed_up {
            pass_key_down_to_gpui(&window_state, key_down);
        }
        // The window's own handling of an unused key press is to beep.
    }
}

/// Whether the window is routing the current key equivalent itself.
pub(super) fn is_routing_key_equivalent(window_state: &Rc<Mutex<MacWindowState>>) -> bool {
    window_state
        .try_lock()
        .is_some_and(|lock| lock.native_views.routing_key_equivalent)
}

/// Whether assistive technology should treat the GPUI view as focused, which
/// it isn't while a native view has keyboard input.
pub(super) fn gpui_view_is_focused(state: &MacWindowState) -> bool {
    let native_window = state.native_window();
    if !native_window.isKeyWindow() {
        return false;
    }
    if state.native_views.views.is_empty() {
        return true;
    }
    // SAFETY: The window is live for as long as its state.
    let first_responder: *mut AnyObject = unsafe { msg_send![state.native_window, firstResponder] };
    first_responder == state.native_view.as_ptr()
}

/// Tells the accessibility adapter whether the GPUI view is first responder,
/// which the window does not report correctly while that is changing.
fn update_accessibility_focus(window_state: &Rc<Mutex<MacWindowState>>, is_first_responder: bool) {
    let is_focused = {
        let Some(lock) = window_state.try_lock() else {
            return;
        };
        is_first_responder && lock.native_window().isKeyWindow()
    };
    super::queue_a11y_focus_update(window_state, is_focused);
}

extern "C" fn become_first_responder(this: &AnyObject, _: Sel) -> Bool {
    // SAFETY: `this` is the live GPUI view, whose state outlives it.
    unsafe {
        let accepted: Bool = msg_send![super(this, class!(NSView)), becomeFirstResponder];
        let Some(window_state) = window_state_if_set(this) else {
            return accepted;
        };
        // The state is locked while the window is still being set up.
        let Some(lock) = window_state.try_lock() else {
            return accepted;
        };
        if !accepted.as_bool() || lock.native_views.views.is_empty() {
            return accepted;
        }
        drop(lock);
        update_accessibility_focus(&window_state, true);
        report_held_modifiers_later(window_state);
        accepted
    }
}

pub(super) fn report_held_modifiers_later(window_state: Rc<Mutex<MacWindowState>>) {
    let Some(executor) = window_state
        .try_lock()
        .map(|lock| lock.foreground_executor.clone())
    else {
        return;
    };
    executor
        .spawn(async move {
            let event = PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers: current_modifiers(),
                capslock: current_capslock(),
            });
            let mut lock = window_state.lock();
            let unchanged = matches!(
                (&lock.previous_modifiers_changed_event, &event),
                (
                    Some(PlatformInput::ModifiersChanged(previous)),
                    PlatformInput::ModifiersChanged(current),
                ) if previous.modifiers == current.modifiers
                    && previous.capslock == current.capslock
            );
            if unchanged {
                return;
            }
            let Some(mut callback) = lock.event_callback.take() else {
                return;
            };
            lock.previous_modifiers_changed_event = Some(event.clone());
            drop(lock);
            callback(event);
            window_state.lock().event_callback = Some(callback);
        })
        .detach();
}

extern "C" fn resign_first_responder(this: &AnyObject, _: Sel) -> Bool {
    // SAFETY: `this` is the live GPUI view, whose state outlives it.
    unsafe {
        let accepted: Bool = msg_send![super(this, class!(NSView)), resignFirstResponder];
        let Some(window_state) = window_state_if_set(this) else {
            return accepted;
        };
        let has_native_views = window_state
            .try_lock()
            .is_some_and(|lock| !lock.native_views.views.is_empty());
        if accepted.as_bool() && has_native_views {
            // Keyboard input is leaving GPUI, so an unfinished composition ends here,
            // as it would in a native text view.
            with_input_handler(this, |input_handler| input_handler.unmark_text());
            let input_context: *mut AnyObject = msg_send![this, inputContext];
            let _: () = msg_send![input_context, discardMarkedText];
            update_accessibility_focus(&window_state, false);
        }
        accepted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn backdrop_holes_keep_each_rounded_corner_in_window_points() {
        let pane = [10., 20., 200., 100.];
        assert_eq!(backdrop_hole(pane, [0.; 4]), Some(pane));
        assert_eq!(
            backdrop_hole(pane, [8.2, 4., 6.1, 3.]),
            Some([19., 27., 184., 84.])
        );
        assert_eq!(
            backdrop_hole([0.5, 0.5, 100., 50.], [1.; 4]),
            Some([2., 2., 97., 47.])
        );
        assert_eq!(backdrop_hole(pane, [50.; 4]), None);
    }

    #[test]
    fn unchanged_materials_reject_moved_views_holes_appearance_and_new_paint() {
        let bounds = Bounds {
            origin: point(ScaledPixels(20.), ScaledPixels(20.)),
            size: size(ScaledPixels(60.), ScaledPixels(40.)),
        };
        let mut scene = Scene::default();
        scene.native_views.push(native_view(bounds, bounds));
        let appearance = gpui::BackdropAppearance::Dark;
        let materials = Materials {
            appearance,
            backdrop: false,
            glass: vec![],
            effects: vec![],
            holes: vec![],
            backings: vec![],
            attachments: vec![],
            views: material_views(&scene).collect(),
        };
        assert!(materials.matches_scene(&scene, appearance));
        assert!(!materials.matches_scene(&scene, gpui::BackdropAppearance::Light));
        scene.native_holes.push((1, bounds));
        assert!(!materials.matches_scene(&scene, appearance));
        scene.native_holes.clear();
        scene.native_views[0].bounds.size.width = ScaledPixels(55.);
        assert!(!materials.matches_scene(&scene, appearance));
        scene.native_views[0].bounds = bounds;
        assert!(materials.matches_scene(&scene, appearance));
        scene.quads.push(gpui::Quad {
            order: 5,
            bounds,
            background: gpui::white().into(),
            content_mask: gpui::ContentMask { bounds },
            ..Default::default()
        });
        assert!(!materials.matches_scene(&scene, appearance));
    }

    #[test]
    fn page_promotion_tracks_clipped_overlays_and_native_siblings() {
        let rect = |x, y, w, h| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(w), ScaledPixels(h)),
        };
        let page = rect(100., 30., 700., 570.);
        let mut scene = Scene::default();
        let mut quad = gpui::Quad {
            order: 2,
            bounds: page,
            background: gpui::white().into(),
            content_mask: gpui::ContentMask { bounds: page },
            ..Default::default()
        };
        scene.quads.push(quad);
        assert!(!has_overlay_above(&scene, 2, page));
        quad.order = 3;
        for (name, bounds) in [
            ("command bar", rect(200., 80., 400., 300.)),
            ("find bar", rect(550., 30., 250., 40.)),
            ("popover", rect(90., 20., 230., 80.)),
            ("hover card", rect(60., 100., 160., 120.)),
            ("toast", rect(300., 550., 200., 40.)),
            ("floating sidebar", rect(0., 0., 200., 600.)),
        ] {
            scene.quads[0] = gpui::Quad { bounds, ..quad };
            assert!(has_overlay_above(&scene, 2, page), "{name}");
        }
        scene.quads[0].content_mask.bounds = rect(0., 0., 100., 600.);
        assert!(!has_overlay_above(&scene, 2, page));
        let mut sibling = native_view(page, page);
        sibling.order = 3;
        scene.native_views.push(sibling);
        assert!(has_overlay_above(&scene, 2, page));
        let mut grouped = Scene::default();
        grouped.insert_primitive(native_view(page, page));
        grouped.push_group(0.5);
        grouped.insert_primitive(quad);
        grouped.pop_group();
        grouped.finish();
        let order = grouped.attached_native_views().next().unwrap().order;
        assert!(has_overlay_above(&grouped, order, page));
        let materials = glass_and_material_scene(180.);
        assert!(has_overlay_above(&materials, 1, rect(200., 45., 20., 20.)));
        assert!(has_overlay_above(&materials, 2, page));
        assert!(!has_overlay_above(&materials, 3, page));
    }

    #[test]
    fn promoted_pages_leave_edge_hit_routing_to_gpui() {
        unsafe {
            let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(200., 100.));
            let make = |class: &'static AnyClass| -> Retained<NSView> {
                msg_send![msg_send![class, alloc], initWithFrame: frame]
            };
            let host = make(class!(NSView));
            let gpui = make(class!(NSView));
            let container = make(container_class());
            let page = make(class!(NSView));
            container.addSubview(&page);
            host.addSubview(&gpui);
            host.addSubview(&container);
            for x in [1., 100., 199.] {
                let point = NSPoint::new(x, 50.);
                let hit: *const NSView = msg_send![&*host, hitTest: point];
                assert_eq!(hit, Retained::as_ptr(&gpui));
                assert_eq!(
                    hit_test_container(&container, &page, point).cast_const(),
                    Retained::as_ptr(&page).cast()
                );
            }
        }
    }

    #[test]
    fn placement_clips_a_view_to_its_content_mask() {
        let scaled = |x: f32, y: f32, width: f32, height: f32| Bounds {
            origin: point(ScaledPixels::from(x), ScaledPixels::from(y)),
            size: size(ScaledPixels::from(width), ScaledPixels::from(height)),
        };
        // A 400 by 300 point GPUI view at twice the scale, 10 points above the
        // bottom of the content view.
        let gpui_frame = [0., 10., 400., 300.];
        let bounds = scaled(100., 40., 200., 400.);
        let place = |mask| Placement::new(&native_view(bounds, mask), 2., gpui_frame);

        let unclipped = place(scaled(0., 0., 800., 600.));
        assert_eq!(
            unclipped,
            Some(Placement {
                container: [50., 90., 100., 200.],
                bounds: [100., 200.],
                view: [0., 0., 100., 200.],
                alpha: 1.,
                layer: None,
                round_visible_clip: false,
            })
        );

        // Clipping the top 60 and left 20 pixels shrinks the container, and the
        // view keeps its size and stays where it was in the window.
        let clipped = place(scaled(120., 100., 800., 600.));
        assert_eq!(
            clipped,
            Some(Placement {
                container: [60., 90., 90., 170.],
                bounds: [90., 170.],
                view: [-10., 0., 100., 200.],
                alpha: 1.,
                layer: None,
                round_visible_clip: false,
            })
        );

        for (edge, width) in [(120., 90.), (150., 75.)] {
            let mut native = native_view(bounds, scaled(edge, 100., 800., 600.));
            native.round_visible_clip = true;
            let placement = Placement::new(&native, 2., gpui_frame).unwrap();
            assert_eq!(placement.view[2..], [100., 200.]);
            assert_eq!(placement.mask_view(), [0., 0., width, 170.]);
        }

        let hidden = place(scaled(0., 500., 800., 100.));
        assert_eq!(hidden, None);
    }

    #[test]
    fn keyboard_input_follows_gpui_focus_except_from_views_gpui_did_not_attach() {
        use first_responder::InputHolder::{GpuiView, NativeView, Other, Window};
        let shown = focused(1, true);
        let hidden = focused(1, false);
        let to_view = Some(InputTarget::NativeView(id(1)));
        let to_gpui = Some(InputTarget::GpuiView);
        for (focused, current, moves_to) in [
            // Focusing a native view gives it keyboard input, wherever that was.
            (shown, GpuiView, to_view),
            (shown, Window, to_view),
            (shown, NativeView(id(2)), to_view),
            (shown, NativeView(id(1)), None),
            // Focusing GPUI's own content takes it back.
            (None, NativeView(id(1)), to_gpui),
            (None, Window, to_gpui),
            (None, GpuiView, None),
            // So does hiding the focused view.
            (hidden, NativeView(id(1)), to_gpui),
            (hidden, GpuiView, None),
            // A control GPUI knows nothing about keeps it either way.
            (shown, Other, None),
            (None, Other, None),
        ] {
            assert_eq!(
                input_target_for_focus(focused, current),
                moves_to,
                "focused: {focused:?}, current: {current:?}"
            );
        }
    }

    #[test]
    fn views_take_keyboard_input_only_when_gpui_focus_a_click_or_voice_over_allows() {
        use first_responder::InputHolder::{GpuiView, NativeView, Other};
        let (view, view_2) = (NativeView(id(1)), NativeView(id(2)));
        let (shown, hidden) = (focused(1, true), focused(1, false));
        let (click, click_2) = (Some(id(1)), Some(id(2)));

        // A page asking on its own is refused, as is a view other than the one
        // GPUI focused or the one being clicked.
        assert!(!may_take_input(view, GpuiView, None, None, false));
        assert!(!may_take_input(view_2, GpuiView, shown, None, false));
        assert!(!may_take_input(view, GpuiView, None, click_2, false));
        // GPUI's focus allows it, even before the view is shown. So do a click
        // on the view and VoiceOver's cursor.
        assert!(may_take_input(view, GpuiView, shown, None, false));
        assert!(may_take_input(view, GpuiView, hidden, None, false));
        assert!(may_take_input(view, GpuiView, None, click, false));
        assert!(may_take_input(view, GpuiView, None, None, true));

        // AppKit offers the GPUI view every press inside it, which is refused
        // while the focused native view is shown and has keyboard input.
        assert!(!may_take_input(GpuiView, view, shown, None, false));
        // It is accepted once GPUI's focus has left the view, while the view is
        // being hidden, and from a view that isn't the focused one.
        assert!(may_take_input(GpuiView, view, None, None, false));
        assert!(may_take_input(GpuiView, view, hidden, None, false));
        assert!(may_take_input(GpuiView, view_2, shown, None, false));

        // A control GPUI did not attach takes it freely.
        assert!(may_take_input(Other, view, shown, None, false));
    }

    #[test]
    fn a_view_that_declines_keyboard_input_leaves_it_with_the_gpui_view() {
        use first_responder::InputHolder::{GpuiView, NativeView, Window};
        let declined = Some(FocusedNativeView {
            id: id(1),
            shown: true,
            declined: true,
        });
        // AppKit leaves the window itself with keyboard input when a view
        // declines it. Asking the view again would never end.
        assert_eq!(
            input_target_for_focus(declined, Window),
            Some(InputTarget::GpuiView)
        );
        assert_eq!(input_target_for_focus(declined, GpuiView), None);
        // The view can still take keyboard input itself, such as on a click.
        assert!(may_take_input(
            NativeView(id(1)),
            GpuiView,
            declined,
            Some(id(1)),
            false
        ));
    }

    #[test]
    fn gpui_is_owed_the_release_of_each_button_pressed_in_a_native_view() {
        let mut views = NativeViews::default();
        views.note_button_pressed_in_view(0);
        views.note_button_pressed_in_view(1);
        // Releasing one button leaves the other held.
        assert!(views.take_button_pressed_in_view(0));
        assert!(!views.take_button_pressed_in_view(0));
        assert!(views.take_button_pressed_in_view(1));
        // A button pressed elsewhere reaches GPUI the usual way.
        assert!(!views.take_button_pressed_in_view(2));
    }

    #[test]
    fn stacking_puts_shown_views_between_the_gpui_view_and_everything_else() {
        // The views are only compared by address.
        let views = [0u8; 6];
        let [gpui_view, front, back, hidden, behind, above] =
            [0, 1, 2, 3, 4, 5].map(|index| NonNull::from(&views[index]).cast::<NSView>());
        // AppKit draws later subviews in front, and sorts ascending.
        let mut back_to_front = [front, behind, gpui_view, hidden, above, back];
        let mut stacking = Stacking {
            promoted: Vec::new(),
            ranks: Default::default(),
            gpui_view: gpui_view.as_ptr(),
            front_to_back: vec![front.as_ptr(), back.as_ptr()],
            attached: vec![hidden.as_ptr(), back.as_ptr(), front.as_ptr()],
            back_layers: Vec::new(),
            current: back_to_front
                .iter()
                .map(|view| view.as_ptr().cast_const())
                .collect(),
        };

        back_to_front.sort_by(|first, second| {
            // SAFETY: `stacking` outlives the call, which never reads the views.
            let order = unsafe { compare_stacking(*first, *second, (&raw mut stacking).cast()) };
            match order {
                NSComparisonResult::Ascending => std::cmp::Ordering::Less,
                NSComparisonResult::Same => std::cmp::Ordering::Equal,
                NSComparisonResult::Descending => std::cmp::Ordering::Greater,
            }
        });
        // Views that aren't native views stay on their side of the GPUI view.
        assert_eq!(
            back_to_front,
            [behind, hidden, back, front, gpui_view, above]
        );
        stacking.promoted.push(front.as_ptr());
        back_to_front.sort_by_key(|view| stacking.rank(view.as_ptr()));
        assert_eq!(
            back_to_front,
            [behind, hidden, back, gpui_view, front, above]
        );
        stacking.promoted.clear();
        back_to_front.sort_by_key(|view| stacking.rank(view.as_ptr()));
        assert_eq!(
            back_to_front,
            [behind, hidden, back, front, gpui_view, above]
        );
    }

    #[test]
    fn stacking_keeps_backdrop_layers_beneath_glass_and_native_views() {
        let views = [0u8; 7];
        let [gpui_view, web, glass, blur, overlay, stray, spare] =
            [0, 1, 2, 3, 4, 5, 6].map(|index| NonNull::from(&views[index]).cast::<NSView>());
        let mut back_to_front = [web, gpui_view, glass, stray, overlay, spare, blur];
        let mut stacking = Stacking {
            promoted: Vec::new(),
            ranks: Default::default(),
            gpui_view: gpui_view.as_ptr(),
            front_to_back: vec![glass.as_ptr(), web.as_ptr()],
            attached: vec![web.as_ptr(), glass.as_ptr(), spare.as_ptr()],
            back_layers: vec![blur.as_ptr(), overlay.as_ptr()],
            current: back_to_front
                .iter()
                .map(|view| view.as_ptr().cast_const())
                .collect(),
        };
        back_to_front.sort_by(|first, second| {
            let order = unsafe { compare_stacking(*first, *second, (&raw mut stacking).cast()) };
            match order {
                NSComparisonResult::Ascending => std::cmp::Ordering::Less,
                NSComparisonResult::Same => std::cmp::Ordering::Equal,
                NSComparisonResult::Descending => std::cmp::Ordering::Greater,
            }
        });
        assert_eq!(
            back_to_front,
            [blur, overlay, spare, web, glass, gpui_view, stray]
        );
    }

    #[test]
    fn visual_effects_stack_with_glass_and_native_views_in_paint_order() {
        let effects = vec![(2, "sidebar material"), (5, "hud")];
        let glass = vec![(1, "tile"), (4, "popover")];
        let native = vec![(3, "page")];
        assert_eq!(
            merge_by_order(merge_units(effects, glass), native),
            ["tile", "sidebar material", "page", "popover", "hud"]
        );
    }

    #[test]
    fn a_fading_material_painted_after_a_page_stacks_above_it_and_beneath_later_glass() {
        let window = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(800.), ScaledPixels(600.)),
        };
        let panel = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(240.), ScaledPixels(600.)),
        };
        let mut scene = Scene::default();
        scene.insert_primitive(native_view(window, window));
        scene.insert_visual_effect(gpui::VisualEffectRegion {
            id: 1,
            order: 0,
            bounds: panel,
            content_mask: window,
            continuous: false,
            corner_radii: gpui::Corners::default(),
            material: gpui::VisualEffectMaterial::Raw(29),
            blending: gpui::VisualEffectBlending::BehindWindow,
            state: gpui::VisualEffectState::Active,
            emphasized: true,
            appearance: gpui::BackdropAppearance::Dark,
            layers: None,
            alpha: 0.5,
            triangle: None,
        });
        scene.insert_primitive(gpui::Quad {
            bounds: Bounds {
                origin: point(ScaledPixels(20.), ScaledPixels(20.)),
                size: size(ScaledPixels(40.), ScaledPixels(40.)),
            },
            content_mask: gpui::ContentMask { bounds: window },
            ..gpui::Quad::default()
        });
        scene.insert_liquid_glass(gpui::LiquidGlassRegion {
            id: 2,
            order: 0,
            bounds: Bounds {
                origin: point(ScaledPixels(40.), ScaledPixels(40.)),
                size: size(ScaledPixels(100.), ScaledPixels(60.)),
            },
            content_mask: window,
            corner_radius: ScaledPixels(20.),
            tint: None,
            style: gpui::LiquidGlassStyle::Regular,
            group_id: None,
            alpha: 1.,
            triangle: None,
        });
        scene.finish();

        let page = scene.attached_native_views().next().unwrap().order;
        let material = &scene.visual_effect_regions[0];
        let content = scene.quads[0].order;
        let glass = scene.liquid_glass_regions[0].order;
        assert!(page < material.order);
        assert!(material.order < content);
        assert!(material.order < glass);
        assert_eq!(material.alpha, 0.5);

        let layout = GlassLayout::new(
            &scene.liquid_glass_regions,
            glass_occluders(&scene),
            2.,
            [0., 0., 400., 300.],
            gpui::BackdropAppearance::Dark,
        );
        let effects = EffectLayout::new(&scene.visual_effect_regions, 2., [0., 0., 400., 300.]);
        assert!(!effects.is_empty());
        let glass_units = layout.units(&["glass"], &["glass group"]);
        assert_eq!(
            merge_by_order(
                merge_units(vec![(material.order, "material")], glass_units),
                vec![(page, "page")]
            ),
            ["page", "material", "glass"]
        );
    }

    #[test]
    fn glass_and_native_views_stack_in_paint_order() {
        let glass = vec![(1, "sidebar tile"), (4, "popover"), (6, "peek")];
        let native = vec![(1, "page"), (4, "devtools"), (5, "pip")];
        assert_eq!(
            merge_by_order(glass, native),
            ["sidebar tile", "page", "popover", "devtools", "pip", "peek"]
        );
        assert_eq!(merge_by_order(Vec::<(u32, u8)>::new(), vec![(2, 7)]), [7]);
    }

    fn glass_and_material_scene(material_x: f32) -> Scene {
        let rect = |x: f32| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(40.)),
            size: size(ScaledPixels(100.), ScaledPixels(60.)),
        };
        let window = Bounds {
            origin: point(ScaledPixels(0.), ScaledPixels(0.)),
            size: size(ScaledPixels(800.), ScaledPixels(600.)),
        };
        let glass = |id, order, x| gpui::LiquidGlassRegion {
            id,
            order,
            bounds: rect(x),
            content_mask: window,
            corner_radius: ScaledPixels(20.),
            tint: None,
            style: gpui::LiquidGlassStyle::Regular,
            group_id: Some(9),
            alpha: 1.,
            triangle: None,
        };
        let mut scene = Scene::default();
        scene.liquid_glass_regions = vec![glass(1, 1, 0.), glass(2, 3, 400.)];
        scene.visual_effect_regions = vec![gpui::VisualEffectRegion {
            id: 1,
            order: 2,
            bounds: rect(material_x),
            content_mask: window,
            continuous: false,
            corner_radii: gpui::Corners::default(),
            material: gpui::VisualEffectMaterial::HudWindow,
            blending: gpui::VisualEffectBlending::WithinWindow,
            state: gpui::VisualEffectState::Active,
            emphasized: false,
            appearance: gpui::BackdropAppearance::System,
            layers: None,
            alpha: 1.,
            triangle: None,
        }];
        scene
    }

    fn stack_glass_over_material(scene: &Scene) -> Vec<&'static str> {
        let layout = GlassLayout::with_groups(
            &scene.liquid_glass_regions,
            glass_occluders(scene),
            2.,
            [0., 0., 800., 600.],
            gpui::BackdropAppearance::Dark,
            true,
        );
        let glass = layout.units(&["glass a", "glass b"], &["first group", "second group"]);
        merge_by_order(merge_units(vec![(2, "material")], glass), Vec::new())
    }

    #[test]
    fn a_material_painted_over_grouped_glass_splits_the_group_beneath_it() {
        let scene = glass_and_material_scene(0.);
        assert_eq!(
            stack_glass_over_material(&scene),
            ["first group", "material", "second group"]
        );
    }

    #[test]
    fn a_material_painted_between_grouped_glass_without_overlapping_it_keeps_the_group_like_a_native_view()
     {
        let scene = glass_and_material_scene(200.);
        assert_eq!(
            stack_glass_over_material(&scene),
            ["material", "first group"]
        );
    }

    #[test]
    fn corner_shape_rounds_whole_views_and_masks_clipped_ones() {
        let whole = Placement {
            container: [50., 90., 100., 200.],
            bounds: [100., 200.],
            view: [0., 0., 100., 200.],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        };
        assert_eq!(
            CornerShape::new(&whole, [10.; 4]),
            CornerShape::Rounded {
                radius: 10.,
                corners: 15
            }
        );
        assert_eq!(CornerShape::new(&whole, [0.; 4]), CornerShape::Square);
        assert_eq!(
            CornerShape::new(&whole, [400.; 4]),
            CornerShape::Rounded {
                radius: 50.,
                corners: 15
            }
        );
        assert_eq!(
            CornerShape::new(&whole, [0., 0., 10., 10.]),
            CornerShape::Rounded {
                radius: 10.,
                corners: 1 | 2
            }
        );

        let clipped = Placement {
            container: [60., 90., 90., 170.],
            bounds: [90., 170.],
            view: [-10., 0., 100., 200.],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        };
        assert_eq!(
            CornerShape::new(&clipped, [10., 10., 0., 0.]),
            CornerShape::Masked {
                frame: [-10., 0., 100., 200.],
                radius: 10.,
                corners: 4 | 8,
            }
        );

        assert_eq!(
            CornerShape::new(&whole, [4., 24., 0., f64::NAN]),
            CornerShape::Shaped {
                container: [100., 200.],
                frame: [0., 0., 100., 200.],
                radii: [4., 24., 0., 0.],
            }
        );
    }

    #[test]
    fn a_press_gpui_routes_beneath_a_rounded_view_reaches_the_view_beneath() {
        unsafe {
            let make = |x: f64, y: f64, size: f64| -> (Retained<NSView>, Retained<NSView>) {
                let container: Retained<NSView> = msg_send![container_class(), new];
                let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(size, size));
                let _: () = msg_send![&*container, setFrame: frame];
                let inner: Retained<NSView> = msg_send![class!(NSView), new];
                let bounds = NSRect::new(NSPoint::new(0., 0.), NSSize::new(size, size));
                let _: () = msg_send![&*inner, setFrame: bounds];
                container.addSubview(&inner);
                (container, inner)
            };
            let renderer: Retained<NSView> = msg_send![class!(NSView), new];
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(200., 200.));
            let _: () = msg_send![&*content, setFrame: frame];
            let (lower, lower_inner) = make(0., 0., 100.);
            let (upper, upper_inner) = make(60., 60., 40.);
            CornerShape::new(
                &Placement {
                    container: [60., 60., 40., 40.],
                    bounds: [40., 40.],
                    view: [0., 0., 40., 40.],
                    alpha: 1.,
                    layer: None,
                    round_visible_clip: false,
                },
                [20.; 4],
            )
            .apply(&upper);
            let whole = NSRect::new(NSPoint::new(0., 0.), NSSize::new(100., 100.));
            let _: () = msg_send![&*renderer, setFrame: whole];
            lower_inner.addSubview(&renderer);
            content.addSubview(&lower);
            content.addSubview(&upper);
            let corner = NSPoint::new(61., 99.);
            let appkit: *mut AnyObject = msg_send![super(&*upper, class!(NSView)), hitTest: corner];
            assert_eq!(
                appkit,
                Retained::as_ptr(&upper_inner) as *mut AnyObject,
                "AppKit ignores the rounded mask"
            );
            let renderer_view = Retained::as_ptr(&renderer) as *mut AnyObject;
            assert_eq!(
                hit_test_container(&lower, &lower_inner, corner),
                renderer_view
            );
            let mut missed = 0;
            for edge in [
                NSPoint::new(100., 99.),
                NSPoint::new(40., 100.),
                NSPoint::new(40., 0.),
            ] {
                let lower_edge: *mut AnyObject =
                    msg_send![super(&*lower, class!(NSView)), hitTest: edge];
                missed += usize::from(lower_edge.is_null());
                assert_eq!(
                    hit_test_container(&lower, &lower_inner, edge),
                    renderer_view,
                    "a press on the edge reaches the interactive view inside"
                );
            }
            assert!(missed >= 2, "AppKit leaves out the far edges");
        }
    }

    #[test]
    fn rounded_corners_are_left_out_of_hit_testing() {
        let size = [100., 200.];
        let radii = [4., 24., 0., 400.];
        assert!(rounded_rect_contains(size, radii, [50., 100.]));
        assert!(rounded_rect_contains(size, radii, [1.5, 198.5]));
        assert!(!rounded_rect_contains(size, radii, [0.5, 199.5]));
        assert!(!rounded_rect_contains(size, radii, [98., 198.]));
        assert!(rounded_rect_contains(size, radii, [90., 190.]));
        assert!(rounded_rect_contains(size, radii, [99.9, 0.1]));
        assert!(!rounded_rect_contains(size, radii, [2., 2.]));
        assert!(rounded_rect_contains(size, radii, [50., 50.]));
        assert!(!rounded_rect_contains(size, radii, [-1., 100.]));
        assert!(!rounded_rect_contains(size, radii, [50., 200.5]));
        assert!(rounded_rect_contains(size, [0.; 4], [0., 0.]));
    }

    fn native_view(bounds: Bounds<ScaledPixels>, mask: Bounds<ScaledPixels>) -> PaintNativeView {
        PaintNativeView::new(
            id(1),
            gpui::HitboxId::placeholder(),
            bounds,
            gpui::ContentMask { bounds: mask },
            gpui::Hsla::default(),
        )
    }

    #[test]
    fn a_view_left_warped_by_an_earlier_attachment_joins_flat_and_opaque() {
        unsafe {
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            page.setWantsLayer(true);
            page.setAlphaValue(0.4);
            clear_view_warp(&page);
            assert_eq!(page.alphaValue(), 1.);
        }
    }

    #[test]
    fn a_warp_is_cleared_even_after_the_page_leaves_its_container() {
        unsafe {
            let container = new_container();
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            page.setWantsLayer(true);
            page.setAlphaValue(0.3);
            apply_warp_job(
                &page,
                &container,
                &Placement::HIDDEN,
                WarpJob::Clear,
                [0.; 4],
            );
            assert_eq!(page.alphaValue(), 1.);
            page.setAlphaValue(0.3);
            let warp = gpui::NativeViewWarp {
                stage: gpui::Bounds::new(
                    point(gpui::px(0.), gpui::px(0.)),
                    size(gpui::px(10.), gpui::px(10.)),
                ),
                backdrop: gpui::Hsla::default(),
                opacity: 0.5,
                rows: 1,
                columns: 1,
                to: vec![point(gpui::px(0.), gpui::px(0.)); 4],
                underlay: None,
            };
            apply_warp_job(
                &page,
                &container,
                &Placement::HIDDEN,
                WarpJob::Apply(warp, true),
                [0.; 4],
            );
            assert_eq!(page.alphaValue(), 0.3);
        }
    }

    #[test]
    fn placement_scales_a_view_through_its_container_at_its_layout_size() {
        let scaled = |x: f32, y: f32, width: f32, height: f32| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        };
        // A 100 by 200 point view at twice the scale, shown at half size
        // about the center of where it is laid out, and faded.
        let mut half = native_view(scaled(150., 140., 100., 200.), scaled(0., 0., 800., 600.));
        half.layout_size = size(ScaledPixels(200.), ScaledPixels(400.));
        half.scale = 0.5;
        half.opacity = 0.4;
        let gpui_frame = [0., 10., 400., 300.];
        assert_eq!(
            Placement::new(&half, 2., gpui_frame),
            Some(Placement {
                container: [75., 140., 50., 100.],
                bounds: [100., 200.],
                view: [0., 0., 100., 200.],
                alpha: f64::from(0.4f32),
                layer: None,
                round_visible_clip: false,
            })
        );

        // Clipped, the view stays at its layout size and the container's
        // bounds take in only what shows.
        half.content_mask.bounds = scaled(0., 0., 800., 240.);
        assert_eq!(
            Placement::new(&half, 2., gpui_frame),
            Some(Placement {
                container: [75., 190., 50., 50.],
                bounds: [100., 100.],
                view: [0., -100., 100., 200.],
                alpha: f64::from(0.4f32),
                layer: None,
                round_visible_clip: false,
            })
        );
    }

    #[test]
    fn a_layer_scaled_view_keeps_its_bounds_and_scales_through_its_container_layer() {
        let scaled = |x: f32, y: f32, width: f32, height: f32| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        };
        let mut half = native_view(scaled(150., 140., 100., 200.), scaled(0., 0., 800., 600.));
        half.layout_size = size(ScaledPixels(200.), ScaledPixels(400.));
        half.scale = 0.5;
        half.scales_by_layer = true;
        let placement = Placement::new(&half, 2., [0., 10., 400., 300.]).expect("shown");
        assert_eq!(
            placement,
            Placement {
                container: [50., 90., 100., 200.],
                bounds: [100., 200.],
                view: [0., 0., 100., 200.],
                alpha: 1.,
                layer: Some(LayerScale {
                    scale: [0.5, 0.5],
                    center: [50., 100.],
                    clip: [0., 0., 100., 200.],
                }),
                round_visible_clip: false,
            }
        );
        assert_eq!(
            CornerShape::new(&placement, [10.; 4]),
            CornerShape::Masked {
                frame: [0., 0., 100., 200.],
                radius: 10.,
                corners: 15
            },
            "the mask sits in pre-sublayerTransform coordinates so sublayerTransform scales it once with the view"
        );
        assert_eq!(
            CornerShape::new(&placement, [0.; 4]),
            CornerShape::Masked {
                frame: [0., 0., 100., 200.],
                radius: 0.,
                corners: 15
            },
            "a square layer-scaled view still clips to its pre-transform clip rect"
        );
        let mut clipped = half;
        clipped.content_mask.bounds = scaled(150., 140., 50., 200.);
        let clipped_placement =
            Placement::new(&clipped, 2., [0., 10., 400., 300.]).expect("clipped");
        assert_eq!(
            CornerShape::new(&clipped_placement, [10.; 4]),
            CornerShape::Clipped {
                clip: [0., 0., 50., 200.],
                frame: [0., 0., 100., 200.],
                radii: [10.; 4],
            },
            "a content mask clip maps into pre-sublayerTransform coordinates and intersects with the unscaled rounded card"
        );
        let mut stretched = half;
        stretched.axis_scale = point(2., 1.);
        assert_eq!(
            Placement::new(&stretched, 2., [0., 10., 400., 300.])
                .and_then(|placement| placement.layer),
            None,
            "an uneven scale keeps bounds scaling, so the mask and GPUI's hit test agree"
        );
        unsafe {
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            content.setFrame(NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.)));
            let container: Retained<NSView> = msg_send![container_class(), new];
            let _: () = msg_send![&*container, setClipsToBounds: true];
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            container.addSubview(&page);
            content.addSubview(&container);
            place(&container, &page, &placement);
            let seen = page.convertRect_toView(page.bounds(), Some(&content));
            assert_eq!(
                (seen.size.width, seen.size.height),
                (100., 200.),
                "a view that measures itself in window points still sees its layout size"
            );
            let visible = page.visibleRect();
            assert_eq!(
                (
                    visible.origin.x,
                    visible.origin.y,
                    visible.size.width,
                    visible.size.height
                ),
                (0., 0., 100., 200.),
                "a clipping container keeps the whole unscaled page visible before sublayerTransform"
            );
            let layer: *mut AnyObject = msg_send![&*container, layer];
            assert!(!layer.is_null(), "the container is layer backed");
            let bounds: NSRect = msg_send![layer, bounds];
            let anchor_point: NSPoint = msg_send![layer, anchorPoint];
            let anchor = [
                bounds.origin.x + anchor_point.x * bounds.size.width,
                bounds.origin.y + anchor_point.y * bounds.size.height,
            ];
            let transform: LayerTransform = msg_send![layer, sublayerTransform];
            assert_eq!(
                transform,
                LayerTransform::scaled_about([0.5, 0.5], [50., 100.], anchor)
            );
            let map = |p: [f64; 2]| {
                [
                    anchor[0] + transform.0[0] * (p[0] - anchor[0]) + transform.0[12],
                    anchor[1] + transform.0[5] * (p[1] - anchor[1]) + transform.0[13],
                ]
            };
            assert_eq!(
                map([50., 100.]),
                [50., 100.],
                "the scale is about the view's centre"
            );
            assert_eq!(
                map([0., 0.]),
                [25., 50.],
                "the view's corner lands on what shows"
            );
            assert_eq!(
                map([100., 200.]),
                [75., 150.],
                "the view's far corner lands on what shows"
            );

            page.setWantsLayer(true);
            let page_layer: Retained<AnyObject> = msg_send![&*page, layer];
            set_layer_color(&page_layer, Some(&NSColor::redColor()));

            let render_red_bounds = |target: &NSView, width: usize, height: usize| {
                let mut pixels = vec![0u8; width * height * 4];
                let space = objc2_core_graphics::CGColorSpace::new_device_rgb().unwrap();
                let ctx = objc2_core_graphics::CGBitmapContextCreate(
                    pixels.as_mut_ptr().cast(),
                    width,
                    height,
                    8,
                    width * 4,
                    Some(&space),
                    objc2_core_graphics::CGImageAlphaInfo::PremultipliedLast.0,
                )
                .unwrap();
                let target_layer: *mut AnyObject = msg_send![target, layer];
                let _: () = msg_send![target_layer, renderInContext: &*ctx];
                let mut min_x = width;
                let mut max_x = 0usize;
                let mut min_y = height;
                let mut max_y = 0usize;
                let mut count = 0usize;
                for y in 0..height {
                    for x in 0..width {
                        let i = (y * width + x) * 4;
                        if pixels[i] > 180 && pixels[i + 3] > 180 {
                            min_x = min_x.min(x);
                            max_x = max_x.max(x);
                            min_y = min_y.min(y);
                            max_y = max_y.max(y);
                            count += 1;
                        }
                    }
                }
                assert!(count > 0, "rendered layer produced no red pixels");
                let red_at = |x: usize, y: usize| pixels[(y * width + x) * 4];
                let corner_red = red_at(min_x, min_y);
                let center_red = red_at(width / 2, height / 2);
                (min_x, max_x, min_y, max_y, count, corner_red, center_red)
            };

            with_disabled_actions(|| CornerShape::new(&placement, [10.; 4]).apply(&container));
            let (min_x, max_x, min_y, max_y, count, corner_red, center_red) =
                render_red_bounds(&container, 100, 200);
            assert!(
                count > 4500,
                "layer mask scales once with sublayerTransform rather than double-clipping ({count} red px)"
            );
            assert_eq!(
                (min_x, max_x, min_y, max_y),
                (25, 74, 50, 149),
                "rendered scaled page spans the exact 50x100 scaled rect"
            );
            assert_eq!(corner_red, 0, "rounded corner outside arc is masked out");
            assert!(center_red > 200, "center pixel is opaque red");

            place(&container, &page, &clipped_placement);
            with_disabled_actions(|| {
                CornerShape::new(&clipped_placement, [10.; 4]).apply(&container)
            });
            let (cmin_x, cmax_x, cmin_y, cmax_y, ccount, ccorner_red, _) =
                render_red_bounds(&container, 100, 200);
            assert!(
                ccount > 2200,
                "clipped scaled page keeps visible half ({ccount} red px)"
            );
            assert_eq!(
                (cmin_x, cmax_x, cmin_y, cmax_y),
                (25, 49, 50, 149),
                "content mask clip maps cleanly into pre-sublayerTransform coordinates"
            );
            assert_eq!(ccorner_red, 0, "rounded left corner remains masked out");

            let mut whole = placement;
            whole.layer = None;
            place(&container, &page, &whole);
            let reset: LayerTransform = msg_send![layer, sublayerTransform];
            assert_eq!(
                reset,
                LayerTransform::IDENTITY,
                "an unscaled view resets the layer"
            );
        }
    }

    #[test]
    fn placement_scales_a_view_along_each_axis_through_its_container_bounds() {
        let scaled = |x: f32, y: f32, width: f32, height: f32| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        };
        // A 100 point square at twice the scale, shown half as wide and
        // twice as tall about the center of where it is laid out.
        let mut stretched = native_view(scaled(150., 0., 100., 400.), scaled(0., 0., 800., 800.));
        stretched.layout_size = size(ScaledPixels(200.), ScaledPixels(200.));
        stretched.axis_scale = point(0.5, 2.);
        let gpui_frame = [0., 0., 400., 400.];
        assert_eq!(
            Placement::new(&stretched, 2., gpui_frame),
            Some(Placement {
                container: [75., 200., 50., 200.],
                bounds: [100., 100.],
                view: [0., 0., 100., 100.],
                alpha: 1.,
                layer: None,
                round_visible_clip: false,
            })
        );

        // Along with a uniform scale, the axis scales multiply it.
        stretched.scale = 0.5;
        stretched.axis_scale = point(1., 4.);
        let placement = Placement::new(&stretched, 2., gpui_frame).unwrap();
        assert_eq!(placement.bounds, [100., 100.]);
    }

    #[test]
    fn an_upright_view_from_a_sheared_transform_fills_the_frame_gpui_hits() {
        let scaled = |x: f32, y: f32, width: f32, height: f32| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(width), ScaledPixels(height)),
        };
        // What GPUI paints for a 200 by 100 point view centered on (200, 150)
        // inside `scale_xy(2., 1.)` and then `rotate` by an eighth of a turn:
        // upright, both axes stretched by the square root of 2.5, at twice
        // the scale in a 400 by 300 point GPUI view.
        let scale = 2.5f32.sqrt();
        let (width, height) = (200. * scale, 100. * scale);
        let bounds = scaled(
            2. * (200. - width / 2.),
            2. * (150. - height / 2.),
            2. * width,
            2. * height,
        );
        let mut upright = native_view(bounds, scaled(0., 0., 800., 600.));
        upright.layout_size = size(ScaledPixels(400.), ScaledPixels(200.));
        upright.scale = scale;
        let gpui_frame = [0., 0., 400., 300.];
        let placement = Placement::new(&upright, 2., gpui_frame).unwrap();
        let near = |actual: [f64; 4], expected: [f64; 4]| {
            actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| (actual - expected).abs() < 1e-3)
        };
        let (width, height) = (f64::from(width), f64::from(height));
        let frame = [200. - width / 2., 150. - height / 2., width, height];
        assert!(near(placement.container, frame), "{placement:?}");
        assert!(near(
            [0., 0., placement.bounds[0], placement.bounds[1]],
            [0., 0., 200., 100.]
        ));
        assert!(near(placement.view, [0., 0., 200., 100.]), "{placement:?}");

        unsafe {
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            content.setFrame(NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 300.)));
            let container: Retained<NSView> = msg_send![container_class(), new];
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            container.addSubview(&page);
            content.addSubview(&container);
            place(&container, &page, &placement);
            let corner =
                |x: f64, y: f64| page.convertPoint_toView(NSPoint::new(x, y), Some(&content));
            let (low, high) = (corner(0., 0.), corner(200., 100.));
            assert!(
                near([low.x, low.y, high.x - low.x, high.y - low.y], frame),
                "AppKit shows the page across exactly the frame GPUI hits"
            );
            let container_frame = container.frame();
            assert!(near(
                [
                    container_frame.origin.x,
                    container_frame.origin.y,
                    container_frame.size.width,
                    container_frame.size.height
                ],
                frame
            ));
            let layer: *mut AnyObject = msg_send![&*container, layer];
            if !layer.is_null() {
                let sublayer_transform: LayerTransform = msg_send![layer, sublayerTransform];
                assert_eq!(sublayer_transform, LayerTransform::IDENTITY);
            }
        }
    }

    fn place(container: &NSView, page: &NSView, placement: &Placement) {
        let to_rect = |[x, y, width, height]: [f64; 4]| {
            NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
        };
        container.setFrame(to_rect(placement.container));
        placement.transform_container(container, true);
        page.setFrame(to_rect(placement.view));
    }

    #[test]
    fn a_transformed_container_scales_and_fades_its_view_and_resets_exactly() {
        unsafe {
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            content.setFrame(NSRect::new(NSPoint::new(0., 0.), NSSize::new(400., 400.)));
            content.setWantsLayer(true);
            let container: Retained<NSView> = msg_send![container_class(), new];
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            let renderer: Retained<NSView> = msg_send![class!(NSView), new];
            renderer.setFrame(NSRect::new(NSPoint::new(50., 0.), NSSize::new(50., 50.)));
            page.addSubview(&renderer);
            container.addSubview(&page);
            content.addSubview(&container);

            // A 100 by 50 point page shown twice as wide and half as tall.
            let animated = Placement {
                container: [100., 100., 200., 25.],
                bounds: [100., 50.],
                view: [0., 0., 100., 50.],
                alpha: 0.5,
                layer: None,
                round_visible_clip: false,
            };
            place(&container, &page, &animated);
            assert_eq!(container.alphaValue(), 0.5);
            let bounds = container.bounds();
            assert!(
                (bounds.size.width - 100.).abs() < 1e-9 && (bounds.size.height - 50.).abs() < 1e-9,
                "the container's bounds scale the view"
            );
            assert_eq!(page.frame().size, NSSize::new(100., 50.));
            let corner = page.convertPoint_toView(NSPoint::new(100., 50.), Some(&content));
            assert!((corner.x - 300.).abs() < 1e-9 && (corner.y - 125.).abs() < 1e-9);
            let renderer_view = Retained::as_ptr(&renderer) as *mut AnyObject;
            let page_view = Retained::as_ptr(&page) as *mut AnyObject;
            assert_eq!(
                hit_test_container(&container, &page, NSPoint::new(250., 110.)),
                renderer_view,
                "a press reaches what shows of the scaled page"
            );
            assert_eq!(
                hit_test_container(&container, &page, NSPoint::new(150., 110.)),
                page_view
            );

            let identity = Placement {
                container: [100., 100., 100., 50.],
                bounds: [100., 50.],
                view: [0., 0., 100., 50.],
                alpha: 1.,
                layer: None,
                round_visible_clip: false,
            };
            place(&container, &page, &identity);
            assert_eq!(container.alphaValue(), 1.);
            assert_eq!(
                container.bounds(),
                NSRect::new(NSPoint::new(0., 0.), NSSize::new(100., 50.))
            );
            assert_eq!(
                page.convertPoint_toView(NSPoint::new(100., 50.), Some(&content)),
                NSPoint::new(200., 150.)
            );
        }
    }

    #[test]
    fn corner_shape_rounds_a_scaled_view_with_it() {
        let scaled = Placement {
            container: [50., 90., 50., 100.],
            bounds: [100., 200.],
            view: [0., 0., 100., 200.],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        };
        assert_eq!(
            CornerShape::new(&scaled, [10.; 4]),
            CornerShape::Rounded {
                radius: 10.,
                corners: 15
            },
            "the container's bounds scale its corners with the view"
        );
        let clipped = Placement {
            view: [0., -20., 100., 200.],
            ..scaled
        };
        assert_eq!(
            CornerShape::new(&clipped, [10.; 4]),
            CornerShape::Masked {
                frame: [0., -20., 100., 200.],
                radius: 10.,
                corners: 15,
            }
        );
        assert_eq!(CornerShape::new(&clipped, [0.; 4]), CornerShape::Square);
    }

    #[test]
    fn a_view_moved_into_a_full_screen_window_is_left_where_it_is_until_it_returns() {
        let rect = |[x, y, width, height]: [f64; 4]| {
            NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
        };
        let windowed = Placement {
            container: [100., 100., 400., 300.],
            bounds: [400., 300.],
            view: [0., 0., 400., 300.],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        };
        let resized = Placement {
            container: [50., 50., 600., 500.],
            bounds: [600., 500.],
            view: [0., 0., 600., 500.],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        };
        unsafe {
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            let full_screen: Retained<NSView> = msg_send![class!(NSView), new];
            let container: Retained<NSView> = msg_send![container_class(), new];
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            container.addSubview(&page);
            content.addSubview(&container);
            let mut attached = AttachedView {
                id: id(1),
                view: page.clone(),
                container: container.clone(),
                placement: None,
                background: None,
                placed_while_away: false,
                warming: false,
                corner_radii: [0.; 4],
                corners: CornerShape::Square,
                responder: None,
                warp: WarpState::default(),
                _gesture_monitor: None,
            };
            assert!(attached.needs_placement(Some(windowed)));
            attached.placed_while_away = !place_view(&page, &container, &windowed);
            attached.placement = Some(windowed);
            assert_eq!(page.frame(), rect(windowed.view));

            // WebKit moves the page into its full-screen window and leaves a
            // placeholder in its place.
            page.removeFromSuperview();
            let placeholder: Retained<NSView> = msg_send![class!(NSView), new];
            container.addSubview(&placeholder);
            full_screen.addSubview(&page);
            page.setFrame(rect([0., 0., 1440., 900.]));
            let views = NativeViews {
                views: vec![attached],
                ..NativeViews::default()
            };
            assert!(views.shown(id(1)).is_none(), "nothing routes into it");
            assert!(!views.is_showing_any());
            let [mut attached] = <[AttachedView; 1]>::try_from(views.views).ok().unwrap();

            assert!(attached.needs_placement(Some(resized)));
            attached.placed_while_away = !place_view(&page, &container, &resized);
            attached.placement = Some(resized);
            assert!(attached.placed_while_away);
            assert_eq!(page.frame(), rect([0., 0., 1440., 900.]));
            assert!(
                page.superview()
                    .is_some_and(|superview| superview == full_screen)
            );
            assert_eq!(container.frame(), rect(resized.container));
            assert_eq!(placeholder.frame(), rect(resized.view));
            assert!(!attached.needs_placement(Some(resized)));

            // WebKit puts the page back at the size it had before full screen.
            placeholder.removeFromSuperview();
            page.removeFromSuperview();
            container.addSubview(&page);
            page.setFrame(rect(windowed.view));
            assert!(
                attached.needs_placement(Some(resized)),
                "the next sync places it again"
            );
            attached.placed_while_away = !place_view(&page, &container, &resized);
            assert!(!attached.placed_while_away);
            assert_eq!(page.frame(), rect(resized.view));

            // An attachment dropped while the page is away leaves it with WebKit.
            page.removeFromSuperview();
            full_screen.addSubview(&page);
            detach_view(&container, &page);
            assert!(container.superview().is_none());
            assert!(
                page.superview()
                    .is_some_and(|superview| superview == full_screen)
            );

            let home: Retained<NSView> = msg_send![class!(NSView), new];
            let other: Retained<NSView> = msg_send![class!(NSView), new];
            home.addSubview(&other);
            content.addSubview(&home);
            detach_view(&home, &other);
            assert!(home.superview().is_none() && other.superview().is_none());
        }
    }

    fn focused(view: u64, shown: bool) -> Option<FocusedNativeView> {
        Some(FocusedNativeView {
            id: id(view),
            shown,
            declined: false,
        })
    }

    fn id(id: u64) -> NativeViewId {
        NativeViewId::for_test(id)
    }

    #[test]
    fn overlapping_material_restack_reports_change_without_frame_motion() {
        let a = (MaterialUnit::Glass(1, 0, 1, 0), [0., 0., 100., 100.]);
        let b = (MaterialUnit::Effect(2), [50., 50., 100., 100.]);
        let c = (MaterialUnit::Glass(1, 1, 1, 0), [0., 0., 100., 100.]);
        let far = (MaterialUnit::Effect(3), [300., 300., 50., 50.]);
        assert!(!has_overlapping_restack(&[a, b], &[a, b]));
        assert!(has_overlapping_restack(&[a, b], &[b, a]));
        assert!(has_overlapping_restack(&[a, c], &[c, a]));
        assert!(!has_overlapping_restack(&[a, far], &[far, a]));
    }

    unsafe fn chromium_flipped_layer(frame: NSRect) -> Retained<AnyObject> {
        unsafe {
            let layer: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let _: () = msg_send![&*layer, setGeometryFlipped: Bool::YES];
            let _: () = msg_send![&*layer, setAnchorPoint: NSPoint::new(0., 0.)];
            let _: () = msg_send![&*layer, setAutoresizingMask: K_CALAYER_FULL_SIZE];
            let _: () = msg_send![&*layer, setFrame: frame];
            layer
        }
    }

    #[test]
    fn full_size_sublayer_fit_eliminates_autoresizing_drift_and_keeps_other_sublayers() {
        unsafe {
            let root: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let initial = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
            let _: () = msg_send![&*root, setBounds: initial];
            let drifted = NSRect::new(NSPoint::new(0., -3.5), NSSize::new(800., 600.));
            let flipped = chromium_flipped_layer(drifted);
            let _: () = msg_send![&*root, addSublayer: &*flipped];
            let badge: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let badge_frame = NSRect::new(NSPoint::new(12., 14.), NSSize::new(40., 20.));
            let _: () = msg_send![&*badge, setFrame: badge_frame];
            let _: () = msg_send![&*root, addSublayer: &*badge];
            let inset_frame = NSRect::new(NSPoint::new(24., 24.), NSSize::new(752., 552.));
            let inset = chromium_flipped_layer(inset_frame);
            let _: () = msg_send![&*root, addSublayer: &*inset];
            let unflipped: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let unflipped_frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 560.));
            let _: () = msg_send![&*unflipped, setAutoresizingMask: K_CALAYER_FULL_SIZE];
            let _: () = msg_send![&*unflipped, setFrame: unflipped_frame];
            let _: () = msg_send![&*root, addSublayer: &*unflipped];

            install_full_size_sublayer_fit(&root);
            let fitted: NSRect = msg_send![&*flipped, frame];
            assert_eq!(fitted, initial);
            let kept_badge: NSRect = msg_send![&*badge, frame];
            assert_eq!(kept_badge, badge_frame);
            let kept_inset: NSRect = msg_send![&*inset, frame];
            assert_eq!(
                kept_inset, inset_frame,
                "a flipped child with fixed margins keeps them"
            );
            let kept_unflipped: NSRect = msg_send![&*unflipped, frame];
            assert_eq!(
                kept_unflipped, unflipped_frame,
                "only Chromium's flipped layer is fitted"
            );

            for step in 0..24 {
                let delta = if step < 12 {
                    21.0 * (step as f64 + 1.0) / 12.0
                } else {
                    21.0 * (23 - step) as f64 / 12.0
                };
                let next = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600. + delta));
                let _: () = msg_send![&*root, setBounds: next];
                let slipped = NSRect::new(NSPoint::new(0., -0.5), NSSize::new(800., 600. + delta));
                let _: () = msg_send![&*flipped, setFrame: slipped];
                let _: () = msg_send![&*root, layoutSublayers];
                let after: NSRect = msg_send![&*flipped, frame];
                assert_eq!(after, next);
                let inset_after: NSRect = msg_send![&*inset, frame];
                assert_eq!(inset_after.origin, inset_frame.origin, "step {step}");
                assert_ne!(inset_after, next, "step {step}");
                let unflipped_after: NSRect = msg_send![&*unflipped, frame];
                assert_ne!(unflipped_after, next, "step {step}");
            }
        }
    }

    #[test]
    fn full_size_sublayer_fit_keeps_trailing_margins_and_tracks_large_resizes() {
        unsafe {
            let root: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let initial = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
            let _: () = msg_send![&*root, setBounds: initial];
            let flipped = chromium_flipped_layer(initial);
            let _: () = msg_send![&*root, addSublayer: &*flipped];
            let trailing_frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(776., 576.));
            let trailing = chromium_flipped_layer(trailing_frame);
            let _: () = msg_send![&*root, addSublayer: &*trailing];
            let right_only_frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(776., 600.));
            let right_only = chromium_flipped_layer(right_only_frame);
            let _: () = msg_send![&*root, addSublayer: &*right_only];

            install_full_size_sublayer_fit(&root);
            let kept: NSRect = msg_send![&*trailing, frame];
            assert_eq!(
                kept, trailing_frame,
                "a top-left child with fixed right and bottom margins keeps them"
            );
            let kept: NSRect = msg_send![&*right_only, frame];
            assert_eq!(
                kept, right_only_frame,
                "a top-left child with a fixed right margin keeps it"
            );

            let grown = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1000., 820.));
            let _: () = msg_send![&*root, setBounds: grown];
            let _: () = msg_send![&*flipped, setFrame: initial];
            let _: () = msg_send![&*trailing, setFrame: trailing_frame];
            let _: () = msg_send![&*root, layoutSublayers];
            let followed: NSRect = msg_send![&*flipped, frame];
            assert_eq!(
                followed, grown,
                "the fitted layer follows a resize larger than the drift allowance"
            );
            let kept: NSRect = msg_send![&*trailing, frame];
            assert_eq!(kept, trailing_frame);
        }
    }

    #[test]
    fn full_size_sublayer_fit_keeps_a_two_point_trailing_margin() {
        unsafe {
            let root: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let bounds = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
            let _: () = msg_send![&*root, setBounds: bounds];
            let right_frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(798., 600.));
            let right = chromium_flipped_layer(right_frame);
            let _: () = msg_send![&*root, addSublayer: &*right];
            let bottom_frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 598.));
            let bottom = chromium_flipped_layer(bottom_frame);
            let _: () = msg_send![&*root, addSublayer: &*bottom];

            install_full_size_sublayer_fit(&root);
            let _: () = msg_send![&*root, layoutSublayers];
            let kept: NSRect = msg_send![&*right, frame];
            assert_eq!(kept, right_frame, "a 2 pt right margin is kept");
            let kept: NSRect = msg_send![&*bottom, frame];
            assert_eq!(kept, bottom_frame, "a 2 pt bottom margin is kept");
        }
    }

    #[test]
    fn full_size_sublayer_fit_leaves_a_layer_with_a_foreign_layout_manager_alone() {
        unsafe {
            let root: Retained<AnyObject> = msg_send![class!(CALayer), layer];
            let bounds = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
            let _: () = msg_send![&*root, setBounds: bounds];
            let foreign_manager: Retained<AnyObject> = msg_send![class!(NSObject), new];
            let _: () = msg_send![&*root, setLayoutManager: &*foreign_manager];
            let drifted = NSRect::new(NSPoint::new(0., -0.5), NSSize::new(800., 600.));
            let flipped = chromium_flipped_layer(drifted);
            let _: () = msg_send![&*root, addSublayer: &*flipped];

            install_full_size_sublayer_fit(&root);
            let after_manager: *mut AnyObject = msg_send![&*root, layoutManager];
            assert_eq!(
                after_manager,
                Retained::as_ptr(&foreign_manager) as *mut AnyObject
            );
            let untouched: NSRect = msg_send![&*flipped, frame];
            assert_eq!(
                untouched, drifted,
                "the foreign manager owns its sublayers' geometry"
            );

            widget_layer_fit_layout_sublayers(
                &widget_layer_fit_manager(),
                sel!(layoutSublayersOfLayer:),
                Retained::as_ptr(&root) as *mut AnyObject,
            );
            let untouched: NSRect = msg_send![&*flipped, frame];
            assert_eq!(untouched, drifted);
        }
    }

    #[test]
    fn a_view_woken_behind_the_shown_page_takes_no_input_until_it_is_placed_visibly() {
        let placed_at = |alpha| Placement {
            container: [0., 0., 400., 300.],
            bounds: [400., 300.],
            view: [0., 0., 400., 300.],
            alpha,
            layer: None,
            round_visible_clip: false,
        };
        assert!(still_warming(true, Some(&placed_at(0.))));
        assert!(!still_warming(true, Some(&placed_at(1.))));
        assert!(!still_warming(true, None));
        assert!(!still_warming(false, Some(&placed_at(0.))));
        unsafe {
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            let container: Retained<NSView> = msg_send![container_class(), new];
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            container.addSubview(&page);
            content.addSubview(&container);
            let mut views = NativeViews {
                views: vec![AttachedView {
                    id: id(1),
                    view: page.clone(),
                    container: container.clone(),
                    placement: Some(placed_at(0.)),
                    background: None,
                    placed_while_away: false,
                    warming: true,
                    corner_radii: [0.; 4],
                    corners: CornerShape::Square,
                    responder: None,
                    warp: WarpState::default(),
                    _gesture_monitor: None,
                }],
                ..NativeViews::default()
            };
            assert!(
                views.shown(id(1)).is_none(),
                "a warming page takes no keyboard focus or input"
            );
            assert!(!views.is_showing_any());
            views.views[0].warming = false;
            assert!(views.shown(id(1)).is_some());
            assert!(views.is_showing_any());
        }
    }

    #[test]
    fn a_shown_page_gets_keyboard_input_back_on_the_responder_inside_it_that_last_took_it() {
        let shown = Placement {
            container: [0., 0., 400., 300.],
            bounds: [400., 300.],
            view: [0., 0., 400., 300.],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        };
        unsafe {
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            let container: Retained<NSView> = msg_send![container_class(), new];
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            let widget: Retained<NSView> = msg_send![class!(NSView), new];
            page.addSubview(&widget);
            container.addSubview(&page);
            content.addSubview(&container);
            let mut views = NativeViews {
                views: vec![AttachedView {
                    id: id(1),
                    view: page.clone(),
                    container: container.clone(),
                    placement: None,
                    background: None,
                    placed_while_away: false,
                    warming: false,
                    corner_radii: [0.; 4],
                    corners: CornerShape::Square,
                    responder: None,
                    warp: WarpState::default(),
                    _gesture_monitor: None,
                }],
                ..NativeViews::default()
            };
            let widget_ptr = Retained::as_ptr(&widget) as *mut AnyObject;
            views.keep_responder(id(1), widget_ptr);
            assert!(
                views.input_responder(id(1)).is_none(),
                "a page still hidden by a tab switch takes no keyboard input yet"
            );

            views.views[0].placement = Some(shown);
            assert_eq!(
                views.input_responder(id(1)).as_deref(),
                Some(&*widget),
                "once shown, the page's own widget takes keyboard input back, not the page's container view"
            );

            views.keep_responder(id(2), Retained::as_ptr(&page) as *mut AnyObject);
            assert_eq!(views.input_responder(id(1)).as_deref(), Some(&*widget));

            assert!(
                !views.forget_kept_responder(id(1), Retained::as_ptr(&page) as *mut AnyObject),
                "the page itself declining is not the kept widget declining"
            );
            assert_eq!(views.input_responder(id(1)).as_deref(), Some(&*widget));
            assert!(views.forget_kept_responder(id(1), widget_ptr));
            assert_eq!(
                views.input_responder(id(1)).as_deref(),
                Some(&*page),
                "a widget that declined keyboard input is forgotten, and the page itself is asked next"
            );

            views.keep_responder(id(1), widget_ptr);
            widget.removeFromSuperview();
            assert_eq!(
                views.input_responder(id(1)).as_deref(),
                Some(&*page),
                "a widget that left the page is not given keyboard input"
            );

            page.addSubview(&widget);
            views.keep_responder(id(1), widget_ptr);
            widget.removeFromSuperview();
            drop(widget);
            assert_eq!(views.input_responder(id(1)).as_deref(), Some(&*page));

            let field_editor: Retained<NSView> = msg_send![class!(NSTextView), new];
            page.addSubview(&field_editor);
            views.keep_responder(id(1), Retained::as_ptr(&field_editor) as *mut AnyObject);
            assert_eq!(
                views.input_responder(id(1)).as_deref(),
                Some(&*page),
                "a field editor is reached through its control, never made first responder itself"
            );
        }
    }

    fn settle_page_focus(
        views: &mut NativeViews,
        takes_input: impl Fn(&NSView) -> bool,
    ) -> (InputHolder, Vec<Retained<NSView>>) {
        let mut current = InputHolder::Window;
        let mut asked = Vec::new();
        for _ in 0..FIRST_RESPONDER_REQUESTS {
            match views.input_move_for_focus(current) {
                None => break,
                Some(InputMove::ToGpuiView) => current = InputHolder::GpuiView,
                Some(InputMove::ToView(view)) => {
                    let pointer = Retained::as_ptr(&view) as *mut AnyObject;
                    let now = if takes_input(&view) {
                        pointer
                    } else {
                        ptr::null_mut()
                    };
                    if views.note_input_request(id(1), pointer, now) {
                        current = InputHolder::NativeView(id(1));
                    }
                    asked.push(view);
                }
            }
        }
        (current, asked)
    }

    #[test]
    fn reconcile_ends_on_the_gpui_view_when_a_page_and_its_kept_widget_both_decline() {
        let shown = Placement {
            container: [0., 0., 400., 300.],
            bounds: [400., 300.],
            view: [0., 0., 400., 300.],
            alpha: 1.,
            layer: None,
            round_visible_clip: false,
        };
        unsafe {
            let content: Retained<NSView> = msg_send![class!(NSView), new];
            let container: Retained<NSView> = msg_send![container_class(), new];
            let page: Retained<NSView> = msg_send![class!(NSView), new];
            let widget: Retained<NSView> = msg_send![class!(NSView), new];
            page.addSubview(&widget);
            container.addSubview(&page);
            content.addSubview(&container);
            let attached = || NativeViews {
                views: vec![AttachedView {
                    id: id(1),
                    view: page.clone(),
                    container: container.clone(),
                    placement: Some(shown),
                    background: None,
                    placed_while_away: false,
                    warming: false,
                    corner_radii: [0.; 4],
                    corners: CornerShape::Square,
                    responder: None,
                    warp: WarpState::default(),
                    _gesture_monitor: None,
                }],
                focused: Some(id(1)),
                ..NativeViews::default()
            };
            let widget_pointer = Retained::as_ptr(&widget) as *mut AnyObject;

            let mut views = attached();
            views.keep_responder(id(1), widget_pointer);
            let (holder, asked) = settle_page_focus(&mut views, |_| false);
            assert_eq!(asked, vec![widget.clone(), page.clone()]);
            assert_eq!(
                holder,
                InputHolder::GpuiView,
                "the GPUI view takes keyboard input once the kept widget and then the page decline it"
            );
            assert_eq!(views.declined, Some(id(1)));

            let mut views = attached();
            views.keep_responder(id(1), widget_pointer);
            let (holder, asked) = settle_page_focus(&mut views, |_| true);
            assert_eq!(asked, vec![widget.clone()]);
            assert_eq!(holder, InputHolder::NativeView(id(1)));
            assert_eq!(views.input_responder(id(1)), Some(widget.clone()));

            let mut views = attached();
            views.keep_responder(id(1), widget_pointer);
            let (holder, asked) = settle_page_focus(&mut views, |view| *view == *page);
            assert_eq!(asked, vec![widget.clone(), page.clone()]);
            assert_eq!(holder, InputHolder::NativeView(id(1)));
            assert_eq!(views.declined, None);

            let mut views = attached();
            let (holder, asked) = settle_page_focus(&mut views, |_| false);
            assert_eq!(asked, vec![page.clone()]);
            assert_eq!(holder, InputHolder::GpuiView);
        }
    }

    #[test]
    fn place_behind_moves_only_the_target_below_the_shown_view() {
        let back = 1 as *const NSView;
        let outgoing = 2 as *const NSView;
        let glass = 3 as *const NSView;
        let incoming = 4 as *const NSView;
        let gpui_view = 5 as *const NSView;
        let current = vec![back, outgoing, glass, incoming, gpui_view];
        let order = PlaceBehind {
            target: incoming,
            behind_pos: 1,
            current: current.clone(),
        };
        let mut sorted = current;
        sorted.sort_by_key(|view| order.rank(*view));
        assert_eq!(sorted, vec![back, incoming, outgoing, glass, gpui_view]);
    }
}
