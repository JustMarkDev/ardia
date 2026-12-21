use crate::{Action, KeyBinding, KeyDownEvent, PlatformInput};
use crate::{
    AnyWindowHandle, App, Bounds, ContentMask, Corners, Element, ElementId, FocusHandle, FocusId,
    Focusable, GlobalElementId, Hitbox, HitboxBehavior, HitboxId, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, PaintNativeView, ParentElement, Pixels, Point,
    ScaledPixels, Style, Styled, Window, div, px, scene::PaintTransform,
};
use anyhow::{Context as _, Result};
use collections::HashSet;
use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
};

/// Identifies a [`NativeView`] within its window.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NativeViewId(u64);

#[allow(missing_docs)]
pub const MAX_NATIVE_VIEW_WARP_GRID: usize = 64;

#[allow(missing_docs)]
#[derive(Clone, Debug)]
pub struct NativeViewUnderlay {
    pub image: std::sync::Arc<image::RgbaImage>,
    pub bounds: Bounds<Pixels>,
    pub to: Vec<Point<Pixels>>,
}

impl PartialEq for NativeViewUnderlay {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.image, &other.image)
            && self.bounds == other.bounds
            && self.to == other.to
    }
}

#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq)]
pub struct NativeViewWarp {
    pub stage: Bounds<Pixels>,
    pub backdrop: Hsla,
    pub opacity: f32,
    pub rows: usize,
    pub columns: usize,
    pub to: Vec<Point<Pixels>>,
    pub underlay: Option<NativeViewUnderlay>,
}

impl NativeViewWarp {
    #[allow(missing_docs)]
    pub fn is_valid(&self) -> bool {
        let finite = |value: Pixels| value.0.is_finite();
        (1..=MAX_NATIVE_VIEW_WARP_GRID).contains(&self.rows)
            && (1..=MAX_NATIVE_VIEW_WARP_GRID).contains(&self.columns)
            && self.to.len() == (self.rows + 1) * (self.columns + 1)
            && self.opacity.is_finite()
            && finite(self.stage.origin.x)
            && finite(self.stage.origin.y)
            && finite(self.stage.size.width)
            && finite(self.stage.size.height)
            && self.stage.size.width.0 > 0.
            && self.stage.size.height.0 > 0.
            && self
                .to
                .iter()
                .all(|point| finite(point.x) && finite(point.y))
            && self.underlay.as_ref().is_none_or(|underlay| {
                underlay.to.len() == self.to.len()
                    && underlay.image.width() > 0
                    && underlay.image.height() > 0
                    && finite(underlay.bounds.origin.x)
                    && finite(underlay.bounds.origin.y)
                    && underlay.bounds.size.width.0 > 0.
                    && underlay.bounds.size.height.0 > 0.
                    && underlay
                        .to
                        .iter()
                        .all(|point| finite(point.x) && finite(point.y))
            })
    }
}

pub(crate) fn padded_crop(
    full: &image::RgbaImage,
    crop: Bounds<crate::ScaledPixels>,
) -> anyhow::Result<image::RgbaImage> {
    let left = crop.origin.x.0.floor() as i64;
    let top = crop.origin.y.0.floor() as i64;
    let right = crop.right().0.ceil() as i64;
    let bottom = crop.bottom().0.ceil() as i64;
    let limit = i64::from(u16::MAX);
    anyhow::ensure!(
        right > left && bottom > top && right - left <= limit && bottom - top <= limit,
        "the crop {crop:?} can't be drawn"
    );
    let mut canvas = image::RgbaImage::new((right - left) as u32, (bottom - top) as u32);
    image::imageops::replace(&mut canvas, full, -left, -top);
    Ok(canvas)
}

#[allow(missing_docs)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ForeignWindowShade {
    pub id: u64,
    pub bounds: crate::Bounds<crate::DevicePixels>,
    pub opacity: f32,
}

#[allow(missing_docs)]
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum NativeViewInputStep {
    ToView(Bounds<Pixels>),
    ToWindow(Bounds<Pixels>),
    ScrollThrough(Bounds<Pixels>),
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeViewDevicePlacement {
    pub container: [i32; 4],
    pub view: [i32; 4],
}

impl NativeViewDevicePlacement {
    pub fn new(native_view: &PaintNativeView, subtract: fn(i32, i32) -> i32) -> Option<Self> {
        let bounds = native_view.bounds;
        let visible = bounds.intersect(&native_view.content_mask.bounds);
        if visible.is_empty() {
            return None;
        }
        let rect = |bounds: Bounds<ScaledPixels>| {
            let left = bounds.origin.x.0.round() as i32;
            let top = bounds.origin.y.0.round() as i32;
            let right = (bounds.origin.x + bounds.size.width).0.round() as i32;
            let bottom = (bounds.origin.y + bounds.size.height).0.round() as i32;
            [left, top, subtract(right, left), subtract(bottom, top)]
        };
        let container = rect(visible);
        if container[2] <= 0 || container[3] <= 0 {
            return None;
        }
        let [x, y, width, height] = rect(bounds);
        Some(Self {
            container,
            view: [
                subtract(x, container[0]),
                subtract(y, container[1]),
                width.max(1),
                height.max(1),
            ],
        })
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        let [left, top, width, height] = self.container;
        x >= left && y >= top && x < left + width && y < top + height
    }
}

impl NativeViewId {
    pub(crate) const LIQUID_GLASS: Self = Self(u64::MAX);
}

#[cfg(any(test, feature = "test-support"))]
impl NativeViewId {
    /// Makes an ID for a test that needs one without a window to attach a view to.
    pub fn for_test(id: u64) -> Self {
        Self(id)
    }
}

/// A view owned by the platform's UI toolkit, shown inside a GPUI window.
///
/// macOS shows an `NSView`, Windows a window (`HWND`) it makes a child of its
/// own, and Linux on X11 an X window it reparents into its own.
/// [`NativeView::new`] fails on every other platform.
///
/// The view is composited beneath the window's GPUI content and shows through
/// wherever this handle is used as an element, so elements painted after it
/// cover it like they would cover any other element. The view is treated as
/// opaque.
///
/// Inside [`Window::with_transform_xy`], or an element styled with `scale` or
/// `scale_xy`, the view keeps its layout size and is scaled along each axis as
/// a whole about its center, so its content isn't laid out again while the
/// transform animates. A view is never turned: inside `rotate`, it stays
/// upright like an image, scaled by how much the transform stretches each of
/// its axes and centered where the transform moves its center, so a parent's
/// uneven scale under a turn doesn't shear it. Its frame, its hitbox and what
/// the renderer erases for it are then the same rectangle. Inside element
/// opacity, the view fades with its element. A fading view shows what is
/// behind the window's content, such as a native view beneath it, rather than
/// what the window painted beneath it.
///
/// A pinch over the view reaches the elements that hold it, which hear it
/// with [`InteractiveElement::on_pinch`], and not the elements behind it.
///
/// Mouse input over the view goes to the view, and to nothing behind it,
/// wherever no element painted after the view takes mouse input. An element
/// that is only drawn over the view covers it without taking its mouse input. The window's own content is still told of a mouse press
/// there, as a press outside every element. An element behind the view hears
/// no mouse moves while the pointer is over it, so follow a drag that can cross
/// the view with `on_drag_move`, or with an element in front of the view.
///
/// The view takes keyboard input directly from the platform while its
/// [`FocusHandle`] is focused, which a click on the view does, as can an
/// assistive technology such as VoiceOver moving its cursor into the view.
/// A key the view doesn't use is then dispatched from the view's element like
/// any other key press, so key bindings apply to what the view leaves.
///
/// Two kinds of key reach key bindings before the view. Bindings for actions
/// passed to [`reserve_action`](Self::reserve_action) apply first, and their
/// keys never reach the view. A key held with Command or Control is offered to
/// the view as a key equivalent, which is how a web view takes it; a view that
/// only takes such keys as ordinary key presses, as AppKit's text views do,
/// gets one after key bindings have had it.
///
/// The view may take a moment to leave a key, so the keys of any other
/// multi-key binding can reach the view when they are typed quickly.
///
/// The view stays attached to the window it was created in, hidden when it
/// isn't painted, until the last clone of this handle is dropped. Painted more
/// than once in a frame, it shows only where it was painted first. It shows
/// nothing as an element of any other window, so showing the same platform
/// view in another window takes dropping this handle and creating one there.
#[derive(Clone)]
pub struct NativeView(Rc<NativeViewState>);

pub(crate) struct NativeViewState {
    id: NativeViewId,
    window: AnyWindowHandle,
    focus_handle: FocusHandle,
    background: Cell<Hsla>,
    scales_by_layer: Cell<bool>,
    round_visible_clip: Cell<bool>,
    resting_offset: Cell<Point<ScaledPixels>>,
    warp: RefCell<Option<NativeViewWarp>>,
    /// The hitbox of the occurrence that shows the view, which is the one
    /// painted first in a frame that paints the view more than once.
    shown_hitbox: Cell<Option<(HitboxId, usize)>>,
    corner_radii: Cell<Corners<Pixels>>,
    hole_radii: Cell<Corners<Pixels>>,
    /// The hitbox of the element that holds the shown occurrence, which a
    /// position in a rounded corner sees through along with the view.
    holder_hitbox: Cell<Option<HitboxId>>,
    reserved_actions: RefCell<HashSet<TypeId>>,
    _attachment: Box<dyn Any>,
}

impl NativeView {
    /// Attaches a platform view to the window.
    ///
    /// # Errors
    ///
    /// Fails on platforms that cannot show native views, which is every
    /// platform but macOS, Windows and Linux on X11 for now.
    ///
    /// # Safety
    ///
    /// `view` must point to a live view of the kind the window's platform
    /// embeds, which is an `NSView` on macOS, an `HWND` on Windows and an X
    /// window ID on X11, and that view must not be in another view hierarchy.
    ///
    /// GPUI retains the view and puts it inside a view of its own, until the
    /// last clone of the returned handle is dropped. Until then GPUI decides the
    /// view's frame, whether it is hidden, and its order among the window's other
    /// views, so the caller must leave those alone and must not move the view to
    /// another superview.
    pub unsafe fn new(view: NonNull<c_void>, window: &mut Window, cx: &mut App) -> Result<Self> {
        let id = NativeViewId(window.next_native_view_id);
        // SAFETY: The caller upholds the platform's requirements for `view`.
        let attachment = unsafe { window.platform_window.attach_native_view(id, view) }
            .context("this platform cannot show native views")?;
        Ok(Self::from_attachment(id, attachment, window, cx))
    }

    #[allow(missing_docs)]
    pub fn try_adopt_staged(
        view: NonNull<c_void>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Option<Self>> {
        let id = NativeViewId(window.next_native_view_id);
        let attachment = window
            .platform_window
            .try_adopt_staged_native_view(id, view)?;
        Ok(attachment.map(|attachment| Self::from_attachment(id, attachment, window, cx)))
    }

    fn from_attachment(
        id: NativeViewId,
        attachment: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        window.next_native_view_id += 1;
        let state = Rc::new(NativeViewState {
            id,
            window: window.handle,
            focus_handle: cx.focus_handle(),
            background: Cell::new(Hsla::transparent_black()),
            scales_by_layer: Cell::new(false),
            round_visible_clip: Cell::new(false),
            resting_offset: Cell::new(Point::default()),
            warp: RefCell::new(None),
            shown_hitbox: Cell::new(None),
            corner_radii: Cell::new(Corners::default()),
            hole_radii: Cell::new(Corners::default()),
            holder_hitbox: Cell::new(None),
            reserved_actions: RefCell::default(),
            _attachment: attachment,
        });
        window.native_views.push(Rc::downgrade(&state));
        Self(state)
    }
}

impl NativeView {
    #[allow(missing_docs)]
    pub fn id(&self) -> NativeViewId {
        self.0.id
    }

    pub(crate) fn window_handle(&self) -> AnyWindowHandle {
        self.0.window
    }

    /// Sets the color shown where the view has not caught up with its element.
    ///
    /// The platform moves the view through its own compositor, so for a frame
    /// or two after its element moves or resizes, part of the element can be
    /// uncovered. A color close to the view's own background hides that. A
    /// window showing several native views uses the color of the one painted
    /// last.
    pub fn set_background(&self, color: impl Into<Hsla>, cx: &mut App) {
        let color = color.into();
        if self.0.background.replace(color) == color {
            return;
        }
        // The color is part of what the element paints.
        let window = self.0.window;
        cx.defer(move |cx| {
            window.update(cx, |_, window, _| window.refresh()).ok();
        });
    }

    #[allow(missing_docs)]
    pub fn set_scales_by_layer(&self, on: bool) {
        self.0.scales_by_layer.set(on);
    }

    #[allow(missing_docs)]
    pub fn set_round_visible_clip(&self, on: bool) {
        self.0.round_visible_clip.set(on);
    }

    #[allow(missing_docs)]
    pub fn set_resting_offset(&self, offset: Point<ScaledPixels>) {
        self.0.resting_offset.set(offset);
    }

    #[allow(missing_docs)]
    pub fn set_warp(&self, warp: Option<NativeViewWarp>, window: &Window) {
        let warp = warp.filter(NativeViewWarp::is_valid);
        if *self.0.warp.borrow() == warp {
            return;
        }
        window
            .platform_window
            .set_native_view_warp(self.0.id, warp.clone());
        self.0.warp.replace(warp);
    }

    #[allow(missing_docs)]
    pub fn is_warped(&self) -> bool {
        self.0.warp.borrow().is_some()
    }

    /// Makes key bindings for `A` apply before the view sees the key.
    ///
    /// The view otherwise sees every key first and can keep any of them, so
    /// this is for the few bindings that must work whatever the view shows.
    /// The view never sees a key that such a binding starts with, even when the
    /// rest of the binding's keys don't follow.
    pub fn reserve_action<A: Action>(&self) {
        self.0
            .reserved_actions
            .borrow_mut()
            .insert(TypeId::of::<A>());
    }
}

impl Focusable for NativeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.focus_handle.clone()
    }
}

