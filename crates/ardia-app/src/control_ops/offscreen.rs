use std::time::{Duration, Instant};

use ardia_engine::{Adoption, EngineTabId, EngineWindowId, Rect, WindowCommand};
use ardia_state::TabId;
use ardia_state::actions::Action;
use serde_json::{Value, json};

use super::table::{Done, Run, SocketMethod};
use super::targets::{STOPPED, Serving, timer};
use crate::control_methods::eligible_tab;
use crate::coordinator::AppCoordinator;
use crate::hidden_windows::Purpose;
use crate::ipc::ControlError;

pub const CLOSE_AFTER: Duration = Duration::from_secs(5);
pub const METHOD_WAIT: Duration = Duration::from_secs(10);
const ADOPT_TRIES: u32 = 50;
const ADOPT_RETRY: Duration = Duration::from_millis(20);
const WINDOW_WIDTH: f64 = 1280.0;
const WINDOW_HEIGHT: f64 = 800.0;

const NO_SUCH_TAB: &str = "There's no such tab the ardia command can use.";
const SHOWN: &str = "That tab is shown in a window, so it can't go off-screen.";
const WAS_SHOWN: &str = "That tab has been shown in a window, so it can't go off-screen.";
const NOT_OPENED: &str = "The ardia command didn't open that tab.";
const NO_PAGE: &str = "That tab has no page loaded.";
const COULDNT: &str = "Ardia couldn't take that tab off-screen.";
const CLOSED_IT: &str = "Ardia couldn't take that tab off-screen, and closed it.";

#[derive(Default)]
pub struct Offscreen {
    served: bool,
}

#[derive(Default)]
pub struct ControlIdle {
    connections: u64,
    idle_since: Option<Instant>,
    clock: crate::clock::Clock,
}

impl ControlIdle {
    pub fn with_clock(clock: crate::clock::Clock) -> Self {
        Self {
            clock,
            ..Self::default()
        }
    }

    pub fn note(&mut self, payload: &Value) {
        let connections = connections_in(payload);
        if connections > 0 {
            self.idle_since = None;
        } else if self.connections > 0 || self.idle_since.is_none() {
            self.idle_since = Some(self.clock.now());
        }
        self.connections = connections;
    }

    pub fn idle_for(&self) -> Option<Duration> {
        if self.connections > 0 {
            return None;
        }
        Some(self.idle_since.map_or(Duration::MAX, |since| {
            self.clock.now().saturating_duration_since(since)
        }))
    }

    pub fn idle_since(&self) -> Option<Instant> {
        (self.connections == 0).then_some(self.idle_since).flatten()
    }
}

