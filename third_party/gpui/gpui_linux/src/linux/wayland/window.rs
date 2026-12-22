use std::{
    cell::{Cell, Ref, RefCell, RefMut},
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, Instant},
};

use calloop::ping::Ping;
use collections::{FxHashMap, HashMap};
use futures::channel::oneshot::Receiver;

use anyhow::Context as _;
use raw_window_handle as rwh;
use wayland_backend::client::ObjectId;
use wayland_client::WEnum;
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_callback, wl_compositor, wl_output, wl_seat, wl_surface},
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1;
use wayland_protocols::wp::viewporter::client::wp_viewport;
use wayland_protocols::xdg::decoration::zv1::client::zxdg_toplevel_decoration_v1;
use wayland_protocols::xdg::shell::client::xdg_popup;
use wayland_protocols::xdg::shell::client::xdg_positioner;
use wayland_protocols::xdg::shell::client::xdg_surface;
use wayland_protocols::xdg::shell::client::xdg_toplevel::{self};
use wayland_protocols::{
    wp::fractional_scale::v1::client::wp_fractional_scale_v1,
    xdg::dialog::v1::client::xdg_dialog_v1::XdgDialogV1,
};
use wayland_protocols_plasma::blur::client::org_kde_kwin_blur;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1;

use crate::linux::wayland::{display::WaylandDisplay, serial::SerialKind};
use crate::linux::{
    Globals, Output, PendingActivation, WaylandClientStatePtr, WindowMoveStart, get_window,
};
use gpui::{
    AnyWindowHandle, Bounds, Capslock, Corners, Decorations, DevicePixels, ExternalDragPayload,
    FrameRequestSource, GpuSpecs, Modifiers, NativeViewInputStep, Pixels, PlatformAtlas,
    PlatformDisplay, PlatformFrameSignal, PlatformInput, PlatformInputHandler, PlatformWindow,
    Point, PromptButton, PromptLevel, RequestFrameOptions, ResizeEdge, Scene, Size, Tiling,
    WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowControls,
    WindowDecorations, WindowKind, WindowParams, WindowVisibility,
    layer_shell::{Anchor, LayerShellNotSupportedError},
    popup::PopupOptions,
    px, size,
};
use gpui_wgpu::{CompositorGpuHint, WgpuRenderer, WgpuSurfaceConfig, wgpu};

#[derive(Default)]
pub(crate) struct Callbacks {
    request_frame: Option<Box<dyn FnMut(RequestFrameOptions)>>,
    input: Option<Box<dyn FnMut(gpui::PlatformInput) -> gpui::DispatchEventResult>>,
    active_status_change: Option<Box<dyn FnMut(bool)>>,
    visibility_change: Option<Box<dyn FnMut(WindowVisibility)>>,
    hover_status_change: Option<Box<dyn FnMut(bool)>>,
    resize: Option<Box<dyn FnMut(Size<Pixels>, f32)>>,
    moved: Option<Box<dyn FnMut()>>,
    display_changed: Option<Box<dyn FnMut()>>,
    should_close: Option<Box<dyn FnMut() -> bool>>,
    close: Option<Box<dyn FnOnce()>>,
    appearance_changed: Option<Box<dyn FnMut()>>,
    button_layout_changed: Option<Box<dyn FnMut()>>,
    key_down_before_native_view: Option<Box<dyn FnMut(gpui::KeyDownEvent) -> bool>>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RawWindow {
    pub(crate) window: *mut c_void,
    pub(crate) display: *mut c_void,
}

// Safety: The raw pointers in RawWindow point to Wayland surface/display
// which are valid for the window's lifetime. These are used only for
// passing to wgpu which needs Send+Sync for surface creation.
unsafe impl Send for RawWindow {}
unsafe impl Sync for RawWindow {}

impl rwh::HasWindowHandle for RawWindow {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        let window = NonNull::new(self.window).unwrap();
        let handle = rwh::WaylandWindowHandle::new(window);
        Ok(unsafe { rwh::WindowHandle::borrow_raw(handle.into()) })
    }
}
impl rwh::HasDisplayHandle for RawWindow {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        let display = NonNull::new(self.display).unwrap();
        let handle = rwh::WaylandDisplayHandle::new(display);
        Ok(unsafe { rwh::DisplayHandle::borrow_raw(handle.into()) })
    }
}

#[derive(Debug)]
struct InProgressConfigure {
    size: Option<Size<Pixels>>,
    fullscreen: bool,
    maximized: bool,
    resizing: bool,
    visibility: WindowVisibility,
    tiling: Tiling,
}

pub struct WaylandWindowState {
    surface_state: WaylandSurfaceState,
    parent: Option<WaylandWindowStatePtr>,
    /// Child surfaces mapped to whether they block this window's input (dialogs
    /// block, popups don't). Children are closed before this window closes.
    children: FxHashMap<ObjectId, bool>,
    role: crate::linux::toplevel_role::ToplevelRole,
    pub surface: wl_surface::WlSurface,
    app_id: Option<String>,
    appearance: WindowAppearance,
    kde_blur: Option<org_kde_kwin_blur::OrgKdeKwinBlur>,
    background_effects: Option<ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1>,
    viewport: Option<wp_viewport::WpViewport>,
    outputs: HashMap<ObjectId, Output>,
    display: Option<(ObjectId, Output)>,
    pub(crate) globals: Globals,
    /// Taken when the window is dropped. Its GPU objects use the Wayland connection, so they
    /// mustn't outlive the window, which a display mode switch relies on.
    pub(crate) renderer: Option<WgpuRenderer>,
    pub(crate) fast_composition: crate::fast::composition::wayland::Composition,
    bounds: Bounds<Pixels>,
    scale: f32,
    input_handler: Option<PlatformInputHandler>,
    decorations: WindowDecorations,
    background_appearance: WindowBackgroundAppearance,
    fullscreen: bool,
    maximized: bool,
    /// `Hidden` while the `xdg_toplevel` `suspended` state (xdg-shell v6) is set.
    visibility: WindowVisibility,
    tiling: Tiling,
    window_bounds: Bounds<Pixels>,
    pub(crate) client: WaylandClientStatePtr,
    handle: AnyWindowHandle,
    active: bool,
    hovered: bool,
    redraw_requested: bool,
    presentation: PresentationState,
    in_progress_configure: Option<InProgressConfigure>,
    resize_throttle: bool,
    interactive_resize: bool,
    in_progress_window_controls: Option<WindowControls>,
    window_controls: WindowControls,
    client_inset: Option<Pixels>,
    client_corner_radii: Corners<Pixels>,
    hosts_native_views: bool,
    native_view_input: Option<Vec<NativeViewInputStep>>,
    staged_native_view_input: Option<Option<Vec<NativeViewInputStep>>>,
    accesskit_adapter: Option<accesskit_unix::Adapter>,
}

pub enum WaylandSurfaceState {
    Xdg(WaylandXdgSurfaceState),
    LayerShell(WaylandLayerSurfaceState),
    Popup(WaylandPopupSurfaceState),
}

impl WaylandSurfaceState {
    fn new(
        surface: &wl_surface::WlSurface,
        globals: &Globals,
        params: &WindowParams,
        parent: Option<WaylandWindowStatePtr>,
        popup_grab: Option<(u32, wl_seat::WlSeat)>,
        target_output: Option<wl_output::WlOutput>,
    ) -> anyhow::Result<Self> {
        // For layer_shell windows, create a layer surface instead of an xdg surface
        if let WindowKind::LayerShell(options) = &params.kind {
            let Some(layer_shell) = globals.layer_shell.as_ref() else {
                return Err(LayerShellNotSupportedError.into());
            };

            let layer_surface = layer_shell.get_layer_surface(
                &surface,
                target_output.as_ref(),
                super::layer_shell::wayland_layer(options.layer),
                truncate_wayland_wire_string(&options.namespace),
                &globals.qh,
                surface.id(),
            );

            let width = f32::from(params.bounds.size.width);
            let height = f32::from(params.bounds.size.height);
            layer_surface.set_size(width as u32, height as u32);

            layer_surface.set_anchor(super::layer_shell::wayland_anchor(options.anchor));
            layer_surface.set_keyboard_interactivity(
                super::layer_shell::wayland_keyboard_interactivity(options.keyboard_interactivity),
            );

            if let Some(margin) = options.margin {
                layer_surface.set_margin(
                    f32::from(margin.0) as i32,
                    f32::from(margin.1) as i32,
                    f32::from(margin.2) as i32,
                    f32::from(margin.3) as i32,
                )
            }

            if let Some(exclusive_zone) = options.exclusive_zone {
                layer_surface.set_exclusive_zone(f32::from(exclusive_zone) as i32);
            }

            if let Some(exclusive_edge) = options.exclusive_edge {
                Self::apply_exclusive_edge(&layer_surface, options.anchor, exclusive_edge);
            }

            return Ok(WaylandSurfaceState::LayerShell(WaylandLayerSurfaceState {
                layer_surface,
                anchor: options.anchor,
            }));
        }

        if let WindowKind::AnchoredPopup(options) = &params.kind {
            let Some(parent) = parent.as_ref() else {
                return Err(anyhow::anyhow!("popup parent window not found"));
            };

            let positioner = build_popup_positioner(
                globals,
                options,
                params.bounds.size,
                parent.window_geometry(),
            );

            let xdg_surface = globals
                .wm_base
                .get_xdg_surface(&surface, &globals.qh, surface.id());

            // A layer-shell parent takes a null xdg parent and is attached via the layer
            // surface. Every other surface kind has an xdg_surface to parent to directly.
            let xdg_popup = if let Some(parent_layer_surface) = parent.layer_surface() {
                let xdg_popup = xdg_surface.get_popup(None, &positioner, &globals.qh, surface.id());
                parent_layer_surface.get_popup(&xdg_popup);
                xdg_popup
            } else {
                xdg_surface.get_popup(
                    parent.xdg_surface().as_ref(),
                    &positioner,
                    &globals.qh,
                    surface.id(),
                )
            };
            positioner.destroy();

            if let Some((serial, seat)) = popup_grab {
                xdg_popup.grab(&seat, serial);
            }

            // Non-blocking: the parent keeps its input so it can dismiss the popup on
            // clicks in its own window.
            parent.add_child(surface.id(), false);

            return Ok(WaylandSurfaceState::Popup(WaylandPopupSurfaceState {
                xdg_surface,
                xdg_popup,
                options: options.clone(),
                next_reposition_token: Cell::new(0),
            }));
        }

        // All other WindowKinds result in a regular xdg surface
        let xdg_surface = globals
            .wm_base
            .get_xdg_surface(&surface, &globals.qh, surface.id());

        let toplevel = xdg_surface.get_toplevel(&globals.qh, surface.id());

        if let Some(title) = params
            .titlebar
            .as_ref()
            .and_then(|titlebar| titlebar.title.as_ref())
        {
            toplevel.set_title(truncate_wayland_wire_string(title.as_ref()));
        }
        if let Some(app_id) = params.app_id.as_ref() {
            toplevel.set_app_id(truncate_wayland_wire_string(app_id));
        }

        let xdg_parent = parent.as_ref().and_then(|w| w.toplevel());

        let role = crate::linux::toplevel_role::ToplevelRole::of(&params.kind);
        if role.parented {
            toplevel.set_parent(xdg_parent.as_ref());
        }

        let dialog = if role.dialog {
            globals.dialog.as_ref().map(|dialog| {
                let xdg_dialog = dialog.get_xdg_dialog(&toplevel, &globals.qh, ());
                if role.modal {
                    xdg_dialog.set_modal();
                }
                xdg_dialog
            })
        } else {
            None
        };

        if role.modal
            && let Some(parent) = parent.as_ref()
        {
            parent.add_child(surface.id(), true);
        }

        if let Some(size) = params.window_min_size {
            toplevel.set_min_size(f32::from(size.width) as i32, f32::from(size.height) as i32);
        }

        // Attempt to set up window decorations based on the requested configuration
        let decoration = globals
            .decoration_manager
            .as_ref()
            .map(|decoration_manager| {
                decoration_manager.get_toplevel_decoration(&toplevel, &globals.qh, surface.id())
            });

        Ok(WaylandSurfaceState::Xdg(WaylandXdgSurfaceState {
            xdg_surface,
            toplevel,
            decoration,
            dialog,
        }))
    }
}

pub struct WaylandXdgSurfaceState {
    xdg_surface: xdg_surface::XdgSurface,
    toplevel: xdg_toplevel::XdgToplevel,
    decoration: Option<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1>,
    dialog: Option<XdgDialogV1>,
}

pub struct WaylandLayerSurfaceState {
    layer_surface: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    anchor: Anchor,
}

pub struct WaylandPopupSurfaceState {
    xdg_surface: xdg_surface::XdgSurface,
    xdg_popup: xdg_popup::XdgPopup,
    // Kept so the popup can be re-anchored via `xdg_popup.reposition` when resized.
    options: PopupOptions,
    next_reposition_token: Cell<u32>,
}

fn build_popup_positioner(
    globals: &Globals,
    options: &PopupOptions,
    size: Size<Pixels>,
    parent_geometry: Bounds<Pixels>,
) -> xdg_positioner::XdgPositioner {
    let positioner = globals.wm_base.create_positioner(&globals.qh, ());
    // A zero or negative size is a protocol error.
    positioner.set_size(
        f32::from(size.width).max(1.0) as i32,
        f32::from(size.height).max(1.0) as i32,
    );

    // The protocol wants the anchor rect relative to the parent's window geometry, while
    // `options.anchor_rect` is in gpui window coordinates (surface-local). A rect extending
    // outside the geometry or with a zero size is a protocol error, so translate, then clamp
    // to at least one pixel inside the geometry, pulling the origin inward at the edges.
    let anchor_rect = Bounds {
        origin: options.anchor_rect.origin - parent_geometry.origin,
        size: options.anchor_rect.size,
    };
    let one = Point::new(px(1.0), px(1.0));
    let geometry_bottom_right: Point<Pixels> = parent_geometry.size.into();
    let top_left = anchor_rect
        .origin
        .min(&(geometry_bottom_right - one))
        .max(&Point::default());
    let bottom_right = anchor_rect
        .bottom_right()
        .min(&geometry_bottom_right)
        .max(&(top_left + one));
    let anchor_rect = Bounds::from_corners(top_left, bottom_right);
    positioner.set_anchor_rect(
        f32::from(anchor_rect.origin.x) as i32,
        f32::from(anchor_rect.origin.y) as i32,
        f32::from(anchor_rect.size.width) as i32,
        f32::from(anchor_rect.size.height) as i32,
    );

    positioner.set_anchor(super::popup::wayland_anchor(options.anchor));
    positioner.set_gravity(super::popup::wayland_gravity(options.gravity));
    positioner.set_constraint_adjustment(super::popup::wayland_constraint_adjustment(
        options.constraint_adjustment,
    ));
    positioner.set_offset(
        f32::from(options.offset.x) as i32,
        f32::from(options.offset.y) as i32,
    );
    positioner
}

