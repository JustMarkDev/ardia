use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use ardia_engine::NativeWindowHandle;

use crate::acted_full_screen::{self, Rect, WindowBook};

#[repr(C)]
struct DispatchQueue {
    _opaque: [u8; 0],
}

unsafe extern "C" {
    static _dispatch_main_q: DispatchQueue;
    fn pthread_main_np() -> i32;
    fn dispatch_async_f(
        queue: *const DispatchQueue,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFUUIDCreateString(allocator: *const c_void, uuid: *const c_void) -> *const c_void;
    fn CFRelease(object: *const c_void);
}

enum Placement {
    Act(bool),
    Display(String),
    JoinSpaces,
}

fn on_main_thread() -> bool {
    unsafe { pthread_main_np() != 0 }
}

struct Pending {
    window: usize,
    placement: Placement,
    ticket: Option<u64>,
    carried: crate::counted::Carried,
}

thread_local! {
    static BOOK: RefCell<WindowBook<NSRect, Retained<AnyObject>>> = RefCell::new(WindowBook::default());
}

fn rect(frame: NSRect) -> Rect {
    Rect {
        x: frame.origin.x,
        y: frame.origin.y,
        w: frame.size.width,
        h: frame.size.height,
    }
}

fn ns(rect: Rect) -> NSRect {
    NSRect::new(NSPoint::new(rect.x, rect.y), NSSize::new(rect.w, rect.h))
}

fn count_of(key: usize) -> Rc<Cell<u64>> {
    BOOK.with(|book| book.borrow_mut().count_of(key))
}

fn center() -> *mut AnyObject {
    unsafe { msg_send![objc2::class!(NSNotificationCenter), defaultCenter] }
}

fn observe(
    window: *mut AnyObject,
    name: &str,
    block: &block2::RcBlock<dyn Fn(*mut AnyObject)>,
) -> Option<Retained<AnyObject>> {
    let queue: *mut AnyObject = unsafe { msg_send![objc2::class!(NSOperationQueue), mainQueue] };
    observe_on(window, name, block, queue)
}

fn observe_on(
    window: *mut AnyObject,
    name: &str,
    block: &block2::RcBlock<dyn Fn(*mut AnyObject)>,
    queue: *mut AnyObject,
) -> Option<Retained<AnyObject>> {
    unsafe {
        let name = NSString::from_str(name);
        let token: *mut AnyObject = msg_send![
            center(),
            addObserverForName: &*name,
            object: window,
            queue: queue,
            usingBlock: &**block
        ];
        Retained::retain(token)
    }
}

fn forget(key: usize) {
    let tokens = BOOK.with(|book| book.borrow_mut().forget(key));
    for token in tokens {
        unsafe {
            let _: () = msg_send![center(), removeObserver: &*token];
        }
    }
}

fn watch(window: *mut AnyObject) -> Rc<Cell<u64>> {
    let key = window as usize;
    let count = count_of(key);
    if BOOK.with(|book| book.borrow().watched(key)) {
        return count;
    }
    let mut tokens = Vec::new();
    for name in [
        "NSWindowDidEnterFullScreenNotification",
        "NSWindowDidExitFullScreenNotification",
    ] {
        let seen = count.clone();
        let block: block2::RcBlock<dyn Fn(*mut AnyObject)> =
            block2::RcBlock::new(move |_note: *mut AnyObject| {
                seen.set(seen.get() + 1);
            });
        tokens.extend(observe(window, name, &block));
    }
    let closing: block2::RcBlock<dyn Fn(*mut AnyObject)> =
        block2::RcBlock::new(move |_note: *mut AnyObject| forget(key));
    tokens.extend(observe_on(
        window,
        "NSWindowWillCloseNotification",
        &closing,
        std::ptr::null_mut(),
    ));
    BOOK.with(|book| book.borrow_mut().watch(key, tokens));
    count
}

pub fn transitions(handle: NativeWindowHandle) -> u64 {
    if !acted_full_screen::plausible_object(handle) || !on_main_thread() {
        return 0;
    }
    watch(handle.0.cast::<AnyObject>()).get()
}

pub fn join_full_screen_spaces(handle: NativeWindowHandle) {
    later(handle, Placement::JoinSpaces);
}

unsafe fn join_spaces(window: *mut AnyObject) {
    unsafe {
        let behavior: usize = msg_send![window, collectionBehavior];
        let _: () =
            msg_send![window, setCollectionBehavior: acted_full_screen::joined_behavior(behavior)];
    }
}

pub fn act(handle: NativeWindowHandle, on: bool) {
    later(handle, Placement::Act(on));
}

pub fn move_to_display(handle: NativeWindowHandle, display: String) {
    later(handle, Placement::Display(display));
}

fn later(handle: NativeWindowHandle, placement: Placement) {
    if !acted_full_screen::plausible_object(handle) {
        return;
    }
    let window = handle.0 as usize;
    let ticket = on_main_thread().then(|| {
        watch(window as *mut AnyObject);
        BOOK.with(|book| book.borrow_mut().ticket(window))
    });
    let _: *mut AnyObject = unsafe { msg_send![window as *mut AnyObject, retain] };
    let context = Box::into_raw(Box::new(Pending {
        window,
        placement,
        ticket,
        carried: crate::counted::carried(),
    }))
    .cast::<c_void>();
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, context, run) };
}

