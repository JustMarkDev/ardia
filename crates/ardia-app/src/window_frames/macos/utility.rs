use ardia_engine::NativeWindowHandle;
use ardia_ui::UtilityWindowKind;
use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::{
    Aux, BOOK, Due, after, forget_aux, forget_aux_registration, main_screen, next_registration,
    observe, on_main_thread, prune_dead, run_on_main, save_aux, saved_string, screens, weak_window,
};
use crate::host_window::backend::FULL_SCREEN_MASK;
use crate::window_frames;

unsafe fn visible_size(window: *mut AnyObject) -> Option<[f64; 2]> {
    unsafe {
        let mut screen: *mut AnyObject = msg_send![window, screen];
        if screen.is_null() {
            screen = main_screen();
        }
        if screen.is_null() {
            return None;
        }
        let visible: NSRect = msg_send![screen, visibleFrame];
        Some([visible.size.width, visible.size.height])
    }
}

unsafe fn size_keeping_top(window: *mut AnyObject, content: [f64; 2]) {
    unsafe {
        let was: NSRect = msg_send![window, frame];
        let top = was.origin.y + was.size.height;
        let _: () = msg_send![window, setContentSize: NSSize::new(content[0], content[1])];
        let sized: NSRect = msg_send![window, frame];
        let _: () = msg_send![window, setFrameTopLeftPoint: NSPoint::new(sized.origin.x, top)];
    }
}

unsafe fn apply_min_size(window: *mut AnyObject, minimum: [f32; 2]) {
    unsafe {
        let scale = ardia_ui::scale::current();
        let min = window_frames::interface_size(minimum, scale, visible_size(window));
        let _: () = msg_send![window, setContentMinSize: NSSize::new(min[0], min[1])];
        let frame: NSRect = msg_send![window, frame];
        let content: NSRect = msg_send![window, contentRectForFrameRect: frame];
        if content.size.width < min[0] || content.size.height < min[1] {
            size_keeping_top(
                window,
                [
                    content.size.width.max(min[0]),
                    content.size.height.max(min[1]),
                ],
            );
        }
    }
}

pub fn saved_utility_placement(kind: UtilityWindowKind) -> Option<ardia_ui::UtilityPlacement> {
    if !on_main_thread() {
        return None;
    }
    let name = window_frames::aux_frame_key(kind)?;
    let saved = saved_string(name).and_then(|text| window_frames::saved_frame(&text.to_string()));
    unsafe {
        let primary = screens().first().copied().unwrap_or_else(|| main_screen());
        if primary.is_null() {
            return None;
        }
        let frame: NSRect = msg_send![primary, frame];
        let shown_on = main_screen();
        let visible = (!shown_on.is_null()).then(|| {
            let visible: NSRect = msg_send![shown_on, visibleFrame];
            [visible.size.width, visible.size.height]
        });
        window_frames::utility_placement(
            kind,
            saved,
            ardia_ui::scale::current(),
            visible,
            frame.origin.y + frame.size.height,
        )
    }
}

pub fn place_utility(handle: NativeWindowHandle, kind: UtilityWindowKind, focus: bool) -> bool {
    let native = handle.0.cast::<AnyObject>();
    if native.is_null() || !on_main_thread() {
        return false;
    }
    restore_and_watch_aux(native, kind);
    unsafe {
        if focus {
            let _: () = msg_send![native, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()];
        } else {
            let _: () = msg_send![native, orderFront: std::ptr::null_mut::<AnyObject>()];
        }
    }
    true
}