impl WaylandSurfaceState {
    fn ack_configure(&self, serial: u32) {
        match self {
            WaylandSurfaceState::Xdg(WaylandXdgSurfaceState { xdg_surface, .. }) => {
                xdg_surface.ack_configure(serial);
            }
            WaylandSurfaceState::LayerShell(WaylandLayerSurfaceState { layer_surface, .. }) => {
                layer_surface.ack_configure(serial);
            }
            WaylandSurfaceState::Popup(WaylandPopupSurfaceState { xdg_surface, .. }) => {
                xdg_surface.ack_configure(serial);
            }
        }
    }

    fn decoration(&self) -> Option<&zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1> {
        if let WaylandSurfaceState::Xdg(WaylandXdgSurfaceState { decoration, .. }) = self {
            decoration.as_ref()
        } else {
            None
        }
    }

    fn toplevel(&self) -> Option<&xdg_toplevel::XdgToplevel> {
        if let WaylandSurfaceState::Xdg(WaylandXdgSurfaceState { toplevel, .. }) = self {
            Some(toplevel)
        } else {
            None
        }
    }

    fn xdg_surface(&self) -> Option<&xdg_surface::XdgSurface> {
        match self {
            WaylandSurfaceState::Xdg(WaylandXdgSurfaceState { xdg_surface, .. }) => {
                Some(xdg_surface)
            }
            WaylandSurfaceState::Popup(WaylandPopupSurfaceState { xdg_surface, .. }) => {
                Some(xdg_surface)
            }
            WaylandSurfaceState::LayerShell(_) => None,
        }
    }

    fn layer_surface(&self) -> Option<&zwlr_layer_surface_v1::ZwlrLayerSurfaceV1> {
        if let WaylandSurfaceState::LayerShell(WaylandLayerSurfaceState { layer_surface, .. }) =
            self
        {
            Some(layer_surface)
        } else {
            None
        }
    }

    fn set_geometry(&self, x: i32, y: i32, width: i32, height: i32) {
        match self {
            WaylandSurfaceState::Xdg(WaylandXdgSurfaceState { xdg_surface, .. }) => {
                xdg_surface.set_window_geometry(x, y, width, height);
            }
            WaylandSurfaceState::LayerShell(WaylandLayerSurfaceState { layer_surface, .. }) => {
                // cannot set window position of a layer surface
                layer_surface.set_size(width as u32, height as u32);
            }
            WaylandSurfaceState::Popup(WaylandPopupSurfaceState { xdg_surface, .. }) => {
                xdg_surface.set_window_geometry(x, y, width, height);
            }
        }
    }

    // Re-anchors a mapped popup at a new size via `xdg_popup.reposition`. Repositioning an
    // unmapped popup (before the first configure) is a protocol error.
    fn reposition_popup(
        &self,
        globals: &Globals,
        size: Size<Pixels>,
        parent_geometry: Bounds<Pixels>,
    ) {
        if let WaylandSurfaceState::Popup(WaylandPopupSurfaceState {
            xdg_popup,
            options,
            next_reposition_token,
            ..
        }) = self
            && xdg_popup.version() >= xdg_popup::REQ_REPOSITION_SINCE
        {
            let token = next_reposition_token.get();
            next_reposition_token.set(token.wrapping_add(1));

            let positioner = build_popup_positioner(globals, options, size, parent_geometry);
            xdg_popup.reposition(&positioner, token);
            positioner.destroy();
        }
    }

    fn set_exclusive_zone(&self, zone: i32) -> bool {
        if let WaylandSurfaceState::LayerShell(WaylandLayerSurfaceState { layer_surface, .. }) =
            self
        {
            layer_surface.set_exclusive_zone(zone);
            true
        } else {
            false
        }
    }

    /// An exclusive edge must be a single edge that the surface is anchored to,
    /// otherwise the compositor raises a fatal `invalid_exclusive_edge` protocol
    /// error. An invalid edge is logged and ignored. Returns whether it applied.
    fn apply_exclusive_edge(
        layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        anchor: Anchor,
        edge: Anchor,
    ) -> bool {
        if edge.bits().count_ones() == 1 && anchor.contains(edge) {
            layer_surface.set_exclusive_edge(super::layer_shell::wayland_anchor(edge));
            true
        } else {
            log::warn!(
                "ignoring exclusive edge {edge:?}: must be a single edge of the surface anchor {anchor:?}"
            );
            false
        }
    }

    fn set_exclusive_edge(&self, edge: Anchor) -> bool {
        if let WaylandSurfaceState::LayerShell(WaylandLayerSurfaceState {
            layer_surface,
            anchor,
            ..
        }) = self
        {
            Self::apply_exclusive_edge(layer_surface, *anchor, edge)
        } else {
            false
        }
    }

    fn destroy(&mut self) {
        match self {
            WaylandSurfaceState::Xdg(WaylandXdgSurfaceState {
                xdg_surface,
                toplevel,
                decoration: _decoration,
                dialog,
            }) => {
                // drop the dialog before toplevel so compositor can explicitly unapply it's effects
                if let Some(dialog) = dialog {
                    dialog.destroy();
                }

                // The role object (toplevel) must always be destroyed before the xdg_surface.
                // See https://wayland.app/protocols/xdg-shell#xdg_surface:request:destroy
                toplevel.destroy();
                xdg_surface.destroy();
            }
            WaylandSurfaceState::LayerShell(WaylandLayerSurfaceState { layer_surface, .. }) => {
                layer_surface.destroy();
            }
            WaylandSurfaceState::Popup(WaylandPopupSurfaceState {
                xdg_surface,
                xdg_popup,
                ..
            }) => {
                // Role object before its xdg_surface, as with the toplevel above.
                xdg_popup.destroy();
                xdg_surface.destroy();
            }
        }
    }
}

#[derive(Clone)]
pub struct WaylandWindowStatePtr {
    state: Rc<RefCell<WaylandWindowState>>,
    callbacks: Rc<RefCell<Callbacks>>,
    frame_loop: Rc<Cell<FrameLoop>>,
    frame_callbacks: Rc<RefCell<FrameCallbacks<wl_callback::WlCallback>>>,
    frame_ping: Ping,
    native_views: Rc<super::WaylandNativeViews>,
}

impl WaylandWindowState {
    pub(crate) fn new(
        handle: AnyWindowHandle,
        surface: wl_surface::WlSurface,
        surface_state: WaylandSurfaceState,
        appearance: WindowAppearance,
        viewport: Option<wp_viewport::WpViewport>,
        client: WaylandClientStatePtr,
        globals: Globals,
        gpu_context: gpui_wgpu::GpuContext,
        compositor_gpu: Option<CompositorGpuHint>,
        options: WindowParams,
        parent: Option<WaylandWindowStatePtr>,
    ) -> anyhow::Result<Self> {
        let renderer = {
            let raw_window = RawWindow {
                window: surface.id().as_ptr().cast::<c_void>(),
                display: surface
                    .backend()
                    .upgrade()
                    .unwrap()
                    .display_ptr()
                    .cast::<c_void>(),
            };
            let config = WgpuSurfaceConfig {
                size: Size {
                    width: DevicePixels(f32::from(options.bounds.size.width) as i32),
                    height: DevicePixels(f32::from(options.bounds.size.height) as i32),
                },
                transparent: true,
                // Prefer Mailbox to avoid blocking. Falls back to FIFO if Mailbox is unsupported.
                preferred_present_mode: Some(wgpu::PresentMode::Mailbox),
            };
            WgpuRenderer::new(gpu_context, &raw_window, config, compositor_gpu)?
        };

        if let WaylandSurfaceState::Xdg(ref xdg_state) = surface_state {
            // Set max window size based on the GPU's maximum texture dimension.
            // This prevents the window from being resized larger than what the GPU can render.
            let max_texture_size = renderer.max_texture_size() as i32;
            xdg_state
                .toplevel
                .set_max_size(max_texture_size, max_texture_size);
        }

        Ok(Self {
            fast_composition: crate::fast::composition::wayland::Composition::new(
                &globals,
                &client,
                &surface,
                options.bounds.size,
            ),
            surface_state,
            parent,
            children: FxHashMap::default(),
            role: crate::linux::toplevel_role::ToplevelRole::of(&options.kind),
            surface,
            app_id: options.app_id,
            kde_blur: None,
            background_effects: None,
            viewport,
            globals,
            outputs: HashMap::default(),
            display: None,
            renderer: Some(renderer),
            bounds: options.bounds,
            scale: 1.0,
            input_handler: None,
            decorations: WindowDecorations::Client,
            background_appearance: WindowBackgroundAppearance::Opaque,
            fullscreen: false,
            maximized: false,
            visibility: WindowVisibility::Visible,
            tiling: Tiling::default(),
            window_bounds: options.bounds,
            in_progress_configure: None,
            resize_throttle: false,
            interactive_resize: false,
            client,
            appearance,
            handle,
            active: false,
            hovered: false,
            redraw_requested: false,
            presentation: PresentationState::Unpresented,
            in_progress_window_controls: None,
            window_controls: WindowControls::default(),
            client_inset: None,
            client_corner_radii: Corners::default(),
            hosts_native_views: false,
            native_view_input: None,
            staged_native_view_input: None,
            accesskit_adapter: None,
        })
    }

    pub fn is_transparent(&self) -> bool {
        self.decorations == WindowDecorations::Client
            || self.background_appearance != WindowBackgroundAppearance::Opaque
            || self.hosts_native_views
    }

    fn update_subpixel_layout(&mut self) {
        use wayland_client::protocol::wl_output::Subpixel;
        let is_bgr = self
            .display
            .as_ref()
            .and_then(|(_, output)| output.subpixel)
            .is_some_and(|s| s == Subpixel::HorizontalBgr);
        if let Some(renderer) = &mut self.renderer {
            renderer.set_subpixel_layout(is_bgr);
        }
    }

    pub fn primary_output_scale(&mut self) -> i32 {
        let mut scale = 1;
        // Keep the display the surface last left only while it is on no
        // other output.
        let mut current_output = self
            .display
            .take()
            .filter(|(id, _)| self.outputs.is_empty() || self.outputs.contains_key(id));
        for (id, output) in self.outputs.iter() {
            if let Some((_, output_data)) = &current_output {
                if output.scale > output_data.scale {
                    current_output = Some((id.clone(), output.clone()));
                }
            } else {
                current_output = Some((id.clone(), output.clone()));
            }
            scale = scale.max(output.scale);
        }
        self.display = current_output;
        scale
    }