fn connections_in(payload: &Value) -> u64 {
    if payload.get("state").and_then(Value::as_str) != Some("on") {
        return 0;
    }
    payload
        .get("connections")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn with_book<R>(c: &AppCoordinator, run: impl FnOnce(&mut Offscreen) -> R) -> R {
    run(&mut c.bridge.lock().offscreen)
}

fn refused(message: &str) -> ControlError {
    ControlError::new("refused", message)
}

fn shown(c: &AppCoordinator, tab: &TabId) -> bool {
    let state = c.store().snapshot();
    let active = state.tab(tab.as_str()).is_some_and(|t| {
        state
            .active_tab(t.window_id.as_str())
            .is_some_and(|front| front.id == *tab)
    });
    let in_split = state.split_of(tab.as_str()).is_some_and(|split| {
        state
            .tab(tab.as_str())
            .and_then(|t| state.active_tab(t.window_id.as_str()))
            .is_some_and(|front| {
                state
                    .split_of(front.id.as_str())
                    .is_some_and(|other| other.id == split.id)
            })
    });
    let hosted = c
        .bridge
        .lock()
        .shown
        .values()
        .any(|tabs| tabs.contains(tab));
    active || in_split || hosted
}

async fn within<T>(
    clock: &crate::clock::Clock,
    deadline: Instant,
    reply: impl std::future::Future<Output = T>,
) -> Option<T> {
    let mut reply = Box::pin(reply);
    if let std::task::Poll::Ready(answer) = futures::poll!(reply.as_mut()) {
        return Some(answer);
    }
    let left = deadline.saturating_duration_since(clock.now());
    match futures::future::select(reply, Box::pin(timer(left))).await {
        futures::future::Either::Left((answer, _)) => Some(answer),
        futures::future::Either::Right(_) => None,
    }
}

fn configure_window(
    engine: &std::sync::Arc<dyn ardia_engine::BrowserEngine>,
    window: EngineWindowId,
) -> bool {
    engine
        .window_command(window, WindowCommand::SetInternal { on: true })
        .and_then(|()| engine.window_command(window, WindowCommand::SetAutomation { on: true }))
        .is_ok()
}

fn host_page(
    engine: &std::sync::Arc<dyn ardia_engine::BrowserEngine>,
    window: EngineWindowId,
    tab: EngineTabId,
) {
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use objc2_foundation::NSRect;
        let (Ok(page), Ok(host)) = (
            engine.native_view_handle(tab),
            engine.window_host_view(window),
        ) else {
            return;
        };
        let page = page.handle().as_ptr().cast::<AnyObject>();
        let host = host.handle().as_ptr().cast::<AnyObject>();
        if page.is_null() || host.is_null() {
            return;
        }
        unsafe {
            let _: () = msg_send![page, removeFromSuperview];
            let bounds: NSRect = msg_send![host, bounds];
            let _: () = msg_send![page, setFrame: bounds];
            let _: () = msg_send![page, setAutoresizingMask: 18usize];
            let _: () = msg_send![page, setHidden: false];
            let _: () = msg_send![host, addSubview: page];
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (engine, window, tab);
}

async fn adoption(
    engine: &std::sync::Arc<dyn ardia_engine::BrowserEngine>,
    window: EngineWindowId,
    tab: EngineTabId,
    clock: &crate::clock::Clock,
    deadline: Instant,
    serving: &Serving,
) -> Adoption {
    for _ in 0..ADOPT_TRIES {
        if clock.now() >= deadline || !serving.serving() {
            return Adoption::Busy;
        }
        match engine.can_adopt_tab(window, tab) {
            Ok(Adoption::Busy) => {
                let _ = timer(ADOPT_RETRY).await;
            }
            Ok(found) => return found,
            Err(_) => return Adoption::Refused,
        }
    }
    Adoption::Busy
}

fn take_off_screen(
    c: &AppCoordinator,
    tab: &TabId,
    engine_tab: EngineTabId,
    window: EngineWindowId,
    _write: crate::request_ticket::WriteToken,
) -> Result<Value, ControlError> {
    let Some(engine) = c.engine() else {
        return Err(refused(NO_PAGE));
    };
    if !c.may_close_hidden() {
        return Err(ControlError::new("failed", STOPPED));
    }
    if shown(c, tab) {
        return Err(refused(SHOWN));
    }
    match engine.adopt_tab(window, engine_tab) {
        Ok(Adoption::Adopted) => {}
        _ if engine.window_info(window).is_err() => return Err(refused(COULDNT)),
        _ => {
            let _ = engine.close(engine_tab);
            c.schedule_memory_trim();
            return Err(refused(CLOSED_IT));
        }
    }
    c.hidden_tab_added(window, engine_tab);
    c.unbind_tab(tab);
    if c.config.hosts_native_windows {
        host_page(&engine, window, engine_tab);
    }
    c.dispatch_action(Action::ForgetTabs {
        tabs: vec![tab.clone()],
    })
    .map_err(|problem| ControlError::new("failed", problem.to_string()))?;
    count("cli_offscreen_tabs");
    Ok(json!({ "ok": true }))
}

fn count(field: &'static str) {
    let consent = ardia_telemetry::counts::consent_in_scope();
    ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
}

fn offscreen(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = c.store().snapshot();
    let Some(tab) = params
        .get("tab")
        .and_then(Value::as_str)
        .filter(|tab| eligible_tab(&state, tab))
        .map(TabId::new)
    else {
        return done(Err(ControlError::new("no_window", NO_SUCH_TAB)));
    };
    if shown(c, &tab) {
        return done(Err(refused(SHOWN)));
    }
    let clock = c.clock();
    let deadline = crate::request_ticket::current()
        .map_or_else(|| clock.now() + METHOD_WAIT, |ticket| ticket.deadline());
    let serving = Serving::new(c, connection, "offscreen");
    let (Some(engine), Some(engine_tab)) = (c.engine(), c.engine_tab(&tab)) else {
        return done(Err(refused(NO_PAGE)));
    };
    let info = match engine.tab_info(engine_tab) {
        Ok(info) if !info.closed && !info.discarded => info,
        _ => return done(Err(refused(NO_PAGE))),
    };
    let profile_dir = state
        .tab(tab.as_str())
        .map(|t| state.engine_profile(&t.profile_id))
        .unwrap_or_default();
    let owns = engine.call_service(
        "ac_cli_owns_tab",
        &profile_dir,
        &json!({ "tab": info.tab_id }).to_string(),
    );
    let weak = c.weak();
    c.spawn(async move {
        let Some(owns) = within(&clock, deadline, owns).await else {
            return done(Err(refused(COULDNT)));
        };
        let owner = match owns {
            Ok(owner) => owner,
            Err(problem) => return done(Err(ControlError::new("failed", problem.to_string()))),
        };
        if owner.get("owned") != Some(&Value::Bool(true)) {
            return done(Err(refused(NOT_OPENED)));
        }
        if owner.get("shown") == Some(&Value::Bool(true)) {
            return done(Err(refused(WAS_SHOWN)));
        }
        let Some(coordinator) = weak.upgrade() else {
            return done(Err(ControlError::new("failed", STOPPED)));
        };
        if shown(&coordinator, &tab) {
            return done(Err(refused(SHOWN)));
        }
        if !serving.serving() {
            return done(Err(ControlError::new("failed", STOPPED)));
        }
        let Some(profile) = info.profile else {
            return done(Err(refused(NO_PAGE)));
        };
        let Some(reservation) = coordinator.reserve_hidden(
            profile,
            Purpose::Offscreen,
            || {
                engine
                    .create_window(Rect::new(0.0, 0.0, WINDOW_WIDTH, WINDOW_HEIGHT))
                    .ok()
            },
            |window| configure_window(&engine, window),
        ) else {
            return done(Err(refused(COULDNT)));
        };
        let window = reservation.window;
        drop(coordinator);
        let found = adoption(&engine, window, engine_tab, &clock, deadline, &serving).await;
        let Some(coordinator) = weak.upgrade() else {
            return done(Err(ControlError::new("failed", STOPPED)));
        };
        if !serving.serving() {
            return done(Err(ControlError::new("failed", STOPPED)));
        }
        if found != Adoption::Adopted {
            return done(Err(refused(COULDNT)));
        }
        let recheck = engine.call_service(
            "ac_cli_owns_tab",
            &profile_dir,
            &json!({ "tab": info.tab_id }).to_string(),
        );
        drop(coordinator);
        let Some(recheck) = within(&clock, deadline, recheck).await else {
            return done(Err(refused(COULDNT)));
        };
        match recheck {
            Ok(owner) if owner.get("owned") != Some(&Value::Bool(true)) => {
                return done(Err(refused(NOT_OPENED)));
            }
            Ok(owner) if owner.get("shown") == Some(&Value::Bool(true)) => {
                return done(Err(refused(WAS_SHOWN)));
            }
            Ok(_) => {}
            Err(problem) => return done(Err(ControlError::new("failed", problem.to_string()))),
        }
        let Some(coordinator) = weak.upgrade() else {
            return done(Err(ControlError::new("failed", STOPPED)));
        };
        if !serving.serving() {
            return done(Err(ControlError::new("failed", STOPPED)));
        }
        let Ok(write) = crate::request_ticket::admit_write() else {
            return done(Err(refused(COULDNT)));
        };
        if coordinator.engine_tab(&tab) != Some(engine_tab)
            || !eligible_tab(&coordinator.store().snapshot(), tab.as_str())
        {
            return done(Err(ControlError::new("no_window", NO_SUCH_TAB)));
        }
        done(take_off_screen(
            &coordinator,
            &tab,
            engine_tab,
            window,
            write,
        ));
        drop(reservation);
    });
}

pub fn note_connections(c: &AppCoordinator, payload: &Value) {
    if connections_in(payload) > 0 {
        with_book(c, |book| book.served = true);
        c.hidden_reconnected();
        return;
    }
    c.arm_hidden_timer();
}

pub(crate) fn served(c: &AppCoordinator) -> bool {
    with_book(c, |book| book.served)
}

pub(crate) fn cleanup_began(c: &AppCoordinator) {
    with_book(c, |book| book.served = false);
}

pub fn holds_windows(c: &AppCoordinator) -> bool {
    !c.hidden(|book| book.windows_of(None, Some(Purpose::Offscreen)))
        .is_empty()
}

pub fn connections_reconciled(c: &AppCoordinator, status: &Value) {
    if connections_in(status) == 0 && holds_windows(c) {
        with_book(c, |book| book.served = true);
    }
    note_connections(c, status);
}

pub const METHODS: &[SocketMethod] = &[SocketMethod {
    name: "offscreen",
    mutates: true,
    description: "Move a tab the command opened off-screen",
    params: || json!({ "type": "object", "properties": { "tab": { "type": "string" } }, "required": ["tab"], "additionalProperties": false }),
    result: "{ok}",
    run: Run::Later(offscreen),
    wait: Some(METHOD_WAIT),
}];