extern "C" fn run(context: *mut c_void) {
    let pending = unsafe { Box::from_raw(context.cast::<Pending>()) };
    let _counting = pending.carried.enter();
    let window = pending.window as *mut AnyObject;
    let closed = pending
        .ticket
        .is_some_and(|ticket| !BOOK.with(|book| book.borrow().still_open(pending.window, ticket)));
    if closed {
        ardia_telemetry::counts::count("window_actions_dropped_after_close");
        unsafe {
            let _: () = msg_send![window, release];
        }
        return;
    }
    unsafe {
        match &pending.placement {
            Placement::Act(on) => {
                let count = watch(window);
                place(window, pending.window, *on);
                count.set(count.get() + 1);
            }
            Placement::Display(display) => onto_display(window, display),
            Placement::JoinSpaces => join_spaces(window),
        }
        let _: () = msg_send![window, release];
    }
}

unsafe fn place(window: *mut AnyObject, key: usize, on: bool) {
    unsafe {
        if on {
            let mut screen: *mut AnyObject = msg_send![window, screen];
            if screen.is_null()
                && let Some(class) = objc2::runtime::AnyClass::get(c"NSScreen")
            {
                screen = msg_send![class, mainScreen];
            }
            if screen.is_null() {
                return;
            }
            let before: NSRect = msg_send![window, frame];
            BOOK.with(|book| book.borrow_mut().save_restore(key, before));
            let full: NSRect = msg_send![screen, frame];
            let _: () = msg_send![window, setFrame: full, display: true];
        } else if let Some(before) = BOOK.with(|book| book.borrow_mut().take_restore(key)) {
            let _: () = msg_send![window, setFrame: before, display: true];
        }
    }
}

unsafe fn screen_uuid(screen: *mut AnyObject) -> Option<String> {
    unsafe {
        let description: *mut AnyObject = msg_send![screen, deviceDescription];
        let key = NSString::from_str("NSScreenNumber");
        let number: *mut AnyObject = msg_send![description, objectForKey: &*key];
        if number.is_null() {
            return None;
        }
        let id: u32 = msg_send![number, unsignedIntValue];
        let uuid = CGDisplayCreateUUIDFromDisplayID(id);
        if uuid.is_null() {
            return None;
        }
        let text = CFUUIDCreateString(std::ptr::null(), uuid);
        CFRelease(uuid);
        if text.is_null() {
            return None;
        }
        let out = (*text.cast::<NSString>()).to_string();
        CFRelease(text);
        Some(out)
    }
}

unsafe fn onto_display(window: *mut AnyObject, display: &str) {
    unsafe {
        let style: usize = msg_send![window, styleMask];
        if style & (1 << 14) != 0 {
            return;
        }
        let Some(class) = objc2::runtime::AnyClass::get(c"NSScreen") else {
            return;
        };
        let screens: *mut AnyObject = msg_send![class, screens];
        let count: usize = msg_send![screens, count];
        let mut frames = Vec::with_capacity(count);
        let mut target = None;
        for index in 0..count {
            let screen: *mut AnyObject = msg_send![screens, objectAtIndex: index];
            let frame: NSRect = msg_send![screen, frame];
            frames.push(rect(frame));
            if screen_uuid(screen).is_some_and(|uuid| uuid.eq_ignore_ascii_case(display)) {
                let visible: NSRect = msg_send![screen, visibleFrame];
                target = Some((index, screen, rect(visible)));
            }
        }
        let Some((index, screen, visible)) = target else {
            return;
        };
        let current: *mut AnyObject = msg_send![window, screen];
        if current == screen {
            return;
        }
        let frame: NSRect = msg_send![window, frame];
        let placed = acted_full_screen::on_screen(rect(frame), &frames, index, visible);
        let _: () = msg_send![window, setFrame: ns(placed), display: false];
    }
}

pub(crate) unsafe fn screen_identifier(screen: *mut objc2::runtime::AnyObject) -> Option<String> {
    if screen.is_null() {
        return None;
    }
    unsafe { screen_uuid(screen) }
}