    pub fn inset(&self) -> Pixels {
        match self.decorations {
            WindowDecorations::Server => px(0.0),
            WindowDecorations::Client => self.client_inset.unwrap_or(px(0.0)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PresentationState {
    Unpresented,
    Presented,
    RetryBeforeFirstPresent,
    RetryAfterPresent,
}

impl PresentationState {
    fn requires_presentation(self) -> bool {
        matches!(
            self,
            Self::RetryBeforeFirstPresent | Self::RetryAfterPresent
        )
    }

    fn failed(self) -> Self {
        match self {
            Self::Unpresented | Self::RetryBeforeFirstPresent => Self::RetryBeforeFirstPresent,
            Self::Presented | Self::RetryAfterPresent => Self::RetryAfterPresent,
        }
    }
}

#[cfg(test)]
mod presentation_state_tests {
    use super::PresentationState;

    #[test]
    fn failure_tracks_whether_the_surface_has_presented() {
        assert_eq!(
            PresentationState::Unpresented.failed(),
            PresentationState::RetryBeforeFirstPresent
        );
        assert_eq!(
            PresentationState::RetryBeforeFirstPresent.failed(),
            PresentationState::RetryBeforeFirstPresent
        );
        assert_eq!(
            PresentationState::Presented.failed(),
            PresentationState::RetryAfterPresent
        );
        assert_eq!(
            PresentationState::RetryAfterPresent.failed(),
            PresentationState::RetryAfterPresent
        );
    }

    #[test]
    fn only_retry_states_require_presentation() {
        assert!(!PresentationState::Unpresented.requires_presentation());
        assert!(!PresentationState::Presented.requires_presentation());
        assert!(PresentationState::RetryBeforeFirstPresent.requires_presentation());
        assert!(PresentationState::RetryAfterPresent.requires_presentation());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameLoop {
    Unconfigured,
    Ticking,
    RescheduleRequested,
    PresentationFailed,
    AwaitingCallback,
    Scheduled,
    RetryScheduled,
    Parked,
}

const FRAME_CALLBACK_TIMEOUT: Duration = Duration::from_millis(250);
const INACTIVE_FRAME_CALLBACK_TIMEOUT: Duration = Duration::from_millis(1250);

impl WaylandWindowState {
    fn frame_timeout(&self) -> Option<Duration> {
        frame_timeout(
            self.visibility,
            self.active,
            self.presentation,
            self.renderer.as_ref()?.present_mode(),
        )
    }
}

fn frame_timeout(
    visibility: WindowVisibility,
    active: bool,
    presentation: PresentationState,
    mode: wgpu::PresentMode,
) -> Option<Duration> {
    if !visibility.is_visible()
        || presentation != PresentationState::Presented
        || mode != wgpu::PresentMode::Mailbox
    {
        return None;
    }
    Some(if active {
        FRAME_CALLBACK_TIMEOUT
    } else {
        INACTIVE_FRAME_CALLBACK_TIMEOUT
    })
}

struct FrameCallbacks<T> {
    pending: Option<T>,
    delayed: Option<T>,
    requested: Option<Instant>,
    timer: Weak<Instant>,
}

impl<T> Default for FrameCallbacks<T> {
    fn default() -> Self {
        Self {
            pending: None,
            delayed: None,
            requested: None,
            timer: Weak::new(),
        }
    }
}

impl<T: PartialEq> FrameCallbacks<T> {
    fn demand(&mut self, now: Instant, timeout: Duration) -> Option<(Duration, Rc<Instant>)> {
        if self.delayed.is_some() || self.pending.is_none() {
            return None;
        }
        let deadline = *self.requested.get_or_insert(now) + timeout;
        if self.timer.upgrade().is_some_and(|armed| *armed <= deadline) {
            return None;
        }
        let timer = Rc::new(deadline);
        self.timer = Rc::downgrade(&timer);
        Some((deadline.saturating_duration_since(now), timer))
    }

    fn should_wake(&self, timer: &Rc<Instant>) -> bool {
        self.requested.is_some() && self.timer.ptr_eq(&Rc::downgrade(timer))
    }

    fn recover(&mut self, now: Instant, timeout: Option<Duration>) -> bool {
        let Some(timeout) = timeout else {
            self.requested = None;
            return false;
        };
        if self.requested.is_none_or(|start| now < start + timeout) {
            return false;
        }
        self.requested = None;
        self.delayed = self.pending.take();
        true
    }

    fn forget(&mut self) {
        *self = Self::default();
    }

    fn done(&mut self, callback: &T) -> bool {
        if self.pending.as_ref() != Some(callback) && self.delayed.as_ref() != Some(callback) {
            return false;
        }
        self.pending = None;
        self.delayed = None;
        self.requested = None;
        true
    }
}

#[cfg(test)]
mod frame_callback_tests {
    use super::{
        FRAME_CALLBACK_TIMEOUT as TIMEOUT, FrameCallbacks, Instant, PresentationState,
        WindowVisibility, frame_timeout, wgpu::PresentMode,
    };

    fn pending() -> FrameCallbacks<u32> {
        FrameCallbacks {
            pending: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn only_new_demand_can_trigger_one_extra_present() {
        let now = Instant::now();
        let mut callbacks = pending();
        assert!(!callbacks.recover(now, Some(TIMEOUT)));
        let (delay, timer) = callbacks.demand(now, TIMEOUT).unwrap();
        assert_eq!(delay, TIMEOUT);
        let deadline = now + delay;
        assert!(callbacks.demand(deadline, TIMEOUT).is_none());
        drop(timer);
        assert!(callbacks.recover(deadline, Some(TIMEOUT)));
        callbacks.pending = Some(2);
        assert!(callbacks.demand(deadline, TIMEOUT).is_none());
        assert!(!callbacks.recover(deadline + delay, Some(TIMEOUT)));
    }

    #[test]
    fn a_recovered_device_can_wake_every_frame_a_later_loss_drops() {
        let mut now = Instant::now();
        let mut callbacks = FrameCallbacks::default();
        for lost in 1..=3 {
            callbacks.pending = Some(lost);
            let (delay, timer) = callbacks
                .demand(now, TIMEOUT)
                .unwrap_or_else(|| panic!("loss {lost} arms the watchdog"));
            now += delay;
            assert!(callbacks.should_wake(&timer), "loss {lost}");
            assert!(callbacks.recover(now, Some(TIMEOUT)), "loss {lost}");
            callbacks.forget();
            assert!(!callbacks.should_wake(&timer), "loss {lost}");
            assert!(!callbacks.done(&lost), "loss {lost}");
        }
    }

    #[test]
    fn either_callback_resumes_pacing_and_the_other_cannot_clear_a_new_request() {
        let now = Instant::now();
        for (first, late) in [(1, 2), (2, 1)] {
            let mut callbacks = pending();
            drop(callbacks.demand(now, TIMEOUT));
            assert!(callbacks.recover(now + TIMEOUT, Some(TIMEOUT)));
            callbacks.pending = Some(2);
            assert!(callbacks.done(&first));
            callbacks.pending = Some(3);
            assert!(!callbacks.done(&late));
            assert!(callbacks.done(&3));
        }
    }

    #[test]
    fn reusing_or_dropping_a_timer_preserves_the_next_deadline() {
        let now = Instant::now();
        let half = TIMEOUT / 2;
        let mut callbacks = pending();
        let (_, timer) = callbacks.demand(now, TIMEOUT).unwrap();
        assert!(callbacks.done(&1));
        callbacks.pending = Some(2);
        assert!(callbacks.demand(now + half, TIMEOUT).is_none());
        drop(timer);
        let wake = now + TIMEOUT;
        assert!(!callbacks.recover(wake, Some(TIMEOUT)));
        let (remaining, refused) = callbacks.demand(wake, TIMEOUT).unwrap();
        assert_eq!(remaining, half);
        drop(refused);
        assert_eq!(callbacks.demand(wake, TIMEOUT).unwrap().0, remaining);
        assert!(callbacks.recover(wake + half, Some(TIMEOUT)));
    }

    #[test]
    fn focus_replaces_a_later_wake_without_restarting_the_wait() {
        let now = Instant::now();
        let mut callbacks = pending();
        let (_, inactive) = callbacks
            .demand(now, super::INACTIVE_FRAME_CALLBACK_TIMEOUT)
            .unwrap();
        let (remaining, focused) = callbacks.demand(now + TIMEOUT / 2, TIMEOUT).unwrap();
        assert_eq!(remaining, TIMEOUT / 2);
        assert!(!callbacks.should_wake(&inactive));
        assert!(callbacks.should_wake(&focused));
        assert!(callbacks.recover(now + TIMEOUT, Some(TIMEOUT)));
        assert!(!callbacks.should_wake(&focused));
    }

    #[test]
    fn only_visible_mailbox_windows_can_recover_after_a_successful_present() {
        let visible = WindowVisibility::Visible;
        let hidden = WindowVisibility::Hidden;
        let presented = PresentationState::Presented;
        let mailbox = PresentMode::Mailbox;
        assert_eq!(
            frame_timeout(visible, true, presented, PresentMode::Fifo),
            None
        );
        assert_eq!(frame_timeout(hidden, true, presented, mailbox), None);
        assert_eq!(
            frame_timeout(visible, true, presented.failed(), mailbox),
            None
        );
        assert_eq!(
            frame_timeout(visible, true, presented, mailbox),
            Some(TIMEOUT)
        );
    }

    #[test]
    fn losing_focus_extends_the_wait_and_suspension_cancels_it() {
        let visible = WindowVisibility::Visible;
        let presented = PresentationState::Presented;
        let inactive = frame_timeout(visible, false, presented, PresentMode::Mailbox);
        let now = Instant::now();
        let mut callbacks = pending();
        drop(callbacks.demand(now, TIMEOUT));
        assert!(!callbacks.recover(now + TIMEOUT, inactive));
        assert!(callbacks.requested.is_some());
        assert!(!callbacks.recover(now + TIMEOUT, None));
        assert!(callbacks.requested.is_none());
        assert!(callbacks.done(&1));
    }
}

pub(crate) struct WaylandWindow(pub WaylandWindowStatePtr);
pub enum ImeInput {
    InsertText(String),
    SetMarkedText(String),
    UnmarkText,
    DeleteText,
}

impl Drop for WaylandWindow {
    fn drop(&mut self) {
        self.0.frame_loop.set(FrameLoop::Parked);
        let surface = NonNull::new(self.0.surface().id().as_ptr().cast::<c_void>());
        if let (Some(host), Some(surface)) = (self.0.native_views.host(), surface) {
            host.window_closing(surface.as_ptr() as usize as u64);
        }
        self.0.native_views.detach_all();
        if let Some(surface) = surface {
            super::forget_shell(surface);
        }

        let mut state = self.0.state.borrow_mut();
        let surface_id = state.surface.id();

        if let Some(parent) = state.parent.as_ref() {
            parent.state.borrow_mut().children.remove(&surface_id);
        }

        let client = state.client.clone();

        crate::fast::composition::wayland::Composition::destroy(&state.fast_composition);
        state.renderer.take();

        // Destroy blur first, this has no dependencies.
        if let Some(blur) = &state.kde_blur {
            blur.release();
        }

        // Destroy background effects, this has no dependencies.
        if let Some(background_effects) = &state.background_effects {
            background_effects.destroy();
        }

        // Decorations must be destroyed before the xdg state.
        // See https://wayland.app/protocols/xdg-decoration-unstable-v1#zxdg_toplevel_decoration_v1
        if let Some(decoration) = &state.surface_state.decoration() {
            decoration.destroy();
        }

        // Surface state might contain xdg_toplevel/xdg_surface which can be destroyed now that
        // decorations are gone. layer_surface has no dependencies.
        state.surface_state.destroy();

        // Viewport must be destroyed before the wl_surface.
        // See https://wayland.app/protocols/viewporter#wp_viewport
        if let Some(viewport) = &state.viewport {
            viewport.destroy();
        }

        // The wl_surface itself should always be destroyed last.
        state.surface.destroy();

        client.drop_window(&surface_id);
        let state_ptr = self.0.clone();
        state
            .globals
            .executor
            .spawn(async move {
                state_ptr.close();
            })
            .detach();
        drop(state);
    }
}

impl WaylandWindow {
    pub(crate) fn borrow(&self) -> Ref<'_, WaylandWindowState> {
        self.0.state.borrow()
    }

    fn borrow_mut(&self) -> RefMut<'_, WaylandWindowState> {
        self.0.state.borrow_mut()
    }

    pub fn new(
        handle: AnyWindowHandle,
        globals: Globals,
        gpu_context: gpui_wgpu::GpuContext,
        compositor_gpu: Option<CompositorGpuHint>,
        client: WaylandClientStatePtr,
        params: WindowParams,
        appearance: WindowAppearance,
        parent: Option<WaylandWindowStatePtr>,
        popup_grab: Option<(u32, wl_seat::WlSeat)>,
        target_output: Option<wl_output::WlOutput>,
    ) -> anyhow::Result<(Self, ObjectId)> {
        let surface = globals.compositor.create_surface(&globals.qh, ());
        let surface_state = WaylandSurfaceState::new(
            &surface,
            &globals,
            &params,
            parent.clone(),
            popup_grab,
            target_output,
        )?;

        if let Some(fractional_scale_manager) = globals.fractional_scale_manager.as_ref() {
            fractional_scale_manager.get_fractional_scale(&surface, &globals.qh, surface.id());
        }

        let viewport = globals
            .viewporter
            .as_ref()
            .map(|viewporter| viewporter.get_viewport(&surface, &globals.qh, ()));

        let frame_ping = globals.frame_ping.clone();
        let native_views = super::WaylandNativeViews::new(
            Connection::from_backend(
                surface
                    .backend()
                    .upgrade()
                    .context("the Wayland connection closed")?,
            ),
            surface.clone(),
            globals.subcompositor.clone(),
            globals.qh.clone(),
            super::attached_host(),
            globals
                .viewporter
                .clone()
                .map(|viewporter| super::native_views::BackdropGlobals {
                    compositor: globals.compositor.clone(),
                    viewporter,
                    single_pixel_buffer: globals.single_pixel_buffer.clone(),
                    shm: globals.shm.clone(),
                }),
        );
        native_views.set_keyboard_released(Box::new({
            let client = client.clone();
            move || client.native_view_gave_back_keyboard()
        }));
        let shell = match (
            surface_state.xdg_surface(),
            NonNull::new(surface.id().as_ptr().cast::<c_void>()),
        ) {
            (Some(xdg_surface), Some(surface_ptr)) => {
                NonNull::new(xdg_surface.id().as_ptr().cast::<c_void>()).map(|xdg_surface| {
                    super::WaylandShellSurfaces {
                        surface: surface_ptr,
                        xdg_surface,
                        toplevel: surface_state.toplevel().and_then(|toplevel| {
                            NonNull::new(toplevel.id().as_ptr().cast::<c_void>())
                        }),
                    }
                })
            }
            _ => None,
        };
        let this = Self(WaylandWindowStatePtr {
            state: Rc::new(RefCell::new(WaylandWindowState::new(
                handle,
                surface.clone(),
                surface_state,
                appearance,
                viewport,
                client,
                globals,
                gpu_context,
                compositor_gpu,
                params,
                parent,
            )?)),
            callbacks: Rc::new(RefCell::new(Callbacks::default())),
            frame_loop: Rc::new(Cell::new(FrameLoop::Unconfigured)),
            frame_callbacks: Rc::default(),
            frame_ping,
            native_views,
        });
        this.0.native_views.set_page_committed(Box::new({
            let frame_loop = Rc::downgrade(&this.0.frame_loop);
            let frame_ping = this.0.frame_ping.clone();
            move || {
                if let Some(frame_loop) = frame_loop.upgrade()
                    && frame_loop.get() == FrameLoop::RetryScheduled
                {
                    frame_loop.set(FrameLoop::Scheduled);
                    frame_ping.ping();
                }
            }
        }));
        if let Some(shell) = shell {
            super::remember_shell(shell);
        }

        // Kick things off
        surface.commit();

        Ok((this, surface.id()))
    }
}

impl WaylandWindowStatePtr {
    pub(crate) fn begin_window_move(&self, press: Option<u32>) {
        let state = self.state.borrow();
        let serial =
            press.unwrap_or_else(|| state.client.get_serial(SerialKind::MousePress).as_raw());
        if let (Some(toplevel), Some(seat)) =
            (state.surface_state.toplevel(), state.globals.seat.get())
        {
            toplevel._move(&seat, serial);
        }
    }

    pub(crate) fn is_floating(&self) -> bool {
        self.state.borrow().role.parented
    }

    fn follow_floating_parent(&self) {
        let (role, client) = {
            let state = self.state.borrow();
            (state.role, state.client.clone())
        };
        if !role.parented || role.modal {
            return;
        }
        let Some(parent) = client.floating_parent_for(self) else {
            return;
        };
        let Some(parent_toplevel) = parent.toplevel() else {
            return;
        };
        let mut state = self.state.borrow_mut();
        if state
            .parent
            .as_ref()
            .is_some_and(|current| current.ptr_eq(&parent))
        {
            return;
        }
        if let Some(toplevel) = state.surface_state.toplevel() {
            toplevel.set_parent(Some(&parent_toplevel));
        }
        state.parent = Some(parent);
    }

    pub(crate) fn pointer_target(&self, position: Point<Pixels>) -> Option<gpui::PointerTarget> {
        let state = self.state.borrow();
        Bounds::new(Point::default(), state.bounds.size)
            .contains(&position)
            .then_some((state.handle, position))
    }

    pub fn handle(&self) -> AnyWindowHandle {
        self.state.borrow().handle
    }

    pub fn surface(&self) -> wl_surface::WlSurface {
        self.state.borrow().surface.clone()
    }

    pub fn toplevel(&self) -> Option<xdg_toplevel::XdgToplevel> {
        self.state.borrow().surface_state.toplevel().cloned()
    }

    /// The `xdg_surface` backing this window, if it has one. Used to anchor child popups.
    pub fn xdg_surface(&self) -> Option<xdg_surface::XdgSurface> {
        self.state.borrow().surface_state.xdg_surface().cloned()
    }

    /// The layer-shell surface backing this window, if it is one. Used to anchor child popups.
    pub fn layer_surface(&self) -> Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1> {
        self.state.borrow().surface_state.layer_surface().cloned()
    }

    /// This window's xdg window geometry in surface-local coordinates. Child popup anchor
    /// rectangles are relative to it, while gpui coordinates are surface-local.
    pub fn window_geometry(&self) -> Bounds<Pixels> {
        let state = self.state.borrow();
        inset_by_tiling(
            state.bounds.map_origin(|_| px(0.0)),
            state.inset(),
            state.tiling,
        )
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.state, &other.state)
    }

    pub(crate) fn native_keyboard(&self) -> bool {
        self.native_views.has_keyboard()
    }

    pub(crate) fn has_native_views(&self) -> bool {
        self.native_views.has_views()
    }

    pub(crate) fn offer_key_before_native_view(&self, event: gpui::KeyDownEvent) -> bool {
        let callback = self
            .callbacks
            .borrow_mut()
            .key_down_before_native_view
            .take();
        let Some(mut callback) = callback else {
            return false;
        };
        let used = callback(event);
        let mut callbacks = self.callbacks.borrow_mut();
        if callbacks.key_down_before_native_view.is_none() {
            callbacks.key_down_before_native_view = Some(callback);
        }
        used
    }

    pub(crate) fn cancel_native_activation(&self) {
        self.native_views.cancel_pending_activation();
    }

    pub(crate) fn claim_native_key(&self, time: u32, key: u32) {
        if let Some(host) = self.native_views.host() {
            host.claim_native_key(time, key);
        }
    }

    fn set_focused_native_view(&self, id: Option<gpui::NativeViewId>) {
        let client = self.state.borrow().client.clone();
        if self.native_views.focused() != id {
            client.set_keyboard_moved_in_batch(true);
        }
        match id {
            Some(_) => {
                client.native_view_took_keyboard();
                self.native_views.set_focused(id);
            }
            None => {
                let had_page = self.native_views.has_keyboard();
                self.native_views.set_focused(None);
                if had_page {
                    client.native_view_gave_back_keyboard();
                }
            }
        }
    }

    pub fn add_child(&self, child: ObjectId, blocking: bool) {
        let mut state = self.state.borrow_mut();
        state.children.insert(child, blocking);
    }

    pub fn is_blocked(&self) -> bool {
        let state = self.state.borrow();
        state.children.values().any(|&blocking| blocking)
    }

    pub fn frame(&self, signal_at: Option<Instant>, signal_source: FrameRequestSource) {
        self.frame_loop.set(FrameLoop::Ticking);
        let mut state = self.state.borrow_mut();
        state.resize_throttle = false;
        // GPUI may throttle this tick without calling draw, so leave the request
        // latched until a draw actually reaches the renderer.
        let force_render = state.redraw_requested;
        let require_presentation = state.presentation.requires_presentation();
        drop(state);

        let mut callbacks = self.callbacks.borrow_mut();
        let Some(request_frame_callback) = callbacks.request_frame.as_mut() else {
            self.frame_loop.set(FrameLoop::Parked);
            return;
        };
        request_frame_callback(RequestFrameOptions {
            force_render,
            require_presentation,
            signal_at,
            signal_source,
            target_presented_at: None,
        });
        self.update_ime_enabled();
        drop(callbacks);

        self.complete_frame();
    }

    fn complete_frame(&self) {
        let state = self.state.borrow();

        let frame_loop = self.frame_loop.get();
        if frame_loop == FrameLoop::AwaitingCallback {
            return;
        }

        if state.presentation.requires_presentation() {
            // Before the first present, or when throttling skipped draw, a
            // callback may never arrive. Otherwise let the compositor pace
            // retries so an occluded window does not keep polling.
            if frame_loop == FrameLoop::PresentationFailed
                && state.presentation == PresentationState::RetryAfterPresent
            {
                self.frame_callbacks
                    .borrow_mut()
                    .pending
                    .get_or_insert_with(|| {
                        state.surface.frame(&state.globals.qh, state.surface.id())
                    });
                state.surface.commit();
                self.frame_loop.set(FrameLoop::AwaitingCallback);
                return;
            }

            self.frame_loop.set(FrameLoop::RetryScheduled);
            let surface_id = state.surface.id();
            let client = state.client.clone();
            drop(state);
            client.schedule_frame_retry(&surface_id);
            return;
        }

        if frame_loop == FrameLoop::RescheduleRequested || state.redraw_requested {
            self.frame_loop.set(FrameLoop::RetryScheduled);
            let surface_id = state.surface.id();
            let client = state.client.clone();
            drop(state);
            client.schedule_frame_retry(&surface_id);
            return;
        }

        self.frame_loop.set(FrameLoop::Parked);
    }

    pub fn frame_callback_fired(
        &self,
        callback: &wl_callback::WlCallback,
        signal_at: Option<Instant>,
    ) {
        // Another wl_surface commit may have carried this callback while a retry
        // timer owned the render-loop wakeup.
        if self.frame_callbacks.borrow_mut().done(callback)
            && self.frame_loop.get() == FrameLoop::AwaitingCallback
        {
            self.frame(signal_at, FrameRequestSource::NativeCallback);
        }
    }

    fn requested_frame_timeout(&self) -> Option<Duration> {
        let Ok(state) = self.state.try_borrow() else {
            return Some(FRAME_CALLBACK_TIMEOUT);
        };
        state.frame_timeout()
    }

    fn arm_frame_timeout(&self) {
        let Some(host) = self.native_views.host() else {
            return;
        };
        let Some(timeout) = self.requested_frame_timeout() else {
            return;
        };
        let Some((delay, timer)) = self
            .frame_callbacks
            .borrow_mut()
            .demand(Instant::now(), timeout)
        else {
            return;
        };
        let callbacks = Rc::downgrade(&self.frame_callbacks);
        let ping = self.frame_ping.clone();
        host.post_task(
            delay,
            Box::new(move || {
                if let Some(callbacks) = callbacks.upgrade()
                    && callbacks.borrow().should_wake(&timer)
                {
                    ping.ping();
                }
            }),
        );
    }

    pub fn scheduled_frame_fired(&self) {
        if self.frame_loop.get() == FrameLoop::AwaitingCallback
            && self.frame_callbacks.borrow().requested.is_some()
        {
            let state = self.state.borrow();
            let timeout = state.frame_timeout();
            drop(state);
            if self
                .frame_callbacks
                .borrow_mut()
                .recover(Instant::now(), timeout)
            {
                self.frame_loop.set(FrameLoop::Scheduled);
            } else if timeout.is_some() {
                self.arm_frame_timeout();
            }
        }
        if self.frame_loop.get() == FrameLoop::Scheduled {
            // Stamped when the frame turn starts rather than when it was
            // scheduled, as display-driven signals are on other platforms:
            // input dispatched before then isn't the frame's work. The wait
            // from the first invalidation is journaled as the pending frame.
            self.frame(
                PlatformFrameSignal::capture(Instant::now),
                FrameRequestSource::LocalSchedule,
            );
        }
    }

    pub fn retry_timer_fired(&self, signal_at: Instant) {
        if self.frame_loop.get() == FrameLoop::RetryScheduled {
            self.frame(
                PlatformFrameSignal::capture(|| signal_at),
                FrameRequestSource::LocalSchedule,
            );
        }
    }

    pub fn is_configured(&self) -> bool {
        self.frame_loop.get() != FrameLoop::Unconfigured
    }

    pub fn schedule_frame(&self) {
        match self.frame_loop.get() {
            FrameLoop::Parked => {
                self.frame_loop.set(FrameLoop::Scheduled);
                self.frame_ping.ping();
            }
            FrameLoop::Ticking => {
                self.frame_loop.set(FrameLoop::RescheduleRequested);
            }
            FrameLoop::AwaitingCallback => self.arm_frame_timeout(),
            _ => {}
        }
    }

    pub(crate) fn request_redraw(&self) {
        self.state.borrow_mut().redraw_requested = true;
        self.schedule_frame();
    }

    pub(crate) fn update_ime_enabled(&self) {
        let mut state = self.state.borrow_mut();
        let active = state.active;
        let client = state.client.clone();
        if !crate::linux::should_sync_ime_for_window(
            active,
            self.native_keyboard(),
            client.ime_waiting_for_host_release(),
            client.text_input_entered(),
        ) {
            return;
        }
        let ime_enabled = if let Some(mut input_handler) = state.input_handler.take() {
            drop(state);
            let accepts_text_input = input_handler.query_accepts_text_input();
            self.state.borrow_mut().input_handler = Some(input_handler);
            accepts_text_input
        } else {
            drop(state);
            false
        };
        if Some(ime_enabled) == client.ime_enabled() {
            return;
        }

        if ime_enabled {
            client.enable_ime();
        } else {
            client.disable_ime();
        }
    }

    pub fn handle_xdg_surface_event(&self, event: xdg_surface::Event) {
        if let xdg_surface::Event::Configure { serial } = event {
            {
                let mut state = self.state.borrow_mut();
                if let Some(window_controls) = state.in_progress_window_controls.take() {
                    state.window_controls = window_controls;

                    drop(state);
                    let mut callbacks = self.callbacks.borrow_mut();
                    if let Some(appearance_changed) = callbacks.appearance_changed.as_mut() {
                        appearance_changed();
                    }
                }
            }
            {
                let mut state = self.state.borrow_mut();

                if let Some(mut configure) = state.in_progress_configure.take() {
                    let got_unmaximized = state.maximized && !configure.maximized;
                    let fullscreen_changed = state.fullscreen != configure.fullscreen;
                    let mode_changed = fullscreen_changed || state.maximized != configure.maximized;
                    state.fullscreen = configure.fullscreen;
                    state.maximized = configure.maximized;
                    state.tiling = configure.tiling;
                    let visibility_changed = state.visibility != configure.visibility;
                    state.visibility = configure.visibility;
                    // Limit interactive resizes to once per vblank
                    state.interactive_resize = configure.resizing;
                    let throttled = configure.resizing && state.resize_throttle;
                    if throttled {
                        state.surface_state.ack_configure(serial);
                    } else {
                        if configure.resizing {
                            state.resize_throttle = true;
                        }
                        if !configure.fullscreen && !configure.maximized {
                            configure.size = if got_unmaximized {
                                Some(state.window_bounds.size)
                            } else {
                                compute_outer_size(state.inset(), configure.size, state.tiling)
                            };
                            if let Some(size) = configure.size {
                                state.window_bounds = Bounds {
                                    origin: Point::default(),
                                    size,
                                };
                            }
                        }
                    }
                    let resized = configure.size.is_some_and(|size| size != state.bounds.size);
                    drop(state);
                    if visibility_changed {
                        self.report_visibility(configure.visibility);
                    }
                    if !throttled && let Some(size) = configure.size {
                        self.resize(size);
                    }
                    if fullscreen_changed {
                        self.notify_resize();
                    }
                    if throttled {
                        return;
                    }
                    // Same-size mode changes skip the resize callback, so report them as a move.
                    if mode_changed && !resized && !fullscreen_changed {
                        let callback = self.callbacks.borrow_mut().moved.take();
                        if let Some(mut fun) = callback {
                            fun();
                            self.callbacks.borrow_mut().moved = Some(fun);
                        }
                    }
                }
            }
            let state = self.state.borrow_mut();
            state.surface_state.ack_configure(serial);

            let window_geometry = inset_by_tiling(
                state.bounds.map_origin(|_| px(0.0)),
                state.inset(),
                state.tiling,
            )
            .map(|v| f32::from(v) as i32)
            .map_size(|v| if v <= 0 { 1 } else { v });

            self.native_views.stage_parent_geometry();
            state.surface_state.set_geometry(
                window_geometry.origin.x,
                window_geometry.origin.y,
                window_geometry.size.width,
                window_geometry.size.height,
            );

            let initial_configure = self.frame_loop.get() == FrameLoop::Unconfigured;
            update_window(state);
            if initial_configure {
                self.frame(None, FrameRequestSource::NativeCallback);
            } else {
                self.request_redraw();
            }
        }
    }

    pub fn handle_toplevel_decoration_event(&self, event: zxdg_toplevel_decoration_v1::Event) {
        if let zxdg_toplevel_decoration_v1::Event::Configure { mode } = event {
            match mode {
                WEnum::Value(zxdg_toplevel_decoration_v1::Mode::ServerSide) => {
                    self.state.borrow_mut().decorations = WindowDecorations::Server;
                    let callback = self.callbacks.borrow_mut().appearance_changed.take();
                    if let Some(mut fun) = callback {
                        fun();
                        self.callbacks.borrow_mut().appearance_changed = Some(fun);
                    }
                }
                WEnum::Value(zxdg_toplevel_decoration_v1::Mode::ClientSide) => {
                    self.state.borrow_mut().decorations = WindowDecorations::Client;
                    // Update background to be transparent
                    let callback = self.callbacks.borrow_mut().appearance_changed.take();
                    if let Some(mut fun) = callback {
                        fun();
                        self.callbacks.borrow_mut().appearance_changed = Some(fun);
                    }
                }
                WEnum::Value(_) => {
                    log::warn!("Unknown decoration mode");
                    return;
                }
                WEnum::Unknown(v) => {
                    log::warn!("Unknown decoration mode: {}", v);
                    return;
                }
            }
            update_window(self.state.borrow_mut());
            self.request_redraw();
        }
    }

    pub fn handle_fractional_scale_event(&self, event: wp_fractional_scale_v1::Event) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            self.rescale(scale as f32 / 120.0);
            self.request_redraw();
        }
    }

    pub fn handle_toplevel_event(&self, event: xdg_toplevel::Event) -> bool {
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                let size = if width == 0 || height == 0 {
                    None
                } else {
                    Some(size(px(width as f32), px(height as f32)))
                };

                let states = extract_states::<xdg_toplevel::State>(&states);

                let mut tiling = Tiling::default();
                let mut fullscreen = false;
                let mut maximized = false;
                let mut resizing = false;
                let mut visibility = WindowVisibility::Visible;

                for state in states {
                    match state {
                        xdg_toplevel::State::Maximized => {
                            maximized = true;
                        }
                        xdg_toplevel::State::Fullscreen => {
                            fullscreen = true;
                        }
                        xdg_toplevel::State::Resizing => resizing = true,
                        xdg_toplevel::State::Suspended => visibility = WindowVisibility::Hidden,
                        xdg_toplevel::State::TiledTop => {
                            tiling.top = true;
                        }
                        xdg_toplevel::State::TiledLeft => {
                            tiling.left = true;
                        }
                        xdg_toplevel::State::TiledRight => {
                            tiling.right = true;
                        }
                        xdg_toplevel::State::TiledBottom => {
                            tiling.bottom = true;
                        }
                        _ => {
                            // noop
                        }
                    }
                }

                if fullscreen || maximized {
                    tiling = Tiling::tiled();
                }

                let mut state = self.state.borrow_mut();
                state.in_progress_configure = Some(InProgressConfigure {
                    size,
                    fullscreen,
                    maximized,
                    resizing,
                    visibility,
                    tiling,
                });

                false
            }
            xdg_toplevel::Event::Close => {
                let mut cb = self.callbacks.borrow_mut();
                if let Some(mut should_close) = cb.should_close.take() {
                    let result = (should_close)();
                    cb.should_close = Some(should_close);
                    if result {
                        drop(cb);
                        self.close();
                    }
                    result
                } else {
                    true
                }
            }
            xdg_toplevel::Event::WmCapabilities { capabilities } => {
                let mut window_controls = WindowControls {
                    maximize: false,
                    minimize: false,
                    fullscreen: false,
                    window_menu: false,
                };

                let states = extract_states::<xdg_toplevel::WmCapabilities>(&capabilities);

                for state in states {
                    match state {
                        xdg_toplevel::WmCapabilities::Maximize => {
                            window_controls.maximize = true;
                        }
                        xdg_toplevel::WmCapabilities::Minimize => {
                            window_controls.minimize = true;
                        }
                        xdg_toplevel::WmCapabilities::Fullscreen => {
                            window_controls.fullscreen = true;
                        }
                        xdg_toplevel::WmCapabilities::WindowMenu => {
                            window_controls.window_menu = true;
                        }
                        _ => {}
                    }
                }

                let mut state = self.state.borrow_mut();
                state.in_progress_window_controls = Some(window_controls);
                false
            }
            _ => false,
        }
    }

    pub fn handle_layersurface_event(&self, event: zwlr_layer_surface_v1::Event) -> bool {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                width,
                height,
                serial,
            } => {
                let size = if width == 0 || height == 0 {
                    None
                } else {
                    Some(size(px(width as f32), px(height as f32)))
                };

                let mut state = self.state.borrow_mut();
                state.in_progress_configure = Some(InProgressConfigure {
                    size,
                    fullscreen: false,
                    maximized: false,
                    resizing: false,
                    visibility: WindowVisibility::Visible,
                    tiling: Tiling::default(),
                });
                drop(state);

                // just do the same thing we'd do as an xdg_surface
                self.handle_xdg_surface_event(xdg_surface::Event::Configure { serial });

                false
            }
            zwlr_layer_surface_v1::Event::Closed => {
                // unlike xdg, we don't have a choice here: the surface is closing.
                true
            }
            _ => false,
        }
    }

    // Returns `true` if the popup should be closed.
    pub fn handle_popup_event(&self, event: xdg_popup::Event) -> bool {
        match event {
            // Only the size is needed, the position is the compositor's. The following
            // xdg_surface.configure applies the change.
            xdg_popup::Event::Configure { width, height, .. } => {
                let size = if width <= 0 || height <= 0 {
                    None
                } else {
                    Some(size(px(width as f32), px(height as f32)))
                };

                self.state.borrow_mut().in_progress_configure = Some(InProgressConfigure {
                    size,
                    fullscreen: false,
                    maximized: false,
                    resizing: false,
                    visibility: WindowVisibility::Visible,
                    tiling: Tiling::default(),
                });

                false
            }
            xdg_popup::Event::PopupDone => true,
            // Precedes the reposition's Configure, which does the work. The token is not needed.
            xdg_popup::Event::Repositioned { .. } => false,
            _ => false,
        }
    }

    #[allow(clippy::mutable_key_type)]
    pub fn handle_surface_event(
        &self,
        event: wl_surface::Event,
        outputs: HashMap<ObjectId, Output>,
    ) {
        let mut state = self.state.borrow_mut();

        match event {
            wl_surface::Event::Enter { output } => {
                let id = output.id();

                let Some(output) = outputs.get(&id) else {
                    return;
                };

                state.outputs.insert(id, output.clone());

                let previous_display = state.display.as_ref().map(|(id, _)| id.clone());
                let scale = state.primary_output_scale();
                let display_changed =
                    state.display.as_ref().map(|(id, _)| id) != previous_display.as_ref();
                state.update_subpixel_layout();

                // We use `PreferredBufferScale` instead to set the scale if it's available
                if state.surface.version() < wl_surface::EVT_PREFERRED_BUFFER_SCALE_SINCE {
                    state.surface.set_buffer_scale(scale);
                    drop(state);
                    self.rescale(scale as f32);
                } else {
                    drop(state);
                }
                if display_changed {
                    self.report_display_changed();
                }
                self.request_redraw();
            }
            wl_surface::Event::Leave { output } => {
                state.outputs.remove(&output.id());

                let previous_display = state.display.as_ref().map(|(id, _)| id.clone());
                let scale = state.primary_output_scale();
                let display_changed =
                    state.display.as_ref().map(|(id, _)| id) != previous_display.as_ref();
                state.update_subpixel_layout();

                // We use `PreferredBufferScale` instead to set the scale if it's available
                if state.surface.version() < wl_surface::EVT_PREFERRED_BUFFER_SCALE_SINCE {
                    state.surface.set_buffer_scale(scale);
                    drop(state);
                    self.rescale(scale as f32);
                } else {
                    drop(state);
                }
                if display_changed {
                    self.report_display_changed();
                }
                self.request_redraw();
            }
            wl_surface::Event::PreferredBufferScale { factor } => {
                // We use `WpFractionalScale` instead to set the scale if it's available
                if state.globals.fractional_scale_manager.is_none() {
                    state.surface.set_buffer_scale(factor);
                    drop(state);
                    self.rescale(factor as f32);
                    self.request_redraw();
                }
            }
            _ => {}
        }
    }

    pub fn handle_ime(&self, ime: ImeInput) {
        if self.is_blocked() {
            return;
        }
        let mut state = self.state.borrow_mut();
        if let Some(mut input_handler) = state.input_handler.take() {
            drop(state);
            match ime {
                ImeInput::InsertText(text) => {
                    input_handler.replace_text_in_range(None, &text);
                }
                ImeInput::SetMarkedText(text) => {
                    input_handler.replace_and_mark_text_in_range(None, &text, None);
                }
                ImeInput::UnmarkText => {
                    input_handler.unmark_text();
                }
                ImeInput::DeleteText => {
                    if let Some(marked) = input_handler.marked_text_range() {
                        input_handler.replace_text_in_range(Some(marked), "");
                    }
                }
            }
            self.state.borrow_mut().input_handler = Some(input_handler);
        }
    }

    pub fn get_ime_area(&self) -> Option<Bounds<Pixels>> {
        let mut state = self.state.borrow_mut();
        let mut bounds: Option<Bounds<Pixels>> = None;
        if let Some(mut input_handler) = state.input_handler.take() {
            drop(state);
            bounds = input_handler.ime_candidate_bounds();
            self.state.borrow_mut().input_handler = Some(input_handler);
        }
        bounds
    }

    pub fn set_size_and_scale(&self, size: Option<Size<Pixels>>, scale: Option<f32>) {
        let (size, scale) = {
            let mut state = self.state.borrow_mut();
            if size.is_none_or(|size| size == state.bounds.size)
                && scale.is_none_or(|scale| scale == state.scale)
            {
                return;
            }
            self.native_views.stage_parent_geometry();
            if let Some(size) = size {
                state.bounds.size = size;
            }
            if let Some(scale) = scale {
                state.scale = scale;
            }
            let device_bounds = state.bounds.to_device_pixels(state.scale);
            if let Some(renderer) = &mut state.renderer {
                renderer.update_drawable_size(device_bounds.size);
            }
            crate::fast::composition::wayland::Composition::resize(
                &state.fast_composition,
                device_bounds.size,
                state.scale,
            );
            (state.bounds.size, state.scale)
        };

        let callback = self.callbacks.borrow_mut().resize.take();
        if let Some(mut fun) = callback {
            fun(size, scale);
            self.callbacks.borrow_mut().resize = Some(fun);
        }

        let state = self.state.borrow_mut();
        if let Some(viewport) = &state.viewport {
            crate::fast::wayland_viewport::set_destination(viewport, size);
        }
        update_window(state);
    }

    fn notify_resize(&self) {
        let (size, scale) = {
            let state = self.state.borrow();
            (state.bounds.size, state.scale)
        };
        let callback = self.callbacks.borrow_mut().resize.take();
        if let Some(mut fun) = callback {
            fun(size, scale);
            self.callbacks.borrow_mut().resize = Some(fun);
        }
    }

    pub fn resize(&self, size: Size<Pixels>) {
        self.set_size_and_scale(Some(size), None);
    }

    pub fn rescale(&self, scale: f32) {
        self.set_size_and_scale(None, Some(scale));
    }

    pub fn close(&self) {
        let state = self.state.borrow();
        // Closing is deferred to a task, which can run after the client is dropped by a switch to
        // headless mode. The client's window map, and so any child window, is gone with it.
        let client = state.client.try_get_client();
        let children = state.children.keys().cloned().collect::<Vec<_>>();
        drop(state);

        if let Some(client) = client {
            for child in children {
                let mut client_state = client.borrow_mut();
                let window = get_window(&mut client_state, &child);
                drop(client_state);

                if let Some(child) = window {
                    child.close();
                }
            }
        }
        let mut callbacks = self.callbacks.borrow_mut();
        if let Some(fun) = callbacks.close.take() {
            fun()
        }
    }

    pub(crate) fn catches_page_click(&self, position: Point<Pixels>) -> bool {
        catches_page_click(self.state.borrow().native_view_input.as_deref(), position)
    }

    pub fn handle_input(&self, input: PlatformInput) {
        if self.is_blocked() {
            return;
        }
        let callback = self.callbacks.borrow_mut().input.take();
        if let Some(mut fun) = callback {
            let result = fun(input.clone());
            self.callbacks.borrow_mut().input = Some(fun);
            if !result.propagate {
                return;
            }
        }
        if let PlatformInput::KeyDown(event) = input
            && event.keystroke.modifiers.is_subset_of(&Modifiers::shift())
            && let Some(key_char) = &event.keystroke.key_char
        {
            let mut state = self.state.borrow_mut();
            if let Some(mut input_handler) = state.input_handler.take() {
                drop(state);
                input_handler.replace_text_in_range(None, key_char);
                self.state.borrow_mut().input_handler = Some(input_handler);
            }
        }
    }

    pub fn set_focused(&self, focus: bool) {
        crate::fast::popup_host::wayland::activated(self, focus);
        self.state.borrow_mut().active = focus;
        if focus && self.frame_callbacks.borrow().requested.is_some() {
            self.arm_frame_timeout();
        }
        let callback = self.callbacks.borrow_mut().active_status_change.take();
        if let Some(mut fun) = callback {
            fun(focus);
            self.callbacks.borrow_mut().active_status_change = Some(fun);
        }
        if let Some(adapter) = self.state.borrow_mut().accesskit_adapter.as_mut() {
            adapter.update_window_focus_state(focus);
        }
        if focus {
            self.update_ime_enabled();
        }
    }

    pub fn set_hovered(&self, focus: bool) {
        let callback = self.callbacks.borrow_mut().hover_status_change.take();
        if let Some(mut fun) = callback {
            fun(focus);
            self.callbacks.borrow_mut().hover_status_change = Some(fun);
        }
    }

    fn report_display_changed(&self) {
        let callback = self.callbacks.borrow_mut().display_changed.take();
        if let Some(mut callback) = callback {
            callback();
            self.callbacks.borrow_mut().display_changed = Some(callback);
        }
    }

    /// Updates the window's copy of an output it is on after the compositor
    /// changes the output's properties, such as its mode.
    pub fn handle_output_changed(&self, id: &ObjectId, output: &Output) {
        let mut state = self.state.borrow_mut();
        let Some(entered) = state.outputs.get_mut(id) else {
            return;
        };
        *entered = output.clone();
        if let Some((display_id, display)) = &mut state.display
            && display_id == id
        {
            *display = output.clone();
        }
    }

    fn report_visibility(&self, visibility: WindowVisibility) {
        let callback = self.callbacks.borrow_mut().visibility_change.take();
        if let Some(mut callback) = callback {
            callback(visibility);
            self.callbacks.borrow_mut().visibility_change = Some(callback);
        }
    }

    pub fn set_appearance(&mut self, appearance: WindowAppearance) {
        self.state.borrow_mut().appearance = appearance;

        let callback = self.callbacks.borrow_mut().appearance_changed.take();
        if let Some(mut fun) = callback {
            fun();
            self.callbacks.borrow_mut().appearance_changed = Some(fun);
        }
    }

    pub fn set_button_layout(&self) {
        let callback = self.callbacks.borrow_mut().button_layout_changed.take();
        if let Some(mut fun) = callback {
            fun();
            self.callbacks.borrow_mut().button_layout_changed = Some(fun);
        }
    }

    pub fn primary_output_scale(&self) -> i32 {
        self.state.borrow_mut().primary_output_scale()
    }
}

