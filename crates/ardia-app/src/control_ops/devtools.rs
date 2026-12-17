use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use crate::control_scope::PerScope;
use futures::StreamExt as _;
use serde_json::{Map, Value, json};

use super::kit::{bad, failed, no_window, or_done, refused};
use super::source_maps::safe_whole;
use super::tab_engine::{engine_failure, engine_tab};
use super::table::{Done, SocketMethod, method};
use super::targets::{STOPPED, Serving, tab_of};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const MAX_BATCH: usize = 64;
const MAX_PARALLEL_BATCH: usize = 8;
const BATCH_ENVELOPE_BYTES: usize = 4 * 1024;
const DROPPED_ENTRY_BYTES: usize = 384;
pub const BATCH_REPLY_BYTES: usize = crate::control_protocol::LINE_BYTE_LIMIT
    - BATCH_ENVELOPE_BYTES
    - MAX_BATCH * DROPPED_ENTRY_BYTES;
const OVER_BUDGET: &str = "This command ran, but its result didn't fit in the batch's 1 MiB reply, so it was left out; the batch sent no command after this one, though commands already running in parallel still finished. Send it on its own or ask for less.";
const REPLY_TOO_LARGE: &str = "reply_too_large";
const TOO_LARGE_IN_BATCH: &str = "This command ran, but its result was over the most a socket line carries, so it was left out; the batch sent no command after this one, though commands already running in parallel still finished. Ask for less.";

enum BatchFailure {
    Failed(String),
    TooLarge,
}

pub(crate) fn size_refusal(reply: &Value) -> Option<String> {
    (reply.get("refused").and_then(Value::as_str) == Some(REPLY_TOO_LARGE)).then(|| {
        reply
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The reply is over the most a socket line carries; ask for less.")
            .to_owned()
    })
}

static EPOCH: PerScope<u64> = PerScope::new();

fn epoch() -> u64 {
    EPOCH.with(|epoch| *epoch)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Owned {
    pub connection: u64,
    pub tab: String,
    pub target_id: String,
    pub profile: String,
}

static SESSIONS: PerScope<HashMap<i64, Owned>> = PerScope::new();
static CLOSED_UNSEEN: PerScope<VecDeque<i64>> = PerScope::new();
static LOSSES: PerScope<u64> = PerScope::new();

const CLOSED_UNSEEN_KEPT: usize = 64;

fn note_closed_unseen(session: i64) {
    let evicted = CLOSED_UNSEEN.with(|closed| {
        let evicted = closed.len() >= CLOSED_UNSEEN_KEPT && closed.pop_front().is_some();
        closed.push_back(session);
        evicted
    });
    if evicted {
        LOSSES.with(|losses| *losses += 1);
    }
}

fn take_closed_unseen(session: i64) -> bool {
    CLOSED_UNSEEN.with(|closed| {
        closed
            .iter()
            .position(|kept| *kept == session)
            .and_then(|at| closed.remove(at))
            .is_some()
    })
}

pub fn losses() -> u64 {
    LOSSES.with(|losses| *losses)
}

pub async fn opened_alive(
    engine: &dyn ardia_engine::BrowserEngine,
    session: i64,
    owner: &str,
    profile: &str,
    mut losses_seen: u64,
) -> bool {
    while losses() != losses_seen {
        losses_seen = losses();
        if session_gone(engine, session, owner, profile).await {
            take_closed_unseen(session);
            return false;
        }
    }
    !take_closed_unseen(session)
}

fn with_sessions<R>(run: impl FnOnce(&mut HashMap<i64, Owned>) -> R) -> R {
    SESSIONS.with(run)
}

pub fn owner_of(connection: u64) -> String {
    format!("s{}c{connection}", epoch())
}

pub fn attached_tabs() -> Vec<String> {
    with_sessions(|sessions| sessions.values().map(|owned| owned.tab.clone()).collect())
}

pub fn live_sessions() -> usize {
    with_sessions(|sessions| sessions.len())
}

fn method_name(method: &str) -> bool {
    let Some((domain, name)) = method.split_once('.') else {
        return false;
    };
    let head = |part: &str, rest: fn(char) -> bool| {
        let mut chars = part.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && part.len() <= 64 && chars.all(rest)
    };
    head(domain, |c| c.is_ascii_alphanumeric())
        && head(name, |c| c.is_ascii_alphanumeric() || c == '_')
}

fn checked_method(method: Option<&Value>) -> Result<String, ControlError> {
    match method.and_then(Value::as_str).filter(|m| method_name(m)) {
        Some(m) => Ok(m.to_owned()),
        None => Err(bad(
            "method must be a DevTools method name like Page.navigate.",
        )),
    }
}

fn checked_child(child: Option<&Value>) -> Result<Option<String>, ControlError> {
    match child {
        None => Ok(None),
        Some(Value::String(id))
            if (1..=128).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            Ok(Some(id.clone()))
        }
        Some(_) => Err(bad(
            "sessionId must be a sessionId from Target.attachedToTarget.",
        )),
    }
}

