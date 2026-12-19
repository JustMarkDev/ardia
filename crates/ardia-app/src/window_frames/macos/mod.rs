mod defaults;
mod placement;
mod utility;

pub use defaults::use_defaults_dir;
use defaults::{save_string, saved_string};
pub use placement::place;
pub use utility::{
    place_utility, remember_utility_frame, rescale_utility, saved_utility_placement, utility_native,
};

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Duration;

use objc2::msg_send;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSRect, NSString};

use ardia_engine::NativeWindowHandle;
use ardia_state::WindowId;
use ardia_state::windows::WindowKind;

use crate::window_frames::{FrameChange, FrameSink, Rect};

use crate::host_window::backend::FULL_SCREEN_MASK;

#[repr(C)]
struct DispatchQueue {
    _opaque: [u8; 0],
}

unsafe extern "C" {
    static _dispatch_main_q: DispatchQueue;
    fn pthread_main_np() -> i32;
    fn dispatch_time(when: u64, delta: i64) -> u64;
    fn dispatch_after_f(
        when: u64,
        queue: *const DispatchQueue,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

struct Watched {
    native: Weak<AnyObject>,
    registration: u64,
    window: WindowId,
    records_last_frame: bool,
    generation: u64,
    unreported: bool,
    fit: Option<[f64; 2]>,
    sink: FrameSink,
    tokens: Vec<Retained<AnyObject>>,
}

struct Aux {
    native: Weak<AnyObject>,
    registration: u64,
    key: &'static str,
    generation: u64,
    tokens: Vec<Retained<AnyObject>>,
}

#[derive(Default)]
struct Book {
    watched: HashMap<usize, Watched>,
    aux: HashMap<usize, Aux>,
    last_placed: Option<(usize, Weak<AnyObject>)>,
    next_registration: u64,
    defaults: Option<Retained<AnyObject>>,
    defaults_dir: Option<std::path::PathBuf>,
}

fn next_registration(book: &mut Book) -> u64 {
    book.next_registration = book.next_registration.wrapping_add(1);
    book.next_registration
}

fn prune_dead() {
    let mut stale_tokens = Vec::new();
    BOOK.with(|book| {
        let mut book = book.borrow_mut();
        if book
            .last_placed
            .as_ref()
            .is_some_and(|(_, weak)| weak.load().is_none())
        {
            book.last_placed = None;
        }
        let dead_watched: Vec<usize> = book
            .watched
            .iter()
            .filter(|(_, w)| w.native.load().is_none())
            .map(|(k, _)| *k)
            .collect();
        for key in dead_watched {
            if let Some(w) = book.watched.remove(&key) {
                stale_tokens.extend(w.tokens);
            }
        }
        let dead_aux: Vec<usize> = book
            .aux
            .iter()
            .filter(|(_, a)| a.native.load().is_none())
            .map(|(k, _)| *k)
            .collect();
        for key in dead_aux {
            if let Some(a) = book.aux.remove(&key) {
                stale_tokens.extend(a.tokens);
            }
        }
    });
    remove(stale_tokens);
}

extern "C" fn invoke_on_main<F: FnOnce() + Send + 'static>(context: *mut c_void) {
    let mut slot = unsafe { Box::from_raw(context.cast::<Option<F>>()) };
    if let Some(work) = slot.take() {
        work();
    }
}

fn run_on_main<F: FnOnce() + Send + 'static>(work: F) {
    if on_main_thread() {
        work();
        return;
    }
    let context = Box::into_raw(Box::new(Some(work))).cast::<c_void>();
    unsafe {
        dispatch_after_f(0, &raw const _dispatch_main_q, context, invoke_on_main::<F>);
    }
}

fn weak_window(window: *mut AnyObject) -> Option<Weak<AnyObject>> {
    let retained = unsafe { Retained::retain(window) }?;
    Some(Weak::from_retained(&retained))
}

fn load_watched(key: usize) -> Option<Retained<AnyObject>> {
    let weak = BOOK.with(|book| book.borrow().watched.get(&key).map(|w| w.native.clone()))?;
    match weak.load() {
        Some(window) => Some(window),
        None => {
            forget(key);
            None
        }
    }
}

fn load_aux(key: usize) -> Option<Retained<AnyObject>> {
    let weak = BOOK.with(|book| book.borrow().aux.get(&key).map(|a| a.native.clone()))?;
    match weak.load() {
        Some(window) => Some(window),
        None => {
            forget_aux(key);
            None
        }
    }
}

thread_local! {
    static BOOK: RefCell<Book> = RefCell::new(Book::default());
}

fn on_main_thread() -> bool {
    unsafe { pthread_main_np() != 0 }
}

fn rect(frame: NSRect) -> Rect {
    Rect {
        x: frame.origin.x,
        y: frame.origin.y,
        w: frame.size.width,
        h: frame.size.height,
    }
}