fn extract_states<'a, S: TryFrom<u32> + 'a>(states: &'a [u8]) -> impl Iterator<Item = S> + 'a
where
    <S as TryFrom<u32>>::Error: 'a,
{
    states
        .chunks_exact(4)
        .flat_map(TryInto::<[u8; 4]>::try_into)
        .map(u32::from_ne_bytes)
        .flat_map(S::try_from)
}

impl rwh::HasWindowHandle for WaylandWindow {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        let surface = self.0.surface().id().as_ptr() as *mut libc::c_void;
        let c_ptr = NonNull::new(surface).ok_or(rwh::HandleError::Unavailable)?;
        let handle = rwh::WaylandWindowHandle::new(c_ptr);
        let raw_handle = rwh::RawWindowHandle::Wayland(handle);
        Ok(unsafe { rwh::WindowHandle::borrow_raw(raw_handle) })
    }
}

impl rwh::HasDisplayHandle for WaylandWindow {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        let display = self
            .0
            .surface()
            .backend()
            .upgrade()
            .ok_or(rwh::HandleError::Unavailable)?
            .display_ptr() as *mut libc::c_void;

        let c_ptr = NonNull::new(display).ok_or(rwh::HandleError::Unavailable)?;
        let handle = rwh::WaylandDisplayHandle::new(c_ptr);
        let raw_handle = rwh::RawDisplayHandle::Wayland(handle);
        Ok(unsafe { rwh::DisplayHandle::borrow_raw(raw_handle) })
    }
}

