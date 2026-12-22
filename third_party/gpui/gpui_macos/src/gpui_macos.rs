#![cfg(target_os = "macos")]
//! macOS platform implementation for GPUI.
//!
//! macOS screens have a y axis that goes up from the bottom of the screen and
//! an origin at the bottom left of the main display.

mod display;
mod display_link;
mod events;
mod fast;
mod keyboard;
pub mod metal_prewarm;
mod pasteboard;
mod system_notifications;
#[cfg(any(test, feature = "font-kit"))]
mod text_system;

#[cfg(feature = "screen-capture")]
mod screen_capture;

use gpui_apple::metal_renderer as renderer;

pub mod metal_renderer {
    pub use gpui_apple::metal_renderer::SurfaceBounds;

    #[cfg(any(test, feature = "bench-support", feature = "test-support"))]
    pub use gpui_apple::metal_renderer::MetalHeadlessRenderer;
}

mod platform;
mod window;
mod window_appearance;

use objc2::{
    Encode, Encoding, RefEncode,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_foundation::{NSNotFound, NSString, NSUInteger};
use std::{ffi::CStr, ops::Range};

pub(crate) use display::*;
pub(crate) use display_link::*;
pub(crate) use gpui_apple::{AppleActivity, AppleDispatcher, main_thread_marker};
pub(crate) use keyboard::*;
pub(crate) use platform::*;
pub(crate) use window::*;

pub use fast::menu::{PopupOption, present_popup, show_popup};
pub use metal_prewarm::start as prewarm_metal;
pub use platform::MacPlatform;
#[doc(hidden)]
pub use window::external_drag_source::external_drag_sources_in_flight;
#[doc(hidden)]
pub use window::gesture_forwarding::monitor_gesture;
#[doc(hidden)]
pub use window::glass_controls::{GlassButton, GlassControls, GlassSwitch, SwitchState};
pub use window::layout_writes::{
    Writer as LayoutWriter, observe_layout_exceptions, observe_layout_write_bursts,
};
pub use window::native_views::{observe_native_view_hiding, observe_native_view_input};

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub fn stall_gpu_queue(
    window: &dyn gpui::PlatformWindow,
) -> anyhow::Result<gpui_apple::metal_renderer::GpuQueueStall> {
    window::stall_gpu_queue(window)
}

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub use window::DrawableFetchHold;

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub fn hold_drawable_fetches(
    window: &dyn gpui::PlatformWindow,
) -> anyhow::Result<DrawableFetchHold> {
    window::hold_drawable_fetches(window)
}

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub fn refuse_display_links(window: &dyn gpui::PlatformWindow) -> anyhow::Result<()> {
    window::refuse_display_links(window)
}

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub fn switch_off_frame_fallback(window: &dyn gpui::PlatformWindow) -> anyhow::Result<()> {
    window::switch_off_frame_fallback(window)
}

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub fn frame_fallback_served(window: &dyn gpui::PlatformWindow) -> anyhow::Result<u32> {
    window::frame_fallback_served(window)
}

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub fn wait_for_drawable(window: &dyn gpui::PlatformWindow) -> anyhow::Result<()> {
    window::wait_for_drawable(window)
}

#[doc(hidden)]
#[cfg(feature = "test-support")]
pub fn wait_for_last_frame(window: &dyn gpui::PlatformWindow) -> anyhow::Result<()> {
    window::wait_for_last_frame(window)
}

#[doc(hidden)]
pub fn read_pasteboard_with_name(name: &str) -> Option<gpui::ClipboardItem> {
    pasteboard::Pasteboard::with_name(name).read()
}

pub mod hosted_window {
    pub use crate::window::hosted::{
        key_down, make_first_responder, perform_key_equivalent, send_event,
    };
}

trait BoolExt {
    fn to_objc(self) -> Bool;
}

impl BoolExt for bool {
    fn to_objc(self) -> Bool {
        Bool::new(self)
    }
}

trait NSStringExt {
    unsafe fn to_str(&self) -> &str;
}

impl NSStringExt for *mut AnyObject {
    unsafe fn to_str(&self) -> &str {
        unsafe {
            let Some(string) = self.cast::<NSString>().as_ref() else {
                return "";
            };
            let cstr = string.UTF8String();
            if cstr.is_null() {
                ""
            } else {
                CStr::from_ptr(cstr).to_str().unwrap()
            }
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct NSRange {
    pub location: NSUInteger,
    pub length: NSUInteger,
}

impl NSRange {
    fn invalid() -> Self {
        Self {
            location: NSNotFound as NSUInteger,
            length: 0,
        }
    }

    fn is_valid(&self) -> bool {
        self.location != NSNotFound as NSUInteger
    }

    fn to_range(self) -> Option<Range<usize>> {
        if self.is_valid() {
            let start = self.location;
            let end = start + self.length;
            Some(start..end)
        } else {
            None
        }
    }
}

impl From<Range<usize>> for NSRange {
    fn from(range: Range<usize>) -> Self {
        NSRange {
            location: range.start as NSUInteger,
            length: range.len() as NSUInteger,
        }
    }
}

unsafe impl Encode for NSRange {
    const ENCODING: Encoding = objc2_foundation::NSRange::ENCODING;
}

unsafe impl RefEncode for NSRange {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

fn ns_string(string: &str) -> *mut AnyObject {
    Retained::autorelease_ptr(NSString::from_str(string)).cast()
}
