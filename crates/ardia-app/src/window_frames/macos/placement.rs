use ardia_engine::NativeWindowHandle;
use ardia_state::model::Frame;
use ardia_state::windows::WindowKind;
use objc2::msg_send;
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::{
    BOOK, forget, main_screen, on_main_thread, prune_dead, rect, saved_string, screens, weak_window,
};
use crate::window_frames::{self, Placement, Rect};

fn ns(rect: Rect) -> NSRect {
    NSRect::new(NSPoint::new(rect.x, rect.y), NSSize::new(rect.w, rect.h))
}

fn app() -> *mut AnyObject {
    unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] }
}

unsafe fn screen_with_identifier(display: Option<&str>) -> Option<*mut AnyObject> {
    let display = display.filter(|d| !d.is_empty())?;
    unsafe {
        screens().into_iter().find(|screen| {
            crate::acted_full_screen::screen_identifier(*screen)
                .is_some_and(|id| id.eq_ignore_ascii_case(display))
        })
    }
}

unsafe fn frame_on(frame: Rect, screen: *mut AnyObject) -> Rect {
    unsafe {
        let all = screens();
        let Some(target) = all.iter().position(|each| *each == screen) else {
            return frame;
        };
        let frames: Vec<Rect> = all
            .iter()
            .map(|each| {
                let f: NSRect = msg_send![*each, frame];
                rect(f)
            })
            .collect();
        let visible: NSRect = msg_send![screen, visibleFrame];
        crate::acted_full_screen::on_screen(frame, &frames, target, rect(visible))
    }
}

fn mouse_location() -> NSPoint {
    unsafe { msg_send![objc2::class!(NSEvent), mouseLocation] }
}

fn contains(frame: NSRect, point: NSPoint) -> bool {
    point.x >= frame.origin.x
        && point.x < frame.origin.x + frame.size.width
        && point.y >= frame.origin.y
        && point.y < frame.origin.y + frame.size.height
}

unsafe fn place_small(
    window: *mut AnyObject,
    size: [f64; 2],
    pointer: Option<[f64; 2]>,
) -> Option<[f64; 2]> {
    unsafe {
        let mouse = pointer.map_or_else(mouse_location, |[x, y]| NSPoint::new(x, y));
        let active: bool = msg_send![app(), isActive];
        let key_screen: *mut AnyObject = if pointer.is_none() && active {
            let key: *mut AnyObject = msg_send![app(), keyWindow];
            if key.is_null() {
                std::ptr::null_mut()
            } else {
                msg_send![key, screen]
            }
        } else {
            std::ptr::null_mut()
        };
        let screen = if key_screen.is_null() {
            screens()
                .into_iter()
                .find(|screen| {
                    let f: NSRect = msg_send![*screen, frame];
                    contains(f, mouse)
                })
                .unwrap_or_else(|| main_screen())
        } else {
            key_screen
        };
        if screen.is_null() {
            let _: () = msg_send![window, center];
            return None;
        }
        let visible: NSRect = msg_send![screen, visibleFrame];
        let minimum = ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE;
        let placed = window_frames::little_frame(
            rect(visible),
            size,
            [f64::from(minimum[0]), f64::from(minimum[1])],
        );
        let _: () = msg_send![window, setFrame: ns(placed), display: false];
        let now: NSRect = msg_send![window, frame];
        Some([now.size.width, now.size.height])
    }
}

fn is_main_window(window: *mut AnyObject) -> bool {
    !window.is_null()
        && BOOK.with(|book| {
            book.borrow()
                .watched
                .get(&(window as usize))
                .is_some_and(|w| w.records_last_frame)
        })
}

unsafe fn cascade_source() -> Option<Retained<AnyObject>> {
    unsafe {
        let key: *mut AnyObject = msg_send![app(), keyWindow];
        let main: *mut AnyObject = msg_send![app(), mainWindow];
        for candidate in [key, main] {
            if is_main_window(candidate)
                && let Some(retained) = Retained::retain(candidate)
            {
                return Some(retained);
            }
        }
        let last = BOOK.with(|book| book.borrow().last_placed.clone());
        if let Some((last_key, weak)) = last {
            match weak.load() {
                Some(retained) if is_main_window(Retained::as_ptr(&retained).cast_mut()) => {
                    return Some(retained);
                }
                Some(_) => {}
                None => {
                    BOOK.with(|book| {
                        let mut book = book.borrow_mut();
                        if book
                            .last_placed
                            .as_ref()
                            .is_some_and(|(k, _)| *k == last_key)
                        {
                            book.last_placed = None;
                        }
                    });
                }
            }
        }
        let mains: Vec<(usize, Weak<AnyObject>)> = BOOK.with(|book| {
            book.borrow()
                .watched
                .iter()
                .filter(|(_, w)| w.records_last_frame)
                .map(|(key, w)| (*key, w.native.clone()))
                .collect()
        });
        for (key, weak) in mains {
            match weak.load() {
                Some(window) => {
                    let visible: bool = msg_send![&*window, isVisible];
                    if visible {
                        return Some(window);
                    }
                }
                None => forget(key),
            }
        }
        None
    }
}

unsafe fn place_main(window: *mut AnyObject, frame: Option<Frame>, display: Option<&str>) {
    unsafe {
        if let Some(frame) = frame.filter(Frame::is_valid) {
            let wanted = Rect {
                x: frame.x,
                y: frame.y,
                w: frame.width,
                h: frame.height,
            };
            let saved = screen_with_identifier(display);
            let placed = saved.map_or(wanted, |screen| frame_on(wanted, screen));
            let _: () = msg_send![window, setFrame: ns(placed), display: false];
            let mut screen = saved.unwrap_or(std::ptr::null_mut());
            if screen.is_null() {
                screen = msg_send![window, screen];
            }
            if screen.is_null() {
                screen = main_screen();
            }
            if !screen.is_null() {
                let now: NSRect = msg_send![window, frame];
                let kept: NSRect = msg_send![window, constrainFrameRect: now, toScreen: screen];
                let _: () = msg_send![window, setFrame: kept, display: false];
            }
        } else if let Some(source) = cascade_source() {
            let from: NSRect = msg_send![&*source, frame];
            let sized = NSRect::new(NSPoint::new(0.0, 0.0), from.size);
            let _: () = msg_send![window, setFrame: sized, display: false];
            let top_left = NSPoint::new(from.origin.x, from.origin.y + from.size.height);
            let next: NSPoint = msg_send![window, cascadeTopLeftFromPoint: top_left];
            let _: () = msg_send![window, setFrameTopLeftPoint: next];
        } else if let Some(last) = saved_string(window_frames::LAST_FRAME_KEY) {
            let _: () = msg_send![window, setFrameFromString: &*last];
        } else {
            let _: () = msg_send![window, center];
        }
    }
}

pub fn place(handle: NativeWindowHandle, placement: &Placement<'_>) -> Option<[f64; 2]> {
    if !crate::acted_full_screen::plausible_object(handle) || !on_main_thread() {
        return None;
    }
    prune_dead();
    let window = handle.0.cast::<AnyObject>();
    let small = placement.kind == WindowKind::LittleArdia;
    let fit = unsafe {
        if small && placement.frame.is_none() {
            place_small(window, placement.little_size, placement.pointer)
        } else {
            place_main(window, placement.frame, placement.display);
            None
        }
    };
    if !small && let Some(weak) = weak_window(window) {
        BOOK.with(|book| book.borrow_mut().last_placed = Some((window as usize, weak)));
    }
    fit
}
