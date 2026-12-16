use std::time::Duration;

use ardia_engine::NativeWindowHandle;
use ardia_state::WindowId;
use ardia_state::model::Frame;
use ardia_state::windows::WindowKind;
use ardia_ui::UtilityWindowKind;

pub use crate::acted_full_screen::Rect;

pub const FRAME_REPORT_DELAY: Duration = Duration::from_millis(250);
pub const AUX_FRAME_SAVE_DELAY: Duration = Duration::from_millis(300);
pub const LAST_FRAME_KEY: &str = "ArdiaLastWindowFrame";
pub const LITTLE_ARDIA_MAX_SHARE: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameChange {
    Moved,
    Resized,
    EndedLiveResize,
}

pub fn report_delay(change: FrameChange, in_live_resize: bool) -> Option<Duration> {
    if in_live_resize {
        return None;
    }
    Some(match change {
        FrameChange::EndedLiveResize => Duration::ZERO,
        FrameChange::Moved | FrameChange::Resized => FRAME_REPORT_DELAY,
    })
}

pub fn reportable(full_screen: bool, has_parent: bool) -> bool {
    !full_screen && !has_parent
}

pub fn fitted(placed: Option<[f64; 2]>, size: [f64; 2]) -> bool {
    placed == Some(size)
}

pub fn records_last_frame(kind: WindowKind) -> bool {
    kind != WindowKind::LittleArdia
}

pub fn aux_frame_key(kind: UtilityWindowKind) -> Option<&'static str> {
    match kind {
        UtilityWindowKind::Settings => Some("NSWindow Frame ArdiaSettings"),
        UtilityWindowKind::Import => Some("NSWindow Frame ArdiaImport"),
        UtilityWindowKind::PluginInspector => Some("NSWindow Frame ArdiaPluginInspector"),
        UtilityWindowKind::Onboarding | UtilityWindowKind::Intro => None,
    }
}

pub fn aux_keeps_saved_size(kind: UtilityWindowKind) -> bool {
    kind == UtilityWindowKind::Settings
}

pub fn aux_sizes(kind: UtilityWindowKind) -> Option<([f32; 2], [f32; 2])> {
    match kind {
        UtilityWindowKind::Settings => Some((
            ardia_ui::settings::SETTINGS_SIZE,
            ardia_ui::settings::SETTINGS_MIN_SIZE,
        )),
        UtilityWindowKind::Import => {
            Some((ardia_ui::import::IMPORT_SIZE, ardia_ui::import::IMPORT_SIZE))
        }
        UtilityWindowKind::PluginInspector => Some((
            ardia_ui::plugins::inspector::SIZE,
            ardia_ui::plugins::inspector::MIN_SIZE,
        )),
        UtilityWindowKind::Onboarding | UtilityWindowKind::Intro => None,
    }
}

pub fn interface_size(design: [f32; 2], scale: f32, visible: Option<[f64; 2]>) -> [f64; 2] {
    let scaled = [
        (f64::from(design[0]) * f64::from(scale)).round(),
        (f64::from(design[1]) * f64::from(scale)).round(),
    ];
    match visible {
        Some([w, h]) => [scaled[0].min(w), scaled[1].min(h)],
        None => scaled,
    }
}

pub fn utility_placement(
    kind: UtilityWindowKind,
    saved: Option<[f64; 4]>,
    scale: f32,
    visible: Option<[f64; 2]>,
    primary_top: f64,
) -> Option<ardia_ui::UtilityPlacement> {
    let (design, _) = aux_sizes(kind)?;
    let content = interface_size(design, scale, visible);
    let size = match saved {
        Some([_, _, w, h]) if aux_keeps_saved_size(kind) && w > 0.0 && h > 0.0 => [w, h],
        _ => content,
    };
    let origin = saved.map(|[x, y, _, h]| [x as f32, (primary_top - (y + h)) as f32]);
    Some(ardia_ui::UtilityPlacement {
        origin,
        size: [size[0] as f32, size[1] as f32],
    })
}

