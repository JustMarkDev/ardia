use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

use ardia_state::actions::Topics;
use ardia_state::{BrowserState, Interest, TabId, WindowId};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::control_methods::{eligible_kind, eligible_tab, shown_page};
use crate::control_scope::{ControlScope, PerScope};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const EVENTS: &[&str] = &[
    "window.opened",
    "window.closed",
    "window.focused",
    "tab.opened",
    "tab.closed",
    "tab.activated",
    "tab.navigated",
    "settings.changed",
    "app.launched",
    "app.quitting",
    "app.activated",
    "app.deactivated",
    "tab.idle",
    "tab.resumed",
    "media.started",
    "media.stopped",
    "tab.crashed",
    "notification.shown",
    "peek.opened",
    "peek.closed",
    "littleArdia.opened",
    "split.created",
    "split.closed",
    "pin.added",
    "pin.removed",
    "tab.moved",
    "profile.switched",
    "system.sleep",
    "system.wake",
    "user.idle",
    "user.active",
    "page.error",
    "bookmarks.changed",
    "history.removed",
    "download.changed",
    "profile.changed",
    "permission.prompted",
    "password.prompted",
    "menu.opened",
    "challenge.shown",
    "challenge.cleared",
];

const NAMED_ONLY: &[&str] = &[
    "notification.shown",
    "password.prompted",
    "app.activated",
    "app.deactivated",
    "system.sleep",
    "system.wake",
    "user.idle",
    "user.active",
    "challenge.shown",
    "challenge.cleared",
];

const MIN_IDLE_SECONDS: i64 = 60;
const MAX_IDLE_SECONDS: i64 = 7 * 86_400;
const MAX_THRESHOLDS: usize = 8;
const MAX_SERVED_HOOKS: usize = 100;
const LAUNCH_REPLAY: Duration = Duration::from_secs(120);
const IDLE_SCAN: Duration = Duration::from_secs(30);
const QUEUE: usize = 1024;
const LINE_BYTE_LIMIT: usize = 1024 * 1024;
const DROPPED_MARKER_ROOM: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Subscription {
    pub events: BTreeSet<&'static str>,
    pub full_urls: bool,
    pub tab_idle: BTreeSet<i64>,
    pub user_idle: BTreeSet<i64>,
    pub hooks: Option<usize>,
}

fn thresholds(value: Option<&Value>) -> Option<BTreeSet<i64>> {
    let Some(value) = value else {
        return Some(BTreeSet::new());
    };
    let list = value.as_array()?;
    if list.len() > MAX_THRESHOLDS {
        return None;
    }
    list.iter()
        .map(|v| {
            let n = v.as_f64()?;
            (n.fract() == 0.0 && (MIN_IDLE_SECONDS as f64..=MAX_IDLE_SECONDS as f64).contains(&n))
                .then_some(n as i64)
        })
        .collect()
}

pub fn parse_subscription(params: &Value) -> Result<Subscription, ControlError> {
    let bad = |message: String| ControlError::new("bad_request", message);
    if let Some(fields) = params.as_object()
        && let Some(key) = fields
            .keys()
            .find(|k| !matches!(k.as_str(), "events" | "fullUrls" | "idle" | "hooks"))
    {
        return Err(bad(format!(
            "subscribe: This method takes no {key} (it takes events, fullUrls, idle, hooks)."
        )));
    }
    let names: Vec<&str> = match params.get("events").and_then(Value::as_array) {
        Some(list) if list.iter().all(Value::is_string) => {
            list.iter().filter_map(Value::as_str).collect()
        }
        _ => {
            return Err(bad(
                "subscribe needs events: a list of event names, or [\"*\"].".into(),
            ));
        }
    };
    let unknown: Vec<&str> = names
        .iter()
        .filter(|n| **n != "*" && !EVENTS.contains(n))
        .copied()
        .collect();
    if !unknown.is_empty() {
        return Err(bad(format!(
            "Unknown events: {}. Events: {}.",
            unknown.join(", "),
            EVENTS.join(", ")
        )));
    }
    let mut events: BTreeSet<&'static str> = BTreeSet::new();
    if names.contains(&"*") {
        events.extend(EVENTS.iter().filter(|n| !NAMED_ONLY.contains(n)));
    }
    events.extend(EVENTS.iter().filter(|known| names.contains(known)).copied());
    let full_urls = match params.get("fullUrls") {
        None => false,
        Some(Value::Bool(full)) => *full,
        Some(_) => return Err(bad("fullUrls must be true or false.".into())),
    };
    let idle = match params.get("idle") {
        None => None,
        Some(Value::Object(fields)) => Some(fields),
        Some(_) => {
            return Err(bad(
                "idle is {\"tab\": [seconds], \"user\": [seconds]}.".into()
            ));
        }
    };
    let tab_idle = thresholds(idle.and_then(|f| f.get("tab")));
    let user_idle = thresholds(idle.and_then(|f| f.get("user")));
    let (Some(tab_idle), Some(user_idle)) = (tab_idle, user_idle) else {
        return Err(bad(format!(
            "idle thresholds are lists of at most {MAX_THRESHOLDS} whole seconds, at least {MIN_IDLE_SECONDS}."
        )));
    };
    let hooks = match params.get("hooks") {
        None | Some(Value::Null) => None,
        Some(Value::Array(list)) if list.len() <= MAX_SERVED_HOOKS => Some(list.len()),
        Some(_) => {
            return Err(bad(format!(
                "hooks must be a list of at most {MAX_SERVED_HOOKS} hooks from hooks.json"
            )));
        }
    };
    Ok(Subscription {
        events,
        full_urls,
        tab_idle,
        user_idle,
        hooks,
    })
}

pub type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

pub type Permit = Arc<dyn Fn() -> bool + Send + Sync>;

struct Queue {
    sender: SyncSender<crate::counted::Counted<String>>,
    alive: Arc<AtomicBool>,
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

pub fn write_permitted(
    writer: &Writer,
    permit: &(dyn Fn() -> bool + Send + Sync),
    line: &str,
) -> bool {
    let mut framed = Vec::with_capacity(line.len() + 1);
    framed.extend_from_slice(line.as_bytes());
    framed.push(b'\n');
    let mut stream = writer.lock();
    if !permit() {
        ardia_telemetry::counts::count("cli_socket_lines_withheld");
        return false;
    }
    stream
        .write_all(&framed)
        .and_then(|()| stream.flush())
        .is_ok()
}

struct Commit {
    url: String,
    documents: Option<i32>,
}

struct IdleRecord {
    since: i64,
    profile: ardia_state::ProfileId,
    created_at: i64,
    restored_at: Option<i64>,
}

struct EventSnapshot {
    tabs: Arc<ardia_state::state::TabMap>,
    windows: Arc<ardia_state::state::WindowMap>,
    window_order: Arc<Vec<WindowId>>,
    focus_order: Arc<Vec<WindowId>>,
    splits: Arc<ardia_state::state::SplitMap>,
    profiles: Arc<ardia_state::state::ProfileMap>,
    profile_order: Arc<Vec<ardia_state::ProfileId>>,
    settings: Arc<ardia_state::settings::Settings>,
    downloads: Arc<ardia_state::downloads::DownloadList>,
    bookmarks: Option<Arc<bookmarks::Baseline>>,
}

impl EventSnapshot {
    fn capture(state: &BrowserState, bookmarks: Option<Arc<bookmarks::Baseline>>) -> Self {
        Self {
            tabs: Arc::clone(&state.tabs),
            windows: Arc::clone(&state.windows),
            window_order: Arc::clone(&state.window_order),
            focus_order: Arc::clone(&state.focus_order),
            splits: Arc::clone(&state.splits),
            profiles: Arc::clone(&state.profiles),
            profile_order: Arc::clone(&state.profile_order),
            settings: Arc::clone(&state.settings),
            downloads: Arc::clone(&state.downloads),
            bookmarks,
        }
    }

