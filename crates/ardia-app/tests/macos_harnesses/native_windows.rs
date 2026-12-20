pub(crate) fn run() {
    std::process::exit(macos::run());
}

mod macos {
    use std::sync::Arc;

    use ardia_app::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::{BrowserEngine, MockBrowserEngine, NativeWindowHandle};
    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::model::Frame;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::windows::WindowKind;
    use ardia_state::{BrowserState, BrowserStore, WindowId};
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    use crate::common::native::{Run, drain_main_queue, pump_until};

    fn window(x: f64, y: f64, w: f64, h: f64, style: usize) -> *mut AnyObject {
        unsafe {
            let alloc: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let rect = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
            let made: *mut AnyObject = msg_send![
                alloc,
                initWithContentRect: rect,
                styleMask: style,
                backing: 2usize,
                defer: false
            ];
            let _: () = msg_send![made, setReleasedWhenClosed: false];
            let _: () = msg_send![made, setAlphaValue: 0.0f64];
            made
        }
    }

    const TITLED: usize = 1 | 2 | 4 | 8;
    const UTILITY: usize = TITLED | (1 << 15);

    fn frame(window: *mut AnyObject) -> NSRect {
        unsafe { msg_send![window, frame] }
    }

    fn handle(window: *mut AnyObject) -> NativeWindowHandle {
        NativeWindowHandle(window.cast())
    }

    fn close(window: *mut AnyObject) {
        unsafe {
            let _: () = msg_send![window, close];
        }
    }

