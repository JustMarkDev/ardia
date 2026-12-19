use std::sync::{Arc, LazyLock};

use objc2::rc::autoreleasepool;
use objc2_core_graphics::CGImage;

use super::super::picture_queue::{Drain, PICTURES_WAITING, PictureQueue};
use super::*;

pub fn load(tab: &TabId, url: &str) {
    if url.is_empty() || NSURL::URLWithString(&NSString::from_str(url)).is_none() {
        return;
    }
    let armed = with_page(tab, |page| {
        cancel_dialogs(&page.delegate);
        (page.web.clone(), page.delegate.ivars().first_load.arm())
    });
    if let Some((web, ticket)) = armed {
        queue_navigation(tab.clone(), &web, ticket, url.to_owned());
    }
}

pub fn go_back(tab: &TabId) {
    queue_page_step(tab, Step::Back, |page| unsafe { page.web.canGoBack() });
}

pub fn go_forward(tab: &TabId) {
    queue_page_step(tab, Step::Forward, |page| unsafe {
        page.web.canGoForward()
    });
}

pub fn reload(tab: &TabId, ignore_cache: bool) {
    let step = Step::Reload {
        from_origin: ignore_cache,
    };
    queue_page_step(tab, step, |page| {
        error_reload_waiting(&page.delegate) || !still_idle(&page.web)
    });
}

fn queue_page_step(tab: &TabId, step: Step, wanted: impl FnOnce(&Page) -> bool) {
    let armed = with_page(tab, |page| {
        if !wanted(page) {
            return None;
        }
        cancel_dialogs(&page.delegate);
        Some((page.web.clone(), page.delegate.ivars().first_load.arm()))
    })
    .flatten();
    if let Some((web, ticket)) = armed {
        queue_step(tab.clone(), &web, ticket, step);
    }
}

pub fn stop(tab: &TabId) {
    with_page(tab, |page| {
        page.delegate.ivars().first_load.disarm();
        unsafe { page.web.stopLoading() };
        reveal_initial_page(&page.web);
    });
}

fn apply_zoom(page: &Page, zoom: f64) {
    let profile = page.delegate.ivars().profile.borrow().clone();
    unsafe { page.web.setPageZoom(zoom) };
    store_zoom(&profile, &host_of(&current_url(&page.web)), zoom);
    page.delegate.emit(WebKitEvent::Zoom(zoom));
}

pub fn zoom_step(tab: &TabId, direction: i32) {
    with_page(tab, |page| {
        if direction == 0 {
            let _: () = unsafe { msg_send![&*page.web, setMagnification: 1.0f64] };
        }
        let next = if direction == 0 {
            default_zoom()
        } else {
            next_zoom(unsafe { page.web.pageZoom() }, direction)
        };
        apply_zoom(page, next);
    });
}

pub fn set_zoom(tab: &TabId, zoom: f64) {
    if !zoom.is_finite() || zoom <= 0.0 {
        return;
    }
    with_page(tab, |page| {
        if (unsafe { page.web.pageZoom() } - zoom).abs() > 0.001 {
            apply_zoom(page, zoom);
        }
    });
}

pub fn set_muted(tab: &TabId, muted: bool) {
    with_page(tab, |page| {
        page.delegate.ivars().muted.set(muted);
        apply_mute(&page.web, muted);
    });
}

fn native_find(web: &WKWebView, delegate: &PageDelegate, query: &str, forward: bool) {
    let mut options: usize = (1 << 0) | (1 << 4) | (1 << 7) | (1 << 9);
    if !forward {
        options |= 1 << 3;
    }
    unsafe {
        let current: *mut AnyObject = msg_send![web, _findDelegate];
        if !std::ptr::eq(
            current,
            (delegate as *const PageDelegate)
                .cast::<AnyObject>()
                .cast_mut(),
        ) {
            let _: () = msg_send![web, _setFindDelegate: delegate];
        }
        let _: () = msg_send![
            web,
            _findString: &*NSString::from_str(query),
            options: options,
            maxCount: FIND_MAX_COUNT
        ];
    }
}