impl PlatformWindow for WaylandWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.borrow().bounds
    }

    fn is_maximized(&self) -> bool {
        self.borrow().maximized
    }

    fn window_bounds(&self) -> WindowBounds {
        let state = self.borrow();
        if state.fullscreen {
            WindowBounds::Fullscreen(state.window_bounds)
        } else if state.maximized {
            WindowBounds::Maximized(state.window_bounds)
        } else {
            drop(state);
            WindowBounds::Windowed(self.bounds())
        }
    }

    fn inner_window_bounds(&self) -> WindowBounds {
        let state = self.borrow();
        if state.fullscreen {
            WindowBounds::Fullscreen(state.window_bounds)
        } else if state.maximized {
            WindowBounds::Maximized(state.window_bounds)
        } else {
            let inset = state.inset();
            drop(state);
            WindowBounds::Windowed(self.bounds().inset(inset))
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        self.borrow().bounds.size
    }

    fn resize(&mut self, size: Size<Pixels>) {
        let state = self.borrow();
        let state_ptr = self.0.clone();

        // A popup's placement is the compositor's, so a resize re-runs the positioner and the
        // configure reply drives the buffer resize. Before the first configure the popup is
        // unmapped and cannot reposition, but the initial positioner already carries the size.
        if matches!(state.surface_state, WaylandSurfaceState::Popup(_)) {
            if self.0.is_configured() {
                let parent_geometry = state
                    .parent
                    .as_ref()
                    .map(|parent| parent.window_geometry())
                    .unwrap_or_default();
                state
                    .surface_state
                    .reposition_popup(&state.globals, size, parent_geometry);
            }
            return;
        }

        // Keep window geometry consistent with configure handling. On Wayland, window geometry is
        // surface-local: resizing should not attempt to translate the window; the compositor
        // controls placement. We also account for client-side decoration insets and tiling.
        let window_geometry = inset_by_tiling(
            Bounds {
                origin: Point::default(),
                size,
            },
            state.inset(),
            state.tiling,
        )
        .map(|v| f32::from(v) as i32)
        .map_size(|v| if v <= 0 { 1 } else { v });

        if size != state.bounds.size || state.redraw_requested {
            self.0.native_views.stage_parent_geometry();
        }
        state.surface_state.set_geometry(
            window_geometry.origin.x,
            window_geometry.origin.y,
            window_geometry.size.width,
            window_geometry.size.height,
        );

        state
            .globals
            .executor
            .spawn(async move { state_ptr.resize(size) })
            .detach();
    }

    fn scale_factor(&self) -> f32 {
        self.borrow().scale
    }

    fn appearance(&self) -> WindowAppearance {
        self.borrow().appearance
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        let state = self.borrow();
        // The compositor only names the window's output after mapping it. With
        // one output the window can only be there, so don't wait for `enter`.
        let (id, display) = state
            .display
            .clone()
            .or_else(|| state.client.sole_output())?;
        Some(Rc::new(WaylandDisplay {
            id,
            name: display.name.clone(),
            bounds: display.bounds.to_pixels(state.scale),
            refresh_interval: display.refresh_interval,
        }))
    }

    fn mouse_position(&self) -> Point<Pixels> {
        self.borrow()
            .client
            .get_client()
            .borrow()
            .mouse_location
            .unwrap_or_default()
    }

    fn modifiers(&self) -> Modifiers {
        self.borrow().client.get_client().borrow().modifiers
    }

    fn capslock(&self) -> Capslock {
        self.borrow().client.get_client().borrow().capslock
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.borrow_mut().input_handler = Some(input_handler);
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.borrow_mut().input_handler.take()
    }

    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<Receiver<usize>> {
        None
    }

    fn activate(&self) {
        self.0.follow_floating_parent();
        let state = self.borrow();
        if let (Some(activation), Some(app_id)) = (&state.globals.activation, state.app_id.clone())
        {
            let token = activation.get_activation_token(
                &state.globals.qh,
                PendingActivation::Window(state.surface.id()),
            );
            token.set_app_id(truncate_wayland_wire_string(&app_id));
            // Without a recent press the compositor won't grant focus, but still request a
            // token: KWin and Mutter mark the window as demanding attention and end their
            // launch feedback once the token is passed to `activate`.
            if let Some(context) = state.client.activation_context() {
                if let Some(seat) = state.globals.seat.get() {
                    token.set_serial(context.serial.as_raw(), &seat);
                }
                token.set_surface(&context.requesting_surface);
            } else {
                token.set_surface(&state.surface);
            }
            token.commit();
        }
    }

    fn activate_with_token(&self, token: &str) {
        let state = self.borrow();
        super::client::activate_surface(
            state.globals.activation.as_ref(),
            token.to_owned(),
            &state.surface,
        );
    }

    fn request_attention(&self) {}

    fn is_active(&self) -> bool {
        self.borrow().active
    }

    fn visibility(&self) -> WindowVisibility {
        self.borrow().visibility
    }

    fn is_hovered(&self) -> bool {
        self.borrow().hovered
    }

    fn set_title(&mut self, title: &str) {
        if let Some(toplevel) = self.borrow().surface_state.toplevel() {
            toplevel.set_title(truncate_wayland_wire_string(title));
        }
    }

    fn set_app_id(&mut self, app_id: &str) {
        let mut state = self.borrow_mut();
        if let Some(toplevel) = state.surface_state.toplevel() {
            toplevel.set_app_id(truncate_wayland_wire_string(app_id));
        }
        state.app_id = Some(app_id.to_owned());
    }

    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        let mut state = self.borrow_mut();
        if state.background_appearance == background_appearance {
            return;
        }
        state.background_appearance = background_appearance;
        update_window(state);
        self.0.request_redraw();
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.borrow().background_appearance
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        let client = self.borrow().client.get_client();
        let state = client.borrow();
        state
            .gpu_context
            .borrow()
            .as_ref()
            .is_some_and(|ctx| ctx.supports_dual_source_blending())
    }

    fn minimize(&self) {
        if let Some(toplevel) = self.borrow().surface_state.toplevel() {
            toplevel.set_minimized();
        }
    }

    fn titlebar_double_click(&self, is_resizable: bool, _is_minimizable: bool) {
        if double_click_zooms(is_resizable, self.is_fullscreen()) {
            self.zoom();
        }
    }

    fn zoom(&self) {
        let state = self.borrow();
        if let Some(toplevel) = state.surface_state.toplevel() {
            if !state.maximized {
                toplevel.set_maximized();
            } else {
                toplevel.unset_maximized();
            }
        }
    }

    fn toggle_fullscreen(&self) {
        let state = self.borrow();
        if let Some(toplevel) = state.surface_state.toplevel() {
            if !state.fullscreen {
                toplevel.set_fullscreen(None);
            } else {
                toplevel.unset_fullscreen();
            }
        }
    }

    fn is_fullscreen(&self) -> bool {
        self.borrow().fullscreen
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.callbacks.borrow_mut().request_frame = Some(callback);
    }

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> gpui::DispatchEventResult>) {
        self.0.callbacks.borrow_mut().input = Some(callback);
    }

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.callbacks.borrow_mut().active_status_change = Some(callback);
    }

    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.0.callbacks.borrow_mut().visibility_change = Some(callback);
    }

    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.callbacks.borrow_mut().hover_status_change = Some(callback);
    }

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.callbacks.borrow_mut().resize = Some(callback);
    }

    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.0.callbacks.borrow_mut().moved = Some(callback);
    }

    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.callbacks.borrow_mut().display_changed = Some(callback);
    }

    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.callbacks.borrow_mut().should_close = Some(callback);
    }

    unsafe fn attach_native_view(
        &self,
        id: gpui::NativeViewId,
        view: NonNull<c_void>,
    ) -> Option<Box<dyn std::any::Any>> {
        self.0.native_views.attach(id, view)
    }

    fn set_focused_native_view(&self, id: Option<gpui::NativeViewId>) {
        self.0.set_focused_native_view(id);
    }

    fn native_view_frame_shown(&self, id: gpui::NativeViewId) -> Option<bool> {
        self.0.native_views.frame_shown(id)
    }

    fn native_view_placements_shown(&self) -> bool {
        self.0.native_views.placements_shown()
    }

    fn on_key_down_before_native_view(&self, callback: Box<dyn FnMut(gpui::KeyDownEvent) -> bool>) {
        self.0.callbacks.borrow_mut().key_down_before_native_view = Some(callback);
    }

    fn on_native_view_focused(&self, callback: Box<dyn FnMut(gpui::NativeViewId)>) {
        self.0.native_views.set_focused_callback(callback);
    }

    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.0.callbacks.borrow_mut().close = Some(callback);
    }

    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
    }

    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.callbacks.borrow_mut().appearance_changed = Some(callback);
    }

    fn on_button_layout_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.callbacks.borrow_mut().button_layout_changed = Some(callback);
    }

    fn draw(&self, scene: &Scene) -> bool {
        let hosts_native_views = self.0.native_views.has_views();
        if self.borrow().hosts_native_views != hosts_native_views {
            let mut state = self.borrow_mut();
            state.hosts_native_views = hosts_native_views;
            update_window(state);
        }
        let mut state = self.borrow_mut();
        let state = &mut *state;
        let window_area = inset_by_tiling(
            state.bounds.map_origin(|_| px(0.0)),
            state.inset(),
            state.tiling,
        );
        let window_area = native_window_area(window_area, state.client_corner_radii);
        let Some(renderer) = &mut state.renderer else {
            return false;
        };

        if renderer.device_lost() {
            let raw_window = RawWindow {
                window: state.surface.id().as_ptr().cast::<std::ffi::c_void>(),
                display: state
                    .surface
                    .backend()
                    .upgrade()
                    .unwrap()
                    .display_ptr()
                    .cast::<std::ffi::c_void>(),
            };
            match renderer.recover(&raw_window) {
                Ok(()) => {
                    self.0.frame_callbacks.borrow_mut().forget();
                    crate::fast::composition::wayland::Composition::renderers_lost(
                        &state.fast_composition,
                    );
                }
                Err(err) => {
                    log::warn!("GPU recovery failed, will retry on next frame: {err}");
                }
            }

            state.redraw_requested = true;
            return false;
        }

        let native_views = &self.0.native_views;
        native_views.set_scale(state.scale);
        native_views.set_window_area(window_area);
        native_views.set_synchronized(state.interactive_resize);
        if !state.interactive_resize
            && native_views
                .hold_for_resize(scene, Instant::now())
                .is_some()
        {
            state.presentation = state.presentation.failed();
            self.0.frame_loop.set(FrameLoop::RescheduleRequested);
            return false;
        }
        // Surface state changed during this GPUI tick is included in this presentation.
        state.redraw_requested = false;
        self.0
            .frame_callbacks
            .borrow_mut()
            .pending
            .get_or_insert_with(|| state.surface.frame(&state.globals.qh, state.surface.id()));
        let scale = state.scale;
        let surface = &state.surface;
        let globals = &state.globals;
        let staged_input = &mut state.staged_native_view_input;
        let applied_input = &mut state.native_view_input;
        let drew = present_frame(
            &mut *renderer,
            |renderer| renderer.acquire_frame(),
            |renderer, frame| {
                let shown = native_views.shown(scene);
                renderer.set_native_view_holes(
                    hosts_native_views.then_some(gpui_wgpu::NativeViewHoles { scale, shown }),
                );
                renderer.render_acquired(frame, scene)
            },
            |_| {
                native_views.place(scene);
                if let Some(steps) = staged_input.take() {
                    apply_input_region(surface, &globals.compositor, &globals.qh, steps.as_deref());
                    *applied_input = steps;
                }
            },
            |renderer, frame| renderer.present_rendered(frame),
            || native_views.after_commit(),
        );
        if renderer.device_lost() {
            state.redraw_requested = true;
            self.0.frame_loop.set(FrameLoop::RescheduleRequested);
            return false;
        }
        if drew {
            state.presentation = PresentationState::Presented;
            self.0.frame_loop.set(FrameLoop::AwaitingCallback);
        } else {
            state.presentation = state.presentation.failed();
            self.0.frame_loop.set(FrameLoop::PresentationFailed);
        }

        if renderer.needs_redraw() {
            state.redraw_requested = true;
        }
        drew
    }

    fn draw_composed(&self, scene: gpui::ComposedScene<'_>) -> bool {
        crate::fast::composition::wayland::draw_composed(self, scene)
    }

    fn enable_window_composition(&self) -> anyhow::Result<()> {
        crate::fast::composition::wayland::enable_window_composition(self)
    }

    fn create_native_surface(&self) -> anyhow::Result<Rc<dyn gpui::PlatformSurfaceAttachment>> {
        crate::fast::composition::wayland::create_native_surface(self)
    }

    fn set_composition_order(
        &self,
        fast_surfaces: &[gpui::PlatformCompositionSurface],
    ) -> anyhow::Result<()> {
        crate::fast::composition::wayland::set_composition_order(self, fast_surfaces)
    }

    fn popup_host(&self) -> Option<&dyn gpui::PlatformPopupHost> {
        Some(self)
    }

    fn schedule_frame(&self) {
        self.0.schedule_frame();
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.borrow()
            .renderer
            .as_ref()
            .expect("the renderer is only taken when the window is dropped")
            .sprite_atlas()
            .clone()
    }

    fn show_window_menu(&self, position: Point<Pixels>) {
        let state = self.borrow();
        let serial = state.client.get_serial(SerialKind::MousePress);
        if let (Some(toplevel), Some(seat)) =
            (state.surface_state.toplevel(), state.globals.seat.get())
        {
            toplevel.show_window_menu(
                &seat,
                serial.as_raw(),
                f32::from(position.x) as i32,
                f32::from(position.y) as i32,
            );
        }
    }

    fn start_window_move(&self) {
        let client = self.borrow().client.clone();
        if let WindowMoveStart::Now(press) = client.window_move_start() {
            self.0.begin_window_move(press);
        }
    }

    fn start_held_window_move(&self) {
        let client = self.borrow().client.clone();
        self.0.begin_window_move(client.held_window_move_press());
    }

    fn start_tab_drag(&self) -> Option<Receiver<Option<gpui::PointerTarget>>> {
        let state = self.borrow();
        state.client.start_tab_drag(&state.surface)
    }

    fn can_start_external_drag(&self) -> bool {
        self.borrow().client.can_start_external_drag()
    }

    fn start_external_drag(&self, payload: &ExternalDragPayload) -> bool {
        let state = self.borrow();
        state.client.start_external_drag(&state.surface, payload)
    }

    fn start_window_resize(&self, edge: gpui::ResizeEdge) {
        let state = self.borrow();
        if let (Some(toplevel), Some(seat)) =
            (state.surface_state.toplevel(), state.globals.seat.get())
        {
            toplevel.resize(
                &seat,
                state.client.get_serial(SerialKind::MousePress).as_raw(),
                edge.to_xdg(),
            )
        }
    }

    fn set_exclusive_zone(&self, zone: Pixels) {
        let state = self.borrow();
        if state
            .surface_state
            .set_exclusive_zone(f32::from(zone) as i32)
        {
            // Commit to apply it immediately, otherwise it only takes effect
            // on the next frame.
            state.surface.commit();
        }
    }

    fn set_exclusive_edge(&self, edge: Anchor) {
        let state = self.borrow();
        if state.surface_state.set_exclusive_edge(edge) {
            // Commit to apply it immediately, otherwise it only takes effect
            // on the next frame.
            state.surface.commit();
        }
    }

    fn set_input_region(&self, region: Option<&[Bounds<Pixels>]>) {
        let state = self.borrow();
        match region {
            // No region means the whole surface receives input.
            None => state.surface.set_input_region(None),
            // A region restricts input to its rectangles. An empty region
            // receives no input at all.
            Some(rects) => {
                let wl_region = state
                    .globals
                    .compositor
                    .create_region(&state.globals.qh, ());
                for rect in rects {
                    let rect = rect.map(|pixels| f32::from(pixels) as i32);
                    wl_region.add(
                        rect.origin.x,
                        rect.origin.y,
                        rect.size.width,
                        rect.size.height,
                    );
                }
                state.surface.set_input_region(Some(&wl_region));
                wl_region.destroy();
            }
        }

        // Commit so the new input region applies immediately. Otherwise it
        // waits for the next frame, which could be the very click we want to
        // allow passing through.
        state.surface.commit();
    }

    fn take_native_view_waits_gave_up(&self) -> u32 {
        self.0.native_views.take_resize_waits_gave_up()
    }

    fn routes_native_view_input(&self) -> bool {
        let state = self.borrow();
        self.0.native_views.has_views()
            || state.native_view_input.is_some()
            || state
                .staged_native_view_input
                .as_ref()
                .is_some_and(Option::is_some)
    }

    fn set_native_view_input(&self, steps: &[NativeViewInputStep]) {
        let mut state = self.borrow_mut();
        let steps = (!steps.is_empty()).then(|| steps.to_vec());
        let current = state
            .staged_native_view_input
            .as_ref()
            .unwrap_or(&state.native_view_input);
        if *current == steps {
            return;
        }
        state.staged_native_view_input = Some(steps);
    }

    fn window_decorations(&self) -> Decorations {
        let state = self.borrow();
        match state.decorations {
            WindowDecorations::Server => Decorations::Server,
            WindowDecorations::Client => Decorations::Client {
                tiling: state.tiling,
            },
        }
    }

    fn request_decorations(&self, decorations: WindowDecorations) {
        let mut state = self.borrow_mut();
        match state.surface_state.decoration().as_ref() {
            Some(decoration) => {
                decoration.set_mode(decorations.to_xdg());
                state.decorations = decorations;
                update_window(state);
            }
            None => {
                if matches!(decorations, WindowDecorations::Server) {
                    log::info!(
                        "Server-side decorations requested, but the Wayland server does not support them. Falling back to client-side decorations."
                    );
                }
                state.decorations = WindowDecorations::Client;
                update_window(state);
            }
        }
        self.0.request_redraw();
    }

    fn window_controls(&self) -> WindowControls {
        self.borrow().window_controls
    }

    fn set_client_inset(&self, inset: Pixels) {
        let mut state = self.borrow_mut();
        if Some(inset) != state.client_inset {
            state.client_inset = Some(inset);
            update_window(state);
            self.0.request_redraw();
        }
    }

    fn set_client_corner_radii(&self, radii: Corners<Pixels>) {
        let mut state = self.borrow_mut();
        if radii != state.client_corner_radii {
            state.client_corner_radii = radii;
            update_window(state);
            self.0.request_redraw();
        }
    }

    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        let state = self.borrow();
        if !state.active {
            return;
        }
        state.client.update_ime_position(bounds);
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.borrow().renderer.as_ref()?.gpu_specs()
    }

    fn play_system_bell(&self) {
        let state = self.borrow();
        let surface = if state.surface_state.toplevel().is_some() {
            Some(&state.surface)
        } else {
            None
        };
        if let Some(bell) = state.globals.system_bell.as_ref() {
            bell.ring(surface);
        }
    }

    fn a11y_init(&self, callbacks: gpui::A11yCallbacks) {
        let activation_handler = TrivialActivationHandler {
            callback: callbacks.activation,
        };
        let action_handler = TrivialActionHandler(callbacks.action);
        let deactivation_handler = TrivialDeactivationHandler {
            callback: callbacks.deactivation,
        };

        let adapter =
            accesskit_unix::Adapter::new(activation_handler, action_handler, deactivation_handler);

        self.borrow_mut().accesskit_adapter = Some(adapter);
    }

    fn a11y_tree_update(&self, tree_update: accesskit::TreeUpdate) {
        let mut state = self.borrow_mut();
        if let Some(adapter) = state.accesskit_adapter.as_mut() {
            adapter.update_if_active(|| tree_update);
        }
    }

    fn a11y_update_window_bounds(&self) {
        // Wayland doesn't expose window position, so this is a no-op
    }
}

