use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use ardia_state::TabId;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::devtools_inspect::{Inspection, SESSION_ENDED};
use super::kit::{bad, failed, or_done, refused};
use super::source_maps::{Resolver, generated_position_for, is_data_url, safe_whole, text};
use super::table::{Done, SocketMethod, method};
use super::targets::{STOPPED, Serving, tab_of, timer};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const MAX_EXPRESSION: usize = 2000;
pub const MAX_LOGPOINTS_PER_CONNECTION: usize = 50;
const SCRIPTS_SETTLE: Duration = Duration::from_millis(250);
const MAX_HELD_SCRIPTS: usize = 20_000;
const MAX_HELD_MAP_BYTES: usize = 32 * 1024 * 1024;
const MAX_HELD_FRAMES: usize = 1_000;
const OPENING_WAIT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
struct Script {
    url: String,
    source_map_url: Option<String>,
    frame_id: Option<String>,
    context_id: Option<f64>,
    start_line: i64,
    start_column: i64,
}

#[derive(Default)]
pub struct ScriptBook {
    scripts: Vec<(String, Script)>,
    frames: HashSet<String>,
    frame_contexts: HashMap<String, f64>,
    map_bytes: usize,
}

static RETAINED_MAP_BYTES: AtomicUsize = AtomicUsize::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq)]
struct Logpoint {
    id: String,
    tab: String,
    breakpoint_id: String,
    url: String,
    line: i64,
    column: Option<i64>,
    original: Option<(String, i64, Option<i64>)>,
}

impl Logpoint {
    fn public(&self) -> Value {
        json!({
            "id": self.id,
            "tab": self.tab,
            "url": self.url,
            "line": self.line,
            "column": self.column,
            "original": self.original.as_ref().map(|(source, line, column)| json!({ "source": source, "line": line, "column": column })),
            "label": format!("[ardia logpoint {}]", self.id),
        })
    }
}

struct Held {
    inspection: Inspection,
    book: Mutex<ScriptBook>,
    logpoints: Mutex<Vec<Logpoint>>,
    pending: AtomicUsize,
}

type Key = (u64, String);

thread_local! {
    static HELD: RefCell<HashMap<Key, Rc<Held>>> = RefCell::new(HashMap::new());
    static OPENING: RefCell<HashSet<Key>> = RefCell::new(HashSet::new());
    static RESERVED: RefCell<HashMap<u64, usize>> = RefCell::new(HashMap::new());
}

fn with_held<R>(run: impl FnOnce(&mut HashMap<Key, Rc<Held>>) -> R) -> R {
    HELD.with(|held| run(&mut held.borrow_mut()))
}

fn with_reserved<R>(run: impl FnOnce(&mut HashMap<u64, usize>) -> R) -> R {
    RESERVED.with(|reserved| run(&mut reserved.borrow_mut()))
}

pub fn checked_expression(value: &str, what: &str) -> Result<String, ControlError> {
    if value.trim().is_empty() {
        return Err(bad(format!("{what} can't be empty.")));
    }
    if value.encode_utf16().count() > MAX_EXPRESSION {
        return Err(bad(format!(
            "{what} is longer than {MAX_EXPRESSION} characters."
        )));
    }
    if value.contains('\0') {
        return Err(bad(format!("{what} can't contain a NUL character.")));
    }
    Ok(value.to_owned())
}

pub fn logpoint_condition(id: &str, expression: &str, condition: Option<&str>) -> String {
    let label = serde_json::to_string(&format!("[ardia logpoint {id}]")).unwrap_or_default();
    let guard = match condition {
        None => "true".to_owned(),
        Some(c) => format!("eval({})", serde_json::to_string(c).unwrap_or_default()),
    };
    let expression = serde_json::to_string(expression).unwrap_or_default();
    format!(
        "(() => {{ try {{ if ({guard}) console.log({label}, eval({expression})); }} catch (e) {{ try {{ console.log({label}, \"logpoint error: \" + String(e)); }} catch (_) {{}} }} return false; }})()"
    )
}

