mod common;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    std::process::exit(macos::run());
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus, Stdio};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicPtr, Ordering};
    use std::time::{Duration, Instant};

    use ardia_app::webkit::WebKitEvent;
    use ardia_app::webkit::answer::Answer;
    use ardia_app::webkit::downloads;
    use ardia_app::webkit::page::{self, PageSpec};
    use ardia_app::webkit::site_settings;
    use ardia_engine::NativeViewHandle;
    use ardia_state::TabId;
    use block2::RcBlock;
    use objc2::rc::{Retained, Weak};
    use objc2::runtime::AnyObject;
    use objc2::{MainThreadMarker, class, msg_send};
    use objc2_foundation::{NSString, NSURL, NSURLRequest};
    use objc2_web_kit::{WKNavigationActionPolicy, WKWebView, WKWebpagePreferences};

    use crate::common::native::pump_until;

    const CHILD_SCRATCH: &str = "ARDIA_WEBKIT_EXIT_TEARDOWN_SCRATCH";
    const CHILD_SCENARIO: &str = "ARDIA_WEBKIT_EXIT_TEARDOWN_SCENARIO";
    const PROFILE: &str = "exit-teardown";
    const PAGE_KEY_PATH: &str = "estimatedProgress";
    const DOWNLOAD_KEY_PATH: &str = "completedUnitCount";
    const DECLARED_DOWNLOAD_BYTES: usize = 1 << 30;
    const FIRST_DOWNLOAD_CHUNK: usize = 64 * 1024;
    const STILL_OBSERVED_AFTER_EXIT: i32 = 41;
    const NOTHING_WAS_OBSERVED: i32 = 42;
    const NO_PAGE_VIEW: i32 = 43;
    const DOWNLOAD_NEVER_STREAMED: i32 = 44;
    const PAGES_LEFT_AFTER_CLOSE: i32 = 45;
    const PAGE_OPENED_AFTER_CLOSE: i32 = 46;
    const OBSERVED_AFTER_CLOSE: i32 = 47;
    const NAVIGATION_NEVER_WAITED: i32 = 48;
    const WAITING_NAVIGATION_NOT_CANCELLED: i32 = 49;
    const WAITING_NAVIGATION_ANSWERED_AGAIN: i32 = 50;
    const CHILD_DEADLINE: Duration = Duration::from_secs(120);

    struct Survivor {
        object: Weak<AnyObject>,
        key_path: &'static str,
    }

    impl Survivor {
        fn still_observed(&self) -> bool {
            self.object
                .load()
                .is_some_and(|object| observed(&object, self.key_path))
        }
    }

    static SURVIVORS: AtomicPtr<Vec<Survivor>> = AtomicPtr::new(std::ptr::null_mut());

    #[derive(Clone, Copy)]
    enum Scenario {
        Pages,
        CloseMainPump,
        InFlightDownload,
        WaitingNavigation,
    }

    impl Scenario {
        const ALL: [Scenario; 4] = [
            Scenario::Pages,
            Scenario::CloseMainPump,
            Scenario::InFlightDownload,
            Scenario::WaitingNavigation,
        ];

        fn name(self) -> &'static str {
            match self {
                Scenario::Pages => "pages",
                Scenario::CloseMainPump => "close-main-pump",
                Scenario::InFlightDownload => "in-flight-download",
                Scenario::WaitingNavigation => "waiting-navigation",
            }
        }

        fn parse(name: &str) -> Option<Self> {
            Self::ALL
                .into_iter()
                .find(|scenario| scenario.name() == name)
        }

        fn passed(self) -> &'static str {
            match self {
                Scenario::Pages => {
                    "exit with open and retiring WebKit pages tears them down without live KVO observers"
                }
                Scenario::CloseMainPump => {
                    "close_main_pump drains open, held, and retiring WebKit pages and refuses new ones before exit"
                }
                Scenario::InFlightDownload => {
                    "exit with a WebKit download in flight drops its NSProgress KVO observer"
                }
                Scenario::WaitingNavigation => {
                    "close_main_pump cancels a navigation waiting on site settings once, on the main thread, and its late lookup touches nothing"
                }
            }
        }

        fn crashed(self) -> &'static str {
            match self {
                Scenario::Pages => {
                    "exit with WebKit pages still open crashed (NSKVODeallocate during TLS teardown)"
                }
                Scenario::CloseMainPump => {
                    "close_main_pump with open WebKit pages crashed during exit"
                }
                Scenario::InFlightDownload => {
                    "exit with a WebKit download in flight crashed (NSKVODeallocate during TLS teardown)"
                }
                Scenario::WaitingNavigation => {
                    "close_main_pump with a navigation waiting on site settings crashed during exit"
                }
            }
        }
    }

    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> i32;
        fn _exit(status: i32) -> !;
    }

    fn observed(object: &AnyObject, key_path: &str) -> bool {
        let info: *mut c_void = unsafe { msg_send![object, observationInfo] };
        let Some(info) = (unsafe { info.cast::<AnyObject>().as_ref() }) else {
            return false;
        };
        let described: Option<Retained<NSString>> = unsafe { msg_send![info, description] };
        described.is_some_and(|text| text.to_string().contains(key_path))
    }

    extern "C" fn check_after_thread_locals_are_gone() {
        let survivors = SURVIVORS.swap(std::ptr::null_mut(), Ordering::AcqRel);
        let still_observed = if survivors.is_null() {
            0
        } else {
            let survivors = unsafe { Box::from_raw(survivors) };
            survivors
                .iter()
                .filter(|survivor| survivor.still_observed())
                .count()
        };
        let status = if still_observed == 0 {
            0
        } else {
            STILL_OBSERVED_AFTER_EXIT
        };
        unsafe { _exit(status) }
    }

    fn spec(tab: &TabId) -> PageSpec {
        PageSpec {
            tab: tab.clone(),
            profile: PROFILE.into(),
            private: true,
            url: "about:blank".into(),
            zoom: 1.0,
            muted: true,
            inspectable: false,
            hidden_until_painted: false,
            backdrop: None,
            generation: page::next_generation(),
            sink: Arc::new(|_: TabId, _: WebKitEvent| {}),
        }
    }

    fn weak_web(handle: NativeViewHandle) -> Option<Weak<AnyObject>> {
        let web = unsafe { Retained::retain(handle.0.cast::<AnyObject>()) }?;
        Some(Weak::from_retained(&web))
    }

    fn page_survivors() -> Result<Vec<Survivor>, i32> {
        let open_tab = TabId::new("exit-teardown-open");
        let retiring_tab = TabId::new("exit-teardown-retiring");
        let open = page::open(spec(&open_tab)).and_then(weak_web);
        let retiring = page::open(spec(&retiring_tab))
            .and_then(|_| page::hold_retiring(&retiring_tab))
            .and_then(weak_web);
        let (Some(open), Some(retiring)) = (open, retiring) else {
            return Err(NO_PAGE_VIEW);
        };
        let pages = [open, retiring].map(|object| Survivor {
            object,
            key_path: PAGE_KEY_PATH,
        });
        pump_until(5, || pages.iter().all(Survivor::still_observed))
            .then(|| Vec::from(pages))
            .ok_or(NOTHING_WAS_OBSERVED)
    }

    fn trickle(mut stream: TcpStream) {
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {DECLARED_DOWNLOAD_BYTES}\r\nContent-Disposition: attachment; filename=\"in-flight.bin\"\r\nConnection: close\r\n\r\n"
        );
        if stream.write_all(head.as_bytes()).is_err()
            || stream.write_all(&vec![0u8; FIRST_DOWNLOAD_CHUNK]).is_err()
        {
            return;
        }
        while stream.write_all(&[0u8]).is_ok() {
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn serve_unfinished_download() -> Option<String> {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || trickle(stream));
            }
        });
        Some(format!("http://127.0.0.1:{port}/in-flight.bin"))
    }

    fn completed_units(progress: &AnyObject) -> i64 {
        unsafe { msg_send![progress, completedUnitCount] }
    }

    fn download_survivors(scratch: &Path) -> Result<Vec<Survivor>, i32> {
        let folder = scratch.join("Downloads");
        let _ = std::fs::create_dir_all(&folder);
        downloads::install(
            Arc::new(|_: String, _: serde_json::Value| {}),
            Arc::new(move |_: String, answer: downloads::Answer| {
                answer(Some(folder.clone()), false)
            }),
        );
        let tab = TabId::new("exit-teardown-download");
        let web = page::open(spec(&tab))
            .and_then(|handle| unsafe { Retained::retain(handle.0.cast::<WKWebView>()) })
            .ok_or(NO_PAGE_VIEW)?;
        if !pump_until(5, || observed(&web, PAGE_KEY_PATH)) {
            return Err(NOTHING_WAS_OBSERVED);
        }
        let url = serve_unfinished_download().ok_or(DOWNLOAD_NEVER_STREAMED)?;
        let target =
            NSURL::URLWithString(&NSString::from_str(&url)).ok_or(DOWNLOAD_NEVER_STREAMED)?;
        let request = NSURLRequest::requestWithURL(&target);
        let started: Rc<RefCell<Option<Weak<AnyObject>>>> = Rc::new(RefCell::new(None));
        let slot = started.clone();
        let host = web.clone();
        let block = RcBlock::new(move |download: *mut AnyObject| {
            let Some(download) = (unsafe { download.as_ref() }) else {
                return;
            };
            downloads::adopt(download, PROFILE, true, &host);
            let progress: Option<Retained<AnyObject>> = unsafe { msg_send![download, progress] };
            *slot.borrow_mut() = progress.map(|progress| Weak::from_retained(&progress));
        });
        unsafe {
            let _: () =
                msg_send![&*web, startDownloadUsingRequest: &*request, completionHandler: &*block];
        }
        if !pump_until(20, || {
            let streaming = started
                .borrow()
                .as_ref()
                .and_then(Weak::load)
                .is_some_and(|progress| completed_units(&progress) > 0);
            streaming && downloads::count() == 1
        }) {
            return Err(DOWNLOAD_NEVER_STREAMED);
        }
        let object = started.borrow_mut().take().ok_or(DOWNLOAD_NEVER_STREAMED)?;
        Ok(vec![Survivor {
            object,
            key_path: DOWNLOAD_KEY_PATH,
        }])
    }

    fn waiting_navigation() -> i32 {
        let tab = TabId::new("exit-teardown-waiting");
        let web = page::open(spec(&tab))
            .and_then(|handle| unsafe { Retained::retain(handle.0.cast::<WKWebView>()) });
        let (Some(mtm), Some(web)) = (MainThreadMarker::new(), web) else {
            return NO_PAGE_VIEW;
        };
        let preferences = unsafe { WKWebpagePreferences::new(mtm) };
        let park = || {
            let answers: Rc<RefCell<Vec<(WKNavigationActionPolicy, bool)>>> = Rc::default();
            let heard = answers.clone();
            let answer = Answer::new(WKNavigationActionPolicy::Cancel, move |policy| {
                heard
                    .borrow_mut()
                    .push((policy, MainThreadMarker::new().is_some()));
            });
            let id = site_settings::park(
                &web,
                &preferences,
                PROFILE,
                "https://waiting.example/",
                Box::new(move || answer.give(WKNavigationActionPolicy::Allow)),
            );
            (id, answers)
        };
        let cancelled_once = |answers: &Rc<RefCell<Vec<(WKNavigationActionPolicy, bool)>>>| {
            *answers.borrow() == [(WKNavigationActionPolicy::Cancel, true)]
        };
        let (drained, answers) = park();
        if site_settings::waiting_count() != 1 || !answers.borrow().is_empty() {
            return NAVIGATION_NEVER_WAITED;
        }
        page::close_main_pump();
        if site_settings::waiting_count() != 0 || !cancelled_once(&answers) {
            return WAITING_NAVIGATION_NOT_CANCELLED;
        }
        let (later, later_answers) = park();
        site_settings::finish_waiting(drained);
        if later == drained
            || answers.borrow().len() != 1
            || site_settings::waiting_count() != 1
            || !later_answers.borrow().is_empty()
        {
            return WAITING_NAVIGATION_ANSWERED_AGAIN;
        }
        site_settings::drain_on_exit();
        if site_settings::waiting_count() != 0 || !cancelled_once(&later_answers) {
            return WAITING_NAVIGATION_NOT_CANCELLED;
        }
        0
    }

    fn child(scenario: Scenario, scratch: PathBuf) -> i32 {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: bool = msg_send![app, setActivationPolicy: 2isize];
        }
        page::set_history_dir(Some(scratch.join("Chromium")));
        let survivors = match scenario {
            Scenario::Pages => page_survivors(),
            Scenario::CloseMainPump => {
                let mut survivors = match page_survivors() {
                    Ok(survivors) => survivors,
                    Err(status) => return status,
                };
                if let Some((_, web)) = page::hold_worker_window(PROFILE, "about:blank")
                    && let Some(object) =
                        weak_web(NativeViewHandle(Retained::as_ptr(&web).cast_mut().cast()))
                {
                    survivors.push(Survivor {
                        object,
                        key_path: PAGE_KEY_PATH,
                    });
                } else {
                    return NO_PAGE_VIEW;
                }
                if !survivors.iter().all(Survivor::still_observed) {
                    return NOTHING_WAS_OBSERVED;
                }
                let alive: Vec<Retained<AnyObject>> = survivors
                    .iter()
                    .filter_map(|survivor| survivor.object.load())
                    .collect();
                page::close_main_pump();
                if alive.iter().any(|web| observed(web, PAGE_KEY_PATH)) {
                    return OBSERVED_AFTER_CLOSE;
                }
                drop(alive);
                if page::count() != 0
                    || !page::retiring_tabs().is_empty()
                    || page::held_count() != 0
                    || page::popup_decisions_waiting() != 0
                {
                    return PAGES_LEFT_AFTER_CLOSE;
                }
                if page::open(spec(&TabId::new("exit-teardown-after-close"))).is_some()
                    || page::hold_worker_window(PROFILE, "about:blank").is_some()
                    || page::count() != 0
                    || page::held_count() != 0
                {
                    return PAGE_OPENED_AFTER_CLOSE;
                }
                SURVIVORS.store(Box::into_raw(Box::new(survivors)), Ordering::Release);
                unsafe { atexit(check_after_thread_locals_are_gone) };
                return 0;
            }
            Scenario::InFlightDownload => download_survivors(&scratch),
            Scenario::WaitingNavigation => return waiting_navigation(),
        };
        let survivors = match survivors {
            Ok(survivors) => survivors,
            Err(status) => return status,
        };
        if !survivors.iter().all(Survivor::still_observed) {
            return NOTHING_WAS_OBSERVED;
        }
        SURVIVORS.store(Box::into_raw(Box::new(survivors)), Ordering::Release);
        unsafe { atexit(check_after_thread_locals_are_gone) };
        0
    }

    fn run_child(
        scenario: Scenario,
        scratch: &Path,
    ) -> std::io::Result<(Option<ExitStatus>, String)> {
        let mut child = Command::new(std::env::current_exe()?)
            .env(CHILD_SCRATCH, scratch)
            .env(CHILD_SCENARIO, scenario.name())
            .env("ARDIA_DATA_DIR", scratch)
            .env("ARDIA_BACKGROUND", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let pipe = child.stderr.take();
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let deadline = Instant::now() + CHILD_DEADLINE;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        Ok((status, reader.join().unwrap_or_default()))
    }

    fn verify(scenario: Scenario) -> bool {
        let scratch = std::env::temp_dir().join(format!(
            "ardia-webkit-exit-teardown-{}-{}",
            scenario.name(),
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        let _ = std::fs::create_dir_all(&scratch);
        let output = run_child(scenario, &scratch);
        let _ = std::fs::remove_dir_all(&scratch);
        let (status, stderr) = match output {
            Ok(output) => output,
            Err(error) => {
                eprintln!(
                    "FAIL {}: could not start the exiting child: {error}",
                    scenario.name()
                );
                return false;
            }
        };
        let kvo_threw = stderr.contains("key value observers were still registered");
        let Some(status) = status else {
            eprintln!(
                "FAIL {}: the exiting child did not finish within {CHILD_DEADLINE:?}, so it was killed",
                scenario.name()
            );
            eprintln!("{stderr}");
            return false;
        };
        let verdict = match status.code() {
            Some(0) if !kvo_threw => None,
            Some(STILL_OBSERVED_AFTER_EXIT) => Some(
                "an observed object still had KVO observers after thread-local teardown at exit",
            ),
            Some(NOTHING_WAS_OBSERVED) => {
                Some("the objects were never observed, so exit teardown proved nothing")
            }
            Some(NO_PAGE_VIEW) => Some("page::open or page::hold_retiring gave no page view"),
            Some(DOWNLOAD_NEVER_STREAMED) => {
                Some("the WebKit download never started streaming from the local server")
            }
            Some(PAGES_LEFT_AFTER_CLOSE) => {
                Some("close_main_pump left live, held, or retiring WebKit pages in TLS")
            }
            Some(OBSERVED_AFTER_CLOSE) => {
                Some("close_main_pump left KVO observers on a WebKit view it drained")
            }
            Some(PAGE_OPENED_AFTER_CLOSE) => {
                Some("a WebKit page opened after close_main_pump drained them for exit")
            }
            Some(NAVIGATION_NEVER_WAITED) => {
                Some("site_settings::park left no navigation waiting, so the drain proved nothing")
            }
            Some(WAITING_NAVIGATION_NOT_CANCELLED) => Some(
                "close_main_pump did not cancel the waiting navigation exactly once on the main thread",
            ),
            Some(WAITING_NAVIGATION_ANSWERED_AGAIN) => Some(
                "finishing a drained site settings lookup answered a navigation or reused its id",
            ),
            _ => Some(scenario.crashed()),
        };
        match verdict {
            None => {
                eprintln!("ok   {}", scenario.passed());
                true
            }
            Some(reason) => {
                eprintln!("FAIL {}: {reason} (status {status:?})", scenario.name());
                eprintln!("{stderr}");
                false
            }
        }
    }

    pub fn run() -> i32 {
        if let Some(scratch) = std::env::var_os(CHILD_SCRATCH) {
            let scenario = std::env::var(CHILD_SCENARIO)
                .ok()
                .and_then(|name| Scenario::parse(&name))
                .unwrap_or(Scenario::Pages);
            return child(scenario, PathBuf::from(scratch));
        }
        let failures = Scenario::ALL
            .into_iter()
            .filter(|scenario| !verify(*scenario))
            .count();
        i32::from(failures > 0)
    }
}
