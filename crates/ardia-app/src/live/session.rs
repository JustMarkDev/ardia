use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_engine::{BrowserEngine, EngineTabId, OpenTab, Rect, WindowCommand};
use ardia_state::ProfileId;
use ardia_state::live::github_session::{
    PULLS_PAGE_SCRIPT, PULLS_PAGE_URL, map_pulls_page, parse_pulls_page, session_status,
};
use ardia_state::live::{GithubSessionStatus, LiveError, LiveErrorKind, LiveFilters, LiveItem};
use parking_lot::Mutex;
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::hidden_windows::Purpose;

const LOAD_POLL_INTERVAL: Duration = Duration::from_millis(150);
const LOAD_MAX_TRIES: usize = 100;
const EVALUATE_TIMEOUT: Duration = Duration::from_secs(30);
const SETUP_MARGIN: Duration = Duration::from_secs(10);
const TOTAL_TIMEOUT: Duration = Duration::from_millis(
    (LOAD_POLL_INTERVAL.as_millis() as u64) * (LOAD_MAX_TRIES as u64)
        + EVALUATE_TIMEOUT.as_millis() as u64
        + SETUP_MARGIN.as_millis() as u64,
);

pub trait SessionPageRunner: Send + Sync {
    fn run_session_page(
        &self,
        profile_id: &str,
        url: &str,
        script: &str,
    ) -> Result<Value, LiveError>;
}

pub struct CoordinatorSessionRunner {
    coordinator: Weak<AppCoordinator>,
    in_flight: Mutex<HashSet<String>>,
}

impl CoordinatorSessionRunner {
    pub fn new(coordinator: Weak<AppCoordinator>) -> Arc<Self> {
        Arc::new(Self {
            coordinator,
            in_flight: Mutex::new(HashSet::new()),
        })
    }
}

struct InFlightGuard<'a> {
    set: &'a Mutex<HashSet<String>>,
    key: String,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.set.lock().remove(&self.key);
    }
}

struct TabCloser {
    engine: Arc<dyn BrowserEngine>,
    tab: EngineTabId,
}

impl Drop for TabCloser {
    fn drop(&mut self) {
        let _ = self.engine.close(self.tab);
    }
}

async fn run_on_coordinator(
    coordinator: Arc<AppCoordinator>,
    profile_id: String,
    url: String,
    script: String,
) -> Result<Value, LiveError> {
    let engine = coordinator
        .engine()
        .ok_or_else(|| LiveError::new(LiveErrorKind::Other, "Browser engine unavailable"))?;
    let profile = coordinator
        .engine_profile(&ProfileId::new(profile_id))
        .ok_or_else(|| {
            LiveError::new(
                LiveErrorKind::Other,
                "Open a window in this profile to refresh GitHub",
            )
        })?;
    let _reservation = {
        let made_error = std::cell::RefCell::new(None);
        coordinator
            .reserve_hidden(
                profile,
                Purpose::Offscreen,
                || match engine.create_window(Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 400.0,
                    height: 300.0,
                }) {
                    Ok(window) => Some(window),
                    Err(problem) => {
                        *made_error.borrow_mut() = Some(problem.to_string());
                        None
                    }
                },
                |window| match engine
                    .window_command(window, WindowCommand::SetInternal { on: true })
                    .and_then(|()| {
                        engine.window_command(window, WindowCommand::SetAutomation { on: true })
                    }) {
                    Ok(()) => true,
                    Err(problem) => {
                        *made_error.borrow_mut() = Some(problem.to_string());
                        false
                    }
                },
            )
            .ok_or_else(|| {
                LiveError::new(
                    LiveErrorKind::Other,
                    made_error
                        .into_inner()
                        .unwrap_or_else(|| "Ardia couldn't make an off-screen window".to_owned()),
                )
            })?
    };
    let window = _reservation.window;
    let tab = engine
        .open_tab(
            window,
            OpenTab {
                url,
                profile,
                foreground: false,
                container: None,
            },
        )
        .map_err(|problem| LiveError::new(LiveErrorKind::Other, problem.to_string()))?;
    coordinator.hidden_tab_added(window, tab);
    let _close_tab = TabCloser {
        engine: Arc::clone(&engine),
        tab,
    };
    let mut settled = false;
    for _ in 0..LOAD_MAX_TRIES {
        match engine.tab_info(tab) {
            Ok(info) if info.closed => {
                return Err(LiveError::new(
                    LiveErrorKind::Other,
                    "The session page closed before loading",
                ));
            }
            Ok(info) if !info.loading && !info.url.is_empty() => {
                settled = true;
                break;
            }
            Ok(_) => {
                let _ = crate::counted::sleep_under("live github session load", LOAD_POLL_INTERVAL)
                    .await;
            }
            Err(problem) => {
                return Err(LiveError::new(LiveErrorKind::Other, problem.to_string()));
            }
        }
    }
    if !settled {
        return Err(LiveError::new(
            LiveErrorKind::Network,
            "GitHub took too long to load",
        ));
    }
    coordinator
        .evaluate_engine_tab(tab, &script, Some(EVALUATE_TIMEOUT))
        .await
        .ok_or_else(|| LiveError::new(LiveErrorKind::Other, "GitHub's session page had no answer"))
}