impl ScriptBook {
    fn forget(&mut self, id: &str) {
        if let Some(at) = self.scripts.iter().position(|(known, _)| known == id) {
            let (_, script) = self.scripts.remove(at);
            let bytes = script.source_map_url.map_or(0, |u| u.len());
            self.map_bytes -= bytes;
            RETAINED_MAP_BYTES.fetch_sub(bytes, Ordering::AcqRel);
        }
    }

    fn discard(&mut self) {
        RETAINED_MAP_BYTES.fetch_sub(self.map_bytes, Ordering::AcqRel);
        self.map_bytes = 0;
        self.scripts.clear();
        self.frames.clear();
        self.frame_contexts.clear();
    }

    pub fn record(&mut self, params: &Value) {
        let (Some(id), Some(url)) = (
            text(params.get("scriptId"), 256).filter(|s| !s.is_empty()),
            text(params.get("url"), 2048).filter(|s| !s.is_empty()),
        ) else {
            return;
        };
        let aux = params
            .get("executionContextAuxData")
            .filter(|a| a.is_object());
        let frame_id = text(aux.and_then(|a| a.get("frameId")), 256);
        let context_id = params.get("executionContextId").and_then(Value::as_f64);
        let fresh_context = match (&frame_id, context_id) {
            (Some(frame), Some(context)) => {
                aux.and_then(|a| a.get("isDefault")) == Some(&Value::Bool(true))
                    && self.frame_contexts.get(frame) != Some(&context)
            }
            _ => false,
        };
        if fresh_context {
            let stale: Vec<String> = self
                .scripts
                .iter()
                .filter(|(_, s)| s.frame_id == frame_id && s.context_id != context_id)
                .map(|(id, _)| id.clone())
                .collect();
            for id in stale {
                self.forget(&id);
            }
        }
        self.forget(&id);
        if self.scripts.len() >= MAX_HELD_SCRIPTS {
            return;
        }
        if let Some(frame) = &frame_id
            && !self.frames.contains(frame)
        {
            if self.frames.len() >= MAX_HELD_FRAMES {
                return;
            }
            self.frames.insert(frame.clone());
        }
        if fresh_context && let (Some(frame), Some(context)) = (&frame_id, context_id) {
            self.frame_contexts.insert(frame.clone(), context);
        }
        let offered = params
            .get("sourceMapURL")
            .and_then(Value::as_str)
            .filter(|u| is_data_url(u));
        let kept = offered
            .filter(|u| RETAINED_MAP_BYTES.load(Ordering::Acquire) + u.len() <= MAX_HELD_MAP_BYTES);
        let bytes = kept.map_or(0, str::len);
        self.map_bytes += bytes;
        RETAINED_MAP_BYTES.fetch_add(bytes, Ordering::AcqRel);
        self.scripts.push((
            id,
            Script {
                url,
                source_map_url: kept.map(str::to_owned),
                frame_id,
                context_id,
                start_line: safe_whole(params.get("startLine")).unwrap_or(0),
                start_column: safe_whole(params.get("startColumn")).unwrap_or(0),
            },
        ));
    }
}

struct Target {
    url: String,
    line: i64,
    column: Option<i64>,
    script_id: Option<String>,
    original: Option<(String, i64, Option<i64>)>,
}

fn locate(book: &ScriptBook, url: &str, line: i64, column: Option<i64>) -> Option<Target> {
    if book.scripts.iter().any(|(_, s)| s.url == url) {
        return Some(Target {
            url: url.to_owned(),
            line,
            column,
            script_id: None,
            original: None,
        });
    }
    let mut resolver = Resolver::default();
    for (id, script) in book.scripts.iter().rev() {
        let Some(map_url) = &script.source_map_url else {
            continue;
        };
        let Some(map) = resolver.map_for(&format!("script:{id}"), Some(map_url)) else {
            continue;
        };
        if let Some((gen_line, gen_column)) = generated_position_for(&map, url, line, column) {
            return Some(Target {
                url: script.url.clone(),
                line: gen_line + script.start_line + 1,
                column: Some(
                    gen_column
                        + if gen_line == 0 {
                            script.start_column
                        } else {
                            0
                        }
                        + 1,
                ),
                script_id: Some(id.clone()),
                original: Some((url.to_owned(), line, column)),
            });
        }
    }
    None
}