fn checked_params(params: Option<&Value>) -> Result<Option<Value>, ControlError> {
    match params {
        None => Ok(None),
        Some(value @ Value::Object(_)) => Ok(Some(value.clone())),
        Some(_) => Err(bad("params must be an object.")),
    }
}

pub fn owned_session(connection: u64, session: i64) -> Result<Owned, ControlError> {
    with_sessions(|sessions| sessions.get(&session).cloned())
        .filter(|owned| owned.connection == connection)
        .ok_or_else(|| {
            no_window(format!(
                "There's no DevTools session {session} on this connection."
            ))
        })
}

fn session_of(params: &Value) -> i64 {
    params.get("session").and_then(Value::as_i64).unwrap_or(0)
}

fn attach(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    if connection == 0 {
        return done(Err(refused(
            "A DevTools session needs a socket connection that stays open.",
        )));
    }
    let state = c.store().snapshot();
    let tab = or_done!(tab_of(&state, params.get("tab")), done);
    let (Some(engine), Some(target)) = (c.engine(), engine_tab(c, &tab)) else {
        return done(Err(failed(format!("Tab {tab} has no page open."))));
    };
    let owner = owner_of(connection);
    let started_in = epoch();
    let losses_seen = losses();
    let serving = Serving::new(c, connection, "devtools.attach");
    let args = json!({ "tab": target.chrome_tab, "owner": owner, "scope": "full" });
    let reply = engine.call_service("ac_cli_devtools_open", &target.profile, &args.to_string());
    c.spawn(async move {
        let opened = match reply.await {
            Ok(opened) => opened,
            Err(problem) => return done(Err(engine_failure(problem))),
        };
        let session = opened.get("session").and_then(Value::as_i64).unwrap_or(0);
        let target_id = opened
            .get("targetId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let alive = opened_alive(
            engine.as_ref(),
            session,
            &owner,
            &target.profile,
            losses_seen,
        )
        .await;
        if epoch() != started_in || !serving.serving() {
            let close = json!({ "session": session, "owner": owner });
            drop(engine.call_service("ac_cli_devtools_close", &target.profile, &close.to_string()));
            return done(Err(failed(STOPPED)));
        }
        if !alive {
            return done(Err(ended_as_it_opened(&tab)));
        }
        with_sessions(|sessions| {
            sessions.insert(
                session,
                Owned {
                    connection,
                    tab: tab.to_string(),
                    target_id: target_id.clone(),
                    profile: target.profile.clone(),
                },
            )
        });
        done(Ok(
            json!({ "session": session, "targetId": target_id, "tab": tab.as_str() }),
        ))
    });
}

struct Command {
    method: String,
    params: Option<Value>,
    session_id: Option<String>,
}

fn normalized_timeout_ms(value: &Value) -> Value {
    safe_whole(Some(value)).map_or_else(|| value.clone(), |n| json!(n))
}

fn send_args(connection: u64, session: i64, command: &Command, timeout: Option<&Value>) -> Value {
    let mut args = Map::new();
    args.insert("session".into(), json!(session));
    args.insert("owner".into(), json!(owner_of(connection)));
    args.insert("method".into(), json!(command.method));
    if let Some(params) = &command.params {
        args.insert("params".into(), params.clone());
    }
    if let Some(child) = &command.session_id {
        args.insert("sessionId".into(), json!(child));
    }
    if let Some(timeout) = timeout {
        args.insert("timeoutMs".into(), normalized_timeout_ms(timeout));
    }
    Value::Object(args)
}