fn fallback_find(
    web: Retained<WKWebView>,
    delegate: Retained<PageDelegate>,
    query: String,
    forward: bool,
) {
    let mtm = MainThreadMarker::from(&*delegate);
    let world = unsafe { WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm) };
    let script = NSString::from_str(&count_script(&query));
    let counted = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
        if delegate.ivars().find.borrow().text != query {
            return;
        }
        let total = unsafe { value.as_ref() }
            .and_then(|v| v.downcast_ref::<objc2_foundation::NSNumber>())
            .map(|n| n.integerValue().max(0) as usize)
            .unwrap_or(0);
        let configuration = unsafe { WKFindConfiguration::new(mtm) };
        unsafe {
            configuration.setBackwards(!forward);
            configuration.setCaseSensitive(false);
            configuration.setWraps(true);
        }
        let reporter = delegate.clone();
        let wanted = query.clone();
        let done = RcBlock::new(move |result: NonNull<WKFindResult>| {
            let delegate = &reporter;
            if delegate.ivars().find.borrow().text != wanted {
                return;
            }
            let found = unsafe { result.as_ref().matchFound() };
            if !found {
                delegate.ivars().find.borrow_mut().active = 0;
                delegate.emit(WebKitEvent::FindMatches(Some(0), 0));
                return;
            }
            let count = total.max(1);
            let active = {
                let mut find = delegate.ivars().find.borrow_mut();
                find.active = if find.active == 0 {
                    1
                } else if forward {
                    find.active % count + 1
                } else {
                    (find.active + count - 2) % count + 1
                };
                find.active
            };
            delegate.emit(WebKitEvent::FindMatches(Some(count as u32), active as u32));
        });
        if let Some(web) = delegate.web() {
            unsafe {
                web.findString_withConfiguration_completionHandler(
                    &NSString::from_str(&query),
                    Some(&configuration),
                    &done,
                )
            };
        }
    });
    unsafe {
        web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &script,
            None,
            &world,
            Some(&counted),
        )
    };
}

pub fn find(tab: &TabId, query: &str, forward: bool) {
    let Some((web, delegate)) = with_page(tab, |p| (p.web.clone(), p.delegate.clone())) else {
        return;
    };
    if query.is_empty() {
        stop_finding(tab);
        delegate.emit(WebKitEvent::FindMatches(Some(0), 0));
        return;
    }
    let (fresh, refined) = {
        let mut find = delegate.ivars().find.borrow_mut();
        let fresh = find.text != query;
        let refined = fresh && !find.text.is_empty();
        if fresh {
            find.text = query.to_owned();
            find.active = 0;
        }
        (fresh, refined)
    };
    let _ = fresh;
    if !WKWebView::class_responds_to_find() {
        fallback_find(web, delegate, query.to_owned(), forward);
        return;
    }
    if !refined {
        native_find(&web, &delegate, query, forward);
        return;
    }
    let mtm = MainThreadMarker::from(&*delegate);
    let world = unsafe { WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm) };
    let query = query.to_owned();
    let collapse = NSString::from_str(
        "(() => { const s = getSelection(); if (s.rangeCount) s.collapseToStart(); })()",
    );
    let then = RcBlock::new(move |_value: *mut AnyObject, _error: *mut NSError| {
        if delegate.ivars().find.borrow().text != query {
            return;
        }
        if let Some(web) = delegate.web() {
            native_find(&web, &delegate, &query, forward);
        }
    });
    unsafe {
        web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &collapse,
            None,
            &world,
            Some(&then),
        )
    };
}

pub fn stop_finding(tab: &TabId) {
    with_page(tab, |page| {
        *page.delegate.ivars().find.borrow_mut() = FindState::default();
        let mtm = MainThreadMarker::from(&*page.delegate);
        unsafe {
            if WKWebView::class_responds_to_find() {
                let _: () = msg_send![&*page.web, _hideFindUI];
            }
            let world = WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm);
            page.web
                .evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str("getSelection().removeAllRanges()"),
                    None,
                    &world,
                    None,
                );
        }
    });
}

pub fn evaluate(tab: &TabId, script: &str, done: Evaluated) {
    let Some(web) = with_page(tab, |p| p.web.clone()) else {
        done(None);
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        done(None);
        return;
    };
    let slot = Cell::new(Some(done));
    let asked = std::time::Instant::now();
    let carried = crate::counted::carried();
    let reply = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
        let _counting = carried.enter();
        ardia_profile::record_since(ardia_profile::Span::WebkitReply, asked);
        let text = unsafe { value.as_ref() }
            .and_then(|v| v.downcast_ref::<NSString>())
            .map(|s| s.to_string());
        if let Some(done) = slot.take() {
            done(text);
        }
    });
    unsafe {
        let world = WKContentWorld::worldWithName(&NSString::from_str("ardia"), mtm);
        let arguments = NSDictionary::<NSString, AnyObject>::new();
        web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&evaluate_body(script)),
            Some(&arguments),
            None,
            &world,
            Some(&reply),
        );
    }
}