    fn view(&self) -> BrowserState {
        static EMPTY: std::sync::LazyLock<BrowserState> =
            std::sync::LazyLock::new(BrowserState::default);
        let mut state = EMPTY.clone();
        state.tabs = Arc::clone(&self.tabs);
        state.windows = Arc::clone(&self.windows);
        state.window_order = Arc::clone(&self.window_order);
        state.focus_order = Arc::clone(&self.focus_order);
        state.splits = Arc::clone(&self.splits);
        state.profiles = Arc::clone(&self.profiles);
        state.profile_order = Arc::clone(&self.profile_order);
        state.settings = Arc::clone(&self.settings);
        state.downloads = Arc::clone(&self.downloads);
        if let Some(bookmarks) = &self.bookmarks {
            state.bookmarks = bookmarks.view();
        }
        state
    }
}

#[derive(Default)]
struct Book {
    writers: HashMap<u64, (Writer, Permit)>,
    queues: HashMap<u64, Queue>,
    subs: HashMap<u64, Subscription>,
    watching: Option<ardia_state::Subscription>,
    prev: Option<EventSnapshot>,
    idle: HashMap<i64, HashMap<TabId, IdleRecord>>,
    touched: HashMap<TabId, i64>,
    commits: HashMap<TabId, Commit>,
    held_navigations: HashMap<TabId, Vec<HeldNavigation>>,
    skipped_commits: HashMap<TabId, String>,
    webkit_committed: HashSet<TabId>,
    menus: u64,
    passwords: HashMap<TabId, (ardia_engine::PasswordPrompt, String)>,
    password_serial: u64,
    permissions: HashMap<TabId, String>,
    pending_replay: HashMap<(u64, u64), Vec<(&'static str, Value)>>,
    launch: Option<(Instant, i64, Value)>,
    launch_sent: HashSet<u64>,
    idle_thread: bool,
}

static BOOK: PerScope<Book> = PerScope::new();

fn with_book<R>(run: impl FnOnce(&mut Book) -> R) -> R {
    BOOK.with(run)
}

pub fn record_launch(state: &BrowserState) {
    with_book(|book| {
        if book.launch.is_some() {
            return;
        }
        let windows: Vec<&str> = state
            .window_order
            .iter()
            .filter(|w| eligible_kind(state, w.as_str()).is_some())
            .map(WindowId::as_str)
            .collect();
        let focused = crate::menu_bridge::focused_window(state)
            .filter(|w| eligible_kind(state, w.as_str()).is_some());
        let now = ardia_state::store::now_ms();
        let id = format!(
            "{}-{:016x}",
            radix36(now as u64),
            rand_bits(now as u64 ^ u64::from(std::process::id()))
        );
        book.launch = Some((
            Instant::now(),
            now,
            json!({
                "launchId": id,
                "restored": !windows.is_empty(),
                "focusedWindowId": focused.map(|w| w.to_string()),
                "windows": windows,
            }),
        ));
    });
}

fn radix36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

fn rand_bits(seed: u64) -> u64 {
    let mut x = seed ^ 0x9e37_79b9_7f4a_7c15;
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub fn connected(connection: u64, writer: Writer) {
    connected_with(connection, writer, Arc::new(|| true));
}

pub fn connected_with(connection: u64, writer: Writer, permit: Permit) {
    with_book(|book| {
        book.writers.insert(connection, (writer, permit));
    });
}

pub fn closed(connection: u64) {
    crate::control_decide::drop_responder(connection);
    let stop = with_book(|book| {
        book.writers.remove(&connection);
        book.queues.remove(&connection);
        book.pending_replay
            .retain(|(listed, _), _| *listed != connection);
        book.launch_sent.remove(&connection);
        book.subs.remove(&connection);
        if !wants(book, "bookmarks.changed")
            && let Some(prev) = &mut book.prev
        {
            prev.bookmarks = None;
        }
        book.subs.is_empty()
    });
    refresh_user_idle();
    if stop {
        stop_watching();
    }
}

pub fn retire_connection(connection: u64) {
    let stop = with_book(|book| {
        book.queues.remove(&connection);
        book.pending_replay
            .retain(|(listed, _), _| *listed != connection);
        book.launch_sent.remove(&connection);
        book.subs.remove(&connection);
        if !wants(book, "bookmarks.changed")
            && let Some(prev) = &mut book.prev
        {
            prev.bookmarks = None;
        }
        book.subs.is_empty()
    });
    refresh_user_idle();
    if stop {
        stop_watching();
    }
}

fn user_idle_needs(book: &Book) -> BTreeSet<i64> {
    book.subs
        .values()
        .filter(|s| s.events.contains("user.idle") || s.events.contains("user.active"))
        .flat_map(|s| s.user_idle.iter().copied())
        .collect()
}

fn refresh_user_idle() {
    let needs = with_book(|book| user_idle_needs(book));
    crate::control_signals::watch_user_idle(needs);
}

const SYSTEM_SIGNALS: &[&str] = &[
    "app.activated",
    "app.deactivated",
    "system.sleep",
    "system.wake",
];

pub fn stop_all() {
    let watching = with_book(|book| {
        book.subs.clear();
        book.queues.clear();
        book.pending_replay.clear();
        book.idle.clear();
        book.prev = None;
        book.watching.take()
    });
    drop(watching);
}

fn stop_watching() {
    let watching = with_book(|book| {
        if !book.subs.is_empty() {
            return None;
        }
        book.prev = None;
        book.idle.clear();
        book.watching.take()
    });
    drop(watching);
}

fn fits(line: &str, room: usize) -> bool {
    line.len() + 1 + room <= LINE_BYTE_LIMIT
}

fn summary(data: &Value) -> Map<String, Value> {
    let mut kept = Map::new();
    if let Some(fields) = data.as_object() {
        for (k, v) in fields {
            match v {
                Value::Array(list) => {
                    kept.insert(k.clone(), json!({ "count": list.len() }));
                }
                Value::String(text) => {
                    kept.insert(k.clone(), Value::String(text.chars().take(256).collect()));
                }
                Value::Number(_) | Value::Bool(_) | Value::Null => {
                    kept.insert(k.clone(), v.clone());
                }
                Value::Object(_) => {}
            }
        }
    }
    kept
}

pub fn event_line(name: &str, time: i64, data: &Value) -> String {
    let line = json!({ "event": name, "time": time, "data": data }).to_string();
    if fits(&line, DROPPED_MARKER_ROOM) {
        return line;
    }
    let mut short = summary(data);
    short.insert("truncated".into(), json!(true));
    let line = json!({ "event": name, "time": time, "data": short }).to_string();
    if fits(&line, DROPPED_MARKER_ROOM) {
        return line;
    }
    json!({ "event": name, "time": time, "data": { "truncated": true } }).to_string()
}

fn minimized_url(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or_default().to_owned()
}

pub fn redacted(data: &Value) -> Value {
    let mut out = data.clone();
    if let Some(fields) = out.as_object_mut() {
        if let Some(Value::String(url)) = fields.get("url") {
            let short = minimized_url(url);
            fields.insert("url".into(), Value::String(short));
        }
        if let Some(Value::Array(urls)) = fields.get_mut("urls") {
            for url in urls.iter_mut() {
                if let Value::String(text) = url {
                    *text = minimized_url(text);
                }
            }
        }
    }
    out
}

fn queue_for(
    book: &mut Book,
    connection: u64,
) -> Option<SyncSender<crate::counted::Counted<String>>> {
    if let Some(queue) = book.queues.get(&connection) {
        return Some(queue.sender.clone());
    }
    let (writer, permit) = book.writers.get(&connection)?.clone();
    let (sender, receiver) = sync_channel::<crate::counted::Counted<String>>(QUEUE);
    let alive = Arc::new(AtomicBool::new(true));
    let open = alive.clone();
    let spawned = std::thread::Builder::new()
        .name("ardia-control-events".into())
        .spawn(move || {
            while let Ok(line) = receiver.recv() {
                let _counting = line.enter();
                if !open.load(Ordering::Acquire) || !write_permitted(&writer, &*permit, line.get())
                {
                    return;
                }
            }
        });
    if spawned.is_err() {
        return None;
    }
    book.queues.insert(
        connection,
        Queue {
            sender: sender.clone(),
            alive,
        },
    );
    Some(sender)
}

fn deliver_to(book: &mut Book, connection: u64, name: &'static str, data: &Value, time: i64) {
    let Some(sub) = book.subs.get(&connection) else {
        return;
    };
    if !sub.events.contains(name) {
        return;
    }
    let idle = data["idle"].as_i64();
    if matches!(name, "tab.idle" | "tab.resumed")
        && !idle.is_some_and(|t| sub.tab_idle.contains(&t))
    {
        return;
    }
    if matches!(name, "user.idle" | "user.active")
        && !idle.is_some_and(|t| sub.user_idle.contains(&t))
    {
        return;
    }
    let line = if sub.full_urls {
        event_line(name, time, data)
    } else {
        event_line(name, time, &redacted(data))
    };
    let Some(queue) = queue_for(book, connection) else {
        return;
    };
    match queue.try_send(crate::counted::Counted::new(line)) {
        Ok(()) => ardia_telemetry::counts::count("cli_events_sent"),
        Err(TrySendError::Full(_)) => ardia_telemetry::counts::count("cli_events_dropped"),
        Err(TrySendError::Disconnected(_)) => {
            book.queues.remove(&connection);
        }
    }
}

fn broadcast(book: &mut Book, events: Vec<(&'static str, Value)>) {
    if events.is_empty() {
        return;
    }
    let time = ardia_state::store::now_ms();
    let connections: Vec<u64> = book.subs.keys().copied().collect();
    for (name, data) in &events {
        for connection in &connections {
            deliver_to(book, *connection, name, data, time);
        }
    }
}

pub fn note_challenge(tab: &TabId, name: &'static str, extra: Value) {
    with_book(|book| {
        if !wants(book, name) {
            return;
        }
        let Some(state) = book.prev.as_ref().map(EventSnapshot::view) else {
            return;
        };
        if !eligible_tab(&state, tab.as_str()) {
            return;
        }
        let data = merged(tab_data(&state, tab.as_str()), extra);
        broadcast(book, vec![(name, data)]);
    });
}

pub fn emit(name: &'static str, data: Value) {
    with_book(|book| broadcast(book, vec![(name, data)]));
}

pub fn emit_in_every_scope(name: &'static str, data: Value) {
    BOOK.each(|book| broadcast(book, vec![(name, data.clone())]));
}

pub fn emit_quitting() {
    emit("app.quitting", json!({}));
}

pub fn wanted(name: &str) -> bool {
    with_book(|book| wants(book, name))
}

pub fn send_line(connection: u64, line: String) -> bool {
    with_book(|book| {
        let Some(queue) = queue_for(book, connection) else {
            return false;
        };
        match queue.try_send(crate::counted::Counted::new(line)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                ardia_telemetry::counts::count("cli_events_dropped");
                false
            }
            Err(TrySendError::Disconnected(_)) => {
                book.queues.remove(&connection);
                false
            }
        }
    })
}

fn shown_url(url: &str) -> String {
    if url.starts_with("ardia://") {
        return url.split(['?', '#']).next().unwrap_or_default().to_owned();
    }
    url.to_owned()
}

fn is_reported_url(url: &str) -> bool {
    !url.is_empty() && url != "about:blank"
}

fn navigation_data(state: &BrowserState, tab: &TabId, url: &str, same_document: bool) -> Value {
    let mut data = tab_data(state, tab.as_str());
    if state.tab(tab.as_str()).is_some() {
        data["url"] = json!(shown_url(url));
    }
    merged(data, json!({ "sameDocument": same_document }))
}

fn page_error_data(state: &BrowserState, tab: &TabId, url: &str, status: i32) -> Value {
    let Some(t) = state.tab(tab.as_str()) else {
        return json!({ "tabId": tab.as_str() });
    };
    json!({
        "windowId": t.window_id.as_str(),
        "tabId": tab.as_str(),
        "profile": t.profile_id.as_str(),
        "url": shown_url(url),
        "status": status,
    })
}

pub fn skip_commit_of(tab: &TabId, url: &str) {
    if is_reported_url(url) {
        with_book(|book| {
            book.skipped_commits.insert(tab.clone(), url.to_owned());
        });
    }
}

fn skips_commit(book: &mut Book, tab: &TabId, url: &str) -> bool {
    match book.skipped_commits.get(tab) {
        Some(skipped) if skipped == url => true,
        Some(_) => {
            book.skipped_commits.remove(tab);
            false
        }
        None => false,
    }
}

pub fn note_document_commit(
    state: &BrowserState,
    tab: &TabId,
    url: &str,
    status: Option<i32>,
    documents: Option<i32>,
) {
    note_commit_seen(state, tab, url, status, documents, None);
}

fn note_commit_seen(
    state: &BrowserState,
    tab: &TabId,
    url: &str,
    status: Option<i32>,
    documents: Option<i32>,
    title: Option<&str>,
) {
    if !is_reported_url(url) {
        return;
    }
    with_book(|book| {
        book.commits.insert(
            tab.clone(),
            Commit {
                url: url.to_owned(),
                documents,
            },
        );
        if skips_commit(book, tab, url) {
            return;
        }
        if let Some(queue) = book.held_navigations.get_mut(tab) {
            queue.retain(|entry| entry.get().0 != url);
            if queue.is_empty() {
                book.held_navigations.remove(tab);
            }
        }
        if !eligible_tab(state, tab.as_str()) {
            return;
        }
        let mut events = Vec::new();
        if let Some(status) = status.filter(|s| (400..=599).contains(s))
            && wants(book, "page.error")
        {
            events.push(("page.error", page_error_data(state, tab, url, status)));
        }
        if wants(book, "tab.navigated") {
            let mut data = navigation_data(state, tab, url, false);
            if let Some(title) = title {
                data["title"] = json!(title);
            }
            events.push(("tab.navigated", data));
        }
        broadcast(book, events);
    });
}

const SAME_DOCUMENT_HOLD: Duration = Duration::from_millis(100);

pub fn note_url_change(state: &BrowserState, tab: &TabId, url: &str, documents: Option<i32>) {
    if !is_reported_url(url) {
        return;
    }
    let held = with_book(|book| {
        let same_document = match book.commits.get(tab) {
            Some(last) if last.url == url => return false,
            Some(last) => {
                last.documents.is_none() || documents.is_none() || last.documents == documents
            }
            None => true,
        };
        if !same_document {
            return false;
        }
        book.commits.insert(
            tab.clone(),
            Commit {
                url: url.to_owned(),
                documents,
            },
        );
        if skips_commit(book, tab, url) {
            return false;
        }
        if !eligible_tab(state, tab.as_str()) || !wants(book, "tab.navigated") {
            return false;
        }
        let data = navigation_data(state, tab, url, true);
        book.held_navigations
            .entry(tab.clone())
            .or_default()
            .push(crate::counted::Counted::new((
                url.to_owned(),
                Instant::now() + SAME_DOCUMENT_HOLD,
                data,
            )));
        true
    });
    if !held {
        return;
    }
    let released = tab.clone();
    let scope = ControlScope::current();
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-control-same-document".into())
        .spawn(move || {
            let _counting = carried.enter();
            let _scope = scope.enter();
            std::thread::sleep(SAME_DOCUMENT_HOLD);
            release_held_navigations(&released);
        });
    if spawned.is_err() {
        with_book(|book| {
            if let Some(queue) = book.held_navigations.remove(tab) {
                deliver_held(book, queue);
            }
        });
    }
}

fn release_held_navigations(tab: &TabId) {
    with_book(|book| {
        let now = Instant::now();
        let Some(queue) = book.held_navigations.get_mut(tab) else {
            return;
        };
        let (due, kept): (Vec<_>, Vec<_>) = std::mem::take(queue)
            .into_iter()
            .partition(|entry| entry.get().1 <= now);
        *queue = kept;
        if queue.is_empty() {
            book.held_navigations.remove(tab);
        }
        deliver_held(book, due);
    });
}

type HeldNavigation = crate::counted::Counted<(String, Instant, Value)>;

fn deliver_held(book: &mut Book, held: Vec<HeldNavigation>) {
    for entry in held {
        entry.run(|(_, _, data)| broadcast(book, vec![("tab.navigated", data)]));
    }
}

pub fn note_webkit_commit(tab: &TabId) {
    with_book(|book| {
        book.webkit_committed.insert(tab.clone());
    });
}

pub fn note_webkit_navigation(state: &BrowserState, tab: &TabId, committed_url: &str) {
    if !is_reported_url(committed_url) {
        return;
    }
    let document = with_book(|book| book.webkit_committed.remove(tab));
    if document {
        note_document_commit(state, tab, committed_url, None, None);
    } else {
        note_url_change(state, tab, committed_url, None);
    }
}

pub fn note_crash(state: &BrowserState, tab: &TabId, reason: &str, status: i32) {
    if !eligible_tab(state, tab.as_str()) {
        return;
    }
    let reason = if reason.is_empty() { "unknown" } else { reason };
    with_book(|book| {
        if wants(book, "tab.crashed") {
            let data = merged(
                tab_data(state, tab.as_str()),
                json!({ "reason": reason, "status": status }),
            );
            broadcast(book, vec![("tab.crashed", data)]);
        }
    });
}

const NOTIFICATION_TITLE_LIMIT: usize = 200;
const NOTIFICATION_BODY_LIMIT: usize = 500;

fn cut(text: &str, limit: usize) -> String {
    if text.encode_utf16().count() <= limit {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut units = 0;
    for ch in text.chars() {
        if units + ch.len_utf16() > limit - 1 {
            break;
        }
        units += ch.len_utf16();
        out.push(ch);
    }
    out.push('…');
    out
}

pub fn note_notification_shown(
    state: &BrowserState,
    tab: &TabId,
    origin: &str,
    title: &str,
    body: &str,
) {
    if !eligible_tab(state, tab.as_str()) {
        return;
    }
    let Some(t) = state.tab(tab.as_str()) else {
        return;
    };
    let data = json!({
        "windowId": t.window_id.as_str(),
        "tabId": tab.as_str(),
        "profile": t.profile_id.as_str(),
        "origin": origin,
        "title": cut(title, NOTIFICATION_TITLE_LIMIT),
        "body": cut(body, NOTIFICATION_BODY_LIMIT),
    });
    with_book(|book| {
        if wants(book, "notification.shown") {
            broadcast(book, vec![("notification.shown", data)]);
        }
    });
}

pub fn note_page_menu(state: &BrowserState, tab: &TabId, items: usize) {
    let Some(t) = state.tab(tab.as_str()) else {
        return;
    };
    if !eligible_tab(state, tab.as_str()) || eligible_kind(state, t.window_id.as_str()).is_none() {
        return;
    }
    with_book(|book| {
        book.menus += 1;
        if !wants(book, "menu.opened") {
            return;
        }
        let data = json!({
            "id": format!("m{}", book.menus),
            "kind": "page",
            "windowId": t.window_id.as_str(),
            "tabId": tab.as_str(),
            "items": items,
        });
        broadcast(book, vec![("menu.opened", data)]);
    });
}

const CLIPPED_STRING_CHARS: usize = 32 * 1024;
const LISTED_USERNAMES: usize = 20;
const USERNAME_CHARS: usize = 256;

fn clip_units(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for ch in text.chars() {
        if units + ch.len_utf16() > limit {
            break;
        }
        units += ch.len_utf16();
        out.push(ch);
    }
    out
}

pub fn clipped_row(row: Value) -> Value {
    let Value::Object(mut fields) = row else {
        return row;
    };
    let clipped: Vec<String> = fields
        .iter()
        .filter(|(_, v)| {
            v.as_str()
                .is_some_and(|text| text.encode_utf16().count() > CLIPPED_STRING_CHARS)
        })
        .map(|(k, _)| k.clone())
        .collect();
    if clipped.is_empty() {
        return Value::Object(fields);
    }
    for key in &clipped {
        if let Some(Value::String(text)) = fields.get_mut(key) {
            *text = clip_units(text, CLIPPED_STRING_CHARS);
        }
    }
    fields.insert("clipped".into(), json!(clipped));
    Value::Object(fields)
}

pub fn username_token(prompt_id: &str, username: &str) -> String {
    let mut a: u32 = 0x811c_9dc5;
    let mut b: u32 = 0x0100_0193;
    let joined = format!("{prompt_id}\u{0}{username}");
    for ch in joined.chars() {
        let code = ch as u32;
        a = (a ^ code).wrapping_mul(0x0100_0193);
        b = (b ^ code).wrapping_mul(0x5bd1_e995);
    }
    format!("u-{a:08x}{b:08x}")
}

pub fn password_prompt_id(tab: &TabId) -> Option<String> {
    with_book(|book| book.passwords.get(tab).map(|(_, id)| id.clone()))
}

pub fn clipped_username(name: &str) -> String {
    clip_units(name, USERNAME_CHARS)
}

pub fn username_list(prompt_id: &str, usernames: &[String]) -> (Value, usize) {
    let listed: Vec<Value> = usernames
        .iter()
        .take(LISTED_USERNAMES)
        .map(|name| {
            json!({
                "id": username_token(prompt_id, name),
                "name": clip_units(name, USERNAME_CHARS),
            })
        })
        .collect();
    (Value::Array(listed), usernames.len())
}

pub fn note_prompts(state: &BrowserState, tab: &TabId, entries: &[crate::prompts::PromptEntry]) {
    use crate::prompts::PromptEntry;
    let shown_permission = entries.iter().find_map(|e| match e {
        PromptEntry::Permission {
            request_id,
            origin,
            permissions,
            ..
        } => Some((request_id.clone(), origin.clone(), permissions.clone())),
        _ => None,
    });
    let queued = entries
        .iter()
        .filter(|e| matches!(e, PromptEntry::Permission { .. }))
        .count()
        .saturating_sub(1);
    let password = entries.iter().find_map(|e| match e {
        PromptEntry::Password { prompt, .. } => Some(prompt.clone()),
        _ => None,
    });
    let window = state.tab(tab.as_str()).map(|t| t.window_id.to_string());
    let eligible = eligible_tab(state, tab.as_str());
    with_book(|book| {
        let mut events = Vec::new();
        match &shown_permission {
            Some((id, origin, permissions)) => {
                let fresh = book.permissions.get(tab) != Some(id);
                book.permissions.insert(tab.clone(), id.clone());
                if fresh && eligible && wants(book, "permission.prompted") {
                    events.push((
                        "permission.prompted",
                        clipped_row(json!({
                            "windowId": window,
                            "tabId": tab.as_str(),
                            "id": id,
                            "window": window,
                            "tab": tab.as_str(),
                            "origin": origin,
                            "permissions": permissions,
                            "queued": queued,
                        })),
                    ));
                }
            }
            None => {
                book.permissions.remove(tab);
            }
        }
        match &password {
            Some(prompt) => {
                let fresh = book
                    .passwords
                    .get(tab)
                    .is_none_or(|(known, _)| known != prompt);
                if fresh {
                    book.password_serial += 1;
                    let id = format!("pw{}", book.password_serial);
                    book.passwords
                        .insert(tab.clone(), (prompt.clone(), id.clone()));
                    if eligible && wants(book, "password.prompted") {
                        let (usernames, count) = username_list(&id, &prompt.usernames);
                        events.push((
                            "password.prompted",
                            clipped_row(json!({
                                "windowId": window,
                                "tabId": tab.as_str(),
                                "id": id,
                                "origin": prompt.origin,
                                "state": prompt.state,
                                "username": clip_units(&prompt.username, USERNAME_CHARS),
                                "usernames": usernames,
                                "usernameCount": count,
                            })),
                        ));
                    }
                }
            }
            None => {
                book.passwords.remove(tab);
            }
        }
        broadcast(book, events);
    });
}

fn wants(book: &Book, name: &str) -> bool {
    book.subs.values().any(|s| s.events.contains(name))
}

fn window_data(state: &BrowserState, window: &str) -> Value {
    json!({
        "windowId": window,
        "kind": eligible_kind(state, window),
        "profile": state.window(window).map(|w| w.profile_id.to_string()),
    })
}

fn tab_data(state: &BrowserState, tab: &str) -> Value {
    let Some(t) = state.tab(tab) else {
        return json!({ "tabId": tab });
    };
    let (url, title) = shown_page(t);
    json!({
        "windowId": t.window_id.as_str(),
        "tabId": tab,
        "profile": t.profile_id.as_str(),
        "url": url,
        "title": title,
    })
}

fn merged(base: Value, extra: Value) -> Value {
    let mut base = base;
    if let (Some(fields), Some(more)) = (base.as_object_mut(), extra.as_object()) {
        for (k, v) in more {
            fields.insert(k.clone(), v.clone());
        }
    }
    base
}

fn active_of(state: &BrowserState, window: &str) -> Option<TabId> {
    state.window(window).and_then(|w| w.active_tab().cloned())
}

fn split_tabs(view: &ardia_state::splits::SplitView) -> Vec<TabId> {
    view.tab_ids()
}

fn peek_of(state: &BrowserState, window: &WindowId) -> Option<(TabId, Option<TabId>)> {
    state
        .window(window.as_str())
        .and_then(|w| w.chrome.peek.as_ref())
        .map(|p| (p.tab_id.clone(), p.source_tab_id.clone()))
}

fn peek_data(state: &BrowserState, tab: &TabId, source: Option<&TabId>) -> Option<Value> {
    let t = state.tab(tab.as_str())?;
    if eligible_kind(state, t.window_id.as_str()).is_none() || t.profile_id.is_incognito() {
        return None;
    }
    let (url, title) = shown_page(t);
    Some(json!({
        "windowId": t.window_id.as_str(),
        "tabId": tab.as_str(),
        "profile": t.profile_id.as_str(),
        "sourceTabId": source.map(TabId::as_str),
        "url": url,
        "title": title,
    }))
}

fn download_row(d: &ardia_state::downloads::Download, change: &str) -> Value {
    json!({
        "id": d.id.as_str(),
        "change": change,
        "state": d.state,
        "paused": d.paused,
        "dangerous": d.dangerous.unwrap_or(false),
        "awaitsKeep": d.dangerous.unwrap_or(false),
        "filename": d.filename,
        "profile": ardia_state::downloads::download_engine_profile(d),
    })
}

fn same_download(
    a: &ardia_state::downloads::Download,
    b: &ardia_state::downloads::Download,
) -> bool {
    a.state == b.state
        && a.paused == b.paused
        && a.dangerous.unwrap_or(false) == b.dangerous.unwrap_or(false)
        && a.filename == b.filename
        && a.path == b.path
}

fn profile_fields(p: &ardia_state::profiles::Profile) -> Map<String, Value> {
    match serde_json::to_value(p) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

const PROFILE_KEYS: [&str; 8] = [
    "name",
    "color",
    "icon",
    "theme",
    "dataId",
    "pinnedCollapsed",
    "shareTopApps",
    "syncTabs",
];

pub fn diff(
    prev: &BrowserState,
    next: &BrowserState,
    wanted: &dyn Fn(&str) -> bool,
) -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Value)> = Vec::new();
    let mut send = |name: &'static str, data: Value| {
        if wanted(name) {
            out.push((name, data));
        }
    };
    for id in next.windows.keys() {
        if eligible_kind(next, id.as_str()).is_some() && eligible_kind(prev, id.as_str()).is_none()
        {
            send("window.opened", window_data(next, id.as_str()));
        }
    }
    for id in next.tabs.keys() {
        if eligible_tab(next, id.as_str()) && !eligible_tab(prev, id.as_str()) {
            send("tab.opened", tab_data(next, id.as_str()));
        }
    }
    for id in next.windows.keys() {
        if eligible_kind(next, id.as_str()).is_none() {
            continue;
        }
        if let Some(active) = active_of(next, id.as_str())
            && active_of(prev, id.as_str()).as_ref() != Some(&active)
            && eligible_tab(next, active.as_str())
        {
            send("tab.activated", tab_data(next, active.as_str()));
        }
    }
    let focused = crate::menu_bridge::focused_window(next);
    if let Some(focused) = &focused
        && crate::menu_bridge::focused_window(prev).as_ref() != Some(focused)
        && eligible_kind(next, focused.as_str()).is_some()
    {
        send("window.focused", window_data(next, focused.as_str()));
    }
    for (id, t) in next.tabs.iter() {
        let Some(before) = prev.tabs.get(id) else {
            continue;
        };
        if !eligible_tab(next, id.as_str()) || !eligible_tab(prev, id.as_str()) {
            continue;
        }
        if before.window_id != t.window_id {
            send(
                "tab.moved",
                merged(
                    tab_data(next, id.as_str()),
                    json!({ "fromWindowId": before.window_id.as_str() }),
                ),
            );
        }
        if before.pin.is_none()
            && let Some(pin) = &t.pin
        {
            send(
                "pin.added",
                merged(
                    tab_data(next, id.as_str()),
                    json!({ "as": if pin.is_row() { "row" } else { "tile" } }),
                ),
            );
        }
        if before.pin.is_some() && t.pin.is_none() {
            send("pin.removed", tab_data(next, id.as_str()));
        }
        if before.live.audible != t.live.audible {
            send(
                if t.live.audible {
                    "media.started"
                } else {
                    "media.stopped"
                },
                tab_data(next, id.as_str()),
            );
        }
    }
    for id in prev.tabs.keys() {
        if eligible_tab(prev, id.as_str()) && !eligible_tab(next, id.as_str()) {
            send("tab.closed", tab_data(prev, id.as_str()));
        }
    }
    for id in prev.windows.keys() {
        if eligible_kind(prev, id.as_str()).is_some() && eligible_kind(next, id.as_str()).is_none()
        {
            send("window.closed", window_data(prev, id.as_str()));
        }
    }
    for (id, w) in next.windows.iter() {
        let before = prev.windows.get(id);
        if before.is_none() && eligible_kind(next, id.as_str()) == Some("little") {
            let mut data = json!({ "windowId": id.as_str(), "profile": w.profile_id.as_str() });
            if let Some(tab) =
                active_of(next, id.as_str()).filter(|t| eligible_tab(next, t.as_str()))
            {
                data = merged(
                    tab_data(next, tab.as_str()),
                    json!({ "windowId": id.as_str(), "profile": w.profile_id.as_str() }),
                );
            }
            send("littleArdia.opened", data);
        }
        if let Some(before) = before
            && before.profile_id != w.profile_id
            && eligible_kind(next, id.as_str()).is_some()
            && eligible_kind(prev, id.as_str()).is_some()
        {
            send(
                "profile.switched",
                json!({
                    "windowId": id.as_str(),
                    "from": before.profile_id.as_str(),
                    "profile": w.profile_id.as_str(),
                    "profileName": next.profile(w.profile_id.as_str()).map(|p| p.name.clone()).unwrap_or_default(),
                }),
            );
        }
        let now_peek = peek_of(next, id);
        let was_peek = peek_of(prev, id);
        if now_peek.as_ref().map(|p| &p.0) != was_peek.as_ref().map(|p| &p.0) {
            if let Some((tab, source)) = &now_peek
                && let Some(data) = peek_data(next, tab, source.as_ref())
            {
                send("peek.opened", data);
            }
            if let Some((tab, source)) = &was_peek
                && let Some(data) = peek_data(prev, tab, source.as_ref())
            {
                send(
                    "peek.closed",
                    merged(
                        data,
                        json!({ "keptAsTab": eligible_tab(next, tab.as_str()) && next.tab(tab.as_str()).is_some_and(|t| !t.live.peek) }),
                    ),
                );
            }
        }
    }
    for (id, view) in next.splits.iter() {
        if !prev.splits.contains_key(id) && eligible_kind(next, view.window_id.as_str()).is_some() {
            let tabs: Vec<String> = split_tabs(view)
                .into_iter()
                .filter(|t| eligible_tab(next, t.as_str()))
                .map(|t| t.to_string())
                .collect();
            send(
                "split.created",
                json!({ "windowId": view.window_id.as_str(), "splitId": id.as_str(), "tabIds": tabs }),
            );
        }
    }
    for (id, view) in prev.splits.iter() {
        if !next.splits.contains_key(id) && eligible_kind(prev, view.window_id.as_str()).is_some() {
            send(
                "split.closed",
                json!({ "windowId": view.window_id.as_str(), "splitId": id.as_str() }),
            );
        }
    }
    if !Arc::ptr_eq(&prev.settings, &next.settings) {
        let before = prev.settings.to_fields();
        let after = next.settings.to_fields();
        let keys: Vec<&String> = after
            .iter()
            .filter(|(k, v)| before.get(k.as_str()) != Some(v))
            .map(|(k, _)| k)
            .collect();
        if !keys.is_empty() {
            send("settings.changed", json!({ "keys": keys }));
        }
    }
    if !Arc::ptr_eq(&prev.downloads, &next.downloads) {
        let was: HashMap<&str, &ardia_state::downloads::Download> = prev
            .downloads
            .items()
            .iter()
            .filter(|d| ardia_state::downloads::download_session(prev, d).is_none())
            .map(|d| (d.id.as_str(), d))
            .collect();
        let now: HashMap<&str, &ardia_state::downloads::Download> = next
            .downloads
            .items()
            .iter()
            .filter(|d| ardia_state::downloads::download_session(next, d).is_none())
            .map(|d| (d.id.as_str(), d))
            .collect();
        for d in next.downloads.items() {
            match (now.contains_key(d.id.as_str()), was.get(d.id.as_str())) {
                (true, None) => send("download.changed", download_row(d, "added")),
                (true, Some(before)) if !same_download(d, before) => {
                    send("download.changed", download_row(d, "updated"));
                }
                _ => {}
            }
        }
        for d in prev.downloads.items() {
            if was.contains_key(d.id.as_str()) && !now.contains_key(d.id.as_str()) {
                send("download.changed", download_row(d, "removed"));
            }
        }
    }
    if !Arc::ptr_eq(&prev.profiles, &next.profiles) {
        for (id, p) in next.profiles.iter() {
            if id.is_incognito() {
                continue;
            }
            match prev.profiles.get(id) {
                None => send(
                    "profile.changed",
                    json!({ "profile": id.as_str(), "change": "created", "name": p.name }),
                ),
                Some(before) => {
                    let (a, b) = (profile_fields(before), profile_fields(p));
                    let keys: Vec<&str> = PROFILE_KEYS
                        .iter()
                        .filter(|k| a.get(**k) != b.get(**k))
                        .copied()
                        .collect();
                    if !keys.is_empty() {
                        send(
                            "profile.changed",
                            json!({ "profile": id.as_str(), "change": "updated", "name": p.name, "keys": keys }),
                        );
                    }
                }
            }
        }
        for (id, p) in prev.profiles.iter() {
            if !id.is_incognito() && !next.profiles.contains_key(id) {
                send(
                    "profile.changed",
                    json!({ "profile": id.as_str(), "change": "removed", "name": p.name }),
                );
            }
        }
    }
    if wanted("bookmarks.changed") && !Arc::ptr_eq(&prev.bookmarks, &next.bookmarks) {
        for data in bookmark_changes(prev, next) {
            send("bookmarks.changed", data);
        }
    }
    out
}

mod bookmarks;
pub use bookmarks::bookmark_changes;

fn shown_tabs(state: &BrowserState) -> HashSet<TabId> {
    crate::menu_bridge::focused_window(state)
        .and_then(|w| active_of(state, w.as_str()))
        .into_iter()
        .collect()
}

fn idle_data(state: &BrowserState, tab: &TabId, threshold: i64) -> Value {
    merged(
        tab_data(state, tab.as_str()),
        json!({
            "pinned": state.tab(tab.as_str()).is_some_and(|t| t.pin.is_some()),
            "idle": threshold,
        }),
    )
}

fn still_idle(state: &BrowserState, tab: &TabId, record: &IdleRecord) -> bool {
    state.tab(tab.as_str()).is_some_and(|t| {
        eligible_tab(state, tab.as_str())
            && t.profile_id == record.profile
            && t.created_at == record.created_at
            && t.restored_at == record.restored_at
    })
}

fn scan_idle(
    book: &mut Book,
    state: &BrowserState,
    only: Option<&[i64]>,
    quietly: bool,
) -> Vec<(&'static str, Value)> {
    let now = ardia_state::store::now_ms();
    let shown = shown_tabs(state);
    for id in &shown {
        book.touched.insert(id.clone(), now);
    }
    let mut out = Vec::new();
    let thresholds: Vec<i64> = book.idle.keys().copied().collect();
    for threshold in thresholds {
        if only.is_some_and(|o| !o.contains(&threshold)) {
            continue;
        }
        let touched = book.touched.clone();
        let Some(tabs) = book.idle.get_mut(&threshold) else {
            continue;
        };
        tabs.retain(|id, record| {
            if !still_idle(state, id, record) {
                return false;
            }
            if shown.contains(id) {
                out.push(("tab.resumed", idle_data(state, id, threshold)));
                return false;
            }
            true
        });
        for (id, t) in state.tabs.iter() {
            if tabs.contains_key(id) || shown.contains(id) || !eligible_tab(state, id.as_str()) {
                continue;
            }
            let last = t
                .last_active_at
                .max(t.restored_at.unwrap_or(0))
                .max(touched.get(id).copied().unwrap_or(0));
            if now - last >= threshold * 1000 {
                tabs.insert(
                    id.clone(),
                    IdleRecord {
                        since: last,
                        profile: t.profile_id.clone(),
                        created_at: t.created_at,
                        restored_at: t.restored_at,
                    },
                );
                if !quietly {
                    out.push((
                        "tab.idle",
                        merged(
                            idle_data(state, id, threshold),
                            json!({ "idleSince": last }),
                        ),
                    ));
                }
            }
        }
    }
    book.touched.retain(|id, _| state.tabs.contains_key(id));
    out
}

fn idle_needs(book: &Book) -> BTreeSet<i64> {
    book.subs
        .values()
        .filter(|s| s.events.contains("tab.idle") || s.events.contains("tab.resumed"))
        .flat_map(|s| s.tab_idle.iter().copied())
        .collect()
}

fn on_update(state: &Arc<BrowserState>) {
    with_book(|book| {
        let bookmarks = wants(book, "bookmarks.changed").then(|| {
            bookmarks::Baseline::capture(
                state,
                book.prev.as_ref().and_then(|p| p.bookmarks.as_ref()),
            )
        });
        let prev = book.prev.replace(EventSnapshot::capture(state, bookmarks));
        if prev
            .as_ref()
            .is_some_and(|p| !Arc::ptr_eq(&p.tabs, &state.tabs))
        {
            book.commits.retain(|id, _| state.tabs.contains_key(id));
            book.webkit_committed
                .retain(|id| state.tabs.contains_key(id));
            book.permissions.retain(|id, _| state.tabs.contains_key(id));
            book.skipped_commits
                .retain(|id, _| state.tabs.contains_key(id));
            book.passwords.retain(|id, _| state.tabs.contains_key(id));
        }
        let mut events = match prev {
            Some(prev) => {
                let wanted = |name: &str| wants(book, name);
                diff(&prev.view(), state, &wanted)
            }
            None => Vec::new(),
        };
        if !book.idle.is_empty() {
            events.extend(scan_idle(book, state, None, false));
        }
        broadcast(book, events);
    });
}

fn start_idle_thread(coordinator: &AppCoordinator) {
    let weak = coordinator.weak();
    let started = with_book(|book| std::mem::replace(&mut book.idle_thread, true));
    if started {
        return;
    }
    let scope = ControlScope::current();
    let spawned = std::thread::Builder::new()
        .name("ardia-control-idle".into())
        .spawn(move || {
            let _scope = scope.enter();
            loop {
                std::thread::sleep(IDLE_SCAN);
                let Some(coordinator) = weak.upgrade() else {
                    break;
                };
                let state = coordinator.store().snapshot();
                drop(coordinator);
                let keep = with_book(|book| {
                    if book.idle.is_empty() {
                        book.idle_thread = false;
                        return false;
                    }
                    let events = scan_idle(book, &state, None, false);
                    broadcast(book, events);
                    true
                });
                if !keep {
                    break;
                }
            }
        });
    if spawned.is_err() {
        with_book(|book| book.idle_thread = false);
    }
}

impl AppCoordinator {
    pub(crate) fn control_subscribe(
        &self,
        connection: u64,
        params: &Value,
    ) -> Result<Value, ControlError> {
        let sub = parse_subscription(params)?;
        let loaded = self.loaded_hooks();
        let (served, revisions) =
            crate::control_decide::serve_hooks(connection, params.get("hooks"), &loaded)
                .map_err(|problem| ControlError::new("bad_request", problem))?;
        let state = self.store().snapshot();
        let hooks = sub.hooks;
        let needs_watch = with_book(|book| {
            let before = book.subs.get(&connection).cloned();
            if sub.events.is_empty() {
                book.subs.remove(&connection);
            } else {
                book.subs.insert(connection, sub.clone());
            }
            let needs = idle_needs(book);
            book.idle.retain(|t, _| needs.contains(t));
            let mut fresh: Vec<i64> = Vec::new();
            for t in &needs {
                if !book.idle.contains_key(t) {
                    book.idle.insert(*t, HashMap::new());
                    fresh.push(*t);
                }
            }
            if !fresh.is_empty() {
                scan_idle(book, &state, Some(&fresh), true);
            }
            let joining: Vec<i64> = sub
                .tab_idle
                .iter()
                .filter(|t| {
                    sub.events.contains("tab.idle")
                        && !before.as_ref().is_some_and(|b| {
                            b.events.contains("tab.idle") && b.tab_idle.contains(t)
                        })
                })
                .copied()
                .collect();
            let mut replay: Vec<(&'static str, Value)> = Vec::new();
            for t in joining {
                if let Some(tabs) = book.idle.get(&t) {
                    for (id, record) in state.tabs.keys().filter_map(|id| tabs.get_key_value(id)) {
                        if still_idle(&state, id, record) {
                            replay.push((
                                "tab.idle",
                                merged(
                                    idle_data(&state, id, t),
                                    json!({ "idleSince": record.since }),
                                ),
                            ));
                        }
                    }
                }
            }
            let abandoned = serving_abandoned();
            if sub.events.contains("app.launched")
                && !abandoned
                && !book.launch_sent.contains(&connection)
                && let Some((at, time, data)) = &book.launch
                && at.elapsed() <= LAUNCH_REPLAY
            {
                book.launch_sent.insert(connection);
                replay.push((
                    "app.launched",
                    merged(data.clone(), json!({ "__time": time })),
                ));
            }
            if !replay.is_empty() && !abandoned {
                book.pending_replay
                    .insert((connection, serving_request()), replay);
            }
            for (id, t) in state.tabs.iter() {
                if is_reported_url(&t.url) {
                    book.commits.entry(id.clone()).or_insert_with(|| Commit {
                        url: t.url.clone(),
                        documents: None,
                    });
                }
            }
            let bookmarks = wants(book, "bookmarks.changed");
            let prev = book
                .prev
                .get_or_insert_with(|| EventSnapshot::capture(&state, None));
            if bookmarks != prev.bookmarks.is_some() {
                prev.bookmarks = bookmarks.then(|| bookmarks::Baseline::capture(&state, None));
            }
            !book.subs.is_empty() && book.watching.is_none()
        });
        if needs_watch {
            let watch = self.store().subscribe(Interest::Topics(Topics::ALL), {
                let scope = ControlScope::current();
                move |update| scope.run(|| on_update(&update.state))
            });
            let extra = with_book(|book| {
                if book.watching.is_none() && !book.subs.is_empty() {
                    book.watching = Some(watch);
                    None
                } else {
                    Some(watch)
                }
            });
            drop(extra);
        } else {
            stop_watching();
        }
        if with_book(|book| !book.idle.is_empty()) {
            start_idle_thread(self);
        }
        crate::control_ops::challenge::watch(self);
        if SYSTEM_SIGNALS.iter().any(|name| sub.events.contains(name)) {
            crate::control_signals::start();
        }
        refresh_user_idle();
        if sub.events.contains("user.idle") {
            let idle: Vec<i64> = sub
                .user_idle
                .iter()
                .copied()
                .filter(|t| crate::control_signals::idle_now(*t))
                .collect();
            with_book(|book| {
                if serving_abandoned() {
                    return;
                }
                let replay = book
                    .pending_replay
                    .entry((connection, serving_request()))
                    .or_default();
                for threshold in idle {
                    replay.push(("user.idle", json!({ "idle": threshold })));
                }
            });
        }
        let mut out = json!({ "ok": true, "served": served });
        if hooks.is_some() {
            out["revisions"] = Value::Object(revisions);
        }
        Ok(out)
    }
}

const MAX_UNBOUND_TABS: usize = 64;
const MAX_UNBOUND_COMMITS: usize = 4;

pub(crate) type Seen = (ardia_engine::EngineEvent, ardia_engine::TabInfo);

pub(crate) type UnboundCommits = ardia_engine::recent::Recent<
    ardia_engine::EngineTabId,
    VecDeque<crate::counted::Counted<Seen>>,
    MAX_UNBOUND_TABS,
>;

fn stash_seen(unbound: &mut UnboundCommits, tab: ardia_engine::EngineTabId, seen: Seen) {
    let seen = crate::counted::Counted::new(seen);
    if let Some(events) = unbound.get_mut(&tab) {
        ardia_engine::recent::push_capped::<_, MAX_UNBOUND_COMMITS>(events, seen);
    } else {
        unbound.insert(tab, VecDeque::from([seen]));
    }
}

fn reported_after_pages(event: &ardia_engine::EngineEvent) -> bool {
    matches!(
        event,
        ardia_engine::EngineEvent::DocumentCommitted { .. }
            | ardia_engine::EngineEvent::UrlChanged { .. }
    )
}

impl AppCoordinator {
    fn stash_unbound(
        &self,
        tab: ardia_engine::EngineTabId,
        event: &ardia_engine::EngineEvent,
        info: ardia_engine::TabInfo,
    ) {
        let seen = (event.clone(), info);
        stash_seen(&mut self.bridge.lock().unbound_commits, tab, seen);
    }

