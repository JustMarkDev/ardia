use std::ffi::CStr;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2_app_kit::NSMenu;
use objc2_foundation::{NSPoint, NSRect, NSString};
use objc2_web_kit::WKWebView;

use super::{native_id, pasteable};
use crate::context_menu::{MediaKind, Target};

pub(super) fn value(object: &AnyObject, name: &CStr) -> Option<Retained<AnyObject>> {
    let responds: bool = unsafe { msg_send![object, respondsToSelector: Sel::register(name)] };
    if !responds {
        return None;
    }
    let key = NSString::from_str(name.to_str().ok()?);
    unsafe { msg_send![object, valueForKey: &*key] }
}

fn url_text(object: &AnyObject, name: &CStr) -> Option<String> {
    let url = value(object, name)?;
    let text: Option<Retained<NSString>> = unsafe { msg_send![&*url, absoluteString] };
    text.map(|t| t.to_string()).filter(|t| !t.is_empty())
}

fn text(object: &AnyObject, name: &CStr) -> String {
    value(object, name)
        .and_then(|v| v.downcast::<NSString>().ok())
        .map(|t| t.to_string())
        .unwrap_or_default()
}

fn integer(object: &AnyObject, name: &CStr) -> isize {
    value(object, name).map_or(0, |n| unsafe { msg_send![&*n, integerValue] })
}

fn flag(object: &AnyObject, name: &CStr) -> bool {
    value(object, name).is_some_and(|n| unsafe { msg_send![&*n, boolValue] })
}

fn rect(object: &AnyObject, name: &CStr) -> Option<NSRect> {
    value(object, name).map(|v| unsafe { msg_send![&*v, rectValue] })
}

pub(super) fn target_of(
    web: &WKWebView,
    proposed: &NSMenu,
    element: &AnyObject,
) -> (Target, (f64, f64)) {
    let engine = crate::host::coordinator().map(|host| host.search_engine());
    let hit = value(element, c"hitTestResult");
    let hit = hit.as_deref();
    let mut target = Target {
        search_engine: engine.as_ref().map(|e| e.0.clone()).unwrap_or_default(),
        search_engine_id: engine.map(|e| e.1).unwrap_or_default(),
        native: proposed
            .itemArray()
            .iter()
            .filter_map(|item| native_id(&item))
            .collect(),
        native_enabled: proposed
            .itemArray()
            .iter()
            .filter(|item| item.isEnabled())
            .filter_map(|item| native_id(&item))
            .collect(),
        ..Target::default()
    };
    if let Some(hit) = hit {
        target.link = url_text(hit, c"absoluteLinkURL");
        target.link_text = text(hit, c"linkLabel");
        target.image = url_text(hit, c"absoluteImageURL");
        let media = url_text(hit, c"absoluteMediaURL");
        let kind = integer(hit, c"elementType");
        if media.is_some() || kind != 0 {
            target.media = media;
            target.media_kind = Some(if kind == 1 {
                MediaKind::Audio
            } else {
                MediaKind::Video
            });
        }
        target.editable = flag(hit, c"isContentEditable");
        target.link_frame = value(hit, c"frameInfo")
            .and_then(|frame| value(&frame, c"request"))
            .and_then(|request| url_text(&request, c"URL"));
    }
    unsafe {
        target.page = web
            .URL()
            .and_then(|u| u.absoluteString())
            .map(|u| u.to_string());
        target.page_title = web.title().map(|t| t.to_string()).unwrap_or_default();
        target.can_go_back = web.canGoBack();
        target.can_go_forward = web.canGoForward();
        let undo: Option<Retained<AnyObject>> = msg_send![web, undoManager];
        if let Some(undo) = undo {
            target.can_undo = msg_send![&*undo, canUndo];
            target.can_redo = msg_send![&*undo, canRedo];
        }
    }
    if target.editable {
        target.pasteable = pasteable();
    }
    let window: Option<Retained<AnyObject>> = unsafe { msg_send![web, window] };
    let mut media_point = (0.0, 0.0);
    if let Some(window) = window {
        let in_window: NSPoint = unsafe { msg_send![&*window, mouseLocationOutsideOfEventStream] };
        target.point = (in_window.x, in_window.y);
        let boxed = hit.and_then(|hit| rect(hit, c"elementBoundingBox"));
        let in_view = match boxed {
            Some(b) if target.media_kind.is_some() && b.size.width > 0.0 && b.size.height > 0.0 => {
                NSPoint::new(
                    b.origin.x + b.size.width / 2.0,
                    b.origin.y + b.size.height / 2.0,
                )
            }
            _ => unsafe {
                msg_send![web, convertPoint: in_window, fromView: Option::<&AnyObject>::None]
            },
        };
        let scale = unsafe { web.pageZoom() * web.magnification() }.max(0.01);
        media_point = (in_view.x / scale, in_view.y / scale);
    }
    (target, media_point)
}