pub fn rescale_utility(handle: NativeWindowHandle, kind: UtilityWindowKind, was: f32, now: f32) {
    let Some((_, minimum)) = window_frames::aux_sizes(kind) else {
        return;
    };
    let native = handle.0.cast::<AnyObject>();
    if native.is_null() || !on_main_thread() || was.is_nan() || was <= 0.0 || was == now {
        return;
    }
    unsafe {
        let style: usize = msg_send![native, styleMask];
        if style & FULL_SCREEN_MASK != 0 {
            return;
        }
        let frame: NSRect = msg_send![native, frame];
        let content: NSRect = msg_send![native, contentRectForFrameRect: frame];
        let scaled = window_frames::rescaled_content(
            [content.size.width, content.size.height],
            was,
            now,
            visible_size(native),
        );
        size_keeping_top(native, scaled);
        apply_min_size(native, minimum);
    }
}

fn restore_and_watch_aux(native: *mut AnyObject, kind: UtilityWindowKind) {
    let Some(name) = window_frames::aux_frame_key(kind) else {
        return;
    };
    if native.is_null() || !on_main_thread() {
        return;
    }
    prune_dead();
    let Some(weak) = weak_window(native) else {
        return;
    };
    let key = native as usize;
    forget_aux(key);
    let registration = BOOK.with(|book| next_registration(&mut book.borrow_mut()));
    unsafe {
        if let Some((design, _)) = window_frames::aux_sizes(kind) {
            let content = window_frames::interface_size(
                design,
                ardia_ui::scale::current(),
                visible_size(native),
            );
            let _: () = msg_send![native, setContentSize: NSSize::new(content[0], content[1])];
        }
        let content: NSRect = msg_send![native, contentRectForFrameRect: {
            let f: NSRect = msg_send![native, frame];
            f
        }];
        match saved_string(name) {
            Some(saved) => {
                let _: () = msg_send![native, setFrameFromString: &*saved];
                if !window_frames::aux_keeps_saved_size(kind) {
                    size_keeping_top(native, [content.size.width, content.size.height]);
                }
            }
            None => {
                let _: () = msg_send![native, center];
            }
        }
        if let Some((_, minimum)) = window_frames::aux_sizes(kind) {
            apply_min_size(native, minimum);
        }
    }
    let mut tokens = Vec::new();
    for name in [
        "NSWindowDidMoveNotification",
        "NSWindowDidResizeNotification",
    ] {
        let block: block2::RcBlock<dyn Fn(*mut AnyObject)> =
            block2::RcBlock::new(move |_note: *mut AnyObject| {
                run_on_main(move || {
                    let generation = BOOK.with(|book| {
                        let mut book = book.borrow_mut();
                        let aux = book.aux.get_mut(&key)?;
                        if aux.registration != registration {
                            return None;
                        }
                        aux.generation += 1;
                        Some(aux.generation)
                    });
                    if let Some(generation) = generation {
                        after(
                            window_frames::AUX_FRAME_SAVE_DELAY,
                            Due {
                                window: key,
                                registration,
                                generation,
                                aux: true,
                            },
                        );
                    }
                });
            });
        tokens.extend(observe(native, name, &block));
    }
    let closing: block2::RcBlock<dyn Fn(*mut AnyObject)> =
        block2::RcBlock::new(move |_note: *mut AnyObject| {
            run_on_main(move || {
                let matches = BOOK.with(|book| {
                    book.borrow()
                        .aux
                        .get(&key)
                        .is_some_and(|aux| aux.registration == registration)
                });
                if matches {
                    save_aux(key);
                    forget_aux_registration(key, registration);
                }
            });
        });
    tokens.extend(observe(native, "NSWindowWillCloseNotification", &closing));
    BOOK.with(|book| {
        book.borrow_mut().aux.insert(
            key,
            Aux {
                native: weak,
                registration,
                key: name,
                generation: 0,
                tokens,
            },
        );
    });
}

pub fn utility_native(window: &mut gpui::Window) -> Option<NativeWindowHandle> {
    crate::host_window::backend::ns_window_ptr(window)
        .map(|native| NativeWindowHandle(native.cast()))
}

pub fn remember_utility_frame(window: &mut gpui::Window, kind: UtilityWindowKind) {
    if let Some(native) = crate::host_window::backend::ns_window_ptr(window) {
        restore_and_watch_aux(native, kind);
    }
}