    pub(crate) fn forget_unbound_commits(&self, tab: ardia_engine::EngineTabId) {
        self.bridge.lock().unbound_commits.remove(&tab);
    }

    pub(crate) fn note_control_event_after_pages(
        &self,
        event: &ardia_engine::EngineEvent,
        later: &mut Vec<crate::counted::Counted<ardia_engine::EngineEvent>>,
    ) {
        if reported_after_pages(event) {
            later.push(crate::counted::Counted::new(event.clone()));
        } else {
            self.note_control_event(event);
        }
    }

    pub(crate) fn report_commits(
        &self,
        later: &mut Vec<crate::counted::Counted<ardia_engine::EngineEvent>>,
    ) {
        for event in later.drain(..) {
            event.run(|event| self.note_control_event(&event));
        }
    }

    pub(crate) fn replay_unbound_commits(&self, tab: ardia_engine::EngineTabId) {
        let events = self
            .bridge
            .lock()
            .unbound_commits
            .remove(&tab)
            .unwrap_or_default();
        let Some(state_tab) = self.state_tab(tab) else {
            return;
        };
        for seen in events {
            seen.run(|(event, info)| {
                ardia_telemetry::counts::count("cli_link_commits_replayed");
                self.note_seen_event(&state_tab, &event, &info);
            });
        }
    }