impl IntoElement for NativeView {
    type Element = crate::Div;

    fn into_element(self) -> Self::Element {
        div()
            .track_focus(&self.0.focus_handle)
            .size_full()
            .child(NativeViewElement(self))
    }
}

struct NativeViewElement(NativeView);

impl Element for NativeViewElement {
    type RequestLayoutState = ();
    /// `None` in a window other than the one the view is attached to.
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = crate::relative(1.).into();
        style.size.height = crate::relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Option<Hitbox> {
        let state = &self.0.0;
        if state.window != window.handle {
            return None;
        }
        // The view is only where it is painted first, so a later occurrence
        // must not keep mouse input from what is behind it. It still has a
        // hitbox, which becomes the view's if a frame reuses this occurrence
        // after the first one has gone. An occurrence that is clipped away
        // paints nothing, and doesn't count as the first.
        let is_visible = !window.visible_native_view_bounds(bounds).is_empty();
        let hitboxes = &window.next_frame.hitboxes;
        let is_shown_elsewhere = is_visible
            && state.shown_hitbox.get().is_some_and(|(shown, index)| {
                hitboxes.get(index).is_some_and(|hitbox| hitbox.id == shown)
                    || (!window.next_frame.fast_composition_input.all_fresh(hitboxes)
                        && hitboxes.iter().any(|hitbox| hitbox.id == shown))
            });
        let shows_view = is_visible && !is_shown_elsewhere;
        let behavior = if shows_view {
            HitboxBehavior::BlockMouse
        } else {
            HitboxBehavior::Normal
        };
        let holder = window.next_frame.hitboxes.last().cloned();
        let mut hitbox = window.insert_hitbox(bounds, behavior);
        // Both hitboxes are in window space, transformed alike.
        let holder = holder
            .filter(|holder| holder.bounds == hitbox.bounds)
            .map(|holder| holder.id);
        let transform = window.next_frame.scene.paint_transform();
        let area = window.native_view_area();
        if let Some(transform) = transform {
            let scale_factor = window.scale_factor();
            let layout = if area.is_some() {
                window.snap_bounds(bounds)
            } else {
                bounds.scale(scale_factor)
            };
            let upright = upright_bounds(&transform, layout);
            hitbox.bounds = to_logical(upright, scale_factor);
        }
        if let Some(area) = area {
            let visible = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            let fitted = visible.intersect(&area);
            if transform.is_none() && !fitted.is_empty() && visible != fitted {
                hitbox.bounds = Bounds::from_corners(
                    bounds.origin + (fitted.origin - visible.origin),
                    bounds.bottom_right() - (visible.bottom_right() - fitted.bottom_right()),
                );
            }
            hitbox.content_mask.bounds = hitbox.content_mask.bounds.intersect(&area);
        }
        if (transform.is_some() || area.is_some())
            && let Some(inserted) = window.next_frame.hitboxes.last_mut()
        {
            inserted.bounds = hitbox.bounds;
            inserted.content_mask = hitbox.content_mask;
        }
        if shows_view {
            crate::fast::composition::note_native_view_placement(window);
            state
                .shown_hitbox
                .set(Some((hitbox.id, window.next_frame.hitboxes.len() - 1)));
            state.holder_hitbox.set(holder);
        }
        Some(hitbox)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(hitbox) = hitbox else {
            return;
        };
        let id = self.0.0.id;
        // The view keeps its layout size, so the platform scales it as a
        // whole instead of laying out its content again each frame.
        let unscaled = crate::point(1., 1.);
        let (bounds, layout_size, scale, axis_scale) =
            match window.next_frame.scene.paint_transform() {
                Some(transform) => {
                    let layout = window.snap_bounds(bounds);
                    let scales = transform.scale();
                    let (scale, axis_scale) = if transform.is_uniform() {
                        (scales.x, unscaled)
                    } else {
                        (1., scales)
                    };
                    (
                        upright_bounds(&transform, layout),
                        layout.size,
                        scale,
                        axis_scale,
                    )
                }
                None => {
                    let bounds = window.snap_bounds(hitbox.bounds);
                    (bounds, bounds.size, 1., unscaled)
                }
            };
        let round_visible_clip =
            self.0.0.round_visible_clip.get() && scale == 1. && axis_scale == unscaled;
        let resting_offset = if window.next_frame.scene.paint_transform().is_none() {
            self.0.0.resting_offset.get()
        } else {
            Point::default()
        };
        let content_mask = ContentMask {
            bounds: if round_visible_clip {
                window.snap_bounds(hitbox.content_mask.bounds)
            } else {
                window.cover_bounds(hitbox.content_mask.bounds)
            },
        };
        let opacity = window.element_opacity();
        let hole_scale = window.scale_factor() * scale * axis_scale.x.min(axis_scale.y);
        let radii = if round_visible_clip {
            self.0.0.corner_radii.get()
        } else {
            self.0.0.hole_radii.get()
        };
        let hole_corner_radii = radii.map(|radius| ScaledPixels((radius.0 * hole_scale).max(0.)));
        window.next_frame.scene.insert_primitive(PaintNativeView {
            order: 0,
            id,
            hitbox_id: hitbox.id,
            bounds,
            content_mask,
            background: self.0.0.background.get(),
            scales_by_layer: self.0.0.scales_by_layer.get(),
            layout_size,
            scale,
            axis_scale,
            opacity: if opacity.is_nan() {
                1.
            } else {
                opacity.clamp(0., 1.)
            },
            hole_corner_radii,
            round_visible_clip,
            resting_offset,
        });
    }
}

impl Window {
    pub(crate) fn has_native_view_handles(&self) -> bool {
        !self.native_views.is_empty()
    }

    #[allow(missing_docs)]
    pub fn native_view_area(&self) -> Option<Bounds<Pixels>> {
        if self.client_corner_radii == Corners::default()
            || self.platform_window.shapes_native_window()
        {
            return None;
        }
        Some(crate::native_view_area(
            Bounds::new(Default::default(), self.viewport_size()),
            self.client_corner_radii,
        ))
    }

    #[allow(missing_docs)]
    pub fn visible_native_view_bounds(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let Some(area) = self.native_view_area() else {
            return bounds.intersect(&self.content_mask().bounds);
        };
        let (bounds, mask) = self.hitbox_geometry(bounds, self.content_mask());
        bounds.intersect(&mask.bounds).intersect(&area)
    }

    /// Tells the platform which native view, if any, the focused handle belongs to.
    pub(super) fn sync_native_view_focus(&mut self) {
        self.native_views.retain(|view| view.strong_count() > 0);
        if self.native_views.is_empty() {
            return;
        }
        let focused = self
            .focus
            .and_then(|focus| self.native_view_for_focus(focus));
        self.platform_window.set_focused_native_view(focused);
    }

    /// Ends an unfinished composition in the window's own content when keyboard
    /// input is about to move to a native view.
    ///
    /// The platform also asks for this as its own view loses keyboard input, but
    /// that request needs the app, which is already borrowed when focus is moved
    /// from inside an update. The entity being updated may also be the one that
    /// holds the composition, so this waits for the update to end.
    pub(super) fn end_composition_before_focusing_native_view(
        &mut self,
        focus: FocusId,
        cx: &mut App,
    ) {
        if self.native_view_for_focus(focus).is_none() {
            return;
        }
        self.defer(cx, |window, cx| {
            if let Some(mut input_handler) = window.platform_window.take_input_handler() {
                input_handler.unmark_text_during_update(window, cx);
                window.platform_window.set_input_handler(input_handler);
            }
        });
    }

    fn native_view_for_focus(&self, focus: FocusId) -> Option<NativeViewId> {
        self.native_views
            .iter()
            .filter_map(Weak::upgrade)
            .find(|view| view.focus_handle.id == focus)
            .map(|view| view.id)
    }

    /// The native view that a mouse event at this position reaches, if no
    /// GPUI hitbox is above it there. A native view's rounded corners are
    /// see-through, so a position in one reaches whatever is beneath the view
    /// and the element that holds it.
    pub(super) fn hit_test_native_view(&self, position: Point<Pixels>) -> Option<NativeViewId> {
        let mut see_through: Option<HitboxId> = None;
        let drag_previews = &self.rendered_frame.drag_preview_hitboxes;
        for (index, hitbox) in self.rendered_frame.hitboxes.iter().enumerate().rev() {
            if drag_previews.contains(&index) {
                continue;
            }
            let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            if !bounds.contains(&position) {
                continue;
            }
            let native_view = self
                .rendered_frame
                .scene
                .attached_native_views()
                .find(|native_view| native_view.hitbox_id == hitbox.id);
            let Some(native_view) = native_view else {
                if see_through == Some(hitbox.id) {
                    continue;
                }
                return None;
            };
            let state = self
                .native_views
                .iter()
                .filter_map(Weak::upgrade)
                .find(|view| view.id == native_view.id);
            let radii = state
                .as_ref()
                .map(|state| state.corner_radii.get())
                .unwrap_or_default();
            let contains = if native_view.round_visible_clip {
                rounded_bounds_contain(
                    to_logical(
                        native_view
                            .bounds
                            .intersect(&native_view.content_mask.bounds),
                        self.scale_factor(),
                    ),
                    radii,
                    position,
                )
            } else if native_view.is_transformed() {
                let (frame, position) = untransformed(native_view, self.scale_factor(), position);
                rounded_bounds_contain(frame, radii, position)
            } else {
                rounded_bounds_contain(hitbox.bounds, radii, position)
            };
            if contains
                && crate::fast::rounded_clip::within_rounded_clips(
                    &self.rendered_frame.scene,
                    hitbox.id,
                    position.scale(self.scale_factor()),
                )
            {
                return Some(native_view.id);
            }
            see_through = state.and_then(|state| state.holder_hitbox.get());
        }
        None
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(missing_docs)]
    pub fn native_view_input_steps_for_test(&self) -> Vec<NativeViewInputStep> {
        self.native_view_input_steps()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(missing_docs)]
    pub fn native_view_input_region_takes(&self, position: Point<Pixels>) -> bool {
        !window_takes_input(&self.native_view_input_steps(), position)
    }

    pub(super) fn native_view_input_steps(&self) -> Vec<NativeViewInputStep> {
        let scale_factor = self.scale_factor();
        let views: Vec<NativeViewInputArea> = self
            .rendered_frame
            .scene
            .attached_native_views()
            .map(|native_view| {
                let visible = to_logical(
                    native_view
                        .bounds
                        .intersect(&native_view.content_mask.bounds),
                    scale_factor,
                );
                let state = self
                    .native_views
                    .iter()
                    .filter_map(Weak::upgrade)
                    .find(|view| view.id == native_view.id);
                let radii = state
                    .as_ref()
                    .map(|state| state.corner_radii.get())
                    .unwrap_or_default();
                let rounded = radii.top_left > Pixels::ZERO
                    || radii.top_right > Pixels::ZERO
                    || radii.bottom_right > Pixels::ZERO
                    || radii.bottom_left > Pixels::ZERO;
                let shape = if !rounded || native_view.is_transformed() {
                    None
                } else if native_view.round_visible_clip {
                    Some((visible, radii))
                } else {
                    self.rendered_frame
                        .hitboxes
                        .iter()
                        .find(|hitbox| hitbox.id == native_view.hitbox_id)
                        .map(|hitbox| (hitbox.bounds, radii))
                };
                NativeViewInputArea {
                    hitbox_id: native_view.hitbox_id,
                    holder: state.and_then(|state| state.holder_hitbox.get()),
                    bounds: visible,
                    shape,
                    clips: crate::fast::rounded_clip::rounded_clips_around(
                        &self.rendered_frame.scene,
                        native_view.hitbox_id,
                    )
                    .into_iter()
                    .map(|clip| AncestorClip { clip, scale_factor })
                    .collect(),
                }
            })
            .collect();
        let pages: Vec<(usize, Bounds<Pixels>)> = self
            .rendered_frame
            .hitboxes
            .iter()
            .enumerate()
            .filter_map(|(index, hitbox)| {
                let view = views.iter().find(|view| view.hitbox_id == hitbox.id)?;
                Some((index, view.bounds))
            })
            .collect();
        let scroll_through: Vec<NativeViewInputStep> = self
            .rendered_frame
            .hitboxes
            .iter()
            .enumerate()
            .filter(|(_, hitbox)| hitbox.behavior == crate::HitboxBehavior::BlockMouseExceptScroll)
            .flat_map(|(index, hitbox)| {
                let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
                pages
                    .iter()
                    .filter(move |(page, _)| *page < index)
                    .map(move |(_, page)| bounds.intersect(page))
                    .filter(|covered| !covered.is_empty())
                    .map(NativeViewInputStep::ScrollThrough)
            })
            .collect();
        let mut steps = native_view_input_steps(
            views,
            self.rendered_frame
                .hitboxes
                .iter()
                .filter(|hitbox| hitbox.behavior != crate::HitboxBehavior::BlockMouseExceptScroll)
                .map(|hitbox| {
                    (
                        hitbox.id,
                        hitbox.bounds.intersect(&hitbox.content_mask.bounds),
                    )
                }),
        );
        if !steps.is_empty() {
            steps.extend(scroll_through);
        }
        steps
    }