fn absorb(held: &Held) -> Result<(), ControlError> {
    let events = held.inspection.events()?;
    let mut book = held.book.lock();
    for (method, params) in events {
        if method == "Debugger.scriptParsed" {
            book.record(&params);
        }
    }
    Ok(())
}

fn release(key: &Key, only: &Rc<Held>) {
    with_held(|held| {
        if held.get(key).is_some_and(|h| Rc::ptr_eq(h, only)) {
            held.remove(key);
        }
    });
    only.book.lock().discard();
    only.inspection.close();
}

async fn held_for(
    c: &AppCoordinator,
    connection: u64,
    tab: &TabId,
) -> Result<Rc<Held>, ControlError> {
    let key: Key = (connection, tab.to_string());
    let waited = std::time::Instant::now();
    loop {
        let known = with_held(|held| held.get(&key).cloned());
        if let Some(known) = known {
            if !known.inspection.is_closed() {
                return Ok(known);
            }
            release(&key, &known);
        }
        let claimed = OPENING.with(|opening| opening.borrow_mut().insert(key.clone()));
        if claimed {
            break;
        }
        if waited.elapsed() > OPENING_WAIT {
            return Err(failed("The tab didn't open an inspection session in time."));
        }
        let _ = timer(Duration::from_millis(25)).await;
    }
    let opened = async {
        let inspection = Inspection::open(c, tab).await?;
        let held = Rc::new(Held {
            inspection,
            book: Mutex::new(ScriptBook::default()),
            logpoints: Mutex::new(Vec::new()),
            pending: AtomicUsize::new(0),
        });
        let prepared = async {
            held.inspection
                .send("Debugger.enable", json!({ "maxScriptsCacheSize": 0 }))
                .await?;
            let _ = timer(SCRIPTS_SETTLE).await;
            absorb(&held)
        }
        .await;
        if let Err(problem) = prepared {
            held.book.lock().discard();
            held.inspection.close();
            return Err(problem);
        }
        with_held(|map| map.insert(key.clone(), held.clone()));
        Ok(held)
    }
    .await;
    OPENING.with(|opening| opening.borrow_mut().remove(&key));
    opened
}

fn held_count(connection: u64) -> usize {
    with_held(|held| {
        held.iter()
            .filter(|((c, _), _)| *c == connection)
            .map(|(_, h)| h.logpoints.lock().len())
            .sum()
    })
}

struct Request {
    connection: u64,
    tab: TabId,
    url: String,
    line: i64,
    column: Option<i64>,
    expression: String,
    condition: Option<String>,
}

async fn set_logpoint(
    c: &AppCoordinator,
    request: Request,
    serving: &Serving,
) -> Result<Value, ControlError> {
    let expression = checked_expression(&request.expression, "expression")?;
    let condition = match &request.condition {
        Some(found) => Some(checked_expression(found, "condition")?),
        None => None,
    };
    let reserved = with_reserved(|r| r.get(&request.connection).copied().unwrap_or(0));
    if held_count(request.connection) + reserved >= MAX_LOGPOINTS_PER_CONNECTION {
        return Err(refused(format!(
            "A connection can hold at most {MAX_LOGPOINTS_PER_CONNECTION} logpoints; clear some first."
        )));
    }
    with_reserved(|r| *r.entry(request.connection).or_default() += 1);
    let key: Key = (request.connection, request.tab.to_string());
    let held = held_for(c, request.connection, &request.tab).await;
    let outcome = match &held {
        Err(problem) => Err(problem.clone()),
        Ok(held) => {
            held.pending.fetch_add(1, Ordering::AcqRel);
            let placed = place(held, &request, &expression, condition.as_deref(), serving).await;
            if placed.is_err() && !serving.serving() {
                release(&key, held);
            }
            held.pending.fetch_sub(1, Ordering::AcqRel);
            placed
        }
    };
    with_reserved(|r| {
        if let Some(left) = r.get_mut(&request.connection) {
            *left = left.saturating_sub(1);
            if *left == 0 {
                r.remove(&request.connection);
            }
        }
    });
    if let Ok(held) = &held
        && held.logpoints.lock().is_empty()
        && held.pending.load(Ordering::Acquire) == 0
    {
        release(&key, held);
    }
    outcome
}