    fn note_seen_event(
        &self,
        state_tab: &TabId,
        event: &ardia_engine::EngineEvent,
        info: &ardia_engine::TabInfo,
    ) {
        use ardia_engine::EngineEvent;
        match event {
            EngineEvent::DocumentCommitted { .. } => note_commit_seen(
                &self.store().snapshot(),
                state_tab,
                &info.url,
                Some(info.committed_http_status),
                Some(info.committed_document_count),
                Some(info.title.as_str()).filter(|title| !title.is_empty()),
            ),
            EngineEvent::UrlChanged { url, .. } if !info.loading => note_url_change(
                &self.store().snapshot(),
                state_tab,
                url,
                Some(info.committed_document_count),
            ),
            _ => {}
        }
    }

    pub(crate) fn note_control_event(&self, event: &ardia_engine::EngineEvent) {
        use ardia_engine::EngineEvent;
        match event {
            EngineEvent::RendererGone { tab, status, code } => {
                if self
                    .shutting_down
                    .load(std::sync::atomic::Ordering::Acquire)
                    || !wanted("tab.crashed")
                {
                    return;
                }
                if let Some(state_tab) = self.state_tab(*tab) {
                    note_crash(&self.store().snapshot(), &state_tab, status, *code);
                }
            }
            EngineEvent::DocumentCommitted { tab } => {
                if let Some(state_tab) = self.state_tab(*tab) {
                    crate::control_ops::challenge::navigated(&state_tab);
                }
                if !wanted("tab.navigated") && !wanted("page.error") {
                    return;
                }
                let Some(engine) = self.engine() else {
                    return;
                };
                let Ok(info) = engine.tab_info(*tab) else {
                    return;
                };
                let Some(state_tab) = self.state_tab(*tab) else {
                    self.stash_unbound(*tab, event, info);
                    return;
                };
                note_document_commit(
                    &self.store().snapshot(),
                    &state_tab,
                    &info.url,
                    Some(info.committed_http_status),
                    Some(info.committed_document_count),
                );
            }
            EngineEvent::UrlChanged { tab, url } => {
                if !wanted("tab.navigated") {
                    return;
                }
                let Some(engine) = self.engine() else {
                    return;
                };
                let Ok(info) = engine.tab_info(*tab) else {
                    return;
                };
                let Some(state_tab) = self.state_tab(*tab) else {
                    self.stash_unbound(*tab, event, info);
                    return;
                };
                if info.loading {
                    return;
                }
                note_url_change(
                    &self.store().snapshot(),
                    &state_tab,
                    url,
                    Some(info.committed_document_count),
                );
            }
            EngineEvent::ContextMenuShown { tab, items } => {
                if let Some(state_tab) = self.state_tab(*tab) {
                    note_page_menu(&self.store().snapshot(), &state_tab, items.len());
                }
            }
            _ => {}
        }
    }
}

type Serving = (u64, Arc<AtomicBool>);

thread_local! {
    static SERVING: std::cell::RefCell<Option<Serving>> = const { std::cell::RefCell::new(None) };
}

pub fn serving<R>(request: u64, abandoned: Arc<AtomicBool>, run: impl FnOnce() -> R) -> R {
    let outer = SERVING.with(|serving| serving.replace(Some((request, abandoned))));
    let out = run();
    SERVING.with(|serving| *serving.borrow_mut() = outer);
    out
}

fn serving_request() -> u64 {
    SERVING.with(|serving| serving.borrow().as_ref().map_or(0, |(request, _)| *request))
}

fn serving_abandoned() -> bool {
    SERVING.with(|serving| {
        serving
            .borrow()
            .as_ref()
            .is_some_and(|(_, abandoned)| abandoned.load(Ordering::Acquire))
    })
}

pub fn abandon_request(connection: u64, request: u64, abandoned: &AtomicBool) {
    with_book(|book| {
        abandoned.store(true, Ordering::Release);
        let forgotten = book.pending_replay.remove(&(connection, request));
        if forgotten.is_some_and(|replay| replay.iter().any(|(name, _)| *name == "app.launched")) {
            book.launch_sent.remove(&connection);
        }
    });
}

pub fn after_reply(connection: u64, request: u64) {
    with_book(|book| {
        book.pending_replay
            .retain(|(listed, made_for), _| *listed != connection || *made_for >= request);
        let Some(replay) = book.pending_replay.remove(&(connection, request)) else {
            return;
        };
        let now = ardia_state::store::now_ms();
        for (name, mut data) in replay {
            let time = data
                .as_object_mut()
                .and_then(|f| f.remove("__time"))
                .and_then(|t| t.as_i64())
                .unwrap_or(now);
            deliver_to(book, connection, name, &data, time);
        }
    });
}

pub fn subscribed(connection: u64) -> bool {
    with_book(|book| book.subs.contains_key(&connection))
}

#[cfg(test)]
pub(crate) mod regressions;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subscription_replay_belongs_to_the_request_that_made_it() {
        let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions::default());
        let subscribe = |request: u64, abandoned: &Arc<AtomicBool>| {
            with_book(|book| book.launch = Some((Instant::now(), 1, json!({}))));
            serving(request, abandoned.clone(), || {
                lab.app
                    .control_subscribe(41, &json!({ "events": ["app.launched"] }))
                    .expect("subscribed")
            });
        };
        let live = Arc::new(AtomicBool::new(false));
        subscribe(7, &live);
        assert!(with_book(|book| book.pending_replay.contains_key(&(41, 7))));
        after_reply(41, 8);
        assert!(
            with_book(|book| book.pending_replay.is_empty()),
            "a replay left by an earlier request was kept for the next one"
        );
        with_book(|book| book.launch_sent.remove(&41));
        let timed_out = Arc::new(AtomicBool::new(false));
        subscribe(9, &timed_out);
        abandon_request(41, 9, &timed_out);
        assert!(with_book(|book| book.pending_replay.is_empty()));
        assert!(
            !with_book(|book| book.launch_sent.contains(&41)),
            "a timed-out subscription kept app.launched from its retry"
        );
        subscribe(10, &timed_out);
        assert!(
            with_book(|book| book.pending_replay.is_empty() && !book.launch_sent.contains(&41)),
            "a subscription that ran after its timeout still queued a replay"
        );
        closed(41);
    }