pub fn saved_frame(text: &str) -> Option<[f64; 4]> {
    let mut numbers = text.split_whitespace().map(str::parse::<f64>);
    let mut next = || numbers.next()?.ok().filter(|n| n.is_finite());
    let frame = [next()?, next()?, next()?, next()?];
    (frame[2] > 0.0 && frame[3] > 0.0).then_some(frame)
}

pub fn rescaled_content(
    content: [f64; 2],
    was: f32,
    now: f32,
    visible: Option<[f64; 2]>,
) -> [f64; 2] {
    let ratio = f64::from(now) / f64::from(was);
    let scaled = [(content[0] * ratio).round(), (content[1] * ratio).round()];
    match visible {
        Some([w, h]) => [scaled[0].min(w), scaled[1].min(h)],
        None => scaled,
    }
}

fn fit_side(wanted: f64, minimum: f64, visible: f64) -> f64 {
    let largest = (visible * LITTLE_ARDIA_MAX_SHARE)
        .round()
        .max(minimum)
        .min(visible);
    wanted.max(minimum).min(largest).round().min(visible)
}

fn fit_origin(start: f64, extent: f64, side: f64) -> f64 {
    (start + (extent - side) / 2.0)
        .round()
        .clamp(start, start.max(start + extent - side))
}

pub fn little_frame(visible: Rect, wanted: [f64; 2], minimum: [f64; 2]) -> Rect {
    let w = fit_side(wanted[0], minimum[0], visible.w);
    let h = fit_side(wanted[1], minimum[1], visible.h);
    Rect {
        x: fit_origin(visible.x, visible.w, w),
        y: fit_origin(visible.y, visible.h, h),
        w,
        h,
    }
}

pub fn frame_of(rect: Rect) -> Frame {
    Frame::new(rect.x, rect.y, rect.w, rect.h)
}

pub struct Placement<'a> {
    pub kind: WindowKind,
    pub frame: Option<Frame>,
    pub display: Option<&'a str>,
    pub little_size: [f64; 2],
    pub pointer: Option<[f64; 2]>,
}

