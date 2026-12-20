pub(crate) fn run() {
    std::process::exit(macos::run());
}

mod macos {
    use std::collections::HashSet;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use ardia_app::webkit::page::{self, PageSpec};
    use ardia_app::webkit::page_events::PageEvent;
    use ardia_app::webkit::{
        WebKitEvent, content_rules, downloads, file_panel, services, site_settings,
    };
    use ardia_engine::{ArmedPanel, Rgba};
    use ardia_state::TabId;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObjectProtocol};
    use objc2::{ClassType, MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
    use objc2_app_kit::NSView;
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use objc2_web_kit::{
        WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
        WKWebViewConfiguration, WKWebpagePreferences,
    };
    use serde_json::Value;

    use crate::common::native::{Run, pump, pump_until as wait};

    fn fake_native_view_container_class() -> &'static AnyClass {
        AnyClass::get(c"GPUINativeViewContainer").unwrap_or_else(|| {
            ClassBuilder::new(c"GPUINativeViewContainer", class!(NSView))
                .expect("register GPUINativeViewContainer")
                .register()
        })
    }

    type Seen = Arc<Mutex<Vec<(TabId, WebKitEvent)>>>;

    const INDEX: &str = r#"<!doctype html><html><head><title>Native test</title>
<link rel="icon" href="/icon.png">
</head><body>
<p>needle one needle two needle three</p>
<form action="/login" method="post"><input name="user" value="me"><input type="password" name="pass"></form>
<img src="/blocked-by-rules.png"><img src="/allowed.png">
<script>setTimeout(() => window.open("/popup"), 50);</script>
</body></html>"#;

    const UPLOAD: &str = r#"<!doctype html><title>upload</title><input id="one" type="file" accept="image/*,.txt"><input id="many" type="file" multiple>