async fn place(
    held: &Held,
    request: &Request,
    expression: &str,
    condition: Option<&str>,
    serving: &Serving,
) -> Result<Value, ControlError> {
    if !serving.serving() {
        return Err(failed(STOPPED));
    }
    absorb(held)?;
    let found = locate(
        &held.book.lock(),
        &request.url,
        request.line,
        request.column,
    );
    let matched_script = found.is_some();
    let target = found.unwrap_or(Target {
        url: request.url.clone(),
        line: request.line,
        column: request.column,
        script_id: None,
        original: None,
    });
    let id = format!("lp{}", NEXT_ID.fetch_add(1, Ordering::AcqRel) + 1);
    let code = logpoint_condition(&id, expression, condition);
    let reply = match &target.script_id {
        Some(script) => {
            let mut location = json!({ "scriptId": script, "lineNumber": target.line - 1 });
            if let Some(column) = target.column {
                location["columnNumber"] = json!(column - 1);
            }
            held.inspection
                .send(
                    "Debugger.setBreakpoint",
                    json!({ "location": location, "condition": code }),
                )
                .await?
        }
        None => {
            let mut params =
                json!({ "url": target.url, "lineNumber": target.line - 1, "condition": code });
            if let Some(column) = target.column {
                params["columnNumber"] = json!(column - 1);
            }
            held.inspection
                .send("Debugger.setBreakpointByUrl", params)
                .await?
        }
    };
    let Some(breakpoint_id) = text(reply.get("breakpointId"), 1024).filter(|b| !b.is_empty())
    else {
        return Err(failed("The tab didn't accept the logpoint."));
    };
    let logpoint = Logpoint {
        id,
        tab: request.tab.to_string(),
        breakpoint_id,
        url: target.url,
        line: target.line,
        column: target.column,
        original: target.original,
    };
    if held.inspection.is_closed() {
        return Err(failed(SESSION_ENDED));
    }
    held.logpoints.lock().push(logpoint.clone());
    if !serving.serving() {
        return Err(failed(STOPPED));
    }
    let locations = if reply.get("actualLocation").is_some_and(Value::is_object) {
        1
    } else {
        reply
            .get("locations")
            .and_then(Value::as_array)
            .map_or(0, |l| l.iter().filter(|v| v.is_object()).count())
    };
    let mut answer = logpoint.public();
    answer["bound"] = json!(locations > 0);
    answer["pending"] = json!(locations == 0);
    answer["matchedScript"] = json!(matched_script);
    Ok(answer)
}

