use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSPoint;

use ardia_engine::{BrowserEngine, CapturedImage, EngineTabId, Reply};
use ardia_state::TabId;

use crate::capture::PageCapture;
use crate::coordinator::AppCoordinator;

pub(crate) static PAGES: EngineCopies = EngineCopies;

pub(crate) struct EngineCopies;

const SCROLL_WHEEL: usize = 22;

impl PageCapture for EngineCopies {
    fn takes_frames(&self) -> bool {
        true
    }

    fn begin_copy(&self, engine: &dyn BrowserEngine, tab: EngineTabId, job: u64) -> bool {
        engine.begin_capture_copy(tab, job)
    }

    fn copy_is_live(&self, engine: &dyn BrowserEngine, job: u64) -> bool {
        engine.capture_copy_is_live(job)
    }

    fn copy_image(
        &self,
        app: &AppCoordinator,
        png: Vec<u8>,
        points: (f64, f64),
        job: u64,
    ) -> Reply<CapturedImage> {
        match app.engine() {
            Some(engine) => engine.copy_capture_image(png, points, job),
            None => Reply::err(ardia_engine::EngineError::Unsupported(
                "capture pages without an engine",
            )),
        }
    }

    fn reaches_system_clipboard(&self, _: &AppCoordinator) -> bool {
        true
    }

    fn forward_current_scroll(&self, app: &AppCoordinator, tab: &TabId) {
        forward_current_scroll(app, tab);
    }
}

fn forward_current_scroll(app: &AppCoordinator, tab: &TabId) {
    let Some(page) = app.tab_views(tab).and_then(|views| views.page_view) else {
        return;
    };
    let view = page.0.cast::<AnyObject>();
    if view.is_null() {
        return;
    }
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let event: *mut AnyObject = msg_send![app, currentEvent];
        if event.is_null() {
            return;
        }
        let kind: usize = msg_send![event, type];
        if kind != SCROLL_WHEEL {
            return;
        }
        let location: NSPoint = msg_send![event, locationInWindow];
        let holder: *mut AnyObject = msg_send![view, superview];
        let nothing: *const AnyObject = std::ptr::null();
        let local: NSPoint = if holder.is_null() {
            location
        } else {
            msg_send![holder, convertPoint: location, fromView: nothing]
        };
        let hit: *mut AnyObject = msg_send![view, hitTest: local];
        let target = if hit.is_null() { view } else { hit };
        let _: () = msg_send![target, scrollWheel: event];
    }
}