pub type FrameSink = std::rc::Rc<dyn Fn(WindowId, Frame, bool)>;

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::path::Path;
    use std::time::Duration;

    use objc2::msg_send;
    use objc2::rc::{Retained, Weak};
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    use ardia_engine::NativeWindowHandle;
    use ardia_state::WindowId;
    use ardia_state::model::Frame;
    use ardia_state::windows::WindowKind;
    use ardia_ui::UtilityWindowKind;

    use super::{FrameChange, FrameSink, Placement, Rect};

    const FULL_SCREEN_MASK: usize = 1 << 14;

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

    fn ns(rect: Rect) -> NSRect {
        NSRect::new(NSPoint::new(rect.x, rect.y), NSSize::new(rect.w, rect.h))
    }

    fn class(name: &std::ffi::CStr) -> Option<&'static AnyClass> {
        AnyClass::get(name)
    }

    fn center() -> *mut AnyObject {
        unsafe { msg_send![objc2::class!(NSNotificationCenter), defaultCenter] }
    }

    fn app() -> *mut AnyObject {
        unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] }
    }

    pub fn use_defaults_dir(dir: Option<&Path>) {
        BOOK.with(|book| {
            let mut book = book.borrow_mut();
            book.defaults_dir = dir.map(Path::to_path_buf);
            book.defaults = None;
        });
    }

    fn bundle_id() -> String {
        unsafe {
            let bundle: *mut AnyObject = msg_send![objc2::class!(NSBundle), mainBundle];
            if bundle.is_null() {
                return "dev.ardia.browser".into();
            }
            let id: *mut NSString = msg_send![bundle, bundleIdentifier];
            if id.is_null() {
                "dev.ardia.browser".into()
            } else {
                (*id).to_string()
            }
        }
    }

    fn defaults() -> Option<Retained<AnyObject>> {
        if let Some(known) = BOOK.with(|book| book.borrow().defaults.clone()) {
            return Some(known);
        }
        let dir = BOOK.with(|book| book.borrow().defaults_dir.clone());
        let made: Option<Retained<AnyObject>> = unsafe {
            match dir {
                Some(dir) => {
                    let suite = dir.join("Preferences").join(bundle_id());
                    let name = NSString::from_str(&suite.to_string_lossy());
                    let alloc: *mut AnyObject = msg_send![objc2::class!(NSUserDefaults), alloc];
                    let made: *mut AnyObject = msg_send![alloc, initWithSuiteName: &*name];
                    Retained::from_raw(made)
                }
                None => msg_send![objc2::class!(NSUserDefaults), standardUserDefaults],
            }
        };
        let made = made?;
        BOOK.with(|book| book.borrow_mut().defaults = Some(made.clone()));
        Some(made)
    }

    fn saved_string(key: &str) -> Option<Retained<NSString>> {
        let defaults = defaults()?;
        let key = NSString::from_str(key);
        unsafe { msg_send![&*defaults, stringForKey: &*key] }
    }

    fn save_string(key: &str, value: &NSString) {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        unsafe {
            let _: () = msg_send![&*defaults, setObject: value, forKey: &*key];
        }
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
        unsafe {
            class(c"NSScreen").map_or(std::ptr::null_mut(), |class| msg_send![class, mainScreen])
        }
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
            let placed = super::little_frame(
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
            } else if let Some(last) = saved_string(super::LAST_FRAME_KEY) {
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
        let Some(delay) = super::report_delay(change, live) else {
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
        if !super::reportable(full_screen, has_parent) {
            return;
        }
        if records_last_frame
            && let Some(text) = unsafe { descriptor(Retained::as_ptr(&window).cast_mut()) }
        {
            save_string(super::LAST_FRAME_KEY, &text);
        }
        let size = [frame.size.width, frame.size.height];
        let fitted = super::fitted(fit, size);
        if !fitted {
            BOOK.with(|book| {
                if let Some(watched) = book.borrow_mut().watched.get_mut(&key) {
                    watched.fit = None;
                }
            });
        }
        sink(id, super::frame_of(rect(frame)), fitted);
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
                    records_last_frame: super::records_last_frame(kind),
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
            let min = super::interface_size(minimum, scale, visible_size(window));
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
        let name = super::aux_frame_key(kind)?;
        let saved = saved_string(name).and_then(|text| super::saved_frame(&text.to_string()));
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
            super::utility_placement(
                kind,
                saved,
                ardia_ui::scale::current(),
                visible,
                frame.origin.y + frame.size.height,
            )
        }
    }

    pub fn place_aux(native: *mut AnyObject, kind: UtilityWindowKind, focus: bool) -> bool {
        if native.is_null() || !on_main_thread() {
            return false;
        }
        restore_and_watch_aux(native, kind);
        unsafe {
            if focus {
                let _: () =
                    msg_send![native, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()];
            } else {
                let _: () = msg_send![native, orderFront: std::ptr::null_mut::<AnyObject>()];
            }
        }
        true
    }

    pub fn rescale_aux(native: *mut AnyObject, kind: UtilityWindowKind, was: f32, now: f32) {
        let Some((_, minimum)) = super::aux_sizes(kind) else {
            return;
        };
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
            let scaled = super::rescaled_content(
                [content.size.width, content.size.height],
                was,
                now,
                visible_size(native),
            );
            size_keeping_top(native, scaled);
            apply_min_size(native, minimum);
        }
    }

    pub fn restore_and_watch_aux(native: *mut AnyObject, kind: UtilityWindowKind) {
        let Some(name) = super::aux_frame_key(kind) else {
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
            if let Some((design, _)) = super::aux_sizes(kind) {
                let content =
                    super::interface_size(design, ardia_ui::scale::current(), visible_size(native));
                let _: () = msg_send![native, setContentSize: NSSize::new(content[0], content[1])];
            }
            let content: NSRect = msg_send![native, contentRectForFrameRect: {
                let f: NSRect = msg_send![native, frame];
                f
            }];
            match saved_string(name) {
                Some(saved) => {
                    let _: () = msg_send![native, setFrameFromString: &*saved];
                    if !super::aux_keeps_saved_size(kind) {
                        size_keeping_top(native, [content.size.width, content.size.height]);
                    }
                }
                None => {
                    let _: () = msg_send![native, center];
                }
            }
            if let Some((_, minimum)) = super::aux_sizes(kind) {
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
                                super::AUX_FRAME_SAVE_DELAY,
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
}

#[cfg(target_os = "macos")]
pub use mac::{flush, flush_all, saved_utility_placement, use_defaults_dir};

pub fn place_utility(handle: NativeWindowHandle, kind: UtilityWindowKind, focus: bool) -> bool {
    #[cfg(target_os = "macos")]
    return mac::place_aux(handle.0.cast(), kind, focus);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (handle, kind, focus);
        false
    }
}

pub fn rescale_utility(handle: NativeWindowHandle, kind: UtilityWindowKind, was: f32, now: f32) {
    #[cfg(target_os = "macos")]
    mac::rescale_aux(handle.0.cast(), kind, was, now);
    #[cfg(not(target_os = "macos"))]
    let _ = (handle, kind, was, now);
}

pub fn utility_native(window: &mut gpui::Window) -> Option<NativeWindowHandle> {
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        let native: *mut AnyObject = unsafe { msg_send![view, window] };
        (!native.is_null()).then(|| NativeWindowHandle(native.cast()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        None
    }
}

#[cfg(target_os = "macos")]
pub fn restore_minimized(window: NativeWindowHandle) {
    let window = unsafe { window.0.cast::<objc2_app_kit::NSWindow>().as_ref() };
    if let Some(window) = window
        && window.isMiniaturized()
    {
        window.deminiaturize(None);
    }
}

pub fn remember_utility_frame(window: &mut gpui::Window, kind: UtilityWindowKind) {
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        let native: *mut AnyObject = unsafe { msg_send![view, window] };
        mac::restore_and_watch_aux(native, kind);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, kind);
}

pub fn place(handle: NativeWindowHandle, placement: &Placement<'_>) -> Option<[f64; 2]> {
    #[cfg(target_os = "macos")]
    return mac::place(handle, placement);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (handle, placement);
        None
    }
}