struct TrivialActivationHandler {
    callback: Box<dyn Fn() -> Option<accesskit::TreeUpdate> + Send + 'static>,
}

impl accesskit::ActivationHandler for TrivialActivationHandler {
    fn request_initial_tree(&mut self) -> Option<accesskit::TreeUpdate> {
        (self.callback)()
    }
}

struct TrivialActionHandler(Box<dyn Fn(accesskit::ActionRequest) + Send + 'static>);

impl accesskit::ActionHandler for TrivialActionHandler {
    fn do_action(&mut self, request: accesskit::ActionRequest) {
        (self.0)(request);
    }
}

struct TrivialDeactivationHandler {
    callback: Box<dyn Fn() + Send + 'static>,
}

impl accesskit::DeactivationHandler for TrivialDeactivationHandler {
    fn deactivate_accessibility(&mut self) {
        (self.callback)();
    }
}

fn add_rounded_rect(
    area: Bounds<i32>,
    radii: Corners<Pixels>,
    mut add_rectangle: impl FnMut(i32, i32, i32, i32),
) {
    if area.size.width <= 0 || area.size.height <= 0 {
        return;
    }

    let clamp_radius = |radius: Pixels| {
        radius
            .to_i32()
            .max(0)
            .min(area.size.width / 2)
            .min(area.size.height / 2)
    };
    let top_left = clamp_radius(radii.top_left);
    let top_right = clamp_radius(radii.top_right);
    let bottom_left = clamp_radius(radii.bottom_left);
    let bottom_right = clamp_radius(radii.bottom_right);

    let corner_inset = |radius: i32, row: i32| {
        if row >= radius {
            return 0;
        }
        let y = f64::from(radius) - (f64::from(row) + 0.5);
        let x = (f64::from(radius).powi(2) - y * y).sqrt();
        (f64::from(radius) - x - 0.5).ceil() as i32
    };

    for (left_radius, right_radius, bottom) in [
        (top_left, top_right, false),
        (bottom_left, bottom_right, true),
    ] {
        for row in 0..left_radius.max(right_radius) {
            let left_inset = corner_inset(left_radius, row);
            let right_inset = corner_inset(right_radius, row);
            let width = area.size.width - left_inset - right_inset;
            if width <= 0 {
                continue;
            }
            let y = if bottom {
                area.origin.y + area.size.height - row - 1
            } else {
                area.origin.y + row
            };
            add_rectangle(area.origin.x + left_inset, y, width, 1);
        }
    }

    let top_height = top_left.max(top_right);
    let bottom_height = bottom_left.max(bottom_right);
    let height = area.size.height - top_height - bottom_height;
    if height > 0 {
        add_rectangle(
            area.origin.x,
            area.origin.y + top_height,
            area.size.width,
            height,
        );
    }
}

fn double_click_zooms(is_resizable: bool, is_fullscreen: bool) -> bool {
    is_resizable && !is_fullscreen
}

#[cfg(test)]
mod input_region_tests {
    use super::{covering_rect, rounded_rect};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn a_page_gives_up_only_whole_pixels_and_an_overlay_takes_every_pixel_it_touches() {
        let bounds = Bounds {
            origin: point(px(10.4), px(20.6)),
            size: size(px(99.8), px(59.5)),
        };
        assert_eq!(rounded_rect(bounds), [10, 21, 100, 59]);
        assert_eq!(covering_rect(bounds), [10, 20, 101, 61]);
    }
}

#[cfg(test)]
mod present_frame_tests {
    use super::present_frame;

    #[derive(Default)]
    struct Surface {
        staged_position: Option<i32>,
        position: i32,
        hole: i32,
        acquires: bool,
        renders: bool,
        shown: Vec<(i32, i32)>,
        reported: usize,
    }

    impl Surface {
        fn commit(&mut self, hole: Option<i32>) {
            if let Some(position) = self.staged_position.take() {
                self.position = position;
            }
            if let Some(hole) = hole {
                self.hole = hole;
            }
            self.shown.push((self.position, self.hole));
        }

        fn frame(&mut self, position: i32, acquires: bool, renders: bool) {
            self.acquires = acquires;
            self.renders = renders;
            let drew = present_frame(
                &mut *self,
                |surface| surface.acquires.then_some(position),
                |surface, _| surface.renders,
                |surface| surface.staged_position = Some(position),
                |surface, hole| surface.commit(Some(hole)),
                || {},
            );
            if drew {
                self.reported += 1;
            } else {
                self.commit(None);
            }
        }
    }

    #[test]
    fn a_frame_that_fails_to_acquire_or_render_stages_nothing_a_retry_commit_could_show() {
        let mut surface = Surface::default();
        surface.frame(10, true, true);
        surface.frame(20, false, true);
        surface.frame(20, true, false);
        surface.frame(20, true, true);
        assert_eq!(surface.shown, [(10, 10), (10, 10), (10, 10), (20, 20)]);
        assert!(
            surface
                .shown
                .iter()
                .all(|(position, hole)| position == hole),
            "every commit shows the page where its hole is: {:?}",
            surface.shown
        );
        assert_eq!(surface.reported, 2);
    }
}

#[cfg(test)]
mod double_click_tests {
    use super::double_click_zooms;

    #[test]
    fn a_titlebar_double_click_never_zooms_a_full_screen_window() {
        assert!(double_click_zooms(true, false));
        assert!(!double_click_zooms(true, true));
        assert!(!double_click_zooms(false, false));
    }
}

#[cfg(test)]
mod rounded_rect_tests {
    use super::add_rounded_rect;
    use gpui::{Bounds, Corners, Pixels, point, px, size};

    fn rectangles(area: Bounds<i32>, radii: Corners<Pixels>) -> Vec<(i32, i32, i32, i32)> {
        let mut rectangles = Vec::new();
        add_rounded_rect(area, radii, |x, y, width, height| {
            rectangles.push((x, y, width, height));
        });
        rectangles
    }

    #[test]
    fn native_views_clear_open_edges_but_stay_flush_when_tiled() {
        let area = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(80.)));
        let radii = Corners {
            top_left: px(16.),
            bottom_left: px(16.),
            ..Default::default()
        };
        assert_eq!(
            super::native_window_area(area, radii),
            Bounds::new(point(5, 5), size(95, 70))
        );
        assert_eq!(
            super::native_window_area(area, Corners::default()),
            Bounds::new(point(0, 0), size(100, 80))
        );
    }

    #[test]
    fn square_corners() {
        let area = Bounds::new(point(10, 20), size(8, 8));
        assert_eq!(rectangles(area, Corners::default()), vec![(10, 20, 8, 8)]);
    }

    #[test]
    fn independent_corners() {
        let area = Bounds::new(point(10, 20), size(8, 8));
        let radii = Corners {
            top_left: px(4.0),
            top_right: px(0.0),
            bottom_left: px(0.0),
            bottom_right: px(4.0),
        };
        assert_eq!(
            rectangles(area, radii),
            vec![
                (12, 20, 6, 1),
                (11, 21, 7, 1),
                (10, 22, 8, 1),
                (10, 23, 8, 1),
                (10, 27, 6, 1),
                (10, 26, 7, 1),
                (10, 25, 8, 1),
                (10, 24, 8, 1),
            ]
        );
    }

    #[test]
    fn clamps_radii() {
        let area = Bounds::new(point(10, 20), size(10, 6));
        assert_eq!(
            rectangles(area, Corners::all(px(100.0))),
            rectangles(area, Corners::all(px(3.0)))
        );
        assert_eq!(
            rectangles(area, Corners::all(px(-1.0))),
            rectangles(area, Corners::default())
        );
    }

    #[test]
    fn empty_area() {
        for dimensions in [size(0, 10), size(10, 0), size(-1, 10), size(10, -1)] {
            let area = Bounds::new(point(10, 20), dimensions);
            assert!(rectangles(area, Corners::all(px(4.0))).is_empty());
        }
    }
}