fn devtools_send(
    engine: &dyn ardia_engine::BrowserEngine,
    profile: &str,
    args: &Value,
    _write: crate::request_ticket::WriteToken,
) -> ardia_engine::Reply<Value> {
    engine.call_service("ac_cli_devtools_send", profile, &args.to_string())
}

fn send(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let session = session_of(&params);
    let owned = or_done!(owned_session(connection, session), done);
    let command = or_done!(
        (|| {
            Ok::<_, ControlError>(Command {
                method: checked_method(params.get("method"))?,
                params: checked_params(params.get("params"))?,
                session_id: checked_child(params.get("sessionId"))?,
            })
        })(),
        done
    );
    let Some(engine) = c.engine() else {
        return done(Err(failed(STOPPED)));
    };
    let write = or_done!(crate::request_ticket::admit_write(), done);
    let args = send_args(connection, session, &command, params.get("timeoutMs"));
    let reply = devtools_send(engine.as_ref(), &owned.profile, &args, write);
    c.spawn(async move {
        done(
            reply
                .await
                .map_err(engine_failure)
                .and_then(|reply| match size_refusal(&reply) {
                    Some(message) => Err(ControlError::new(REPLY_TOO_LARGE, message)),
                    None => Ok(reply),
                }),
        );
    });
}

fn batch_commands(params: &Value) -> Result<Vec<Command>, ControlError> {
    let items = params
        .get("commands")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    items
        .iter()
        .enumerate()
        .map(|(index, command)| {
            let Some(fields) = command.as_object() else {
                return Err(bad(format!(
                    "commands[{index}] must be {{method, params?, sessionId?}}."
                )));
            };
            if let Some(unknown) = fields
                .keys()
                .find(|k| !matches!(k.as_str(), "method" | "params" | "sessionId"))
            {
                return Err(bad(format!(
                    "commands[{index}] has {unknown}, which a command doesn't take."
                )));
            }
            Ok(Command {
                method: checked_method(fields.get("method"))?,
                params: checked_params(fields.get("params"))?,
                session_id: checked_child(fields.get("sessionId"))?,
            })
        })
        .collect()
}

fn batch_mode(params: &Value) -> Result<(bool, bool), ControlError> {
    let parallel = params.get("parallel") == Some(&Value::Bool(true));
    if parallel && params.get("stopOnError") == Some(&Value::Bool(true)) {
        return Err(bad("parallel and stopOnError cannot both be true."));
    }
    let stop_on_error = !parallel && params.get("stopOnError") != Some(&Value::Bool(false));
    Ok((parallel, stop_on_error))
}

fn batch_entry(outcome: Result<Value, BatchFailure>) -> Value {
    match outcome {
        Ok(reply) => reply,
        Err(BatchFailure::Failed(message)) => json!({ "error": { "message": message } }),
        Err(BatchFailure::TooLarge) => {
            json!({ "error": { "code": "over_budget", "message": TOO_LARGE_IN_BATCH } })
        }
    }
}

struct BatchBudget {
    left: usize,
    exhausted: bool,
}

struct ByteCounter(usize);

impl std::io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn json_byte_len(value: &Value) -> usize {
    let mut counter = ByteCounter(0);
    let _ = serde_json::to_writer(&mut counter, value);
    counter.0
}

impl BatchBudget {
    fn new() -> Self {
        Self {
            left: BATCH_REPLY_BYTES,
            exhausted: false,
        }
    }

    fn admit(&mut self, entry: Value) -> Value {
        if entry["error"]["code"] == "over_budget" {
            self.exhausted = true;
        }
        let size = json_byte_len(&entry) + 1;
        if size <= self.left {
            self.left -= size;
            return entry;
        }
        self.exhausted = true;
        json!({ "error": { "code": "over_budget", "message": OVER_BUDGET } })
    }
}

