use std::{
    any::Any,
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
};

use gpui::{
    Bounds, Corners, Hsla, NativeViewDevicePlacement, NativeViewId, NativeViewInputStep,
    PaintNativeView, Pixels, Point, Rgba, ScaledPixels, Scene, Size,
};
use gpui_util::ResultExt as _;
use x11rb::{
    connection::{Connection as _, RequestConnection as _},
    protocol::{
        shape::{self, ConnectionExt as _},
        xproto::{self, ConnectionExt as _},
    },
    xcb_ffi::XCBConnection,
};

type HitTestCallback = Box<dyn FnMut(Point<Pixels>) -> Option<NativeViewId>>;
type FocusedCallback = Box<dyn FnMut(NativeViewId)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeViewPlacement {
    pub(crate) container: [i32; 4],
    pub(crate) view: [i32; 4],
    pub(crate) round_visible: bool,
    pub(crate) layout: Size<ScaledPixels>,
    pub(crate) scales: Point<f32>,
}

impl NativeViewPlacement {
    pub(crate) fn new(native_view: &PaintNativeView) -> Option<Self> {
        let placement =
            NativeViewDevicePlacement::new(native_view, |view, container| view - container)?;
        Some(Self {
            container: placement.container,
            view: placement.view,
            round_visible: native_view.round_visible_clip,
            layout: native_view.layout_size,
            scales: native_view.scales(),
        })
    }

    fn rounded_rect(&self) -> [i32; 4] {
        if self.round_visible {
            [0, 0, self.container[2], self.container[3]]
        } else {
            self.view
        }
    }

    fn radius_limit(&self) -> f64 {
        let shorter = if self.round_visible {
            self.container[2].min(self.container[3]) as f32
        } else {
            self.layout.width.0.min(self.layout.height.0)
        };
        f64::from(shorter.max(0.)) / 2.
    }

    fn screen_scales(&self) -> Point<f64> {
        let finite = |value: f32| {
            if value.is_finite() && value > 0. {
                f64::from(value)
            } else {
                1.
            }
        };
        if self.round_visible {
            Point { x: 1., y: 1. }
        } else {
            Point {
                x: finite(self.scales.x),
                y: finite(self.scales.y),
            }
        }
    }
}

type CornerRadii = [(f64, f64); 4];

#[derive(Clone, Debug, Default, PartialEq)]
struct ContainerShape {
    mirrored_view_offset: Option<(i16, i16)>,
    rounded: Option<Vec<[i32; 4]>>,
}

impl ContainerShape {
    fn is_unshaped(&self) -> bool {
        self.mirrored_view_offset.is_none() && self.rounded.is_none()
    }

    fn keeps(&self, placement: NativeViewPlacement, [x, y]: [i32; 2]) -> bool {
        let Some(rounded) = &self.rounded else {
            return true;
        };
        let (x, y) = (x - placement.container[0], y - placement.container[1]);
        rounded.iter().any(|&[left, top, width, height]| {
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        })
    }
}

fn rounded_container_shape(
    placement: &NativeViewPlacement,
    radii: Corners<Pixels>,
    scale: f32,
) -> Option<Vec<[i32; 4]>> {
    let scale = if scale.is_finite() && scale > 0. {
        scale
    } else {
        1.
    };
    let limit = placement.radius_limit();
    let screen_scales = placement.screen_scales();
    let screen = |radius: Pixels| {
        let layout = f64::from(f32::from(radius) * scale);
        let layout = if layout.is_finite() {
            layout.clamp(0., limit)
        } else {
            0.
        };
        (layout * screen_scales.x, layout * screen_scales.y)
    };
    let bands = rounded_rect_bands(
        placement.rounded_rect(),
        [
            screen(radii.top_left),
            screen(radii.top_right),
            screen(radii.bottom_right),
            screen(radii.bottom_left),
        ],
    )?;
    let [_, _, width, height] = placement.container;
    let max_width = width.min(i32::from(i16::MAX));
    let max_height = height.min(i32::from(i16::MAX));
    let rectangles: Vec<[i32; 4]> = bands
        .into_iter()
        .filter_map(|band| clip_band(band, max_width, max_height))
        .collect();
    (rectangles != [[0, 0, max_width, max_height]]).then_some(rectangles)
}

fn clip_band([x, y, width, height]: [i32; 4], max_width: i32, max_height: i32) -> Option<[i32; 4]> {
    let left = x.max(0);
    let top = y.max(0);
    let right = (x + width).min(max_width);
    let bottom = (y + height).min(max_height);
    (right > left && bottom > top).then_some([left, top, right - left, bottom - top])
}

fn x11_rectangle([x, y, width, height]: [i32; 4]) -> xproto::Rectangle {
    xproto::Rectangle {
        x: clamp_offset(x),
        y: clamp_offset(y),
        width: width.clamp(0, i32::from(u16::MAX)) as u16,
        height: height.clamp(0, i32::from(u16::MAX)) as u16,
    }
}

#[derive(Clone, Copy, PartialEq)]
struct WindowShape {
    size: Size<gpui::DevicePixels>,
    radii: Corners<ScaledPixels>,
}

impl WindowShape {
    fn new(size: Size<gpui::DevicePixels>, radii: Corners<ScaledPixels>) -> Option<Self> {
        (radii != Corners::default()).then_some(Self { size, radii })
    }

    fn bands(self) -> Option<Vec<[i32; 4]>> {
        let radii = self.radii;
        let corners = [
            radii.top_left,
            radii.top_right,
            radii.bottom_right,
            radii.bottom_left,
        ];
        rounded_rect_bands(
            [0, 0, self.size.width.0, self.size.height.0],
            corners.map(|r| (f64::from(r.0), f64::from(r.0))),
        )
    }
}

fn rounded_rect_bands(rect: [i32; 4], radii: CornerRadii) -> Option<Vec<[i32; 4]>> {
    let [x, y, width, height] = rect;
    if width <= 0 || height <= 0 {
        return None;
    }
    let (w, h) = (f64::from(width), f64::from(height));
    let fit = |value: f64, limit: f64| {
        if value.is_finite() {
            value.clamp(0., limit)
        } else {
            0.
        }
    };
    let radii = radii.map(|(rx, ry)| {
        let (rx, ry) = (fit(rx, w / 2.), fit(ry, h / 2.));
        if rx > 0. && ry > 0. {
            (rx, ry)
        } else {
            (0., 0.)
        }
    });
    if radii.iter().all(|(rx, _)| *rx <= 0.) {
        return None;
    }
    let [top_left, top_right, bottom_right, bottom_left] = radii;
    let mut bands: Vec<[i32; 4]> = Vec::new();
    for row in 0..height {
        let center = f64::from(row) + 0.5;
        let left = corner_inset(center, h, top_left, bottom_left);
        let right = corner_inset(center, h, top_right, bottom_right);
        let span = [left, width - right];
        match bands.last_mut() {
            Some(band) if [band[0] - x, band[0] - x + band[2]] == span => band[3] += 1,
            _ => bands.push([x + span[0], y + row, span[1] - span[0], 1]),
        }
    }
    bands.retain(|band| band[2] > 0);
    let whole = [[x, y, width, height]];
    (bands != whole).then_some(bands)
}

fn corner_inset(center: f64, height: f64, top: (f64, f64), bottom: (f64, f64)) -> i32 {
    let ((rx, ry), reach) = if center < top.1 {
        (top, top.1 - center)
    } else if center > height - bottom.1 {
        (bottom, center - (height - bottom.1))
    } else {
        return 0;
    };
    if rx <= 0. || ry <= 0. {
        return 0;
    }
    let along = reach / ry;
    let edge = rx - rx * (1. - along * along).max(0.).sqrt();
    (edge - 0.5).ceil().max(0.) as i32
}

fn device_rect(bounds: Bounds<ScaledPixels>) -> [i32; 4] {
    let left = bounds.origin.x.0.round() as i32;
    let top = bounds.origin.y.0.round() as i32;
    let right = (bounds.origin.x + bounds.size.width).0.round() as i32;
    let bottom = (bounds.origin.y + bounds.size.height).0.round() as i32;
    [left, top, right - left, bottom - top]
}

