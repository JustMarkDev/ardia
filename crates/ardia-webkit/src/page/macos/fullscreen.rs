use super::*;

fn fullscreen_state_of(web: &WKWebView) -> isize {
    if !responds(web, sel!(fullscreenState)) {
        return 0;
    }
    unsafe { msg_send![web, fullscreenState] }
}

fn fullscreen_window_of(web: &WKWebView) -> Option<Retained<AnyObject>> {
    if fullscreen_state_of(web) == 0 {
        return None;
    }
    unsafe {
        let superview: Option<Retained<AnyObject>> = msg_send![web, superview];
        let superview = superview?;
        if NSString::from_class(superview.class()).to_string() == "GPUINativeViewContainer" {
            return None;
        }
        let window: Option<Retained<AnyObject>> = msg_send![web, window];
        let window = window?;
        let name = window.class().name().to_string_lossy();
        is_fullscreen_window_class(&name).then_some(window)
    }
}

pub(super) fn exit_fullscreen_view(web: &WKWebView) -> bool {
    if fullscreen_state_of(web) == 0 {
        return false;
    }
    if let Some(window) = fullscreen_window_of(web) {
        let controller: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*window, windowController] };
        if let Some(controller) = controller {
            let can_exit: bool =
                unsafe { msg_send![&*controller, respondsToSelector: sel!(requestExitFullScreen)] };
            if can_exit {
                unsafe {
                    let _: () = msg_send![&*controller, requestExitFullScreen];
                }
                return true;
            }
        }
    }
    let script = NSString::from_str(
        "if (document.fullscreenElement) document.exitFullscreen(); else if (document.webkitFullscreenElement) document.webkitExitFullscreen();",
    );
    unsafe {
        web.evaluateJavaScript_completionHandler(&script, None);
    }
    true
}

pub fn is_in_fullscreen(tab: &TabId) -> bool {
    with_page(tab, |page| fullscreen_state_of(&page.web) != 0).unwrap_or(false)
}

pub fn is_held_in_fullscreen(tab: &TabId) -> bool {
    with_page(tab, |page| fullscreen_window_of(&page.web).is_some()).unwrap_or(false)
}

pub fn view_has_fullscreen_window(view: NativeViewHandle) -> bool {
    let Some(web) = (unsafe { view.0.cast::<WKWebView>().as_ref() }) else {
        return false;
    };
    fullscreen_window_of(web).is_some()
}

pub fn exit_fullscreen(tab: &TabId) -> bool {
    with_page(tab, |page| exit_fullscreen_view(&page.web)).unwrap_or(false)
}

pub fn when_fullscreen_exits(tab: &TabId, then: impl FnOnce() + Send + 'static) -> bool {
    let mut callback = Some(then);
    with_page(tab, |page| {
        if fullscreen_state_of(&page.web) == 0 {
            return false;
        }
        if let Some(cb) = callback.take() {
            page.delegate
                .ivars()
                .fullscreen_exit_waiters
                .borrow_mut()
                .push(Box::new(cb));
            return true;
        }
        false
    })
    .unwrap_or(false)
}

fn fullscreen_focus_allowed(
    state: isize,
    key: Option<usize>,
    fullscreen: usize,
    owner: Option<usize>,
    pip: Option<usize>,
) -> bool {
    state == objc2_web_kit::WKFullscreenState::InFullscreen.0
        && key.is_none_or(|key| {
            key != fullscreen && (Some(key) == pip || owner.is_none_or(|owner| key == owner))
        })
}

#[cfg(test)]
#[test]
fn held_fullscreen_can_take_focus_from_only_its_owner_or_video_pip() {
    let full = objc2_web_kit::WKFullscreenState::InFullscreen.0;
    for state in [0, 1, 3] {
        assert!(!fullscreen_focus_allowed(
            state,
            Some(3),
            1,
            Some(2),
            Some(3)
        ));
    }
    assert!(fullscreen_focus_allowed(full, None, 1, Some(2), None));
    assert!(fullscreen_focus_allowed(full, Some(2), 1, Some(2), None));
    assert!(fullscreen_focus_allowed(full, Some(3), 1, Some(2), Some(3)));
    assert!(!fullscreen_focus_allowed(full, Some(3), 1, Some(2), None));
    assert!(!fullscreen_focus_allowed(
        full,
        Some(4),
        1,
        Some(2),
        Some(3)
    ));
    assert!(!fullscreen_focus_allowed(
        full,
        Some(1),
        1,
        Some(2),
        Some(3)
    ));
}

pub fn focus_fullscreen_window(
    tab: &TabId,
    owner_window: Option<ardia_engine::NativeWindowHandle>,
    pip_key_window: Option<usize>,
) -> bool {
    if background() {
        return false;
    }
    with_page(tab, |page| {
        let state = fullscreen_state_of(&page.web);
        let Some(fs_window) = fullscreen_window_of(&page.web) else {
            return false;
        };
        unsafe {
            let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
            if app.is_null() {
                return false;
            }
            let active: bool = msg_send![app, isActive];
            if !active {
                return false;
            }
            let key: *mut AnyObject = msg_send![app, keyWindow];
            if !fullscreen_focus_allowed(
                state,
                (!key.is_null()).then_some(key as usize),
                Retained::as_ptr(&fs_window) as usize,
                owner_window.map(|owner| owner.0 as usize),
                pip_key_window,
            ) {
                return false;
            }
            let _: () = msg_send![&*fs_window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
            ardia_telemetry::counts::count("webkit_fullscreen_focus_restored_on_activate");
            true
        }
    })
    .unwrap_or(false)
}