<script>for (const field of document.querySelectorAll("input")) field.addEventListener("change", () => { document.body.dataset[field.id] = [...field.files].map((f) => f.name).join(","); });</script>"#;
    const THEME: &str = r##"<!doctype html><html><head><title>Theme removal</title><meta name="theme-color" content="#2E86DE"></head><body style="margin:0;background:#1E5A3C;min-height:1000px">Theme removal</body></html>"##;
    const LONG_PROMPT: &str = r#"<!doctype html><title>long-prompt</title><script>addEventListener("load", () => setTimeout(() => { const value = "https://example.com/" + "reading-list/".repeat(12) + "end"; const kept = prompt("Edit Pinned Page", value) === value; const cancelled = prompt("Edit Pinned Page", value) === null; document.title = kept && cancelled ? "prompt-kept-then-cancelled" : "prompt-mismatch"; }, 0));</script>"#;
    const PICKER: &str = include_str!("../../assets/content_blocker/element_picker.js");

    fn picker_page() -> String {
        let nested = |depth: usize, inner: &str| {
            format!("{}{inner}{}", "<div>".repeat(depth), "</div>".repeat(depth))
        };
        format!(
            "<!doctype html><title>picker</title><body style=\"margin:0\"><main><div id=\"plain\">plain id</div><div class=\"card\">first card</div>{}{}{}{}<p>tail</p></main></body>",
            nested(14, "<span class=\"leaf-x\">deep leaf</span>"),
            nested(14, "<span>deep anonymous</span>"),
            nested(40, "<span>too deep</span>"),
            nested(40, "<span>too deep</span>"),
        )
    }

    static HELD_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

    struct Server {
        port: u16,
        requests: Mutex<HashSet<String>>,
        pending: Mutex<Option<TcpStream>>,
    }

    fn respond(mut stream: TcpStream, server: &Server) {
        let mut reader = BufReader::new(match stream.try_clone() {
            Ok(s) => s,
            Err(_) => return,
        });
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let mut length = 0usize;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                break;
            }
            if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                length = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0u8; length];
        let _ = reader.read_exact(&mut body);
        let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
        if path == "/pending" {
            *server.pending.lock().expect("pending request") = Some(stream);
            return;
        }
        if let Ok(mut seen) = server.requests.lock() {
            seen.insert(path.clone());
        }
        if path == "/held" {
            let deadline = Instant::now() + Duration::from_secs(30);
            while HELD_OPEN.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let (status, kind, extra, content): (&str, &str, &str, Vec<u8>) = match path.as_str() {
            "/" | "/again" | "/third" | "/held" | "/restored-waits" | "/restored-closed" => {
                ("200 OK", "text/html", "", INDEX.as_bytes().to_vec())
            }
            "/hsts" => (
                "200 OK",
                "text/html",
                "Strict-Transport-Security: max-age=60\r\n",
                b"<title>hsts</title>".to_vec(),
            ),
            "/download" => (
                "200 OK",
                "text/plain",
                "Content-Disposition: attachment; filename=\"native.txt\"\r\n",
                b"downloaded bytes".to_vec(),
            ),
            "/dialogs" => (
                "200 OK",
                "text/html",
                "",
                b"<title>dialogs</title><script>alert('a'); confirm('b'); prompt('c', 'd');</script>"
                    .to_vec(),
            ),
            "/long-prompt" => ("200 OK", "text/html", "", LONG_PROMPT.as_bytes().to_vec()),
            "/media" | "/media?reload" => (
                "200 OK",
                "text/html",
                "",
                b"<title>media</title><audio id=a src=\"/silence.wav\" muted></audio>".to_vec(),
            ),
            "/cookie" => (
                "200 OK",
                "text/html",
                "Set-Cookie: native=1; Path=/\r\n",
                b"<title>cookie</title>".to_vec(),
            ),
            "/strict" => ("200 OK", "text/html", "", b"<title>strict</title>".to_vec()),
            "/popper" => (
                "200 OK",
                "text/html",
                "",
                b"<title>popper</title><script>window.open(\"/popup\");</script>".to_vec(),
            ),
            "/upload" | "/upload?again" => ("200 OK", "text/html", "", UPLOAD.as_bytes().to_vec()),
            "/theme" => ("200 OK", "text/html", "", THEME.as_bytes().to_vec()),
            "/picker" => ("200 OK", "text/html", "", picker_page().into_bytes()),
            "/popup" | "/allowed-popup" => ("200 OK", "text/html", "", b"<title>popup</title>".to_vec()),
            "/cookie-popper" => (
                "200 OK",
                "text/html",
                "",
                b"<title>cookie-popper</title><script>window.open(location.protocol + \"//localhost:\" + location.port + \"/allowed-popup\");</script>".to_vec(),
            ),
            "/opener" => (
                "200 OK",
                "text/html",
                "",
                b"<title>opener</title><script>const w = window.open(\"about:blank\"); setTimeout(() => { try { w.close(); } catch (e) {} }, 300);</script>".to_vec(),
            ),
            _ => ("404 Not Found", "text/plain", "", b"missing".to_vec()),
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
            content.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&content);
    }

    fn closed_port_url() -> Option<String> {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        drop(listener);
        Some(format!("http://127.0.0.1:{port}/"))
    }

    fn serve() -> Option<Arc<Server>> {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let server = Arc::new(Server {
            port: listener.local_addr().ok()?.port(),
            requests: Mutex::default(),
            pending: Mutex::default(),
        });
        let serving = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = serving.clone();
                std::thread::spawn(move || respond(stream, &server));
            }
        });
        Some(server)
    }

    fn any(seen: &Seen, test: impl Fn(&WebKitEvent) -> bool) -> bool {
        seen.lock()
            .is_ok_and(|events| events.iter().any(|(_, e)| test(e)))
    }

    fn deflate(text: &str) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = encoder.write_all(text.as_bytes());
        encoder.finish().unwrap_or_default()
    }

    fn rules(dir: &Path) -> PathBuf {
        let resources = dir.join("Resources");
        let folder = resources.join("ContentRules");
        let _ = std::fs::create_dir_all(&folder);
        let _ = std::fs::write(
            folder.join("rulesets.json"),
            r#"{"version":"native-test","digest":"nativetest","rulesets":[{"id":"native","enabled":true}]}"#,
        );
        let rule = r#"{"action":{"type":"block"},"trigger":{"url-filter":"blocked-by-rules"}}"#;
        let _ = std::fs::write(
            folder.join("native.rules"),
            deflate(&format!("b1\t{rule}\n")),
        );
        resources
    }

    fn spec(tab: &TabId, url: String, seen: &Seen) -> PageSpec {
        let sink = seen.clone();
        PageSpec {
            tab: tab.clone(),
            profile: "native-test".into(),
            private: false,
            url,
            zoom: 1.0,
            muted: false,
            inspectable: false,
            hidden_until_painted: true,
            backdrop: None,
            generation: page::next_generation(),
            sink: Arc::new(move |tab: TabId, event: WebKitEvent| {
                if let Ok(mut events) = sink.lock() {
                    events.push((tab, event));
                }
            }),
        }
    }

    fn cookie_of(tab: &TabId) -> Option<String> {
        let answer: Arc<Mutex<Option<Option<String>>>> = Arc::new(Mutex::new(None));
        let slot = answer.clone();
        page::evaluate(
            tab,
            "post(\"result\", JSON.stringify(document.cookie))",
            Box::new(move |value| {
                if let Ok(mut slot) = slot.lock() {
                    *slot = Some(value);
                }
            }),
        );
        wait(5, || answer.lock().is_ok_and(|a| a.is_some()))
            .then(|| answer.lock().ok().and_then(|a| a.clone()).flatten())
            .flatten()
    }

    fn held_offer(seen: &Seen) -> Option<String> {
        seen.lock().ok().and_then(|events| {
            events.iter().find_map(|(_, e)| match e {
                WebKitEvent::OpenPopup { held, .. } => Some(held.clone()),
                _ => None,
            })
        })
    }

    fn pick_rule(tab: &TabId, text: &str) -> Option<Value> {
        let script = format!(
            r#"const el = [...document.querySelectorAll("main *")].find((n) => n.childElementCount === 0 && n.textContent === {text});
const box = el.getBoundingClientRect();
const x = box.left + 4;
const y = box.top + box.height / 2;
const picker = window[Symbol.for("ardia.elementPicker")];
picker.start([x, y]).then((r) => {{
  const found = r && r.selector ? [...document.querySelectorAll(r.selector)] : [];
  const allShown = [...document.querySelectorAll("main *")].every((node) => getComputedStyle(node).display !== "none");
  if (r && r.selector) picker.unhide([r.selector]);
  post("result", JSON.stringify({{ selector: (r && r.selector) || null, refused: !!(r && r.refused), notUnique: !!(r && r.notUnique), matches: found.length, own: found.includes(el), allShown }}));
}});
document.dispatchEvent(new MouseEvent("click", {{ bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y }}));"#,
            text = serde_json::to_string(text).ok()?,
        );
        evaluated_on(tab, &script).and_then(|json| serde_json::from_str(&json).ok())
    }

    fn picked_rules_find_only_the_picked_element(run: &mut Run, tab: &TabId) {
        let installed = evaluated_on(tab, &format!("{PICKER}\npost(\"result\", \"1\")"));
        if installed.as_deref() != Some("1") {
            run.check("the element picker installs in the page", false);
            return;
        }
        for text in ["plain id", "first card", "deep leaf", "deep anonymous"] {
            let picked = pick_rule(tab, text);
            let only = picked.as_ref().is_some_and(|p| {
                p["matches"] == 1 && p["own"] == true && p["selector"].is_string()
            });
            if !only {
                eprintln!("picked {text}: {picked:?}");
            }
            run.check(
                &format!("Hide Element's rule for \"{text}\" finds only the picked element"),
                only,
            );
        }
        let refused = pick_rule(tab, "too deep");
        let turned_down = refused.as_ref().is_some_and(|p| {
            p["refused"] == true
                && p["notUnique"] == true
                && p["selector"].is_null()
                && p["allShown"] == true
        });
        if !turned_down {
            eprintln!("picked too deep: {refused:?}");
        }
        run.check(
            "Hide Element turns down a pick no rule can single out, and hides nothing",
            turned_down,
        );
    }

    fn evaluated_on(tab: &TabId, script: &str) -> Option<String> {
        let answer: Arc<Mutex<Option<Option<String>>>> = Arc::new(Mutex::new(None));
        let slot = answer.clone();
        page::evaluate(
            tab,
            script,
            Box::new(move |value| {
                if let Ok(mut slot) = slot.lock() {
                    *slot = Some(value);
                }
            }),
        );
        wait(5, || answer.lock().is_ok_and(|a| a.is_some()));
        answer.lock().ok().and_then(|a| a.clone()).flatten()
    }

    type Asks = Arc<Mutex<Vec<file_panel::UploadAsk>>>;
    type Answers = Arc<Mutex<std::collections::VecDeque<ArmedPanel>>>;

    fn picked_names(tab: &TabId, field: &str) -> Option<String> {
        evaluated_on(
            tab,
            &format!("post(\"result\", JSON.stringify(document.body.dataset.{field} || \"\"))"),
        )
        .and_then(|json| serde_json::from_str::<String>(&json).ok())
    }

    fn click_field(tab: &TabId, field: &str) {
        let _ = evaluated_on(
            tab,
            &format!(
                "document.body.dataset.{field} = \"\"; document.getElementById(\"{field}\").click(); post(\"result\", \"1\")"
            ),
        );
    }

    const OFFSCREEN_SIZE: NSSize = NSSize::new(800.0, 600.0);

    fn host_in_window(tab: &TabId) -> Option<objc2::rc::Retained<AnyObject>> {
        let view = page::view(tab)?;
        unsafe {
            let view = &*view.0.cast::<NSView>();
            view.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), OFFSCREEN_SIZE));
            offscreen_window_showing(view)
        }
    }

    fn offscreen_window_showing(view: &NSView) -> Option<Retained<AnyObject>> {
        unsafe {
            let frame = NSRect::new(NSPoint::new(-20000.0, -20000.0), OFFSCREEN_SIZE);
            let window: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: frame,
                styleMask: 0usize,
                backing: 2usize,
                defer: objc2::runtime::Bool::YES
            ];
            let window = Retained::from_raw(window)?;
            let _: () = msg_send![&*window, setReleasedWhenClosed: objc2::runtime::Bool::NO];
            let content: *mut AnyObject = msg_send![&*window, contentView];
            let _: () = msg_send![content, addSubview: view];
            let _: () = msg_send![&*window, orderBack: std::ptr::null::<AnyObject>()];
            Some(window)
        }
    }

    fn webkit_switch_frame_follows_native_visibility(run: &mut Run, base: &str) {
        use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
        use ardia_state::{
            BrowserState, BrowserStore, ids::IdGen, persistence::session::SessionData,
        };
        use ardia_ui::UiHost;

        let _scope = ardia_app::control_scope::ControlScope::isolated();
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(SessionData::fresh(Default::default()), 0),
            IdGen::with_launch("webkit-switch-frame"),
        ));
        let app = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            CoordinatorConfig {
                scratch: true,
                ..Default::default()
            },
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let tab = TabId::new("webkit-switch-frame");
        page::open(spec(&tab, format!("{base}/theme"), &seen));
        let frame = || app.page_frame(&tab);
        let detached = frame();
        run.check(
            "the switch host reports a detached WebKit page as hidden",
            detached.is_some_and(|frame| frame.widget_hidden),
        );
        let presents_after = |before: Option<ardia_engine::PageFrame>| {
            wait(5, || {
                before.zip(frame()).is_some_and(|(before, current)| {
                    !current.widget_hidden && before.mark != current.mark
                })
            })
        };
        let Some((web, window, container)) = host_in_hidden_container(&tab) else {
            page::close(&tab);
            run.check(
                "the WebKit switch test page mounts in a hidden native container",
                false,
            );
            return;
        };
        unsafe {
            let _: () = msg_send![&*web, _setWindowOcclusionDetectionEnabled: false];
        }
        let mounted = frame();
        run.check(
            "the switch host reports a WebKit page mounted in a hidden container as hidden",
            mounted.is_some_and(|frame| frame.widget_hidden),
        );
        container.setHidden(false);
        run.check(
            "the switch host reports a WebKit page whose container is shown as visible",
            frame().is_some_and(|frame| !frame.widget_hidden),
        );
        run.check(
            "a WebKit page's first presentation after mounting advances the switch host's mark",
            presents_after(mounted),
        );
        let drawn = frame();
        container.setHidden(true);
        let hidden = frame();
        run.check(
            "hiding the container keeps the drawn mark and reports the WebKit page as hidden",
            drawn
                .zip(hidden)
                .is_some_and(|(drawn, hidden)| hidden.widget_hidden && hidden.mark == drawn.mark),
        );
        container.setHidden(false);
        run.check(
            "a WebKit page shown again advances the mark only after it presents again",
            presents_after(hidden),
        );
        let before_move = frame();
        web.removeFromSuperview();
        let moved = host_in_window(&tab);
        run.check(
            "a WebKit page moved straight into a shown window advances the mark once it presents there",
            moved.is_some() && presents_after(before_move),
        );
        container.setHidden(true);
        container.addSubview(&web);
        container.setHidden(false);
        page::close(&tab);
        web.removeFromSuperview();
        unsafe {
            let _: () = msg_send![&*window, close];
            if let Some(moved) = moved {
                let _: () = msg_send![&*moved, close];
            }
        }
        pump(Duration::from_millis(500));
        run.check(
            "a WebKit page closed just after unhiding outlives its late presentation with no switch frame",
            frame().is_none(),
        );
    }

    fn host_in_hidden_container(
        tab: &TabId,
    ) -> Option<(Retained<WKWebView>, Retained<AnyObject>, Retained<NSView>)> {
        let web = page::web_of(tab)?;
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), OFFSCREEN_SIZE);
        let container: Retained<NSView> = unsafe {
            let container: objc2::rc::Allocated<NSView> =
                msg_send![fake_native_view_container_class(), alloc];
            msg_send![container, initWithFrame: bounds]
        };
        container.setHidden(true);
        web.setFrame(bounds);
        container.addSubview(&web);
        let window = offscreen_window_showing(&container)?;
        Some((web, window, container))
    }

    fn worker_opener_follows_native_visibility(run: &mut Run, base: &str) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let [a, b] = ["worker-a", "worker-b"].map(|id| {
            let tab = TabId::new(id);
            page::open(spec(&tab, format!("{base}/strict"), &seen));
            let (web, window, container) =
                host_in_hidden_container(&tab).expect("mount worker opener");
            (tab, web, window, container)
        });
        run.check(
            "both worker openers commit the same origin",
            wait(10, || {
                [&a.0, &b.0].into_iter().all(|tab| {
                    page::committed_document(tab).is_some_and(|(_, origin)| origin == base)
                })
            }),
        );
        let opener = || page::live_tab_for("native-test", Some(base)).map(|(tab, _)| tab);
        for ((shown, _, _, front), (_, web, _, back)) in [(&a, &b), (&b, &a)] {
            front.setHidden(false);
            back.setHidden(true);
            run.check(
                "a worker prefers the shown tab over a tab hidden by its container",
                web.window().is_some()
                    && !web.isHidden()
                    && web.isHiddenOrHasHiddenAncestor()
                    && opener().as_ref() == Some(shown),
            );
            web.removeFromSuperview();
            run.check(
                "a worker prefers the shown tab over a detached tab",
                web.window().is_none()
                    && !web.isHiddenOrHasHiddenAncestor()
                    && opener().as_ref() == Some(shown),
            );
            back.addSubview(web);
        }
        for (tab, web, window, _) in [a, b] {
            page::close(&tab);
            web.removeFromSuperview();
            unsafe {
                let _: () = msg_send![&*window, close];
            }
        }
    }

    struct PromptField {
        value: String,
        width: f64,
        editable: bool,
        single_line: bool,
        scrollable: bool,
        wraps: bool,
    }

    fn shown_dialog_view(tab: &TabId, tag: isize) -> Option<Retained<AnyObject>> {
        let web: *mut AnyObject = page::view(tab)?.0.cast();
        unsafe { msg_send![web, viewWithTag: tag] }
    }

    fn press_dialog_button(tab: &TabId, tag: isize) -> bool {
        shown_dialog_view(tab, tag).is_some_and(|button| unsafe {
            let _: () = msg_send![&*button, performClick: std::ptr::null::<AnyObject>()];
            true
        })
    }

    fn shown_prompt_field(tab: &TabId) -> Option<PromptField> {
        let field = shown_dialog_view(tab, page::DIALOG_FIELD_TAG)?;
        unsafe {
            let is_text_field: bool = msg_send![&*field, isKindOfClass: class!(NSTextField)];
            if !is_text_field {
                return None;
            }
            let value: Retained<NSString> = msg_send![&*field, stringValue];
            let frame: NSRect = msg_send![&*field, frame];
            let cell: Retained<AnyObject> = msg_send![&*field, cell];
            Some(PromptField {
                value: value.to_string(),
                width: frame.size.width,
                editable: msg_send![&*field, isEditable],
                single_line: msg_send![&*field, usesSingleLineMode],
                scrollable: msg_send![&*cell, isScrollable],
                wraps: msg_send![&*cell, wraps],
            })
        }
    }

    fn long_prompts_stay_on_one_scrolling_line(
        run: &mut Run,
        tab: &TabId,
        base: &str,
        seen: &Seen,
    ) {
        let Some(window) = host_in_window(tab) else {
            run.check("the page hosts in a window for the prompt check", false);
            return;
        };
        let expected = format!("https://example.com/{}end", "reading-list/".repeat(12));
        page::load(tab, &format!("{base}/long-prompt"));
        let mut field = None;
        wait(10, || {
            field = shown_prompt_field(tab);
            field.is_some()
        });
        run.check(
            "a page prompt shows its field while ARDIA_BACKGROUND is unset",
            std::env::var_os("ARDIA_BACKGROUND").is_none() && field.is_some(),
        );
        if let Some(field) = &field {
            eprintln!(
                "prompt field: width={} editable={} singleLine={} scrollable={} wraps={} chars={}",
                field.width,
                field.editable,
                field.single_line,
                field.scrollable,
                field.wraps,
                field.value.chars().count()
            );
            run.check(
                "a long prompt value stays on one horizontally scrolling line",
                field.value == expected
                    && field.editable
                    && field.single_line
                    && field.scrollable
                    && !field.wraps
                    && field.width == 340.0,
            );
        }
        let first = shown_dialog_view(tab, page::DIALOG_FIELD_TAG);
        let accepted = press_dialog_button(tab, page::DIALOG_FIRST_BUTTON);
        let next_shown = wait(10, || {
            shown_dialog_view(tab, page::DIALOG_FIELD_TAG).is_some_and(|next| {
                first
                    .as_ref()
                    .is_some_and(|first| !std::ptr::eq(&*next, &**first))
            })
        });
        let cancelled = next_shown && press_dialog_button(tab, page::DIALOG_FIRST_BUTTON + 1);
        run.check(
            "OK hands the page the long value unchanged and Cancel hands it null",
            field.is_some()
                && accepted
                && cancelled
                && wait(10, titled(seen, "prompt-kept-then-cancelled")),
        );
        unsafe {
            let web: *mut AnyObject = page::view(tab).map_or(std::ptr::null_mut(), |v| v.0.cast());
            if !web.is_null() {
                let _: () = msg_send![web, removeFromSuperview];
            }
            let _: () = msg_send![&*window, close];
        }
    }

    fn uploads_reach_the_page(
        run: &mut Run,
        tab: &TabId,
        dir: &Path,
        base: &str,
        seen: &Seen,
        server: &Server,
    ) {
        let asks: Asks = Arc::new(Mutex::new(Vec::new()));
        let answers: Answers = Arc::new(Mutex::new(std::collections::VecDeque::new()));
        let (seen_asks, queued) = (asks.clone(), answers.clone());
        file_panel::install(Arc::new(move |_tab, ask| {
            if let Ok(mut seen) = seen_asks.lock() {
                seen.push(ask.clone());
            }
            queued
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front())
                .unwrap_or(ArmedPanel::Cancel)
        }));
        let files: Vec<String> = ["a.txt", "b.txt"]
            .iter()
            .map(|name| {
                let path = dir.join(name);
                let _ = std::fs::write(&path, name.as_bytes());
                path.to_string_lossy().into_owned()
            })
            .collect();
        let answer = |panel: ArmedPanel| {
            if let Ok(mut q) = answers.lock() {
                q.push_back(panel);
            }
        };
        let asked = || asks.lock().map(|a| a.clone()).unwrap_or_default();

        click_field(tab, "many");
        pump(Duration::from_millis(500));
        run.check(
            "a file field on a page outside any window is never offered a panel",
            asked().is_empty() && picked_names(tab, "many").as_deref() == Some(""),
        );

        let Some(window) = host_in_window(tab) else {
            run.check("the page hosts in a window for the upload checks", false);
            return;
        };
        answer(ArmedPanel::Chose(files.clone()));
        click_field(tab, "many");
        run.check(
            "a multiple file field receives every chosen file through the WebKit panel",
            wait(5, || {
                picked_names(tab, "many").as_deref() == Some("a.txt,b.txt")
            }) && asked().last().is_some_and(|a| a.multiple && !a.directories),
        );
        answer(ArmedPanel::Chose(files.clone()));
        click_field(tab, "one");
        run.check(
            "a single file field receives only the first chosen file",
            wait(5, || picked_names(tab, "one").as_deref() == Some("a.txt"))
                && asked().last().is_some_and(|a| !a.multiple),
        );
        answer(ArmedPanel::Cancel);
        click_field(tab, "one");
        let cancelled_quietly =
            wait(5, || asked().len() == 3) && picked_names(tab, "one").as_deref() == Some("");
        answer(ArmedPanel::Chose(vec![files[1].clone()]));
        click_field(tab, "one");
        run.check(
            "a cancelled panel leaves the field empty and the next pick still lands",
            cancelled_quietly
                && wait(5, || picked_names(tab, "one").as_deref() == Some("b.txt"))
                && asked().len() == 4,
        );
        answer(ArmedPanel::NotArmed);
        click_field(tab, "one");
        let sheet_up = wait(5, || {
            let sheet: Option<objc2::rc::Retained<AnyObject>> =
                unsafe { msg_send![&*window, attachedSheet] };
            sheet.is_some_and(|sheet| unsafe {
                let open: objc2::runtime::Bool =
                    msg_send![&*sheet, isKindOfClass: class!(NSOpenPanel)];
                open.as_bool()
            })
        });
        let before = seen.lock().map(|events| events.len()).unwrap_or(0);
        page::load(tab, &format!("{base}/upload?again"));
        let sheet_gone = wait(5, || {
            let sheet: Option<objc2::rc::Retained<AnyObject>> =
                unsafe { msg_send![&*window, attachedSheet] };
            sheet.is_none()
        });
        run.check(
            "an unarmed chooser shows the open panel as a sheet, and leaving the page takes it away",
            sheet_up
                && sheet_gone
                && wait(10, || {
                    seen.lock().is_ok_and(|events| {
                        events.iter().skip(before).any(|(_, e)| {
                            matches!(e, WebKitEvent::Navigation(n) if n.url.ends_with("/upload?again") && !n.loading)
                        })
                    })
                }),
        );
        let committed = page::committed_document(tab);
        let expected_origin = site_settings::origin_of(base);
        page::load(tab, &format!("http://localhost:{}/pending", server.port));
        let pending = wait(10, || {
            server.pending.lock().is_ok_and(|request| request.is_some())
        });
        run.check("the cross-origin request reaches the server", pending);
        let during_pending = page::committed_document(tab);
        run.check(
            "a pending navigation keeps the committed document count and origin paired",
            pending
                && committed.as_ref().is_some_and(|(count, origin)| {
                    *count > 0 && Some(origin.as_str()) == expected_origin.as_deref()
                })
                && during_pending == committed,
        );
        page::stop(tab);
        drop(server.pending.lock().expect("pending request").take());
        run.check(
            "the pending navigation stops",
            wait(5, || !services::page_loading(tab)),
        );
        unsafe {
            let view: *mut AnyObject = page::view(tab).map_or(std::ptr::null_mut(), |v| v.0.cast());
            if !view.is_null() {
                let _: () = msg_send![view, removeFromSuperview];
            }
            let _: () = msg_send![&*window, close];
        }
    }

    struct Backdrop {
        color: Rgba,
        size: [f64; 2],
    }

    fn backdrop_of(tab: &TabId) -> Option<Backdrop> {
        backdrop_on(page::view(tab)?)
    }

    fn backdrop_on(view: ardia_engine::NativeViewHandle) -> Option<Backdrop> {
        unsafe {
            let web: *mut AnyObject = view.0.cast();
            let layer: Option<Retained<AnyObject>> = msg_send![web, layer];
            let sublayers: Option<Retained<AnyObject>> = msg_send![&*layer?, sublayers];
            let sublayers = sublayers?;
            let count: usize = msg_send![&*sublayers, count];
            (0..count).find_map(|index| {
                let sublayer: Retained<AnyObject> = msg_send![&*sublayers, objectAtIndex: index];
                let name: Option<Retained<NSString>> = msg_send![&*sublayer, name];
                if name?.to_string() != "ardia.unpaintedBackdrop" {
                    return None;
                }
                let cg: *const objc2_core_graphics::CGColor =
                    msg_send![&*sublayer, backgroundColor];
                let color: Option<Retained<AnyObject>> =
                    msg_send![class!(NSColor), colorWithCGColor: cg];
                let srgb: Retained<AnyObject> = msg_send![class!(NSColorSpace), sRGBColorSpace];
                let color: Option<Retained<AnyObject>> =
                    msg_send![&*color?, colorUsingColorSpace: &*srgb];
                let color = color?;
                let frame: NSRect = msg_send![&*sublayer, frame];
                Some(Backdrop {
                    color: Rgba {
                        r: msg_send![&*color, redComponent],
                        g: msg_send![&*color, greenComponent],
                        b: msg_send![&*color, blueComponent],
                        a: msg_send![&*color, alphaComponent],
                    },
                    size: [frame.size.width, frame.size.height],
                })
            })
        }
    }

    fn backdrop_is(tab: &TabId, color: Rgba, size: Option<[f64; 2]>) -> bool {
        backdrop_matches(backdrop_of(tab), color, size)
    }

    fn backdrop_matches(shown: Option<Backdrop>, color: Rgba, size: Option<[f64; 2]>) -> bool {
        shown.is_some_and(|shown| {
            let close = |a: f64, b: f64, slack: f64| (a - b).abs() < slack;
            let shown_color = shown.color;
            [
                (shown_color.r, color.r),
                (shown_color.g, color.g),
                (shown_color.b, color.b),
                (shown_color.a, color.a),
            ]
            .into_iter()
            .all(|(a, b)| close(a, b, 0.01))
                && size.is_none_or(|[w, h]| {
                    close(shown.size[0], w, 1.0) && close(shown.size[1], h, 1.0)
                })
        })
    }

    fn a_peek_page_waits_for_its_first_paint_on_ardias_backdrop(
        run: &mut Run,
        base: &str,
        server: &Server,
    ) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let tab = TabId::new("native-peek-backdrop");
        let light = Rgba {
            r: 0.95,
            g: 0.94,
            b: 0.93,
            a: 1.0,
        };
        let dark = Rgba {
            r: 0.14,
            g: 0.15,
            b: 0.16,
            a: 1.0,
        };
        HELD_OPEN.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut peek = spec(&tab, format!("{base}/held"), &seen);
        peek.hidden_until_painted = false;
        peek.backdrop = Some(light);
        let opened = page::open(peek).is_some();
        let alpha = page::view(&tab).map(|view| unsafe {
            let alpha: f64 = msg_send![view.0.cast::<AnyObject>(), alphaValue];
            alpha
        });
        run.check(
            "a Peek's page shows before its first paint, over Ardia's backdrop color",
            opened && alpha == Some(1.0) && backdrop_is(&tab, light, None),
        );
        let window = host_in_window(&tab);
        if let Some(view) = page::view(&tab) {
            unsafe {
                let web: *mut AnyObject = view.0.cast();
                let _: () = msg_send![web, _setWindowOcclusionDetectionEnabled: false];
            }
        }
        let asked = wait(10, || {
            server
                .requests
                .lock()
                .is_ok_and(|requests| requests.contains("/held"))
        });
        run.check(
            "the backdrop stays and fills the page once it is in a window, while its navigation is pending",
            window.is_some() && asked && wait(5, || backdrop_is(&tab, light, Some([800.0, 600.0]))),
        );
        if let Some(view) = page::view(&tab) {
            unsafe {
                let web: *mut AnyObject = view.0.cast();
                let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(640.0, 480.0));
                let _: () = msg_send![web, setFrame: frame];
            }
        }
        run.check(
            "the backdrop follows the page when it is resized",
            wait(5, || backdrop_is(&tab, light, Some([640.0, 480.0]))),
        );
        page::recolor_backdrop(&tab, dark);
        run.check(
            "an appearance change recolors the backdrop of a page that hasn't painted",
            wait(5, || backdrop_is(&tab, dark, Some([640.0, 480.0]))),
        );
        HELD_OPEN.store(false, std::sync::atomic::Ordering::SeqCst);
        run.check(
            "the backdrop lifts once the page paints",
            wait(20, || backdrop_of(&tab).is_none()),
        );
        unsafe {
            let view: *mut AnyObject =
                page::view(&tab).map_or(std::ptr::null_mut(), |v| v.0.cast());
            if !view.is_null() {
                let _: () = msg_send![view, removeFromSuperview];
            }
            if let Some(window) = &window {
                let _: () = msg_send![&**window, close];
            }
        }
        page::close(&tab);
        a_held_old_webkit_page_takes_a_new_backdrop_color(run, base, light, dark);
    }

    fn a_held_old_webkit_page_takes_a_new_backdrop_color(
        run: &mut Run,
        base: &str,
        light: Rgba,
        dark: Rgba,
    ) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let tab = TabId::new("native-held-backdrop");
        HELD_OPEN.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut peek = spec(&tab, format!("{base}/held"), &seen);
        peek.hidden_until_painted = false;
        peek.backdrop = Some(dark);
        let opened = page::open(peek).is_some();
        let held = page::hold_retiring(&tab).is_some();
        let before = page::retiring_view(&tab).and_then(backdrop_on);
        page::recolor_backdrop(&tab, light);
        run.check(
            "a WebKit page held over a swap takes its window's new backdrop color",
            opened
                && held
                && page::view(&tab).is_none()
                && backdrop_matches(before, dark, None)
                && wait(5, || {
                    backdrop_matches(page::retiring_view(&tab).and_then(backdrop_on), light, None)
                }),
        );
        page::release_retiring(&tab);
        HELD_OPEN.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    fn theme_removals_resample_the_page(run: &mut Run, base: &str) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let tab = TabId::new("native-theme-removals");
        let opened = page::open(spec(&tab, format!("{base}/theme"), &seen)).is_some();
        let window = host_in_window(&tab);
        if let Some(view) = page::view(&tab) {
            unsafe {
                let web: *mut AnyObject = view.0.cast();
                let _: () = msg_send![web, _setWindowOcclusionDetectionEnabled: false];
            }
        }
        let has_theme = |expected: &str| {
            any(
                &seen,
                |event| matches!(event, WebKitEvent::Navigation(nav) if nav.theme_color.as_deref() == Some(expected)),
            )
        };
        let loaded_with_theme = || {
            any(
                &seen,
                |event| matches!(event, WebKitEvent::Navigation(nav) if !nav.loading && nav.theme_color.as_deref() == Some("#2E86DE")),
            )
        };
        run.check(
            "the theme fixture starts with its blue meta tint",
            opened && window.is_some() && wait(20, loaded_with_theme),
        );
        for (name, script, expected) in [
            (
                "removing the theme meta resamples the body tint",
                "document.querySelector('meta[name=\"theme-color\"]').remove(); post('result', '1')",
                "#1E5A3C",
            ),
            (
                "adding the theme meta restores the meta tint",
                "const meta = document.createElement('meta'); meta.name = 'theme-color'; meta.content = '#2E86DE'; document.head.append(meta); post('result', '1')",
                "#2E86DE",
            ),
            (
                "removing the head resamples the body tint",
                "document.head.remove(); post('result', '1')",
                "#1E5A3C",
            ),
            (
                "adding a head resumes watching its theme meta",
                "const head = document.createElement('head'); head.innerHTML = '<meta name=\"theme-color\" content=\"#D35400\">'; document.documentElement.prepend(head); post('result', '1')",
                "#D35400",
            ),
            (
                "removing meta from the new head resamples the body tint",
                "document.querySelector('meta[name=\"theme-color\"]').remove(); post('result', '1')",
                "#1E5A3C",
            ),
        ] {
            if let Ok(mut events) = seen.lock() {
                events.clear();
            }
            let evaluated = evaluated_on(&tab, script);
            let matched = evaluated.as_deref() == Some("1") && wait(5, || has_theme(expected));
            if !matched {
                let themes: Vec<_> = seen
                    .lock()
                    .map(|events| {
                        events
                            .iter()
                            .filter_map(|(_, event)| match event {
                                WebKitEvent::Navigation(nav) => Some(nav.theme_color.clone()),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                eprintln!("{name}: evaluated {evaluated:?}, themes {themes:?}");
            }
            run.check(name, matched);
        }
        if let Some(window) = window {
            unsafe {
                if let Some(view) = page::view(&tab) {
                    let view: *mut AnyObject = view.0.cast();
                    let _: () = msg_send![view, removeFromSuperview];
                }
                let _: () = msg_send![&*window, close];
            }
        }
        page::close(&tab);
    }

    fn save_tab_history(scratch: &Path, tab: &TabId, url: &str) {
        let hex = |text: &str| text.bytes().map(|b| format!("{b:02X}")).collect::<String>();
        let folder = scratch
            .join("Chromium")
            .join("WebKit Tab History")
            .join(format!("p{}", hex("native-test")));
        let _ = std::fs::create_dir_all(&folder);
        let saved = serde_json::json!({
            "version": 1,
            "url": url,
            "state": "bm90LWEtc2Vzc2lvbg==",
        });
        let _ = std::fs::write(folder.join(hex(tab.as_str())), saved.to_string());
    }

    fn requested(server: &Server, path: &str) -> bool {
        server.requests.lock().is_ok_and(|r| r.contains(path))
    }

    fn never_loaded(web: &AnyObject) -> bool {
        unsafe {
            let url: *mut AnyObject = msg_send![web, URL];
            let loading: bool = msg_send![web, isLoading];
            url.is_null() && !loading
        }
    }

    fn titled<'a>(seen: &'a Seen, title: &'static str) -> impl FnMut() -> bool + 'a {
        move || {
            any(
                seen,
                |e| matches!(e, WebKitEvent::Navigation(n) if n.title == title && !n.loading),
            )
        }
    }

    fn answers_stay_with_the_asked_origin(base: &str, live: &str) -> bool {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;
        use ardia_state::ids::IdGen;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        use ardia_state::windows::WindowKind;
        use ardia_state::{BrowserState, BrowserStore};
        use ardia_ui::UiHost;
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("native-s6"),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        mock.set_service_handler("ac_site_settings_get", |_, _| {
            Ok(serde_json::json!({ "popups": { "value": "allow", "isDefault": false } }))
        });
        let engine: Arc<dyn BrowserEngine> = mock;
        let app =
            ardia_app::AppCoordinator::new(store, engine, ardia_app::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        app.pump();
        let Ok(outcome) = app.dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://s6-stored.example/".into()),
            frame: None,
        }) else {
            return false;
        };
        app.pump();
        let state = app.store().snapshot();
        let Some(tab) = outcome
            .window
            .and_then(|w| state.active_tab(w.as_str()).map(|t| t.id.clone()))
        else {
            return false;
        };
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let opened = page::open(spec(&tab, format!("{base}/"), &seen)).is_some();
        let mut loaded_index = titled(&seen, "Native test");
        let loaded = opened
            && wait(20, || {
                app.pump();
                app.poll_parked();
                loaded_index()
            });
        app.send(ardia_ui::HostCommand::RefreshSitePanel(tab.clone()));
        let queried = state
            .tab(tab.as_str())
            .map(|t| state.engine_profile(&t.profile_id))
            .unwrap_or_default();
        let asked = wait(5, || {
            app.pump();
            app.poll_parked();
            ardia_app::webkit::site_answers::answer(&queried, "https://s6-stored.example", "popups")
                == Some(true)
        });
        let view_profile = ardia_app::webkit::site_answers::answer(
            "native-test",
            "https://s6-stored.example",
            "popups",
        );
        let leaked = ardia_app::webkit::site_answers::answer(&queried, live, "popups").or(
            ardia_app::webkit::site_answers::answer("native-test", live, "popups"),
        );
        page::close(&tab);
        for profile in [queried.as_str(), "native-test"] {
            for origin in [live, "https://s6-stored.example"] {
                ardia_app::webkit::site_answers::note(profile, origin, "popups", None);
            }
        }
        eprintln!(
            "loaded {loaded}, asked profile and origin {asked:?}, the view's own profile {view_profile:?}, live origin {leaked:?}"
        );
        loaded && asked && view_profile.is_none() && leaked.is_none()
    }

    fn poll_ready<T>(
        work: &mut futures::future::LocalBoxFuture<'static, T>,
        seconds: u64,
    ) -> Option<T> {
        let waker = futures::task::noop_waker();
        let mut cx = std::task::Context::from_waker(&waker);
        let mut result = None;
        wait(seconds, || {
            if let std::task::Poll::Ready(value) = work.as_mut().poll(&mut cx) {
                result = Some(value);
            }
            result.is_some()
        });
        result
    }

    fn a_clear_cancels_a_carry_write_in_flight(origin: &str, tab: &TabId) -> bool {
        use ardia_app::webkit::site_data::{self, PageCookie, StorageChange, native};
        let profile = "native-test";
        let epoch = site_data::clear_epoch(profile);
        let cookie = PageCookie {
            name: "s31".into(),
            value: "late".into(),
            domain: "127.0.0.1".into(),
            path: "/".into(),
            session: true,
            ..PageCookie::default()
        };
        let mut storage = std::collections::BTreeMap::new();
        storage.insert(
            origin.to_owned(),
            StorageChange {
                set: vec![("s31".into(), "late".into())],
                remove: Vec::new(),
                remove_if: Vec::new(),
            },
        );
        let mut late = native::write(profile, epoch, vec![cookie], Vec::new(), storage, None);
        let early = poll_ready(&mut late, 0);
        let mut clearing = site_data::begin_site_data_clear(profile);
        let drained = poll_ready(&mut clearing, 5);
        let written = poll_ready(&mut late, 5);
        site_data::end_site_data_clear(None, profile, true, false);
        let mut check = native::read(profile, &["127.0.0.1".to_owned()], &[origin.to_owned()]);
        let after = poll_ready(&mut check, 10).flatten();
        let landed_cookie = after
            .as_ref()
            .is_some_and(|read| read.cookies.iter().any(|c| c.name == "s31"));
        let landed_storage = after.as_ref().is_some_and(|read| {
            read.storage
                .values()
                .flatten()
                .any(|items| items.iter().any(|(k, _)| k == "s31"))
        });
        let page_cookie = cookie_of(tab);
        eprintln!(
            "s31 early {:?} drained {drained:?} written {:?} cookie {landed_cookie} storage {landed_storage} page {page_cookie:?}",
            early.is_some(),
            written.as_ref().map(Option::is_some)
        );
        early.is_none()
            && drained == Some(true)
            && written == Some(None)
            && after.is_some()
            && !landed_cookie
            && !landed_storage
    }

    fn a_carry_write_whose_move_went_stale_never_lands() -> bool {
        use ardia_app::webkit::site_data::{self, PageCookie, native};
        let profile = "native-test";
        let epoch = site_data::clear_epoch(profile);
        let cookie = PageCookie {
            name: "stale-move".into(),
            value: "late".into(),
            domain: "127.0.0.1".into(),
            path: "/".into(),
            session: true,
            ..PageCookie::default()
        };
        let stale = std::rc::Rc::new(std::cell::Cell::new(false));
        let watched = std::rc::Rc::clone(&stale);
        let still: site_data::StillWanted = std::rc::Rc::new(move || !watched.get());
        let mut write = native::write(
            profile,
            epoch,
            vec![cookie],
            Vec::new(),
            std::collections::BTreeMap::new(),
            Some(still),
        );
        let early = poll_ready(&mut write, 0);
        stale.set(true);
        let written = poll_ready(&mut write, 5);
        let mut check = native::read(profile, &["127.0.0.1".to_owned()], &[]);
        let after = poll_ready(&mut check, 10).flatten();
        let landed = after
            .as_ref()
            .is_some_and(|read| read.cookies.iter().any(|c| c.name == "stale-move"));
        eprintln!(
            "stale-move early {:?} written {:?} read {} landed {landed}",
            early.is_some(),
            written.as_ref().map(Option::is_some),
            after.is_some()
        );
        early.is_none() && written == Some(None) && after.is_some() && !landed
    }

    fn a_storage_write_whose_move_went_stale_while_loading_never_runs(origin: &str) -> bool {
        use ardia_app::webkit::site_data::{self, StorageChange, native};
        let profile = "native-test-cold-reader";
        native::close(profile);
        let epoch = site_data::clear_epoch(profile);
        let asked = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let counted = std::rc::Rc::clone(&asked);
        let still: site_data::StillWanted = std::rc::Rc::new(move || {
            counted.set(counted.get() + 1);
            counted.get() <= 2
        });
        let mut storage = std::collections::BTreeMap::new();
        storage.insert(
            origin.to_owned(),
            StorageChange {
                set: vec![("stale-storage".into(), "late".into())],
                remove: Vec::new(),
                remove_if: Vec::new(),
            },
        );
        let mut write = native::write(profile, epoch, Vec::new(), Vec::new(), storage, Some(still));
        let written = poll_ready(&mut write, 10).flatten();
        let mut check = native::read(profile, &[], &[origin.to_owned()]);
        let after = poll_ready(&mut check, 10).flatten();
        let landed = after.as_ref().is_some_and(|read| {
            read.storage
                .values()
                .flatten()
                .any(|items| items.iter().any(|(k, _)| k == "stale-storage"))
        });
        eprintln!(
            "stale-storage asked {} stored {:?} read {} landed {landed}",
            asked.get(),
            written.as_ref().map(|w| w.storage),
            after.is_some()
        );
        asked.get() >= 3 && after.is_some() && !landed
    }

    fn clipboard_guarded(web: &WKWebView) -> bool {
        let guard = NSString::from_str(site_settings::CLIPBOARD_GUARD);
        let controller = unsafe { web.configuration().userContentController() };
        unsafe { controller.userScripts() }
            .iter()
            .any(|script| unsafe { script.source() }.isEqualToString(&guard))
    }

    fn page_on(mtm: MainThreadMarker, controller: &WKUserContentController) -> Retained<WKWebView> {
        unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config.setUserContentController(controller);
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0));
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config)
        }
    }

    fn apply_settings(mtm: MainThreadMarker, web: &WKWebView, profile: &str, url: &str) -> bool {
        let applied = Arc::new(Mutex::new(false));
        let done = applied.clone();
        let preferences = unsafe { WKWebpagePreferences::new(mtm) };
        site_settings::apply(
            web,
            &preferences,
            profile,
            url,
            Box::new(move || {
                if let Ok(mut done) = done.lock() {
                    *done = true;
                }
            }),
        );
        wait(5, || applied.lock().is_ok_and(|done| *done))
    }

    fn a_page_at_a_closed_pages_address_still_gets_the_clipboard_guard() -> Option<bool> {
        let mtm = MainThreadMarker::new()?;
        let profile = "clip@native-clipboard";
        let url = "https://clipboard.example/";
        site_settings::set_private_choice(profile, url.trim_end_matches('/'), "clipboard", "block");
        let (first_guarded, freed, previous) = objc2::rc::autoreleasepool(|_| {
            let controller = unsafe { WKUserContentController::new(mtm) };
            let web = page_on(mtm, &controller);
            let guarded = apply_settings(mtm, &web, profile, url) && clipboard_guarded(&web);
            let shown = unsafe { web.configuration().userContentController() };
            (
                guarded,
                Retained::as_ptr(&shown) as usize,
                objc2::rc::Weak::from_retained(&shown),
            )
        });
        if !first_guarded || !wait(5, || previous.load().is_none()) {
            site_settings::end_private_session("native-clipboard");
            return Some(false);
        }
        let mut held = Vec::new();
        let reused = (0..20_000).find_map(|_| {
            let controller = unsafe { WKUserContentController::new(mtm) };
            if Retained::as_ptr(&controller) as usize == freed {
                return Some(controller);
            }
            held.push(controller);
            None
        });
        let outcome = reused.map(|controller| {
            let web = page_on(mtm, &controller);
            let shown = unsafe { web.configuration().userContentController() };
            Retained::as_ptr(&shown) as usize == freed
                && apply_settings(mtm, &web, profile, url)
                && clipboard_guarded(&web)
        });
        site_settings::end_private_session("native-clipboard");
        outcome
    }

    fn turning_the_clipboard_guard_off_keeps_the_pages_other_scripts() -> Option<bool> {
        let mtm = MainThreadMarker::new()?;
        let profile = "clip@native-clipboard-off";
        let url = "https://clipboard-off.example/";
        let origin = url.trim_end_matches('/');
        let controller = unsafe { WKUserContentController::new(mtm) };
        let web = page_on(mtm, &controller);
        let shown = unsafe { web.configuration().userContentController() };
        let kept = |source: &str| unsafe {
            WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &NSString::from_str(source),
                WKUserScriptInjectionTime::AtDocumentEnd,
                true,
            )
        };
        let before = kept("window.ardiaKeptBefore = 1");
        unsafe { shown.addUserScript(&before) };
        site_settings::set_private_choice(profile, origin, "clipboard", "block");
        let on = apply_settings(mtm, &web, profile, url) && clipboard_guarded(&web);
        let after = kept("window.ardiaKeptAfter = 1");
        unsafe { shown.addUserScript(&after) };
        site_settings::set_private_choice(profile, origin, "clipboard", "ask");
        let off = apply_settings(mtm, &web, profile, url) && !clipboard_guarded(&web);
        let left: Vec<usize> = unsafe { shown.userScripts() }
            .iter()
            .map(|script| Retained::as_ptr(&script) as usize)
            .collect();
        let expected = vec![
            Retained::as_ptr(&before) as usize,
            Retained::as_ptr(&after) as usize,
        ];
        site_settings::end_private_session("native-clipboard-off");
        Some(on && off && left == expected)
    }

    pub fn run() -> i32 {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: bool = msg_send![app, setActivationPolicy: 2isize];
        }
        let Some(server) = serve() else {
            eprintln!("no local server");
            return 1;
        };
        let scratch =
            std::env::temp_dir().join(format!("ardia-webkit-native-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _ = std::fs::create_dir_all(&scratch);
        let resources = rules(&scratch);
        content_rules::start(Some(&scratch), Some(resources));
        page::set_history_dir(Some(scratch.join("Chromium")));
        let reported: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let report_into = reported.clone();
        let folder = scratch.join("Downloads");
        let _ = std::fs::create_dir_all(&folder);
        let answer_folder = folder.clone();
        downloads::install(
            Arc::new(move |_profile, item| {
                if let Ok(mut items) = report_into.lock() {
                    items.push(item);
                }
            }),
            Arc::new(move |_profile, answer| answer(Some(answer_folder.clone()), false)),
        );

        let mut run = Run {
            failures: Vec::new(),
            passed: 0,
        };
        let base = format!("http://127.0.0.1:{}", server.port);
        let rules_waiting = content_rules::state()["ready"].as_bool() != Some(true);
        let early_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let early_tab = TabId::new("native-early-close");
        let kept_view: Option<objc2::rc::Retained<AnyObject>> =
            page::open(spec(&early_tab, format!("{base}/early-close"), &early_seen)).and_then(
                |view| unsafe { objc2::rc::Retained::retain(view.0.cast::<AnyObject>()) },
            );
        page::close(&early_tab);
        let restored_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let restored_closed_tab = TabId::new("native-restored-closed");
        let restored_tab = TabId::new("native-restored-waits");
        save_tab_history(
            &scratch,
            &restored_closed_tab,
            &format!("{base}/restored-closed"),
        );
        save_tab_history(&scratch, &restored_tab, &format!("{base}/restored-waits"));
        let restored_closed_view: Option<objc2::rc::Retained<AnyObject>> = page::open(spec(
            &restored_closed_tab,
            format!("{base}/restored-closed"),
            &restored_seen,
        ))
        .and_then(|view| unsafe { objc2::rc::Retained::retain(view.0.cast::<AnyObject>()) });
        page::close(&restored_closed_tab);
        let restored_view: Option<objc2::rc::Retained<AnyObject>> = page::open(spec(
            &restored_tab,
            format!("{base}/restored-waits"),
            &restored_seen,
        ))
        .and_then(|view| unsafe { objc2::rc::Retained::retain(view.0.cast::<AnyObject>()) });
        let restored_waited = restored_view.as_deref().is_some_and(never_loaded);
        let typed_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let typed_tab = TabId::new("native-typed-waits");
        let typed_view: Option<objc2::rc::Retained<AnyObject>> =
            page::open(spec(&typed_tab, String::new(), &typed_seen)).and_then(|view| unsafe {
                objc2::rc::Retained::retain(view.0.cast::<AnyObject>())
            });
        page::load(&typed_tab, &format!("{base}/typed-older"));
        page::load(&typed_tab, &format!("{base}/typed-newer"));
        let typed_waited = typed_view.as_deref().is_some_and(never_loaded);
        let typed_closed_tab = TabId::new("native-typed-closed");
        let typed_closed_view: Option<objc2::rc::Retained<AnyObject>> =
            page::open(spec(&typed_closed_tab, String::new(), &typed_seen)).and_then(
                |view| unsafe { objc2::rc::Retained::retain(view.0.cast::<AnyObject>()) },
            );
        page::load(&typed_closed_tab, &format!("{base}/typed-closed"));
        page::close(&typed_closed_tab);
        let first_load_decided = wait(5, || content_rules::loads_waiting() == 0);
        if rules_waiting {
            run.check(
                "a tab closed before its first load never sends its request",
                first_load_decided
                    && kept_view.as_deref().is_some_and(never_loaded)
                    && !server
                        .requests
                        .lock()
                        .is_ok_and(|r| r.contains("/early-close")),
            );
        } else {
            eprintln!("skip a tab closed before its first load (rules were ready at once)");
        }
        drop(kept_view);
        if rules_waiting {
            run.check(
                "a tab restored with its history waits for the content rules before loading",
                restored_waited,
            );
            run.check(
                "a restored tab closed before its first load never sends its request",
                first_load_decided
                    && restored_closed_view.as_deref().is_some_and(never_loaded)
                    && !requested(&server, "/restored-closed"),
            );
        } else {
            eprintln!(
                "skip restored tabs waiting for the content rules (rules were ready at once)"
            );
        }
        run.check(
            "a restored tab loads its page once the content rules settle",
            wait(20, || requested(&server, "/restored-waits")),
        );
        page::close(&restored_tab);
        drop(restored_closed_view);
        drop(restored_view);
        if rules_waiting {
            run.check(
                "a typed URL waits for the content rules before loading",
                typed_waited,
            );
            run.check(
                "a tab closed while its typed URL waits never sends it",
                first_load_decided
                    && typed_closed_view.as_deref().is_some_and(never_loaded)
                    && !requested(&server, "/typed-closed"),
            );
        } else {
            eprintln!("skip typed URLs waiting for the content rules (rules were ready at once)");
        }
        run.check(
            "the newest typed URL loads once the content rules settle",
            wait(20, || requested(&server, "/typed-newer")),
        );
        if rules_waiting {
            run.check(
                "a typed URL replaced while waiting for the content rules never goes out",
                !requested(&server, "/typed-older"),
            );
        }
        page::close(&typed_tab);
        drop(typed_closed_view);
        drop(typed_view);
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let tab = TabId::new("native-tab");
        run.check(
            "open returns a page view",
            page::open(spec(&tab, format!("{base}/"), &seen)).is_some(),
        );
        run.check(
            "page loads and reports its title",
            wait(20, titled(&seen, "Native test")),
        );
        run.check(
            "page script reports icons",
            wait(5, || {
                any(
                    &seen,
                    |e| matches!(e, WebKitEvent::Icons(i) if !i.is_empty()),
                )
            }),
        );
        run.check(
            "content rules block the listed image",
            wait(5, || {
                server
                    .requests
                    .lock()
                    .is_ok_and(|r| r.contains("/allowed.png"))
            }) && !server
                .requests
                .lock()
                .is_ok_and(|r| r.contains("/blocked-by-rules.png")),
        );
        run.check(
            "a popup without a gesture is blocked",
            wait(5, || {
                any(&seen, |e| {
                    matches!(e, WebKitEvent::Page(PageEvent::PopupBlocked { .. }))
                })
            }),
        );

        let answer: Arc<Mutex<Option<Option<String>>>> = Arc::new(Mutex::new(None));
        let slot = answer.clone();
        page::evaluate(
            &tab,
            "post(\"result\", JSON.stringify(document.querySelectorAll(\"p\").length + 1))",
            Box::new(move |value| {
                if let Ok(mut slot) = slot.lock() {
                    *slot = Some(value);
                }
            }),
        );
        run.check(
            "evaluate returns through callAsyncJavaScript",
            wait(5, || {
                answer
                    .lock()
                    .is_ok_and(|a| a.as_ref().is_some_and(|v| v.as_deref() == Some("2")))
            }),
        );

        let evaluated = |script: &str| -> Option<String> {
            let answer: Arc<Mutex<Option<Option<String>>>> = Arc::new(Mutex::new(None));
            let slot = answer.clone();
            page::evaluate(
                &tab,
                script,
                Box::new(move |value| {
                    if let Ok(mut slot) = slot.lock() {
                        *slot = Some(value);
                    }
                }),
            );
            wait(5, || answer.lock().is_ok_and(|a| a.is_some()));
            answer.lock().ok().and_then(|a| a.clone()).flatten()
        };
        evaluated(
            "getSelection().selectAllChildren(document.querySelector(\"p\")); post(\"result\", \"true\")",
        );
        run.check(
            "the Use Selection for Find script posts the page's selection",
            evaluated(ardia_app::site::SELECTION_FOR_FIND_SCRIPT)
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                == Some(Value::String("needle one needle two needle three".into())),
        );
        let drawn = evaluated(ardia_app::coordinator::PAGE_DRAW_STATE_SCRIPT)
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        run.check(
            "the full screen draw probe posts the page's size and full screen state",
            drawn
                .as_ref()
                .and_then(Value::as_array)
                .is_some_and(|list| {
                    list.len() == 3
                        && list[0].as_f64().is_some_and(|w| w > 0.0)
                        && list[1].as_f64().is_some_and(|h| h > 0.0)
                        && list[2] == Value::Bool(false)
                }),
        );

        let lost: Arc<Mutex<Option<Option<Value>>>> = Arc::new(Mutex::new(None));
        let lost_slot = lost.clone();
        services::run(
            &tab,
            Some("a-frame-that-was-let-go"),
            "window.__ardiaS39 = 1; 1",
            Some(Box::new(move |value| {
                if let Ok(mut slot) = lost_slot.lock() {
                    *slot = Some(value);
                }
            })),
        );
        let lost_answer = wait(3, || lost.lock().is_ok_and(|a| a.is_some()))
            .then(|| lost.lock().ok().and_then(|a| a.clone()))
            .flatten();
        let main: Arc<Mutex<Option<Option<Value>>>> = Arc::new(Mutex::new(None));
        let main_slot = main.clone();
        services::run(
            &tab,
            None,
            "typeof window.__ardiaS39",
            Some(Box::new(move |value| {
                if let Ok(mut slot) = main_slot.lock() {
                    *slot = Some(value);
                }
            })),
        );
        let main_answer = wait(3, || main.lock().is_ok_and(|a| a.is_some()))
            .then(|| main.lock().ok().and_then(|a| a.clone()).flatten())
            .flatten();
        run.check(
            "a command for a frame Ardia let go of never runs in the main frame",
            lost_answer == Some(None) && main_answer == Some(Value::String("undefined".into())),
        );

        let run_js = |code: &str| -> Option<Value> {
            let slot: Arc<Mutex<Option<Option<Value>>>> = Arc::new(Mutex::new(None));
            let answer = slot.clone();
            services::run(
                &tab,
                None,
                code,
                Some(Box::new(move |value| {
                    if let Ok(mut guard) = answer.lock() {
                        *guard = Some(value);
                    }
                })),
            );
            wait(3, || slot.lock().is_ok_and(|a| a.is_some()))
                .then(|| slot.lock().ok().and_then(|a| a.clone()).flatten())
                .flatten()
        };
        let bool_true = run_js("true");
        let bool_false = run_js("false");
        let num_42 = run_js("42");
        run.check(
            "services::run preserves JS booleans as JSON booleans and numbers as numbers",
            bool_true == Some(Value::Bool(true))
                && bool_false == Some(Value::Bool(false))
                && num_42.as_ref().and_then(Value::as_f64) == Some(42.0),
        );

        {
            use objc2::MainThreadMarker;
            use objc2::rc::{Allocated, Retained};
            use objc2_foundation::{NSPoint, NSRect, NSSize};

            let pip_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let pip_tab = TabId::new("native-pip-return");
            let opened = page::open(spec(&pip_tab, "about:blank".into(), &pip_seen));
            let passed = MainThreadMarker::new()
                .zip(opened)
                .is_some_and(|_pair| unsafe {
                    let handle = opened.expect("opened");
                    let web = handle.0.cast::<AnyObject>();
                    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
                    let win_alloc: *mut AnyObject = msg_send![class!(NSWindow), alloc];
                    let win: *mut AnyObject = msg_send![
                        win_alloc,
                        initWithContentRect: frame,
                        styleMask: 1usize | 2 | 4 | 8,
                        backing: 2usize,
                        defer: false
                    ];
                    let _: () = msg_send![win, setReleasedWhenClosed: false];
                    let _: () = msg_send![win, setAlphaValue: 0.0f64];
                    let container_class = fake_native_view_container_class();
                    let container_alloc: Allocated<AnyObject> = msg_send![container_class, alloc];
                    let container: Retained<AnyObject> =
                        msg_send![container_alloc, initWithFrame: frame];
                    let _: () = msg_send![&*container, setHidden: true];
                    let _: () = msg_send![&*container, addSubview: web];
                    let content: *mut AnyObject = msg_send![win, contentView];
                    let _: () = msg_send![content, addSubview: &*container];
                    let hidden_before: bool = msg_send![web, isHiddenOrHasHiddenAncestor];
                    let delegate: *mut AnyObject = msg_send![web, UIDelegate];
                    let _: () = msg_send![delegate, _webViewFullscreenMayReturnToInline: web];
                    let hidden_after: bool = msg_send![web, isHiddenOrHasHiddenAncestor];
                    let container_hidden_after: bool = msg_send![&*container, isHidden];
                    let _: () = msg_send![&*container, setHidden: true];
                    let _: () = msg_send![web, setHidden: true];
                    let held_retiring = page::hold_retiring(&pip_tab).is_some();
                    let _: () = msg_send![delegate, _webViewFullscreenMayReturnToInline: web];
                    let held_container_stays_hidden: bool = msg_send![&*container, isHidden];
                    let held_web_stays_hidden: bool = msg_send![web, isHidden];
                    let _: () = msg_send![web, removeFromSuperview];
                    let _: () = msg_send![win, close];
                    let _: () = msg_send![win, release];
                    hidden_before
                        && !hidden_after
                        && !container_hidden_after
                        && held_retiring
                        && held_container_stays_hidden
                        && held_web_stays_hidden
                });
            let activate_count = if wait(3, || {
                any(&pip_seen, |e| {
                    matches!(e, WebKitEvent::ActivateForPictureInPicture { .. })
                })
            }) {
                pip_seen
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, e)| matches!(e, WebKitEvent::ActivateForPictureInPicture { .. }))
                    .count()
            } else {
                0
            };
            page::release_retiring(&pip_tab);
            run.check(
                "Picture in Picture return-to-inline unhides active tabs synchronously and ignores held retiring tabs",
                passed && activate_count == 1,
            );
        }

        page::find(&tab, "needle", true);
        run.check(
            "find counts matches",
            wait(5, || {
                any(&seen, |e| matches!(e, WebKitEvent::FindMatches(Some(3), _)))
            }),
        );
        let before_find = seen.lock().map(|events| events.len()).unwrap_or(0);
        page::find(&tab, "needle", false);
        run.check(
            "reverse find reports a fresh result",
            wait(5, || {
                seen.lock().is_ok_and(|events| {
                    events
                        .iter()
                        .skip(before_find)
                        .any(|(_, event)| matches!(event, WebKitEvent::FindMatches(Some(3), _)))
                })
            }),
        );
        page::stop_finding(&tab);

        page::zoom_step(&tab, 1);
        run.check(
            "zoom step reports the new zoom",
            wait(3, || {
                any(
                    &seen,
                    |e| matches!(e, WebKitEvent::Zoom(z) if (*z - 1.1).abs() < 0.01),
                )
            }),
        );
        page::set_zoom(&tab, 1.0);
        page::set_muted(&tab, true);
        page::set_muted(&tab, false);
        page::set_visible(&tab, false);
        page::set_visible(&tab, true);
        page::focus(&tab);

        page::load(&tab, &format!("{base}/picker"));
        if wait(10, titled(&seen, "picker")) {
            picked_rules_find_only_the_picked_element(&mut run, &tab);
        } else {
            run.check("the picker page loads", false);
        }

        page::load(&tab, &format!("{base}/hsts"));
        run.check(
            "a page with an HSTS header loads",
            wait(10, titled(&seen, "hsts")),
        );

        page::load(&tab, &format!("{base}/dialogs"));
        run.check(
            "dialogs from a page outside any window are answered at once",
            wait(10, titled(&seen, "dialogs")),
        );

        long_prompts_stay_on_one_scrolling_line(&mut run, &tab, &base, &seen);

        page::load(&tab, &format!("{base}/upload"));
        if wait(10, titled(&seen, "upload")) {
            uploads_reach_the_page(&mut run, &tab, &scratch, &base, &seen, &server);
        } else {
            run.check("the upload page loads", false);
        }

        page::load(&tab, &format!("{base}/download"));
        run.check(
            "an attachment becomes a finished download",
            wait(15, || {
                reported
                    .lock()
                    .is_ok_and(|items| items.iter().any(|i| i.to_string().contains("\"finished\"")))
            }),
        );
        run.check(
            "the download lands in the chosen folder",
            folder.join("native.txt").is_file(),
        );

        let unreachable = closed_port_url();
        if let Some(unreachable) = &unreachable {
            page::load(&tab, unreachable);
        }
        run.check(
            "an unreachable host shows the error page",
            unreachable.as_deref().is_some_and(|unreachable| {
                wait(15, || {
                    any(&seen, |e| {
                        matches!(e, WebKitEvent::Navigation(n) if n.url.starts_with(unreachable) && !n.loading && !n.title.is_empty())
                    })
                })
            }),
        );

        page::load(&tab, "http://127.0.0.1:1/");
        let restricted_shown = wait(15, || {
            any(
                &seen,
                |e| matches!(e, WebKitEvent::Navigation(n) if n.url == "http://127.0.0.1:1/" && !n.loading && !n.title.is_empty()),
            )
        });
        run.check(
            "a restricted port shows the ERR_UNSAFE_PORT error page",
            restricted_shown
                && evaluated_on(
                    &tab,
                    r#"post("result", JSON.stringify(document.body.textContent.includes("ERR_UNSAFE_PORT")))"#,
                )
                .as_deref()
                    == Some("true"),
        );

        let before_media = seen.lock().map(|e| e.len()).unwrap_or(0);
        page::load(&tab, &format!("{base}/media"));
        let media_ready = wait(10, titled(&seen, "media"));
        let call_actions = serde_json::json!(["togglemicrophone", "togglecamera", "hangup"]);
        services::run(
            &tab,
            None,
            r#"navigator.mediaSession.playbackState = "playing";
const audio = document.querySelector("audio");
audio.dispatchEvent(new Event("play", { bubbles: true }));
document.dispatchEvent(new CustomEvent("ardia:media-session", {
  detail: JSON.stringify({ actions: ["togglemicrophone", "togglecamera", "hangup", "unsupported"] }),
}));
true"#,
            None,
        );
        run.check(
            "the WebKit media reporter forwards only known call actions",
            media_ready
                && wait(5, || {
                    any(&seen, |e| {
                        matches!(e, WebKitEvent::Message(m)
                        if m.kind == "nowPlaying" && m.data.get("actions") == Some(&call_actions))
                    })
                }),
        );

        let seen_since = |before: usize, test: &dyn Fn(&WebKitEvent) -> bool| {
            seen.lock()
                .is_ok_and(|events| events.iter().skip(before).any(|(_, e)| test(e)))
        };
        let main_frame_media_since = |before: usize, previous: Option<&str>| {
            seen.lock().ok().and_then(|events| {
                events.iter().skip(before).find_map(|(_, e)| match e {
                    WebKitEvent::Message(m)
                        if m.kind == "media"
                            && m.main_frame
                            && Some(m.frame.as_str()) != previous =>
                    {
                        Some(m.frame.clone())
                    }
                    _ => None,
                })
            })
        };
        let mut previous_frame = None;
        let first_media_reported = wait(5, || {
            previous_frame = main_frame_media_since(before_media, None);
            previous_frame.is_some()
        });
        let mut every_load_reset_its_frames = first_media_reported;
        for path in ["/media?reload", "/media", "/media?reload"] {
            let before = seen.lock().map(|e| e.len()).unwrap_or(0);
            page::load(&tab, &format!("{base}{path}"));
            let committed = wait(10, || {
                seen_since(
                    before,
                    &|e: &WebKitEvent| matches!(e, WebKitEvent::Navigation(n) if n.url.ends_with(path) && n.title == "media" && !n.loading),
                )
            });
            services::run(
                &tab,
                None,
                "document.querySelector(\"audio\").dispatchEvent(new Event(\"play\")); true",
                None,
            );
            let fresh_frame = committed
                && wait(5, || {
                    main_frame_media_since(before, previous_frame.as_deref()).is_some()
                });
            let reset = fresh_frame && services::frame_count(&tab) == 1;
            if !reset {
                eprintln!(
                    "frame reset at {path}: committed {committed}, fresh frame {fresh_frame}, records {}",
                    services::frame_count(&tab)
                );
            }
            every_load_reset_its_frames &= reset;
            previous_frame = main_frame_media_since(before, previous_frame.as_deref());
        }
        run.check(
            "frame records reset when a page commits",
            every_load_reset_its_frames,
        );

        let before_again = seen.lock().map(|e| e.len()).unwrap_or(0);
        page::load(&tab, &format!("{base}/again"));
        let again_loaded = wait(10, || {
            seen_since(
                before_again,
                &|e: &WebKitEvent| matches!(e, WebKitEvent::Navigation(n) if n.url.ends_with("/again") && !n.loading),
            )
        });
        let navigate = |command: fn(&TabId)| {
            let before = page::document_count(&tab);
            command(&tab);
            wait(10, || {
                page::document_count(&tab) > before && !services::page_loading(&tab)
            })
        };
        run.check("back finishes", navigate(page::go_back));
        run.check("forward finishes", navigate(page::go_forward));
        run.check("reload finishes", navigate(|tab| page::reload(tab, false)));
        run.check(
            "reload from origin finishes",
            navigate(|tab| page::reload(tab, true)),
        );
        page::stop(&tab);

        page::flush_history();
        let retired_generation = page::generation(&tab);
        page::close(&tab);
        let command_rejected = std::rc::Rc::new(std::cell::Cell::new(false));
        let reply = command_rejected.clone();
        services::run(
            &tab,
            None,
            "document.querySelector('audio')?.pause(); true",
            Some(Box::new(move |value| reply.set(value.is_none()))),
        );
        run.check(
            "close retires the native media page and its command target",
            retired_generation.is_some()
                && !page::has(&tab)
                && page::generation(&tab).is_none()
                && command_rejected.get(),
        );
        let history = scratch.join("Chromium").join("WebKit Tab History");
        run.check(
            "history is saved on close",
            wait(5, || {
                std::fs::read_dir(&history)
                    .map(|dirs| {
                        dirs.flatten().any(|d| {
                            std::fs::read_dir(d.path()).is_ok_and(|mut f| f.next().is_some())
                        })
                    })
                    .unwrap_or(false)
            }),
        );
        let restored: Seen = Arc::new(Mutex::new(Vec::new()));
        run.check(
            "reopening restores the page",
            again_loaded
                && page::open(spec(&tab, format!("{base}/again"), &restored)).is_some()
                && wait(15, || {
                    any(
                        &restored,
                        |e| matches!(e, WebKitEvent::Navigation(n) if n.can_go_back),
                    )
                }),
        );
        run.check(
            "reopening a retired WebKit page uses a fresh generation",
            page::generation(&tab)
                .zip(retired_generation)
                .is_some_and(|(current, retired)| current != retired),
        );
        page::close(&tab);

        let source = TabId::new("native-copy-source");
        let source_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let landed = |seen: &Seen, path: &str, back: bool, forward: bool| {
            let path = path.to_owned();
            any(seen, move |e| {
                matches!(e, WebKitEvent::Navigation(n)
                    if n.url.ends_with(&path) && !n.loading
                        && n.can_go_back == back && n.can_go_forward == forward)
            })
        };
        let mut in_the_middle = page::open(spec(&source, format!("{base}/"), &source_seen))
            .is_some()
            && wait(10, || landed(&source_seen, "/", false, false));
        page::load(&source, &format!("{base}/again"));
        in_the_middle &= wait(10, || landed(&source_seen, "/again", true, false));
        page::load(&source, &format!("{base}/third"));
        in_the_middle &= wait(10, || landed(&source_seen, "/third", true, false));
        page::go_back(&source);
        in_the_middle &= wait(10, || landed(&source_seen, "/again", true, true));
        let opens_in_the_middle = |copy: &TabId| {
            let copied: Seen = Arc::new(Mutex::new(Vec::new()));
            page::copy_history(copy, &source, "native-test");
            let opened = page::open(spec(copy, format!("{base}/again"), &copied)).is_some()
                && wait(15, || landed(&copied, "/again", true, true));
            page::close(copy);
            opened
        };
        let source_file = history
            .join(format!(
                "p{}",
                ardia_app::webkit::page_text::hex_upper("native-test")
            ))
            .join(ardia_app::webkit::page_text::hex_upper(source.as_str()));
        let _ = std::fs::remove_file(&source_file);
        let only_live = !source_file.exists();
        run.check(
            "a copy of an open page starts with its back and forward history",
            in_the_middle && only_live && opens_in_the_middle(&TabId::new("native-copy-of-open")),
        );
        page::flush_history();
        page::close(&source);
        run.check(
            "a copy of a closed page starts with its saved back and forward history",
            in_the_middle && opens_in_the_middle(&TabId::new("native-copy-of-closed")),
        );

        let origin = format!("http://127.0.0.1:{}", server.port);
        let cookie_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let cookie_tab = TabId::new("native-cookie");
        let cookie_loaded = page::open(spec(&cookie_tab, format!("{base}/cookie"), &cookie_seen))
            .is_some()
            && wait(10, titled(&cookie_seen, "cookie"));
        let set = cookie_of(&cookie_tab);
        page::flush_history();
        let tab_history = history
            .join(format!(
                "p{}",
                ardia_app::webkit::page_text::hex_upper("native-test")
            ))
            .join(ardia_app::webkit::page_text::hex_upper("native-cookie"));
        let saved = wait(5, || tab_history.is_file());
        let cleared = Arc::new(Mutex::new(false));
        let flag = cleared.clone();
        page::clear_browsing_data(
            "native-test",
            true,
            true,
            true,
            None,
            Box::new(move |_| {
                if let Ok(mut done) = flag.lock() {
                    *done = true;
                }
            }),
        );
        let finished = wait(10, || cleared.lock().is_ok_and(|d| *d));
        run.check(
            "clearing browsing data removes WebKit cookies",
            cookie_loaded
                && set.as_deref() == Some("\"native=1\"")
                && finished
                && cookie_of(&cookie_tab).as_deref() == Some("\"\""),
        );
        run.check(
            "a site data write caught by a clear never lands",
            a_clear_cancels_a_carry_write_in_flight(&origin, &cookie_tab),
        );
        run.check(
            "a site data write whose move went stale never lands",
            a_carry_write_whose_move_went_stale_never_lands(),
        );
        run.check(
            "a storage write whose move went stale while its reader loaded never runs",
            a_storage_write_whose_move_went_stale_while_loading_never_runs(&origin),
        );
        page::flush_history();
        let cleared_history = wait(5, || !tab_history.exists());
        page::close(&cookie_tab);
        pump(Duration::from_millis(300));
        run.check(
            "clearing history drops saved tab history and stops pages saved before it",
            saved && cleared_history && !tab_history.exists(),
        );

        site_settings::remember_policy(
            "native-test",
            &origin,
            &serde_json::json!({ "cookies": { "value": "block" } }),
        );
        let blocked_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let blocked_tab = TabId::new("native-cookie-blocked");
        let blocked_loaded =
            page::open(spec(&blocked_tab, format!("{base}/cookie"), &blocked_seen)).is_some()
                && wait(10, titled(&blocked_seen, "cookie"));
        run.check(
            "a site with cookies blocked gets none on its first load",
            blocked_loaded && cookie_of(&blocked_tab).as_deref() == Some("\"\""),
        );
        page::close(&blocked_tab);

        ardia_app::webkit::site_answers::note("native-test", &origin, "popups", Some(true));
        let opener_cookie_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let opener_cookie_tab = TabId::new("native-cookie-opener");
        let _ = page::open(spec(
            &opener_cookie_tab,
            format!("{base}/cookie-popper"),
            &opener_cookie_seen,
        ));
        let offered = wait(10, || held_offer(&opener_cookie_seen).is_some());
        let allowed_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let allowed_tab = TabId::new("native-cookie-allowed-popup");
        let allowed_loaded = held_offer(&opener_cookie_seen)
            .and_then(|held| {
                page::adopt_held(
                    &held,
                    spec(
                        &allowed_tab,
                        format!("http://localhost:{}/allowed-popup", server.port),
                        &allowed_seen,
                    ),
                )
            })
            .is_some()
            && wait(10, titled(&allowed_seen, "popup"));
        let answer: Arc<Mutex<Option<Option<String>>>> = Arc::new(Mutex::new(None));
        let slot = answer.clone();
        page::evaluate(
            &opener_cookie_tab,
            "fetch(\"/cookie\").then(() => post(\"result\", JSON.stringify(document.cookie)))",
            Box::new(move |value| {
                if let Ok(mut slot) = slot.lock() {
                    *slot = Some(value);
                }
            }),
        );
        let fetched = wait(5, || answer.lock().is_ok_and(|a| a.is_some()))
            .then(|| answer.lock().ok().and_then(|a| a.clone()).flatten())
            .flatten();
        run.check(
            "an allowed popup leaves its opener's cookie block in place",
            offered && allowed_loaded && fetched.as_deref() == Some("\"\""),
        );
        page::close(&allowed_tab);
        page::close(&opener_cookie_tab);
        ardia_app::webkit::site_answers::note("native-test", &origin, "popups", None);
        site_settings::remember_policy("native-test", &origin, &serde_json::json!({}));

        match a_page_at_a_closed_pages_address_still_gets_the_clipboard_guard() {
            Some(ok) => run.check(
                "a page at a closed page's address still gets the clipboard guard",
                ok,
            ),
            None => eprintln!("skip the clipboard guard at a reused address (no address reuse)"),
        }
        run.check(
            "turning the clipboard guard off keeps the page's other scripts",
            turning_the_clipboard_guard_off_keeps_the_pages_other_scripts() == Some(true),
        );

        content_rules::user_filters_text("||localhost^".into());
        let strict_rules_ready = wait(5, || {
            content_rules::strict_blocks("http://localhost/", None, "native-test")
        });
        let strict_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let strict_tab = TabId::new("native-strict");
        let strict_url = format!("http://localhost:{}/strict", server.port);
        let _ = page::open(spec(&strict_tab, strict_url.clone(), &strict_seen));
        run.check(
            "a strictly blocked page shows the Page blocked interstitial",
            strict_rules_ready && wait(10, titled(&strict_seen, "Page blocked")),
        );
        page::evaluate(
            &strict_tab,
            "document.getElementById(\"proceed\").click(); post(\"result\", \"1\")",
            Box::new(|_| {}),
        );
        run.check(
            "Proceed on the strict interstitial passes the site",
            wait(10, || {
                !content_rules::strict_blocks(&strict_url, None, "native-test")
            }),
        );
        page::close(&strict_tab);
        content_rules::user_filters_text(String::new());

        ardia_app::webkit::site_answers::note("native-test", &origin, "popups", Some(true));
        let popper_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let popper_tab = TabId::new("native-popper");
        let _ = page::open(spec(&popper_tab, format!("{base}/popper"), &popper_seen));
        let offered = wait(10, || held_offer(&popper_seen).is_some());
        pump(Duration::from_millis(800));
        let early = server.requests.lock().is_ok_and(|r| r.contains("/popup"));
        let popup_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let popup_tab = TabId::new("native-popup");
        let adopted = held_offer(&popper_seen)
            .and_then(|held| {
                page::adopt_held(
                    &held,
                    spec(&popup_tab, format!("{base}/popup"), &popup_seen),
                )
            })
            .is_some();
        run.check(
            "a popup waits for its tab before it navigates",
            offered && !early && adopted && wait(10, titled(&popup_seen, "popup")),
        );
        page::close(&popup_tab);
        page::close(&popper_tab);

        let opener_seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let opener_tab = TabId::new("native-opener");
        let _ = page::open(spec(&opener_tab, format!("{base}/opener"), &opener_seen));
        let offer = wait(10, || held_offer(&opener_seen).is_some())
            .then(|| held_offer(&opener_seen))
            .flatten();
        run.check(
            "a popup closed before it has a tab is revoked",
            offer.as_deref().is_some_and(|held| {
                wait(5, || page::held_count() == 0) && page::closed_before_adoption(held)
            }),
        );
        page::close(&opener_tab);
        ardia_app::webkit::site_answers::note("native-test", &origin, "popups", None);

        run.check(
            "site answers are kept under the profile and origin that were asked, not the page's live ones",
            answers_stay_with_the_asked_origin(&base, &origin),
        );

        {
            use objc2::MainThreadMarker;
            use objc2::rc::{Allocated, Retained};
            use objc2_foundation::{NSPoint, NSRect, NSSize};

            define_class!(
                #[unsafe(super(NSView))]
                #[thread_kind = MainThreadOnly]
                #[name = "VKCImageSubjectHighlightView"]
                struct FakeSubjectHighlightView;

                unsafe impl NSObjectProtocol for FakeSubjectHighlightView {}
            );

            let hit_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let hit_tab = TabId::new("native-hit-overlay");
            let opened = page::open(spec(&hit_tab, "about:blank".into(), &hit_seen));
            let passed = MainThreadMarker::new()
                .zip(opened)
                .is_some_and(|(mtm, handle)| unsafe {
                    let web = handle.0.cast::<AnyObject>();
                    let class_name = (*web).class().name().to_string_lossy().into_owned();
                    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0));
                    let overlay_class = AnyClass::get(c"VKCImageSubjectHighlightView")
                        .unwrap_or_else(FakeSubjectHighlightView::class);
                    let overlay_alloc: Allocated<AnyObject> = msg_send![overlay_class, alloc];
                    let overlay: Retained<AnyObject> =
                        msg_send![overlay_alloc, initWithFrame: frame];
                    let _: () = msg_send![web, addSubview: &*overlay];
                    let hit_overlay: *mut AnyObject =
                        msg_send![web, hitTest: NSPoint::new(400.0, 300.0)];
                    let button = NSView::initWithFrame(NSView::alloc(mtm), frame);
                    let _: () = msg_send![web, addSubview: &*button];
                    let hit_button: *mut AnyObject =
                        msg_send![web, hitTest: NSPoint::new(400.0, 300.0)];
                    class_name.contains("WKWebView")
                        && hit_overlay == web
                        && hit_button == Retained::as_ptr(&button).cast::<AnyObject>().cast_mut()
                });
            let app_windows = || -> usize {
                unsafe {
                    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                    if app.is_null() {
                        return 0;
                    }
                    let list: *mut AnyObject = msg_send![app, windows];
                    if list.is_null() {
                        return 0;
                    }
                    msg_send![list, count]
                }
            };
            let windows_before = app_windows();
            let held = page::is_held_in_fullscreen(&hit_tab);
            let exited = page::exit_fullscreen(&hit_tab);
            let focused = page::focus_fullscreen_window(&hit_tab, None, None);
            let waited = page::when_fullscreen_exits(&hit_tab, || {});
            let windows_after = app_windows();
            page::close(&hit_tab);
            run.check(
                "paused video subject overlay passes clicks through to WKWebView while other subviews keep hit testing",
                passed,
            );
            run.check(
                "fullscreen queries on a non-fullscreen WKWebView return false without allocating a window",
                !held && !exited && !focused && !waited && windows_before == windows_after,
            );

            use ardia_engine::NativeViewHandle;
            use objc2_app_kit::NSWindow;
            use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
            use std::sync::atomic::{AtomicIsize, Ordering};

            static FAKE_FS_STATE: AtomicIsize = AtomicIsize::new(1);

            define_class!(
                #[unsafe(super(WKWebView, NSView))]
                #[thread_kind = MainThreadOnly]
                #[name = "FakeFullscreenStateWebView"]
                struct FakeFullscreenStateWebView;

                unsafe impl NSObjectProtocol for FakeFullscreenStateWebView {}

                impl FakeFullscreenStateWebView {
                    #[unsafe(method(fullscreenState))]
                    fn fullscreen_state(&self) -> isize {
                        FAKE_FS_STATE.load(Ordering::Relaxed)
                    }
                }
            );

            define_class!(
                #[unsafe(super(NSWindow))]
                #[thread_kind = MainThreadOnly]
                #[name = "FakeWebCoreFullScreenWindow"]
                struct FakeWebCoreFullScreenWindow;

                unsafe impl NSObjectProtocol for FakeWebCoreFullScreenWindow {}
            );

            let active_fs_checked = MainThreadMarker::new().is_some_and(|mtm| unsafe {
                let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
                let config = WKWebViewConfiguration::new(mtm);
                let web_alloc: Allocated<AnyObject> =
                    msg_send![FakeFullscreenStateWebView::class(), alloc];
                let web: Retained<AnyObject> = msg_send![
                    web_alloc,
                    initWithFrame: frame,
                    configuration: &*config
                ];
                let web_handle =
                    NativeViewHandle(Retained::as_ptr(&web).cast::<std::ffi::c_void>().cast_mut());

                FAKE_FS_STATE.store(1, Ordering::Relaxed);
                let before_detached = app_windows();
                let detached_held = page::view_has_fullscreen_window(web_handle);
                let after_detached = app_windows();

                let normal_alloc: *mut AnyObject = msg_send![class!(NSWindow), alloc];
                let normal_win: *mut AnyObject = msg_send![
                    normal_alloc,
                    initWithContentRect: frame,
                    styleMask: 1usize | 2 | 4 | 8,
                    backing: 2usize,
                    defer: false
                ];
                let _: () = msg_send![normal_win, setReleasedWhenClosed: false];
                let _: () = msg_send![normal_win, setAlphaValue: 0.0f64];
                let container_class = fake_native_view_container_class();
                let container_alloc: Allocated<AnyObject> = msg_send![container_class, alloc];
                let container: Retained<AnyObject> =
                    msg_send![container_alloc, initWithFrame: frame];
                let _: () = msg_send![&*container, addSubview: &*web];
                let normal_content: *mut AnyObject = msg_send![normal_win, contentView];
                let _: () = msg_send![normal_content, addSubview: &*container];
                let before_inline = app_windows();
                let inline_held = page::view_has_fullscreen_window(web_handle);
                let after_inline = app_windows();
                let _: () = msg_send![&*web, removeFromSuperview];
                let _: () = msg_send![normal_win, close];
                let _: () = msg_send![normal_win, release];

                FAKE_FS_STATE.store(2, Ordering::Relaxed);
                let fs_alloc: *mut AnyObject =
                    msg_send![FakeWebCoreFullScreenWindow::class(), alloc];
                let fs_win: *mut AnyObject = msg_send![
                    fs_alloc,
                    initWithContentRect: frame,
                    styleMask: 1usize | 2 | 4 | 8,
                    backing: 2usize,
                    defer: false
                ];
                let _: () = msg_send![fs_win, setReleasedWhenClosed: false];
                let _: () = msg_send![fs_win, setAlphaValue: 0.0f64];
                let fs_content: *mut AnyObject = msg_send![fs_win, contentView];
                let _: () = msg_send![fs_content, addSubview: &*web];
                let before_fs = app_windows();
                let fs_held = page::view_has_fullscreen_window(web_handle);
                let after_fs = app_windows();
                let _: () = msg_send![&*web, removeFromSuperview];
                let _: () = msg_send![fs_win, close];
                let _: () = msg_send![fs_win, release];

                !detached_held
                    && before_detached == after_detached
                    && !inline_held
                    && before_inline == after_inline
                    && fs_held
                    && before_fs == after_fs
            });
            run.check(
                "fullscreen_window_of with non-zero fullscreenState never allocates a window and only matches a fullscreen window",
                active_fs_checked,
            );

            let esc_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let esc_tab = TabId::new("esc-native");
            let esc_handle = page::open(spec(&esc_tab, format!("{base}/"), &esc_seen));
            let esc_loaded = wait(5, || {
                any(
                    &esc_seen,
                    |e| matches!(e, WebKitEvent::Navigation(n) if !n.loading && n.title == "Native test"),
                )
            });
            let (plain_emitted, shift_ignored, cmd_dot_ignored) = if let Some(handle) = esc_handle {
                let web = handle.0.cast::<AnyObject>();
                unsafe {
                    let esc_chars = objc2_foundation::NSString::from_str("\u{1b}");
                    let shift_ev: Retained<AnyObject> = msg_send![
                        class!(NSEvent),
                        keyEventWithType: objc2_app_kit::NSEventType::KeyDown,
                        location: NSPoint::new(0.0, 0.0),
                        modifierFlags: objc2_app_kit::NSEventModifierFlags::Shift,
                        timestamp: 0.0f64,
                        windowNumber: 0isize,
                        context: std::ptr::null::<AnyObject>(),
                        characters: &*esc_chars,
                        charactersIgnoringModifiers: &*esc_chars,
                        isARepeat: false,
                        keyCode: 53u16
                    ];
                    let _: () = msg_send![web, keyDown: &*shift_ev];
                    let _: () = msg_send![web, cancelOperation: std::ptr::null::<AnyObject>()];
                    let after_shift = any(&esc_seen, |e| matches!(e, WebKitEvent::UnclaimedEscape));

                    let dot = objc2_foundation::NSString::from_str(".");
                    let cmd_dot: Retained<AnyObject> = msg_send![
                        class!(NSEvent),
                        keyEventWithType: objc2_app_kit::NSEventType::KeyDown,
                        location: NSPoint::new(0.0, 0.0),
                        modifierFlags: objc2_app_kit::NSEventModifierFlags::Command,
                        timestamp: 0.0f64,
                        windowNumber: 0isize,
                        context: std::ptr::null::<AnyObject>(),
                        characters: &*dot,
                        charactersIgnoringModifiers: &*dot,
                        isARepeat: false,
                        keyCode: 47u16
                    ];
                    let _: objc2::runtime::Bool = msg_send![web, performKeyEquivalent: &*cmd_dot];
                    let _: () = msg_send![web, cancelOperation: std::ptr::null::<AnyObject>()];
                    let after_cmd_dot =
                        any(&esc_seen, |e| matches!(e, WebKitEvent::UnclaimedEscape));

                    let plain_ev: Retained<AnyObject> = msg_send![
                        class!(NSEvent),
                        keyEventWithType: objc2_app_kit::NSEventType::KeyDown,
                        location: NSPoint::new(0.0, 0.0),
                        modifierFlags: objc2_app_kit::NSEventModifierFlags::empty(),
                        timestamp: 0.0f64,
                        windowNumber: 0isize,
                        context: std::ptr::null::<AnyObject>(),
                        characters: &*esc_chars,
                        charactersIgnoringModifiers: &*esc_chars,
                        isARepeat: false,
                        keyCode: 53u16
                    ];
                    let _: () = msg_send![web, keyDown: &*plain_ev];
                    let _: () = msg_send![web, cancelOperation: std::ptr::null::<AnyObject>()];
                    let after_plain = any(&esc_seen, |e| matches!(e, WebKitEvent::UnclaimedEscape));
                    (after_plain, !after_shift, !after_cmd_dot)
                }
            } else {
                (false, false, false)
            };
            page::close(&esc_tab);
            run.check(
                "ArdiaWKWebView emits UnclaimedEscape only for unmodified Escape, not Shift+Escape or Cmd+.",
                esc_loaded && plain_emitted && shift_ignored && cmd_dot_ignored,
            );
            run.check(
                "ArdiaWKWebView reports a key in the page as the person's own input",
                esc_loaded && any(&esc_seen, |e| matches!(e, WebKitEvent::PersonInput)),
            );

            let mouse_seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let mouse_tab = TabId::new("mouse-native");
            let mouse_handle = page::open(spec(&mouse_tab, format!("{base}/"), &mouse_seen));
            let mouse_loaded = wait(5, || {
                any(
                    &mouse_seen,
                    |e| matches!(e, WebKitEvent::Navigation(n) if !n.loading && n.title == "Native test"),
                )
            });
            let clicked = if let Some(handle) = mouse_handle {
                let web = handle.0.cast::<AnyObject>();
                unsafe {
                    let click: Retained<AnyObject> = msg_send![
                        class!(NSEvent),
                        mouseEventWithType: objc2_app_kit::NSEventType::LeftMouseDown,
                        location: NSPoint::new(10.0, 10.0),
                        modifierFlags: objc2_app_kit::NSEventModifierFlags::empty(),
                        timestamp: 0.0f64,
                        windowNumber: 0isize,
                        context: std::ptr::null::<AnyObject>(),
                        eventNumber: 0isize,
                        clickCount: 1isize,
                        pressure: 1.0f32
                    ];
                    let _: () = msg_send![web, mouseDown: &*click];
                }
                wait(2, || {
                    any(&mouse_seen, |e| matches!(e, WebKitEvent::PersonInput))
                })
            } else {
                false
            };
            page::close(&mouse_tab);
            run.check(
                "ArdiaWKWebView reports a click in the page as the person's own input",
                mouse_loaded && clicked,
            );
        }

        theme_removals_resample_the_page(&mut run, &base);
        a_peek_page_waits_for_its_first_paint_on_ardias_backdrop(&mut run, &base, &server);
        webkit_switch_frame_follows_native_visibility(&mut run, &base);
        worker_opener_follows_native_visibility(&mut run, &base);
        let _ = std::fs::remove_dir_all(&scratch);
        eprintln!("{} passed, {} failed", run.passed, run.failures.len());
        if run.failures.is_empty() { 0 } else { 1 }
    }
}