fn covering_device_rect(bounds: Bounds<ScaledPixels>) -> [i32; 4] {
    let left = bounds.origin.x.0.floor() as i32;
    let top = bounds.origin.y.0.floor() as i32;
    let right = (bounds.origin.x + bounds.size.width).0.ceil() as i32;
    let bottom = (bounds.origin.y + bounds.size.height).0.ceil() as i32;
    [left, top, right - left, bottom - top]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostInput {
    ToView([i32; 4]),
    ToWindow([i32; 4]),
}

fn host_input(steps: &[NativeViewInputStep], container: [i32; 4], scale: f32) -> Vec<HostInput> {
    let [left, top, width, height] = container;
    let whole_pixel_drift = (scale / 2.).ceil() as i32;
    let host_edges = [0, 0, width, height];
    let outward = [-1, -1, 1, 1];
    let edges_in_host = |[x, y, w, h]: [i32; 4]| [x - left, y - top, x + w - left, y + h - top];
    let page_edges: Vec<[i32; 4]> = steps
        .iter()
        .filter_map(|step| match *step {
            NativeViewInputStep::ToView(bounds) => {
                Some(edges_in_host(device_rect(bounds.scale(scale))))
            }
            _ => None,
        })
        .collect();
    let snap = |side: usize, edge: i32| {
        let reaches_drifted_page_edge = page_edges.iter().any(|page| {
            (page[side] - host_edges[side]).abs() <= whole_pixel_drift
                && (edge - page[side]) * outward[side] >= 0
        });
        if reaches_drifted_page_edge {
            host_edges[side]
        } else {
            edge
        }
    };
    let in_host = |rect: [i32; 4]| {
        let edges = edges_in_host(rect);
        let [near_x, near_y, far_x, far_y] = std::array::from_fn(|side| snap(side, edges[side]));
        clip_band(
            [near_x, near_y, far_x - near_x, far_y - near_y],
            width,
            height,
        )
    };
    steps
        .iter()
        .filter_map(|step| match *step {
            NativeViewInputStep::ToView(bounds) => {
                in_host(device_rect(bounds.scale(scale))).map(HostInput::ToView)
            }
            NativeViewInputStep::ToWindow(bounds) => {
                in_host(covering_device_rect(bounds.scale(scale))).map(HostInput::ToWindow)
            }
            NativeViewInputStep::ScrollThrough(_) => None,
        })
        .collect()
}

const PAGE_CLICK_BUTTONS: [xproto::ButtonIndex; 2] =
    [xproto::ButtonIndex::M1, xproto::ButtonIndex::M2];

fn catches_page_clicks(steps: &[NativeViewInputStep]) -> bool {
    steps
        .iter()
        .any(|step| matches!(step, NativeViewInputStep::ScrollThrough(_)))
}

fn caught_page_click(
    steps: &[NativeViewInputStep],
    container: [i32; 4],
    at: [i16; 2],
    scale: f32,
) -> Option<Point<Pixels>> {
    let device = [
        container[0] + i32::from(at[0]),
        container[1] + i32::from(at[1]),
    ];
    let position = Point::new(
        gpui::px(device[0] as f32 / scale),
        gpui::px(device[1] as f32 / scale),
    );
    steps
        .iter()
        .any(|step| {
            matches!(step, NativeViewInputStep::ScrollThrough(bounds) if bounds.contains(&position))
        })
        .then_some(position)
}

fn without([x, y, width, height]: [i32; 4], cut: [i32; 4]) -> Vec<[i32; 4]> {
    let [right, bottom] = [x + width, y + height];
    let [cut_left, cut_top] = [cut[0].max(x), cut[1].max(y)];
    let [cut_right, cut_bottom] = [(cut[0] + cut[2]).min(right), (cut[1] + cut[3]).min(bottom)];
    if cut_left >= cut_right || cut_top >= cut_bottom {
        return vec![[x, y, width, height]];
    }
    [
        [x, y, width, cut_top - y],
        [x, cut_bottom, width, bottom - cut_bottom],
        [x, cut_top, cut_left - x, cut_bottom - cut_top],
        [cut_right, cut_top, right - cut_right, cut_bottom - cut_top],
    ]
    .into_iter()
    .filter(|[_, _, width, height]| *width > 0 && *height > 0)
    .collect()
}

fn host_input_region(changes: &[HostInput]) -> Vec<[i32; 4]> {
    changes.iter().fold(Vec::new(), |region, change| {
        let (HostInput::ToView(rect) | HostInput::ToWindow(rect)) = *change;
        let mut kept: Vec<[i32; 4]> = region
            .into_iter()
            .flat_map(|piece| without(piece, rect))
            .collect();
        if let HostInput::ToView(rect) = *change {
            kept.push(rect);
        }
        kept
    })
}

fn clamp_size(value: i32) -> u32 {
    value.clamp(1, i32::from(i16::MAX)) as u32
}

fn clamp_position(value: i32) -> i32 {
    value.clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

fn clamp_offset(value: i32) -> i16 {
    clamp_position(value) as i16
}

struct AttachedView {
    id: NativeViewId,
    view: xproto::Window,
    container: xproto::Window,
    original_parent: xproto::Window,
    view_alive: bool,
    placement: Option<NativeViewPlacement>,
    view_shaped: bool,
    opaque_host: bool,
    host_pixel: u32,
    radii: Corners<Pixels>,
    applied_shape: ContainerShape,
    applied_input: Option<Vec<HostInput>>,
    catches_clicks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OpaqueVisual {
    pub(crate) depth: u8,
    pub(crate) visual: xproto::Visualid,
}

pub(crate) const OPAQUE_HOST_UNSET_PIXEL: u32 = 0;

pub(crate) fn opaque_host_pixel(background: Hsla) -> Option<u32> {
    let Rgba { r, g, b, a } = Rgba::from(background);
    if a <= 0. {
        return None;
    }
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    Some((channel(r) << 16) | (channel(g) << 8) | channel(b))
}

pub(crate) fn opaque_host_visual(
    window_depth: u8,
    depths: &[xproto::Depth],
) -> Option<OpaqueVisual> {
    let opaque = depths.iter().find_map(|depth| {
        depth
            .visuals
            .iter()
            .find(|visual| is_opaque_true_color(depth.depth, visual))
            .map(|visual| OpaqueVisual {
                depth: depth.depth,
                visual: visual.visual_id,
            })
    })?;
    (opaque.depth != window_depth).then_some(opaque)
}

fn is_opaque_true_color(depth: u8, visual: &xproto::Visualtype) -> bool {
    let rgb = (visual.red_mask, visual.green_mask, visual.blue_mask);
    let all_bits = 1u64
        .checked_shl(u32::from(depth))
        .map_or(u64::MAX, |bit| bit - 1);
    let color_bits = u64::from(visual.red_mask | visual.green_mask | visual.blue_mask);
    visual.class == xproto::VisualClass::TRUE_COLOR
        && rgb == (0xFF0000, 0xFF00, 0xFF)
        && all_bits == color_bits
}

#[derive(Clone, Copy, Debug)]
struct HostVisual {
    depth: u8,
    visual: xproto::Visualid,
    colormap: xproto::Colormap,
    owns_colormap: bool,
}

pub(crate) struct X11NativeViews {
    xcb: Rc<XCBConnection>,
    window: xproto::Window,
    shapes: bool,
    window_shape: Cell<Option<WindowShape>>,
    scale: Cell<f32>,
    views: RefCell<Vec<AttachedView>>,
    stacked: RefCell<Vec<NativeViewId>>,
    focused: Cell<Option<NativeViewId>>,
    hit_test: Cell<Option<HitTestCallback>>,
    focused_callback: Cell<Option<FocusedCallback>>,
    host_visual: Cell<Option<Option<HostVisual>>>,
    input: RefCell<Option<Vec<NativeViewInputStep>>>,
}

impl Drop for X11NativeViews {
    fn drop(&mut self) {
        if let Some(Some(host)) = self.host_visual.get()
            && host.owns_colormap
        {
            self.xcb.free_colormap(host.colormap).log_err();
            self.xcb.flush().log_err();
        }
    }
}

struct X11NativeViewAttachment {
    views: Weak<X11NativeViews>,
    id: NativeViewId,
}

impl Drop for X11NativeViewAttachment {
    fn drop(&mut self) {
        if let Some(views) = self.views.upgrade() {
            views.detach(self.id);
        }
    }
}

impl X11NativeViews {
    pub(crate) fn new(xcb: Rc<XCBConnection>, window: xproto::Window) -> Rc<Self> {
        let shapes = xcb
            .extension_information(shape::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some();
        Rc::new(Self {
            xcb,
            window,
            shapes,
            window_shape: Cell::default(),
            scale: Cell::new(1.),
            views: RefCell::default(),
            stacked: RefCell::default(),
            focused: Cell::new(None),
            hit_test: Cell::new(None),
            focused_callback: Cell::new(None),
            host_visual: Cell::new(None),
            input: RefCell::new(None),
        })
    }

    pub(crate) fn shapes_native_window(&self) -> bool {
        self.shapes
    }

    pub(crate) fn shape_window(
        &self,
        size: Size<gpui::DevicePixels>,
        radii: Corners<ScaledPixels>,
    ) {
        if !self.shapes {
            return;
        }
        let next = WindowShape::new(size, radii);
        if self.window_shape.replace(next) == next {
            return;
        }
        if let Some(bands) = next.and_then(WindowShape::bands) {
            self.xcb
                .shape_rectangles(
                    shape::SO::SET,
                    shape::SK::BOUNDING,
                    xproto::ClipOrdering::UNSORTED,
                    self.window,
                    0,
                    0,
                    &bands.into_iter().map(x11_rectangle).collect::<Vec<_>>(),
                )
                .log_err();
        } else {
            self.xcb
                .shape_mask(
                    shape::SO::SET,
                    shape::SK::BOUNDING,
                    self.window,
                    0,
                    0,
                    x11rb::NONE,
                )
                .log_err();
        }
        self.xcb.flush().log_err();
    }

    pub(crate) fn set_hit_test_callback(&self, callback: HitTestCallback) {
        self.hit_test.set(Some(callback));
    }

    pub(crate) fn set_focused_callback(&self, callback: Box<dyn FnMut(NativeViewId)>) {
        self.focused_callback.set(Some(callback));
    }

    pub(crate) fn attach(
        self: &Rc<Self>,
        id: NativeViewId,
        view: NonNull<c_void>,
    ) -> Option<Box<dyn Any>> {
        let Ok(view) = xproto::Window::try_from(view.as_ptr() as usize) else {
            log::error!("a native view on X11 must be a window ID");
            return None;
        };
        let setup = self.xcb.setup();
        let owned_by_this_connection =
            view & !setup.resource_id_mask == setup.resource_id_base & !setup.resource_id_mask;
        if view == self.window
            || owned_by_this_connection
            || self
                .views
                .borrow()
                .iter()
                .any(|attached| attached.view == view)
        {
            log::error!("this native view can't be attached to this window");
            return None;
        }
        let original_parent = match self.xcb.query_tree(view).map(|cookie| cookie.reply()) {
            Ok(Ok(tree)) => tree.parent,
            _ => {
                log::error!("a native view must be a live X window");
                return None;
            }
        };
        let (container, opaque_host) = match self.create_container() {
            Ok(created) => created,
            Err(error) => {
                log::error!("creating a native view host window: {error:#}");
                return None;
            }
        };
        let was_mapped = self
            .xcb
            .get_window_attributes(view)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|attributes| attributes.map_state != xproto::MapState::UNMAPPED);
        let saved = std::cell::Cell::new(false);
        let changed = std::cell::Cell::new(false);
        let reparented = (|| -> anyhow::Result<()> {
            self.xcb
                .change_save_set(xproto::SetMode::INSERT, view)?
                .check()?;
            saved.set(true);
            changed.set(true);
            self.xcb.change_window_attributes(
                view,
                &xproto::ChangeWindowAttributesAux::new().event_mask(
                    xproto::EventMask::FOCUS_CHANGE | xproto::EventMask::STRUCTURE_NOTIFY,
                ),
            )?;
            let context_button = self.xcb.grab_button(
                false,
                container,
                xproto::EventMask::BUTTON_PRESS,
                xproto::GrabMode::SYNC,
                xproto::GrabMode::ASYNC,
                x11rb::NONE,
                x11rb::NONE,
                xproto::ButtonIndex::M3,
                xproto::ModMask::ANY,
            )?;
            self.xcb.unmap_window(view)?;
            self.xcb.reparent_window(view, container, 0, 0)?.check()?;
            context_button.check().log_err();
            self.xcb.map_window(view)?;
            self.xcb.flush()?;
            Ok(())
        })();
        if let Err(error) = reparented {
            log::error!("moving a native view into its GPUI window: {error:#}");
            if self.parent_of(view) == Some(container) {
                self.xcb
                    .reparent_window(view, original_parent, 0, 0)
                    .log_err();
            }
            if saved.get() {
                self.xcb
                    .change_save_set(xproto::SetMode::DELETE, view)
                    .log_err();
            }
            if changed.get() {
                self.xcb
                    .change_window_attributes(
                        view,
                        &xproto::ChangeWindowAttributesAux::new()
                            .event_mask(xproto::EventMask::NO_EVENT),
                    )
                    .log_err();
                if was_mapped {
                    self.xcb.map_window(view).log_err();
                }
            }
            if self.parent_of(view) != Some(container) {
                self.xcb.destroy_window(container).log_err();
            }
            self.xcb.flush().log_err();
            return None;
        }
        let view_shaped = self.watch_shape(view);
        self.views.borrow_mut().push(AttachedView {
            id,
            view,
            container,
            original_parent,
            view_alive: true,
            placement: None,
            view_shaped,
            opaque_host,
            host_pixel: OPAQUE_HOST_UNSET_PIXEL,
            radii: Corners::default(),
            applied_shape: ContainerShape::default(),
            applied_input: None,
            catches_clicks: false,
        });
        Some(Box::new(X11NativeViewAttachment {
            views: Rc::downgrade(self),
            id,
        }))
    }

    fn watch_shape(&self, view: xproto::Window) -> bool {
        if !self.shapes {
            return false;
        }
        self.xcb.shape_select_input(view, true).log_err();
        self.xcb
            .shape_query_extents(view)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|extents| extents.bounding_shaped)
    }

    pub(crate) fn view_reshaped(&self, view: xproto::Window, shaped: bool) {
        let mut views = self.views.borrow_mut();
        let Some(attached) = views.iter_mut().find(|attached| attached.view == view) else {
            return;
        };
        attached.view_shaped = shaped;
        self.apply_container_shape(attached, true);
        self.xcb.flush().log_err();
    }

    pub(crate) fn set_corner_radii(&self, id: NativeViewId, radii: Corners<Pixels>) {
        let mut views = self.views.borrow_mut();
        let Some(attached) = views.iter_mut().find(|attached| attached.id == id) else {
            return;
        };
        if attached.radii == radii {
            return;
        }
        attached.radii = radii;
        if self.apply_container_shape(attached, false) {
            self.xcb.flush().log_err();
        }
    }

    fn container_shape(&self, attached: &AttachedView) -> Option<ContainerShape> {
        let placement = attached.placement.filter(|_| self.shapes)?;
        let [x, y, _, _] = placement.view;
        Some(ContainerShape {
            mirrored_view_offset: attached
                .view_shaped
                .then(|| (clamp_offset(x), clamp_offset(y))),
            rounded: rounded_container_shape(&placement, attached.radii, self.scale.get()),
        })
    }

    fn apply_container_shape(&self, attached: &mut AttachedView, remirror_view: bool) -> bool {
        let Some(wanted) = self.container_shape(attached) else {
            return false;
        };
        let mirrors_view = wanted.mirrored_view_offset.is_some();
        if wanted == attached.applied_shape && !(remirror_view && mirrors_view) {
            return false;
        }
        if let Some((x, y)) = wanted.mirrored_view_offset {
            self.xcb
                .shape_combine(
                    shape::SO::SET,
                    shape::SK::BOUNDING,
                    shape::SK::BOUNDING,
                    attached.container,
                    x,
                    y,
                    attached.view,
                )
                .log_err();
        }
        match (&wanted.rounded, mirrors_view) {
            (Some(rounded), mirrors_view) => {
                self.xcb
                    .shape_rectangles(
                        if mirrors_view {
                            shape::SO::INTERSECT
                        } else {
                            shape::SO::SET
                        },
                        shape::SK::BOUNDING,
                        xproto::ClipOrdering::UNSORTED,
                        attached.container,
                        0,
                        0,
                        &rounded
                            .iter()
                            .copied()
                            .map(x11_rectangle)
                            .collect::<Vec<_>>(),
                    )
                    .log_err();
            }
            (None, false) => {
                if attached.applied_shape.is_unshaped() {
                    return false;
                }
                self.xcb
                    .shape_mask(
                        shape::SO::SET,
                        shape::SK::BOUNDING,
                        attached.container,
                        0,
                        0,
                        x11rb::NONE,
                    )
                    .log_err();
            }
            (None, true) => {}
        }
        attached.applied_shape = wanted;
        true
    }

    fn create_container(&self) -> anyhow::Result<(xproto::Window, bool)> {
        if let Some(host) = self.host_visual() {
            match self.create_container_with(
                host.depth,
                host.visual,
                &xproto::CreateWindowAux::new()
                    .background_pixel(OPAQUE_HOST_UNSET_PIXEL)
                    .border_pixel(0)
                    .colormap(host.colormap),
            ) {
                Ok(container) => return Ok((container, true)),
                Err(error) => {
                    log::warn!(
                        "an opaque native view host failed, so it takes its window's visual: {error:#}"
                    );
                    self.forget_host_visual();
                }
            }
        }
        let container = self.create_container_with(
            x11rb::COPY_DEPTH_FROM_PARENT,
            x11rb::COPY_FROM_PARENT,
            &xproto::CreateWindowAux::new(),
        )?;
        Ok((container, false))
    }

    fn forget_host_visual(&self) {
        if let Some(Some(host)) = self.host_visual.replace(Some(None))
            && host.owns_colormap
        {
            self.xcb.free_colormap(host.colormap).log_err();
        }
    }

    fn paint_host_background(&self, attached: &mut AttachedView, background: Hsla) -> bool {
        let Some(pixel) = opaque_host_pixel(background).filter(|_| attached.opaque_host) else {
            return false;
        };
        if attached.host_pixel == pixel {
            return false;
        }
        attached.host_pixel = pixel;
        self.xcb
            .change_window_attributes(
                attached.container,
                &xproto::ChangeWindowAttributesAux::new().background_pixel(pixel),
            )
            .log_err();
        self.xcb
            .clear_area(false, attached.container, 0, 0, 0, 0)
            .log_err();
        true
    }

    fn create_container_with(
        &self,
        depth: u8,
        visual: xproto::Visualid,
        aux: &xproto::CreateWindowAux,
    ) -> anyhow::Result<xproto::Window> {
        let container = self.xcb.generate_id()?;
        self.xcb
            .create_window(
                depth,
                container,
                self.window,
                0,
                0,
                1,
                1,
                0,
                xproto::WindowClass::INPUT_OUTPUT,
                visual,
                aux,
            )?
            .check()?;
        Ok(container)
    }

    fn host_visual(&self) -> Option<HostVisual> {
        if let Some(known) = self.host_visual.get() {
            return known;
        }
        let found = self.find_host_visual();
        self.host_visual.set(Some(found));
        found
    }

    fn find_host_visual(&self) -> Option<HostVisual> {
        let geometry = self.xcb.get_geometry(self.window).ok()?.reply().ok()?;
        let screen = self
            .xcb
            .setup()
            .roots
            .iter()
            .find(|screen| screen.root == geometry.root)?;
        let opaque = opaque_host_visual(geometry.depth, &screen.allowed_depths)?;
        if opaque.visual == screen.root_visual {
            return Some(HostVisual {
                depth: opaque.depth,
                visual: opaque.visual,
                colormap: screen.default_colormap,
                owns_colormap: false,
            });
        }
        let colormap = self.xcb.generate_id().ok()?;
        let created = self
            .xcb
            .create_colormap(
                xproto::ColormapAlloc::NONE,
                colormap,
                screen.root,
                opaque.visual,
            )
            .map_err(anyhow::Error::from)
            .and_then(|cookie| cookie.check().map_err(anyhow::Error::from));
        if let Err(error) = created {
            log::warn!("a colormap for opaque native view hosts failed: {error:#}");
            return None;
        }
        Some(HostVisual {
            depth: opaque.depth,
            visual: opaque.visual,
            colormap,
            owns_colormap: true,
        })
    }

    pub(crate) fn detach(&self, id: NativeViewId) {
        let removed = {
            let mut views = self.views.borrow_mut();
            let Some(index) = views.iter().position(|attached| attached.id == id) else {
                return;
            };
            views.remove(index)
        };
        self.stacked.borrow_mut().retain(|stacked| *stacked != id);
        if self.focused.get() == Some(id) {
            self.focused.set(None);
        }
        self.release(removed);
        self.xcb.flush().log_err();
    }

    pub(crate) fn detach_all(&self) {
        let views = std::mem::take(&mut *self.views.borrow_mut());
        self.stacked.borrow_mut().clear();
        self.focused.set(None);
        for attached in views {
            self.release(attached);
        }
        self.xcb.flush().log_err();
    }

    fn release(&self, attached: AttachedView) {
        let released = !attached.view_alive || self.return_view(&attached);
        if released {
            self.xcb.destroy_window(attached.container).log_err();
        } else {
            log::error!("a native view could not leave its GPUI window, so its host stays");
        }
    }

    fn return_view(&self, attached: &AttachedView) -> bool {
        if self.shapes {
            self.xcb.shape_select_input(attached.view, false).log_err();
        }
        if self.parent_of(attached.view) != Some(attached.container) {
            self.xcb
                .change_save_set(xproto::SetMode::DELETE, attached.view)
                .log_err();
            return true;
        }
        self.xcb.unmap_window(attached.view).log_err();
        self.xcb
            .change_window_attributes(
                attached.view,
                &xproto::ChangeWindowAttributesAux::new().event_mask(xproto::EventMask::NO_EVENT),
            )
            .log_err();
        let root = self.root();
        let attempts = [
            (attached.original_parent, false),
            (root, false),
            (root, true),
        ];
        for (parent, clear_background) in attempts {
            if clear_background {
                self.xcb
                    .change_window_attributes(
                        attached.view,
                        &xproto::ChangeWindowAttributesAux::new().background_pixmap(x11rb::NONE),
                    )
                    .log_err();
            }
            let reparented = self
                .xcb
                .reparent_window(attached.view, parent, 0, 0)
                .map_err(anyhow::Error::from)
                .and_then(|cookie| cookie.check().map_err(anyhow::Error::from));
            if reparented.is_ok() {
                self.xcb
                    .change_save_set(xproto::SetMode::DELETE, attached.view)
                    .log_err();
                return true;
            }
        }
        self.parent_of(attached.view) != Some(attached.container)
    }

    fn parent_of(&self, window: xproto::Window) -> Option<xproto::Window> {
        self.xcb
            .query_tree(window)
            .ok()?
            .reply()
            .ok()
            .map(|tree| tree.parent)
    }

    fn root(&self) -> xproto::Window {
        self.xcb
            .query_tree(self.window)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map_or(x11rb::NONE, |tree| tree.root)
    }

    pub(crate) fn view_destroyed(&self, view: xproto::Window) {
        for attached in self.views.borrow_mut().iter_mut() {
            if attached.view == view && attached.view_alive {
                attached.view_alive = false;
                attached.placement = None;
                self.xcb.unmap_window(attached.container).log_err();
            }
        }
        self.xcb.flush().log_err();
    }

    pub(crate) fn id_for_view(&self, view: xproto::Window) -> Option<NativeViewId> {
        self.views
            .borrow()
            .iter()
            .find(|attached| attached.view == view)
            .map(|attached| attached.id)
    }

    pub(crate) fn has_views(&self) -> bool {
        !self.views.borrow().is_empty()
    }

    pub(crate) fn routes_input(&self) -> bool {
        self.has_views() || self.input.borrow().is_some()
    }

    pub(crate) fn set_input(&self, steps: &[NativeViewInputStep]) {
        *self.input.borrow_mut() = (!steps.is_empty()).then(|| steps.to_vec());
    }

    fn apply_host_input(&self, attached: &mut AttachedView) -> bool {
        if !self.shapes {
            return false;
        }
        let wanted = match (&*self.input.borrow(), attached.placement) {
            (Some(steps), Some(placement)) => {
                Some(host_input(steps, placement.container, self.scale.get()))
            }
            _ => None,
        };
        if wanted == attached.applied_input {
            return false;
        }
        match &wanted {
            Some(changes) => {
                let region: Vec<xproto::Rectangle> = host_input_region(changes)
                    .into_iter()
                    .map(x11_rectangle)
                    .collect();
                self.xcb
                    .shape_rectangles(
                        shape::SO::SET,
                        shape::SK::INPUT,
                        xproto::ClipOrdering::UNSORTED,
                        attached.container,
                        0,
                        0,
                        &region,
                    )
                    .log_err();
            }
            None => {
                self.xcb
                    .shape_mask(
                        shape::SO::SET,
                        shape::SK::INPUT,
                        attached.container,
                        0,
                        0,
                        x11rb::NONE,
                    )
                    .log_err();
            }
        }
        attached.applied_input = wanted;
        true
    }

    fn apply_click_catch(&self, attached: &mut AttachedView) -> bool {
        let wanted = attached.view_alive
            && attached.placement.is_some()
            && self
                .input
                .borrow()
                .as_deref()
                .is_some_and(catches_page_clicks);
        if wanted == attached.catches_clicks {
            return false;
        }
        for button in PAGE_CLICK_BUTTONS {
            if wanted {
                self.xcb
                    .grab_button(
                        false,
                        attached.container,
                        xproto::EventMask::BUTTON_PRESS,
                        xproto::GrabMode::SYNC,
                        xproto::GrabMode::ASYNC,
                        x11rb::NONE,
                        x11rb::NONE,
                        button,
                        xproto::ModMask::ANY,
                    )
                    .log_err();
            } else {
                self.xcb
                    .ungrab_button(button, attached.container, xproto::ModMask::ANY)
                    .log_err();
            }
        }
        attached.catches_clicks = wanted;
        true
    }

    pub(crate) fn page_click_at(&self, press: &xproto::ButtonPressEvent) -> Option<Point<Pixels>> {
        let container = self.views.borrow().iter().find_map(|attached| {
            (attached.container == press.event && attached.view_alive)
                .then_some(attached.placement)
                .flatten()
                .map(|placement| placement.container)
        })?;
        caught_page_click(
            self.input.borrow().as_deref()?,
            container,
            [press.event_x, press.event_y],
            self.scale.get(),
        )
    }

    pub(crate) fn scene_drawn(&self, scene: &Scene, scale: f32) {
        if self.views.borrow().is_empty() {
            return;
        }
        let rescaled = self.scale.replace(scale) != scale;
        let mut shown_order = Vec::new();
        let mut placements = Vec::new();
        for native_view in scene.attached_native_views() {
            if shown_order.contains(&native_view.id) {
                continue;
            }
            let known = self
                .views
                .borrow()
                .iter()
                .any(|attached| attached.id == native_view.id);
            if !known {
                continue;
            }
            if let Some(placement) = NativeViewPlacement::new(native_view) {
                shown_order.push(native_view.id);
                placements.push((native_view.id, placement, native_view.background));
            }
        }
        let mut changed = false;
        let mut repainted = false;
        let mut input_changed = false;
        {
            let mut views = self.views.borrow_mut();
            for attached in views.iter_mut() {
                let shown = placements
                    .iter()
                    .find(|(id, _, _)| *id == attached.id)
                    .filter(|_| attached.view_alive);
                let placement = shown.map(|(_, placement, _)| *placement);
                if let Some((_, _, background)) = shown {
                    repainted |= self.paint_host_background(attached, *background);
                }
                if attached.placement != placement {
                    attached.placement = placement;
                    self.apply_placement(attached);
                    changed = true;
                } else if rescaled {
                    changed |= self.apply_container_shape(attached, false);
                }
                input_changed |= self.apply_host_input(attached);
                input_changed |= self.apply_click_catch(attached);
            }
        }
        if *self.stacked.borrow() != shown_order {
            for id in &shown_order {
                if let Some(container) = self.container_of(*id) {
                    self.xcb
                        .configure_window(
                            container,
                            &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE),
                        )
                        .log_err();
                }
            }
            *self.stacked.borrow_mut() = shown_order;
            changed = true;
        }
        if changed {
            if let Some(focused) = self.focused.get() {
                let ancestors = self.input_focus_ancestors();
                let focus_in_window = ancestors.contains(&self.window);
                let focus_in_view = self
                    .container_of(focused)
                    .is_some_and(|container| ancestors.contains(&container));
                if focus_in_window && !focus_in_view {
                    self.focus_view(focused);
                }
            }
        }
        if changed || repainted || input_changed {
            self.xcb.flush().log_err();
        }
    }

    fn apply_placement(&self, attached: &mut AttachedView) {
        match attached.placement {
            Some(placement) => {
                let [x, y, width, height] = placement.view;
                self.xcb
                    .configure_window(
                        attached.view,
                        &xproto::ConfigureWindowAux::new()
                            .x(clamp_position(x))
                            .y(clamp_position(y))
                            .width(clamp_size(width))
                            .height(clamp_size(height)),
                    )
                    .log_err();
                let [x, y, width, height] = placement.container;
                self.xcb
                    .configure_window(
                        attached.container,
                        &xproto::ConfigureWindowAux::new()
                            .x(clamp_position(x))
                            .y(clamp_position(y))
                            .width(clamp_size(width))
                            .height(clamp_size(height)),
                    )
                    .log_err();
                self.apply_container_shape(attached, true);
                self.xcb.map_window(attached.container).log_err();
            }
            None => {
                self.xcb.unmap_window(attached.container).log_err();
            }
        }
    }

    fn container_of(&self, id: NativeViewId) -> Option<xproto::Window> {
        self.views
            .borrow()
            .iter()
            .find(|attached| attached.id == id)
            .map(|attached| attached.container)
    }

    pub(crate) fn focus_for_context_press(&self, press: &xproto::ButtonPressEvent) {
        if !self.views.borrow().iter().any(|attached| {
            attached.container == press.event
                && attached.view == press.child
                && attached.view_alive
                && attached.placement.is_some()
        }) {
            return;
        }
        let Ok(Ok(focus)) = self.xcb.get_input_focus().map(|cookie| cookie.reply()) else {
            return;
        };
        if focus.focus == self.window
            || (focus.focus != press.child && self.id_for_view(focus.focus).is_some())
        {
            self.xcb
                .set_input_focus(xproto::InputFocus::PARENT, press.child, press.time)
                .log_err();
        }
    }

    fn focus_view(&self, id: NativeViewId) {
        let target = self
            .views
            .borrow()
            .iter()
            .find(|attached| {
                attached.id == id && attached.view_alive && attached.placement.is_some()
            })
            .map(|attached| attached.view);
        if let Some(view) = target {
            self.xcb
                .set_input_focus(xproto::InputFocus::PARENT, view, x11rb::CURRENT_TIME)
                .log_err();
        }
    }

    fn input_focus_ancestors(&self) -> Vec<xproto::Window> {
        let Ok(Ok(focus)) = self.xcb.get_input_focus().map(|cookie| cookie.reply()) else {
            return Vec::new();
        };
        let mut ancestors = vec![focus.focus];
        let mut current = focus.focus;
        while ancestors.len() < 64 {
            match self.parent_of(current) {
                Some(parent) if parent != x11rb::NONE => {
                    ancestors.push(parent);
                    current = parent;
                }
                _ => break,
            }
        }
        ancestors
    }

    fn input_focus_is_in_a_view(&self) -> bool {
        let ancestors = self.input_focus_ancestors();
        self.views
            .borrow()
            .iter()
            .any(|attached| ancestors.contains(&attached.container))
    }

    pub(crate) fn set_focused(&self, id: Option<NativeViewId>) {
        self.focused.set(id);
        match id {
            Some(id) => self.focus_view(id),
            None => {
                if self.input_focus_is_in_a_view() {
                    self.xcb
                        .set_input_focus(
                            xproto::InputFocus::PARENT,
                            self.window,
                            x11rb::CURRENT_TIME,
                        )
                        .log_err();
                }
            }
        }
        self.xcb.flush().log_err();
    }

    pub(crate) fn hit_test(&self, position: Point<Pixels>) -> Option<NativeViewId> {
        if !self.has_views() {
            return None;
        }
        let mut callback = self.hit_test.take()?;
        let id = callback(position);
        let replaced = self.hit_test.take();
        self.hit_test.set(replaced.or(Some(callback)));
        let scale = f64::from(self.scale.get());
        let pixel = [
            (f64::from(f32::from(position.x)) * scale).floor() as i32,
            (f64::from(f32::from(position.y)) * scale).floor() as i32,
        ];
        id.filter(|id| {
            self.views.borrow().iter().any(|attached| {
                attached.id == *id
                    && attached.view_alive
                    && attached
                        .placement
                        .is_some_and(|placement| attached.applied_shape.keeps(placement, pixel))
            })
        })
    }

    pub(crate) fn notify_focused(&self, id: NativeViewId) {
        if self.focused.get() == Some(id) {
            return;
        }
        let Some(mut callback) = self.focused_callback.take() else {
            return;
        };
        callback(id);
        let replaced = self.focused_callback.take();
        self.focused_callback.set(replaced.or(Some(callback)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    fn visual(
        id: u32,
        class: xproto::VisualClass,
        red: u32,
        green: u32,
        blue: u32,
    ) -> xproto::Visualtype {
        xproto::Visualtype {
            visual_id: id,
            class,
            bits_per_rgb_value: 8,
            colormap_entries: 256,
            red_mask: red,
            green_mask: green,
            blue_mask: blue,
        }
    }

    fn true_color(id: u32) -> xproto::Visualtype {
        visual(id, xproto::VisualClass::TRUE_COLOR, 0xFF0000, 0xFF00, 0xFF)
    }

    fn depth(depth: u8, visuals: Vec<xproto::Visualtype>) -> xproto::Depth {
        xproto::Depth { depth, visuals }
    }

    fn composited_screen() -> Vec<xproto::Depth> {
        vec![
            depth(24, vec![true_color(0x21), true_color(0x22)]),
            depth(1, Vec::new()),
            depth(32, vec![true_color(0x5f)]),
        ]
    }

    #[test]
    fn a_window_with_alpha_hosts_views_in_an_opaque_visual() {
        assert_eq!(
            opaque_host_visual(32, &composited_screen()),
            Some(OpaqueVisual {
                depth: 24,
                visual: 0x21,
            })
        );
    }

    #[test]
    fn a_host_paints_the_views_background_opaquely_and_keeps_its_own_for_none() {
        assert_eq!(
            opaque_host_pixel(Hsla::from(Rgba {
                r: 1.,
                g: 0.6,
                b: 0.2,
                a: 0.4,
            })),
            Some(0xFF9933)
        );
        assert_eq!(opaque_host_pixel(gpui::white()), Some(0xFFFFFF));
        assert_eq!(opaque_host_pixel(Hsla::transparent_black()), None);
    }

    #[test]
    fn an_opaque_window_hosts_views_in_its_own_visual() {
        assert_eq!(opaque_host_visual(24, &composited_screen()), None);
    }

    #[test]
    fn a_visual_with_spare_bits_or_other_masks_is_never_taken_as_opaque() {
        let depths = vec![
            depth(
                24,
                vec![
                    visual(
                        0x10,
                        xproto::VisualClass::DIRECT_COLOR,
                        0xFF0000,
                        0xFF00,
                        0xFF,
                    ),
                    visual(
                        0x11,
                        xproto::VisualClass::TRUE_COLOR,
                        0xFF,
                        0xFF00,
                        0xFF0000,
                    ),
                ],
            ),
            depth(32, vec![true_color(0x5f)]),
            depth(
                16,
                vec![visual(
                    0x12,
                    xproto::VisualClass::TRUE_COLOR,
                    0xF800,
                    0x7E0,
                    0x1F,
                )],
            ),
        ];
        assert_eq!(opaque_host_visual(32, &depths), None);
    }

    fn placement(container: [i32; 4], view: [i32; 4], round_visible: bool) -> NativeViewPlacement {
        NativeViewPlacement {
            container,
            view,
            round_visible,
            layout: Size {
                width: ScaledPixels(view[2] as f32),
                height: ScaledPixels(view[3] as f32),
            },
            scales: Point { x: 1., y: 1. },
        }
    }

    fn scaled_placement(view: [i32; 4], layout: [f32; 2], scales: [f32; 2]) -> NativeViewPlacement {
        NativeViewPlacement {
            container: view,
            view: [0, 0, view[2], view[3]],
            round_visible: false,
            layout: Size {
                width: ScaledPixels(layout[0]),
                height: ScaledPixels(layout[1]),
            },
            scales: Point {
                x: scales[0],
                y: scales[1],
            },
        }
    }

    fn kept(rects: &[[i32; 4]], x: i32, y: i32) -> bool {
        rects.iter().any(|&[left, top, width, height]| {
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        })
    }

    fn inside_rounded(x: i32, y: i32, width: i32, height: i32, radii: CornerRadii) -> bool {
        let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let (w, h) = (f64::from(width), f64::from(height));
        let [top_left, top_right, bottom_right, bottom_left] = radii;
        [
            (top_left, top_left.0, top_left.1, -1., -1.),
            (top_right, w - top_right.0, top_right.1, 1., -1.),
            (bottom_right, w - bottom_right.0, h - bottom_right.1, 1., 1.),
            (bottom_left, bottom_left.0, h - bottom_left.1, -1., 1.),
        ]
        .into_iter()
        .all(|((rx, ry), ox, oy, side_x, side_y)| {
            let (dx, dy) = (cx - ox, cy - oy);
            rx <= 0.
                || ry <= 0.
                || dx * side_x <= 0.
                || dy * side_y <= 0.
                || (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.
        })
    }

    fn assert_exact(shape: Option<Vec<[i32; 4]>>, width: i32, height: i32, radii: CornerRadii) {
        let shape = shape.unwrap_or_else(|| vec![[0, 0, width, height]]);
        for y in 0..height {
            for x in 0..width {
                assert_eq!(
                    kept(&shape, x, y),
                    inside_rounded(x, y, width, height, radii),
                    "pixel ({x}, {y}) of {width}x{height} with radii {radii:?}"
                );
            }
        }
    }

    fn corners(top: f32, bottom: f32) -> Corners<Pixels> {
        Corners {
            top_left: px(top),
            top_right: px(top),
            bottom_right: px(bottom),
            bottom_left: px(bottom),
        }
    }

    fn circles(radii: [f64; 4]) -> CornerRadii {
        radii.map(|radius| (radius, radius))
    }

    #[test]
    fn window_shape_follows_the_drawable_and_resets_when_maximized() {
        let size = |w| gpui::size(gpui::DevicePixels(w), gpui::DevicePixels(75));
        let radii = Corners {
            top_left: ScaledPixels(16.),
            bottom_right: ScaledPixels(16.),
            ..Default::default()
        };
        let shape = WindowShape::new(size(80), radii);
        let wider = WindowShape::new(size(120), radii);
        assert!(shape != wider);
        for (w, frame) in [(80, shape), (120, wider)] {
            assert_exact(
                frame.and_then(WindowShape::bands),
                w,
                75,
                circles([16., 0., 16., 0.]),
            );
        }
        assert!(WindowShape::new(size(120), Corners::default()).is_none());
    }

    #[test]
    fn zero_radius_leaves_the_container_unshaped() {
        let page = placement([240, 52, 800, 600], [0, 0, 800, 600], false);
        assert_eq!(rounded_container_shape(&page, Corners::default(), 1.), None);
        assert_eq!(rounded_container_shape(&page, Corners::default(), 2.), None);
        assert_eq!(rounded_container_shape(&page, corners(0.2, 0.2), 1.), None);
        assert_eq!(rounded_rect_bands([0, 0, 0, 600], circles([8.; 4])), None);
        assert_eq!(
            rounded_rect_bands([0, 0, 800, 600], circles([f64::NAN; 4])),
            None
        );
        assert_eq!(
            rounded_rect_bands([0, 0, 800, 600], [(8., 0.), (0., 8.), (0., 0.), (-1., 4.)]),
            None
        );
    }

    #[test]
    fn rounded_mask_keeps_exactly_the_pixels_inside_the_rounded_rect() {
        let cases: [([i32; 4], [f64; 4]); 4] = [
            ([0, 0, 120, 90], [0., 0., 10., 10.]),
            ([0, 0, 64, 48], [12., 12., 12., 12.]),
            ([0, 0, 33, 21], [3.5, 7., 0., 15.]),
            ([0, 0, 20, 20], [100., 100., 100., 100.]),
        ];
        for (rect, radii) in cases {
            let [_, _, width, height] = rect;
            let page = placement(rect, rect, true);
            let to_logical = radii.map(|radius| px(radius as f32));
            let shape = rounded_container_shape(
                &page,
                Corners {
                    top_left: to_logical[0],
                    top_right: to_logical[1],
                    bottom_right: to_logical[2],
                    bottom_left: to_logical[3],
                },
                1.,
            );
            assert!(shape.is_some(), "{rect:?} with radii {radii:?} is shaped");
            let limit = f64::from(width.min(height)) / 2.;
            assert_exact(
                shape,
                width,
                height,
                circles(radii.map(|radius| radius.min(limit))),
            );
        }
    }

    #[test]
    fn display_scales_of_125_and_150_percent_round_exactly() {
        for (scale, device_radius) in [(1.25f32, 12.5), (1.5, 15.)] {
            let page = placement([0, 0, 101, 77], [0, 0, 101, 77], false);
            let shape = rounded_container_shape(&page, corners(0., 10.), scale);
            assert!(shape.is_some(), "{scale}x is shaped");
            assert_exact(
                shape,
                101,
                77,
                circles([0., 0., device_radius, device_radius]),
            );
        }
    }

    #[test]
    fn one_and_two_pixel_radii_and_frames_stay_exact() {
        let page = placement([0, 0, 300, 200], [0, 0, 300, 200], false);
        assert_eq!(rounded_container_shape(&page, corners(0., 1.), 1.), None);
        for (radius, scale) in [(1., 2.), (2., 1.), (2., 1.5)] {
            let shape = rounded_container_shape(&page, corners(0., radius), scale)
                .expect("a corner pixel's centre lies outside the arc");
            assert!(!kept(&shape, 0, 199) && kept(&shape, 1, 199));
            assert!(!kept(&shape, 299, 199) && kept(&shape, 298, 199));
            assert!(kept(&shape, 0, 197) && kept(&shape, 0, 0));
            let device = f64::from(radius * scale);
            assert_exact(Some(shape), 300, 200, circles([0., 0., device, device]));
        }
        for frame in [[0, 0, 1, 1], [0, 0, 2, 2], [0, 0, 300, 1], [0, 0, 300, 2]] {
            let tiny = placement(frame, frame, false);
            assert_eq!(rounded_container_shape(&tiny, corners(8., 8.), 1.), None);
        }
    }

    #[test]
    fn scaled_peek_pages_round_their_corners_by_the_view_scale_too() {
        let peek = scaled_placement([200, 100, 400, 300], [800., 600.], [0.5, 0.5]);
        let unscaled = placement([0, 0, 400, 300], [0, 0, 400, 300], false);
        assert_eq!(
            rounded_container_shape(&peek, corners(20., 20.), 1.),
            rounded_container_shape(&unscaled, corners(10., 10.), 1.)
        );
        assert_eq!(
            rounded_container_shape(&peek, corners(10., 10.), 2.),
            rounded_container_shape(&unscaled, corners(10., 10.), 1.)
        );

        let small = scaled_placement([0, 0, 20, 15], [40., 30.], [0.5, 0.5]);
        let plain = placement([0, 0, 20, 15], [0, 0, 20, 15], false);
        let capped = rounded_container_shape(&small, corners(12., 12.), 1.);
        assert_eq!(capped, rounded_container_shape(&plain, corners(6., 6.), 1.));
        assert_ne!(
            capped,
            rounded_container_shape(&plain, corners(7.5, 7.5), 1.)
        );

        let squashed = scaled_placement([0, 0, 400, 150], [800., 600.], [0.5, 0.25]);
        let shape = rounded_container_shape(&squashed, corners(20., 20.), 1.);
        assert!(shape.is_some());
        assert_exact(shape, 400, 150, [(10., 5.); 4]);
    }

    #[test]
    fn a_click_counts_for_the_page_only_on_a_pixel_its_host_keeps() {
        let page = placement([240, 52, 800, 600], [0, 0, 800, 600], false);
        let rounded = ContainerShape {
            mirrored_view_offset: None,
            rounded: rounded_container_shape(&page, corners(0., 10.), 1.),
        };
        assert!(!rounded.keeps(page, [240, 651]));
        assert!(rounded.keeps(page, [250, 651]));
        assert!(rounded.keeps(page, [240, 52]));
        assert!(!rounded.keeps(page, [1039, 651]));
        assert!(ContainerShape::default().keeps(page, [240, 651]));
    }

    #[test]
    fn bottom_only_radii_round_the_bottom_corners_and_keep_the_top_square() {
        let page = placement([240, 52, 800, 600], [0, 0, 800, 600], false);
        let shape = rounded_container_shape(&page, corners(0., 10.), 1.).expect("shaped");
        assert!(kept(&shape, 0, 0) && kept(&shape, 799, 0));
        assert!(kept(&shape, 0, 589) && kept(&shape, 799, 589));
        assert!(!kept(&shape, 0, 599) && !kept(&shape, 799, 599));
        assert!(!kept(&shape, 1, 598) && !kept(&shape, 798, 598));
        assert!(kept(&shape, 10, 599) && kept(&shape, 789, 599));
        let area: i32 = shape
            .iter()
            .map(|&[_, _, width, height]| width * height)
            .sum();
        assert!(area < 800 * 600 && area > 800 * 600 - 2 * 100);
        for pair in shape.windows(2) {
            assert!(pair[0][1] + pair[0][3] <= pair[1][1]);
        }
    }

    #[test]
    fn radii_follow_the_scale_factor() {
        let page = placement([0, 0, 1600, 1200], [0, 0, 1600, 1200], false);
        let at_one = rounded_container_shape(&page, corners(0., 10.), 1.).expect("shaped");
        let at_two = rounded_container_shape(&page, corners(0., 10.), 2.).expect("shaped");
        assert!(kept(&at_one, 10, 1199) && !kept(&at_two, 10, 1199));
        assert!(kept(&at_two, 16, 1199) && !kept(&at_two, 15, 1199));
        assert_eq!(
            rounded_container_shape(&page, corners(0., 10.), f32::NAN),
            Some(at_one)
        );
    }

    #[test]
    fn resizing_moves_the_rounded_corners_with_the_page() {
        let radii = corners(0., 12.);
        let small = rounded_container_shape(
            &placement([0, 0, 400, 300], [0, 0, 400, 300], false),
            radii,
            1.,
        )
        .expect("shaped");
        let large = rounded_container_shape(
            &placement([0, 0, 500, 420], [0, 0, 500, 420], false),
            radii,
            1.,
        )
        .expect("shaped");
        assert_ne!(small, large);
        assert!(!kept(&small, 399, 299) && kept(&small, 399, 280));
        assert!(!kept(&large, 499, 419) && kept(&large, 399, 299));
        assert!(kept(&large, 499, 400));
    }

    #[test]
    fn a_clipped_view_rounds_its_own_frame_and_a_visible_clip_rounds_the_container() {
        let radii = corners(10., 10.);
        let clipped = placement([200, 0, 600, 400], [-100, 0, 700, 400], false);
        let shape = rounded_container_shape(&clipped, radii, 1.).expect("shaped");
        assert!(kept(&shape, 0, 0) && kept(&shape, 0, 399));
        assert!(!kept(&shape, 599, 0) && !kept(&shape, 599, 399));
        assert!(
            shape
                .iter()
                .all(|&[x, _, width, _]| x >= 0 && x + width <= 600)
        );
        let visible = placement([200, 0, 600, 400], [-100, 0, 700, 400], true);
        let shape = rounded_container_shape(&visible, radii, 1.).expect("shaped");
        assert!(!kept(&shape, 0, 0) && !kept(&shape, 599, 399));
        assert!(kept(&shape, 300, 200));
    }

    #[test]
    fn each_corner_is_capped_at_half_the_shorter_side_like_the_hit_test() {
        let short = placement([0, 0, 120, 12], [0, 0, 120, 12], true);
        let shape = rounded_container_shape(&short, corners(0., 10.), 1.).expect("shaped");
        assert!(kept(&shape, 4, 11) && !kept(&shape, 3, 11));
        assert!(kept(&shape, 115, 11) && !kept(&shape, 116, 11));
        assert!(kept(&shape, 0, 5) && kept(&shape, 119, 5));
    }

    #[test]
    fn corners_outside_the_container_leave_it_unshaped() {
        let page = placement([0, 0, 400, 300], [-50, -50, 500, 400], false);
        assert_eq!(rounded_container_shape(&page, corners(10., 10.), 1.), None);
    }

    #[test]
    fn host_input_follows_the_window_steps_in_the_hosts_device_pixels() {
        let logical = |x: f32, y: f32, width: f32, height: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(width), px(height)))
        };
        let steps = [
            NativeViewInputStep::ToView(logical(100., 80., 400., 300.)),
            NativeViewInputStep::ScrollThrough(logical(100., 80., 400., 300.)),
            NativeViewInputStep::ToWindow(logical(120.25, 90.5, 10., 10.)),
            NativeViewInputStep::ToWindow(logical(0., 0., 50., 50.)),
        ];
        assert_eq!(
            host_input(&steps, [200, 160, 800, 600], 2.),
            [
                HostInput::ToView([0, 0, 800, 600]),
                HostInput::ToWindow([40, 21, 21, 20]),
            ],
            "a catcher's step lands in the host's own pixels, and nothing outside the host is sent"
        );
        assert!(host_input(&[], [200, 160, 800, 600], 2.).is_empty());
    }

    #[test]
    fn a_page_click_under_a_scroll_through_catcher_is_caught_where_gpui_draws_it() {
        let logical = |x: f32, y: f32, width: f32, height: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(width), px(height)))
        };
        let page = NativeViewInputStep::ToView(logical(100., 80., 400., 300.));
        let catcher = NativeViewInputStep::ScrollThrough(logical(0., 0., 800., 600.));
        let menu = NativeViewInputStep::ToWindow(logical(0., 0., 800., 600.));
        assert!(catches_page_clicks(&[page, catcher]));
        assert!(!catches_page_clicks(&[page]));
        assert!(!catches_page_clicks(&[page, menu]));
        assert_eq!(
            caught_page_click(&[page, catcher], [200, 160, 800, 600], [100, 40], 2.),
            Some(gpui::point(px(150.), px(100.))),
            "a press in the host's device pixels lands on GPUI's logical point over the page"
        );
        assert_eq!(
            caught_page_click(&[page, catcher], [125, 100, 500, 375], [3, 1], 1.25),
            Some(gpui::point(px(102.4), px(80.8))),
        );
        assert_eq!(
            caught_page_click(&[page], [200, 160, 800, 600], [100, 40], 2.),
            None,
            "with no scroll-through catcher a page click stays the page's own"
        );
        let bar_only = NativeViewInputStep::ScrollThrough(logical(0., 0., 120., 600.));
        assert_eq!(
            caught_page_click(&[page, bar_only], [200, 160, 800, 600], [100, 40], 2.),
            None,
            "a click outside the catcher's bounds isn't caught"
        );
    }

    #[test]
    fn host_input_region_is_the_steps_folded_in_order_into_one_set_of_rectangles() {
        let takes = |region: &[[i32; 4]], x: i32, y: i32| {
            region
                .iter()
                .filter(|[left, top, width, height]| {
                    x >= *left && x < left + width && y >= *top && y < top + height
                })
                .count()
        };
        let page = [0, 0, 800, 600];
        let menu = [100, 100, 200, 300];
        let peek = [150, 150, 100, 100];
        let region = host_input_region(&[
            HostInput::ToView(page),
            HostInput::ToWindow(menu),
            HostInput::ToView(peek),
        ]);
        for (x, y, wanted, what) in [
            (10, 10, 1, "the page outside the menu"),
            (799, 599, 1, "the page's last pixel"),
            (120, 120, 0, "the menu over the page"),
            (299, 399, 0, "the menu's last pixel"),
            (300, 400, 1, "the page just past the menu"),
            (160, 160, 1, "a peek drawn over the menu"),
            (800, 600, 0, "outside the page"),
        ] {
            assert_eq!(takes(&region, x, y), wanted, "{what} at ({x}, {y})");
        }
        assert!(
            host_input_region(&[HostInput::ToView(page), HostInput::ToWindow(page)]).is_empty(),
            "a catcher over the whole page leaves it no input"
        );
        assert!(host_input_region(&[]).is_empty());
        assert_eq!(
            host_input_region(&[
                HostInput::ToView(page),
                HostInput::ToWindow([900, 0, 10, 10])
            ]),
            [page],
            "a catcher beside the page leaves it whole"
        );
    }

    #[test]
    fn host_input_snaps_a_two_pixel_drift_at_a_fractional_scale() {
        let logical = |x: f32, y: f32, width: f32, height: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(width), px(height)))
        };
        let scale = 2.75;
        let painted_host = device_rect(logical(8.515625, 10., 400., 300.).scale(scale));
        assert_eq!(painted_host, [23, 28, 1100, 825]);
        let page_in_whole_pixels = logical(9., 10., 400., 300.);
        assert_eq!(
            device_rect(page_in_whole_pixels.scale(scale))[0] - painted_host[0],
            2,
            "whole-pixel rounding puts the page's input two device pixels inside its painted edge"
        );
        assert_eq!(
            host_input(
                &[
                    NativeViewInputStep::ToView(page_in_whole_pixels),
                    NativeViewInputStep::ToWindow(page_in_whole_pixels),
                    NativeViewInputStep::ToWindow(logical(300., 200., 10., 10.)),
                ],
                painted_host,
                scale
            ),
            [
                HostInput::ToView([0, 0, 1100, 825]),
                HostInput::ToWindow([0, 0, 1100, 825]),
                HostInput::ToWindow([802, 522, 28, 28]),
            ],
            "the page takes its painted edge columns, a catcher over it covers them, and a catcher inside keeps its own pixels"
        );
    }

    #[test]
    fn host_input_reaches_the_painted_edges_of_a_page_off_whole_pixels() {
        let logical = |x: f32, y: f32, width: f32, height: f32| {
            Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(width), px(height)))
        };
        let painted_host = device_rect(logical(100.3, 80.7, 400., 300.).scale(2.));
        assert_eq!(painted_host, [201, 161, 800, 600]);
        let page_in_whole_pixels = logical(100., 81., 400., 300.);
        assert_eq!(
            host_input(
                &[NativeViewInputStep::ToView(page_in_whole_pixels)],
                painted_host,
                2.
            ),
            [HostInput::ToView([0, 0, 800, 600])],
            "every painted column and row of the page takes its clicks"
        );
        assert_eq!(
            host_input(
                &[
                    NativeViewInputStep::ToView(page_in_whole_pixels),
                    NativeViewInputStep::ToWindow(page_in_whole_pixels),
                ],
                painted_host,
                2.
            ),
            [
                HostInput::ToView([0, 0, 800, 600]),
                HostInput::ToWindow([0, 0, 800, 600]),
            ],
            "a catcher over the whole page covers its painted edges too"
        );
        assert_eq!(
            host_input(
                &[
                    NativeViewInputStep::ToView(page_in_whole_pixels),
                    NativeViewInputStep::ToWindow(logical(300., 200., 10., 10.)),
                ],
                painted_host,
                2.
            )[1],
            HostInput::ToWindow([399, 239, 20, 20]),
            "a catcher inside the page keeps its own pixels"
        );
        assert_eq!(
            host_input(
                &[
                    NativeViewInputStep::ToView(logical(100., 80., 400., 300.)),
                    NativeViewInputStep::ToWindow(logical(100., 80., 399.5, 300.)),
                ],
                [200, 160, 800, 600],
                2.
            )[1],
            HostInput::ToWindow([0, 0, 799, 600]),
            "a catcher that stops short of the page edge leaves the page its last column"
        );
    }
}