async fn batch_send(
    engine: &dyn ardia_engine::BrowserEngine,
    connection: u64,
    session: i64,
    command: &Command,
    write: crate::request_ticket::WriteToken,
) -> Result<Value, BatchFailure> {
    let owned = owned_session(connection, session)
        .map_err(|problem| BatchFailure::Failed(problem.message))?;
    let args = send_args(connection, session, command, None);
    let reply = devtools_send(engine, &owned.profile, &args, write)
        .await
        .map_err(|problem| BatchFailure::Failed(problem.to_string()))?;
    match size_refusal(&reply) {
        Some(_) => Err(BatchFailure::TooLarge),
        None => Ok(reply),
    }
}

fn batch(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let commands = or_done!(batch_commands(&params), done);
    let session = session_of(&params);
    let (parallel, stop_on_error) = or_done!(batch_mode(&params), done);
    let Some(engine) = c.engine() else {
        return done(Err(failed(STOPPED)));
    };
    let serving = Serving::new(c, connection, "devtools.batch");
    c.spawn(async move {
        let total = commands.len();
        let mut results = Vec::new();
        let mut budget = BatchBudget::new();
        if parallel {
            if let Err(problem) = serving
                .still()
                .and_then(|_| crate::request_ticket::admit_write())
            {
                return done(Err(problem));
            }
            let serving = &serving;
            let engine = engine.as_ref();
            let halted = std::cell::Cell::new(false);
            let halted = &halted;
            let mut outcomes: Vec<Option<Value>> = vec![None; total];
            let mut finished = futures::stream::iter(commands.iter().enumerate())
                .map(|(index, command)| {
                    let write = if halted.get() {
                        None
                    } else {
                        let admitted = serving
                            .still()
                            .and_then(|_| crate::request_ticket::admit_write());
                        halted.set(admitted.is_err());
                        admitted.ok()
                    };
                    async move {
                        let write = write?;
                        Some((
                            index,
                            batch_send(engine, connection, session, command, write).await,
                        ))
                    }
                })
                .buffer_unordered(MAX_PARALLEL_BATCH);
            while let Some(outcome) = finished.next().await {
                if let Some((index, outcome)) = outcome {
                    outcomes[index] = Some(budget.admit(batch_entry(outcome)));
                    if budget.exhausted {
                        halted.set(true);
                    }
                }
            }
            results.extend(outcomes.into_iter().map_while(|entry| entry));
        } else {
            for command in &commands {
                let write = match serving
                    .still()
                    .and_then(|_| crate::request_ticket::admit_write())
                {
                    Ok(write) => write,
                    Err(problem) if results.is_empty() => return done(Err(problem)),
                    Err(_) => break,
                };
                let outcome =
                    batch_send(engine.as_ref(), connection, session, command, write).await;
                let failed = outcome.is_err();
                results.push(budget.admit(batch_entry(outcome)));
                if budget.exhausted || (failed && stop_on_error) {
                    break;
                }
            }
        }
        let completed = results.iter().filter(|r| r.get("result").is_some()).count();
        let stopped = results.len() < total;
        done(Ok(json!({
            "results": results,
            "completed": completed,
            "stopped": stopped,
            "overBudget": budget.exhausted,
        })))
    });
}

fn detach(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let session = session_of(&params);
    let owned = or_done!(owned_session(connection, session), done);
    with_sessions(|sessions| sessions.remove(&session));
    let Some(engine) = c.engine() else {
        return done(Ok(json!({ "closed": false })));
    };
    let args = json!({ "session": session, "owner": owner_of(connection) });
    let reply = engine.call_service("ac_cli_devtools_close", &owned.profile, &args.to_string());
    c.spawn(async move {
        let closed = reply
            .await
            .ok()
            .and_then(|r| r.get("closed").and_then(Value::as_bool))
            .unwrap_or(false);
        done(Ok(json!({ "closed": closed })))
    });
}