fn present_frame<Renderer, Frame>(
    renderer: Renderer,
    acquire: impl FnOnce(&mut Renderer) -> Option<Frame>,
    render: impl FnOnce(&mut Renderer, &Frame) -> bool,
    stage: impl FnOnce(&mut Renderer),
    present: impl FnOnce(&mut Renderer, Frame),
    committed: impl FnOnce(),
) -> bool {
    let mut renderer = renderer;
    let Some(frame) = acquire(&mut renderer) else {
        return false;
    };
    if !render(&mut renderer, &frame) {
        return false;
    }
    stage(&mut renderer);
    present(&mut renderer, frame);
    committed();
    true
}

pub(crate) fn catches_page_click(
    steps: Option<&[NativeViewInputStep]>,
    position: Point<Pixels>,
) -> bool {
    steps.unwrap_or_default().iter().any(|step| {
        matches!(step, NativeViewInputStep::ScrollThrough(bounds) if bounds.contains(&position))
    })
}

pub(crate) fn apply_input_region(
    surface: &wl_surface::WlSurface,
    compositor: &wl_compositor::WlCompositor,
    qh: &QueueHandle<WaylandClientStatePtr>,
    steps: Option<&[NativeViewInputStep]>,
) {
    let Some(steps) = steps else {
        surface.set_input_region(None);
        return;
    };
    let region = compositor.create_region(qh, ());
    region.add(0, 0, WHOLE_SURFACE, WHOLE_SURFACE);
    for step in steps {
        match *step {
            NativeViewInputStep::ToView(bounds) => {
                let [x, y, width, height] = rounded_rect(bounds);
                region.subtract(x, y, width, height);
            }
            NativeViewInputStep::ToWindow(bounds) => {
                let [x, y, width, height] = covering_rect(bounds);
                region.add(x, y, width, height);
            }
            NativeViewInputStep::ScrollThrough(_) => {}
        }
    }
    surface.set_input_region(Some(&region));
    region.destroy();
}