    #[test]
    fn a_commit_replayed_after_its_tab_binds_counts_under_the_consent_it_was_seen_under() {
        let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
            telemetry: true,
            ..crate::race_lab::LabOptions::default()
        });
        let tab = lab.open(&format!("{}/", lab.origin("replay")));
        let engine_tab = lab.app.engine_tab(&tab).expect("an engine tab");
        lab.sharing(false);
        lab.app.stash_unbound(
            engine_tab,
            &ardia_engine::EngineEvent::DocumentCommitted { tab: engine_tab },
            ardia_engine::TabInfo::default(),
        );
        lab.sharing(true);
        let replayed = || {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get("cli_link_commits_replayed")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        let _ = replayed();
        lab.app.replay_unbound_commits(engine_tab);
        assert_eq!(replayed(), 0, "the commit was seen while sharing was off");
    }

    #[test]
    fn a_rewritten_link_never_reports_the_address_it_was_sent_from() {
        let mut book = Book::default();
        let tab = TabId::new("tab-link");
        book.skipped_commits
            .insert(tab.clone(), "https://ask.test/link".into());
        assert!(skips_commit(&mut book, &tab, "https://ask.test/link"));
        assert!(skips_commit(&mut book, &tab, "https://ask.test/link"));
        assert!(!skips_commit(
            &mut book,
            &tab,
            "https://example.com/rewritten"
        ));
        assert!(!skips_commit(&mut book, &tab, "https://ask.test/link"));
        assert!(!skips_commit(
            &mut book,
            &TabId::new("other"),
            "https://ask.test/link"
        ));
    }

