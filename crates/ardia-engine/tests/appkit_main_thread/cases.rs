mod appkit {
    use std::ffi::c_void;
    use std::path::PathBuf;

    use ardia_engine::macos::dialogs::{Alert, FilePanel};
    use ardia_engine::macos::menu::{MenuContext, ProfileEntry, dia_menu_bar};
    use ardia_engine::macos::{missing_classes, platform, retain_window};
    use ardia_engine::{Modifiers, NativeWindow, NativeWindowHandle};
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use serde_json::{Value, json};

    type Check = fn(MainThreadMarker) -> Result<(), String>;

    fn ensure(condition: bool, what: impl Into<String>) -> Result<(), String> {
        if condition { Ok(()) } else { Err(what.into()) }
    }

    fn context() -> MenuContext {
        MenuContext {
            app_name: "Ardia".into(),
            profiles: vec![
                ProfileEntry {
                    id: "p1".into(),
                    title: "Personal".into(),
                    current: true,
                    swatch: 0x3478C6,
                },
                ProfileEntry {
                    id: "p2".into(),
                    title: "Work".into(),
                    current: false,
                    swatch: 0xB15974,
                },
            ],
            ..MenuContext::default()
        }
    }

    fn find<'a>(items: &'a Value, title: &str) -> Option<&'a Value> {
        items
            .as_array()?
            .iter()
            .find(|item| item["title"] == json!(title))
    }

    fn menu_bar_materializes_through_appkit(_: MainThreadMarker) -> Result<(), String> {
        let described = dia_menu_bar(&context())
            .build_and_describe()
            .map_err(|e| e.to_string())?;
        let menus = described["menus"].as_array().ok_or("no menus")?;
        let titles: Vec<&str> = menus
            .iter()
            .filter_map(|menu| menu["title"].as_str())
            .collect();
        ensure(
            titles
                == [
                    "Ardia",
                    "File",
                    "Edit",
                    "View",
                    "Tabs",
                    "Bookmarks",
                    "History",
                    "Extensions",
                    "Window",
                    "Help",
                ],
            format!("menu titles {titles:?}"),
        )?;
        ensure(
            described["services"] == json!(true)
                && described["windows"] == json!(true)
                && described["help"] == json!(true),
            "menu roles",
        )?;
        let new_tab = find(&menus[1]["items"], "New Tab").ok_or("File › New Tab")?;
        ensure(
            new_tab["key"] == json!("t") && new_tab["modifiers"] == json!(Modifiers::COMMAND.0),
            format!("New Tab shortcut {new_tab}"),
        )?;
        ensure(
            new_tab["action"] == json!("perform:") && new_tab["command"] == json!("newTab"),
            "New Tab routes to the engine",
        )?;
        let hide = find(&menus[0]["items"], "Hide Ardia").ok_or("Ardia › Hide")?;
        ensure(
            hide["action"] == json!("hide:") && hide["kind"] == json!("standard"),
            "Hide uses AppKit",
        )?;
        let window_items = &menus[8]["items"];
        let profiles = find(window_items, "Profiles").ok_or("Window › Profiles")?;
        let personal = find(&profiles["items"], "Personal").ok_or("Profiles › Personal")?;
        ensure(
            personal["checked"] == json!(true),
            "the current profile is checked",
        )?;
        let work = find(&profiles["items"], "Work").ok_or("Profiles › Work")?;
        ensure(
            personal["hasImage"] == json!(true) && work["hasImage"] == json!(true),
            "current and alternate profiles have a color swatch",
        )?;
        let email =
            find(&menus[1]["items"], "Email Page Location").ok_or("File › Email Page Location")?;
        ensure(email["hidden"] == json!(true), "hidden items stay hidden")?;
        let switcher = find(&menus[4]["items"], "Tab Switcher (forward)")
            .ok_or("Tabs › Tab Switcher (forward)")?;
        ensure(
            switcher["key"] == json!("\u{9}")
                && switcher["modifiers"] == json!(Modifiers::CONTROL.0)
                && switcher["hidden"] == json!(true),
            format!("the tab switcher keeps ⌃Tab on a hidden item {switcher}"),
        )?;
        let mut dead = Vec::new();
        collect_dead_hidden_keys(&described["menus"], &mut dead);
        ensure(
            dead.is_empty(),
            format!("hidden items whose shortcut never fires: {dead:?}"),
        )?;
        Ok(())
    }

    fn collect_dead_hidden_keys(items: &Value, dead: &mut Vec<String>) {
        for item in items.as_array().into_iter().flatten() {
            if item["hidden"] == json!(true)
                && item["key"].as_str().is_some_and(|key| !key.is_empty())
                && item["keyWhenHidden"] != json!(true)
            {
                dead.push(item["title"].as_str().unwrap_or("").to_owned());
            }
            collect_dead_hidden_keys(&item["items"], dead);
        }
    }

    fn alerts_materialize_with_the_right_buttons(_: MainThreadMarker) -> Result<(), String> {
        let described = Alert::confirm(
            "Close 3 tabs?",
            "They move to History.",
            "Close Tabs",
            "Cancel",
        )
        .destructive()
        .describe()
        .map_err(|e| e.to_string())?;
        let buttons = described["buttons"].as_array().ok_or("no buttons")?;
        ensure(buttons.len() == 2, "two buttons")?;
        ensure(
            buttons[0]["title"] == json!("Close Tabs") && buttons[0]["destructive"] == json!(true),
            "the confirm button is destructive",
        )?;
        ensure(
            buttons[1]["key"] == json!("\u{1b}") && described["cancel"] == json!(1),
            "Escape cancels",
        )?;
        let prompt = Alert::prompt("Rename Tab", "", "Inbox", "Name", "Rename")
            .describe()
            .map_err(|e| e.to_string())?;
        ensure(
            prompt["field"]["value"] == json!("Inbox"),
            "the prompt keeps its value",
        )?;
        Ok(())
    }

    fn engine_classes_are_absent_without_the_framework(_: MainThreadMarker) -> Result<(), String> {
        let missing = missing_classes();
        ensure(missing.len() == 5, format!("missing {missing:?}"))
    }

    fn long_prompt_values_scroll_on_one_line(_: MainThreadMarker) -> Result<(), String> {
        let url = "https://example.com/projects/reading-list/archive/2026/december?view=all";
        let described = Alert::prompt("Edit Pinned Page", "", url, "Enter Pinned URL", "Save")
            .describe()
            .map_err(|e| e.to_string())?;
        let field = &described["field"];
        ensure(field["value"] == json!(url), "the field keeps the full URL")?;
        ensure(
            field["singleLine"] == json!(true)
                && field["scrollable"] == json!(true)
                && field["wraps"] == json!(false)
                && field["width"].as_f64() == Some(340.0),
            format!("expected a 340 pt horizontally scrolling single-line field, got {field}"),
        )
    }

    fn background_guard_keeps_test_instances_from_activating(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        let app = NSApplication::sharedApplication(mtm);
        platform::install_background_guard().map_err(|e| e.to_string())?;
        platform::install_background_guard().map_err(|e| e.to_string())?;
        ensure(
            platform::background_guard_installed(),
            "the guard reports itself",
        )?;
        ensure(
            app.activationPolicy() == NSApplicationActivationPolicy::Prohibited,
            "the app is prohibited from activating",
        )?;
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        ensure(
            app.activationPolicy() == NSApplicationActivationPolicy::Prohibited,
            "a later Regular policy is refused",
        )?;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 200.0));
        let window: Retained<NSWindow> = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                true,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setLevel(3);
        let forged =
            NativeWindow::borrowed(NativeWindowHandle(Retained::as_ptr(&window) as *mut c_void));
        ensure(
            platform::window_levels(&forged).is_err(),
            "borrowed handles are refused",
        )?;
        let handle = unsafe { retain_window(Retained::as_ptr(&window) as *mut c_void) }
            .ok_or("no window")?;
        ensure(handle.is_owned(), "retained handles are owned")?;
        let (asked, actual) = platform::window_levels(&handle).map_err(|e| e.to_string())?;
        ensure(
            asked == 3,
            format!("the window still reports its level ({asked})"),
        )?;
        ensure(
            actual < 0,
            format!("the window really sits below the owner's windows ({actual})"),
        )?;
        Ok(())
    }

    mod unhides {
        use std::sync::{Mutex, OnceLock};

        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject, Sel};
        use objc2::{ClassType, msg_send, sel};
        use objc2_foundation::NSString;

        pub type Event = (String, bool, bool);

        static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());

        extern "C-unwind" fn observed(_: &NSObject, _: Sel, note: *mut AnyObject) {
            let name_obj: *mut NSString = unsafe { msg_send![note, name] };
            let name = if name_obj.is_null() {
                String::new()
            } else {
                unsafe { (*name_obj).to_string() }
            };
            let app: *mut AnyObject =
                unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] };
            let hidden: bool = unsafe { msg_send![app, isHidden] };
            let active: bool = unsafe { msg_send![app, isActive] };
            if let Ok(mut events) = EVENTS.lock() {
                events.push((name, hidden, active));
            }
        }

        fn observer_class() -> &'static AnyClass {
            static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
            CLASS.get_or_init(|| {
                let mut builder =
                    ClassBuilder::new(c"ArdiaHideOrderObserver", NSObject::class()).unwrap();
                unsafe {
                    builder.add_method(sel!(observed:), observed as extern "C-unwind" fn(_, _, _));
                }
                builder.register()
            })
        }

        pub struct Recorder {
            observer: Retained<AnyObject>,
        }

        impl Recorder {
            pub fn start() -> Self {
                if let Ok(mut events) = EVENTS.lock() {
                    events.clear();
                }
                let observer: Retained<AnyObject> = unsafe { msg_send![observer_class(), new] };
                let center: *mut AnyObject =
                    unsafe { msg_send![objc2::class!(NSNotificationCenter), defaultCenter] };
                for name in [
                    "NSApplicationDidHideNotification",
                    "NSApplicationDidUnhideNotification",
                ] {
                    let name = NSString::from_str(name);
                    let _: () = unsafe {
                        msg_send![
                            center,
                            addObserver: &*observer,
                            selector: sel!(observed:),
                            name: &*name,
                            object: std::ptr::null::<AnyObject>()
                        ]
                    };
                }
                Self { observer }
            }

            pub fn take(&self) -> Vec<Event> {
                EVENTS
                    .lock()
                    .map(|mut events| std::mem::take(&mut *events))
                    .unwrap_or_default()
            }
        }

        impl Drop for Recorder {
            fn drop(&mut self) {
                let center: *mut AnyObject =
                    unsafe { msg_send![objc2::class!(NSNotificationCenter), defaultCenter] };
                let _: () = unsafe { msg_send![center, removeObserver: &*self.observer] };
            }
        }

        pub fn post(name: &str, object: *mut AnyObject) {
            let center: *mut AnyObject =
                unsafe { msg_send![objc2::class!(NSNotificationCenter), defaultCenter] };
            let name = NSString::from_str(name);
            let _: () = unsafe { msg_send![center, postNotificationName: &*name, object: object] };
        }

        pub fn pump(secs: f64) {
            unsafe {
                let until: *mut AnyObject =
                    msg_send![objc2::class!(NSDate), dateWithTimeIntervalSinceNow: secs];
                let run_loop: *mut AnyObject = msg_send![objc2::class!(NSRunLoop), currentRunLoop];
                let _: () = msg_send![run_loop, runUntilDate: until];
            }
        }
    }

    fn background_guard_unhides_an_app_macos_hid_without_activating(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        let app = NSApplication::sharedApplication(mtm);
        platform::install_background_guard().map_err(|e| e.to_string())?;
        let recorder = unhides::Recorder::start();

        let frame = NSRect::new(NSPoint::new(40.0, 40.0), NSSize::new(320.0, 200.0));
        let window: Retained<NSWindow> = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.orderBack(None);
        unhides::pump(0.15);

        let open_events = recorder.take();
        if let Some(hide_pos) = open_events
            .iter()
            .position(|(name, _, _)| name == "NSApplicationDidHideNotification")
        {
            let unhide_pos = open_events
                .iter()
                .position(|(name, _, _)| name == "NSApplicationDidUnhideNotification")
                .ok_or("macOS hid the app on first window order without unhiding")?;
            ensure(
                hide_pos < unhide_pos,
                format!("DidHide must reach observers before DidUnhide: {open_events:?}"),
            )?;
            ensure(
                open_events[hide_pos].1,
                format!("app must still be hidden during DidHide: {open_events:?}"),
            )?;
        }
        ensure(
            open_events.iter().all(|(_, _, active)| !active),
            format!("the app activated during first-window recovery: {open_events:?}"),
        )?;
        ensure(
            !app.isHidden(),
            "the first ordered window must not leave the background app hidden",
        )?;
        ensure(
            window.isVisible(),
            "the first ordered window must stay visible in background mode",
        )?;

        app.hide(None);
        unhides::pump(0.08);
        let asked_events = recorder.take();
        ensure(
            app.isHidden(),
            "a hide the app asked for itself must stay hidden",
        )?;
        ensure(
            asked_events
                .iter()
                .all(|(name, _, _)| name != "NSApplicationDidUnhideNotification"),
            format!("an explicit hide must not trigger unhide: {asked_events:?}"),
        )?;
        ensure(
            !app.isActive(),
            "the app stays inactive during an explicit hide",
        )?;

        let bystander: Retained<objc2::runtime::NSObject> =
            unsafe { objc2::msg_send![objc2::class!(NSObject), new] };
        let bystander_ptr = Retained::as_ptr(&bystander) as *mut objc2::runtime::AnyObject;
        unhides::post("NSApplicationDidUnhideNotification", bystander_ptr);
        unhides::post("NSApplicationDidHideNotification", bystander_ptr);
        unhides::pump(0.08);
        let _ = recorder.take();
        ensure(
            app.isHidden(),
            "notifications from another sender must not clear or trigger recovery",
        )?;

        let app_ptr = Retained::as_ptr(&app) as *mut objc2::runtime::AnyObject;
        unhides::post("NSApplicationDidUnhideNotification", app_ptr);
        let _ = recorder.take();
        unhides::post("NSApplicationDidHideNotification", app_ptr);
        let sync_events = recorder.take();
        ensure(
            sync_events.len() == 1
                && sync_events[0].0 == "NSApplicationDidHideNotification"
                && sync_events[0].1
                && !sync_events[0].2,
            format!("DidHide must complete before deferred recovery runs: {sync_events:?}"),
        )?;
        unhides::pump(0.15);
        let deferred_events = recorder.take();
        ensure(
            deferred_events.iter().any(|(name, hidden, active)| {
                name == "NSApplicationDidUnhideNotification" && !hidden && !active
            }),
            format!("deferred recovery must unhide without activating: {deferred_events:?}"),
        )?;
        ensure(
            !app.isHidden(),
            "deferred recovery must leave the real app unhidden",
        )?;
        ensure(
            window.isVisible(),
            "deferred recovery must leave the ordered window visible",
        )?;
        window.orderOut(None);
        ensure(
            app.activationPolicy() == NSApplicationActivationPolicy::Prohibited,
            "the app stays prohibited from activating",
        )?;
        ensure(!app.isActive(), "the app never activates")
    }

    fn dialogs_answer_without_showing_in_background(_: MainThreadMarker) -> Result<(), String> {
        let samples = || {
            ardia_profile::report::totals().spans[ardia_profile::Span::EngineReply as usize].count
        };
        let before = samples();
        let mut alert = Alert::confirm("Delete everything?", "", "Delete", "Keep").show(None);
        let answer = alert
            .try_take()
            .ok_or("the alert waited for a person")?
            .map_err(|e| e.to_string())?;
        ensure(
            !answer.shown && answer.button == Some(1),
            format!("background alerts take the cancel button ({answer:?})"),
        )?;
        let mut panel = FilePanel::open_files().show(None);
        let paths = panel
            .try_take()
            .ok_or("the panel waited for a person")?
            .map_err(|e| e.to_string())?;
        ensure(paths.is_empty(), "background panels choose nothing")?;
        ensure(samples() == before, "dialogs counted as engine replies")
    }

    fn workspace_stays_put_in_background(_: MainThreadMarker) -> Result<(), String> {
        ensure(
            platform::open_external_url("mailto:nobody@ardia.dev").try_take() == Some(Ok(false)),
            "no mail app opens, and the caller hears so at once",
        )?;
        ensure(
            platform::open_path(&PathBuf::from("/tmp")).try_take() == Some(Ok(false)),
            "no file opens, and the caller hears so at once",
        )?;
        ensure(
            platform::reveal_in_finder(&[PathBuf::from("/tmp")]) == Ok(false),
            "Finder stays put",
        )?;
        Ok(())
    }

    const REVEAL_CHECK_CHILD: &str = "--reveal-in-finder-child";
    const REVEAL_TARGET: &str = "/private/tmp/ardia-reveal-check";

    mod finder_stand_in {
        use std::ffi::c_void;
        use std::sync::Mutex;

        use objc2::MainThreadMarker;
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, Imp, Sel};
        use objc2::{msg_send, sel};
        use objc2_foundation::NSString;

        #[derive(Clone, Debug, PartialEq)]
        pub enum Seen {
            Returned,
            Leading,
            Reveal {
                on_the_main_thread: bool,
                paths: Vec<String>,
            },
            Trailing,
        }

        static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());

        unsafe extern "C" {
            static _dispatch_main_q: c_void;
            fn dispatch_async_f(
                queue: *const c_void,
                context: *mut c_void,
                work: extern "C" fn(*mut c_void),
            );
        }

        pub fn note(seen: Seen) {
            SEEN.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(seen);
        }

        pub fn seen() -> Vec<Seen> {
            SEEN.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }

        extern "C" fn leading(_: *mut c_void) {
            note(Seen::Leading);
        }

        extern "C" fn trailing(_: *mut c_void) {
            note(Seen::Trailing);
        }

        fn on_the_main_queue(work: extern "C" fn(*mut c_void)) {
            unsafe {
                dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), work);
            }
        }

        pub fn enqueue_leading_marker() {
            on_the_main_queue(leading);
        }

        pub fn enqueue_trailing_marker() {
            on_the_main_queue(trailing);
        }

        unsafe extern "C-unwind" fn record(_: *mut AnyObject, _: Sel, urls: *mut AnyObject) {
            let mut paths = Vec::new();
            if !urls.is_null() {
                let count: usize = unsafe { msg_send![urls, count] };
                for index in 0..count {
                    let url: *mut AnyObject = unsafe { msg_send![urls, objectAtIndex: index] };
                    let path: Option<Retained<NSString>> = unsafe { msg_send![url, path] };
                    paths.push(path.map(|path| path.to_string()).unwrap_or_default());
                }
            }
            note(Seen::Reveal {
                on_the_main_thread: MainThreadMarker::new().is_some(),
                paths,
            });
        }

        pub fn install_for_the_process() -> Result<(), String> {
            let workspace: *mut AnyObject =
                unsafe { msg_send![objc2::class!(NSWorkspace), sharedWorkspace] };
            let workspace = unsafe { workspace.as_ref() }.ok_or("no shared NSWorkspace")?;
            let selector = sel!(activateFileViewerSelectingURLs:);
            let method = workspace
                .class()
                .instance_method(selector)
                .ok_or("NSWorkspace can't reveal files")?;
            let stand_in = unsafe {
                std::mem::transmute::<
                    unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
                    Imp,
                >(record)
            };
            unsafe { method.set_implementation(stand_in) };
            let answered = workspace
                .class()
                .instance_method(selector)
                .map(|method| method.implementation());
            if answered.is_some_and(|answered| std::ptr::fn_addr_eq(answered, stand_in)) {
                Ok(())
            } else {
                Err("Finder couldn't be stood in for, so nothing was revealed".into())
            }
        }
    }

    fn reveal_in_finder_child(_: MainThreadMarker) -> Result<(), String> {
        use finder_stand_in::Seen;
        const MOST_PUMPS: usize = 500;
        const SETTLE_PUMPS: usize = 20;
        ensure(
            std::env::var_os("ARDIA_BACKGROUND").is_none(),
            "the reveal check process runs outside background mode",
        )?;
        finder_stand_in::install_for_the_process()?;
        ensure(
            !platform::background_guard_installed(),
            "the reveal check process has no background guard",
        )?;
        let target = PathBuf::from(REVEAL_TARGET);
        finder_stand_in::enqueue_leading_marker();
        let answer = platform::reveal_in_finder(std::slice::from_ref(&target));
        finder_stand_in::note(Seen::Returned);
        finder_stand_in::enqueue_trailing_marker();
        ensure(
            answer == Ok(true),
            format!("the reveal was accepted ({answer:?})"),
        )?;
        let mut pumps = 0;
        while !finder_stand_in::seen().contains(&Seen::Trailing) {
            ensure(
                pumps < MOST_PUMPS,
                format!(
                    "the main queue reached the trailing marker: {:?}",
                    finder_stand_in::seen()
                ),
            )?;
            unhides::pump(0.01);
            pumps += 1;
        }
        for _ in 0..SETTLE_PUMPS {
            unhides::pump(0.01);
        }
        let seen = finder_stand_in::seen();
        let before_returning = seen
            .iter()
            .take_while(|seen| **seen != Seen::Returned)
            .filter(|seen| matches!(seen, Seen::Reveal { .. }))
            .count();
        ensure(
            before_returning == 0,
            format!("Finder was asked while the caller was still on the stack: {seen:?}"),
        )?;
        ensure(
            seen == [
                Seen::Returned,
                Seen::Leading,
                Seen::Reveal {
                    on_the_main_thread: true,
                    paths: vec![target.display().to_string()],
                },
                Seen::Trailing,
            ],
            format!(
                "Finder was asked exactly once, on the main thread, between the main-queue markers: {seen:?}"
            ),
        )
    }

    fn the_child_check_passes(flag: &str, what: &str) -> Result<(), String> {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        const MOST_WAIT: Duration = Duration::from_secs(60);
        let this_binary = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = Command::new(this_binary)
            .arg(flag)
            .env_remove("ARDIA_BACKGROUND")
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("the {what} check process didn't start: {e}"))?;
        let deadline = Instant::now() + MOST_WAIT;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "the {what} check process finished within {MOST_WAIT:?}"
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        ensure(
            status.success(),
            format!("the {what} check process passed ({status}); its problem is printed above"),
        )
    }

    fn a_reveal_reaches_finder_only_after_the_callers_stack_unwinds(
        _: MainThreadMarker,
    ) -> Result<(), String> {
        the_child_check_passes(REVEAL_CHECK_CHILD, "reveal")
    }

    const OPEN_CHECK_CHILD: &str = "--open-path-child";
    const OPEN_TARGET: &str = "/private/tmp/ardia-open-check.txt";

    mod launch_services_stand_in {
        use std::ffi::c_void;
        use std::sync::{Condvar, Mutex, PoisonError};
        use std::time::Duration;

        use objc2::MainThreadMarker;
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, Bool, Imp, Sel};
        use objc2::{msg_send, sel};
        use objc2_foundation::NSString;

        const MOST_HOLD: Duration = Duration::from_secs(10);

        #[derive(Clone, Debug, PartialEq)]
        pub enum Seen {
            Returned,
            Asked {
                on_the_main_thread: bool,
                path: String,
            },
            Released,
            HeldUntilItGaveUp,
        }

        static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());
        static RELEASED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

        pub fn note(seen: Seen) {
            SEEN.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(seen);
        }

        pub fn seen() -> Vec<Seen> {
            SEEN.lock().unwrap_or_else(PoisonError::into_inner).clone()
        }

        pub fn release() {
            let (released, wake) = &RELEASED;
            *released.lock().unwrap_or_else(PoisonError::into_inner) = true;
            wake.notify_all();
        }

        fn hold(url: *mut AnyObject) {
            let path: Option<Retained<NSString>> = unsafe { msg_send![url, path] };
            note(Seen::Asked {
                on_the_main_thread: MainThreadMarker::new().is_some(),
                path: path.map(|path| path.to_string()).unwrap_or_default(),
            });
            let (released, wake) = &RELEASED;
            let waiting = released.lock().unwrap_or_else(PoisonError::into_inner);
            let (waiting, waited) = wake
                .wait_timeout_while(waiting, MOST_HOLD, |released| !*released)
                .unwrap_or_else(PoisonError::into_inner);
            drop(waiting);
            note(if waited.timed_out() {
                Seen::HeldUntilItGaveUp
            } else {
                Seen::Released
            });
        }

        #[repr(C)]
        pub struct Answer {
            isa: *const c_void,
            flags: i32,
            reserved: i32,
            invoke: unsafe extern "C" fn(*mut Answer, *mut AnyObject, *mut AnyObject),
        }

        type OpenWithAnswer = unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut Answer,
        );
        type OpenAtOnce = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool;

        unsafe extern "C-unwind" fn open_with_answer(
            _: *mut AnyObject,
            _: Sel,
            url: *mut AnyObject,
            _: *mut AnyObject,
            answer: *mut Answer,
        ) {
            hold(url);
            if let Some(block) = unsafe { answer.as_mut() } {
                let invoke = block.invoke;
                unsafe { invoke(block, std::ptr::null_mut(), std::ptr::null_mut()) };
            }
        }

        unsafe extern "C-unwind" fn open_at_once(
            _: *mut AnyObject,
            _: Sel,
            url: *mut AnyObject,
        ) -> Bool {
            hold(url);
            Bool::YES
        }

        pub fn install_for_the_process() -> Result<(), String> {
            let workspace: *mut AnyObject =
                unsafe { msg_send![objc2::class!(NSWorkspace), sharedWorkspace] };
            let workspace = unsafe { workspace.as_ref() }.ok_or("no shared NSWorkspace")?;
            let with_answer =
                unsafe { std::mem::transmute::<OpenWithAnswer, Imp>(open_with_answer) };
            let at_once = unsafe { std::mem::transmute::<OpenAtOnce, Imp>(open_at_once) };
            for (selector, stand_in) in [
                (sel!(openURL:configuration:completionHandler:), with_answer),
                (sel!(openURL:), at_once),
            ] {
                let method = workspace
                    .class()
                    .instance_method(selector)
                    .ok_or("NSWorkspace can't open files")?;
                unsafe { method.set_implementation(stand_in) };
                let answered = workspace
                    .class()
                    .instance_method(selector)
                    .map(|method| method.implementation());
                if !answered.is_some_and(|answered| std::ptr::fn_addr_eq(answered, stand_in)) {
                    return Err(
                        "Launch Services couldn't be stood in for, so nothing was opened".into(),
                    );
                }
            }
            Ok(())
        }
    }

    fn open_path_child(_: MainThreadMarker) -> Result<(), String> {
        use launch_services_stand_in::Seen;
        const MOST_PUMPS: usize = 2000;
        ensure(
            std::env::var_os("ARDIA_BACKGROUND").is_none(),
            "the open check process runs outside background mode",
        )?;
        launch_services_stand_in::install_for_the_process()?;
        ensure(
            !platform::background_guard_installed(),
            "the open check process has no background guard",
        )?;
        let mut reply = platform::open_path(&PathBuf::from(OPEN_TARGET));
        launch_services_stand_in::note(Seen::Returned);
        launch_services_stand_in::release();
        let mut pumps = 0;
        let answer = loop {
            if let Some(answer) = reply.try_take() {
                break answer;
            }
            ensure(
                pumps < MOST_PUMPS,
                format!(
                    "Launch Services answered the open: {:?}",
                    launch_services_stand_in::seen()
                ),
            )?;
            unhides::pump(0.01);
            pumps += 1;
        };
        let seen = launch_services_stand_in::seen();
        let returned = seen.iter().position(|seen| *seen == Seen::Returned);
        let released = seen.iter().position(|seen| *seen == Seen::Released);
        ensure(
            returned
                .zip(released)
                .is_some_and(|(returned, released)| returned < released),
            format!("the caller got its answer back only after Launch Services let go: {seen:?}"),
        )?;
        let asked: Vec<&Seen> = seen
            .iter()
            .filter(|seen| matches!(seen, Seen::Asked { .. }))
            .collect();
        ensure(
            asked
                == [&Seen::Asked {
                    on_the_main_thread: false,
                    path: OPEN_TARGET.to_owned(),
                }],
            format!("Launch Services was asked exactly once, off the main thread: {seen:?}"),
        )?;
        ensure(
            answer == Ok(true),
            format!("the open was answered as opened ({answer:?})"),
        )
    }

    fn an_open_returns_before_launch_services_answers(_: MainThreadMarker) -> Result<(), String> {
        the_child_check_passes(OPEN_CHECK_CHILD, "open")
    }

    mod pane_tabs {
        use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
        use objc2::{ClassType, msg_send, sel};
        use std::collections::HashMap;
        use std::sync::Mutex;

        pub static VIEWS: Mutex<Option<HashMap<usize, (usize, bool)>>> = Mutex::new(None);

        fn entry(tab: &AnyObject) -> (usize, bool) {
            let key = tab as *const AnyObject as usize;
            VIEWS
                .lock()
                .ok()
                .and_then(|views| views.as_ref().and_then(|views| views.get(&key).copied()))
                .unwrap_or((0, true))
        }

        extern "C-unwind" fn view(tab: &AnyObject, _: Sel) -> *mut AnyObject {
            entry(tab).0 as *mut AnyObject
        }

        extern "C-unwind" fn closed(tab: &AnyObject, _: Sel) -> Bool {
            Bool::new(entry(tab).1)
        }

        pub fn tab_for(page: *mut AnyObject, closed_now: bool) -> objc2::rc::Retained<AnyObject> {
            let class: &AnyClass = AnyClass::get(c"ArdiaFakePaneTab").unwrap_or_else(|| {
                let mut builder =
                    ClassBuilder::new(c"ArdiaFakePaneTab", NSObject::class()).unwrap();
                unsafe {
                    builder.add_method(sel!(view), view as extern "C-unwind" fn(_, _) -> _);
                    builder.add_method(sel!(closed), closed as extern "C-unwind" fn(_, _) -> _);
                }
                builder.register()
            });
            let tab: objc2::rc::Retained<AnyObject> = unsafe { msg_send![class, new] };
            let key = objc2::rc::Retained::as_ptr(&tab) as usize;
            if let Ok(mut views) = VIEWS.lock() {
                views
                    .get_or_insert_with(HashMap::new)
                    .insert(key, (page as usize, closed_now));
            }
            tab
        }
    }

    fn the_tab_under_the_pointer_is_found_through_its_page_view(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use ardia_engine::macos::tab_object_at;
        use objc2::msg_send;
        use objc2::runtime::AnyObject;

        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0));
        let window: Retained<NSWindow> = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                true,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        let content: *mut AnyObject = unsafe { msg_send![&*window, contentView] };
        let pane = |x: f64| -> *mut AnyObject {
            unsafe {
                let rect = NSRect::new(NSPoint::new(x, 0.0), NSSize::new(400.0, 600.0));
                let class = objc2::class!(NSView);
                let alloc: *mut AnyObject = msg_send![class, alloc];
                let page: *mut AnyObject = msg_send![alloc, initWithFrame: rect];
                let inner_rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 600.0));
                let alloc: *mut AnyObject = msg_send![class, alloc];
                let widget: *mut AnyObject = msg_send![alloc, initWithFrame: inner_rect];
                let _: () = msg_send![page, addSubview: widget];
                let _: () = msg_send![content, addSubview: page];
                page
            }
        };
        let left = pane(0.0);
        let right = pane(400.0);
        let left_tab = pane_tabs::tab_for(left, false);
        let right_tab = pane_tabs::tab_for(right, false);
        let closed_right = pane_tabs::tab_for(right, true);
        let ptr = |tab: &Retained<AnyObject>| Retained::as_ptr(tab) as *mut c_void;
        let window_ptr = Retained::as_ptr(&window) as *mut c_void;
        let tabs = [ptr(&left_tab), ptr(&right_tab)];
        let at = |x: f64, y: f64, tabs: &[*mut c_void]| unsafe {
            tab_object_at(window_ptr, x, y, tabs).map_err(|e| e.to_string())
        };
        ensure(at(600.0, 300.0, &tabs)? == Some(1), "the right pane's tab")?;
        ensure(at(200.0, 300.0, &tabs)? == Some(0), "the left pane's tab")?;
        ensure(
            at(600.0, 300.0, &[ptr(&left_tab), ptr(&closed_right)])?.is_none(),
            "a closed tab's page isn't a target",
        )?;
        ensure(at(900.0, 300.0, &tabs)?.is_none(), "outside the window")?;
        ensure(
            unsafe { tab_object_at(std::ptr::null_mut(), 1.0, 1.0, &tabs) } == Ok(None),
            "no window, no tab",
        )?;
        window.close();
        Ok(())
    }

    fn page_frames_distinguish_a_live_widget_from_a_hidden_one(
        _: MainThreadMarker,
    ) -> Result<(), String> {
        use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
        use objc2::{ClassType, class, msg_send, sel};

        unsafe extern "C" {
            fn ardia_bridge_page_frame(view: *mut c_void, mark: *mut u64, hidden: *mut bool)
            -> i32;
        }

        extern "C-unwind" fn is_page_view(_: &AnyClass, _: Sel, _: &AnyObject) -> Bool {
            Bool::YES
        }

        let mut page = ClassBuilder::new(c"ArdiaCorePageView", NSObject::class())
            .ok_or("unexpected ArdiaCorePageView")?;
        unsafe {
            page.add_class_method(
                sel!(isPageView:),
                is_page_view as extern "C-unwind" fn(_, _, _) -> _,
            );
            page.register();
            let container: Retained<AnyObject> = msg_send![class!(NSView), new];
            let widget: Retained<AnyObject> = msg_send![class!(NSView), new];
            let _: () = msg_send![&*container, addSubview: &*widget];
            let _: () = msg_send![&*widget, setWantsLayer: true];
            let root: Retained<AnyObject> = msg_send![&*widget, layer];
            let tree: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let _: () = msg_send![&*root, addSublayer: &*tree];
            let frame = || -> Result<_, String> {
                let mut mark = 0;
                let mut hidden = false;
                let view = Retained::as_ptr(&widget) as *mut c_void;
                let status = ardia_bridge_page_frame(view, &mut mark, &mut hidden);
                ensure(status == 0, format!("page frame status {status}"))?;
                Ok((mark, hidden))
            };
            let _: () = msg_send![&*container, setHidden: true];
            ensure(frame()?.1, "no frame behind a hidden container")?;
            let host: Retained<AnyObject> = msg_send![class!(CALayerHost), new];
            let _: () = msg_send![&*tree, addSublayer: &*host];
            ensure(frame()?.1, "a host without a context is empty")?;
            let _: () = msg_send![&*host, setContextId: 42u32];
            let (live, hidden) = frame()?;
            ensure(!hidden, "the container alone hides a live remote frame")?;
            let _: () = msg_send![&*container, setHidden: false];
            ensure(frame()? == (live, false), "revealing keeps the same frame")?;
            let _: () = msg_send![&*widget, setHidden: true];
            ensure(frame()?.1, "Chromium hid the widget with an old frame")?;
            let _: () = msg_send![&*widget, setHidden: false];
            let _: () = msg_send![&*container, setHidden: true];
            let _: () = msg_send![&*host, removeFromSuperlayer];
            let layer: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let _: () = msg_send![&*tree, addSublayer: &*layer];
            let (empty, hidden) = frame()?;
            ensure(hidden, "an empty software layer has no frame")?;
            let image: Retained<AnyObject> = msg_send![class!(NSImage), new];
            let _: () = msg_send![&*layer, setContents: &*image];
            let (drawn, hidden) = frame()?;
            ensure(
                !hidden && drawn != empty,
                "software contents supply a frame",
            )
        }
    }

    fn menu_installs_as_the_main_menu(mtm: MainThreadMarker) -> Result<(), String> {
        use ardia_engine::macos::menu::{MenuItem, Shortcut};
        let mut bar = dia_menu_bar(&context());
        bar.install().map_err(|e| e.to_string())?;
        let app = NSApplication::sharedApplication(mtm);
        let menu = app.mainMenu().ok_or("no main menu")?;
        ensure(
            menu.numberOfItems() == 10,
            format!("{} top-level menus", menu.numberOfItems()),
        )?;
        ensure(
            app.windowsMenu().is_some(),
            "the Window menu is AppKit's window list",
        )?;
        let roots = || {
            (0..menu.numberOfItems())
                .map(|i| menu.itemAtIndex(i).unwrap().submenu().unwrap())
                .collect::<Vec<_>>()
        };
        let before = roots();
        let services = app.servicesMenu();
        let help = app.helpMenu();
        let windows = app.windowsMenu();
        let file = &mut bar.menus[1];
        file.title = "Changed".into();
        let Some(MenuItem::Command(command)) = file
            .items
            .iter_mut()
            .find(|item| matches!(item, MenuItem::Command(c) if c.command == "newTab"))
        else {
            return Err("missing New Tab".into());
        };
        command.title = "Changed Tab".into();
        command.checked = true;
        command.enabled = false;
        command.shortcut = Some(Shortcut::new("j", Modifiers::COMMAND));
        bar.install().map_err(|e| e.to_string())?;
        ensure(
            app.mainMenu().as_deref() == Some(&menu),
            "preserve main menu",
        )?;
        let after = roots();
        for (index, (a, b)) in before.iter().zip(&after).enumerate() {
            ensure(
                std::ptr::eq(&**a, &**b) == (index != 1),
                format!("submenu {index} identity"),
            )?;
        }
        ensure(
            app.servicesMenu() == services
                && app.helpMenu() == help
                && app.windowsMenu() == windows,
            "preserve menu roles",
        )?;
        let file = &after[1];
        let item = (0..file.numberOfItems())
            .filter_map(|i| file.itemAtIndex(i))
            .find(|i| i.title().to_string() == "Changed Tab")
            .ok_or("changed command")?;
        let represented = item.representedObject().ok_or("command metadata")?;
        let enabled: Retained<objc2::runtime::AnyObject> = unsafe {
            objc2::msg_send![&*represented, objectForKey: objc2_foundation::ns_string!("enabled")]
        };
        let enabled: bool = unsafe { objc2::msg_send![&*enabled, boolValue] };
        ensure(
            file.title().to_string() == "Changed"
                && item.state() == 1
                && !enabled
                && item.keyEquivalent().to_string() == "j"
                && item.action() == Some(objc2::sel!(perform:)),
            "changed title, check, enabled, shortcut and action",
        )?;
        bar.install().map_err(|e| e.to_string())?;
        ensure(
            roots() == after,
            "an identical install preserves every submenu",
        )?;
        dia_menu_bar(&context())
            .install()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    const EDIT_MENU_CHECK_CHILD: &str = "--edit-menu-child";

    fn character_palette_items(bar: &objc2_app_kit::NSMenu) -> Result<usize, String> {
        let edit = bar
            .itemAtIndex(2)
            .and_then(|root| root.submenu())
            .ok_or("no Edit menu")?;
        Ok((0..edit.numberOfItems())
            .filter_map(|index| edit.itemAtIndex(index))
            .filter(|item| item.action() == Some(objc2::sel!(orderFrontCharacterPalette:)))
            .count())
    }

    fn submenu_at(
        bar: &objc2_app_kit::NSMenu,
        index: isize,
    ) -> Result<Retained<objc2_app_kit::NSMenu>, String> {
        bar.itemAtIndex(index)
            .and_then(|root| root.submenu())
            .ok_or_else(|| format!("no submenu {index}"))
    }

    fn edit_menu_rebuilds_keep_emoji_and_symbols_child(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use ardia_engine::macos::menu::MenuItem;
        platform::install_background_guard().map_err(|e| e.to_string())?;
        let app = NSApplication::sharedApplication(mtm);
        app.finishLaunching();
        let mut bar = dia_menu_bar(&context());
        bar.install().map_err(|e| e.to_string())?;
        let first = app.mainMenu().ok_or("no main menu")?;
        let customized = character_palette_items(&first)?;
        ensure(
            customized > 0,
            "AppKit adds Emoji & Symbols to a launched app's Edit menu",
        )?;
        let file = submenu_at(&first, 1)?;
        let Some(MenuItem::Command(copy_url)) = bar.menus[2]
            .items
            .iter_mut()
            .find(|item| matches!(item, MenuItem::Command(c) if c.command == "copyUrl"))
        else {
            return Err("missing Edit › Copy URL".into());
        };
        copy_url.enabled = false;
        bar.install().map_err(|e| e.to_string())?;
        let rebuilt = app
            .mainMenu()
            .ok_or("no main menu after the Edit rebuild")?;
        ensure(
            character_palette_items(&rebuilt)? == customized,
            format!(
                "a rebuilt Edit menu keeps {customized} Emoji & Symbols items, found {}",
                character_palette_items(&rebuilt)?
            ),
        )?;
        ensure(
            std::ptr::eq(&*submenu_at(&rebuilt, 1)?, &*file),
            "an unchanged File menu is reused across the Edit rebuild",
        )?;
        let edit = submenu_at(&rebuilt, 2)?;
        bar.menus[1].title = "Changed".into();
        bar.install().map_err(|e| e.to_string())?;
        let file_only = app.mainMenu().ok_or("no main menu after the File change")?;
        ensure(
            std::ptr::eq(&*file_only, &*rebuilt)
                && std::ptr::eq(&*submenu_at(&file_only, 2)?, &*edit)
                && character_palette_items(&file_only)? == customized,
            "a File-only change keeps the bar, the Edit menu and its Emoji & Symbols items",
        )?;
        bar.install().map_err(|e| e.to_string())?;
        let identical = app
            .mainMenu()
            .ok_or("no main menu after an identical install")?;
        ensure(
            std::ptr::eq(&*identical, &*file_only)
                && character_palette_items(&identical)? == customized,
            "an identical install neither drops nor repeats Emoji & Symbols",
        )
    }

    fn edit_menu_rebuilds_keep_emoji_and_symbols(_: MainThreadMarker) -> Result<(), String> {
        the_child_check_passes(EDIT_MENU_CHECK_CHILD, "Edit menu")
    }

    fn app_delegate(app: &NSApplication) -> *mut objc2::runtime::AnyObject {
        unsafe { objc2::msg_send![app, delegate] }
    }

    fn asks_before_terminating(app: &NSApplication) -> bool {
        let delegate = app_delegate(app);
        !delegate.is_null()
            && unsafe {
                objc2::msg_send![delegate, respondsToSelector: objc2::sel!(applicationShouldTerminate:)]
            }
    }

    fn a_hosted_quit_asks_the_host_with_no_app_delegate_and_after_one_is_set(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use objc2::runtime::{AnyClass, ClassBuilder, NSObject};
        use objc2::{ClassType, msg_send};

        let app = NSApplication::sharedApplication(mtm);
        ensure(
            app_delegate(&app).is_null(),
            "the hosted app starts with no delegate, as Chromium skips its own",
        )?;
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        ensure(
            asks_before_terminating(&app),
            "with no delegate, terminate: still asks the host",
        )?;
        let class: &AnyClass = AnyClass::get(c"ArdiaLaterAppDelegate").unwrap_or_else(|| {
            ClassBuilder::new(c"ArdiaLaterAppDelegate", NSObject::class())
                .expect("a fresh class")
                .register()
        });
        let later: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*later] };
        ensure(
            asks_before_terminating(&app),
            "a delegate set after startup asks the host too",
        )?;
        let reply: usize = unsafe { msg_send![&*later, applicationShouldTerminate: &*app] };
        ensure(
            reply == 2,
            format!("terminate waits for the host, answered {reply}"),
        )?;
        let _: () = unsafe {
            msg_send![&*app, setDelegate: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
        };
        ensure(
            asks_before_terminating(&app),
            "clearing the delegate keeps asking the host",
        )?;
        Ok(())
    }

    mod terminate_replies {
        use std::sync::atomic::{AtomicI8, Ordering};

        use objc2::runtime::{AnyObject, Bool, Sel};

        pub static LAST: AtomicI8 = AtomicI8::new(-1);

        pub extern "C-unwind" fn record(_: &AnyObject, _: Sel, quit: Bool) {
            LAST.store(i8::from(quit.as_bool()), Ordering::SeqCst);
        }
    }

    fn a_system_quit_nobody_holds_is_cancelled_instead_of_waiting_forever(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject, Imp};

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        platform::set_terminate_check_interval(Duration::from_millis(200))
            .map_err(|e| format!("interval: {e}"))?;
        let record: Imp = unsafe {
            std::mem::transmute::<extern "C-unwind" fn(_, _, _), Imp>(
                terminate_replies::record as extern "C-unwind" fn(_, _, _),
            )
        };
        let class: *const AnyClass = objc2::class!(NSApplication);
        unsafe {
            objc2::ffi::class_replaceMethod(
                class.cast_mut(),
                objc2::sel!(replyToApplicationShouldTerminate:),
                record,
                c"v@:c".as_ptr(),
            )
        };
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let delegate = app_delegate(&app);
        ensure(!delegate.is_null(), "an app delegate is installed")?;
        let reply: usize = unsafe { msg_send![delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("terminate waits, answered {reply}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while terminate_replies::LAST.load(Ordering::SeqCst) < 0 && Instant::now() < deadline {
            unsafe {
                let until: *mut AnyObject =
                    msg_send![objc2::class!(NSDate), dateWithTimeIntervalSinceNow: 0.05f64];
                let run_loop: *mut AnyObject = msg_send![objc2::class!(NSRunLoop), currentRunLoop];
                let _: () = msg_send![run_loop, runUntilDate: until];
            }
        }
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            format!(
                "a quit no host holds is answered No within the check, got {}",
                terminate_replies::LAST.load(Ordering::SeqCst)
            ),
        )?;
        Ok(())
    }

    mod own_quit_answer {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use objc2::runtime::{AnyObject, Sel};

        pub static ASKED: AtomicUsize = AtomicUsize::new(0);

        pub static SUBCLASS_ASKED: AtomicUsize = AtomicUsize::new(0);

        pub extern "C-unwind" fn answer_now(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
            ASKED.fetch_add(1, Ordering::SeqCst);
            1
        }

        pub extern "C-unwind" fn ask_super(
            this: *mut AnyObject,
            _: Sel,
            app: *mut AnyObject,
        ) -> usize {
            SUBCLASS_ASKED.fetch_add(1, Ordering::SeqCst);
            let base = objc2::runtime::AnyClass::get(c"ArdiaSelfAnsweringAppDelegate")
                .expect("the base delegate class");
            let this = unsafe { &*this };
            unsafe { objc2::msg_send![super(this, base), applicationShouldTerminate: app] }
        }

        pub extern "C-unwind" fn ask_plain_super(
            this: *mut AnyObject,
            _: Sel,
            app: *mut AnyObject,
        ) -> usize {
            SUBCLASS_ASKED.fetch_add(1, Ordering::SeqCst);
            let base = objc2::runtime::AnyClass::get(c"ArdiaPlainAppDelegate")
                .expect("the plain base delegate class");
            let this = unsafe { &*this };
            unsafe { objc2::msg_send![super(this, base), applicationShouldTerminate: app] }
        }

        pub extern "C-unwind" fn answer_cancel(
            _: *mut AnyObject,
            _: Sel,
            _: *mut AnyObject,
        ) -> usize {
            ASKED.fetch_add(1, Ordering::SeqCst);
            0
        }

        pub static LAST_SENDER: std::sync::atomic::AtomicPtr<AnyObject> =
            std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

        pub extern "C-unwind" fn answer_later(
            _: *mut AnyObject,
            _: Sel,
            sender: *mut AnyObject,
        ) -> usize {
            ASKED.fetch_add(1, Ordering::SeqCst);
            let retained: *mut AnyObject = unsafe { objc2::msg_send![sender, retain] };
            let previous = LAST_SENDER.swap(retained, Ordering::SeqCst);
            if !previous.is_null() {
                let _: () = unsafe { objc2::msg_send![previous, release] };
            }
            2
        }

        pub extern "C-unwind" fn fail(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
            let reason = objc2_foundation::NSString::from_str("the delegate failed");
            let name = objc2_foundation::NSString::from_str("ArdiaDelegateFailure");
            let failure: *mut AnyObject = unsafe {
                objc2::msg_send![
                    objc2::class!(NSException),
                    exceptionWithName: &*name,
                    reason: &*reason,
                    userInfo: std::ptr::null_mut::<AnyObject>()
                ]
            };
            let _: () = unsafe { objc2::msg_send![failure, raise] };
            1
        }
    }

    fn delegate_class(
        name: &'static std::ffi::CStr,
        parent: &'static objc2::runtime::AnyClass,
        answer: extern "C-unwind" fn(
            *mut objc2::runtime::AnyObject,
            objc2::runtime::Sel,
            *mut objc2::runtime::AnyObject,
        ) -> usize,
    ) -> &'static objc2::runtime::AnyClass {
        use objc2::runtime::{AnyClass, ClassBuilder};
        AnyClass::get(name).unwrap_or_else(|| {
            let mut builder = ClassBuilder::new(name, parent).expect("a fresh class");
            unsafe {
                builder.add_method(objc2::sel!(applicationShouldTerminate:), answer);
            }
            builder.register()
        })
    }

    fn a_later_delegate_that_answers_quits_itself_still_waits_for_ardia(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;

        use objc2::runtime::NSObject;
        use objc2::{ClassType, msg_send};

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        let class = delegate_class(
            c"ArdiaSelfAnsweringAppDelegate",
            NSObject::class(),
            own_quit_answer::answer_now,
        );
        let own: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*own] };
        own_quit_answer::ASKED.store(0, Ordering::SeqCst);
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize = unsafe { msg_send![&*own, applicationShouldTerminate: &*app] };
        ensure(
            reply == 2,
            format!("a delegate that answers Now itself still waits for Ardia, answered {reply}"),
        )?;
        ensure(
            own_quit_answer::ASKED.load(Ordering::SeqCst) == 0,
            "the delegate isn't asked before Ardia answers",
        )?;
        platform::answer_terminate(false, 0).map_err(|e| format!("answering no: {e}"))?;
        ensure(
            own_quit_answer::ASKED.load(Ordering::SeqCst) == 0
                && terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            "when Ardia says no, the quit stops without asking the delegate",
        )?;
        let reply: usize = unsafe { msg_send![&*own, applicationShouldTerminate: &*app] };
        ensure(
            reply == 2,
            format!("the next quit waits too, answered {reply}"),
        )?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        ensure(
            own_quit_answer::ASKED.load(Ordering::SeqCst) == 1
                && terminate_replies::LAST.load(Ordering::SeqCst) == 1,
            format!(
                "when Ardia says yes, the delegate answers and its Now quits (asked {}, replied {})",
                own_quit_answer::ASKED.load(Ordering::SeqCst),
                terminate_replies::LAST.load(Ordering::SeqCst)
            ),
        )?;
        let _: () = unsafe {
            msg_send![&*app, setDelegate: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
        };
        Ok(())
    }

    fn a_delegate_subclass_that_asks_super_answers_once_after_ardia(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;

        use objc2::ClassType;
        use objc2::msg_send;
        use objc2::runtime::NSObject;

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        let base_class = delegate_class(
            c"ArdiaSelfAnsweringAppDelegate",
            NSObject::class(),
            own_quit_answer::answer_now,
        );
        let base: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![base_class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*base] };
        let sub_class = delegate_class(
            c"ArdiaSuperAskingAppDelegate",
            base_class,
            own_quit_answer::ask_super,
        );
        let sub: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![sub_class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*sub] };
        own_quit_answer::ASKED.store(0, Ordering::SeqCst);
        own_quit_answer::SUBCLASS_ASKED.store(0, Ordering::SeqCst);
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize = unsafe { msg_send![&*sub, applicationShouldTerminate: &*app] };
        ensure(
            reply == 2,
            format!("the subclass waits for Ardia, answered {reply}"),
        )?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let (asked, sub_asked, last) = (
            own_quit_answer::ASKED.load(Ordering::SeqCst),
            own_quit_answer::SUBCLASS_ASKED.load(Ordering::SeqCst),
            terminate_replies::LAST.load(Ordering::SeqCst),
        );
        ensure(
            asked == 1 && sub_asked == 1 && last == 1,
            format!(
                "after Ardia's yes the subclass and its super each answer once and the quit goes on (super {asked}, subclass {sub_asked}, replied {last})"
            ),
        )?;
        let _: () = unsafe {
            msg_send![&*app, setDelegate: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
        };
        Ok(())
    }

    fn a_subclass_asking_super_on_a_plain_delegate_quits_once_after_ardia(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;

        use objc2::ClassType;
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, ClassBuilder, NSObject};

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        let plain: &AnyClass = AnyClass::get(c"ArdiaPlainAppDelegate").unwrap_or_else(|| {
            ClassBuilder::new(c"ArdiaPlainAppDelegate", NSObject::class())
                .expect("a fresh class")
                .register()
        });
        let base: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![plain, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*base] };
        let sub_class = delegate_class(
            c"ArdiaPlainSuperAskingAppDelegate",
            plain,
            own_quit_answer::ask_plain_super,
        );
        let sub: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![sub_class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*sub] };
        own_quit_answer::SUBCLASS_ASKED.store(0, Ordering::SeqCst);
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize = unsafe { msg_send![&*sub, applicationShouldTerminate: &*app] };
        ensure(
            reply == 2,
            format!("the subclass waits for Ardia, answered {reply}"),
        )?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let (sub_asked, last) = (
            own_quit_answer::SUBCLASS_ASKED.load(Ordering::SeqCst),
            terminate_replies::LAST.load(Ordering::SeqCst),
        );
        ensure(
            sub_asked == 1 && last == 1,
            format!(
                "after Ardia's yes the super call through the added default answers Now instead of asking again (subclass {sub_asked}, replied {last})"
            ),
        )?;
        let _: () = unsafe {
            msg_send![&*app, setDelegate: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
        };
        Ok(())
    }

    fn an_answer_for_a_quit_that_already_ended_is_ignored(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;

        use objc2::msg_send;

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        let delegate = app_delegate(&app);
        ensure(!delegate.is_null(), "an app delegate is installed")?;
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize = unsafe { msg_send![delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("terminate waits, answered {reply}"))?;
        let stale = platform::answer_terminate(true, u64::MAX);
        ensure(
            stale.is_err(),
            "an answer for another system quit fails instead of reporting OK",
        )?;
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == -1,
            "an answer for another system quit doesn't reply to this one",
        )?;
        platform::answer_terminate(false, 0).map_err(|e| format!("answering no: {e}"))?;
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            "the current quit's answer still replies",
        )
    }

    fn a_delegate_that_cancels_after_ardia_says_yes_stops_the_quit(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;

        use objc2::ClassType;
        use objc2::msg_send;
        use objc2::runtime::NSObject;

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        let class = delegate_class(
            c"ArdiaCancellingAppDelegate",
            NSObject::class(),
            own_quit_answer::answer_cancel,
        );
        let cancelling: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*cancelling] };
        own_quit_answer::ASKED.store(0, Ordering::SeqCst);
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize = unsafe { msg_send![&*cancelling, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("terminate waits, answered {reply}"))?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        ensure(
            own_quit_answer::ASKED.load(Ordering::SeqCst) == 1
                && terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            format!(
                "the delegate's own Cancel stops the quit (asked {}, replied {})",
                own_quit_answer::ASKED.load(Ordering::SeqCst),
                terminate_replies::LAST.load(Ordering::SeqCst)
            ),
        )?;
        let _: () = unsafe {
            msg_send![&*app, setDelegate: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
        };
        Ok(())
    }

    fn a_delegate_that_fails_answering_cancels_the_quit(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;

        use objc2::ClassType;
        use objc2::msg_send;
        use objc2::runtime::NSObject;

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        let class = delegate_class(
            c"ArdiaFailingAppDelegate",
            NSObject::class(),
            own_quit_answer::fail,
        );
        let failing: Retained<objc2::runtime::AnyObject> = unsafe { msg_send![class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*failing] };
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize = unsafe { msg_send![&*failing, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("terminate waits, answered {reply}"))?;
        let answered = platform::answer_terminate(true, 0);
        ensure(
            answered.is_err(),
            "the delegate's failure reaches the host as an error",
        )?;
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            format!(
                "the native quit is cancelled instead of left waiting, replied {}",
                terminate_replies::LAST.load(Ordering::SeqCst)
            ),
        )?;
        let _: () = unsafe {
            msg_send![&*app, setDelegate: std::ptr::null_mut::<objc2::runtime::AnyObject>()]
        };
        Ok(())
    }

    fn a_delegate_that_answers_later_is_cancelled_if_it_never_replies_and_late_replies_are_ignored(
        mtm: MainThreadMarker,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        use objc2::ClassType;
        use objc2::msg_send;
        use objc2::runtime::{AnyObject, Bool, NSObject};

        let app = NSApplication::sharedApplication(mtm);
        platform::ask_before_terminating().map_err(|e| format!("installing: {e}"))?;
        platform::set_terminate_check_interval(Duration::from_millis(150))
            .map_err(|e| format!("interval: {e}"))?;
        let class = delegate_class(
            c"ArdiaAsyncAppDelegate",
            NSObject::class(),
            own_quit_answer::answer_later,
        );
        let async_delegate: Retained<AnyObject> = unsafe { msg_send![class, new] };
        let _: () = unsafe { msg_send![&*app, setDelegate: &*async_delegate] };
        own_quit_answer::ASKED.store(0, Ordering::SeqCst);
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize =
            unsafe { msg_send![&*async_delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("terminate waits, answered {reply}"))?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let stale_sender =
            own_quit_answer::LAST_SENDER.swap(std::ptr::null_mut(), Ordering::SeqCst);
        ensure(
            !stale_sender.is_null(),
            "first async delegate received a sender proxy",
        )?;
        ensure(
            own_quit_answer::ASKED.load(Ordering::SeqCst) == 1
                && terminate_replies::LAST.load(Ordering::SeqCst) == -1,
            "the async delegate returned Later so no reply was sent immediately",
        )?;
        let pump_until_reply = |timeout: Duration| {
            let deadline = Instant::now() + timeout;
            while terminate_replies::LAST.load(Ordering::SeqCst) < 0 && Instant::now() < deadline {
                unsafe {
                    let until: *mut AnyObject =
                        msg_send![objc2::class!(NSDate), dateWithTimeIntervalSinceNow: 0.05f64];
                    let run_loop: *mut AnyObject =
                        msg_send![objc2::class!(NSRunLoop), currentRunLoop];
                    let _: () = msg_send![run_loop, runUntilDate: until];
                }
            }
        };
        pump_until_reply(Duration::from_secs(5));
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            format!(
                "an async delegate that never replies is cancelled after the timeout, got {}",
                terminate_replies::LAST.load(Ordering::SeqCst)
            ),
        )?;
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize =
            unsafe { msg_send![&*async_delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("a newer quit waits, answered {reply}"))?;
        let _: () =
            unsafe { msg_send![stale_sender, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == -1,
            "a stray late reply while a newer quit awaits Ardia is ignored and retires its expired entry",
        )?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let second_sender =
            own_quit_answer::LAST_SENDER.swap(std::ptr::null_mut(), Ordering::SeqCst);
        ensure(
            !second_sender.is_null(),
            "second async delegate received its own sender proxy",
        )?;
        let _: () =
            unsafe { msg_send![stale_sender, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == -1,
            "a repeated late reply on the stale proxy cannot settle the active quit",
        )?;
        let _: () = unsafe { msg_send![&*app, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 1,
            "after the timed-out attempt retired via its proxy, a later NSApp reply succeeds without an idle reply",
        )?;
        let _: () = unsafe { msg_send![stale_sender, release] };
        let _: () = unsafe { msg_send![second_sender, release] };

        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize =
            unsafe { msg_send![&*async_delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("a third quit waits, answered {reply}"))?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let third_sender =
            own_quit_answer::LAST_SENDER.swap(std::ptr::null_mut(), Ordering::SeqCst);
        pump_until_reply(Duration::from_secs(5));
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            "third async quit times out and records an expired attempt",
        )?;
        if !third_sender.is_null() {
            let _: () = unsafe { msg_send![third_sender, release] };
        }
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize =
            unsafe { msg_send![&*async_delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("a fourth quit waits, answered {reply}"))?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let fourth_sender =
            own_quit_answer::LAST_SENDER.swap(std::ptr::null_mut(), Ordering::SeqCst);
        let _: () = unsafe { msg_send![&*app, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == -1,
            "an untagged NSApp reply during a newer quit is absorbed when an earlier attempt timed out",
        )?;
        let _: () =
            unsafe { msg_send![fourth_sender, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 1,
            "an in-time reply through the active attempt's sender goes through",
        )?;
        let _: () = unsafe { msg_send![fourth_sender, release] };

        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize =
            unsafe { msg_send![&*async_delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("a fifth quit waits, answered {reply}"))?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let fifth_sender =
            own_quit_answer::LAST_SENDER.swap(std::ptr::null_mut(), Ordering::SeqCst);
        pump_until_reply(Duration::from_secs(5));
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            "fifth async quit times out and never replies",
        )?;
        if !fifth_sender.is_null() {
            let _: () = unsafe { msg_send![fifth_sender, release] };
        }
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize =
            unsafe { msg_send![&*async_delegate, applicationShouldTerminate: &*app] };
        ensure(reply == 2, format!("a sixth quit waits, answered {reply}"))?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let sixth_sender =
            own_quit_answer::LAST_SENDER.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if !sixth_sender.is_null() {
            let _: () = unsafe { msg_send![sixth_sender, release] };
        }
        let _: () = unsafe { msg_send![&*app, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == -1,
            "sixth quit absorbs fifth quit's late untagged reply",
        )?;
        pump_until_reply(Duration::from_secs(5));
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 0,
            "sixth quit times out and still records itself as expired",
        )?;
        terminate_replies::LAST.store(-1, Ordering::SeqCst);
        let reply: usize =
            unsafe { msg_send![&*async_delegate, applicationShouldTerminate: &*app] };
        ensure(
            reply == 2,
            format!("a seventh quit waits, answered {reply}"),
        )?;
        platform::answer_terminate(true, 0).map_err(|e| format!("answering yes: {e}"))?;
        let seventh_sender =
            own_quit_answer::LAST_SENDER.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if !seventh_sender.is_null() {
            let _: () = unsafe { msg_send![seventh_sender, release] };
        }
        let _: () = unsafe { msg_send![&*app, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == -1,
            "sixth quit's late untagged reply is absorbed instead of settling seventh quit",
        )?;
        let _: () = unsafe { msg_send![&*app, replyToApplicationShouldTerminate: Bool::YES] };
        ensure(
            terminate_replies::LAST.load(Ordering::SeqCst) == 1,
            "seventh quit's own NSApp reply succeeds once sixth quit's late reply is absorbed",
        )?;
        let _: () = unsafe { msg_send![&*app, setDelegate: std::ptr::null_mut::<AnyObject>()] };
        Ok(())
    }

    fn background_occlusion_respects_the_engine_switch(_: MainThreadMarker) -> Result<(), String> {
        use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject, Sel};
        use objc2::{ClassType, msg_send, sel};
        use std::ffi::c_char;

        unsafe extern "C" {
            fn ardia_bridge_run(argc: i32, argv: *const *const c_char, exit_code: *mut i32) -> i32;
        }

        extern "C-unwind" fn checker(class: &AnyClass, _: Sel) -> *const AnyClass {
            class
        }
        extern "C-unwind" fn run(
            _: &AnyClass,
            _: Sel,
            _: i32,
            _: *const *const c_char,
            _: &AnyObject,
        ) -> i32 {
            let class = AnyClass::get(c"WindowOcclusionCheckerMac").unwrap();
            let instance: *const AnyClass = unsafe { msg_send![class, sharedInstance] };
            i32::from(!instance.is_null())
        }

        platform::install_background_guard().map_err(|e| e.to_string())?;
        let mut engine = ClassBuilder::new(c"ArdiaCoreEngine", NSObject::class())
            .ok_or("unexpected engine class")?;
        let mut occlusion = ClassBuilder::new(c"WindowOcclusionCheckerMac", NSObject::class())
            .ok_or("unexpected occlusion checker")?;
        unsafe {
            occlusion.add_class_method(
                sel!(sharedInstance),
                checker as extern "C-unwind" fn(_, _) -> _,
            );
            engine.add_class_method(
                sel!(runWithArgc:argv:delegate:),
                run as extern "C-unwind" fn(_, _, _, _, _) -> _,
            );
        }
        occlusion.register();
        engine.register();
        let switch = c"--disable-backgrounding-occluded-windows";
        for (args, expected) in [
            (vec![c"ardia", c"--ardia-background"], 1),
            (vec![c"ardia", c"--", switch], 1),
            (vec![c"ardia", switch, c"--ardia-background"], 0),
            (vec![c"ardia", c"--ardia-background"], 1),
        ] {
            let argv: Vec<_> = args.iter().map(|arg| arg.as_ptr()).collect();
            let mut active = -1;
            let status = unsafe { ardia_bridge_run(argv.len() as i32, argv.as_ptr(), &mut active) };
            ensure(status == 0, format!("launch failed with {status}"))?;
            ensure(
                active == expected,
                format!("Chromium occlusion expected {expected} for {args:?}"),
            )?;
        }
        Ok(())
    }

    pub fn run() -> i32 {
        let Some(mtm) = MainThreadMarker::new() else {
            eprintln!("appkit checks need the main thread");
            return 1;
        };
        let child: Option<(&str, Check)> = match std::env::args().nth(1).as_deref() {
            Some(REVEAL_CHECK_CHILD) => Some(("reveal", reveal_in_finder_child)),
            Some(OPEN_CHECK_CHILD) => Some(("open", open_path_child)),
            Some(EDIT_MENU_CHECK_CHILD) => {
                Some(("Edit menu", edit_menu_rebuilds_keep_emoji_and_symbols_child))
            }
            _ => None,
        };
        if let Some((what, check)) = child {
            return match check(mtm) {
                Ok(()) => 0,
                Err(problem) => {
                    eprintln!("{what} check process FAILED: {problem}");
                    1
                }
            };
        }
        let checks: [(&str, Check); 24] = [
            (
                "a reveal reaches Finder only after the caller's stack unwinds",
                a_reveal_reaches_finder_only_after_the_callers_stack_unwinds,
            ),
            (
                "an open returns before Launch Services answers",
                an_open_returns_before_launch_services_answers,
            ),
            (
                "a hosted quit asks the host with no app delegate and after one is set",
                a_hosted_quit_asks_the_host_with_no_app_delegate_and_after_one_is_set,
            ),
            (
                "a system quit nobody holds is cancelled instead of waiting forever",
                a_system_quit_nobody_holds_is_cancelled_instead_of_waiting_forever,
            ),
            (
                "a later delegate that answers quits itself still waits for Ardia",
                a_later_delegate_that_answers_quits_itself_still_waits_for_ardia,
            ),
            (
                "a delegate subclass that asks super answers once after Ardia",
                a_delegate_subclass_that_asks_super_answers_once_after_ardia,
            ),
            (
                "a subclass asking super on a plain delegate quits once after Ardia",
                a_subclass_asking_super_on_a_plain_delegate_quits_once_after_ardia,
            ),
            (
                "an answer for a quit that already ended is ignored",
                an_answer_for_a_quit_that_already_ended_is_ignored,
            ),
            (
                "a delegate that cancels after Ardia says yes stops the quit",
                a_delegate_that_cancels_after_ardia_says_yes_stops_the_quit,
            ),
            (
                "a delegate that fails answering cancels the quit",
                a_delegate_that_fails_answering_cancels_the_quit,
            ),
            (
                "a delegate that answers later is cancelled if it never replies and late replies are ignored",
                a_delegate_that_answers_later_is_cancelled_if_it_never_replies_and_late_replies_are_ignored,
            ),
            (
                "menu bar materializes through AppKit",
                menu_bar_materializes_through_appkit,
            ),
            (
                "alerts materialize with the right buttons",
                alerts_materialize_with_the_right_buttons,
            ),
            (
                "long prompt values scroll on one line",
                long_prompt_values_scroll_on_one_line,
            ),
            (
                "engine classes are absent without the framework",
                engine_classes_are_absent_without_the_framework,
            ),
            (
                "background guard keeps test instances from activating",
                background_guard_keeps_test_instances_from_activating,
            ),
            (
                "background guard unhides an app macOS hid without activating",
                background_guard_unhides_an_app_macos_hid_without_activating,
            ),
            (
                "dialogs answer without showing in background",
                dialogs_answer_without_showing_in_background,
            ),
            (
                "workspace stays put in background",
                workspace_stays_put_in_background,
            ),
            (
                "menu installs as the main menu",
                menu_installs_as_the_main_menu,
            ),
            (
                "an Edit menu rebuild keeps Emoji & Symbols",
                edit_menu_rebuilds_keep_emoji_and_symbols,
            ),
            (
                "the tab under the pointer is found through its page view",
                the_tab_under_the_pointer_is_found_through_its_page_view,
            ),
            (
                "a live widget behind a hidden container keeps its frame",
                page_frames_distinguish_a_live_widget_from_a_hidden_one,
            ),
            (
                "a background window honors the Chromium occlusion switch",
                background_occlusion_respects_the_engine_switch,
            ),
        ];
        let mut failed = 0;
        for (name, check) in checks {
            match check(mtm) {
                Ok(()) => println!("test {name} ... ok"),
                Err(problem) => {
                    failed += 1;
                    println!("test {name} ... FAILED: {problem}");
                }
            }
        }
        println!(
            "\nappkit result: {} passed; {failed} failed",
            checks.len() - failed
        );
        i32::from(failed > 0)
    }
}

pub(super) use appkit::run;