const WHOLE_SURFACE: i32 = 1 << 24;

fn rounded_rect(bounds: Bounds<Pixels>) -> [i32; 4] {
    let edge = |value: Pixels| f32::from(value).round() as i32;
    let left = edge(bounds.left());
    let top = edge(bounds.top());
    [
        left,
        top,
        edge(bounds.right()).saturating_sub(left),
        edge(bounds.bottom()).saturating_sub(top),
    ]
}

fn covering_rect(bounds: Bounds<Pixels>) -> [i32; 4] {
    let left = f32::from(bounds.left()).floor() as i32;
    let top = f32::from(bounds.top()).floor() as i32;
    [
        left,
        top,
        (f32::from(bounds.right()).ceil() as i32).saturating_sub(left),
        (f32::from(bounds.bottom()).ceil() as i32).saturating_sub(top),
    ]
}

fn update_window(mut state: RefMut<WaylandWindowState>) {
    let opaque = !state.is_transparent();

    if let Some(renderer) = &mut state.renderer {
        renderer.update_transparency(!opaque);
    }

    let area = inset_by_tiling(
        state.bounds.map_origin(|_| px(0.0)),
        state.inset(),
        state.tiling,
    )
    .map(|value| value.to_i32())
    .map_size(|value| value.max(0));

    let region = state
        .globals
        .compositor
        .create_region(&state.globals.qh, ());

    // Client decorations include transparent shadows and antialiased corners,
    // so don't promise the compositor an opaque region.
    if state.background_appearance == WindowBackgroundAppearance::Opaque
        && state.decorations == WindowDecorations::Server
        && !state.hosts_native_views
    {
        region.add(
            area.origin.x,
            area.origin.y,
            area.size.width,
            area.size.height,
        );

        // Promise the compositor that this region of the window surface
        // contains no transparent pixels. This allows the compositor to skip
        // updating whatever is behind the surface for better performance.
        state.surface.set_opaque_region(Some(&region));
    } else {
        state.surface.set_opaque_region(None);
    }

    // Prefer the ext-background-effect protocol, as it is DE agnostic and
    // replaces the deprecated kde-blur protocol, which is no longer supported
    // since KDE Plasma 6.7.
    // https://invent.kde.org/plasma/kwin/-/commit/7f9e0aa1cd2c2ab4fea1097800893b6f780089eb
    if let Some(ref background_effects_manager) = state.globals.background_effects_manager {
        if matches!(
            state.background_appearance,
            WindowBackgroundAppearance::Blurred | WindowBackgroundAppearance::LiquidGlass
        ) {
            if state.background_effects.is_none() {
                log::debug!("Using ext-background-effect protocol");
                let background_effects = background_effects_manager.get_background_effect(
                    &state.surface,
                    &state.globals.qh,
                    (),
                );
                state.background_effects = Some(background_effects);
            }

            add_rounded_rect(area, state.client_corner_radii, |x, y, width, height| {
                region.add(x, y, width, height);
            });

            state
                .background_effects
                .as_ref()
                .unwrap()
                .set_blur_region(Some(&region));
        } else if let Some(background_effects) = state.background_effects.take() {
            background_effects.destroy();
        }
    } else if let Some(ref blur_manager) = state.globals.kde_blur_manager {
        if matches!(
            state.background_appearance,
            WindowBackgroundAppearance::Blurred | WindowBackgroundAppearance::LiquidGlass
        ) {
            if state.kde_blur.is_none() {
                log::debug!("Using kde-blur protocol");
                let blur = blur_manager.create(&state.surface, &state.globals.qh, ());
                state.kde_blur = Some(blur);
            }
            state.kde_blur.as_ref().unwrap().commit();
        } else {
            blur_manager.unset(&state.surface);
            if let Some(b) = state.kde_blur.take() {
                b.release()
            }
        }
    }

    region.destroy();
}

pub(crate) trait WindowDecorationsExt {
    fn to_xdg(self) -> zxdg_toplevel_decoration_v1::Mode;
}

impl WindowDecorationsExt for WindowDecorations {
    fn to_xdg(self) -> zxdg_toplevel_decoration_v1::Mode {
        match self {
            WindowDecorations::Client => zxdg_toplevel_decoration_v1::Mode::ClientSide,
            WindowDecorations::Server => zxdg_toplevel_decoration_v1::Mode::ServerSide,
        }
    }
}

pub(crate) trait ResizeEdgeWaylandExt {
    fn to_xdg(self) -> xdg_toplevel::ResizeEdge;
}

impl ResizeEdgeWaylandExt for ResizeEdge {
    fn to_xdg(self) -> xdg_toplevel::ResizeEdge {
        match self {
            ResizeEdge::Top => xdg_toplevel::ResizeEdge::Top,
            ResizeEdge::TopRight => xdg_toplevel::ResizeEdge::TopRight,
            ResizeEdge::Right => xdg_toplevel::ResizeEdge::Right,
            ResizeEdge::BottomRight => xdg_toplevel::ResizeEdge::BottomRight,
            ResizeEdge::Bottom => xdg_toplevel::ResizeEdge::Bottom,
            ResizeEdge::BottomLeft => xdg_toplevel::ResizeEdge::BottomLeft,
            ResizeEdge::Left => xdg_toplevel::ResizeEdge::Left,
            ResizeEdge::TopLeft => xdg_toplevel::ResizeEdge::TopLeft,
        }
    }
}

/// The configuration event is in terms of the window geometry, which we are constantly
/// updating to account for the client decorations. But that's not the area we want to render
/// to, due to our intrusize CSD. So, here we calculate the 'actual' size, by adding back in the insets
fn compute_outer_size(
    inset: Pixels,
    new_size: Option<Size<Pixels>>,
    tiling: Tiling,
) -> Option<Size<Pixels>> {
    new_size.map(|mut new_size| {
        if !tiling.top {
            new_size.height += inset;
        }
        if !tiling.bottom {
            new_size.height += inset;
        }
        if !tiling.left {
            new_size.width += inset;
        }
        if !tiling.right {
            new_size.width += inset;
        }

        new_size
    })
}

fn native_window_area(window_area: Bounds<Pixels>, radii: Corners<Pixels>) -> Bounds<i32> {
    let window_area = gpui::native_view_area(window_area, radii);
    Bounds::from_corners(
        gpui::point(
            f32::from(window_area.origin.x).floor() as i32,
            f32::from(window_area.origin.y).floor() as i32,
        ),
        gpui::point(
            f32::from(window_area.right()).ceil() as i32,
            f32::from(window_area.bottom()).ceil() as i32,
        ),
    )
}

fn inset_by_tiling(mut bounds: Bounds<Pixels>, inset: Pixels, tiling: Tiling) -> Bounds<Pixels> {
    if !tiling.top {
        bounds.origin.y += inset;
        bounds.size.height -= inset;
    }
    if !tiling.bottom {
        bounds.size.height -= inset;
    }
    if !tiling.left {
        bounds.origin.x += inset;
        bounds.size.width -= inset;
    }
    if !tiling.right {
        bounds.size.width -= inset;
    }

    bounds
}

const MAX_WAYLAND_WIRE_STRING_BYTES: usize = 2048;

fn truncate_wayland_wire_string(value: &str) -> String {
    if value.len() <= MAX_WAYLAND_WIRE_STRING_BYTES {
        return value.to_owned();
    }
    let mut end = MAX_WAYLAND_WIRE_STRING_BYTES;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

#[cfg(test)]
mod wayland_wire_string_tests {
    use super::{MAX_WAYLAND_WIRE_STRING_BYTES, truncate_wayland_wire_string};

    const WAYLAND_MAX_MESSAGE_BYTES: usize = 4096;

    fn wayland_string_message_bytes(value: &str) -> usize {
        let payload_with_nul = value.len() + 1;
        let padded_payload = (payload_with_nul + 3) & !3;
        8 + 4 + padded_payload
    }

    #[test]
    fn normal_title_is_untouched() {
        let title = "Ardia — New Tab";
        assert_eq!(truncate_wayland_wire_string(title), title);
        assert!(
            wayland_string_message_bytes(&truncate_wayland_wire_string(title))
                <= WAYLAND_MAX_MESSAGE_BYTES
        );
    }

    #[test]
    fn ascii_title_over_4096_bytes_is_truncated_below_wire_limit() {
        let title = "a".repeat(4096);
        assert_eq!(wayland_string_message_bytes(&title), 4112);

        let truncated = truncate_wayland_wire_string(&title);
        assert_eq!(truncated.len(), MAX_WAYLAND_WIRE_STRING_BYTES);
        assert!(wayland_string_message_bytes(&truncated) < WAYLAND_MAX_MESSAGE_BYTES);
        assert!(title.starts_with(&truncated));
    }

    #[test]
    fn multibyte_utf8_boundary_truncates_cleanly() {
        let prefix = "x".repeat(MAX_WAYLAND_WIRE_STRING_BYTES - 1);
        let title = format!("{prefix}🦀🎉");

        let truncated = truncate_wayland_wire_string(&title);
        assert_eq!(truncated, prefix);
        assert!(truncated.len() <= MAX_WAYLAND_WIRE_STRING_BYTES);
        assert!(wayland_string_message_bytes(&truncated) < WAYLAND_MAX_MESSAGE_BYTES);

        let all_cjk = "漢".repeat(2000);
        let truncated_cjk = truncate_wayland_wire_string(&all_cjk);
        assert!(truncated_cjk.len() <= MAX_WAYLAND_WIRE_STRING_BYTES);
        assert_eq!(truncated_cjk.len() % 3, 0);
        assert!(all_cjk.starts_with(&truncated_cjk));
        assert!(wayland_string_message_bytes(&truncated_cjk) < WAYLAND_MAX_MESSAGE_BYTES);
    }
}
