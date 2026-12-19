use ardia_engine::NativeViewHandle;
use objc2::rc::{Retained, Weak};
use objc2_app_kit::NSView;
use serde_json::Value;

use crate::content_blocker::pick::CONFIRMATION;
#[path = "inputs.rs"]
mod inputs;
use inputs::{NativeInput, RecentInputs};

#[derive(Default)]
pub(crate) struct Observer {
    page: Option<Weak<NSView>>,
    inputs: RecentInputs,
    left_press: bool,
}

impl Observer {
    pub(crate) fn arm(&mut self, page: Option<NativeViewHandle>) {
        gpui_macos::observe_native_view_input(Some(note_native_input));
        self.inputs = RecentInputs::default();
        self.left_press = false;
        self.page = page.and_then(|page| {
            objc2::MainThreadMarker::new()?;
            let view = unsafe { Retained::retain(page.0.cast::<NSView>()) }?;
            Some(Weak::from_retained(&view))
        });
    }

    pub(crate) fn take(&mut self, result: Option<&Value>) -> bool {
        gpui_macos::observe_native_view_input(None);
        self.page = None;
        let mut inputs = std::mem::take(&mut self.inputs);
        result.is_some_and(|result| inputs.confirm(result))
    }
}

fn note_native_input(view: Option<&NSView>, event: &objc2::runtime::AnyObject) {
    use objc2::msg_send;
    use objc2_app_kit::NSEventType;

    let event_type: NSEventType = unsafe { msg_send![event, type] };
    CONFIRMATION.with(|current| {
        let current = &mut current.borrow_mut().observer;
        let page = current.page.as_ref().and_then(Weak::load);
        let same_page = page
            .as_deref()
            .zip(view)
            .is_some_and(|(page, view)| std::ptr::eq(page, view));
        let kind = match event_type {
            NSEventType::LeftMouseDown => {
                current.left_press = same_page;
                return;
            }
            NSEventType::LeftMouseUp => {
                let pressed = std::mem::take(&mut current.left_press);
                if !pressed || !same_page {
                    return;
                }
                "click"
            }
            NSEventType::KeyDown if same_page => {
                let code: u16 = unsafe { msg_send![event, keyCode] };
                if !matches!(code, 36 | 76) {
                    return;
                }
                "return"
            }
            _ => return,
        };
        let timestamp: f64 = unsafe { msg_send![event, timestamp] };
        let sampled_uptime = uptime();
        if let Ok(wall) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            let event_at_ms = (wall.as_secs_f64() - (sampled_uptime - timestamp)) * 1000.0;
            current.inputs.note(NativeInput { kind, event_at_ms });
        }
    });
}

fn uptime() -> f64 {
    use objc2::{class, msg_send};

    unsafe {
        let process_info: *mut objc2::runtime::AnyObject =
            msg_send![class!(NSProcessInfo), processInfo];
        msg_send![process_info, systemUptime]
    }
}