fn sessions(_c: &AppCoordinator, connection: u64, _params: &Value) -> Result<Value, ControlError> {
    let mut rows: Vec<(i64, Owned)> = with_sessions(|sessions| {
        sessions
            .iter()
            .filter(|(_, owned)| owned.connection == connection)
            .map(|(session, owned)| (*session, owned.clone()))
            .collect()
    });
    rows.sort_by_key(|(session, _)| *session);
    Ok(Value::Array(
        rows.into_iter()
            .map(|(session, owned)| {
                json!({ "session": session, "tab": owned.tab, "targetId": owned.target_id })
            })
            .collect(),
    ))
}

#[derive(Default)]
struct Watched {
    profile: String,
    owner: String,
    events: Vec<(String, Value)>,
}

type HeldEvents = HashMap<i64, Watched>;

static INSPECTING: PerScope<HeldEvents> = PerScope::new();

fn with_inspecting<R>(run: impl FnOnce(&mut HeldEvents) -> R) -> R {
    INSPECTING.with(run)
}

pub const INSPECT_HELD_EVENTS: usize = 20_000;
pub const TRANSPORT_LOSS: &str = "Ardia.transportLoss";

pub fn inspection_open(session: i64) -> bool {
    with_inspecting(|book| book.contains_key(&session))
}

pub fn inspect_owner() -> String {
    format!("s{}inspect", epoch())
}

pub fn watch_inspection(session: i64, profile: &str, owner: &str) {
    with_inspecting(|book| {
        book.insert(
            session,
            Watched {
                profile: profile.to_owned(),
                owner: owner.to_owned(),
                events: Vec::new(),
            },
        )
    });
}

pub fn inspection_events(session: i64) -> Option<Vec<(String, Value)>> {
    with_inspecting(|book| {
        book.get_mut(&session)
            .map(|watched| std::mem::take(&mut watched.events))
    })
}

pub fn forget_inspection(session: i64) {
    with_inspecting(|book| book.remove(&session));
}

pub fn route(payload: &Value) {
    let Some(session) = payload.get("session").and_then(Value::as_i64) else {
        return;
    };
    let mut ended = false;
    let inspected = with_inspecting(|book| {
        let Some(Watched { events, .. }) = book.get_mut(&session) else {
            return false;
        };
        if payload.get("closed").is_some() {
            book.remove(&session);
            ended = true;
            return true;
        }
        let lost = payload.get("cut") == Some(&Value::Bool(true))
            || ["dropped", "droppedByHost"].iter().any(|k| {
                payload
                    .get(*k)
                    .and_then(Value::as_f64)
                    .is_some_and(|n| n > 0.0)
            });
        if lost && events.len() < INSPECT_HELD_EVENTS {
            events.push((TRANSPORT_LOSS.to_owned(), json!({})));
        }
        if let Some(method) = payload.get("method").and_then(Value::as_str)
            && payload.get("cut") != Some(&Value::Bool(true))
            && events.len() < INSPECT_HELD_EVENTS
        {
            events.push((
                method.to_owned(),
                payload.get("params").cloned().unwrap_or(json!({})),
            ));
        }
        true
    });
    if ended {
        super::logpoints::inspection_ended(session);
    }
    if inspected {
        return;
    }
    if let Some(reason) = payload.get("closed") {
        if !end(session, None, reason.clone()) {
            note_closed_unseen(session);
        }
        return;
    }
    let Some(method) = payload.get("method").and_then(Value::as_str) else {
        return;
    };
    let Some(owned) = with_sessions(|sessions| sessions.get(&session).cloned()) else {
        return;
    };
    let mut data = Map::new();
    data.insert("session".into(), json!(session));
    data.insert("method".into(), json!(method));
    if let Some(child) = payload.get("sessionId").filter(|v| truthy(v)) {
        data.insert("sessionId".into(), child.clone());
    }
    if payload.get("cut") == Some(&Value::Bool(true)) {
        data.insert("cut".into(), json!(true));
        data.insert(
            "bytes".into(),
            payload.get("bytes").cloned().unwrap_or(json!(0)),
        );
    } else {
        data.insert(
            "params".into(),
            payload.get("params").cloned().unwrap_or(json!({})),
        );
    }
    for key in ["dropped", "droppedByHost"] {
        if let Some(count) = payload
            .get(key)
            .filter(|v| v.as_f64().is_some_and(|n| n > 0.0))
        {
            data.insert(key.into(), count.clone());
        }
    }
    push(owned.connection, "devtools.event", Value::Object(data));
}