    /// Dispatches a key press that the focused native view has not seen yet, if
    /// it continues a pending binding or is bound to an action the view reserved.
    pub(super) fn dispatch_key_down_before_native_view(
        &mut self,
        event: KeyDownEvent,
        cx: &mut App,
    ) -> bool {
        let Some(view) = self
            .native_views
            .iter()
            .filter_map(Weak::upgrade)
            .find(|view| Some(view.focus_handle.id) == self.focus)
        else {
            return false;
        };
        let node_id = self.focus_node_id_in_rendered_frame(self.focus);
        let dispatch_path = self.rendered_frame.dispatch_tree.dispatch_path(node_id);
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        let pending = self.pending_input_keystrokes();
        let is_pending = pending.is_some();
        let continues_pending = pending.is_some_and(|pending| {
            let mut input = pending.to_vec();
            input.push(event.keystroke.clone());
            let (bindings, is_pending, _) =
                dispatch_tree.bindings_for_input(&input, &dispatch_path);
            is_pending || !bindings.is_empty()
        });
        let is_reserved = !continues_pending && {
            let input = std::slice::from_ref(&event.keystroke);
            let (bindings, _, context_stack) =
                dispatch_tree.bindings_for_input(input, &dispatch_path);
            let reserved_actions = view.reserved_actions.borrow();
            let is_reserved = |binding: &KeyBinding| {
                reserved_actions.contains(&binding.action.as_any().type_id())
            };
            // The first key of a longer binding is reserved too, or the view
            // could keep that key and the binding would never begin.
            bindings.first().is_some_and(is_reserved)
                || dispatch_tree
                    .possible_next_bindings_for_input(input, &context_stack)
                    .iter()
                    .any(is_reserved)
        };
        if is_pending && !continues_pending {
            // The pending binding ends here, as it would in the window's own
            // content. Left pending, it would be completed by a later key even
            // after the view had used this one.
            self.flush_pending_input(cx);
        }
        if !continues_pending && !is_reserved {
            let mut taken = false;
            cx.native_view_key_takers.clone().retain(|taker| {
                taken = taken || taker(&event, self, cx);
                true
            });
            if taken {
                return true;
            }
            // The key is left for the view like any other. Dispatching it here
            // as well would dispatch it twice when the view then leaves it.
            return false;
        }
        // The key is GPUI's whether or not anything acts on it. Leaving it to
        // the view as well would have it dispatched again when the view left it.
        self.dispatch_event(PlatformInput::KeyDown(event), cx);
        true
    }

    /// Focuses the handle of a native view that the platform gave keyboard input to.
    pub(super) fn focus_native_view(&mut self, id: NativeViewId, cx: &mut App) {
        let view = self
            .native_views
            .iter()
            .filter_map(Weak::upgrade)
            .find(|view| view.id == id);
        if let Some(view) = view {
            self.focus(&view.focus_handle, cx);
        }
    }

    #[allow(missing_docs)]
    pub fn set_native_view_corner_radius(
        &self,
        view: &NativeView,
        radii: impl Into<crate::Corners<Pixels>>,
    ) {
        if view.0.window == self.handle {
            let radii = radii.into().map(|radius| (*radius).max(Pixels::ZERO));
            view.0.corner_radii.set(radii);
            self.platform_window
                .set_native_view_corner_radius(view.0.id, radii);
        }
    }

    #[allow(missing_docs)]
    pub fn set_native_view_hole_radius(
        &mut self,
        view: &NativeView,
        radii: impl Into<crate::Corners<Pixels>>,
    ) {
        if view.0.window == self.handle {
            let radii = radii.into().map(|radius| (*radius).max(Pixels::ZERO));
            if view.0.hole_radii.replace(radii) != radii {
                self.refresh();
            }
        }
    }
}

/// Where a native view shows under `transform`: `bounds` scaled by how much
/// the transform stretches each of its axes, about where the transform moves
/// its center, and never turned.
///
/// A matrix that turns, or that shears because an uneven scale is applied
/// after a turn, leaves the view upright with only the length each of its
/// axes is stretched to, so its frame, its hitbox and the rect the renderer
/// erases for it stay the same axis-aligned rectangle.
fn upright_bounds(
    transform: &PaintTransform,
    bounds: Bounds<ScaledPixels>,
) -> Bounds<ScaledPixels> {
    let center = transform.point(bounds.center());
    let scale = transform.scale();
    let size = crate::size(
        ScaledPixels(bounds.size.width.0 * scale.x),
        ScaledPixels(bounds.size.height.0 * scale.y),
    );
    Bounds {
        origin: crate::point(center.x - size.width / 2., center.y - size.height / 2.),
        size,
    }
}

struct NativeViewInputArea {
    hitbox_id: HitboxId,
    holder: Option<HitboxId>,
    bounds: Bounds<Pixels>,
    shape: Option<(Bounds<Pixels>, Corners<Pixels>)>,
    clips: Vec<AncestorClip>,
}

struct AncestorClip {
    clip: crate::fast::rounded_clip::Shape,
    scale_factor: f32,
}

impl AncestorClip {
    fn contains(&self, position: Point<Pixels>) -> bool {
        self.clip.contains(position.scale(self.scale_factor))
    }

    fn reach(&self) -> f32 {
        let radii = self.clip.radii;
        [
            radii.top_left,
            radii.top_right,
            radii.bottom_right,
            radii.bottom_left,
        ]
        .into_iter()
        .map(|radius| radius.width.0.max(radius.height.0))
        .fold(0., f32::max)
            / self.scale_factor
    }
}

impl NativeViewInputArea {
    fn contains(&self, position: Point<Pixels>) -> bool {
        self.shape
            .is_none_or(|(shape, radii)| rounded_bounds_contain(shape, radii, position))
            && self.clips.iter().all(|clip| clip.contains(position))
    }

    fn corner_reach(&self) -> Corners<f32> {
        let clip_reach = self
            .clips
            .iter()
            .map(AncestorClip::reach)
            .fold(0., f32::max);
        let own = self.shape.map(|(shape, radii)| {
            let limit = shape.size.width.0.min(shape.size.height.0) / 2.;
            radii.map(|radius| radius.0.max(0.).min(limit))
        });
        let own = own.unwrap_or_default();
        Corners {
            top_left: own.top_left.max(clip_reach),
            top_right: own.top_right.max(clip_reach),
            bottom_right: own.bottom_right.max(clip_reach),
            bottom_left: own.bottom_left.max(clip_reach),
        }
    }
}

fn native_view_input_steps(
    views: Vec<NativeViewInputArea>,
    hitboxes: impl Iterator<Item = (HitboxId, Bounds<Pixels>)>,
) -> Vec<NativeViewInputStep> {
    let mut steps = Vec::new();
    if views.is_empty() {
        return steps;
    }
    let mut sources: Vec<HitboxId> = Vec::new();
    let mut shown: Vec<Bounds<Pixels>> = Vec::new();
    let mut given_to_window: Vec<Bounds<Pixels>> = Vec::new();
    for (id, bounds) in hitboxes {
        if let Some(view) = views.iter().find(|view| view.hitbox_id == id) {
            let area = whole_pixels(view.bounds.intersect(&bounds));
            if area.is_empty() {
                continue;
            }
            let below: Vec<NativeViewInputStep> = steps
                .iter()
                .zip(&sources)
                .filter(|(_, source)| Some(**source) != view.holder)
                .map(|(step, _)| *step)
                .collect();
            let corners = corners_outside(area, view, &below);
            steps.push(NativeViewInputStep::ToView(area));
            sources.push(id);
            given_to_window.clear();
            for corner in corners {
                steps.push(NativeViewInputStep::ToWindow(corner));
                sources.push(id);
                given_to_window.push(corner);
            }
            shown.push(area);
            continue;
        }
        for view in &shown {
            let covered = bounds.intersect(view);
            if covered.is_empty()
                || given_to_window
                    .iter()
                    .any(|given| bounds_cover(given, &covered))
            {
                continue;
            }
            steps.push(NativeViewInputStep::ToWindow(covered));
            sources.push(id);
            given_to_window.push(covered);
        }
    }
    steps
}

fn bounds_cover(outer: &Bounds<Pixels>, inner: &Bounds<Pixels>) -> bool {
    outer.origin.x <= inner.origin.x
        && outer.origin.y <= inner.origin.y
        && outer.origin.x + outer.size.width >= inner.origin.x + inner.size.width
        && outer.origin.y + outer.size.height >= inner.origin.y + inner.size.height
}

fn whole_pixels(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let left = bounds.origin.x.0.round();
    let top = bounds.origin.y.0.round();
    let right = (bounds.origin.x.0 + bounds.size.width.0).round();
    let bottom = (bounds.origin.y.0 + bounds.size.height.0).round();
    Bounds {
        origin: crate::point(px(left), px(top)),
        size: crate::size(px((right - left).max(0.)), px((bottom - top).max(0.))),
    }
}

fn window_takes_input(steps: &[NativeViewInputStep], position: Point<Pixels>) -> bool {
    steps.iter().fold(true, |window_takes, step| match step {
        NativeViewInputStep::ToView(bounds) if bounds.contains(&position) => false,
        NativeViewInputStep::ToWindow(bounds) if bounds.contains(&position) => true,
        _ => window_takes,
    })
}

fn corners_outside(
    area: Bounds<Pixels>,
    view: &NativeViewInputArea,
    below: &[NativeViewInputStep],
) -> Vec<Bounds<Pixels>> {
    let left = area.origin.x.0 as i32;
    let top = area.origin.y.0 as i32;
    let right = left + area.size.width.0 as i32;
    let bottom = top + area.size.height.0 as i32;
    let center = |x: i32, y: i32| crate::point(px(x as f32 + 0.5), px(y as f32 + 0.5));
    let mut rects: Vec<Bounds<Pixels>> = Vec::new();
    let reach = view.corner_reach();
    for (radius, from_left, from_top) in [
        (reach.top_left, true, true),
        (reach.top_right, false, true),
        (reach.bottom_right, false, false),
        (reach.bottom_left, true, false),
    ] {
        if radius <= 0. {
            continue;
        }
        let reach = radius.ceil() as i32 + 1;
        let rows = if from_top {
            top..(top + reach).min(bottom)
        } else {
            (bottom - reach).max(top)..bottom
        };
        for y in rows {
            let count = (0..reach.min(right - left))
                .take_while(|offset| {
                    let x = if from_left {
                        left + offset
                    } else {
                        right - 1 - offset
                    };
                    !view.contains(center(x, y))
                })
                .count() as i32;
            let columns = if from_left {
                left..left + count
            } else {
                right - count..right
            };
            let mut outside = columns
                .filter(|&x| window_takes_input(below, center(x, y)))
                .peekable();
            while let Some(start) = outside.next() {
                let mut end = start + 1;
                while outside.next_if_eq(&end).is_some() {
                    end += 1;
                }
                let row = Bounds {
                    origin: crate::point(px(start as f32), px(y as f32)),
                    size: crate::size(px((end - start) as f32), px(1.)),
                };
                let merged = rects.iter_mut().rev().find(|rect| {
                    rect.origin.x == row.origin.x
                        && rect.size.width == row.size.width
                        && rect.origin.y + rect.size.height == row.origin.y
                });
                match merged {
                    Some(rect) => rect.size.height += px(1.),
                    None => rects.push(row),
                }
            }
        }
    }
    rects
}

fn to_logical(bounds: Bounds<ScaledPixels>, scale_factor: f32) -> Bounds<Pixels> {
    Bounds {
        origin: crate::point(
            px(bounds.origin.x.0 / scale_factor),
            px(bounds.origin.y.0 / scale_factor),
        ),
        size: crate::size(
            px(bounds.size.width.0 / scale_factor),
            px(bounds.size.height.0 / scale_factor),
        ),
    }
}

/// The frame a scaled native view is laid out in, in logical pixels, and
/// `position` moved back by the view's scale into that frame.
fn untransformed(
    native_view: &PaintNativeView,
    scale_factor: f32,
    position: Point<Pixels>,
) -> (Bounds<Pixels>, Point<Pixels>) {
    let center = native_view.bounds.center();
    let center = Point::new(center.x.0 / scale_factor, center.y.0 / scale_factor);
    let size = crate::size(
        px(native_view.layout_size.width.0 / scale_factor),
        px(native_view.layout_size.height.0 / scale_factor),
    );
    let frame = Bounds {
        origin: crate::point(
            px(center.x) - size.width / 2.,
            px(center.y) - size.height / 2.,
        ),
        size,
    };
    let scales = native_view.scales();
    let (scale_x, scale_y) = (scales.x.max(f32::EPSILON), scales.y.max(f32::EPSILON));
    let position = crate::point(
        px(center.x + (position.x.0 - center.x) / scale_x),
        px(center.y + (position.y.0 - center.y) / scale_y),
    );
    (frame, position)
}