    #[test]
    fn subscriptions_are_checked_like_the_old_app() {
        let err = |params: Value| parse_subscription(&params).expect_err("refused").message;
        assert_eq!(
            err(json!({})),
            "subscribe needs events: a list of event names, or [\"*\"]."
        );
        assert_eq!(
            err(json!({"events": [1]})),
            "subscribe needs events: a list of event names, or [\"*\"]."
        );
        assert!(
            err(json!({"events": ["tab.flew"]}))
                .starts_with("Unknown events: tab.flew. Events: window.opened")
        );
        assert_eq!(
            err(json!({"events": [], "fullUrls": 1})),
            "fullUrls must be true or false."
        );
        assert_eq!(
            err(json!({"events": [], "idle": []})),
            "idle is {\"tab\": [seconds], \"user\": [seconds]}."
        );
        assert_eq!(
            err(json!({"events": [], "idle": {"tab": [59]}})),
            "idle thresholds are lists of at most 8 whole seconds, at least 60."
        );
        assert_eq!(
            err(json!({"events": [], "hooks": "x"})),
            "hooks must be a list of at most 100 hooks from hooks.json"
        );
        let all = parse_subscription(&json!({"events": ["*"]})).expect("ok");
        assert!(all.events.contains("tab.opened"));
        assert!(!all.events.contains("user.idle"));
        let named =
            parse_subscription(&json!({"events": ["*", "user.idle"], "idle": {"user": [60]}}))
                .expect("ok");
        assert!(named.events.contains("user.idle"));
        assert_eq!(named.user_idle, BTreeSet::from([60]));
    }