pub fn picture(tab: &TabId, scale: f64, done: Pictured) {
    let Some(web) = with_page(tab, |p| p.web.clone()) else {
        done(None);
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        done(None);
        return;
    };
    let size = web.bounds().size;
    let width = (size.width * scale).round();
    let drawable = size.width.is_finite() && size.height.is_finite() && size.height >= 1.0;
    if !drawable || !width.is_finite() || width < 1.0 || !shown_in_window(tab) {
        done(None);
        return;
    }
    let slot = Cell::new(Some(done));
    let carried = crate::counted::carried();
    let taken = tab.clone();
    let reply = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
        let _counting = carried.enter();
        let Some(done) = slot.take() else {
            return;
        };
        match unsafe { image.as_ref() }.and_then(snapshot_pixels) {
            Some(pixels) => pictures().push(taken.clone(), pixels, done),
            None => done(None),
        }
    });
    unsafe {
        let configuration = WKSnapshotConfiguration::new(mtm);
        configuration.setSnapshotWidth(Some(&NSNumber::new_f64(width)));
        web.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &reply);
    }
}

pub(super) fn forget_pictures(tab: &TabId) {
    pictures().cancel(tab);
}

fn pictures() -> &'static Arc<PictureQueue<Retained<CGImage>>> {
    static PICTURES: LazyLock<Arc<PictureQueue<Retained<CGImage>>>> = LazyLock::new(|| {
        Arc::new(PictureQueue::new(
            PICTURES_WAITING,
            Box::new(jpeg_of),
            Box::new(start_picture_worker),
        ))
    });
    &PICTURES
}

fn start_picture_worker(drain: Drain) -> bool {
    crate::counted::thread_under("webkit-tab-picture", crate::counted::token(), drain).is_ok()
}

fn snapshot_pixels(image: &NSImage) -> Option<Retained<CGImage>> {
    let pixels =
        unsafe { image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }?;
    let drawn = CGImage::width(Some(&pixels)) > 0 && CGImage::height(Some(&pixels)) > 0;
    drawn.then_some(pixels)
}

fn jpeg_of(pixels: Retained<CGImage>) -> Option<Vec<u8>> {
    autoreleasepool(|_| {
        let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &pixels);
        let jpeg = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::JPEG,
                &NSDictionary::new(),
            )
        }?;
        Some(jpeg.to_vec())
    })
}

#[cfg(test)]
pub(super) fn snapshot_pixels_for_test(image: &NSImage) -> Option<Retained<CGImage>> {
    snapshot_pixels(image)
}

#[cfg(test)]
pub(super) fn jpeg_of_for_test(pixels: Retained<CGImage>) -> Option<Vec<u8>> {
    jpeg_of(pixels)
}

pub fn set_visible(tab: &TabId, visible: bool) {
    with_page(tab, |page| page.web.setHidden(!visible));
}

pub fn stop_capture(tab: &TabId, kind: &str) {
    let camera = match kind {
        "camera" => true,
        "microphone" => false,
        _ => return,
    };
    with_page(tab, |page| unsafe {
        let none = std::ptr::null::<AnyObject>();
        if camera && responds(&page.web, sel!(setCameraCaptureState:completionHandler:)) {
            let _: () =
                msg_send![&*page.web, setCameraCaptureState: 0isize, completionHandler: none];
        }
        if !camera
            && responds(
                &page.web,
                sel!(setMicrophoneCaptureState:completionHandler:),
            )
        {
            let _: () =
                msg_send![&*page.web, setMicrophoneCaptureState: 0isize, completionHandler: none];
        }
    });
}

pub fn focus(tab: &TabId) -> Option<bool> {
    with_page(tab, |page| unsafe {
        if focus_dialog(&page.delegate) {
            return Some(true);
        }
        let window: Option<Retained<AnyObject>> = msg_send![&*page.web, window];
        window.map(|window| -> bool { msg_send![&*window, makeFirstResponder: &*page.web] })
    })
    .flatten()
}