pub fn watch(
    handle: NativeWindowHandle,
    window: WindowId,
    kind: WindowKind,
    fit: Option<[f64; 2]>,
    sink: FrameSink,
) {
    #[cfg(target_os = "macos")]
    mac::watch(handle, window, kind, fit, sink);
    #[cfg(not(target_os = "macos"))]
    let _ = (handle, window, kind, fit, sink);
}

#[cfg(not(target_os = "macos"))]
pub use ardia_ui::window::saved_frame::{flush, flush_all};

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn moves_and_resizes_wait_a_quarter_second_and_a_finished_live_resize_reports_at_once() {
        assert_eq!(
            report_delay(FrameChange::Moved, false),
            Some(Duration::from_millis(250))
        );
        assert_eq!(
            report_delay(FrameChange::Resized, false),
            Some(Duration::from_millis(250))
        );
        assert_eq!(
            report_delay(FrameChange::EndedLiveResize, false),
            Some(Duration::ZERO)
        );
        assert_eq!(report_delay(FrameChange::Moved, true), None);
        assert_eq!(report_delay(FrameChange::Resized, true), None);
        assert_eq!(AUX_FRAME_SAVE_DELAY, Duration::from_millis(300));
    }

    #[test]
    fn full_screen_and_child_windows_never_record_a_frame() {
        assert!(reportable(false, false));
        assert!(!reportable(true, false));
        assert!(!reportable(false, true));
    }

    #[test]
    fn only_a_size_the_app_placed_counts_as_fitted() {
        assert!(fitted(Some([900.0, 640.0]), [900.0, 640.0]));
        assert!(!fitted(Some([900.0, 640.0]), [901.0, 640.0]));
        assert!(!fitted(None, [900.0, 640.0]));
    }

    #[test]
    fn main_and_incognito_windows_remember_the_last_frame_little_ardia_doesnt() {
        assert!(records_last_frame(WindowKind::Main));
        assert!(records_last_frame(WindowKind::Incognito));
        assert!(!records_last_frame(WindowKind::LittleArdia));
    }

    #[test]
    fn settings_and_import_keep_their_frames_under_the_old_apps_names() {
        assert_eq!(
            aux_frame_key(UtilityWindowKind::Settings),
            Some("NSWindow Frame ArdiaSettings")
        );
        assert_eq!(
            aux_frame_key(UtilityWindowKind::Import),
            Some("NSWindow Frame ArdiaImport")
        );
        assert_eq!(aux_frame_key(UtilityWindowKind::Onboarding), None);
        assert_eq!(aux_frame_key(UtilityWindowKind::Intro), None);
        assert!(aux_keeps_saved_size(UtilityWindowKind::Settings));
        assert!(!aux_keeps_saved_size(UtilityWindowKind::Import));
        assert_eq!(ardia_ui::settings::SETTINGS_SIZE, [900.0, 660.0]);
        assert_eq!(ardia_ui::settings::SETTINGS_MIN_SIZE, [720.0, 480.0]);
        assert_eq!(ardia_ui::import::IMPORT_SIZE, [640.0, 600.0]);
    }

    #[test]
    fn little_ardia_opens_centred_in_the_visible_screen_at_its_saved_size() {
        let visible = rect(0.0, 33.0, 1512.0, 916.0);
        let placed = little_frame(visible, [900.0, 640.0], [420.0, 300.0]);
        assert_eq!(placed, rect(306.0, 171.0, 900.0, 640.0));
    }

    #[test]
    fn little_ardia_never_takes_more_than_four_fifths_of_the_screen() {
        let visible = rect(0.0, 0.0, 1000.0, 700.0);
        let placed = little_frame(visible, [2000.0, 2000.0], [420.0, 300.0]);
        assert_eq!(placed, rect(100.0, 70.0, 800.0, 560.0));
    }

    #[test]
    fn utility_windows_follow_interface_size_like_the_old_window_host() {
        assert_eq!(
            interface_size(ardia_ui::settings::SETTINGS_SIZE, 1.0, None),
            [900.0, 660.0]
        );
        assert_eq!(
            interface_size(ardia_ui::settings::SETTINGS_MIN_SIZE, 1.25, None),
            [900.0, 600.0]
        );
        assert_eq!(
            interface_size(
                ardia_ui::settings::SETTINGS_SIZE,
                1.5,
                Some([1200.0, 900.0])
            ),
            [1200.0, 900.0]
        );
        assert_eq!(
            rescaled_content([820.0, 640.0], 1.0, 1.25, None),
            [1025.0, 800.0]
        );
        assert_eq!(
            aux_sizes(UtilityWindowKind::Import),
            Some((ardia_ui::import::IMPORT_SIZE, ardia_ui::import::IMPORT_SIZE))
        );
        assert_eq!(aux_sizes(UtilityWindowKind::Onboarding), None);
    }

    #[test]
    fn little_ardia_keeps_its_minimum_and_stays_inside_a_tiny_screen() {
        let visible = rect(1512.0, 0.0, 400.0, 280.0);
        let placed = little_frame(visible, [100.0, 100.0], [420.0, 300.0]);
        assert_eq!(placed, rect(1512.0, 0.0, 400.0, 280.0));
    }
}