    #[test]
    fn event_lines_are_fitted_and_urls_redacted() {
        assert_eq!(
            event_line("tab.opened", 5, &json!({"tabId": "t1"})),
            r#"{"event":"tab.opened","time":5,"data":{"tabId":"t1"}}"#
        );
        let big = "x".repeat(LINE_BYTE_LIMIT);
        let line = event_line("tab.opened", 5, &json!({"url": big, "tabs": [1, 2]}));
        assert!(line.len() < 2048);
        assert!(line.contains("\"truncated\":true"));
        assert_eq!(
            redacted(&json!({"url": "https://a.test/p?token=1#x", "urls": ["https://b.test/?q"]})),
            json!({"url": "https://a.test/p", "urls": ["https://b.test/"]})
        );
    }

    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn read_lines(buffer: &Arc<Mutex<Vec<u8>>>) -> Vec<Value> {
        String::from_utf8_lossy(&buffer.lock())
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn wait_for(
        buffer: &Arc<Mutex<Vec<u8>>>,
        app: &AppCoordinator,
        found: impl Fn(&[Value]) -> bool,
    ) -> Vec<Value> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            for _ in 0..8 {
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
            let lines = read_lines(buffer);
            if found(&lines) || Instant::now() > until {
                return lines;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn named<'a>(lines: &'a [Value], event: &str) -> Vec<&'a Value> {
        lines.iter().filter(|l| l["event"] == event).collect()
    }

    fn hooked_app(
        name: &str,
        hooks: &Value,
        connection: u64,
    ) -> (Arc<AppCoordinator>, Arc<Mutex<Vec<u8>>>, std::path::PathBuf) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::ids::IdGen;

        let data = std::env::temp_dir().join(format!("w122-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("config")).expect("config dir");
        std::fs::write(data.join("config/hooks.json"), hooks.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            data.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "w122",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(data.clone()),
                scratch: true,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        let held = Instant::now();
        app.set_clock(move || held);
        app.set_waker(|| {});
        app.start();
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer: Writer = Arc::new(Mutex::new(Box::new(Lines(buffer.clone()))));
        connected(connection, writer);
        app.control_subscribe(connection, &json!({"events": [], "hooks": hooks["hooks"]}))
            .expect("subscribed");
        (app, buffer, data)
    }

    fn opened_urls(app: &AppCoordinator) -> Vec<String> {
        let state = app.store().snapshot();
        state
            .window_order
            .iter()
            .flat_map(|w| state.windows[w].tab_ids.clone())
            .map(|t| state.tabs[&t].url.clone())
            .filter(|u| u.contains(".test/"))
            .collect()
    }

    fn little_ardia_windows(app: &AppCoordinator) -> usize {
        app.store()
            .snapshot()
            .windows
            .values()
            .filter(|w| w.kind == ardia_state::windows::WindowKind::LittleArdia)
            .count()
    }

    #[test]
    fn a_hook_route_keeps_little_ardia_to_a_single_web_link() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let hooks = json!({"hooks": [
            {"name": "Route", "on": "link.opening", "match": ["*://route.test/*"], "route": {"open": "littleArdia"}}
        ]});
        let (app, buffer, data) = hooked_app("hook-route", &hooks, 4_122_002);
        app.queue_urls(["https://route.test/one", "https://route.test/two"].map(str::to_owned));
        let _ = wait_for(&buffer, &app, |_| false);
        assert_eq!(
            little_ardia_windows(&app),
            0,
            "a batch of two routed by a hook opens as tabs"
        );
        assert_eq!(
            opened_urls(&app),
            ["https://route.test/one", "https://route.test/two"]
        );
        app.open_url("https://route.test/single");
        let _ = wait_for(&buffer, &app, |_| false);
        assert_eq!(little_ardia_windows(&app), 1);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[cfg(unix)]
    #[test]
    fn a_queued_link_still_undecided_when_the_app_stops_opens_at_the_next_launch() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let links = ["https://free.test/first", "https://ask.test/second"].map(str::to_owned);
        let folder = tempfile::tempdir().unwrap();
        let queue = folder.path().canonicalize().unwrap().join("queue");
        crate::instance::enqueue(&queue, &links).unwrap();
        let waiting = || std::fs::read_dir(&queue).unwrap().count();
        let hooks = json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        let (app, buffer, data) = hooked_app("undecided-link", &hooks, 4_122_091);
        crate::instance::deliver_queued_in(&queue, None, &app);
        let _ = wait_for(&buffer, &app, |l| {
            l.iter().any(|v| v.get("decide").is_some())
        });
        assert!(app.links_wait_on_hooks());
        assert_eq!(waiting(), 1, "an undecided link keeps its record");
        drop(app);
        let _ = std::fs::remove_dir_all(&data);

        let (app, buffer, data) = hooked_app("decided-link", &json!({"hooks": []}), 4_122_092);
        crate::instance::deliver_queued_in(&queue, None, &app);
        let _ = wait_for(&buffer, &app, |_| waiting() == 0);
        let opened = opened_urls(&app);
        for link in &links {
            assert!(opened.contains(link), "{link} never opened: {opened:?}");
        }
        assert_eq!(waiting(), 0);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_link_held_for_its_batch_still_opens_when_its_window_closed_meanwhile() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let hooks = json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        let connection = 4_122_003;
        let (app, buffer, data) = hooked_app("gone-window", &hooks, connection);
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("openLinksInLittleArdia", false),
            from_sync: false,
        })
        .expect("settings");
        let window = app.store().snapshot().window_order[0].clone();
        app.queue_urls(["https://ask.test/first", "https://free.test/second"].map(str::to_owned));
        let lines = wait_for(&buffer, &app, |l| {
            l.iter().any(|v| v.get("decide").is_some())
        });
        let decide = lines
            .iter()
            .find(|v| v.get("decide").is_some())
            .cloned()
            .expect("asked");
        app.dispatch_action(ardia_state::actions::Action::CloseWindow { window })
            .expect("closed");
        for _ in 0..8 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        crate::control_decide::answer(
            connection,
            &json!({"decide": decide["decide"], "answer": {}}),
        )
        .expect("answered");
        let _ = wait_for(&buffer, &app, |_| false);
        assert_eq!(
            opened_urls(&app),
            ["https://ask.test/first", "https://free.test/second"]
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    fn a_link_waiting_on_a_hook_stays_incognito_after_its_window_closes(
        on: &str,
        no_opinion: Value,
        connection: u64,
    ) {
        use ardia_state::actions::Action;
        use ardia_state::windows::WindowKind;
        let _scope = crate::control_scope::ControlScope::isolated();
        let hooks = json!({"hooks": [
            {"name": "Ask", "on": on, "match": ["*://private.test/*"], "run": ["/bin/cat"]}
        ]});
        let (app, buffer, data) = hooked_app(&format!("private-{on}"), &hooks, connection);
        let private = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("private window")
            .window
            .expect("window id");
        app.open_url("https://private.test/page");
        let lines = wait_for(&buffer, &app, |l| {
            l.iter().any(|v| v.get("decide").is_some())
        });
        let decide = lines
            .iter()
            .find(|v| v.get("decide").is_some())
            .cloned()
            .expect("asked");
        app.dispatch_action(Action::CloseWindow { window: private })
            .expect("closed");
        for _ in 0..8 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        crate::control_decide::answer(
            connection,
            &json!({"decide": decide["decide"], "answer": no_opinion}),
        )
        .expect("answered");
        let _ = wait_for(&buffer, &app, |_| false);
        let state = app.store().snapshot();
        let opened: Vec<_> = state
            .tabs
            .values()
            .filter(|t| t.url == "https://private.test/page")
            .collect();
        assert_eq!(opened.len(), 1, "{on}");
        let tab = opened[0];
        assert_eq!(
            state.windows[&tab.window_id].kind,
            WindowKind::Incognito,
            "{on}"
        );
        assert_eq!(
            tab.profile_id.incognito_original(),
            ardia_state::ProfileId::default_profile(),
            "{on}"
        );
        assert_eq!(little_ardia_windows(&app), 0, "{on}");
        let _ = std::fs::remove_dir_all(&data);
    }

    fn the_last_window_closing_waits_for_a_link_a_hook_still_holds(
        on: &str,
        refuse: Value,
        connections: [u64; 2],
    ) {
        use crate::coordinator::ShellEffect;
        use ardia_state::actions::Action;
        let hooks = json!({"hooks": [
            {"name": "Ask", "on": on, "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        for (opens, answer, connection) in [
            (true, Value::Null, connections[0]),
            (false, refuse, connections[1]),
        ] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let (app, buffer, data) =
                hooked_app(&format!("last-window-{on}-{opens}"), &hooks, connection);
            app.open_url("https://ask.test/page");
            let lines = wait_for(&buffer, &app, |l| {
                l.iter().any(|v| v.get("decide").is_some())
            });
            let decide = lines
                .iter()
                .find(|v| v.get("decide").is_some())
                .cloned()
                .expect("asked");
            for window in app.store().snapshot().window_order.iter().cloned() {
                app.dispatch_quietly(Action::CloseWindow { window });
            }
            assert!(app.store().snapshot().windows.is_empty());
            app.take_effects();

            app.quit_if_no_window_is_left();
            assert!(
                !app.take_effects().contains(&ShellEffect::Quit),
                "{on}: the link may still open a window"
            );

            crate::control_decide::answer(
                connection,
                &json!({"decide": decide["decide"], "answer": answer}),
            )
            .expect("answered");
            let _ = wait_for(&buffer, &app, |_| !app.links_wait_on_hooks());
            assert_eq!(
                opened_urls(&app),
                if opens {
                    vec!["https://ask.test/page"]
                } else {
                    Vec::new()
                },
                "{on}"
            );
            assert!(
                app.take_effects().contains(&ShellEffect::WindowsRanOut),
                "{on}: the held check runs again once the link is settled"
            );
            app.quit_if_no_window_is_left();
            assert_eq!(
                app.take_effects().contains(&ShellEffect::Quit),
                !opens,
                "{on}: Ardia quits only if the link opened nothing"
            );
            let _ = std::fs::remove_dir_all(&data);
        }
    }

    #[test]
    fn the_last_window_closing_waits_for_a_link_link_opening_still_holds() {
        the_last_window_closing_waits_for_a_link_a_hook_still_holds(
            "link.opening",
            json!({"drop": true}),
            [4_122_021, 4_122_022],
        );
    }

    #[test]
    fn the_last_window_closing_waits_for_a_link_tab_opening_still_holds() {
        the_last_window_closing_waits_for_a_link_a_hook_still_holds(
            "tab.opening",
            json!({"cancel": true}),
            [4_122_023, 4_122_024],
        );
    }

    #[test]
    fn a_hook_that_never_answers_or_goes_away_cannot_hold_the_quit_forever() {
        use crate::coordinator::ShellEffect;
        use ardia_state::actions::Action;
        let hooks = json!({"hooks": [
            {"name": "Gate", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]},
            {"name": "Ask", "on": "link.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        let asked = |event: &'static str| {
            move |lines: &[Value]| {
                lines
                    .iter()
                    .any(|v| v.get("decide").is_some() && v["event"] == event)
            }
        };
        for (hook_goes_away, connection) in [(false, 4_122_025), (true, 4_122_026)] {
            let _scope = crate::control_scope::ControlScope::isolated();
            let (app, buffer, data) = hooked_app(
                &format!("last-window-silent-{hook_goes_away}"),
                &hooks,
                connection,
            );
            let past_deadline = |app: &AppCoordinator| {
                let later = app.clock_now() + Duration::from_secs(1);
                app.set_clock(move || later);
            };
            app.open_url("https://ask.test/page");
            assert!(asked("tab.opening")(&wait_for(
                &buffer,
                &app,
                asked("tab.opening")
            )));
            for window in app.store().snapshot().window_order.iter().cloned() {
                app.dispatch_quietly(Action::CloseWindow { window });
            }
            app.take_effects();
            app.quit_if_no_window_is_left();
            assert!(!app.take_effects().contains(&ShellEffect::Quit));

            if hook_goes_away {
                closed(connection);
            } else {
                past_deadline(&app);
                assert!(asked("link.opening")(&wait_for(
                    &buffer,
                    &app,
                    asked("link.opening")
                )));
                past_deadline(&app);
            }
            let _ = wait_for(&buffer, &app, |_| !app.links_wait_on_hooks());
            assert!(
                !app.links_wait_on_hooks(),
                "hook_goes_away={hook_goes_away}: the link settles without an answer"
            );
            assert_eq!(opened_urls(&app), vec!["https://ask.test/page"]);
            assert!(
                app.take_effects().contains(&ShellEffect::WindowsRanOut),
                "hook_goes_away={hook_goes_away}: the held check runs again"
            );
            app.quit_if_no_window_is_left();
            assert!(!app.take_effects().contains(&ShellEffect::Quit));

            for window in app.store().snapshot().window_order.iter().cloned() {
                app.dispatch_quietly(Action::CloseWindow { window });
            }
            app.quit_if_no_window_is_left();
            assert!(
                app.take_effects().contains(&ShellEffect::Quit),
                "hook_goes_away={hook_goes_away}: nothing is left holding the quit"
            );
            let _ = std::fs::remove_dir_all(&data);
        }
    }

    #[test]
    fn a_batch_waiting_on_a_hook_shares_one_new_incognito_window_after_its_window_closes() {
        use ardia_state::actions::Action;
        use ardia_state::windows::WindowKind;
        let _scope = crate::control_scope::ControlScope::isolated();
        let hooks = json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        let connection = 4_122_013;
        let (app, buffer, data) = hooked_app("private-batch", &hooks, connection);
        let private = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("private window")
            .window
            .expect("window id");
        app.queue_urls(
            [
                "https://ask.test/first",
                "https://free.test/second",
                "https://free.test/third",
            ]
            .map(str::to_owned),
        );
        let lines = wait_for(&buffer, &app, |l| {
            l.iter().any(|v| v.get("decide").is_some())
        });
        let decide = lines
            .iter()
            .find(|v| v.get("decide").is_some())
            .cloned()
            .expect("asked");
        app.dispatch_action(Action::CloseWindow {
            window: private.clone(),
        })
        .expect("closed");
        for _ in 0..8 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        crate::control_decide::answer(
            connection,
            &json!({"decide": decide["decide"], "answer": {}}),
        )
        .expect("answered");
        let _ = wait_for(&buffer, &app, |_| false);
        let state = app.store().snapshot();
        let private_windows: Vec<_> = state
            .windows
            .values()
            .filter(|w| w.kind == WindowKind::Incognito)
            .collect();
        assert_eq!(private_windows.len(), 1, "one Incognito window takes over");
        let replacement = private_windows[0];
        assert_ne!(replacement.id, private);
        let urls: Vec<&str> = replacement
            .tab_ids
            .iter()
            .map(|t| state.tabs[t].url.as_str())
            .collect();
        assert_eq!(
            urls,
            [
                "https://ask.test/first",
                "https://free.test/second",
                "https://free.test/third"
            ]
        );
        assert_eq!(little_ardia_windows(&app), 0);
        assert_eq!(opened_urls(&app).len(), 3, "{:?}", opened_urls(&app));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_link_waiting_on_tab_opening_stays_incognito_after_its_window_closes() {
        a_link_waiting_on_a_hook_stays_incognito_after_its_window_closes(
            "tab.opening",
            json!({}),
            4_122_011,
        );
    }

    #[test]
    fn a_link_waiting_on_link_opening_stays_incognito_after_its_window_closes() {
        a_link_waiting_on_a_hook_stays_incognito_after_its_window_closes(
            "link.opening",
            Value::Null,
            4_122_012,
        );
    }

    #[test]
    fn a_batch_waiting_on_a_hook_still_opens_in_its_order() {
        let _scope = crate::control_scope::ControlScope::isolated();
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::ids::IdGen;

        let data = std::env::temp_dir().join(format!("w122-batch-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("config")).expect("config dir");
        let hooks = json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        std::fs::write(data.join("config/hooks.json"), hooks.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            data.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "w122",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(data.clone()),
                scratch: true,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        let held = Instant::now();
        app.set_clock(move || held);
        app.set_waker(|| {});
        app.start();
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("openLinksInLittleArdia", false),
            from_sync: false,
        })
        .expect("settings");
        let connection = 4_122_001;
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer: Writer = Arc::new(Mutex::new(Box::new(Lines(buffer.clone()))));
        connected(connection, writer);
        app.control_subscribe(connection, &json!({"events": [], "hooks": hooks["hooks"]}))
            .expect("subscribed");
        app.queue_urls(["https://ask.test/first", "https://free.test/second"].map(str::to_owned));
        let lines = wait_for(&buffer, &app, |l| {
            l.iter().any(|v| v.get("decide").is_some())
        });
        let decide = lines
            .iter()
            .find(|v| v.get("decide").is_some())
            .cloned()
            .expect("asked");
        let opened = |app: &AppCoordinator| -> Vec<String> {
            let state = app.store().snapshot();
            state
                .window_order
                .iter()
                .flat_map(|w| state.windows[w].tab_ids.clone())
                .map(|t| state.tabs[&t].url.clone())
                .filter(|u| u.contains(".test/"))
                .collect()
        };
        assert!(
            opened(&app).is_empty(),
            "the second link waits for the first: {:?}",
            opened(&app)
        );
        crate::control_decide::answer(
            connection,
            &json!({"decide": decide["decide"], "answer": {}}),
        )
        .expect("answered");
        let _ = wait_for(&buffer, &app, |_| false);
        assert_eq!(
            opened(&app),
            ["https://ask.test/first", "https://free.test/second"]
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn engine_hooks_and_decide_requests_reach_subscribers_like_the_old_app() {
        let _scope = crate::control_scope::ControlScope::isolated();
        use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine, PasswordPrompt};
        use ardia_state::actions::{Action, NewTab};
        use ardia_state::ids::IdGen;

        let data = std::env::temp_dir().join(format!("w49-control-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("config")).expect("config dir");
        let hooks = json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]},
            {"name": "Block", "on": "tab.opening", "match": ["*://blocked.test/*"], "cancel": true}
        ]});
        std::fs::write(data.join("config/hooks.json"), hooks.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            data.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch("w49")));
        let engine = Arc::new(MockBrowserEngine::started());
        let dyn_engine: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            dyn_engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(data.clone()),
                scratch: true,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        let held = Instant::now();
        app.set_clock(move || held);
        app.set_waker(|| {});
        app.start();
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        let connection = 4_049_001;
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer: Writer = Arc::new(Mutex::new(Box::new(Lines(buffer.clone()))));
        connected(connection, writer);
        let served = app
            .control_subscribe(
                connection,
                &json!({"events": ["*", "notification.shown", "password.prompted"], "hooks": hooks["hooks"]}),
            )
            .expect("subscribed");
        assert_eq!(served["served"], json!(["Ask"]));
        let window = app.store().snapshot().window_order[0].clone();
        let tab = app
            .dispatch_action(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://example.com/a".into()),
                    ..NewTab::default()
                },
            })
            .expect("opened")
            .tab
            .expect("tab");
        let lines = wait_for(&buffer, &app, |l| !named(l, "tab.navigated").is_empty());
        let navigated = named(&lines, "tab.navigated");
        assert_eq!(navigated.len(), 1, "{lines:?}");
        assert_eq!(navigated[0]["data"]["sameDocument"], json!(false));
        assert_eq!(navigated[0]["data"]["url"], json!("https://example.com/a"));
        let live = app.engine_tab(&tab).expect("engine tab");
        engine.simulate_renderer_crash(live).expect("crash");
        let lines = wait_for(&buffer, &app, |l| !named(l, "tab.crashed").is_empty());
        let crashed = named(&lines, "tab.crashed");
        assert_eq!(crashed[0]["data"]["reason"], json!("crashed"));
        assert_eq!(crashed[0]["data"]["status"], json!(11));
        assert_eq!(crashed[0]["data"]["tabId"], json!(tab.as_str()));
        engine
            .simulate_password_prompt(
                live,
                PasswordPrompt {
                    state: "save".into(),
                    origin: "https://example.com".into(),
                    username: "me".into(),
                    usernames: vec!["me".into(), "you".into()],
                    ..PasswordPrompt::default()
                },
            )
            .expect("prompt");
        let lines = wait_for(&buffer, &app, |l| !named(l, "password.prompted").is_empty());
        let prompted = named(&lines, "password.prompted")[0]["data"].clone();
        assert_eq!(prompted["state"], json!("save"));
        assert_eq!(prompted["usernameCount"], json!(2));
        let id = prompted["id"].as_str().expect("id").to_owned();
        assert!(id.starts_with("pw"));
        assert_eq!(
            prompted["usernames"][0]["id"],
            json!(username_token(&id, "me"))
        );
        engine.emit(EngineEvent::ContextMenuShown {
            tab: live,
            items: vec![json!({"id": 1}), json!({"id": 2})],
        });
        let lines = wait_for(&buffer, &app, |l| !named(l, "menu.opened").is_empty());
        let menu = named(&lines, "menu.opened")[0]["data"].clone();
        assert_eq!(menu["kind"], json!("page"));
        assert_eq!(menu["items"], json!(2));
        assert!(menu["id"].as_str().is_some_and(|m| m.starts_with('m')));
        app.open_url("https://blocked.test/x");
        app.open_url("https://ask.test/page?secret=1");
        let lines = wait_for(&buffer, &app, |l| {
            l.iter().any(|v| v.get("decide").is_some())
        });
        let decide = lines
            .iter()
            .find(|v| v.get("decide").is_some())
            .cloned()
            .expect("asked");
        assert_eq!(decide["event"], json!("tab.opening"));
        assert_eq!(decide["hook"], json!("Ask"));
        assert_eq!(decide["data"]["url"], json!("https://ask.test/page"));
        assert_eq!(decide["data"]["via"], json!("external"));
        let before = app.store().snapshot().tabs.len();
        crate::control_decide::answer(
            connection,
            &json!({"decide": decide["decide"], "answer": {"url": "https://example.com/rewritten"}}),
        )
        .expect("answered");
        let _ = wait_for(&buffer, &app, |_| false);
        let state = app.store().snapshot();
        assert_eq!(state.tabs.len(), before + 1);
        assert!(
            state
                .tabs
                .values()
                .any(|t| t.url == "https://example.com/rewritten")
        );
        assert!(!state.tabs.values().any(|t| t.url.contains("blocked.test")));
        assert!(!state.tabs.values().any(|t| t.url.contains("ask.test")));
        let window = state.window_order[0].clone();
        let blocked = app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some("https://blocked.test/new".into()),
                    ..NewTab::default()
                },
            })
            .expect("dispatched");
        assert!(
            blocked.tab.is_none(),
            "a cancel rule keeps the tab from opening"
        );
        let typed = app
            .dispatch_action(Action::Navigate {
                tab: tab.clone(),
                input: "https://blocked.test/typed".into(),
            })
            .expect("dispatched");
        assert!(typed.tab.is_none());
        assert!(
            !app.store()
                .snapshot()
                .tabs
                .values()
                .any(|t| t.url.contains("blocked.test"))
        );
        let asked_tab = app
            .dispatch_action(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://ask.test/new".into()),
                    ..NewTab::default()
                },
            })
            .expect("dispatched")
            .tab
            .expect("a blank tab waits for the answer");
        let lines = wait_for(&buffer, &app, |l| {
            l.iter().filter(|v| v.get("decide").is_some()).count() >= 2
        });
        let second = lines
            .iter()
            .filter(|v| v.get("decide").is_some())
            .nth(1)
            .cloned()
            .expect("asked again");
        assert_eq!(second["data"]["via"], json!("newTab"));
        crate::control_decide::answer(
            connection,
            &json!({"decide": second["decide"], "answer": {"cancel": true}}),
        )
        .expect("answered");
        let _ = wait_for(&buffer, &app, |_| false);
        assert!(
            app.store().snapshot().tab(asked_tab.as_str()).is_none(),
            "cancel closes the waiting tab"
        );
        let note = |url: &str, status| {
            note_document_commit(&app.store().snapshot(), &tab, url, Some(status), Some(9));
        };
        note("https://example.com/missing", 404);
        let lines = wait_for(&buffer, &app, |l| !named(l, "page.error").is_empty());
        let error = named(&lines, "page.error")[0]["data"].clone();
        assert_eq!(error["status"], json!(404));
        assert!(error.get("title").is_none());
        note_url_change(
            &app.store().snapshot(),
            &tab,
            "https://example.com/missing#part",
            Some(9),
        );
        let lines = wait_for(&buffer, &app, |l| {
            named(l, "tab.navigated")
                .iter()
                .any(|n| n["data"]["sameDocument"] == json!(true))
        });
        assert!(
            named(&lines, "tab.navigated")
                .iter()
                .any(|n| n["data"]["sameDocument"] == json!(true))
        );
        let held = named(&lines, "tab.navigated").len();
        note_url_change(
            &app.store().snapshot(),
            &tab,
            "https://example.com/next",
            Some(9),
        );
        note("https://example.com/next", 200);
        let lines = wait_for(&buffer, &app, |_| false);
        let after: Vec<&Value> = named(&lines, "tab.navigated");
        assert_eq!(
            after.len(),
            held + 1,
            "a document commit replaces the held same-document one"
        );
        assert_eq!(after[held]["data"]["sameDocument"], json!(false));
        closed(connection);
        assert!(crate::control_decide::serving_connection(&app.loaded_hooks()[0]).is_none());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn native_event_text_is_cut_and_clipped() {
        assert_eq!(username_token("pw1", "me"), "u-8f217453b40a0f1d");
        assert_eq!(username_token("pw7", "😀ü"), "u-86409c6b98eda51b");
        let long = format!("{}😀b", "a".repeat(199));
        assert_eq!(cut(&long, 200), format!("{}…", "a".repeat(199)));
        assert_eq!(cut("short", 200), "short");
        let huge = "z".repeat(CLIPPED_STRING_CHARS + 5);
        let row = clipped_row(json!({ "id": "p1", "origin": huge }));
        assert_eq!(row["clipped"], json!(["origin"]));
        assert_eq!(
            row["origin"].as_str().map(str::len),
            Some(CLIPPED_STRING_CHARS)
        );
        assert!(clipped_row(json!({ "id": "p1" })).get("clipped").is_none());
        for value in crate::control_ops::tests::shared_hostile_values() {
            let text = value.as_str().unwrap_or_default();
            let row = clipped_row(
                json!({ "origin": value, "username": clip_units(text, USERNAME_CHARS) }),
            );
            assert!(serde_json::to_string(&row).is_ok());
            assert!(cut(text, 3).encode_utf16().count() <= 3);
            let (listed, count) = username_list("pw1", &vec![text.to_owned(); 30]);
            assert_eq!(count, 30);
            assert_eq!(listed.as_array().map(Vec::len), Some(LISTED_USERNAMES));
            let state = BrowserState::default();
            note_crash(&state, &TabId::new(text), text, 1);
            note_page_menu(&state, &TabId::new(text), 3);
            note_notification_shown(&state, &TabId::new(text), text, text, text);
            note_document_commit(&state, &TabId::new(text), text, Some(404), None);
            note_url_change(&state, &TabId::new(text), text, None);
        }
    }

    #[test]
    fn diffs_name_what_changed() {
        let prev = BrowserState::default();
        let next = BrowserState::default();
        assert!(diff(&prev, &next, &|_| true).is_empty());
    }
}