    fn main_placement() -> ardia_app::window_frames::Placement<'static> {
        ardia_app::window_frames::Placement {
            kind: WindowKind::Main,
            frame: None,
            display: None,
            little_size: [900.0, 640.0],
            pointer: None,
        }
    }

    fn quiet_sink() -> ardia_app::window_frames::FrameSink {
        std::rc::Rc::new(|_, _, _| {})
    }

    fn unstarted_coordinator() -> Arc<AppCoordinator> {
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("native-windows"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        AppCoordinator::new(store, engine, CoordinatorConfig::default())
    }

    fn coordinator() -> Arc<AppCoordinator> {
        let app = unstarted_coordinator();
        app.set_waker(|| {});
        app.start();
        app.pump();
        app
    }

    fn same_size(a: NSRect, b: NSRect) -> bool {
        a.size.width == b.size.width && a.size.height == b.size.height
    }

    fn content(window: *mut AnyObject) -> NSSize {
        unsafe {
            let frame: NSRect = msg_send![window, frame];
            let content: NSRect = msg_send![window, contentRectForFrameRect: frame];
            content.size
        }
    }

    fn min_size(window: *mut AnyObject) -> NSSize {
        unsafe { msg_send![window, contentMinSize] }
    }

    fn visible(window: *mut AnyObject) -> bool {
        unsafe { msg_send![window, isVisible] }
    }

    static FAKE_MINIMIZED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    static FAKE_DEMINIATURIZE_CALLS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    extern "C-unwind" fn fake_is_miniaturized(
        _this: *mut AnyObject,
        _cmd: objc2::runtime::Sel,
    ) -> objc2::runtime::Bool {
        objc2::runtime::Bool::new(FAKE_MINIMIZED.load(std::sync::atomic::Ordering::SeqCst))
    }

    extern "C-unwind" fn fake_deminiaturize(
        this: *mut AnyObject,
        _cmd: objc2::runtime::Sel,
        sender: *mut AnyObject,
    ) {
        FAKE_DEMINIATURIZE_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        FAKE_MINIMIZED.store(false, std::sync::atomic::Ordering::SeqCst);
        unsafe {
            let _: () = msg_send![this, orderFront: sender];
        }
    }

    fn minimizable_test_class() -> &'static objc2::runtime::AnyClass {
        objc2::runtime::AnyClass::get(c"ArdiaTestMinimizableWindow").unwrap_or_else(|| {
            let mut builder =
                objc2::runtime::ClassBuilder::new(c"ArdiaTestMinimizableWindow", class!(NSWindow))
                    .expect("a fresh class name");
            unsafe {
                builder.add_method(
                    objc2::sel!(isMiniaturized),
                    fake_is_miniaturized
                        as extern "C-unwind" fn(
                            *mut AnyObject,
                            objc2::runtime::Sel,
                        ) -> objc2::runtime::Bool,
                );
                builder.add_method(
                    objc2::sel!(deminiaturize:),
                    fake_deminiaturize
                        as extern "C-unwind" fn(
                            *mut AnyObject,
                            objc2::runtime::Sel,
                            *mut AnyObject,
                        ),
                );
            }
            builder.register()
        })
    }

    fn restore_minimized_destination(run: &mut Run) {
        use std::sync::atomic::Ordering;

        ardia_app::window_frames::restore_minimized(NativeWindowHandle(std::ptr::null_mut()));

        FAKE_MINIMIZED.store(false, Ordering::SeqCst);
        FAKE_DEMINIATURIZE_CALLS.store(0, Ordering::SeqCst);
        let tracked = window_of(minimizable_test_class());
        let sender = std::ptr::null::<AnyObject>();
        unsafe {
            let _: () = msg_send![tracked, setAnimationBehavior: 2isize];
            let _: () = msg_send![tracked, orderFront: sender];
        }
        ardia_app::window_frames::restore_minimized(handle(tracked));
        let ignored_non_minimized = FAKE_DEMINIATURIZE_CALLS.load(Ordering::SeqCst) == 0;

        unsafe {
            let _: () = msg_send![tracked, orderOut: sender];
        }
        FAKE_MINIMIZED.store(true, Ordering::SeqCst);
        ardia_app::window_frames::restore_minimized(handle(tracked));
        let restored_tracked = FAKE_DEMINIATURIZE_CALLS.load(Ordering::SeqCst) == 1
            && !FAKE_MINIMIZED.load(Ordering::SeqCst)
            && visible(tracked);
        close(tracked);

        let destination = window(100.0, 100.0, 700.0, 500.0, TITLED);
        unsafe {
            let _: () = msg_send![destination, setAnimationBehavior: 2isize];
            let _: () = msg_send![destination, orderFront: sender];
            let _: () = msg_send![destination, miniaturize: sender];
        }
        let minimized = || -> bool { unsafe { msg_send![destination, isMiniaturized] } };
        let was_minimized = pump_until(5, minimized);
        let restored_real = if was_minimized {
            ardia_app::window_frames::restore_minimized(handle(destination));
            pump_until(5, || !minimized() && visible(destination))
        } else {
            true
        };
        close(destination);

        run.check(
            "focusing a minimized destination restores its native window",
            ignored_non_minimized && restored_tracked && restored_real,
        );
    }

    fn top(window: *mut AnyObject) -> f64 {
        let f = frame(window);
        f.origin.y + f.size.height
    }

    fn primary_top() -> f64 {
        unsafe {
            let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
            let primary: *mut AnyObject = msg_send![screens, firstObject];
            let frame: NSRect = msg_send![primary, frame];
            frame.origin.y + frame.size.height
        }
    }

    fn visible_room(window: *mut AnyObject) -> Option<[f64; 2]> {
        unsafe {
            let mut screen: *mut AnyObject = msg_send![window, screen];
            if screen.is_null() {
                screen = msg_send![class!(NSScreen), mainScreen];
            }
            if screen.is_null() {
                return None;
            }
            let visible: NSRect = msg_send![screen, visibleFrame];
            Some([visible.size.width, visible.size.height])
        }
    }

    fn sized(size: NSSize, w: f64, h: f64) -> bool {
        size.width == w && size.height == h
    }

    fn screens() -> Vec<NSRect> {
        unsafe {
            let all: *mut AnyObject = msg_send![class!(NSScreen), screens];
            let count: usize = msg_send![all, count];
            (0..count)
                .map(|index| {
                    let screen: *mut AnyObject = msg_send![all, objectAtIndex: index];
                    msg_send![screen, frame]
                })
                .collect()
        }
    }

    fn same_rect(a: NSRect, b: NSRect) -> bool {
        a.origin.x == b.origin.x && a.origin.y == b.origin.y && same_size(a, b)
    }

    fn intro_cover(run: &mut Run) {
        let screens = screens();
        let Some(&target) = screens.get(1).or(screens.first()) else {
            run.check("the intro has a screen to cover", false);
            return;
        };
        let browser = window(
            target.origin.x + 40.0,
            target.origin.y + 40.0,
            500.0,
            400.0,
            TITLED,
        );
        unsafe {
            let _: () = msg_send![browser, orderFront: std::ptr::null_mut::<AnyObject>()];
        }
        let intro = window(0.0, 0.0, 400.0, 300.0, TITLED);
        let before = frame(intro);
        ardia_app::meadow::mac::cover_later(handle(intro));
        run.check(
            "covering the screen waits until the window is built",
            same_rect(frame(intro), before),
        );
        run.check(
            "the intro covers the screen the browser window is on",
            pump_until(5, || {
                let level: isize = unsafe { msg_send![intro, level] };
                same_rect(frame(intro), target) && level == ardia_app::meadow::COVER_LEVEL
            }),
        );
        close(intro);
        close(browser);
        drain_main_queue();
    }

    extern "C-unwind" fn always_standard(
        _this: *mut AnyObject,
        _cmd: objc2::runtime::Sel,
    ) -> *mut AnyObject {
        static STANDARD: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        *STANDARD.get_or_init(|| {
            let text = objc2_foundation::NSString::from_str("AXStandardWindow");
            objc2::rc::Retained::into_raw(text) as usize
        }) as *mut AnyObject
    }

    fn standard_only_class() -> &'static objc2::runtime::AnyClass {
        let mut builder =
            objc2::runtime::ClassBuilder::new(c"ArdiaTestStandardOnlyWindow", class!(NSWindow))
                .expect("a fresh class name");
        unsafe {
            builder.add_method(
                objc2::sel!(accessibilitySubrole),
                always_standard
                    as extern "C-unwind" fn(*mut AnyObject, objc2::runtime::Sel) -> *mut AnyObject,
            );
        }
        builder.register()
    }

    extern "C-unwind" fn always_ardia(_: *mut AnyObject, _: objc2::runtime::Sel) -> *mut AnyObject {
        Retained::autorelease_ptr(NSString::from_str("Ardia")).cast()
    }

    fn chromium_titled_class() -> &'static objc2::runtime::AnyClass {
        let mut builder =
            objc2::runtime::ClassBuilder::new(c"ArdiaTestChromiumTitledWindow", class!(NSWindow))
                .expect("a fresh class name");
        unsafe {
            builder.add_method(
                objc2::sel!(accessibilityTitle),
                always_ardia
                    as extern "C-unwind" fn(*mut AnyObject, objc2::runtime::Sel) -> *mut AnyObject,
            );
        }
        builder.register()
    }

    fn inheriting_class() -> &'static objc2::runtime::AnyClass {
        objc2::runtime::ClassBuilder::new(c"ArdiaTestInheritingWindow", class!(NSWindow))
            .expect("a fresh class name")
            .register()
    }

    extern "C-unwind" fn delegating_super_subrole(
        this: *mut AnyObject,
        cmd: objc2::runtime::Sel,
    ) -> *mut AnyObject {
        unsafe {
            let sup = objc2::ffi::objc_super {
                receiver: this,
                super_class: class!(NSWindow),
            };
            let send: unsafe extern "C-unwind" fn(
                *const objc2::ffi::objc_super,
                objc2::runtime::Sel,
            ) -> *mut AnyObject = std::mem::transmute(objc2::ffi::objc_msgSendSuper as *const ());
            send(&sup, cmd)
        }
    }

    fn super_calling_class() -> &'static objc2::runtime::AnyClass {
        let mut builder =
            objc2::runtime::ClassBuilder::new(c"ArdiaTestSuperSubroleWindow", class!(NSWindow))
                .expect("a fresh class name");
        unsafe {
            builder.add_method(
                objc2::sel!(accessibilitySubrole),
                delegating_super_subrole
                    as extern "C-unwind" fn(*mut AnyObject, objc2::runtime::Sel) -> *mut AnyObject,
            );
        }
        builder.register()
    }

    fn window_of(class: &objc2::runtime::AnyClass) -> *mut AnyObject {
        unsafe {
            let alloc: *mut AnyObject = msg_send![class, alloc];
            let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
            let made: *mut AnyObject = msg_send![
                alloc,
                initWithContentRect: rect,
                styleMask: TITLED,
                backing: 2usize,
                defer: false
            ];
            let _: () = msg_send![made, setReleasedWhenClosed: false];
            let _: () = msg_send![made, setAlphaValue: 0.0f64];
            made
        }
    }

    fn shown(window: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            let _: () = msg_send![window, orderFront: std::ptr::null::<AnyObject>()];
        }
        window
    }

    fn window_switcher_titles(run: &mut Run) {
        use ardia_app::window_roles::{
            accessibility_title_of, describe_browser_window, subrole_of,
        };
        let name = |window: *mut AnyObject, title: &str| unsafe {
            let _: () = msg_send![window, setTitle: &*NSString::from_str(title)];
        };
        let reads = |window: *mut AnyObject, title: &str| {
            accessibility_title_of(handle(window)).as_deref() == Some(title)
        };
        let class = chromium_titled_class();
        let first = shown(window_of(class));
        let second = shown(window_of(class));
        let little = shown(window_of(class));
        let other = shown(window_of(class));
        name(first, "First page");
        name(second, "Second page");
        name(little, "Little page");
        name(other, "DevTools");
        run.check(
            "a Chromium window answers Ardia to window switchers whatever its title",
            reads(first, "Ardia") && reads(second, "Ardia"),
        );
        describe_browser_window(handle(first), WindowKind::Main);
        describe_browser_window(handle(second), WindowKind::Incognito);
        describe_browser_window(handle(little), WindowKind::LittleArdia);
        run.check(
            "window switchers read each browser window's own title",
            reads(first, "First page") && reads(second, "Second page"),
        );
        run.check(
            "Little Ardia answers both its title and its floating subrole",
            reads(little, "Little page")
                && subrole_of(handle(little)).as_deref() == Some("AXFloatingWindow"),
        );
        name(first, "Moved on");
        run.check(
            "the title window switchers read follows the page",
            reads(first, "Moved on") && reads(second, "Second page"),
        );
        name(first, "");
        run.check(
            "a browser window with no title keeps Chromium's answer",
            reads(first, "Ardia"),
        );
        run.check(
            "a Chromium window Ardia didn't open keeps its own answer",
            reads(other, "Ardia"),
        );
        let plain = shown(window(0.0, 0.0, 700.0, 500.0, TITLED));
        name(plain, "Plain page");
        describe_browser_window(handle(plain), WindowKind::Main);
        run.check(
            "a plain AppKit browser window reads its title too",
            reads(plain, "Plain page"),
        );
        for made in [first, second, little, other, plain] {
            close(made);
        }
        drain_main_queue();
    }

    fn window_manager_roles(run: &mut Run) {
        use ardia_app::window_roles::{
            STANDARD_SUBROLE, WindowRole, browser_role, float_for_window_managers, subrole_of,
            utility_role,
        };
        use ardia_ui::UtilityWindowKind;
        let main = shown(window(0.0, 0.0, 700.0, 500.0, TITLED));
        let settings = shown(window(0.0, 0.0, 820.0, 640.0, TITLED));
        run.check(
            "a shown Settings window starts as AXStandardWindow, the subrole tiling window managers tile",
            subrole_of(handle(settings)).as_deref() == Some(STANDARD_SUBROLE),
        );
        float_for_window_managers(handle(settings), utility_role(UtilityWindowKind::Settings));
        run.check(
            "Settings answers AXDialog so tiling window managers float it",
            subrole_of(handle(settings)).as_deref() == Some("AXDialog"),
        );
        run.check(
            "the main window keeps AXStandardWindow and keeps tiling",
            subrole_of(handle(main)).as_deref() == Some(STANDARD_SUBROLE),
        );
        let answering = standard_only_class();
        let little = shown(window_of(answering));
        let other = shown(window_of(answering));
        float_for_window_managers(
            handle(little),
            browser_role(WindowKind::LittleArdia).unwrap_or(WindowRole::Floating),
        );
        run.check(
            "Little Ardia answers AXFloatingWindow even when its window class answers the subrole itself",
            subrole_of(handle(little)).as_deref() == Some("AXFloatingWindow"),
        );
        run.check(
            "an unmarked window of that class keeps its own answer",
            subrole_of(handle(other)).as_deref() == Some(STANDARD_SUBROLE),
        );
        let inheriting = inheriting_class();
        let inherited_marked = shown(window_of(inheriting));
        let inherited_unmarked = shown(window_of(inheriting));
        float_for_window_managers(handle(inherited_marked), WindowRole::Dialog);
        run.check(
            "a subclass hooked after NSWindow answers its marked subrole",
            subrole_of(handle(inherited_marked)).as_deref() == Some("AXDialog"),
        );
        run.check(
            "an unmarked subclass window after NSWindow is hooked keeps AXStandardWindow without recursing",
            subrole_of(handle(inherited_unmarked)).as_deref() == Some(STANDARD_SUBROLE),
        );
        let super_calling = super_calling_class();
        let super_marked = shown(window_of(super_calling));
        let super_unmarked = shown(window_of(super_calling));
        float_for_window_managers(handle(super_marked), WindowRole::Floating);
        run.check(
            "a super-calling subclass answers its marked subrole",
            subrole_of(handle(super_marked)).as_deref() == Some("AXFloatingWindow"),
        );
        run.check(
            "an unmarked super-calling subclass calls through to NSWindow without recursing",
            subrole_of(handle(super_unmarked)).as_deref() == Some(STANDARD_SUBROLE),
        );
        for made in [
            main,
            settings,
            little,
            other,
            inherited_marked,
            inherited_unmarked,
            super_marked,
            super_unmarked,
        ] {
            close(made);
        }
        drain_main_queue();
    }

    fn utility_windows(run: &mut Run) {
        use ardia_app::window_frames::{place_utility, rescale_utility};
        use ardia_ui::UtilityWindowKind;
        let settings = window(0.0, 0.0, 820.0, 641.0, UTILITY);
        let hidden_until_placed = !visible(settings);
        let shown = place_utility(handle(settings), UtilityWindowKind::Settings, false);
        let [width, height] = ardia_ui::settings::SETTINGS_SIZE.map(f64::from);
        let [min_width, min_height] = ardia_ui::settings::SETTINGS_MIN_SIZE.map(f64::from);
        run.check(
            "Settings opens at its default size with its minimum enforced and shows once placed",
            hidden_until_placed
                && shown
                && visible(settings)
                && sized(content(settings), width, height)
                && sized(min_size(settings), min_width, min_height),
        );
        let placed = frame(settings);
        let moved = NSRect::new(
            NSPoint::new(placed.origin.x + 30.0, placed.origin.y + 10.0),
            NSSize::new(placed.size.width - 60.0, placed.size.height - 40.0),
        );
        unsafe {
            let _: () = msg_send![settings, setFrame: moved, display: false];
        }
        run.check(
            "Settings saves the moved frame before closing",
            pump_until(5, || {
                ardia_app::window_frames::saved_utility_placement(UtilityWindowKind::Settings)
                    .and_then(|placement| placement.origin)
                    .is_some_and(|[x, _]| f64::from(x) == moved.origin.x)
            }),
        );
        close(settings);
        let again = window(0.0, 0.0, 820.0, 641.0, UTILITY);
        place_utility(handle(again), UtilityWindowKind::Settings, false);
        let reopened = frame(again);
        run.check(
            "a reopened Settings comes back at the frame it was left at",
            reopened.origin.x == moved.origin.x
                && reopened.origin.y == moved.origin.y
                && same_size(reopened, moved),
        );
        close(again);
        let placement =
            ardia_app::window_frames::saved_utility_placement(UtilityWindowKind::Settings);
        let opened_at = placement.and_then(|placement| {
            let [x, y] = placement.origin?;
            let [w, h] = placement.size.map(f64::from);
            Some(window(
                f64::from(x),
                primary_top() - f64::from(y) - h,
                w,
                h,
                UTILITY,
            ))
        });
        let first_frame = opened_at.map(frame);
        if let Some(opened) = opened_at {
            place_utility(handle(opened), UtilityWindowKind::Settings, false);
        }
        run.check(
            "Settings opens at the frame it was left at, so placing it moves nothing",
            opened_at.zip(first_frame).is_some_and(|(opened, first)| {
                let placed = frame(opened);
                placed.origin.x == first.origin.x
                    && placed.origin.y == first.origin.y
                    && same_size(placed, first)
                    && placed.origin.x == moved.origin.x
                    && placed.origin.y == moved.origin.y
                    && same_size(placed, moved)
            }),
        );
        if let Some(opened) = opened_at {
            close(opened);
        }
        ardia_ui::scale::set(1.25);
        let import = window(0.0, 0.0, 640.0, 600.0, UTILITY);
        place_utility(handle(import), UtilityWindowKind::Import, false);
        let room = visible_room(import);
        let scaled =
            ardia_app::window_frames::interface_size(ardia_ui::import::IMPORT_SIZE, 1.25, room);
        run.check(
            "Interface Size scales Import's size and minimum, up to what the screen holds",
            sized(content(import), scaled[0], scaled[1])
                && sized(min_size(import), scaled[0], scaled[1]),
        );
        let kept_top = top(import);
        ardia_ui::scale::set(1.0);
        rescale_utility(handle(import), UtilityWindowKind::Import, 1.25, 1.0);
        let minimum =
            ardia_app::window_frames::interface_size(ardia_ui::import::IMPORT_SIZE, 1.0, room);
        let back = ardia_app::window_frames::rescaled_content(scaled, 1.25, 1.0, room);
        let back = [back[0].max(minimum[0]), back[1].max(minimum[1])];
        run.check(
            "a changed Interface Size resizes an open window around its top edge",
            sized(content(import), back[0], back[1])
                && sized(min_size(import), minimum[0], minimum[1])
                && top(import) == kept_top,
        );
        close(import);
        drain_main_queue();
    }

    fn window_frames_released_on_close(run: &mut Run) {
        use ardia_app::window_frames::place_utility;
        use ardia_ui::UtilityWindowKind;
        use objc2::rc::{Retained, Weak, autoreleasepool};
        use std::cell::Cell;
        use std::rc::Rc;

        let reported_frame = Rc::new(Cell::new(None));
        let reported_sink = reported_frame.clone();
        let closing_id = WindowId::new("window-frames-close-sync");
        let sink_id = closing_id.clone();
        let sink: ardia_app::window_frames::FrameSink = Rc::new(move |window, reported, _| {
            if window == sink_id {
                reported_sink.set(Some(reported));
            }
        });
        let (closed_flushed_synchronously, expected_frame, main_gone) = autoreleasepool(|_| {
            let owned = unsafe {
                Retained::from_raw(window(140.0, 140.0, 720.0, 520.0, TITLED)).expect("window")
            };
            let raw = Retained::as_ptr(&owned).cast_mut();
            let weak = Weak::from_retained(&owned);
            ardia_app::window_frames::place(handle(raw), &main_placement());
            ardia_app::window_frames::watch(
                handle(raw),
                closing_id.clone(),
                WindowKind::Main,
                None,
                sink,
            );
            let moved = NSRect::new(NSPoint::new(180.0, 160.0), NSSize::new(760.0, 540.0));
            unsafe {
                let _: () = msg_send![raw, setFrame: moved, display: false];
            }
            let expected = frame(raw);
            close(raw);
            let still_pending = ardia_app::window_frames::flush(&closing_id);
            drop(owned);
            (
                !still_pending,
                Frame::new(
                    expected.origin.x,
                    expected.origin.y,
                    expected.size.width,
                    expected.size.height,
                ),
                weak,
            )
        });
        let main_deallocated = main_gone.load().is_none();
        let successor = window(200.0, 200.0, 720.0, 520.0, TITLED);
        ardia_app::window_frames::place(handle(successor), &main_placement());
        ardia_app::window_frames::flush_all();

        let aux_gone = autoreleasepool(|_| {
            let owned = unsafe {
                Retained::from_raw(window(0.0, 0.0, 820.0, 640.0, UTILITY)).expect("aux window")
            };
            let raw = Retained::as_ptr(&owned).cast_mut();
            let weak = Weak::from_retained(&owned);
            place_utility(handle(raw), UtilityWindowKind::Settings, false);
            let moved = NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(820.0, 640.0));
            unsafe {
                let _: () = msg_send![raw, setFrame: moved, display: false];
            }
            close(raw);
            drop(owned);
            weak
        });
        let aux_deallocated = aux_gone.load().is_none();

        let dropped_id = WindowId::new("window-frames-drop-without-close");
        let dropped_sink: ardia_app::window_frames::FrameSink = Rc::new(|_, _, _| {});
        let dropped_gone = autoreleasepool(|_| {
            let owned = unsafe {
                Retained::from_raw(window(240.0, 240.0, 700.0, 500.0, TITLED)).expect("window")
            };
            let raw = Retained::as_ptr(&owned).cast_mut();
            let weak = Weak::from_retained(&owned);
            ardia_app::window_frames::place(handle(raw), &main_placement());
            ardia_app::window_frames::watch(
                handle(raw),
                dropped_id.clone(),
                WindowKind::Main,
                None,
                dropped_sink,
            );
            drop(owned);
            weak
        });
        let dropped_deallocated = dropped_gone.load().is_none();
        let after_dead = window(260.0, 260.0, 700.0, 500.0, TITLED);
        ardia_app::window_frames::place(handle(after_dead), &main_placement());
        let flushed_dead = ardia_app::window_frames::flush(&dropped_id);

        let timer_dead_id = WindowId::new("window-frames-timer-dead");
        let timer_dead_sink: ardia_app::window_frames::FrameSink = Rc::new(|_, _, _| {});
        let timer_dead_gone = autoreleasepool(|_| {
            let owned = unsafe {
                Retained::from_raw(window(280.0, 280.0, 700.0, 500.0, TITLED)).expect("window")
            };
            let raw = Retained::as_ptr(&owned).cast_mut();
            let weak = Weak::from_retained(&owned);
            ardia_app::window_frames::watch(
                handle(raw),
                timer_dead_id.clone(),
                WindowKind::Main,
                None,
                timer_dead_sink,
            );
            drop(owned);
            weak
        });
        let timer_dead_deallocated = timer_dead_gone.load().is_none();
        drain_main_queue();
        let flushed_timer_dead = ardia_app::window_frames::flush(&timer_dead_id);
        ardia_app::window_frames::flush_all();
        close(successor);
        close(after_dead);
        drain_main_queue();
        run.check(
            "closing and freeing a watched or utility window cleans up synchronously without touching freed handles",
            closed_flushed_synchronously
                && reported_frame.get() == Some(expected_frame)
                && main_deallocated
                && aux_deallocated
                && dropped_deallocated
                && !flushed_dead
                && timer_dead_deallocated
                && !flushed_timer_dead,
        );
    }

    fn hidden_page_shelves(run: &mut Run) {
        use ardia_app::hidden_pages::mac;
        use ardia_engine::EngineTabId;
        use objc2::rc::{Retained, Weak, autoreleasepool};
        use std::ffi::c_void;

        let view = || -> Retained<AnyObject> { unsafe { msg_send![class!(NSView), new] } };
        let ptr =
            |v: &Retained<AnyObject>| -> *mut c_void { Retained::as_ptr(v).cast_mut().cast() };
        let host = view();
        let dropped = autoreleasepool(|_| {
            let page = view();
            mac::park(
                ptr(&host),
                EngineTabId::from_raw(41).unwrap(),
                ptr(&page),
                false,
            );
            unsafe {
                let _: () = msg_send![&*page, removeFromSuperview];
            }
            Weak::from_retained(&page)
        });
        run.check(
            "a parked page the engine took off its shelf stays alive while it is listed",
            dropped.load().is_some(),
        );
        autoreleasepool(|_| mac::release_closed(|_| false));
        run.check(
            "releasing a closed tab's parked page lets it go",
            mac::parked_count() == 0 && dropped.load().is_none(),
        );
        let replaced = autoreleasepool(|_| {
            let first = view();
            let second = view();
            let tab = EngineTabId::from_raw(42).unwrap();
            mac::park(ptr(&host), tab, ptr(&first), false);
            mac::park(ptr(&host), tab, ptr(&second), false);
            (Weak::from_retained(&first), Weak::from_retained(&second))
        });
        run.check(
            "re-parking a tab replaces and releases its previous parked view",
            mac::parked_count() == 1 && replaced.0.load().is_none() && replaced.1.load().is_some(),
        );
        autoreleasepool(|_| mac::release_closed(|_| false));
        autoreleasepool(|_| mac::forget_host(ptr(&host)));

        let rect =
            |x: f64, y: f64, w: f64, h: f64| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let framed = |v: &Retained<AnyObject>| -> NSRect { unsafe { msg_send![&**v, frame] } };
        let area_host = view();
        let slot = view();
        let shown = view();
        let parked = view();
        unsafe {
            let _: () = msg_send![&*area_host, setFrame: rect(0.0, 0.0, 1280.0, 800.0)];
            let _: () = msg_send![&*slot, setFrame: rect(199.0, 0.0, 1081.0, 741.0)];
            let _: () = msg_send![&*area_host, addSubview: &*slot];
            let _: () = msg_send![&*slot, addSubview: &*shown];
        }
        mac::follow_shown_pages(ptr(&area_host), &[ptr(&shown)]);
        mac::park(
            ptr(&area_host),
            EngineTabId::from_raw(44).unwrap(),
            ptr(&parked),
            false,
        );
        run.check(
            "a parked background page lays out at the window's page area, not the whole window",
            framed(&parked).size == NSSize::new(1081.0, 741.0)
                && mac::shelf_frame(ptr(&area_host)) == Some(rect(199.0, 0.0, 1081.0, 741.0)),
        );
        unsafe {
            let _: () = msg_send![&*slot, setFrame: rect(240.0, 0.0, 801.0, 641.0)];
        }
        run.check(
            "a parked background page follows the page area when the shown page's slot moves or resizes",
            framed(&parked).size == NSSize::new(801.0, 641.0)
                && mac::shelf_frame(ptr(&area_host)) == Some(rect(240.0, 0.0, 801.0, 641.0)),
        );
        unsafe {
            let _: () = msg_send![&*slot, setFrame: rect(240.0, 0.0, 0.0, 0.0)];
        }
        run.check(
            "a collapsed or unplaced slot keeps the last page area instead of a zero-sized page",
            framed(&parked).size == NSSize::new(801.0, 641.0),
        );
        autoreleasepool(|_| mac::release_closed(|_| false));
        autoreleasepool(|_| mac::forget_host(ptr(&area_host)));
        unsafe {
            let _: () = msg_send![&*slot, setFrame: rect(0.0, 0.0, 500.0, 500.0)];
        }
        run.check(
            "forgetting a window's shelf stops following its shown page",
            mac::shelf_count() == 0 && mac::shelf_frame(ptr(&area_host)).is_none(),
        );

        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("native-shelves"),
        ));
        let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        app.pump();
        let opened = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://shelf.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        app.pump();
        let Some(engine_window) = app.engine_window(&opened) else {
            run.check("the engine opened the window", false);
            return;
        };
        let native = window(40.0, 40.0, 500.0, 400.0, TITLED);
        let host = view();
        let held = autoreleasepool(|_| {
            let page = view();
            app.host_engine_window(
                engine_window,
                ardia_engine::NativeWindow::borrowed(handle(native)),
                ardia_engine::NativeView::borrowed(ardia_engine::NativeViewHandle(ptr(&host))),
            );
            mac::park(
                ptr(&host),
                EngineTabId::from_raw(42).unwrap(),
                ptr(&page),
                false,
            );
            Weak::from_retained(&page)
        });
        autoreleasepool(|_| {
            mock.emit(ardia_engine::EngineEvent::WindowClosed {
                window: engine_window,
            });
            app.pump();
            app.pump();
        });
        let subviews: usize = unsafe {
            let list: *mut AnyObject = msg_send![&*host, subviews];
            msg_send![list, count]
        };
        run.check(
            "a window the engine closed drops its shelf and the pages parked on it",
            mac::parked_count() == 0
                && mac::shelf_count() == 0
                && subviews == 0
                && held.load().is_none(),
        );
        app.begin_shutdown();
        close(native);

        let drop_host = view();
        let drop_native = window(60.0, 60.0, 500.0, 400.0, TITLED);
        let dropped_with_shelf = autoreleasepool(|_| {
            let app = unstarted_coordinator();
            let engine_window = ardia_engine::EngineWindowId::from_raw(43).unwrap();
            let page = view();
            app.host_engine_window(
                engine_window,
                ardia_engine::NativeWindow::borrowed(handle(drop_native)),
                ardia_engine::NativeView::borrowed(ardia_engine::NativeViewHandle(ptr(&drop_host))),
            );
            mac::park(
                ptr(&drop_host),
                EngineTabId::from_raw(43).unwrap(),
                ptr(&page),
                false,
            );
            let weak = Weak::from_retained(&page);
            assert_eq!(mac::shelf_count(), 1);
            assert_eq!(mac::parked_count(), 1);
            app.begin_shutdown();
            drop(Arc::try_unwrap(app).expect("the shelf fixture owns the coordinator"));
            weak
        });
        run.check(
            "dropping a coordinator with a populated shelf releases its shelf and parked pages",
            mac::parked_count() == 0
                && mac::shelf_count() == 0
                && dropped_with_shelf.load().is_none(),
        );
        close(drop_native);
    }

    pub fn run() -> i32 {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: bool = msg_send![app, setActivationPolicy: 1isize];
        }
        let scratch =
            std::env::temp_dir().join(format!("ardia-native-windows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _ = std::fs::create_dir_all(&scratch);
        ardia_app::window_frames::use_defaults_dir(Some(&scratch));
        let mut run = Run {
            failures: Vec::new(),
            passed: 0,
        };

        let first = window(100.0, 100.0, 700.0, 500.0, TITLED);
        ardia_app::window_frames::place(handle(first), &main_placement());
        ardia_app::window_frames::watch(
            handle(first),
            WindowId::new("native-first"),
            WindowKind::Main,
            None,
            quiet_sink(),
        );
        let second = window(0.0, 0.0, 400.0, 300.0, TITLED);
        ardia_app::window_frames::place(handle(second), &main_placement());
        run.check(
            "a new window cascades from the window placed before it",
            same_size(frame(second), frame(first)),
        );
        close(second);
        close(first);
        drain_main_queue();

        let acted = window(200.0, 200.0, 640.0, 480.0, TITLED);
        let before = frame(acted);
        ardia_app::acted_full_screen::act(handle(acted), true);
        close(acted);
        drain_main_queue();
        let after = frame(acted);
        run.check(
            "a full screen act queued before its window closed never runs",
            same_size(before, after) && before.origin.x == after.origin.x,
        );

        let utility = window(400.0, 400.0, 500.0, 400.0, TITLED);
        let fixed = window(450.0, 450.0, 500.0, 400.0, 1 | 4 | 8);
        unsafe {
            let _: () = msg_send![utility, orderFront: std::ptr::null::<AnyObject>()];
            let _: () = msg_send![fixed, orderFront: std::ptr::null::<AnyObject>()];
        }
        run.check(
            "foreign windows appear",
            pump_until(5, || visible(utility) && visible(fixed)),
        );
        let closed = ardia_engine::macos::platform::close_foreign_window(handle(utility));
        let kept = !ardia_engine::macos::platform::close_foreign_window(handle(fixed));
        run.check(
            "Close Tab with a closable window that isn't a browser window in front closes that window",
            closed && pump_until(5, || !visible(utility)),
        );
        run.check(
            "Close Tab leaves a window that can't close alone",
            kept && visible(fixed),
        );
        {
            use objc2::runtime::NSObjectProtocol;
            use objc2::{ClassType, MainThreadMarker, MainThreadOnly, define_class};
            use objc2_app_kit::NSWindow;

            define_class!(
                #[unsafe(super(NSWindow))]
                #[thread_kind = MainThreadOnly]
                #[name = "ArdiaNativeTestFullScreenWindow"]
                struct FakeFullScreenWindow;

                unsafe impl NSObjectProtocol for FakeFullScreenWindow {}
            );

            if let Some(mtm) = MainThreadMarker::new() {
                let fs_rect = NSRect::new(NSPoint::new(420.0, 420.0), NSSize::new(500.0, 400.0));
                let fs_window: *mut AnyObject = unsafe {
                    let alloc: *mut AnyObject = msg_send![FakeFullScreenWindow::class(), alloc];
                    let made: *mut AnyObject = msg_send![
                        alloc,
                        initWithContentRect: fs_rect,
                        styleMask: TITLED,
                        backing: 2usize,
                        defer: false
                    ];
                    let _: () = msg_send![made, setReleasedWhenClosed: false];
                    let _: () = msg_send![made, setAlphaValue: 0.0f64];
                    let _: () = msg_send![made, orderFront: std::ptr::null::<AnyObject>()];
                    made
                };
                let _ = mtm;
                run.check(
                    "the full-screen window appears",
                    pump_until(5, || visible(fs_window)),
                );
                let swallowed =
                    ardia_engine::macos::platform::close_foreign_window(handle(fs_window));
                drain_main_queue();
                run.check(
                    "Close Tab does not swallow a WebKit full-screen window as a foreign window",
                    !swallowed && visible(fs_window),
                );
                close(fs_window);
                drain_main_queue();
                unsafe {
                    let _: () = msg_send![fs_window, release];
                }
            }
        }
        let not_a_window: *mut AnyObject = unsafe { msg_send![class!(NSObject), new] };
        let detached = window(500.0, 500.0, 300.0, 200.0, TITLED);
        let gone = handle(detached);
        unsafe {
            let _: () = msg_send![detached, setReleasedWhenClosed: true];
            let _: () = msg_send![detached, close];
        }
        drain_main_queue();
        run.check(
            "closing a foreign window refuses a handle that isn't one of the app's windows",
            !ardia_engine::macos::platform::close_foreign_window(handle(not_a_window))
                && !ardia_engine::macos::platform::close_foreign_window(gone)
                && !ardia_engine::macos::platform::close_foreign_window(NativeWindowHandle(
                    std::ptr::dangling_mut(),
                )),
        );
        unsafe {
            let _: () = msg_send![not_a_window, release];
        }
        close(fixed);
        drain_main_queue();

        let app = coordinator();
        let opened = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://frames.example/".into()),
                frame: None,
            })
            .expect("window")
            .window
            .expect("window id");
        app.pump();
        let tab = app
            .store()
            .snapshot()
            .window(opened.as_str())
            .expect("window")
            .tab_ids[0]
            .clone();
        let native = window(300.0, 300.0, 800.0, 600.0, TITLED);
        let reporter = app.weak();
        let sink: ardia_app::window_frames::FrameSink =
            std::rc::Rc::new(move |window, frame, fitted| {
                if let Some(app) = reporter.upgrade() {
                    let _ = app.dispatch_action(Action::SetWindowFrame {
                        window,
                        frame: Some(frame),
                        maximized: false,
                        fitted,
                    });
                }
            });
        ardia_app::window_frames::watch(handle(native), opened, WindowKind::Main, None, sink);
        drain_main_queue();
        let moved = NSRect::new(NSPoint::new(320.0, 280.0), NSSize::new(900.0, 650.0));
        unsafe {
            let _: () = msg_send![native, setFrame: moved, display: false];
        }
        let _ = ardia_app::close_warnings::without_warnings(|| {
            app.dispatch_action(Action::CloseTabs {
                tabs: vec![tab],
                last_closes_window: true,
            })
        });
        let recorded = app
            .store()
            .snapshot()
            .closed
            .windows
            .last()
            .and_then(|closed| closed.window.frame);
        run.check(
            "closing a window's last tab keeps its latest frame in Recently Closed",
            recorded == Some(Frame::new(320.0, 280.0, 900.0, 650.0)),
        );
        close(native);
        drain_main_queue();

        utility_windows(&mut run);
        restore_minimized_destination(&mut run);
        window_manager_roles(&mut run);
        window_switcher_titles(&mut run);
        window_frames_released_on_close(&mut run);
        intro_cover(&mut run);
        hidden_page_shelves(&mut run);

        let _ = std::fs::remove_dir_all(&scratch);
        eprintln!("{} passed, {} failed", run.passed, run.failures.len());
        if run.failures.is_empty() { 0 } else { 1 }
    }
}
