use std::{os::fd::RawFd, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FdInterest {
    pub readable: bool,
    pub writable: bool,
}

impl FdInterest {
    pub const READABLE: Self = Self {
        readable: true,
        writable: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostWatch(pub u64);

pub trait HostLoop {
    fn watch_fd(
        &self,
        fd: RawFd,
        interest: FdInterest,
        callback: Box<dyn FnMut()>,
    ) -> anyhow::Result<HostWatch>;

    fn unwatch(&self, watch: HostWatch);

    fn post_task(&self, delay: Duration, task: Box<dyn FnOnce()>);

    fn request_quit(&self);

    fn wayland_display(&self) -> Option<HostWaylandDisplay> {
        None
    }

    fn set_display_dispatch(&self, _dispatch: Option<Box<dyn FnMut()>>) {}

    fn start_tab_drag(
        &self,
        _window: u64,
        _origin: u64,
        _serial: u32,
        _drop: Box<dyn FnOnce(u64, f32, f32)>,
    ) -> bool {
        false
    }

    fn cancel_tab_drag(&self) -> bool {
        false
    }

    fn set_native_keyboard(&self, _window: u64, _view: Option<u64>) {}

    fn claim_native_key(&self, _time: u32, _key: u32) {}

    fn place_native_view(&self, _window: u64, _view: u64, _placement: NativeViewFrame, _seq: u64) {}

    fn watch_native_views(&self, _notice: Box<dyn FnMut(NativeViewNotice)>) {}

    fn settle_native_view_notices(&self) {}

    fn window_closing(&self, _window: u64) {}

    fn native_view_attached(&self, _window: u64, _view: u64, _generation: u64, _attached: bool) {}

    fn write_clipboard_text(&self, _text: String) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostWaylandDisplay(std::ptr::NonNull<std::ffi::c_void>);

impl HostWaylandDisplay {
    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn new(display: std::ptr::NonNull<std::ffi::c_void>) -> Self {
        Self(display)
    }

    pub fn as_ptr(self) -> *mut std::ffi::c_void {
        self.0.as_ptr()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeViewFrame {
    pub frame: gpui::Bounds<i32>,
    pub visible: gpui::Bounds<i32>,
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeViewNotice {
    Focused(u64),
    Gone(u64),
    Committed(u64, u64),
}

pub const ATTACHED_NEEDS_X11: &str =
    "attached mode needs X11 or a host Wayland display: set DISPLAY (XWayland works)";

pub fn settle_native_view_notices() {
    #[cfg(feature = "wayland")]
    super::wayland::settle_attached_host();
}