fn rounded_bounds_contain(
    bounds: Bounds<Pixels>,
    radii: Corners<Pixels>,
    position: Point<Pixels>,
) -> bool {
    if !bounds.contains(&position) {
        return false;
    }
    let (left, top) = (bounds.origin.x.0, bounds.origin.y.0);
    let (right, bottom) = (left + bounds.size.width.0, top + bounds.size.height.0);
    let limit = bounds.size.width.0.min(bounds.size.height.0) / 2.;
    let radius = |corner: Pixels| corner.0.max(0.).min(limit);
    let (x, y) = (position.x.0, position.y.0);
    [
        (radius(radii.top_left), [left, top], [-1., -1.]),
        (radius(radii.top_right), [right, top], [1., -1.]),
        (radius(radii.bottom_right), [right, bottom], [1., 1.]),
        (radius(radii.bottom_left), [left, bottom], [-1., 1.]),
    ]
    .into_iter()
    .all(|(radius, [corner_x, corner_y], [side_x, side_y])| {
        let (dx, dy) = (
            x - (corner_x - side_x * radius),
            y - (corner_y - side_y * radius),
        );
        dx * side_x <= 0. || dy * side_y <= 0. || dx * dx + dy * dy <= radius * radius
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::HitboxId;
    use crate::{
        Context, Entity, FocusHandle, InputHandler, KeyBinding, Keystroke, Modifiers, MouseButton,
        Radians, Render, TestAppContext, UTF16Selection, VisualTestContext, WindowHandle, canvas,
        point, prelude::*, px, rgb,
    };
    use std::ops::Range;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: crate::size(px(width), px(height)),
        }
    }

    fn area(hitbox_id: HitboxId, bounds: Bounds<Pixels>) -> NativeViewInputArea {
        NativeViewInputArea {
            hitbox_id,
            holder: None,
            bounds,
            shape: None,
            clips: Vec::new(),
        }
    }

    fn rounded(
        hitbox_id: HitboxId,
        holder: Option<HitboxId>,
        bounds: Bounds<Pixels>,
        radius: f32,
    ) -> NativeViewInputArea {
        NativeViewInputArea {
            hitbox_id,
            holder,
            bounds,
            shape: Some((bounds, Corners::all(px(radius)))),
            clips: Vec::new(),
        }
    }

    #[test]
    fn a_crop_past_the_window_keeps_its_size_and_leaves_the_outside_clear() {
        let mut full = image::RgbaImage::new(4, 3);
        for pixel in full.pixels_mut() {
            *pixel = image::Rgba([9, 9, 9, 255]);
        }
        let crop = Bounds::new(
            point(crate::ScaledPixels(2.), crate::ScaledPixels(-1.)),
            crate::size(crate::ScaledPixels(5.), crate::ScaledPixels(3.)),
        );
        let image = padded_crop(&full, crop).unwrap();
        assert_eq!(image.dimensions(), (5, 3));
        assert_eq!(image.get_pixel(0, 1).0, [9, 9, 9, 255]);
        assert_eq!(image.get_pixel(1, 2).0, [9, 9, 9, 255]);
        assert_eq!(image.get_pixel(0, 0).0[3], 0);
        assert_eq!(image.get_pixel(2, 1).0[3], 0);
        assert_eq!(image.get_pixel(4, 2).0[3], 0);
        let gone = Bounds::new(
            point(crate::ScaledPixels(1.), crate::ScaledPixels(1.)),
            crate::size(crate::ScaledPixels(0.), crate::ScaledPixels(2.)),
        );
        assert!(padded_crop(&full, gone).is_err());
    }

    #[test]
    fn a_rounded_page_leaves_input_outside_its_corners_to_the_window() {
        let page = rect(10., 10., 100., 80.);
        let steps = native_view_input_steps(
            vec![rounded(HitboxId(2), None, page, 10.)],
            [(HitboxId(1), rect(0., 0., 200., 200.)), (HitboxId(2), page)].into_iter(),
        );
        let takes = |x: f32, y: f32| window_takes_input(&steps, point(px(x), px(y)));
        assert!(takes(10.5, 10.5) && takes(109.5, 10.5) && takes(10.5, 89.5) && takes(109.5, 89.5));
        assert!(
            takes(12.5, 11.5) && !takes(15.5, 15.5) && !takes(20.5, 10.5) && !takes(10.5, 20.5)
        );
        assert!(!takes(60.5, 50.5) && takes(9.5, 50.5) && takes(110.5, 50.5));
        assert!(
            steps.len() < 4 * 10 + 1,
            "corner rows that line up are merged: {steps:?}"
        );
    }

    #[test]
    fn a_rounded_page_held_above_another_gives_its_corners_to_the_page_beneath() {
        let main = rect(0., 0., 800., 600.);
        let peek = rect(100., 100., 400., 300.);
        let hitboxes = || {
            [
                (HitboxId(1), main),
                (HitboxId(2), peek),
                (HitboxId(3), peek),
            ]
            .into_iter()
        };
        let corner = point(px(100.5), px(100.5));
        let held = native_view_input_steps(
            vec![
                area(HitboxId(1), main),
                rounded(HitboxId(3), Some(HitboxId(2)), peek, 20.),
            ],
            hitboxes(),
        );
        assert!(!window_takes_input(&held, corner));
        let covered = native_view_input_steps(
            vec![
                area(HitboxId(1), main),
                rounded(HitboxId(3), None, peek, 20.),
            ],
            hitboxes(),
        );
        assert!(window_takes_input(&covered, corner));
    }

    #[test]
    fn a_hitbox_inside_one_already_given_to_the_window_adds_nothing() {
        let page = rect(0., 0., 800., 600.);
        let menu = rect(500., 40., 200., 300.);
        let steps = native_view_input_steps(
            vec![area(HitboxId(1), page)],
            [
                (HitboxId(1), page),
                (HitboxId(2), menu),
                (HitboxId(3), rect(510., 60., 180., 30.)),
                (HitboxId(4), rect(510., 100., 180., 30.)),
            ]
            .into_iter(),
        );
        assert_eq!(
            steps,
            [
                NativeViewInputStep::ToView(page),
                NativeViewInputStep::ToWindow(menu),
            ]
        );
    }

    #[gpui::test]
    fn the_input_steps_agree_with_hit_testing_in_rounded_corners(cx: &mut TestAppContext) {
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());
        window
            .update(cx, |view, window, cx| {
                let upper = new_native_view(window, cx);
                window.set_native_view_corner_radius(&upper, px(12.));
                view.rounded_view = Some(upper);
                cx.notify();
            })
            .unwrap();
        for occludes in [false, true] {
            window
                .update(cx, |view, _, cx| {
                    view.occludes_under_rounded_view = occludes;
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            let steps = window
                .update(cx, |_, window, _| window.native_view_input_steps())
                .unwrap();
            for y in 50..110 {
                for x in 50..110 {
                    let position = point(px(x as f32 + 0.5), px(y as f32 + 0.5));
                    assert_eq!(
                        window_takes_input(&steps, position),
                        platform_window.hit_test_native_view(position).is_none(),
                        "at {position:?} with occludes {occludes}: {steps:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn input_reaches_a_page_except_where_a_hitbox_above_it_takes_it() {
        let page = HitboxId(2);
        let window = rect(0., 0., 800., 600.);
        let page_bounds = rect(100., 50., 600., 500.);
        let sidebar = rect(0., 0., 300., 600.);
        let toolbar = rect(0., 0., 800., 40.);
        let steps = native_view_input_steps(
            vec![area(page, page_bounds)],
            [
                (HitboxId(1), window),
                (HitboxId(5), toolbar),
                (page, page_bounds),
                (HitboxId(3), sidebar),
                (HitboxId(4), rect(750., 0., 50., 40.)),
                (HitboxId(6), sidebar),
            ]
            .into_iter(),
        );
        assert_eq!(
            steps,
            [
                NativeViewInputStep::ToView(page_bounds),
                NativeViewInputStep::ToWindow(rect(100., 50., 200., 500.)),
            ]
        );
    }

    #[test]
    fn a_page_above_another_takes_input_back_from_hitboxes_beneath_it() {
        let main = rect(0., 0., 800., 600.);
        let peek = rect(100., 100., 400., 300.);
        let menu = rect(400., 200., 200., 300.);
        let steps = native_view_input_steps(
            vec![area(HitboxId(1), main), area(HitboxId(3), peek)],
            [
                (HitboxId(1), main),
                (HitboxId(2), menu),
                (HitboxId(3), peek),
            ]
            .into_iter(),
        );
        assert_eq!(
            steps,
            [
                NativeViewInputStep::ToView(main),
                NativeViewInputStep::ToWindow(menu),
                NativeViewInputStep::ToView(peek),
            ]
        );
        assert!(native_view_input_steps(Vec::new(), [(HitboxId(1), main)].into_iter()).is_empty());
    }

    #[gpui::test]
    fn focusing_a_native_view_gives_it_keyboard_input(cx: &mut TestAppContext) {
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());

        let id = window
            .update(cx, |view, window, cx| {
                window.focus(&view.native_view.focus_handle(cx), cx);
                view.native_view.0.id
            })
            .unwrap();
        assert_eq!(platform_window.focused_native_view(), Some(id));

        window
            .update(cx, |view, window, cx| window.focus(&view.other_focus, cx))
            .unwrap();
        assert_eq!(platform_window.focused_native_view(), None);

        window
            .update(cx, |view, window, cx| {
                window.focus(&view.native_view.focus_handle(cx), cx);
                window.blur(cx);
            })
            .unwrap();
        assert_eq!(platform_window.focused_native_view(), None);
    }

    #[gpui::test]
    fn platform_focus_of_a_native_view_focuses_its_handle(cx: &mut TestAppContext) {
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());
        let id = window
            .update(cx, |view, window, cx| {
                window.focus(&view.other_focus, cx);
                view.native_view.0.id
            })
            .unwrap();

        platform_window.simulate_native_view_focused(id);

        window
            .update(cx, |view, window, cx| {
                assert!(view.native_view.focus_handle(cx).is_focused(window));
            })
            .unwrap();
        assert_eq!(platform_window.focused_native_view(), Some(id));
    }

    #[gpui::test]
    fn only_reserved_and_pending_bindings_apply_before_a_native_view(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.bind_keys([
                KeyBinding::new("cmd-r", Reserved, None),
                KeyBinding::new("cmd-o", Ordinary, None),
                KeyBinding::new("cmd-k o", Ordinary, None),
                KeyBinding::new("cmd-j r", Reserved, None),
            ]);
        });
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());
        window
            .update(cx, |view, window, cx| {
                view.native_view.reserve_action::<Reserved>();
                window.focus(&view.native_view.focus_handle(cx), cx);
            })
            .unwrap();
        cx.run_until_parked();
        let press = |keystroke: &'static str| KeyDownEvent {
            keystroke: Keystroke::parse(keystroke).unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        let actions = |cx: &mut TestAppContext| {
            window
                .update(cx, |view, _, _| std::mem::take(&mut view.actions))
                .unwrap()
        };

        assert!(platform_window.simulate_key_down_before_native_view(press("cmd-r")));
        assert_eq!(actions(cx), ["reserved"]);

        // The view gets to see an ordinary binding's key first.
        assert!(!platform_window.simulate_key_down_before_native_view(press("cmd-o")));
        assert_eq!(actions(cx), [] as [&str; 0]);

        // Once the view has left the first key of a binding to GPUI, the rest
        // of that binding's keys are GPUI's.
        assert!(!platform_window.simulate_key_down_before_native_view(press("cmd-k")));
        cx.simulate_keystrokes(window.into(), "cmd-k");
        // A key that doesn't continue the binding ends it. The key is the
        // view's to see first, and isn't dispatched here, which would dispatch
        // it twice if the view then left it.
        assert!(!platform_window.simulate_key_down_before_native_view(press("x")));
        assert!(
            !window
                .update(cx, |_, window, _| window.has_pending_keystrokes())
                .unwrap()
        );
        let keys = |cx: &mut TestAppContext| {
            window
                .update(cx, |view, _, _| std::mem::take(&mut view.keys))
                .unwrap()
        };
        // The binding's first key is dispatched on its own, as it is when
        // the binding times out.
        assert_eq!(keys(cx), ["k"]);
        cx.simulate_keystrokes(window.into(), "x");
        assert_eq!(keys(cx), ["x"]);
        // Whether or not the view used that key, the rest of the binding's
        // keys no longer complete it, and are the view's again.
        assert!(!platform_window.simulate_key_down_before_native_view(press("o")));
        assert_eq!(actions(cx), [] as [&str; 0]);

        // The view never sees the first key of a reserved binding, which it
        // could otherwise keep.
        assert!(platform_window.simulate_key_down_before_native_view(press("cmd-j")));
        assert!(platform_window.simulate_key_down_before_native_view(press("r")));
        assert_eq!(actions(cx), ["reserved"]);

        // Nothing applies ahead of the window's own content.
        window
            .update(cx, |view, window, cx| window.focus(&view.other_focus, cx))
            .unwrap();
        assert!(!platform_window.simulate_key_down_before_native_view(press("cmd-r")));
    }

    #[gpui::test]
    fn a_key_taker_claims_only_the_keys_it_wants_before_a_native_view(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.bind_keys([
                KeyBinding::new("cmd-r", Reserved, None),
                KeyBinding::new("cmd-o", Ordinary, None),
            ]);
        });
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());
        window
            .update(cx, |view, window, cx| {
                view.native_view.reserve_action::<Reserved>();
                window.focus(&view.native_view.focus_handle(cx), cx);
            })
            .unwrap();
        cx.run_until_parked();
        let offered: std::rc::Rc<std::cell::RefCell<Vec<String>>> = Default::default();
        let seen = std::rc::Rc::clone(&offered);
        let subscription = cx.update(|cx| {
            cx.take_keys_before_native_views(move |event, _, _| {
                seen.borrow_mut().push(event.keystroke.key.clone());
                event.keystroke.modifiers.alt
            })
        });
        let press = |keystroke: &'static str| KeyDownEvent {
            keystroke: Keystroke::parse(keystroke).unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        let actions = |cx: &mut TestAppContext| {
            window
                .update(cx, |view, _, _| std::mem::take(&mut view.actions))
                .unwrap()
        };

        assert!(platform_window.simulate_key_down_before_native_view(press("cmd-alt-y")));
        assert!(platform_window.simulate_key_down_before_native_view(press("ctrl-alt-s")));
        assert!(!platform_window.simulate_key_down_before_native_view(press("cmd-o")));
        assert_eq!(actions(cx), [] as [&str; 0]);
        assert!(platform_window.simulate_key_down_before_native_view(press("cmd-r")));
        assert_eq!(actions(cx), ["reserved"]);
        assert_eq!(
            *offered.borrow(),
            ["y", "s", "o"],
            "a reserved key never reaches the taker"
        );

        drop(subscription);
        assert!(!platform_window.simulate_key_down_before_native_view(press("cmd-alt-y")));
        assert_eq!(offered.borrow().len(), 3);
    }

    #[gpui::test]
    fn mouse_reaches_a_native_view_only_where_nothing_covers_it(cx: &mut TestAppContext) {
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());
        let id = window
            .update(cx, |view, _, _| view.native_view.0.id)
            .unwrap();
        cx.run_until_parked();

        let uncovered = point(px(75.), px(75.));
        let covered = point(px(25.), px(25.));
        let outside = point(px(150.), px(150.));
        assert_eq!(platform_window.hit_test_native_view(uncovered), Some(id));
        assert_eq!(platform_window.hit_test_native_view(covered), None);
        assert_eq!(platform_window.hit_test_native_view(outside), None);
    }

    #[gpui::test]
    fn mouse_in_a_rounded_corner_reaches_the_native_view_beneath(cx: &mut TestAppContext) {
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());
        let (lower, upper) = window
            .update(cx, |view, window, cx| {
                let upper = new_native_view(window, cx);
                window.set_native_view_corner_radius(&upper, px(20.));
                view.rounded_view = Some(upper.clone());
                cx.notify();
                (view.native_view.0.id, upper.0.id)
            })
            .unwrap();
        cx.run_until_parked();

        let inside_upper = point(px(80.), px(80.));
        let clipped_corner = point(px(61.), px(61.));
        assert_eq!(
            platform_window.hit_test_native_view(inside_upper),
            Some(upper)
        );
        assert_eq!(
            platform_window.hit_test_native_view(clipped_corner),
            Some(lower)
        );
        assert_eq!(
            platform_window.hit_test_native_view(point(px(99.), px(61.))),
            Some(lower)
        );

        window
            .update(cx, |view, _, cx| {
                view.occludes_under_rounded_view = true;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            platform_window.hit_test_native_view(inside_upper),
            Some(upper)
        );
        assert_eq!(
            platform_window.hit_test_native_view(clipped_corner),
            None,
            "an element between the views keeps the corner from the view beneath"
        );
    }

    #[gpui::test]
    fn mouse_press_on_a_native_view_reaches_nothing_behind_it(cx: &mut TestAppContext) {
        let window = open_window(cx);
        cx.run_until_parked();
        let mut cx = VisualTestContext::from_window(window.into(), cx);

        // The platform passes on a press that it gives to the view.
        cx.simulate_mouse_down(
            point(px(75.), px(75.)),
            MouseButton::Left,
            Modifiers::default(),
        );

        let presses = window
            .update(&mut cx, |view, _, _| std::mem::take(&mut view.presses))
            .unwrap();
        assert_eq!(presses, ["outside cover"]);
    }

    #[gpui::test]
    fn changing_the_background_repaints_the_native_view(cx: &mut TestAppContext) {
        let window = open_window(cx);
        cx.run_until_parked();

        window
            .update(cx, |view, _, cx| {
                view.native_view.set_background(rgb(0x00ff00), cx);
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |_, window, _| {
                let backgrounds = window
                    .rendered_frame
                    .scene
                    .native_views
                    .iter()
                    .map(|native_view| native_view.background)
                    .collect::<Vec<_>>();
                assert_eq!(backgrounds, [Hsla::from(rgb(0x00ff00))]);
            })
            .unwrap();
    }

    #[gpui::test]
    fn native_view_painted_twice_shows_where_it_was_painted_first(cx: &mut TestAppContext) {
        let window = open_window(cx);
        window
            .update(cx, |view, _, cx| {
                view.paints_native_view_twice = true;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();

        window
            .update(cx, |_, window, _| {
                let bounds = window
                    .rendered_frame
                    .scene
                    .native_views
                    .iter()
                    .map(|native_view| native_view.bounds.origin.x)
                    .collect::<Vec<_>>();
                assert_eq!(bounds, [ScaledPixels::from(0.)]);
            })
            .unwrap();

        // Where the view was painted again, it isn't shown and takes no mouse
        // input, so what is behind it there gets the press.
        let id = window
            .update(cx, |view, _, _| view.native_view.0.id)
            .unwrap();
        let platform_window = cx.test_window(window.into());
        let painted_first = point(px(75.), px(75.));
        let painted_again = point(px(250.), px(50.));
        assert_eq!(
            platform_window.hit_test_native_view(painted_first),
            Some(id)
        );
        assert_eq!(platform_window.hit_test_native_view(painted_again), None);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.simulate_mouse_down(painted_again, MouseButton::Left, Modifiers::default());
        let presses = window
            .update(&mut cx, |view, _, _| std::mem::take(&mut view.presses))
            .unwrap();
        assert_eq!(presses, ["outside cover", "behind second occurrence"]);
    }

    #[gpui::test]
    fn native_view_is_drawn_in_paint_order(cx: &mut TestAppContext) {
        let window = open_window(cx);
        cx.run_until_parked();

        // The view shows through its container's background, and the element
        // painted after it covers it.
        window
            .update(cx, |_, window, _| {
                let labels = window
                    .rendered_frame
                    .scene
                    .batches()
                    .map(|batch| batch.label())
                    .collect::<Vec<_>>();
                assert_eq!(labels, ["quads (1)", "native views (1)", "quads (1)"]);
            })
            .unwrap();
    }

    #[gpui::test]
    fn native_view_stays_attached_until_its_last_handle_is_dropped(cx: &mut TestAppContext) {
        let window = open_window(cx);
        let platform_window = cx.test_window(window.into());
        let other_handle = window
            .update(cx, |view, _, _| view.native_view.clone())
            .unwrap();
        assert_eq!(platform_window.attached_native_view_count(), 1);

        window
            .update(cx, |view, window, cx| {
                view.native_view = new_native_view(window, cx);
            })
            .unwrap();
        assert_eq!(platform_window.attached_native_view_count(), 2);

        drop(other_handle);
        assert_eq!(platform_window.attached_native_view_count(), 1);
    }

    #[gpui::test]
    fn native_view_shows_nothing_in_another_window(cx: &mut TestAppContext) {
        let window = open_window(cx);
        let native_view = window
            .update(cx, |view, _, _| view.native_view.clone())
            .unwrap();
        let other_window = cx.add_window(|_, cx| TestView {
            native_view,
            other_focus: cx.focus_handle(),
            actions: Vec::new(),
            keys: Vec::new(),
            presses: Vec::new(),
            paints_native_view_twice: false,
            rounded_view: None,
            occludes_under_rounded_view: false,
            unmark_count: 0,
        });
        cx.run_until_parked();

        other_window
            .update(cx, |_, window, _| {
                assert!(window.rendered_frame.scene.native_views.is_empty());
            })
            .unwrap();
        window
            .update(cx, |_, window, _| {
                assert_eq!(window.rendered_frame.scene.native_views.len(), 1);
            })
            .unwrap();
    }

    #[gpui::test]
    fn focusing_a_native_view_ends_a_composition(cx: &mut TestAppContext) {
        let window = open_window(cx);
        window
            .update(cx, |view, window, cx| window.focus(&view.other_focus, cx))
            .unwrap();
        cx.run_until_parked();

        // The view that holds the composition moves focus from inside its own
        // update, so the composition can only be ended once that is over.
        window
            .update(cx, |view, window, cx| {
                window.focus(&view.native_view.focus_handle(cx), cx);
            })
            .unwrap();
        let unmark_count = window.update(cx, |view, _, _| view.unmark_count).unwrap();
        assert_eq!(unmark_count, 1);
    }

    struct ScaledClip(NativeView);

    impl Render for ScaledClip {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .absolute()
                    .left(px(100.))
                    .top_0()
                    .size(px(100.))
                    .overflow_hidden()
                    .scale(0.5)
                    .child(
                        div()
                            .absolute()
                            .left(px(-50.))
                            .top_0()
                            .w(px(200.))
                            .h(px(100.))
                            .child(self.0.clone()),
                    ),
            )
        }
    }

    #[gpui::test]
    fn a_native_view_under_a_scaled_clip_is_hit_where_it_shows(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| ScaledClip(new_native_view(window, cx)));
        cx.run_until_parked();
        let platform_window = cx.test_window(window.into());
        let (id, shown) = window
            .update(cx, |view, window, _| {
                let native_views = &window.rendered_frame.scene.native_views;
                assert_eq!(native_views.len(), 1);
                let native_view = native_views[0];
                let scale_factor = window.scale_factor();
                let shown = native_view
                    .bounds
                    .intersect(&native_view.content_mask.bounds);
                (
                    view.0.0.id,
                    Bounds::from_corners(
                        point(
                            px(shown.left().0 / scale_factor),
                            px(shown.top().0 / scale_factor),
                        ),
                        point(
                            px(shown.right().0 / scale_factor),
                            px(shown.bottom().0 / scale_factor),
                        ),
                    ),
                )
            })
            .unwrap();
        for x in [105., 110., 124., 126., 150., 174., 176., 190.] {
            let position = point(px(x), px(50.));
            assert_eq!(
                platform_window.hit_test_native_view(position),
                shown.contains(&position).then_some(id),
                "{x}, shown {shown:?}"
            );
        }
        assert_eq!(shown.left(), px(125.));
        assert_eq!(shown.right(), px(175.));
    }

    struct Transformed {
        view: NativeView,
        effects: Option<(f32, f32, f32, f32)>,
    }

    impl Render for Transformed {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let holder = div()
                .absolute()
                .left(px(100.))
                .top(px(100.))
                .w(px(200.))
                .h(px(100.));
            let Some((outer_scale, inner_scale, angle, opacity)) = self.effects else {
                return div().size_full().child(holder.child(self.view.clone()));
            };
            div().size_full().child(
                holder.scale(outer_scale).opacity(opacity).child(
                    div()
                        .size_full()
                        .scale(inner_scale)
                        .rotate(Radians(angle))
                        .opacity(opacity)
                        .child(self.view.clone()),
                ),
            )
        }
    }

    fn painted_native_view(
        window: WindowHandle<Transformed>,
        cx: &mut TestAppContext,
    ) -> (PaintNativeView, f32) {
        window
            .update(cx, |_, window, _| {
                let native_views = &window.rendered_frame.scene.native_views;
                assert_eq!(native_views.len(), 1);
                (native_views[0], window.scale_factor())
            })
            .unwrap()
    }

    #[gpui::test]
    fn a_native_view_carries_the_scale_and_opacity_it_is_painted_in_and_stays_upright(
        cx: &mut TestAppContext,
    ) {
        let window = cx.add_window(|window, cx| Transformed {
            view: new_native_view(window, cx),
            effects: Some((0.5, 1.5, std::f32::consts::FRAC_PI_2, 0.5)),
        });
        cx.run_until_parked();
        let (native_view, scale_factor) = painted_native_view(window, cx);
        assert!((native_view.scale - 0.75).abs() < 1e-6);
        assert!((native_view.opacity - 0.25).abs() < 1e-6);
        assert!(native_view.is_transformed());
        let layout = native_view
            .layout_size
            .map(|length| length.0 / scale_factor);
        assert_eq!((layout.width, layout.height), (200., 100.));
        // Both scales are about the holder's center, so the view's center
        // stays put, and the quarter turn leaves it upright.
        let center = native_view.bounds.center();
        let shown = native_view.bounds.size;
        for (actual, expected) in [
            (center.x.0 / scale_factor, 200.),
            (center.y.0 / scale_factor, 150.),
            (shown.width.0 / scale_factor, 150.),
            (shown.height.0 / scale_factor, 75.),
        ] {
            assert!((actual - expected).abs() < 1e-3, "{actual} != {expected}");
        }

        // The view is hit inside its upright frame, which is 150 points wide
        // and 75 tall around (200, 150).
        let platform_window = cx.test_window(window.into());
        let id = window.update(cx, |view, _, _| view.view.0.id).unwrap();
        assert_eq!(
            platform_window.hit_test_native_view(point(px(270.), px(150.))),
            Some(id)
        );
        assert_eq!(
            platform_window.hit_test_native_view(point(px(200.), px(185.))),
            Some(id)
        );
        assert_eq!(
            platform_window.hit_test_native_view(point(px(200.), px(195.))),
            None
        );
        assert_eq!(
            platform_window.hit_test_native_view(point(px(280.), px(150.))),
            None
        );

        window
            .update(cx, |view, _, cx| {
                view.effects = None;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let (native_view, scale_factor) = painted_native_view(window, cx);
        assert_eq!(native_view.scale, 1.);
        assert_eq!(native_view.opacity, 1.);
        assert!(!native_view.is_transformed());
        assert_eq!(native_view.layout_size, native_view.bounds.size);
        assert_eq!(
            native_view.bounds.origin.x.0 / scale_factor,
            100.,
            "an untransformed view is placed as before"
        );
    }

    struct TurnedOverButton {
        view: NativeView,
        scale_xy: (f32, f32),
        angle: f32,
        presses: Vec<Point<Pixels>>,
    }

    impl Render for TurnedOverButton {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (x, y) = self.scale_xy;
            div()
                .size_full()
                .child(div().id("button").absolute().size_full().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &crate::MouseDownEvent, _, _| {
                        this.presses.push(event.position)
                    }),
                ))
                .child(
                    div()
                        .absolute()
                        .left(px(100.))
                        .top(px(100.))
                        .w(px(200.))
                        .h(px(100.))
                        .scale_xy(x, y)
                        .child(
                            div()
                                .size_full()
                                .rotate(Radians(self.angle))
                                .child(self.view.clone()),
                        ),
                )
        }
    }

    /// The painted view, its hitbox, the rect the renderer erases for it, all
    /// in logical pixels, and the window's scale factor.
    fn upright_frames(
        window: WindowHandle<TurnedOverButton>,
        cx: &mut TestAppContext,
    ) -> (
        PaintNativeView,
        Bounds<Pixels>,
        Bounds<Pixels>,
        Bounds<Pixels>,
        f32,
    ) {
        window
            .update(cx, |_, window, _| {
                let native_views = &window.rendered_frame.scene.native_views;
                assert_eq!(native_views.len(), 1);
                let native_view = native_views[0];
                let scale_factor = window.scale_factor();
                let to_logical = |bounds: Bounds<ScaledPixels>| Bounds {
                    origin: point(
                        px(bounds.origin.x.0 / scale_factor),
                        px(bounds.origin.y.0 / scale_factor),
                    ),
                    size: crate::size(
                        px(bounds.size.width.0 / scale_factor),
                        px(bounds.size.height.0 / scale_factor),
                    ),
                };
                let hitbox = window
                    .rendered_frame
                    .hitboxes
                    .iter()
                    .find(|hitbox| hitbox.id == native_view.hitbox_id)
                    .expect("the view's hitbox")
                    .clone();
                let erased = native_view
                    .bounds
                    .intersect(&native_view.content_mask.bounds);
                (
                    native_view,
                    to_logical(native_view.bounds),
                    hitbox.bounds.intersect(&hitbox.content_mask.bounds),
                    to_logical(erased),
                    scale_factor,
                )
            })
            .unwrap()
    }

    fn assert_bounds_near(actual: Bounds<Pixels>, expected: [f32; 4], what: &str) {
        let actual_values = [
            actual.origin.x.0,
            actual.origin.y.0,
            actual.size.width.0,
            actual.size.height.0,
        ];
        for (actual_value, expected_value) in actual_values.into_iter().zip(expected) {
            assert!(
                (actual_value - expected_value).abs() < 1e-2,
                "{what}: {actual_values:?} != {expected:?}"
            );
        }
    }

    #[gpui::test]
    fn a_turned_native_view_stays_upright_and_leaves_its_corners_to_what_is_behind(
        cx: &mut TestAppContext,
    ) {
        let window = cx.add_window(|window, cx| TurnedOverButton {
            view: new_native_view(window, cx),
            scale_xy: (1., 1.),
            angle: std::f32::consts::FRAC_PI_4,
            presses: Vec::new(),
        });
        cx.run_until_parked();
        let (_, bounds, hitbox, erased, _) = upright_frames(window, cx);
        for (frame, what) in [(bounds, "bounds"), (hitbox, "hitbox"), (erased, "erased")] {
            assert_bounds_near(frame, [100., 100., 200., 100.], what);
        }

        let platform_window = cx.test_window(window.into());
        let id = window.update(cx, |view, _, _| view.view.0.id).unwrap();
        // Inside the bounds the turned frame would have, outside the view.
        let empty_corner = point(px(105.), px(60.));
        assert_eq!(platform_window.hit_test_native_view(empty_corner), None);
        assert_eq!(
            platform_window.hit_test_native_view(point(px(290.), px(140.))),
            Some(id),
            "the upright view is hit across its whole frame"
        );
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.simulate_mouse_down(empty_corner, MouseButton::Left, Modifiers::default());
        let presses = window
            .update(&mut cx, |view, _, _| std::mem::take(&mut view.presses))
            .unwrap();
        assert_eq!(presses, [empty_corner]);
    }

    #[gpui::test]
    fn a_native_view_under_an_uneven_scale_and_a_turn_has_one_upright_frame(
        cx: &mut TestAppContext,
    ) {
        let window = cx.add_window(|window, cx| TurnedOverButton {
            view: new_native_view(window, cx),
            scale_xy: (2., 1.),
            angle: std::f32::consts::FRAC_PI_4,
            presses: Vec::new(),
        });
        cx.run_until_parked();
        let (native_view, bounds, hitbox, erased, scale_factor) = upright_frames(window, cx);
        // Each of the view's axes is stretched by the length the matrix gives
        // it, which is the same for both here, and the parent's shear is left
        // out.
        let scale = 2.5f32.sqrt();
        let scales = native_view.scales();
        assert!((scales.x - scale).abs() < 1e-5 && (scales.y - scale).abs() < 1e-5);
        let expected = [
            200. - 100. * scale,
            150. - 50. * scale,
            200. * scale,
            100. * scale,
        ];
        for (frame, what) in [(bounds, "bounds"), (hitbox, "hitbox"), (erased, "erased")] {
            assert_bounds_near(frame, expected, what);
        }
        let layout = native_view
            .layout_size
            .map(|length| length.0 / scale_factor);
        assert_eq!((layout.width, layout.height), (200., 100.));

        let platform_window = cx.test_window(window.into());
        let corner = point(px(expected[0] + 1.), px(expected[1] + 1.));
        assert!(platform_window.hit_test_native_view(corner).is_some());
        let above = point(px(200.), px(expected[1] - 5.));
        assert_eq!(platform_window.hit_test_native_view(above), None);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.simulate_mouse_down(above, MouseButton::Left, Modifiers::default());
        let presses = window
            .update(&mut cx, |view, _, _| std::mem::take(&mut view.presses))
            .unwrap();
        assert_eq!(presses, [above]);
    }

    #[derive(Clone, Copy, PartialEq)]
    enum PinchLayout {
        Plain,
        Deferred,
        Cached,
        Covered,
    }

    struct PinchedOverNativeView {
        view: NativeView,
        holder: Entity<NativeViewHolder>,
        layout: PinchLayout,
        pinches: Vec<&'static str>,
    }

    struct NativeViewHolder {
        view: NativeView,
        renders: usize,
    }

    impl Render for NativeViewHolder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            div().size_full().child(self.view.clone())
        }
    }

    impl Render for PinchedOverNativeView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let holder = div().absolute().left(px(50.)).top(px(50.)).size(px(100.));
            let holder = match self.layout {
                PinchLayout::Plain | PinchLayout::Covered => {
                    holder.child(self.view.clone()).into_any_element()
                }
                PinchLayout::Deferred => {
                    crate::deferred(holder.child(self.view.clone())).into_any_element()
                }
                PinchLayout::Cached => holder
                    .child(
                        crate::AnyView::from(self.holder.clone())
                            .cached(crate::StyleRefinement::default().size_full()),
                    )
                    .into_any_element(),
            };
            div()
                .size_full()
                .child(div().absolute().size_full().on_pinch(
                    cx.listener(|this, _: &crate::PinchEvent, _, _| this.pinches.push("behind")),
                ))
                .child(
                    div()
                        .absolute()
                        .left(px(100.))
                        .top(px(100.))
                        .size(px(200.))
                        .on_pinch(cx.listener(|this, _: &crate::PinchEvent, _, _| {
                            this.pinches.push("ancestor")
                        }))
                        .child(holder),
                )
                .when(self.layout == PinchLayout::Covered, |page| {
                    page.child(
                        div()
                            .absolute()
                            .left(px(180.))
                            .top(px(180.))
                            .size(px(100.))
                            .block_mouse_except_scroll(),
                    )
                })
        }
    }

    fn open_pinch_window(
        layout: PinchLayout,
        cx: &mut TestAppContext,
    ) -> (WindowHandle<PinchedOverNativeView>, VisualTestContext) {
        let window = cx.add_window(|window, cx| {
            let view = new_native_view(window, cx);
            PinchedOverNativeView {
                holder: cx.new(|_| NativeViewHolder {
                    view: view.clone(),
                    renders: 0,
                }),
                view,
                layout,
                pinches: Vec::new(),
            }
        });
        cx.run_until_parked();
        (window, VisualTestContext::from_window(window.into(), cx))
    }

    fn pinch_at(
        window: WindowHandle<PinchedOverNativeView>,
        cx: &mut VisualTestContext,
        x: f32,
        y: f32,
    ) -> Vec<&'static str> {
        cx.simulate_event(crate::PinchEvent {
            position: point(px(x), px(y)),
            delta: 0.1,
            modifiers: Modifiers::default(),
            phase: crate::TouchPhase::Moved,
            ..Default::default()
        });
        window
            .update(cx, |view, _, _| std::mem::take(&mut view.pinches))
            .unwrap()
    }

    #[gpui::test]
    fn a_pinch_over_a_native_view_reaches_its_ancestors_only(cx: &mut TestAppContext) {
        for layout in [PinchLayout::Plain, PinchLayout::Deferred] {
            let (window, mut cx) = open_pinch_window(layout, cx);
            let cx = &mut cx;
            assert_eq!(
                pinch_at(window, cx, 200., 200.),
                ["ancestor"],
                "over the native view"
            );
            assert_eq!(
                pinch_at(window, cx, 110., 110.),
                ["ancestor", "behind"],
                "beside the native view, as before"
            );
            assert_eq!(pinch_at(window, cx, 50., 50.), ["behind"]);
        }
    }

    #[gpui::test]
    fn a_pinch_over_a_native_view_in_a_reused_cached_view_reaches_its_ancestors(
        cx: &mut TestAppContext,
    ) {
        let (window, mut cx) = open_pinch_window(PinchLayout::Cached, cx);
        let cx = &mut cx;
        assert_eq!(pinch_at(window, cx, 200., 200.), ["ancestor"]);
        let renders = |cx: &mut VisualTestContext| {
            window
                .update(cx, |view, _, cx| view.holder.read(cx).renders)
                .unwrap()
        };
        let renders_before = renders(cx);
        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.run_until_parked();
        assert_eq!(renders(cx), renders_before, "the cached view is reused");
        assert_eq!(pinch_at(window, cx, 200., 200.), ["ancestor"]);
    }

    #[gpui::test]
    fn a_pinch_through_an_overlay_over_a_native_view_skips_its_holders(cx: &mut TestAppContext) {
        let (window, mut cx) = open_pinch_window(PinchLayout::Covered, cx);
        let cx = &mut cx;
        assert_eq!(
            pinch_at(window, cx, 190., 190.),
            Vec::<&str>::new(),
            "under the overlay"
        );
        assert_eq!(pinch_at(window, cx, 160., 160.), ["ancestor"]);
    }

    struct ClaimingPinchHolder {
        view: NativeView,
        claims: bool,
    }

    impl Render for ClaimingPinchHolder {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .absolute()
                    .left(px(50.))
                    .top(px(50.))
                    .size(px(100.))
                    .on_pinch(cx.listener(|this, _: &crate::PinchEvent, _, cx| {
                        if this.claims {
                            cx.stop_propagation();
                        }
                    }))
                    .child(self.view.clone()),
            )
        }
    }

    #[gpui::test]
    fn a_pinch_a_holder_stops_over_its_native_view_does_not_propagate(cx: &mut TestAppContext) {
        for claims in [true, false] {
            let window = cx.add_window(|window, cx| ClaimingPinchHolder {
                view: new_native_view(window, cx),
                claims,
            });
            cx.run_until_parked();
            let platform_window = cx.test_window(window.into());
            let over_view = point(px(100.), px(100.));
            assert!(platform_window.hit_test_native_view(over_view).is_some());
            let result = cx
                .update_window(window.into(), |_, window, cx| {
                    window.dispatch_event(
                        PlatformInput::Pinch(crate::PinchEvent {
                            position: over_view,
                            delta: 0.1,
                            modifiers: Modifiers::default(),
                            phase: crate::TouchPhase::Started,
                            ..Default::default()
                        }),
                        cx,
                    )
                })
                .unwrap();
            assert_eq!(result.propagate, !claims);
        }
    }

    struct RetryingHolder {
        child: crate::AnyElement,
        holder: Rc<Cell<Option<HitboxId>>>,
        pinches: Rc<Cell<usize>>,
    }

    impl Element for RetryingHolder {
        type RequestLayoutState = ();
        type PrepaintState = Hitbox;

        fn id(&self) -> Option<ElementId> {
            None
        }

        fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, ()) {
            let child = self.child.request_layout(window, cx);
            let mut style = Style::default();
            style.size.width = px(100.).into();
            style.size.height = px(100.).into();
            (window.request_layout(style, [child], cx), ())
        }

        fn prepaint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            _: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) -> Hitbox {
            let rolled_back = window.transact(|window| {
                window.insert_hitbox(bounds, HitboxBehavior::Normal);
                Err::<(), ()>(())
            });
            assert!(rolled_back.is_err());
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            self.holder.set(Some(hitbox.id));
            self.child.prepaint(window, cx);
            hitbox
        }

        fn paint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            _: Bounds<Pixels>,
            _: &mut (),
            hitbox: &mut Hitbox,
            window: &mut Window,
            cx: &mut App,
        ) {
            self.child.paint(window, cx);
            let hitbox = hitbox.clone();
            let pinches = self.pinches.clone();
            window.on_mouse_event(move |_: &crate::PinchEvent, phase, window, _| {
                if phase == crate::DispatchPhase::Bubble && hitbox.should_handle_pinch(window) {
                    pinches.set(pinches.get() + 1);
                }
            });
        }
    }

    struct RetriedHolderView {
        view: NativeView,
        holder: Rc<Cell<Option<HitboxId>>>,
        pinches: Rc<Cell<usize>>,
    }

    impl Render for RetriedHolderView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(RetryingHolder {
                child: self.view.clone().into_any_element(),
                holder: self.holder.clone(),
                pinches: self.pinches.clone(),
            })
        }
    }

    #[gpui::test]
    fn a_rolled_back_hitbox_does_not_stay_the_holder_of_a_native_view(cx: &mut TestAppContext) {
        let holder = Rc::new(Cell::new(None));
        let pinches = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let (holder, pinches) = (holder.clone(), pinches.clone());
            move |window, cx| RetriedHolderView {
                view: new_native_view(window, cx),
                holder,
                pinches,
            }
        });
        cx.run_until_parked();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let (ancestors, dangling) = window
            .update(&mut cx, |_, window, _| {
                let frame = &window.rendered_frame;
                let parent_of = |id: HitboxId| {
                    frame
                        .hitboxes
                        .iter()
                        .find(|hitbox| hitbox.id == id)
                        .and_then(|hitbox| hitbox.parent)
                };
                let ancestors =
                    std::iter::successors(parent_of(frame.scene.native_views[0].hitbox_id), |id| {
                        parent_of(*id)
                    })
                    .collect::<Vec<_>>();
                let dangling = frame
                    .hitboxes
                    .iter()
                    .filter_map(|hitbox| hitbox.parent)
                    .filter(|parent| frame.hitboxes.iter().all(|hitbox| hitbox.id != *parent))
                    .collect::<Vec<_>>();
                (ancestors, dangling)
            })
            .unwrap();
        assert_eq!(dangling, [], "parents that were rolled back");
        assert!(
            ancestors.contains(&holder.get().unwrap()),
            "the live holder holds the native view: {ancestors:?}"
        );
        cx.simulate_event(crate::PinchEvent {
            position: point(px(50.), px(50.)),
            delta: 0.1,
            modifiers: Modifiers::default(),
            phase: crate::TouchPhase::Moved,
            ..Default::default()
        });
        assert_eq!(pinches.get(), 1, "the live holder hears the pinch");
    }

    struct PanicsInPrepaint;

    impl Element for PanicsInPrepaint {
        type RequestLayoutState = ();
        type PrepaintState = ();

        fn id(&self) -> Option<ElementId> {
            None
        }

        fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, ()) {
            (window.request_layout(Style::default(), [], cx), ())
        }

        fn prepaint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            _: Bounds<Pixels>,
            _: &mut (),
            _: &mut Window,
            _: &mut App,
        ) {
            panic!("prepaint failed");
        }

        fn paint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            _: Bounds<Pixels>,
            _: &mut (),
            _: &mut (),
            _: &mut Window,
            _: &mut App,
        ) {
        }
    }

    struct CatchingParentView {
        owners: Rc<Cell<Option<(usize, usize)>>>,
    }

    impl Render for CatchingParentView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let owners = self.owners.clone();
            div().size_full().child(
                canvas(
                    |_, window, cx| {
                        let mut child = PanicsInPrepaint.into_any_element();
                        child.layout_as_root(crate::AvailableSpace::min_size(), window, cx);
                        let before = window.hitbox_owners.len();
                        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            child.prepaint(window, cx);
                        }));
                        assert!(caught.is_err());
                        (before, window.hitbox_owners.len())
                    },
                    move |_, depths, _, _| owners.set(Some(depths)),
                )
                .size_full(),
            )
        }
    }

    #[gpui::test]
    fn a_caught_panic_in_a_child_prepaint_leaves_the_hitbox_owners_balanced(
        cx: &mut TestAppContext,
    ) {
        let owners = Rc::new(Cell::new(None));
        let window = cx.add_window({
            let owners = owners.clone();
            move |_, _| CatchingParentView { owners }
        });
        cx.run_until_parked();
        let (before, after) = owners.get().expect("the parent painted");
        assert_eq!(after, before, "inside the parent's prepaint");
        let leftover = window
            .update(cx, |_, window, _| window.hitbox_owners.len())
            .unwrap();
        assert_eq!(leftover, 0, "after the frame");
    }

    actions!(native_view_tests, [Reserved, Ordinary]);

    struct TestView {
        native_view: NativeView,
        other_focus: FocusHandle,
        actions: Vec<&'static str>,
        /// The key presses dispatched to the window's content.
        keys: Vec<String>,
        presses: Vec<&'static str>,
        paints_native_view_twice: bool,
        rounded_view: Option<NativeView>,
        occludes_under_rounded_view: bool,
        /// How many times the input handler of the "cover" element was told to
        /// end its composition.
        unmark_count: usize,
    }

    impl Render for TestView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .on_action(cx.listener(|this, _: &Reserved, _, _| this.actions.push("reserved")))
                .on_action(cx.listener(|this, _: &Ordinary, _, _| this.actions.push("ordinary")))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| {
                    this.keys.push(event.keystroke.key.clone())
                }))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(px(100.))
                        .bg(rgb(0xff0000))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| this.presses.push("behind view")),
                        )
                        .child(self.native_view.clone()),
                )
                .when(self.occludes_under_rounded_view, |this| {
                    this.child(
                        div()
                            .id("under rounded view")
                            .absolute()
                            .top(px(60.))
                            .left(px(60.))
                            .size(px(40.))
                            .occlude(),
                    )
                })
                .when_some(self.rounded_view.clone(), |this, rounded_view| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(60.))
                            .left(px(60.))
                            .size(px(40.))
                            .child(rounded_view),
                    )
                })
                .when(self.paints_native_view_twice, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(200.))
                            .size(px(100.))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.presses.push("behind second occurrence")
                                }),
                            )
                            .child(self.native_view.clone()),
                    )
                })
                .child(
                    div()
                        .id("cover")
                        .track_focus(&self.other_focus)
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(px(50.))
                        .occlude()
                        .bg(rgb(0x0000ff))
                        .on_mouse_down_out(
                            cx.listener(|this, _, _, _| this.presses.push("outside cover")),
                        )
                        .child({
                            let focus = self.other_focus.clone();
                            let view = cx.entity();
                            canvas(
                                |_, _, _| {},
                                move |_, _, window, cx| {
                                    window.handle_input(&focus, TestInput { view }, cx);
                                },
                            )
                            .size_full()
                        }),
                )
        }
    }

    /// Reaches its view as an element's input handler does, by updating it.
    struct TestInput {
        view: Entity<TestView>,
    }

    impl InputHandler for TestInput {
        fn selected_text_range(
            &mut self,
            _: bool,
            _: &mut Window,
            _: &mut App,
        ) -> Option<UTF16Selection> {
            None
        }

        fn marked_text_range(&mut self, _: &mut Window, _: &mut App) -> Option<Range<usize>> {
            None
        }

        fn text_for_range(
            &mut self,
            _: Range<usize>,
            _: &mut Option<Range<usize>>,
            _: &mut Window,
            _: &mut App,
        ) -> Option<String> {
            None
        }

        fn replace_text_in_range(
            &mut self,
            _: Option<Range<usize>>,
            _: &str,
            _: &mut Window,
            _: &mut App,
        ) {
        }

        fn replace_and_mark_text_in_range(
            &mut self,
            _: Option<Range<usize>>,
            _: &str,
            _: Option<Range<usize>>,
            _: &mut Window,
            _: &mut App,
        ) {
        }

        fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
            self.view.update(cx, |view, _| view.unmark_count += 1);
        }

        fn bounds_for_range(
            &mut self,
            _: Range<usize>,
            _: &mut Window,
            _: &mut App,
        ) -> Option<Bounds<Pixels>> {
            None
        }

        fn character_index_for_point(
            &mut self,
            _: Point<Pixels>,
            _: &mut Window,
            _: &mut App,
        ) -> Option<usize> {
            None
        }
    }

    struct StretchedView {
        view: NativeView,
        scale_xy: (f32, f32),
        angle: f32,
    }

    impl Render for StretchedView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (x, y) = self.scale_xy;
            div().size_full().child(
                div()
                    .absolute()
                    .left(px(100.))
                    .top(px(100.))
                    .w(px(200.))
                    .h(px(100.))
                    .scale_xy(x, y)
                    .rotate(Radians(self.angle))
                    .child(self.view.clone()),
            )
        }
    }

    fn painted_stretched_view(
        window: WindowHandle<StretchedView>,
        cx: &mut TestAppContext,
    ) -> (PaintNativeView, f32) {
        window
            .update(cx, |_, window, _| {
                let native_views = &window.rendered_frame.scene.native_views;
                assert_eq!(native_views.len(), 1);
                (native_views[0], window.scale_factor())
            })
            .unwrap()
    }

    #[gpui::test]
    fn a_native_view_carries_the_scale_of_each_axis_it_is_painted_in(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| StretchedView {
            view: new_native_view(window, cx),
            scale_xy: (0.5, 2.),
            angle: 0.,
        });
        cx.run_until_parked();
        let (native_view, scale_factor) = painted_stretched_view(window, cx);
        assert_eq!(native_view.scale, 1.);
        assert_eq!(native_view.axis_scale, point(0.5, 2.));
        assert_eq!(native_view.scales(), point(0.5, 2.));
        assert!(native_view.is_transformed());
        let in_points = |length: ScaledPixels| length.0 / scale_factor;
        assert_eq!(
            (
                in_points(native_view.layout_size.width),
                in_points(native_view.layout_size.height)
            ),
            (200., 100.)
        );
        assert_eq!(
            (
                in_points(native_view.bounds.origin.x),
                in_points(native_view.bounds.origin.y),
                in_points(native_view.bounds.size.width),
                in_points(native_view.bounds.size.height),
            ),
            (150., 50., 100., 200.)
        );

        let platform_window = cx.test_window(window.into());
        let id = window.update(cx, |view, _, _| view.view.0.id).unwrap();
        assert_eq!(
            platform_window.hit_test_native_view(point(px(160.), px(60.))),
            Some(id),
            "the view is hit where it is drawn, above its layout"
        );
        assert_eq!(
            platform_window.hit_test_native_view(point(px(120.), px(150.))),
            None,
            "and not in its layout beside where it is drawn"
        );

        window
            .update(cx, |view, _, cx| {
                view.scale_xy = (0.5, 0.5);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let (native_view, _) = painted_stretched_view(window, cx);
        assert_eq!(native_view.scale, 0.5);
        assert_eq!(native_view.axis_scale, point(1., 1.));

        window
            .update(cx, |view, _, cx| {
                view.scale_xy = (0.5, 2.);
                view.angle = std::f32::consts::FRAC_PI_2;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let (native_view, scale_factor) = painted_stretched_view(window, cx);
        let scales = native_view.scales();
        assert!((scales.x - 0.5).abs() < 1e-6 && (scales.y - 2.).abs() < 1e-6);
        let shown = native_view
            .bounds
            .size
            .map(|length| length.0 / scale_factor);
        assert!((shown.width - 100.).abs() < 1e-3 && (shown.height - 200.).abs() < 1e-3);
        assert_eq!(
            platform_window.hit_test_native_view(point(px(200.), px(240.))),
            Some(id),
            "the turned view stays upright, stretched along its own axes"
        );
        assert_eq!(
            platform_window.hit_test_native_view(point(px(290.), px(150.))),
            None
        );
    }

    fn open_window(cx: &mut TestAppContext) -> WindowHandle<TestView> {
        cx.add_window(|window, cx| TestView {
            native_view: new_native_view(window, cx),
            other_focus: cx.focus_handle(),
            actions: Vec::new(),
            keys: Vec::new(),
            presses: Vec::new(),
            paints_native_view_twice: false,
            rounded_view: None,
            occludes_under_rounded_view: false,
            unmark_count: 0,
        })
    }

    fn new_native_view(window: &mut Window, cx: &mut App) -> NativeView {
        // SAFETY: The test platform never reads the view it is given.
        unsafe { NativeView::new(NonNull::dangling(), window, cx) }
            .expect("the test platform attaches native views")
    }

    struct DragOverNativeView {
        native_view: NativeView,
        payload: crate::ExternalDragPayload,
        resolved: Rc<Cell<usize>>,
        ready: Rc<Cell<bool>>,
        ghost_occludes: Rc<Cell<bool>>,
    }

    struct DragGhost(bool);

    impl Render for DragGhost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size(px(100.)).when(self.0, |ghost| ghost.occlude())
        }
    }

    impl Render for DragOverNativeView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let payload = self.payload.clone();
            let resolved = self.resolved.clone();
            let ready = self.ready.clone();
            let ghost_occludes = self.ghost_occludes.clone();
            div()
                .size_full()
                .child(
                    div()
                        .id("drag source")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(px(50.))
                        .on_drag((), move |_, _, _, cx| {
                            let occludes = ghost_occludes.get();
                            cx.new(|_| DragGhost(occludes))
                        })
                        .map(move |source| match payload {
                            crate::ExternalDragPayload::Files(files) => source
                                .external_file_drag_payload(move |_: &(), _, _| {
                                    resolved.set(resolved.get() + 1);
                                    ready.get().then(|| files.clone())
                                }),
                            text => source.external_drag_payload(move |_: &(), _, _| {
                                resolved.set(resolved.get() + 1);
                                ready.get().then(|| text.clone())
                            }),
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(100.))
                        .size(px(100.))
                        .child(self.native_view.clone()),
                )
        }
    }

    fn drag_toward_native_view(
        cx: &mut TestAppContext,
        payload: crate::ExternalDragPayload,
    ) -> (
        WindowHandle<DragOverNativeView>,
        crate::platform::TestWindow,
        Rc<Cell<usize>>,
    ) {
        use crate::{InputEvent as _, MouseDownEvent, MouseMoveEvent};
        let resolved = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let resolved = resolved.clone();
            move |window, cx| DragOverNativeView {
                native_view: new_native_view(window, cx),
                payload,
                resolved,
                ready: Rc::new(Cell::new(true)),
                ghost_occludes: Rc::new(Cell::new(false)),
            }
        });
        let platform_window = cx.test_window(window.into());
        platform_window.set_start_external_drag_result(true);
        cx.run_until_parked();
        window
            .update(cx, |_, window, cx| {
                window.dispatch_event(
                    MouseDownEvent {
                        position: point(px(10.), px(10.)),
                        button: MouseButton::Left,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseMoveEvent {
                        position: point(px(70.), px(30.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }
                    .to_platform_input(),
                    cx,
                );
                assert!(cx.has_active_drag(), "the drag starts inside the window");
            })
            .unwrap();
        (window, platform_window, resolved)
    }

    fn drag_to(
        cx: &mut TestAppContext,
        window: WindowHandle<DragOverNativeView>,
        position: Point<Pixels>,
    ) {
        use crate::{InputEvent as _, MouseMoveEvent};
        window
            .update(cx, |_, window, cx| {
                window.dispatch_event(
                    MouseMoveEvent {
                        position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_file_drag_hands_off_to_the_platform_over_a_native_view(cx: &mut TestAppContext) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let (window, platform_window, resolved) = drag_toward_native_view(
            cx,
            crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(path.clone(), false)])),
        );
        assert_eq!(resolved.get(), 0);
        assert!(
            platform_window.external_drag_files().is_empty(),
            "over GPUI content the drag stays inside"
        );
        drag_to(cx, window, point(px(150.), px(50.)));
        assert_eq!(platform_window.external_drag_files(), vec![(path, false)]);
        window
            .update(cx, |_, _, cx| {
                assert!(!cx.has_active_drag(), "the platform owns the drag")
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_file_drag_whose_files_come_late_still_hands_off_over_the_native_view(
        cx: &mut TestAppContext,
    ) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let (window, platform_window, resolved) = drag_toward_native_view(
            cx,
            crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(path.clone(), false)])),
        );
        let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
        ready.set(false);
        drag_to(cx, window, point(px(150.), px(50.)));
        drag_to(cx, window, point(px(160.), px(50.)));
        assert_eq!(
            resolved.get(),
            2,
            "the files are asked for again on each move"
        );
        assert!(platform_window.external_drag_files().is_empty());
        ready.set(true);
        window
            .update(cx, |_, window, cx| window.offer_active_drag_to_platform(cx))
            .unwrap();
        assert_eq!(
            platform_window.external_drag_files(),
            vec![(path, false)],
            "files that come ready while the pointer rests over the page still hand off"
        );
        window
            .update(cx, |_, _, cx| assert!(!cx.has_active_drag()))
            .unwrap();
    }

    #[gpui::test]
    fn a_drag_preview_with_a_hitbox_never_hides_the_native_view_beneath(cx: &mut TestAppContext) {
        use crate::{InputEvent as _, MouseDownEvent, MouseMoveEvent};
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let window = cx.add_window(|window, cx| DragOverNativeView {
            native_view: new_native_view(window, cx),
            payload: crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(
                path.clone(),
                false,
            )])),
            resolved: Rc::new(Cell::new(0)),
            ready: Rc::new(Cell::new(true)),
            ghost_occludes: Rc::new(Cell::new(true)),
        });
        let platform_window = cx.test_window(window.into());
        platform_window.set_start_external_drag_result(true);
        cx.run_until_parked();
        window
            .update(cx, |_, window, cx| {
                window.dispatch_event(
                    MouseDownEvent {
                        position: point(px(10.), px(10.)),
                        button: MouseButton::Left,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseMoveEvent {
                        position: point(px(20.), px(20.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }
                    .to_platform_input(),
                    cx,
                );
                assert!(cx.has_active_drag());
            })
            .unwrap();
        drag_to(cx, window, point(px(90.), px(50.)));
        cx.run_until_parked();
        assert!(platform_window.external_drag_files().is_empty());
        drag_to(cx, window, point(px(150.), px(50.)));
        assert_eq!(
            platform_window.external_drag_files(),
            vec![(path, false)],
            "the preview drawn under the pointer doesn't count as covering the page"
        );
    }

    #[gpui::test]
    fn a_text_drag_over_a_native_view_waits_for_the_window_edge(cx: &mut TestAppContext) {
        let (window, platform_window, resolved) =
            drag_toward_native_view(cx, crate::ExternalDragPayload::Text("hello".into()));
        drag_to(cx, window, point(px(150.), px(50.)));
        assert!(platform_window.external_drag_texts().is_empty());
        assert_eq!(
            resolved.get(),
            0,
            "a text drag is never asked for its payload over a native view"
        );
        window
            .update(cx, |_, _, cx| {
                assert!(cx.has_active_drag(), "the drag is still GPUI's")
            })
            .unwrap();
        drag_to(cx, window, point(px(-10.), px(-10.)));
        assert_eq!(
            platform_window.external_drag_texts(),
            vec!["hello".to_owned()]
        );
        assert_eq!(resolved.get(), 1);
    }

    fn still_dragging_inside(
        cx: &mut TestAppContext,
        window: WindowHandle<DragOverNativeView>,
    ) -> bool {
        window.update(cx, |_, _, cx| cx.has_active_drag()).unwrap()
    }

    #[gpui::test]
    fn a_drag_held_as_the_app_is_left_hands_off_to_the_platform_where_it_is(
        cx: &mut TestAppContext,
    ) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let (window, platform_window, _) = drag_toward_native_view(
            cx,
            crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(path.clone(), false)])),
        );
        platform_window.simulate_active_status_change(false);
        assert_eq!(
            platform_window.external_drag_files(),
            vec![(path, false)],
            "the platform keeps the files following the pointer into the app switched to"
        );
        assert!(
            !still_dragging_inside(cx, window),
            "the platform owns the drag"
        );
        let (text_window, text_platform_window, _) =
            drag_toward_native_view(cx, crate::ExternalDragPayload::Text("hello".into()));
        text_platform_window.simulate_active_status_change(false);
        assert_eq!(
            text_platform_window.external_drag_texts(),
            vec!["hello".to_owned()]
        );
        assert!(!still_dragging_inside(cx, text_window));
    }

    #[gpui::test]
    fn files_ready_after_the_app_is_left_still_hand_off_until_it_comes_back(
        cx: &mut TestAppContext,
    ) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        for comes_back in [false, true] {
            let (window, platform_window, _) = drag_toward_native_view(
                cx,
                crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(
                    path.clone(),
                    false,
                )])),
            );
            let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
            ready.set(false);
            platform_window.simulate_active_status_change(false);
            assert!(platform_window.external_drag_files().is_empty());
            assert!(still_dragging_inside(cx, window));
            if comes_back {
                platform_window.simulate_active_status_change(true);
            }
            ready.set(true);
            window
                .update(cx, |_, window, cx| window.offer_active_drag_to_platform(cx))
                .unwrap();
            if comes_back {
                assert!(
                    platform_window.external_drag_files().is_empty(),
                    "back in the active window the drag waits for the edge again"
                );
                assert!(still_dragging_inside(cx, window));
            } else {
                assert_eq!(
                    platform_window.external_drag_files(),
                    vec![(path.clone(), false)],
                    "files checked after the switch still follow the pointer out"
                );
                assert!(!still_dragging_inside(cx, window));
            }
        }
    }

    #[gpui::test]
    fn a_file_ready_after_the_button_was_released_in_another_app_ends_the_drag(
        cx: &mut TestAppContext,
    ) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let (window, platform_window, _) = drag_toward_native_view(
            cx,
            crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(path, false)])),
        );
        let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
        ready.set(false);
        platform_window.simulate_active_status_change(false);
        assert!(still_dragging_inside(cx, window));
        platform_window.set_primary_mouse_button_held(false);
        ready.set(true);
        window
            .update(cx, |_, window, cx| window.offer_active_drag_to_platform(cx))
            .unwrap();
        assert!(
            platform_window.external_drag_files().is_empty(),
            "a released button starts no platform drag"
        );
        assert!(
            !still_dragging_inside(cx, window),
            "the drop happened in another app, so nothing is left dragging"
        );
    }

    #[gpui::test]
    fn a_handoff_the_platform_declines_after_the_app_is_left_ends_the_drag(
        cx: &mut TestAppContext,
    ) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let (window, platform_window, _) = drag_toward_native_view(
            cx,
            crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(path, false)])),
        );
        platform_window.set_start_external_drag_result(false);
        platform_window.simulate_active_status_change(false);
        assert!(
            !still_dragging_inside(cx, window),
            "the window no longer sees the release, so a declined drag cannot wait for it"
        );
    }

    #[gpui::test]
    fn leaving_another_window_leaves_this_windows_drag_alone(cx: &mut TestAppContext) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        for ready_when_left in [true, false] {
            let (window, platform_window, resolved) = drag_toward_native_view(
                cx,
                crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(
                    path.clone(),
                    false,
                )])),
            );
            let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
            ready.set(ready_when_left);
            let other = cx.add_window(|window, cx| DragOverNativeView {
                native_view: new_native_view(window, cx),
                payload: crate::ExternalDragPayload::Text("other".into()),
                resolved: Rc::new(Cell::new(0)),
                ready: Rc::new(Cell::new(true)),
                ghost_occludes: Rc::new(Cell::new(false)),
            });
            let other_platform_window = cx.test_window(other.into());
            other_platform_window.set_start_external_drag_result(true);
            cx.run_until_parked();
            let resolved_before = resolved.get();
            other_platform_window.simulate_active_status_change(false);
            assert!(other_platform_window.external_drag_files().is_empty());
            assert_eq!(
                resolved.get(),
                resolved_before,
                "only the window the drag started in asks for its files"
            );
            assert!(still_dragging_inside(cx, window));
            ready.set(true);
            platform_window.simulate_active_status_change(false);
            assert_eq!(
                platform_window.external_drag_files(),
                vec![(path.clone(), false)],
                "the drag's own window still hands it off"
            );
            assert!(!still_dragging_inside(cx, window));
        }
    }

    #[gpui::test]
    fn text_declined_as_the_app_is_left_is_not_asked_for_again(cx: &mut TestAppContext) {
        let (window, platform_window, resolved) =
            drag_toward_native_view(cx, crate::ExternalDragPayload::Text("hello".into()));
        let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
        ready.set(false);
        platform_window.simulate_active_status_change(false);
        let resolved_once = resolved.get();
        assert_eq!(resolved_once, 1);
        for position in [point(px(-10.), px(-10.)), point(px(-40.), px(-20.))] {
            drag_to(cx, window, position);
        }
        assert_eq!(
            resolved.get(),
            resolved_once,
            "a declined text drag is asked once per gesture"
        );
        assert!(platform_window.external_drag_texts().is_empty());
    }

    #[gpui::test]
    fn coming_back_after_releasing_in_another_app_ends_the_drag_before_its_files_are_ready(
        cx: &mut TestAppContext,
    ) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let (window, platform_window, _) = drag_toward_native_view(
            cx,
            crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(path, false)])),
        );
        let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
        ready.set(false);
        platform_window.simulate_active_status_change(false);
        assert!(still_dragging_inside(cx, window));
        platform_window.set_primary_mouse_button_held(false);
        platform_window.simulate_active_status_change(true);
        assert!(
            !still_dragging_inside(cx, window),
            "the release happened elsewhere, so returning ends the drag at once"
        );
        ready.set(true);
        window
            .update(cx, |_, window, cx| window.offer_active_drag_to_platform(cx))
            .unwrap();
        assert!(
            platform_window.external_drag_files().is_empty(),
            "files checked after the return start no platform drag"
        );
        assert!(!still_dragging_inside(cx, window));
    }

    #[gpui::test]
    fn releasing_after_coming_back_before_the_files_are_ready_ends_the_drag(
        cx: &mut TestAppContext,
    ) {
        let path = std::path::PathBuf::from("/tmp/report.pdf");
        let (window, platform_window, _) = drag_toward_native_view(
            cx,
            crate::ExternalDragPayload::Files(crate::FileDragPaths::new([(path, false)])),
        );
        let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
        ready.set(false);
        platform_window.simulate_active_status_change(false);
        assert!(still_dragging_inside(cx, window));
        platform_window.simulate_active_status_change(true);
        assert!(
            still_dragging_inside(cx, window),
            "the button is still held, so the drag carries on in the window"
        );
        platform_window.set_primary_mouse_button_held(false);
        ready.set(true);
        window
            .update(cx, |_, window, cx| window.offer_active_drag_to_platform(cx))
            .unwrap();
        assert!(
            platform_window.external_drag_files().is_empty(),
            "a release the window never saw starts no platform drag"
        );
        assert!(
            !still_dragging_inside(cx, window),
            "the button is up, so nothing is left dragging"
        );
    }

    #[gpui::test]
    fn text_declined_as_the_app_is_left_ends_the_drag_for_the_next_gesture(
        cx: &mut TestAppContext,
    ) {
        use crate::{InputEvent as _, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
        let (window, platform_window, resolved) =
            drag_toward_native_view(cx, crate::ExternalDragPayload::Text("hello".into()));
        let ready = window.update(cx, |view, _, _| view.ready.clone()).unwrap();
        ready.set(false);
        platform_window.simulate_active_status_change(false);
        assert_eq!(resolved.get(), 1);
        assert!(
            !still_dragging_inside(cx, window),
            "with nothing to hand the platform, the drag cannot outlive the window"
        );
        platform_window.simulate_active_status_change(true);
        ready.set(true);
        window
            .update(cx, |_, window, cx| {
                window.dispatch_event(
                    MouseUpEvent {
                        position: point(px(10.), px(10.)),
                        button: MouseButton::Left,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseDownEvent {
                        position: point(px(10.), px(10.)),
                        button: MouseButton::Left,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    MouseMoveEvent {
                        position: point(px(70.), px(30.)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }
                    .to_platform_input(),
                    cx,
                );
                assert!(cx.has_active_drag(), "the next gesture starts its own drag");
            })
            .unwrap();
        platform_window.simulate_active_status_change(false);
        assert_eq!(
            resolved.get(),
            2,
            "the next gesture asks for its text afresh"
        );
        assert_eq!(
            platform_window.external_drag_texts(),
            vec!["hello".to_owned()]
        );
        assert!(!still_dragging_inside(cx, window));
    }

    #[gpui::test]
    fn a_window_reveals_only_its_own_native_views(cx: &mut TestAppContext) {
        let first = open_window(cx);
        let second = open_window(cx);
        let platform_window = cx.test_window(second.into());
        platform_window.set_reveals_native_views(true);
        let foreign = first
            .update(cx, |view, _, _| view.native_view.clone())
            .unwrap();
        let own = second
            .update(cx, |view, _, _| view.native_view.clone())
            .unwrap();
        assert_eq!(foreign.id(), own.id());
        second
            .update(cx, |_, window, _| {
                assert!(!window.reveal_native_view_immediately(&foreign));
                assert!(window.reveal_native_view_immediately(&own));
            })
            .unwrap();
        assert_eq!(platform_window.revealed_native_views(), vec![own.id()]);
    }
}