fn end(session: i64, only_if: Option<&Owned>, reason: Value) -> bool {
    let owned = with_sessions(|sessions| match (sessions.get(&session), only_if) {
        (Some(held), Some(expected)) if held != expected => None,
        _ => sessions.remove(&session),
    });
    let Some(owned) = owned else {
        return false;
    };
    push(
        owned.connection,
        "devtools.detached",
        json!({ "session": session, "reason": reason }),
    );
    true
}

pub const SESSION_GONE: &str = "no such DevTools session";
pub const LOST_REASON: &str = "lost";

fn ended_as_it_opened(tab: &impl std::fmt::Display) -> ControlError {
    failed(format!(
        "The DevTools session on tab {tab} ended as it opened."
    ))
}

async fn session_gone(
    engine: &dyn ardia_engine::BrowserEngine,
    session: i64,
    owner: &str,
    profile: &str,
) -> bool {
    let probe = json!({ "session": session, "owner": owner, "method": "" });
    matches!(
        engine
            .call_service("ac_cli_devtools_send", profile, &probe.to_string())
            .await,
        Err(ardia_engine::EngineError::Service { message, .. }) if message == SESSION_GONE
    )
}

pub fn reconcile(c: &AppCoordinator) {
    LOSSES.with(|losses| *losses += 1);
    let held: Vec<(i64, Owned)> = with_sessions(|sessions| {
        sessions
            .iter()
            .map(|(session, owned)| (*session, owned.clone()))
            .collect()
    });
    let inspected: Vec<(i64, String, String)> = with_inspecting(|book| {
        book.iter_mut()
            .map(|(session, watched)| {
                if watched.events.len() < INSPECT_HELD_EVENTS {
                    watched.events.push((TRANSPORT_LOSS.to_owned(), json!({})));
                }
                (*session, watched.profile.clone(), watched.owner.clone())
            })
            .collect()
    });
    if held.is_empty() && inspected.is_empty() {
        return;
    }
    let Some(engine) = c.engine() else {
        return;
    };
    for (session, owned) in held {
        let engine = engine.clone();
        c.spawn(async move {
            let owner = owner_of(owned.connection);
            if session_gone(engine.as_ref(), session, &owner, &owned.profile).await
                && end(session, Some(&owned), json!(LOST_REASON))
            {
                ardia_telemetry::counts::count("cli_devtools_sessions_reconciled");
            }
        });
    }
    for (session, profile, owner) in inspected {
        let engine = engine.clone();
        c.spawn(async move {
            if session_gone(engine.as_ref(), session, &owner, &profile).await
                && with_inspecting(|book| book.remove(&session)).is_some()
            {
                super::logpoints::inspection_ended(session);
                ardia_telemetry::counts::count("cli_devtools_sessions_reconciled");
            }
        });
    }
}

fn truthy(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
        && value.as_str().is_none_or(|s| !s.is_empty())
}

fn push(connection: u64, name: &str, data: Value) {
    let line = crate::control_events::event_line(name, ardia_state::store::now_ms(), &data);
    crate::control_events::send_line(connection, line);
}

pub fn close_for(c: &AppCoordinator, connection: u64, owner: &str) {
    with_sessions(|sessions| sessions.retain(|_, owned| owned.connection != connection));
    super::logpoints::drop_for(connection);
    if let Some(engine) = c.engine() {
        let args = json!({ "owner": owner });
        drop(engine.call_service("ac_cli_cancel", "", &args.to_string()));
    }
}

pub fn close_served(connections: &[u64]) {
    with_sessions(|sessions| sessions.retain(|_, owned| !connections.contains(&owned.connection)));
    for connection in connections {
        super::logpoints::drop_for(*connection);
    }
    EPOCH.with(|epoch| *epoch += 1);
}

fn session_param() -> Value {
    json!({ "type": "integer", "description": "A session from devtools.attach", "minimum": 1, "maximum": 2147483647 })
}

