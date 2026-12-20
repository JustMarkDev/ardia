pub use fake_engine::run;

#[path = "."]
mod fake_engine {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use ardia_engine::abi::{AcEngineEvent, AcEngineReply};
    use ardia_engine::engine_api::*;
    use serde_json::{Value, json};

    #[cfg_attr(unix, path = "linux.rs")]
    #[cfg_attr(windows, path = "windows.rs")]
    mod platform;

    #[derive(Clone, Debug)]
    struct HostCall {
        verb: String,
        args: Value,
        window: u64,
    }

    type Sink = (AcEngineEvent, usize);
    type Task = (Instant, EngineTaskFn, usize);
    type HeldReply = (AcEngineReply, usize);
    type RejectedSlot = (u64, String, [f64; 4]);

    static STOPPING: AtomicBool = AtomicBool::new(false);
    static STOPPED: AtomicBool = AtomicBool::new(false);
    static AFTER_STOP: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static CALLS: Mutex<Vec<HostCall>> = Mutex::new(Vec::new());
    static REJECT_SLOT_ONCE: Mutex<Option<RejectedSlot>> = Mutex::new(None);
    static ATTACHED: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());
    static DETACHED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    static TASKS: Mutex<Vec<Task>> = Mutex::new(Vec::new());
    static HELD_SERVICES: Mutex<Vec<HeldReply>> = Mutex::new(Vec::new());
    static SINK: Mutex<Option<Sink>> = Mutex::new(None);
    static ASK: Mutex<Option<(AskFn, usize)>> = Mutex::new(None);
    static ASKING: AtomicBool = AtomicBool::new(false);
    static DURING_ASK: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static NEXT_TAB: AtomicU64 = AtomicU64::new(100);
    static UI_THREAD: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
    static OFF_THREAD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static STALL_FIRST_TAB_CREATE: AtomicBool = AtomicBool::new(true);
    const ENGINE_STALL: Duration = Duration::from_millis(450);

    fn note(what: &str) {
        if ASKING.load(Ordering::Acquire) {
            DURING_ASK.lock().unwrap().push(what.to_owned());
        }
        if STOPPED.load(Ordering::Acquire) {
            AFTER_STOP.lock().unwrap().push(what.to_owned());
        }
        let here = std::thread::current().id();
        if UI_THREAD.lock().unwrap().is_some_and(|ui| ui != here) {
            OFF_THREAD.lock().unwrap().push(what.to_owned());
        }
    }

    fn text(pointer: *const c_char) -> String {
        if pointer.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }

    unsafe extern "C" fn set_event_sink(sink: Option<AcEngineEvent>, context: *mut c_void) {
        note("setEventSink");
        *SINK.lock().unwrap() = sink.map(|sink| (sink, context as usize));
    }

    unsafe extern "C" fn host_call(
        verb: *const c_char,
        args: *const c_char,
        window: u64,
        reply: AcEngineReply,
        context: *mut c_void,
    ) {
        let verb = text(verb);
        note(&format!("hostCall {verb}"));
        if verb == "tab.create" && STALL_FIRST_TAB_CREATE.swap(false, Ordering::AcqRel) {
            std::thread::sleep(ENGINE_STALL);
        }
        let args: Value = serde_json::from_str(&text(args)).unwrap_or(Value::Null);
        let call = HostCall {
            verb: verb.clone(),
            args,
            window,
        };
        let reject_slot = {
            let mut reject = REJECT_SLOT_ONCE.lock().unwrap();
            let matches = verb == "tab.show"
                && reject.as_ref().is_some_and(|(window, key, before)| {
                    visible_slot(&call, *window, key).is_some_and(|slot| {
                        slot[0] == before[0]
                            && slot[1] == before[1]
                            && slot[2] != before[2]
                            && slot[3] != before[3]
                    })
                });
            if matches {
                reject.take();
            }
            matches
        };
        let profile_operation = call
            .args
            .get("op")
            .and_then(Value::as_str)
            .map(str::to_owned);
        CALLS.lock().unwrap().push(call);
        let answer = match verb.as_str() {
            "tab.show" if reject_slot => json!({ "error": "temporary placement failure" }),
            "tab.create" => json!({ "tab": NEXT_TAB.fetch_add(1, Ordering::Relaxed) }),
            "profile.op"
                if matches!(
                    profile_operation.as_deref(),
                    Some("container_clear" | "container_delete")
                ) =>
            {
                json!({ "ok": true })
            }
            "host.info" => json!({
                "chromium": "149.0.0.0",
                "chromiumVersion": "149.0.0.0",
                "launchArgs": ["fake_engine", "https://fake-engine.test/launched"],
            }),
            "tab.op" | "window.op" | "profile.op" | "engine.op" => {
                json!({ "error": "unsupported" })
            }
            _ => json!({ "ok": true }),
        };
        let answer = CString::new(answer.to_string()).unwrap();
        unsafe { reply(context, answer.as_ptr()) };
    }

    unsafe extern "C" fn engine_call(
        name: *const c_char,
        _profile: *const c_char,
        _args: *const c_char,
        reply: AcEngineReply,
        context: *mut c_void,
    ) {
        note(&format!("engineCall {}", text(name)));
        HELD_SERVICES
            .lock()
            .unwrap()
            .push((reply, context as usize));
    }

    unsafe extern "C" fn test_gate_refusal() -> *const c_char {
        std::ptr::null()
    }

    unsafe extern "C" fn post_task(delay: u64, task: EngineTaskFn, context: *mut c_void) -> i32 {
        if STOPPED.load(Ordering::Acquire) {
            AFTER_STOP.lock().unwrap().push("postTask".into());
        }
        if STOPPING.load(Ordering::Acquire) {
            return ARDIA_ENGINE_ERROR_STOPPING;
        }
        TASKS.lock().unwrap().push((
            Instant::now() + Duration::from_micros(delay),
            task,
            context as usize,
        ));
        ARDIA_ENGINE_OK
    }

    unsafe extern "C" fn attach_window(surface: *const ArdiaEngineWindowSurface) -> i32 {
        note("attachWindow");
        if surface.is_null() {
            return ARDIA_ENGINE_ERROR_BAD_ARGUMENT;
        }
        let surface = unsafe { *surface };
        ATTACHED
            .lock()
            .unwrap()
            .push((surface.kind, surface.window_handle));
        ARDIA_ENGINE_OK
    }

    unsafe extern "C" fn detach_window(window: u64) {
        note("detachWindow");
        DETACHED.lock().unwrap().push(window);
    }

    unsafe extern "C" fn set_question_handler(ask: Option<AskFn>, context: *mut c_void) {
        note("setQuestionHandler");
        *ASK.lock().unwrap() = ask.map(|ask| (ask, context as usize));
    }

    unsafe extern "C" fn take_answer(answers: *mut c_void, json: *const c_char) {
        let answers = unsafe { &mut *answers.cast::<Vec<Value>>() };
        answers.push(serde_json::from_str(&text(json)).unwrap_or(Value::Null));
    }

    fn ask(question: Value) -> Option<Value> {
        let (ask, context) = ASK
            .lock()
            .unwrap()
            .expect("the app installed its question handler");
        let question = CString::new(question.to_string()).unwrap();
        let mut answers: Vec<Value> = Vec::new();
        ASKING.store(true, Ordering::Release);
        unsafe {
            ask(
                context as *mut c_void,
                question.as_ptr(),
                take_answer,
                (&raw mut answers).cast(),
            )
        };
        ASKING.store(false, Ordering::Release);
        assert!(answers.len() <= 1, "a question got {answers:?}");
        answers.pop()
    }

    unsafe extern "C" fn set_display_dispatch(
        _dispatch: Option<EngineTaskFn>,
        _context: *mut c_void,
    ) {
        note("setDisplayDispatch");
    }

    fn table() -> &'static ArdiaEngineApi {
        Box::leak(Box::new(ArdiaEngineApi {
            version: ARDIA_ENGINE_API_VERSION,
            size: std::mem::size_of::<ArdiaEngineApi>() as u32,
            set_event_sink: Some(set_event_sink),
            host_call: Some(host_call),
            engine_call: Some(engine_call),
            test_gate_refusal: Some(test_gate_refusal),
            post_task: Some(post_task),
            watch_fd: platform::WATCH_FD,
            unwatch_fd: platform::UNWATCH_FD,
            display: platform::DISPLAY,
            attach_window: Some(attach_window),
            detach_window: Some(detach_window),
            set_question_handler: Some(set_question_handler),
            set_display_dispatch: Some(set_display_dispatch),
        }))
    }

    fn library_path() -> PathBuf {
        let prefix = format!("{}ardia_app_host", std::env::consts::DLL_PREFIX);
        let suffix = std::env::consts::DLL_SUFFIX;
        let exe = std::env::current_exe().expect("the harness knows where it is");
        let mut folders = Vec::new();
        for dir in exe.ancestors().skip(1) {
            folders.push(dir.to_path_buf());
            folders.push(dir.join("deps"));
            if let Ok(builds) = std::fs::read_dir(dir.join("build").join("ardia-app-host")) {
                folders.extend(builds.flatten().map(|build| build.path().join("out")));
            }
        }
        folders
            .iter()
            .filter_map(|folder| std::fs::read_dir(folder).ok())
            .flat_map(|entries| entries.flatten())
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with(&prefix) && name.ends_with(suffix)
            })
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .max_by_key(|(modified, _)| *modified)
            .map(|(_, path)| path)
            .unwrap_or_else(|| {
                panic!(
                    "the app library {prefix}*{suffix} wasn't built near {}",
                    exe.display()
                )
            })
    }

    fn run_due_tasks() {
        let now = Instant::now();
        let due: Vec<Task> = {
            let mut tasks = TASKS.lock().unwrap();
            let (due, later): (Vec<Task>, Vec<Task>) =
                tasks.drain(..).partition(|(at, ..)| *at <= now);
            *tasks = later;
            due
        };
        for (_, task, context) in due {
            unsafe { task(context as *mut c_void) };
        }
    }

    fn turn() {
        run_due_tasks();
        platform::pump_events();
    }

    fn longest_profiled_ms(dir: &std::path::Path) -> f64 {
        let mut longest: f64 = 0.0;
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if !(name.starts_with("profile-") && name.ends_with(".json")) {
                    continue;
                }
                let trace: Value = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or(Value::Null);
                for event in trace["traceEvents"].as_array().into_iter().flatten() {
                    if let Some(microseconds) = event["dur"].as_f64() {
                        longest = longest.max(microseconds / 1_000.0);
                    }
                }
            }
        }
        longest
    }

    fn pump_until(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while !done() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; host calls so far: {:?}",
                CALLS
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|call| format!("{} {} @{}", call.verb, call.args, call.window))
                    .collect::<Vec<_>>()
            );
            turn();
        }
    }

    fn send_event(topic: &str, payload: Value) {
        let sink = *SINK.lock().unwrap();
        let (sink, context) = sink.expect("the app installed its event sink");
        let topic = CString::new(topic).unwrap();
        let payload = CString::new(payload.to_string()).unwrap();
        unsafe { sink(context as *mut c_void, topic.as_ptr(), payload.as_ptr()) };
    }

    fn visible_slot(call: &HostCall, window: u64, key: &str) -> Option<[f64; 4]> {
        if call.window != window
            || call.args["key"] != key
            || call.args["unit"] != "px"
            || call.args["visible"] != true
        {
            return None;
        }
        Some([
            call.args["x"].as_f64()?,
            call.args["y"].as_f64()?,
            call.args["width"].as_f64()?,
            call.args["height"].as_f64()?,
        ])
    }

    fn calls(verb: &str) -> Vec<HostCall> {
        CALLS
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.verb == verb)
            .cloned()
            .collect()
    }

    pub fn run() {
        #[cfg(unix)]
        if std::env::var_os("DISPLAY").is_none_or(|display| display.is_empty()) {
            assert!(
                std::env::var_os("GPUI_ATTACHED_REQUIRE_DISPLAY").is_none(),
                "fake_engine needs an X server (run it under xvfb-run)"
            );
            eprintln!("fake_engine: skipped, DISPLAY is not set");
            return;
        }
        let data = tempfile::tempdir().expect("a scratch data folder");
        unsafe {
            std::env::set_var("ARDIA_DATA_DIR", data.path());
            std::env::set_var("ARDIA_BACKGROUND", "1");
            std::env::set_var("ARDIA_PROFILE", "trace");
        }
        *UI_THREAD.lock().unwrap() = Some(std::thread::current().id());
        let path = library_path();
        let library = unsafe { platform::load_like_the_engine(&path) }.unwrap_or_else(|e| {
            panic!(
                "{} didn't load: {e:?}{}",
                path.display(),
                platform::unresolved_imports(&path)
            )
        });
        let abi: ArdiaAppAbiVersionFn = *unsafe { library.get(b"ArdiaAppAbiVersion\0") }.unwrap();
        let start: ArdiaAppStartFn = *unsafe { library.get(b"ArdiaAppStart\0") }.unwrap();
        let stop: ArdiaAppStopFn = *unsafe { library.get(b"ArdiaAppStop\0") }.unwrap();
        let failure: ArdiaAppStartFailureTextFn =
            *unsafe { library.get(b"ArdiaAppStartFailureText\0") }.unwrap();
        platform::check_pre_translate(&library);

        assert_eq!(unsafe { abi() }, ARDIA_APP_ABI_VERSION);
        let table = table();
        let started = unsafe { start(table) };
        assert_eq!(
            started,
            ARDIA_APP_START_OK,
            "the app refused to start: {}",
            text(unsafe { failure() })
        );
        eprintln!("fake_engine: started");

        pump_until("a window to attach", 60, || {
            !ATTACHED.lock().unwrap().is_empty()
        });
        let (kind, handle) = ATTACHED.lock().unwrap()[0];
        assert_eq!(
            kind,
            platform::SURFACE_KIND,
            "the surface names the window system"
        );
        assert_ne!(handle, 0, "the surface names a real window");
        eprintln!("fake_engine: window {handle} attached");

        pump_until("tab.create for the engine's launch arguments", 30, || {
            calls("tab.create").iter().any(|call| {
                call.args.get("url").and_then(Value::as_str)
                    == Some("https://fake-engine.test/launched")
            })
        });
        pump_until("the event sink", 10, || SINK.lock().unwrap().is_some());
        send_event(
            "bridge",
            json!({ "event": "openUrls", "urls": ["https://fake-engine.test/"] }),
        );
        pump_until("tab.create from the bridge event", 30, || {
            calls("tab.create").iter().any(|call| {
                call.args.get("url").and_then(Value::as_str) == Some("https://fake-engine.test/")
            })
        });
        let created = calls("tab.create")
            .into_iter()
            .find(|call| {
                call.args.get("url").and_then(Value::as_str) == Some("https://fake-engine.test/")
            })
            .unwrap();
        let attached = |window: u64| {
            ATTACHED
                .lock()
                .unwrap()
                .iter()
                .any(|(_, handle)| *handle == window)
        };
        assert!(
            attached(created.window),
            "tab.create goes out in an attached GPUI window, not {}",
            created.window
        );
        let tab_window = created.window;
        let key = created.args["key"]
            .as_str()
            .expect("tab.create names its key")
            .to_owned();
        eprintln!("fake_engine: tab.create {key} in {tab_window}");

        pump_until("tab.show for the opened tab", 30, || {
            calls("tab.show")
                .iter()
                .any(|call| visible_slot(call, tab_window, &key).is_some())
        });
        let settled = Instant::now() + Duration::from_millis(200);
        pump_until("the initial layout to settle", 5, || {
            Instant::now() >= settled
        });
        let history = calls("tab.show");
        let [x, y, width, height] = history
            .iter()
            .rev()
            .find_map(|call| visible_slot(call, tab_window, &key))
            .expect("the tab was shown with a physical frame in its GPUI window");
        assert!(width > 0.0 && height > 0.0);
        assert!(x > 0.0 || y > 0.0);
        let [before_width, before_height] = platform::client_size(tab_window);
        assert!(width < before_width && height < before_height);
        assert!(x + width <= before_width && y + height <= before_height);
        *REJECT_SLOT_ONCE.lock().unwrap() = Some((tab_window, key.clone(), [x, y, width, height]));
        platform::resize_natively(tab_window, 937, 657);
        let mut after_size = [before_width, before_height];
        pump_until("the resized client bounds to apply", 15, || {
            after_size = platform::client_size(tab_window);
            after_size[0] != before_width && after_size[1] != before_height
        });
        let [after_width, after_height] = after_size;
        let expected = [
            x,
            y,
            width + (after_width - before_width),
            height + (after_height - before_height),
        ];
        pump_until("tab.show retries the exact resized web slot", 15, || {
            calls("tab.show")[history.len()..]
                .iter()
                .filter(|call| visible_slot(call, tab_window, &key) == Some(expected))
                .count()
                >= 2
        });
        assert!(REJECT_SLOT_ONCE.lock().unwrap().is_none());
        eprintln!("fake_engine: tab.show {key} in {tab_window}");

        let menu = |tab: &str| {
            ask(
                json!({ "question": "contextMenuItems", "tab": tab, "on": "selection", "value": "fake" }),
            )
        };
        assert_eq!(
            menu(&key).and_then(|items| items[0]["id"].as_str().map(str::to_owned)),
            Some("search".to_owned()),
            "a question naming the tab's key reaches the app's policy"
        );
        assert_eq!(
            menu("t-unknown"),
            None,
            "an unknown key gets the engine's default"
        );
        let key_a = |window: String| {
            ask(
                json!({ "question": "handleKey", "window": window, "event": {
                "kind": "down", "keyCode": 0, "characters": "a", "charactersIgnoringModifiers": "a",
                "modifiers": 0, "isRepeat": false
            } }),
            )
        };
        assert_eq!(
            key_a(tab_window.to_string()),
            Some(json!(false)),
            "a question naming a hosted window's handle reaches the app's policy"
        );
        assert_eq!(
            key_a("1".into()),
            None,
            "a window handle the app doesn't host gets the engine's default"
        );
        let shortcut = |tab: Option<&str>| {
            let mut question = json!({ "question": "extensionActionShortcut", "payload": {} });
            if let Some(tab) = tab {
                question["tab"] = json!(tab);
            }
            ask(question)
        };
        assert_eq!(
            shortcut(None),
            Some(json!(false)),
            "a question without a tab still reaches the app's policy"
        );
        assert_eq!(
            shortcut(Some("t-unknown")),
            None,
            "a question naming an unknown tab gets the engine's default"
        );
        ask(json!({ "question": "runContextMenu", "tab": key, "menu": { "items": [] } }));
        assert_eq!(
            DURING_ASK.lock().unwrap().clone(),
            Vec::<String>::new(),
            "the app called the engine while answering a question"
        );
        assert_eq!(
            ask(json!({ "question": "holdsTerminate" })),
            None,
            "holdsTerminate stays with the quit flow"
        );
        eprintln!("fake_engine: questions answered by the app's policy");

        send_event(
            "tab",
            json!({ "key": key, "name": "navigation", "data": {
                "url": "https://fake-engine.test/", "title": "Fake engine", "isLoading": false,
                "canGoBack": false, "canGoForward": false, "committedUrl": "https://fake-engine.test/"
            } }),
        );
        let settle = Instant::now() + Duration::from_millis(500);
        pump_until("a quiet moment", 5, || Instant::now() >= settle);

        let windows: Vec<u64> = ATTACHED
            .lock()
            .unwrap()
            .iter()
            .map(|(_, handle)| *handle)
            .collect();
        for window in &windows {
            platform::close_natively(*window);
        }
        pump_until("every closed window to detach", 30, || {
            let detached = DETACHED.lock().unwrap();
            windows.iter().all(|window| detached.contains(window))
        });
        let after_close = Instant::now() + Duration::from_secs(1);
        pump_until("a moment after the last window closed", 5, || {
            Instant::now() >= after_close
        });
        assert!(
            calls("app.quit").is_empty(),
            "closing the last window quit the app instead of leaving the quit to the engine"
        );
        eprintln!("fake_engine: the last window closed and the app kept running");

        let again = unsafe { start(table) };
        assert_ne!(again, ARDIA_APP_START_OK, "a second start is refused");
        assert!(
            !text(unsafe { failure() }).is_empty(),
            "a refused start says why"
        );

        let stopping = Instant::now();
        STOPPING.store(true, Ordering::Release);
        TASKS.lock().unwrap().clear();
        unsafe { stop() };
        STOPPED.store(true, Ordering::Release);
        assert!(
            stopping.elapsed() < Duration::from_secs(15),
            "stop returned promptly"
        );
        assert!(
            SINK.lock().unwrap().is_none(),
            "stop removes the event sink"
        );
        assert!(
            ASK.lock().unwrap().is_none(),
            "stop removes the question handler"
        );
        let held = std::mem::take(&mut *HELD_SERVICES.lock().unwrap());
        eprintln!(
            "fake_engine: stopped with {} unanswered engine calls dropped",
            held.len()
        );
        drop(held);
        TASKS.lock().unwrap().clear();
        #[cfg(unix)]
        platform::assert_no_watches();
        let quiet = Instant::now() + Duration::from_millis(300);
        while Instant::now() < quiet {
            turn();
        }
        let longest = longest_profiled_ms(data.path());
        assert!(
            longest >= (ENGINE_STALL.as_millis() - 50) as f64,
            "the hosted app's freeze watcher must see the engine call that held the UI thread for {} ms, but its profile trace's longest event was {longest} ms",
            ENGINE_STALL.as_millis()
        );
        eprintln!("fake_engine: freeze watcher saw a {longest} ms main-thread stall");
        let late = AFTER_STOP.lock().unwrap().clone();
        assert!(
            late.is_empty(),
            "the app called the engine after it stopped: {late:?}"
        );
        let off = OFF_THREAD.lock().unwrap().clone();
        assert!(
            off.is_empty(),
            "the app called the engine off its UI thread: {off:?}"
        );
        std::mem::forget(library);
        std::mem::forget(data);
        eprintln!("fake_engine: all checks passed");
    }
}