fn logpoint(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let consent = ardia_telemetry::counts::consent_in_scope();
    let state = c.store().snapshot();
    let tab = or_done!(tab_of(&state, params.get("tab")), done);
    let (Some(engine), Some(target)) = (c.engine(), super::tab_engine::engine_tab(c, &tab)) else {
        return done(Err(failed(
            "This Ardia can't open a DevTools inspection session on a tab yet.",
        )));
    };
    let serving = Serving::new(c, connection, "devtools.logpoint");
    let owns = engine.call_service(
        "ac_cli_owns_tab",
        &target.profile,
        &json!({ "tab": target.chrome_tab }).to_string(),
    );
    let weak = c.weak();
    c.spawn(async move {
        let owned = owns
            .await
            .ok()
            .and_then(|r| r.get("owned").and_then(Value::as_bool))
            .unwrap_or(false);
        if !owned {
            ardia_telemetry::counts::add_for(consent.as_ref(), "cli_devtools_logpoints_refused", 1);
            return done(Err(refused(
                "Logpoints go only on a tab the ardia command opened.",
            )));
        }
        if let Err(problem) = serving.still() {
            return done(Err(problem));
        }
        let url = params
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if url.is_empty() || url.encode_utf16().count() > 2048 || url.contains('\0') {
            return done(Err(bad(
                "url must be a script address or a source path of at most 2048 characters.",
            )));
        }
        let Some(coordinator) = weak.upgrade() else {
            return done(Err(failed(STOPPED)));
        };
        let request = Request {
            connection,
            tab,
            url,
            line: params.get("line").and_then(Value::as_i64).unwrap_or(1),
            column: params.get("column").and_then(Value::as_i64),
            expression: params
                .get("expression")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            condition: params
                .get("condition")
                .and_then(Value::as_str)
                .map(str::to_owned),
        };
        let answer = set_logpoint(&coordinator, request, &serving).await;
        if answer.is_ok() {
            ardia_telemetry::counts::add_for(consent.as_ref(), "cli_devtools_logpoints_set", 1);
        }
        done(answer)
    });
}

fn list(_: &AppCoordinator, connection: u64, _: &Value) -> Result<Value, ControlError> {
    let mut rows: Vec<Value> = with_held(|held| {
        held.iter()
            .filter(|((c, _), _)| *c == connection)
            .flat_map(|(_, h)| {
                h.logpoints
                    .lock()
                    .iter()
                    .map(Logpoint::public)
                    .collect::<Vec<_>>()
            })
            .collect()
    });
    rows.sort_by_key(|r| {
        r["id"]
            .as_str()
            .and_then(|id| id.strip_prefix("lp"))
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0)
    });
    Ok(Value::Array(rows))
}

fn clear(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let wanted = params.get("id").and_then(Value::as_str).map(str::to_owned);
    let entries: Vec<(Key, Rc<Held>)> = with_held(|held| {
        held.iter()
            .filter(|((owner, _), _)| *owner == connection)
            .map(|(k, h)| (k.clone(), h.clone()))
            .collect()
    });
    c.spawn(async move {
        let mut cleared = 0;
        for (key, entry) in entries {
            let matching: Vec<Logpoint> = entry
                .logpoints
                .lock()
                .iter()
                .filter(|lp| wanted.as_ref().is_none_or(|id| *id == lp.id))
                .cloned()
                .collect();
            for logpoint in matching {
                if !entry.inspection.is_closed()
                    && let Err(problem) = entry
                        .inspection
                        .send(
                            "Debugger.removeBreakpoint",
                            json!({ "breakpointId": logpoint.breakpoint_id }),
                        )
                        .await
                {
                    return done(Err(problem));
                }
                entry.logpoints.lock().retain(|lp| lp.id != logpoint.id);
                cleared += 1;
            }
            if entry.logpoints.lock().is_empty() && entry.pending.load(Ordering::Acquire) == 0 {
                release(&key, &entry);
            }
        }
        if let Some(id) = wanted.filter(|_| cleared == 0) {
            return done(Err(bad(format!(
                "There's no logpoint {id} on this connection."
            ))));
        }
        done(Ok(json!({ "cleared": cleared })))
    });
}

pub fn inspection_ended(session: i64) {
    let entries: Vec<(Key, Rc<Held>)> = with_held(|held| {
        held.iter()
            .filter(|(_, h)| h.inspection.session() == session)
            .map(|(k, h)| (k.clone(), h.clone()))
            .collect()
    });
    let ended: usize = entries.iter().map(|(_, h)| h.logpoints.lock().len()).sum();
    for (key, entry) in entries {
        release(&key, &entry);
    }
    if ended > 0 {
        let consent = ardia_telemetry::counts::consent_in_scope();
        ardia_telemetry::counts::add_for(
            consent.as_ref(),
            "cli_devtools_logpoints_ended",
            ended as u64,
        );
    }
}