const ATTACH_WAIT: Option<Duration> = Some(Duration::from_secs(30));
const SEND_WAIT: Option<Duration> = Some(Duration::from_secs(125));

pub const METHODS: &[SocketMethod] = &[
    method! {
        "devtools.attach", false, Later(attach) wait ATTACH_WAIT, "{session, targetId, tab}",
        "Open a DevTools session on a tab over this connection, with no approval prompt (the socket already checked who you are): every domain of that tab, its own iframes and workers through Target.setAutoAttach with flatten, and nothing else (no Target.getTargets, attachToTarget or createTarget; never a private tab or a chrome:// page). Events the tab sends arrive on this connection as devtools.event {session, method, params, sessionId?} (cut: true with bytes when one is over 900 KiB), and devtools.detached {session, reason} when it ends. It ends with devtools.detach, when the tab closes, when this connection closes or when control goes off. A tab that isn't on screen keeps drawing while the session is open",
        json!({ "type": "object", "properties": { "tab": { "type": "string", "description": "A tab id from windows or tabs.list" } }, "required": ["tab"], "additionalProperties": false })
    },
    method! {
        "devtools.send", true, Later(send) wait SEND_WAIT, "{result, offscreen?}",
        "Send one DevTools command on a session from devtools.attach and answer its result. Target.setAutoAttach with flatten gives child sessions whose sessionId you pass here. Page.captureScreenshot on a tab that isn't on screen is answered from an offscreen copy of its surface (offscreen: true)",
        json!({ "type": "object", "properties": {
            "session": session_param(),
            "method": { "type": "string", "description": "A DevTools method, like Runtime.evaluate" },
            "params": { "type": "object", "description": "The method's params, as DevTools takes them" },
            "sessionId": { "type": "string", "description": "A child target's sessionId from Target.attachedToTarget, for flattened sessions" },
            "timeoutMs": { "type": "integer", "description": "Give up after this long (default 10000)", "minimum": 1, "maximum": 120000 }
        }, "required": ["session", "method"], "additionalProperties": false })
    },
    method! {
        "devtools.batch", true, Later(batch) wait SEND_WAIT, "{results: [{result} | {error}], completed, stopped, overBudget}",
        "Send up to 64 DevTools commands on one session and answer every result in order; runs one after another and stops at the first error by default, or up to 8 in parallel when parallel is true (which implies stopOnError false); results share one 1 MiB reply, and a result that doesn't fit (or that the engine refuses as too large) comes back as an over_budget error and stops the batch from sending more, though commands already running in parallel still finish",
        json!({ "type": "object", "properties": {
            "session": session_param(),
            "commands": { "type": "array", "minItems": 1, "maxItems": MAX_BATCH, "items": { "type": "object" }, "description": "[{method, params?, sessionId?}]" },
            "stopOnError": { "type": "boolean", "description": "Stop at the first command that fails (default true)" },
            "parallel": { "type": "boolean", "description": "Run up to 8 commands in parallel on this session and answer in order; implies stopOnError false (default false)" }
        }, "required": ["session", "commands"], "additionalProperties": false })
    },
    method! {
        "devtools.detach", false, Later(detach), "{closed}",
        "End a DevTools session from devtools.attach",
        json!({ "type": "object", "properties": { "session": session_param() }, "required": ["session"], "additionalProperties": false })
    },
    method! {
        "devtools.sessions", false, Now(sessions), "[{session, tab, targetId}]",
        "The DevTools sessions this connection has open",
        json!({ "type": "object", "properties": {}, "required": [], "additionalProperties": false })
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forgetting_an_early_close_counts_as_a_loss_so_its_attach_probes() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let before = losses();
        for session in 1..=CLOSED_UNSEEN_KEPT as i64 {
            route(&json!({ "session": session, "closed": "tab-closed" }));
        }
        assert_eq!(losses(), before, "64 early closes are all remembered");
        route(&json!({ "session": 1_000, "closed": "tab-closed" }));
        assert_eq!(
            losses(),
            before + 1,
            "the close pushed out of the list makes an attach still waiting probe its session"
        );
        assert!(!take_closed_unseen(1));
        assert!(take_closed_unseen(1_000));
    }

    #[test]
    fn devtools_names_and_children_are_checked_like_the_old_socket() {
        for good in ["Page.navigate", "Runtime.evaluate", "DOM.get_x", "A.b"] {
            assert!(checked_method(Some(&json!(good))).is_ok(), "{good}");
        }
        for bad in [
            "",
            "Page",
            ".x",
            "Page.",
            "1Page.x",
            "Page.navigate.x",
            "Pa ge.x",
            "Page.é",
        ] {
            assert!(checked_method(Some(&json!(bad))).is_err(), "{bad}");
        }
        assert!(checked_method(Some(&json!(7))).is_err());
        assert!(checked_child(Some(&json!("ABC123"))).is_ok());
        assert!(checked_child(Some(&json!("a-b"))).is_err());
        assert!(checked_child(Some(&json!("x".repeat(129)))).is_err());
        assert!(checked_params(Some(&json!([]))).is_err());
    }

    #[test]
    fn a_batch_names_the_first_command_it_refuses() {
        let refused = batch_commands(
            &json!({ "commands": [{ "method": "A.b" }, { "method": "A.b", "extra": 1 }] }),
        )
        .err()
        .map(|e| e.message);
        assert_eq!(
            refused.as_deref(),
            Some("commands[1] has extra, which a command doesn't take.")
        );
        let not_object = batch_commands(&json!({ "commands": [3] }))
            .err()
            .map(|e| e.message);
        assert_eq!(
            not_object.as_deref(),
            Some("commands[0] must be {method, params?, sessionId?}.")
        );
        let dropped = BatchBudget::new().admit(json!({ "result": "x".repeat(BATCH_REPLY_BYTES) }));
        assert!(dropped.to_string().len() < DROPPED_ENTRY_BYTES, "{dropped}");
        let refused = batch_entry(Err(BatchFailure::TooLarge));
        assert!(refused.to_string().len() < DROPPED_ENTRY_BYTES, "{refused}");
        let mut stopped = BatchBudget::new();
        assert_eq!(stopped.admit(refused.clone()), refused);
        assert!(stopped.exhausted);
        let mut budget = BatchBudget::new();
        let small = json!({ "result": { "ok": true } });
        assert_eq!(budget.admit(small.clone()), small);
        assert!(!budget.exhausted);
        let big = json!({ "result": "x".repeat(BATCH_REPLY_BYTES) });
        assert_eq!(budget.admit(big)["error"]["code"], "over_budget");
        assert!(budget.exhausted);
        assert_eq!(budget.admit(small.clone()), small);
        const {
            assert!(
                BATCH_REPLY_BYTES + MAX_BATCH * DROPPED_ENTRY_BYTES + BATCH_ENVELOPE_BYTES
                    <= crate::control_protocol::LINE_BYTE_LIMIT
            )
        };
        assert_eq!(batch_mode(&json!({})).ok(), Some((false, true)));
        assert_eq!(
            batch_mode(&json!({ "parallel": true })).ok(),
            Some((true, false))
        );
        assert_eq!(
            batch_mode(&json!({ "parallel": true, "stopOnError": false })).ok(),
            Some((true, false))
        );
        assert_eq!(
            batch_mode(&json!({ "parallel": true, "stopOnError": true }))
                .err()
                .map(|e| e.code),
            Some("bad_request")
        );
        let cmd = Command {
            method: "Page.captureScreenshot".into(),
            params: None,
            session_id: None,
        };
        let args = send_args(7, 42, &cmd, Some(&json!(1.0)));
        assert_eq!(args["timeoutMs"], json!(1));
        assert!(args["timeoutMs"].is_i64());
    }

    #[test]
    fn another_connections_session_is_not_found() {
        with_sessions(|s| {
            s.insert(
                7_000_001,
                Owned {
                    connection: 41,
                    tab: "t".into(),
                    target_id: "x".into(),
                    profile: String::new(),
                },
            )
        });
        assert!(owned_session(41, 7_000_001).is_ok());
        assert_eq!(
            owned_session(42, 7_000_001).err().map(|e| e.code),
            Some("no_window")
        );
        with_sessions(|s| s.remove(&7_000_001));
    }
}