impl SessionPageRunner for CoordinatorSessionRunner {
    fn run_session_page(
        &self,
        profile_id: &str,
        url: &str,
        script: &str,
    ) -> Result<Value, LiveError> {
        if !self.in_flight.lock().insert(profile_id.to_owned()) {
            return Err(LiveError::new(
                LiveErrorKind::Other,
                "Another session page is still loading",
            ));
        }
        let _guard = InFlightGuard {
            set: &self.in_flight,
            key: profile_id.to_owned(),
        };
        let coordinator = self
            .coordinator
            .upgrade()
            .ok_or_else(|| LiveError::new(LiveErrorKind::Other, "Browser is closing"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        let profile = profile_id.to_owned();
        let target_url = url.to_owned();
        let code = script.to_owned();
        let coord = Arc::clone(&coordinator);
        coordinator.post(move |_| {
            let task = run_on_coordinator(Arc::clone(&coord), profile, target_url, code);
            coord.spawn(async move {
                let _ = tx.send(task.await);
            });
        });
        rx.recv_timeout(TOTAL_TIMEOUT).map_err(|_| {
            LiveError::new(LiveErrorKind::Network, "GitHub's session page timed out")
        })?
    }
}

pub fn fetch_github_session(
    runner: &dyn SessionPageRunner,
    profile_id: &str,
    filters: LiveFilters,
) -> (
    Result<Vec<LiveItem>, LiveError>,
    Option<GithubSessionStatus>,
) {
    let raw = match runner.run_session_page(profile_id, PULLS_PAGE_URL, PULLS_PAGE_SCRIPT) {
        Ok(raw) => raw,
        Err(error) => {
            let status = Some(GithubSessionStatus::CheckFailed {
                message: error.message.clone(),
            });
            return (Err(error), status);
        }
    };
    let status = session_status(&raw);
    let page = match parse_pulls_page(&raw) {
        Ok(page) => page,
        Err(error) => {
            if error.kind == LiveErrorKind::SignedOut {
                ardia_telemetry::counts::count("live_github_session_signed_out");
                return (Err(error), Some(GithubSessionStatus::SignedOut));
            }
            let fallback = status.or_else(|| {
                Some(GithubSessionStatus::CheckFailed {
                    message: error.message.clone(),
                })
            });
            return (Err(error), fallback);
        }
    };
    let items = map_pulls_page(&page, filters);
    ardia_telemetry::counts::count("live_github_session_fetches");
    ardia_telemetry::counts::add("live_github_session_pulls", items.len() as u64);
    (Ok(items), status)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use ardia_engine::desktop::{DesktopEngine, DesktopTransport, Done, HostPayload, Sink};
    use ardia_engine::services::{SecretValue, ServiceArgs, ServiceName};
    use ardia_engine::{EngineBackend, EngineError, NativeWindowHandle, Reply};
    use ardia_state::BrowserState;
    use serde_json::json;

    const LINUX_HIDDEN_PARENT: u64 = 1u64 << 62;

    #[derive(Clone, Copy)]
    enum SetAutomationReply {
        Ok,
        Unsupported,
        Fail(&'static str),
    }

    struct SessionDesktopHost {
        backend: EngineBackend,
        speaks_v2: bool,
        set_automation: SetAutomationReply,
        eval_result: Value,
        next_hidden: AtomicU64,
        next_tab: AtomicU64,
        calls: Mutex<Vec<(String, Value, u64)>>,
        sink: Mutex<Option<Sink>>,
        closed_hidden: AtomicBool,
    }

    struct SessionTransport(Arc<SessionDesktopHost>);

    impl DesktopTransport for SessionTransport {
        fn backend(&self) -> EngineBackend {
            self.0.backend
        }

        fn has_host_calls(&self) -> bool {
            true
        }

        fn speaks_v2(&self) -> bool {
            self.0.speaks_v2
        }

        fn create_hidden_window(&self, _frame: Rect) -> ardia_engine::EngineResult<u64> {
            Ok(self.0.next_hidden.fetch_add(1, Ordering::Relaxed))
        }

        fn destroy_hidden_window(&self, _window_handle: u64) -> ardia_engine::EngineResult<()> {
            self.0.closed_hidden.store(true, Ordering::Relaxed);
            Ok(())
        }

        fn host_call(&self, verb: &str, args: &Value, window: u64, done: Done) {
            self.0
                .calls
                .lock()
                .push((verb.to_owned(), args.clone(), window));
            match verb {
                "window.op" if args["op"] == "setAutomation" => match self.0.set_automation {
                    SetAutomationReply::Ok => done(Ok(json!({ "ok": true }))),
                    SetAutomationReply::Unsupported => {
                        done(Err(EngineError::Unsupported("unsupported")))
                    }
                    SetAutomationReply::Fail(message) => done(Err(EngineError::failed(message))),
                },
                "window.op" => done(Ok(json!({ "ok": true }))),
                "tab.create" => {
                    let tab = self.0.next_tab.fetch_add(1, Ordering::Relaxed) + 1;
                    let key = args["key"].as_str().unwrap_or_default().to_owned();
                    let url = args["url"].as_str().unwrap_or_default().to_owned();
                    done(Ok(json!({ "tab": tab })));
                    let sink = self.0.sink.lock().clone();
                    if let Some(sink) = sink {
                        let event = json!({
                            "key": key,
                            "name": "navigation",
                            "data": { "url": url, "loading": false }
                        })
                        .to_string();
                        sink("tab", HostPayload::Json(&event));
                    }
                }
                "tab.call" if args["method"] == "evaluate" => {
                    let encoded = serde_json::to_string(&self.0.eval_result).unwrap();
                    done(Ok(json!({ "result": encoded })));
                }
                _ => done(Ok(json!({ "ok": true }))),
            }
        }

        fn engine_call(&self, _: &ServiceName, _: &str, _: ServiceArgs) -> Reply<Value> {
            Reply::ready(Ok(json!({})))
        }

        fn engine_call_secret(
            &self,
            _: &ServiceName,
            _: &str,
            _: ServiceArgs,
        ) -> Reply<SecretValue> {
            Reply::ready(Ok(SecretValue::new(json!({}))))
        }

        fn install_sink(&self, sink: Sink) -> ardia_engine::EngineResult<()> {
            *self.0.sink.lock() = Some(sink);
            Ok(())
        }

        fn abandon_host_calls(&self) {}

        fn cancel_service_calls(&self) {}
    }

    fn coordinator_for(
        backend: EngineBackend,
        speaks_v2: bool,
        set_automation: SetAutomationReply,
    ) -> (Arc<AppCoordinator>, Arc<SessionDesktopHost>, String) {
        let host = Arc::new(SessionDesktopHost {
            backend,
            speaks_v2,
            set_automation,
            eval_result: json!({
                "signedOut": false,
                "login": "octo",
                "authored": [],
                "reviewRequested": [],
                "deferred": [],
                "conflicts": []
            }),
            next_hidden: AtomicU64::new(LINUX_HIDDEN_PARENT),
            next_tab: AtomicU64::new(0),
            calls: Mutex::new(Vec::new()),
            sink: Mutex::new(None),
            closed_hidden: AtomicBool::new(false),
        });
        #[allow(clippy::arc_with_non_send_sync)]
        let engine: Arc<dyn BrowserEngine> =
            Arc::new(DesktopEngine::new(SessionTransport(host.clone())).unwrap());
        engine.run_with_args(&[]).unwrap();
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("live-session"),
        ));
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                scratch: true,
                ..Default::default()
            },
        );
        app.set_waker(|| {});
        app.set_hidden_timers(false);
        app.start();
        let snapshot = app.store().snapshot();
        let window = snapshot.window_order[0].clone();
        let profile_id = snapshot.window(window.as_str()).unwrap().profile_id.clone();
        app.attach_app_window(
            &window,
            NativeWindowHandle(std::ptr::dangling_mut::<std::ffi::c_void>()),
            Rect::new(0.0, 0.0, 800.0, 600.0),
        );
        for _ in 0..8 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        (app, host, profile_id.as_str().to_owned())
    }

    #[test]
    fn linux_session_page_succeeds_even_when_older_host_answers_unsupported_to_set_automation() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, host, profile_id) =
            coordinator_for(EngineBackend::Linux, true, SetAutomationReply::Unsupported);
        let result = futures::executor::block_on(run_on_coordinator(
            Arc::clone(&app),
            profile_id,
            PULLS_PAGE_URL.to_owned(),
            PULLS_PAGE_SCRIPT.to_owned(),
        ))
        .expect("off-screen GitHub session check succeeds on Linux");
        assert_eq!(result["login"], json!("octo"));
        let calls = host.calls.lock();
        assert!(calls.iter().any(|(verb, args, window)| {
            verb == "window.op" && args["op"] == "setInternal" && *window == LINUX_HIDDEN_PARENT
        }));
        assert!(calls.iter().any(|(verb, args, window)| {
            verb == "window.op" && args["op"] == "setAutomation" && *window == LINUX_HIDDEN_PARENT
        }));
        assert!(calls.iter().any(|(verb, args, window)| {
            verb == "tab.create" && args["url"] == PULLS_PAGE_URL && *window == LINUX_HIDDEN_PARENT
        }));
    }

    #[test]
    fn windows_v1_session_page_succeeds_without_window_op() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, host, profile_id) =
            coordinator_for(EngineBackend::Windows, false, SetAutomationReply::Ok);
        let result = futures::executor::block_on(run_on_coordinator(
            Arc::clone(&app),
            profile_id,
            PULLS_PAGE_URL.to_owned(),
            PULLS_PAGE_SCRIPT.to_owned(),
        ))
        .expect("off-screen GitHub session check succeeds on a v1 Windows engine");
        assert_eq!(result["login"], json!("octo"));
        assert!(
            !host
                .calls
                .lock()
                .iter()
                .any(|(verb, _, _)| verb == "window.op"),
            "a v1 engine never receives window.op for hidden windows"
        );
    }

    #[test]
    fn session_page_surfaces_configure_error_instead_of_generic_fallback() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, _host, profile_id) = coordinator_for(
            EngineBackend::Linux,
            true,
            SetAutomationReply::Fail("automation rejected"),
        );
        let error = futures::executor::block_on(run_on_coordinator(
            Arc::clone(&app),
            profile_id,
            PULLS_PAGE_URL.to_owned(),
            PULLS_PAGE_SCRIPT.to_owned(),
        ))
        .expect_err("a real configure failure is returned");
        assert!(
            error.message.contains("automation rejected"),
            "got {:?}",
            error.message
        );
    }
}