pub fn drop_for(connection: u64) {
    let entries: Vec<(Key, Rc<Held>)> = with_held(|held| {
        held.iter()
            .filter(|((owner, _), _)| *owner == connection)
            .map(|(k, h)| (k.clone(), h.clone()))
            .collect()
    });
    for (key, entry) in entries {
        release(&key, &entry);
    }
}

fn line(description: &str) -> Value {
    json!({ "type": "integer", "description": description, "minimum": 1, "maximum": 10_000_000 })
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "devtools.logpoint", true, Later(logpoint) wait Some(Duration::from_secs(40)), "{id, tab, url, line, column, original, label, bound, pending, matchedScript}",
        "Log an expression each time a line runs, without pausing the page, on a tab the command opened. url is the script's address or an original source path its source map names; the line is mapped through the map. Its console line starts with the answer's label. expression and condition run as the page's own JavaScript where the line runs, with the page's privileges, so they can change page state; keep them to reads. Logpoints end when this connection closes or the tab's inspection session ends",
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "A tab id from windows or tabs.list" },
            "url": { "type": "string", "description": "The script address, or an original source path like src/app.ts" },
            "line": line("Line number, from 1"),
            "column": line("Column number, from 1"),
            "expression": { "type": "string", "description": format!("What to log, a JavaScript expression evaluated where the line runs (at most {MAX_EXPRESSION} characters)") },
            "condition": { "type": "string", "description": "Log only when this JavaScript expression is truthy" }
        }, "required": ["tab", "url", "line", "expression"], "additionalProperties": false })
    },
    method! {
        "devtools.logpoints", false, Now(list), "[{id, tab, url, line, column, original, label}]",
        "The logpoints this connection holds",
        json!({ "type": "object", "properties": {}, "required": [], "additionalProperties": false })
    },
    method! {
        "devtools.clearLogpoint", true, Later(clear) wait Some(Duration::from_secs(30)), "{cleared}",
        "Remove one of this connection's logpoints, or all of them when id is left out",
        json!({ "type": "object", "properties": {
            "id": { "type": "string", "description": "A logpoint id from devtools.logpoint" }
        }, "required": [], "additionalProperties": false })
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logpoint_condition_logs_and_never_pauses() {
        assert_eq!(
            logpoint_condition("lp1", "a.b", None),
            r#"(() => { try { if (true) console.log("[ardia logpoint lp1]", eval("a.b")); } catch (e) { try { console.log("[ardia logpoint lp1]", "logpoint error: " + String(e)); } catch (_) {} } return false; })()"#
        );
        assert!(
            logpoint_condition("lp2", "x", Some("y > \"1\"")).contains(r#"if (eval("y > \"1\""))"#)
        );
        assert_eq!(
            checked_expression("  ", "expression")
                .err()
                .map(|e| e.message)
                .as_deref(),
            Some("expression can't be empty.")
        );
        assert!(checked_expression(&"x".repeat(2001), "condition").is_err());
        assert!(checked_expression("a\0", "expression").is_err());
    }

    #[test]
    fn scripts_are_found_by_address_or_through_their_inline_map() {
        let map = json!({ "version": 3, "sources": ["src/app.ts"], "names": [], "mappings": "AAAA;AACA,IAAI" });
        let data = format!(
            "data:application/json;base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, map.to_string())
        );
        let mut book = ScriptBook::default();
        book.record(&json!({ "scriptId": "7", "url": "https://x.test/app.js", "sourceMapURL": data, "startLine": 2, "startColumn": 0 }));
        book.record(&json!({ "scriptId": "", "url": "https://x.test/ignored.js" }));
        let direct = locate(&book, "https://x.test/app.js", 3, None).expect("by address");
        assert_eq!((direct.line, direct.script_id), (3, None));
        let mapped = locate(&book, "src/app.ts", 2, None).expect("through the map");
        assert_eq!(mapped.url, "https://x.test/app.js");
        assert_eq!(mapped.line, 4);
        assert_eq!(mapped.script_id.as_deref(), Some("7"));
        assert!(locate(&book, "src/none.ts", 1, None).is_none());
        book.discard();
    }
}