fn class(name: &std::ffi::CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

fn center() -> *mut AnyObject {
    unsafe { msg_send![objc2::class!(NSNotificationCenter), defaultCenter] }
}

unsafe fn descriptor(window: *mut AnyObject) -> Option<Retained<NSString>> {
    unsafe { msg_send![window, stringWithSavedFrame] }
}

unsafe fn screens() -> Vec<*mut AnyObject> {
    unsafe {
        let Some(class) = class(c"NSScreen") else {
            return Vec::new();
        };
        let list: *mut AnyObject = msg_send![class, screens];
        if list.is_null() {
            return Vec::new();
        }
        let count: usize = msg_send![list, count];
        (0..count)
            .map(|index| msg_send![list, objectAtIndex: index])
            .collect()
    }
}

unsafe fn main_screen() -> *mut AnyObject {
    unsafe { class(c"NSScreen").map_or(std::ptr::null_mut(), |class| msg_send![class, mainScreen]) }
}

fn observe(
    window: *mut AnyObject,
    name: &str,
    block: &block2::RcBlock<dyn Fn(*mut AnyObject)>,
) -> Option<Retained<AnyObject>> {
    unsafe {
        let name = NSString::from_str(name);
        let token: *mut AnyObject = msg_send![
            center(),
            addObserverForName: &*name,
            object: window,
            queue: std::ptr::null_mut::<AnyObject>(),
            usingBlock: &**block
        ];
        Retained::retain(token)
    }
}

fn remove(tokens: Vec<Retained<AnyObject>>) {
    for token in tokens {
        unsafe {
            let _: () = msg_send![center(), removeObserver: &*token];
        }
    }
}

struct Due {
    window: usize,
    registration: u64,
    generation: u64,
    aux: bool,
}

fn after(delay: Duration, due: Due) {
    let context = Box::into_raw(Box::new(due)).cast::<c_void>();
    let nanos = i64::try_from(delay.as_nanos()).unwrap_or(i64::MAX);
    unsafe {
        dispatch_after_f(
            dispatch_time(0, nanos),
            &raw const _dispatch_main_q,
            context,
            fire,
        );
    }
}

extern "C" fn fire(context: *mut c_void) {
    let due = unsafe { Box::from_raw(context.cast::<Due>()) };
    if due.aux {
        let current = BOOK.with(|book| {
            book.borrow().aux.get(&due.window).is_some_and(|aux| {
                aux.registration == due.registration && aux.generation == due.generation
            })
        });
        if current {
            save_aux(due.window);
        }
        return;
    }
    let current = BOOK.with(|book| {
        book.borrow().watched.get(&due.window).is_some_and(|w| {
            w.registration == due.registration && w.generation == due.generation && w.unreported
        })
    });
    if current {
        report(due.window);
    }
}

fn changed(key: usize, registration: u64, change: FrameChange) {
    let Some(window) = load_watched(key) else {
        return;
    };
    let live: bool = unsafe { msg_send![&*window, inLiveResize] };
    let Some(delay) = crate::window_frames::report_delay(change, live) else {
        return;
    };
    let generation = BOOK.with(|book| {
        let mut book = book.borrow_mut();
        let watched = book.watched.get_mut(&key)?;
        if watched.registration != registration {
            return None;
        }
        watched.generation += 1;
        watched.unreported = true;
        Some(watched.generation)
    });
    if let Some(generation) = generation {
        after(
            delay,
            Due {
                window: key,
                registration,
                generation,
                aux: false,
            },
        );
    }
}

fn report(key: usize) {
    let Some(window) = load_watched(key) else {
        return;
    };
    let Some((id, records_last_frame, fit, sink)) = BOOK.with(|book| {
        let mut book = book.borrow_mut();
        let watched = book.watched.get_mut(&key)?;
        watched.unreported = false;
        Some((
            watched.window.clone(),
            watched.records_last_frame,
            watched.fit,
            watched.sink.clone(),
        ))
    }) else {
        return;
    };
    let (frame, full_screen, has_parent) = unsafe {
        let frame: NSRect = msg_send![&*window, frame];
        let style: usize = msg_send![&*window, styleMask];
        let parent: *mut AnyObject = msg_send![&*window, parentWindow];
        (frame, style & FULL_SCREEN_MASK != 0, !parent.is_null())
    };
    if !crate::window_frames::reportable(full_screen, has_parent) {
        return;
    }
    if records_last_frame
        && let Some(text) = unsafe { descriptor(Retained::as_ptr(&window).cast_mut()) }
    {
        save_string(crate::window_frames::LAST_FRAME_KEY, &text);
    }
    let size = [frame.size.width, frame.size.height];
    let fitted = crate::window_frames::fitted(fit, size);
    if !fitted {
        BOOK.with(|book| {
            if let Some(watched) = book.borrow_mut().watched.get_mut(&key) {
                watched.fit = None;
            }
        });
    }
    sink(id, crate::window_frames::frame_of(rect(frame)), fitted);
}

fn unwatch(key: usize) {
    let tokens = BOOK.with(|book| book.borrow_mut().watched.remove(&key).map(|w| w.tokens));
    remove(tokens.unwrap_or_default());
}

fn forget(key: usize) {
    BOOK.with(|book| {
        let mut book = book.borrow_mut();
        if book.last_placed.as_ref().is_some_and(|(k, _)| *k == key) {
            book.last_placed = None;
        }
    });
    unwatch(key);
}

fn forget_registration(key: usize, registration: u64) {
    let matches = BOOK.with(|book| {
        book.borrow()
            .watched
            .get(&key)
            .is_some_and(|w| w.registration == registration)
    });
    if matches {
        forget(key);
    }
}

pub fn watch(
    handle: NativeWindowHandle,
    window: WindowId,
    kind: WindowKind,
    fit: Option<[f64; 2]>,
    sink: FrameSink,
) {
    if !crate::acted_full_screen::plausible_object(handle) || !on_main_thread() {
        return;
    }
    prune_dead();
    let native = handle.0.cast::<AnyObject>();
    let Some(weak) = weak_window(native) else {
        return;
    };
    let key = native as usize;
    unwatch(key);
    let registration = BOOK.with(|book| next_registration(&mut book.borrow_mut()));
    let mut tokens = Vec::new();
    for (name, change) in [
        ("NSWindowDidMoveNotification", FrameChange::Moved),
        (
            "NSWindowDidEndLiveResizeNotification",
            FrameChange::EndedLiveResize,
        ),
        ("NSWindowDidResizeNotification", FrameChange::Resized),
    ] {
        let block: block2::RcBlock<dyn Fn(*mut AnyObject)> =
            block2::RcBlock::new(move |_note: *mut AnyObject| {
                run_on_main(move || changed(key, registration, change));
            });
        tokens.extend(observe(native, name, &block));
    }
    let closing: block2::RcBlock<dyn Fn(*mut AnyObject)> =
        block2::RcBlock::new(move |_note: *mut AnyObject| {
            run_on_main(move || {
                let matches = BOOK.with(|book| {
                    book.borrow()
                        .watched
                        .get(&key)
                        .is_some_and(|w| w.registration == registration)
                });
                if matches {
                    flush_key(key);
                    forget_registration(key, registration);
                }
            });
        });
    tokens.extend(observe(native, "NSWindowWillCloseNotification", &closing));
    BOOK.with(|book| {
        book.borrow_mut().watched.insert(
            key,
            Watched {
                native: weak,
                registration,
                window,
                records_last_frame: crate::window_frames::records_last_frame(kind),
                generation: 0,
                unreported: true,
                fit,
                sink,
                tokens,
            },
        );
    });
    after(
        Duration::ZERO,
        Due {
            window: key,
            registration,
            generation: 0,
            aux: false,
        },
    );
}

fn flush_key(key: usize) -> bool {
    if load_watched(key).is_none() {
        return false;
    }
    let pending = BOOK.with(|book| {
        book.borrow()
            .watched
            .get(&key)
            .is_some_and(|w| w.unreported)
    });
    if pending {
        report(key);
    }
    pending
}

pub fn flush(window: &WindowId) -> bool {
    if !on_main_thread() {
        return false;
    }
    let keys: Vec<usize> = BOOK.with(|book| {
        book.borrow()
            .watched
            .iter()
            .filter(|(_, w)| w.window == *window)
            .map(|(key, _)| *key)
            .collect()
    });
    keys.into_iter()
        .fold(false, |any, key| flush_key(key) | any)
}

pub fn flush_all() {
    if !on_main_thread() {
        return;
    }
    prune_dead();
    let keys: Vec<usize> = BOOK.with(|book| book.borrow().watched.keys().copied().collect());
    for key in keys {
        flush_key(key);
    }
}

fn save_aux(key: usize) {
    let Some(window) = load_aux(key) else {
        return;
    };
    let Some(name) = BOOK.with(|book| book.borrow().aux.get(&key).map(|aux| aux.key)) else {
        return;
    };
    if let Some(text) = unsafe { descriptor(Retained::as_ptr(&window).cast_mut()) } {
        save_string(name, &text);
    }
}

fn forget_aux(key: usize) {
    let tokens = BOOK.with(|book| book.borrow_mut().aux.remove(&key).map(|aux| aux.tokens));
    remove(tokens.unwrap_or_default());
}

fn forget_aux_registration(key: usize, registration: u64) {
    let matches = BOOK.with(|book| {
        book.borrow()
            .aux
            .get(&key)
            .is_some_and(|aux| aux.registration == registration)
    });
    if matches {
        forget_aux(key);
    }
}

pub fn restore_minimized(window: NativeWindowHandle) {
    let window = unsafe { window.0.cast::<objc2_app_kit::NSWindow>().as_ref() };
    if let Some(window) = window
        && window.isMiniaturized()
    {
        window.deminiaturize(None);
    }
}
