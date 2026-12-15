use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use ardia_state::actions::{Action, NewTab, Outcome};
use ardia_state::air_traffic::{LinkSource, OpenAs, matches_url, parse_match_pattern};
use ardia_state::automation_rules::{Approvals, approval_for, is_inside_downloads};
use ardia_state::automation_rules::{HookSpec, Rewrite, parse_hooks_document};
use ardia_state::omnibox::providers::{PluginProvider, ProviderRow};
use ardia_state::{BrowserState, ProfileId, TabId, WindowId};
use futures::channel::oneshot;
use serde_json::{Map, Value, json};

use crate::clock::Clock;
use crate::control_methods::{eligible_kind, eligible_tab};
use crate::control_scope::{ControlScope, PerScope};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::links::LinkPlan;

pub const MAX_PENDING_DECISIONS: usize = 64;
pub const MAX_PENDING_PER_CONNECTION: usize = 16;
pub const MAX_SERVED_HOOKS: usize = 100;
const LINE_BYTE_LIMIT: usize = 1024 * 1024;
const STRIPPING_TEMPLATES: &[&str] = &["{origin}{path}", "{origin}{path}{hash}"];

pub fn deadline_of(event: &str) -> Duration {
    Duration::from_millis(match event {
        "download.deciding" | "permission.requested" => 2000,
        "omnibox.query" => 300,
        _ => 250,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UrlParts {
    pub scheme: String,
    pub host: String,
    pub port: String,
    pub path: String,
    pub query: String,
    pub hash: String,
    pub authority: bool,
}

fn default_port(scheme: &str) -> Option<&'static str> {
    match scheme {
        "http" => Some("80"),
        "https" => Some("443"),
        "ftp" => Some("21"),
        _ => None,
    }
}

pub fn canonical_ipv6(text: &str) -> Option<String> {
    if text.is_empty()
        || !text.bytes().all(|b| b.is_ascii_hexdigit() || b == b':')
        || text.bytes().any(|b| b.is_ascii_uppercase())
        || text.matches("::").count() > 1
    {
        return None;
    }
    let compressed = text.contains("::");
    let (head, tail) = if compressed {
        text.split_once("::").unwrap_or((text, ""))
    } else {
        (text, "")
    };
    let split = |part: &str| -> Vec<String> {
        if part.is_empty() {
            Vec::new()
        } else {
            part.split(':').map(str::to_owned).collect()
        }
    };
    let left = split(head);
    let right = split(tail);
    let used = left.len() + right.len();
    if (compressed && used >= 8) || (!compressed && left.len() != 8) {
        return None;
    }
    let missing = if compressed { 8 - used } else { 0 };
    let mut groups = left;
    groups.extend(std::iter::repeat_n("0".to_owned(), missing));
    groups.extend(right);
    if groups
        .iter()
        .any(|g| g.is_empty() || g.len() > 4 || !g.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return None;
    }
    let values: Vec<String> = groups
        .iter()
        .map(|g| format!("{:x}", u16::from_str_radix(g, 16).unwrap_or(0)))
        .collect();
    let mut best: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < 8 {
        if values[i] != "0" {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < 8 && values[j] == "0" {
            j += 1;
        }
        if j - i > best.map_or(1, |(_, len)| len) {
            best = Some((i, j - i));
        }
        i = j;
    }
    Some(match best {
        None => values.join(":"),
        Some((at, len)) => format!(
            "{}::{}",
            values[..at].join(":"),
            values[at + len..].join(":")
        ),
    })
}

fn is_name(host: &str) -> bool {
    let body = host.strip_suffix('.').unwrap_or(host);
    !body.is_empty()
        && body.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        })
}

fn is_dotted_decimal(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
                && p.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

fn is_numeric_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    match lower.strip_prefix("0x") {
        Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => !lower.is_empty() && lower.bytes().all(|b| b.is_ascii_digit()),
    }
}

fn plain_host(given: &str) -> Option<String> {
    if let Some(inner) = given.strip_prefix('[') {
        let inner = inner.strip_suffix(']')?;
        return (canonical_ipv6(inner).as_deref() == Some(inner)).then(|| given.to_owned());
    }
    let host = ardia_state::host_idn::ascii_host(given)?.to_ascii_lowercase();
    if !is_name(&host) {
        return None;
    }
    let body = host.strip_suffix('.').unwrap_or(&host);
    if body.rsplit('.').next().is_some_and(is_numeric_label) {
        return is_dotted_decimal(&host).then_some(host);
    }
    Some(host)
}

pub fn url_parts(href: &str) -> Option<UrlParts> {
    if href
        .chars()
        .any(|c| (c as u32) <= 0x20 || c == '\u{7f}' || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = href.split_once(':')?;
    let mut scheme_chars = scheme.chars();
    if !scheme_chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        || !scheme_chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let web = scheme == "http" || scheme == "https";
    let (authority_text, after) = match rest.strip_prefix("//") {
        Some(tail) => {
            let end = tail.find(['/', '?', '#']).unwrap_or(tail.len());
            (Some(&tail[..end]), &tail[end..])
        }
        None => (None, rest),
    };
    let (before_hash, hash) = match after.find('#') {
        Some(at) => (&after[..at], after[at..].to_owned()),
        None => (after, String::new()),
    };
    let (path, query) = match before_hash.find('?') {
        Some(at) => (&before_hash[..at], before_hash[at..].to_owned()),
        None => (before_hash, String::new()),
    };
    let mut host = String::new();
    let mut port = String::new();
    if let Some(host_and_port) = authority_text {
        if host_and_port.contains('@') || host_and_port.contains('%') {
            return None;
        }
        let colon = if host_and_port.starts_with('[') {
            host_and_port
                .find(']')
                .and_then(|close| host_and_port[close..].find(':').map(|c| c + close))
        } else {
            host_and_port.find(':')
        };
        let raw_host = colon.map_or(host_and_port, |c| &host_and_port[..c]);
        if let Some(c) = colon {
            let given = &host_and_port[c + 1..];
            let valid = (1..=5).contains(&given.len())
                && given.bytes().all(|b| b.is_ascii_digit())
                && !given.starts_with('0')
                && given.parse::<u32>().is_ok_and(|n| n <= 65535);
            if !valid {
                return None;
            }
            if default_port(&scheme) != Some(given) {
                port = given.to_owned();
            }
        }
        if !raw_host.is_empty() {
            host = plain_host(raw_host)?;
        }
    }
    let authority = authority_text.is_some();
    if web && (!authority || host.is_empty()) {
        return None;
    }
    let path = if path.is_empty() && authority {
        "/".to_owned()
    } else {
        path.to_owned()
    };
    Some(UrlParts {
        scheme,
        host,
        port,
        path,
        query,
        hash,
        authority,
    })
}

pub fn web_url(href: &str) -> Option<UrlParts> {
    url_parts(href).filter(|p| p.scheme == "http" || p.scheme == "https")
}

pub fn host_with_port(parts: &UrlParts) -> String {
    if parts.port.is_empty() {
        parts.host.clone()
    } else {
        format!("{}:{}", parts.host, parts.port)
    }
}

pub fn origin_of(parts: &UrlParts) -> String {
    format!("{}://{}", parts.scheme, host_with_port(parts))
}

pub fn format_url(parts: &UrlParts) -> String {
    let head = if parts.authority {
        origin_of(parts)
    } else {
        format!("{}:", parts.scheme)
    };
    format!("{head}{}{}{}", parts.path, parts.query, parts.hash)
}

pub fn apply_template(template: &str, href: &str) -> Option<String> {
    let url = url_parts(href)?;
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        let close = tail.find('}');
        let key = close.map(|c| &tail[1..c]);
        let value = match key {
            Some("url") => Some(href.to_owned()),
            Some("origin") => Some(origin_of(&url)),
            Some("host") => Some(host_with_port(&url)),
            Some("path") => Some(url.path.clone()),
            Some("query") => Some(url.query.clone()),
            Some("hash") => Some(url.hash.clone()),
            _ => None,
        };
        match (value, close) {
            (Some(value), Some(c)) => {
                out.push_str(&value);
                rest = &tail[c + 1..];
            }
            _ => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    Some(out)
}

pub fn safe_rewrite_target(target: Option<&str>) -> Option<String> {
    target.and_then(web_url).map(|parts| format_url(&parts))
}

pub fn same_origin(a: &str, b: &str) -> bool {
    match (url_parts(a), url_parts(b)) {
        (Some(x), Some(y)) => origin_of(&x) == origin_of(&y),
        _ => false,
    }
}

fn pattern_matches(pattern: &str, href: &str) -> bool {
    web_url(href).is_some()
        && parse_match_pattern(pattern).is_ok_and(|spec| matches_url(&spec, href))
}

pub fn rewrite_of(rewrites: &[Rewrite], href: &str) -> Option<Option<String>> {
    let rule = rewrites
        .iter()
        .find(|r| pattern_matches(&r.pattern, href))?;
    let target = safe_rewrite_target(apply_template(&rule.to, href).as_deref());
    if let Some(found) = &target
        && STRIPPING_TEMPLATES.contains(&rule.to.as_str())
        && !same_origin(href, found)
    {
        return Some(None);
    }
    Some(target)
}

pub fn minimized_url(url: &str) -> &str {
    match url.find(['?', '#']) {
        Some(at) => &url[..at],
        None => url,
    }
}

fn url_applies(hook: &HookSpec, url: &str) -> bool {
    hook.patterns.is_empty() || hook.patterns.iter().any(|p| pattern_matches(p, url))
}

struct Responder {
    generation: u64,
    served: Vec<(String, String)>,
}

struct Pending {
    connection: u64,
    generation: u64,
    hook: String,
    revision: String,
    deadline: Instant,
    clock: Clock,
    reply: Option<oneshot::Sender<Option<Value>>>,
}

#[derive(Default)]
struct Desk {
    responders: HashMap<u64, Responder>,
    pending: HashMap<String, Pending>,
    seq: u64,
    generations: u64,
}

static DESK: PerScope<Desk> = PerScope::new();

fn with_desk<R>(run: impl FnOnce(&mut Desk) -> R) -> R {
    DESK.with(run)
}

fn finish(id: &str, value: Option<Value>, notify: bool) {
    let Some(mut pending) = with_desk(|desk| desk.pending.remove(id)) else {
        return;
    };
    if notify {
        crate::control_events::send_line(
            pending.connection,
            json!({ "decide": id, "cancel": true }).to_string(),
        );
    }
    if let Some(reply) = pending.reply.take() {
        let _ = reply.send(value);
    }
}

fn cancel_where(test: impl Fn(&Pending) -> bool) {
    let ids: Vec<String> = with_desk(|desk| {
        desk.pending
            .iter()
            .filter(|(_, p)| test(p))
            .map(|(id, _)| id.clone())
            .collect()
    });
    for id in ids {
        finish(&id, None, true);
    }
}

pub fn cancel(id: &str) {
    finish(id, None, true);
}

pub fn cancel_all() {
    cancel_where(|_| true);
}

pub fn drop_responder(connection: u64) {
    let ids: Vec<String> = with_desk(|desk| {
        desk.responders.remove(&connection);
        desk.pending
            .iter()
            .filter(|(_, p)| p.connection == connection)
            .map(|(id, _)| id.clone())
            .collect()
    });
    for id in ids {
        finish(&id, None, false);
    }
}

pub fn stop_responders() {
    cancel_all();
    with_desk(|desk| desk.responders.clear());
}

pub fn serve_hooks(
    connection: u64,
    raws: Option<&Value>,
    loaded: &[HookSpec],
) -> Result<(Vec<String>, Map<String, Value>), String> {
    let list = match raws {
        None | Some(Value::Null) => {
            cancel_where(|p| p.connection == connection);
            with_desk(|desk| desk.responders.remove(&connection));
            return Ok((Vec::new(), Map::new()));
        }
        Some(Value::Array(list)) if list.len() <= MAX_SERVED_HOOKS => list,
        Some(_) => {
            return Err(format!(
                "hooks must be a list of at most {MAX_SERVED_HOOKS} hooks from hooks.json"
            ));
        }
    };
    let parsed = parse_hooks_document(&json!({ "hooks": list }));
    if !parsed.problems.is_empty() {
        return Err(parsed.problems.join("; "));
    }
    let mut served: Vec<(String, String)> = Vec::new();
    for hook in &parsed.hooks {
        if hook.program.is_none() || (hook.decide.is_none() && hook.omnibox.is_none()) {
            continue;
        }
        if loaded
            .iter()
            .any(|h| h.name == hook.name && h.revision == hook.revision)
        {
            served.retain(|(name, _)| name != &hook.name);
            served.push((hook.name.clone(), hook.revision.clone()));
        }
    }
    cancel_where(|p| p.connection == connection);
    let served = with_desk(|desk| {
        for (other, responder) in desk.responders.iter() {
            if *other == connection {
                continue;
            }
            served.retain(|(name, revision)| {
                !responder
                    .served
                    .iter()
                    .any(|(n, r)| n == name && r == revision)
            });
        }
        desk.generations += 1;
        desk.responders.insert(
            connection,
            Responder {
                generation: desk.generations,
                served: served.clone(),
            },
        );
        served
    });
    let names = served.iter().map(|(name, _)| name.clone()).collect();
    let revisions = served
        .into_iter()
        .map(|(name, revision)| (name, Value::String(revision)))
        .collect();
    Ok((names, revisions))
}

pub fn serving_connection(hook: &HookSpec) -> Option<u64> {
    with_desk(|desk| {
        desk.responders
            .iter()
            .find(|(_, r)| {
                r.served
                    .iter()
                    .any(|(n, rev)| n == &hook.name && rev == &hook.revision)
            })
            .map(|(c, _)| *c)
    })
}

pub struct Asked {
    pub id: String,
    pub answer: DecisionAnswer,
}

type Expiry = Pin<Box<dyn Future<Output = Result<(), oneshot::Canceled>> + Send>>;

pub struct DecisionAnswer {
    unsettled: Option<String>,
    scope: ControlScope,
    expiry: Expiry,
    receiver: oneshot::Receiver<Option<Value>>,
}

impl Future for DecisionAnswer {
    type Output = Result<Option<Value>, oneshot::Canceled>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let answered = Pin::new(&mut this.receiver).poll(cx);
        if answered.is_ready() || this.unsettled.is_none() {
            this.unsettled = None;
            return answered;
        }
        if this.expiry.as_mut().poll(cx).is_pending() {
            return Poll::Pending;
        }
        if let Some(id) = this.unsettled.take() {
            this.scope.run(|| finish(&id, None, true));
        }
        Pin::new(&mut this.receiver).poll(cx)
    }
}

impl Drop for DecisionAnswer {
    fn drop(&mut self) {
        if let Some(id) = self.unsettled.take() {
            self.scope.run(|| cancel(&id));
        }
    }
}

pub fn request(clock: &Clock, hook: &HookSpec, event: &str, data: Value) -> Option<Asked> {
    let deadline = deadline_of(event);
    let due = clock.now() + deadline;
    let prepared = with_desk(|desk| {
        let (connection, generation) = desk
            .responders
            .iter()
            .find(|(_, r)| {
                r.served
                    .iter()
                    .any(|(n, rev)| n == &hook.name && rev == &hook.revision)
            })
            .map(|(c, r)| (*c, r.generation))?;
        if desk.pending.len() >= MAX_PENDING_DECISIONS {
            return None;
        }
        let mine = desk
            .pending
            .values()
            .filter(|p| p.connection == connection)
            .count();
        if mine >= MAX_PENDING_PER_CONNECTION {
            return None;
        }
        desk.seq += 1;
        let id = format!("d{}", desk.seq);
        let line = json!({
            "decide": id,
            "event": event,
            "hook": hook.name,
            "revision": hook.revision,
            "deadline": deadline.as_millis() as u64,
            "time": ardia_state::store::now_ms(),
            "data": data,
        })
        .to_string();
        if line.len() + 1 > LINE_BYTE_LIMIT {
            ardia_telemetry::counts::count("cli_socket_lines_shrunk");
            return None;
        }
        let (sender, receiver) = oneshot::channel();
        desk.pending.insert(
            id.clone(),
            Pending {
                connection,
                generation,
                hook: hook.name.clone(),
                revision: hook.revision.clone(),
                deadline: due,
                clock: clock.clone(),
                reply: Some(sender),
            },
        );
        Some((id, connection, line, receiver))
    });
    let (id, connection, line, receiver) = prepared?;
    if !crate::control_events::send_line(connection, line) {
        ardia_telemetry::counts::count("cli_decide_requests_unsent");
        finish(&id, None, false);
        return None;
    }
    ardia_telemetry::counts::count("cli_decide_requests");
    let answer = DecisionAnswer {
        unsettled: Some(id.clone()),
        scope: ControlScope::current(),
        expiry: Box::pin(clock.sleep_until("decide-deadline", due)),
        receiver,
    };
    Some(Asked { id, answer })
}

fn bad(message: impl Into<String>) -> ControlError {
    ControlError::new("bad_request", message)
}

pub fn answer(connection: u64, params: &Value) -> Result<Value, ControlError> {
    if let Some(fields) = params.as_object()
        && let Some(key) = fields
            .keys()
            .find(|k| !matches!(k.as_str(), "decide" | "answer"))
    {
        return Err(bad(format!(
            "answer: This method takes no {key} (it takes decide, answer)."
        )));
    }
    let id = match params.get("decide") {
        None => return Err(bad("answer: Decide is required.")),
        Some(Value::String(id)) => id.clone(),
        Some(_) => return Err(bad("answer: decide must be a string.")),
    };
    let taken = with_desk(|desk| {
        let entry = desk.pending.get(&id)?;
        let now = entry.clock.now();
        let own = entry.connection == connection;
        let current = own
            && now < entry.deadline
            && desk.responders.get(&connection).is_some_and(|r| {
                r.generation == entry.generation
                    && r.served
                        .iter()
                        .any(|(n, rev)| n == &entry.hook && rev == &entry.revision)
            });
        if current {
            return desk.pending.remove(&id).map(Ok);
        }
        Some(Err(own))
    });
    let mut pending = match taken {
        Some(Ok(pending)) => pending,
        stale => {
            if matches!(stale, Some(Err(true))) {
                finish(&id, None, true);
            }
            ardia_telemetry::counts::count("cli_decide_answers_refused");
            return Err(bad(format!(
                "{id} isn't waiting for an answer from this connection (late, answered, cancelled or someone else's)"
            )));
        }
    };
    let reply = pending.reply.take();
    let given = params.get("answer").cloned().unwrap_or(Value::Null);
    if !matches!(given, Value::Null | Value::Object(_) | Value::Array(_)) {
        crate::control_events::send_line(
            pending.connection,
            json!({ "decide": id, "cancel": true }).to_string(),
        );
        if let Some(reply) = reply {
            let _ = reply.send(None);
        }
        ardia_telemetry::counts::count("cli_decide_answers_refused");
        return Err(bad(
            "answer must be an object, a list or null; Ardia used its default",
        ));
    }
    ardia_telemetry::counts::count("cli_decide_answers");
    if let Some(reply) = reply {
        let _ = reply.send(Some(given));
    }
    Ok(json!({ "ok": true }))
}

pub enum Found<A> {
    Verdict(Option<A>),
    Program(Box<HookSpec>),
}

pub fn deciding<A>(
    hooks: &[HookSpec],
    active: &dyn Fn(&HookSpec) -> bool,
    event: &str,
    applies: impl Fn(&HookSpec) -> bool,
    rule: impl Fn(&HookSpec) -> Option<Option<A>>,
) -> Option<Found<A>> {
    for hook in hooks.iter().filter(|h| h.decide.as_deref() == Some(event)) {
        if !applies(hook) || !active(hook) {
            continue;
        }
        if hook.rules.is_none() {
            return Some(Found::Program(Box::new(hook.clone())));
        }
        if let Some(verdict) = rule(hook) {
            return Some(Found::Verdict(verdict));
        }
    }
    None
}

pub fn program_data(hook: &HookSpec, data: Value) -> Value {
    let mut data = data;
    if !hook.full_urls
        && let Some(Value::String(url)) = data.get("url")
    {
        let short = minimized_url(url).to_owned();
        data["url"] = Value::String(short);
    }
    data
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opening {
    Url(String),
    Cancel,
}

pub fn opening_rule(hook: &HookSpec, url: &str) -> Option<Option<Opening>> {
    let rules = hook.rules.as_ref()?;
    if rules.cancel {
        return Some(Some(Opening::Cancel));
    }
    let target = rewrite_of(rules.rewrite.as_deref().unwrap_or(&[]), url)?;
    Some(target.filter(|t| t != url).map(Opening::Url))
}

pub fn opening_answer(answer: &Value, url: &str) -> Option<Opening> {
    let fields = answer.as_object()?;
    if fields.get("cancel") == Some(&Value::Bool(true)) {
        return Some(Opening::Cancel);
    }
    let target = safe_rewrite_target(fields.get("url").and_then(Value::as_str))?;
    (target != url).then_some(Opening::Url(target))
}

pub fn opening_eligible(
    state: &BrowserState,
    window: Option<&WindowId>,
    profile: Option<&ProfileId>,
) -> bool {
    if profile.is_some_and(ProfileId::is_incognito) {
        return false;
    }
    window.is_none_or(|w| {
        state.window(w.as_str()).is_none() || eligible_kind(state, w.as_str()).is_some()
    })
}

pub fn is_gated_url(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkVerdict {
    Drop,
    Route {
        profile: Option<ProfileId>,
        open: Option<OpenAs>,
        window: Option<WindowId>,
    },
}

pub fn profile_named(state: &BrowserState, given: &str) -> Option<ProfileId> {
    if given.is_empty() {
        return None;
    }
    let found = if state.profile(given).is_some() {
        Some(ProfileId::new(given))
    } else {
        state
            .profile_order
            .iter()
            .find(|p| {
                state
                    .profile(p.as_str())
                    .is_some_and(|profile| profile.name.to_lowercase() == given.to_lowercase())
            })
            .cloned()
    };
    found.filter(|p| !p.is_incognito())
}

fn open_named(text: &str) -> Option<OpenAs> {
    match text {
        "tab" => Some(OpenAs::Tab),
        "littleArdia" => Some(OpenAs::LittleArdia),
        "window" => Some(OpenAs::Window),
        _ => None,
    }
}

pub fn route_of(
    state: &BrowserState,
    profile: Option<&Value>,
    open: Option<&Value>,
    window: Option<&Value>,
) -> Option<LinkVerdict> {
    let profile = match profile {
        None => None,
        Some(given) => Some(profile_named(state, given.as_str()?)?),
    };
    let open = match open {
        None => None,
        Some(given) => Some(open_named(given.as_str()?)?),
    };
    let window = match window {
        None => None,
        Some(given) => {
            let id = given.as_str()?;
            if eligible_kind(state, id) != Some("normal") {
                return None;
            }
            Some(WindowId::new(id))
        }
    };
    Some(LinkVerdict::Route {
        profile,
        open,
        window,
    })
}

pub fn source_matches(names: &[String], source: &LinkSource) -> bool {
    if names.is_empty() {
        return true;
    }
    let given: Vec<String> = [source.bundle_id.as_deref(), source.app_name.as_deref()]
        .into_iter()
        .flatten()
        .filter(|n| !n.is_empty())
        .map(str::to_lowercase)
        .collect();
    names.iter().any(|n| given.contains(&n.to_lowercase()))
}

pub fn link_rule(state: &BrowserState, hook: &HookSpec) -> Option<Option<LinkVerdict>> {
    let rules = hook.rules.as_ref()?;
    if rules.drop {
        return Some(Some(LinkVerdict::Drop));
    }
    let route = rules.route.as_ref()?;
    let profile = route.profile.as_ref().map(|p| Value::String(p.clone()));
    let open = route.open.as_ref().map(|o| Value::String(o.clone()));
    Some(route_of(state, profile.as_ref(), open.as_ref(), None))
}

pub fn link_answer(state: &BrowserState, answer: &Value) -> Option<LinkVerdict> {
    let fields = answer.as_object()?;
    if fields.get("drop") == Some(&Value::Bool(true)) {
        return Some(LinkVerdict::Drop);
    }
    route_of(
        state,
        fields.get("profile"),
        fields.get("open"),
        fields.get("window"),
    )
}

pub fn link_data(url: &str, source: &LinkSource) -> Value {
    json!({
        "url": url,
        "source": {
            "bundleId": source.bundle_id,
            "appName": source.app_name,
        },
    })
}

pub fn link_applies(hook: &HookSpec, url: &str, source: &LinkSource) -> bool {
    url_applies(hook, url) && source_matches(&hook.from, source)
}

pub fn opening_applies(hook: &HookSpec, url: &str) -> bool {
    url_applies(hook, url)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionVerdict {
    Deny,
    Ask,
}

pub fn permission_applies(hook: &HookSpec, origin: &str, kinds: &[String]) -> bool {
    let page = format!("{}/", origin.trim_end_matches('/'));
    url_applies(hook, &page)
        && (hook.kinds.is_empty() || kinds.iter().any(|k| hook.kinds.contains(k)))
}

pub fn permission_rule(hook: &HookSpec) -> Option<Option<PermissionVerdict>> {
    let rules = hook.rules.as_ref()?;
    Some(Some(if rules.permission.as_deref() == Some("deny") {
        PermissionVerdict::Deny
    } else {
        PermissionVerdict::Ask
    }))
}

pub fn permission_answer(answer: &Value) -> PermissionVerdict {
    if answer.get("permission").and_then(Value::as_str) == Some("deny") {
        PermissionVerdict::Deny
    } else {
        PermissionVerdict::Ask
    }
}

pub fn hook_active(approvals: &Approvals, hook: &HookSpec) -> bool {
    approval_for(hook).is_none_or(|rule| approvals.is_approved(&rule.key))
}

pub fn download_folder_allowed(folder: &str, approved: &[String]) -> bool {
    if !folder.starts_with("~/")
        || folder
            .split('/')
            .any(|part| part == ".." || part == "." || part.is_empty())
    {
        return false;
    }
    is_inside_downloads(folder)
        || approved
            .iter()
            .any(|f| folder == f || folder.starts_with(&format!("{f}/")))
}

pub fn approved_download_folders(hooks: &[HookSpec], approvals: &Approvals) -> Vec<String> {
    let mut folders: Vec<String> = hooks
        .iter()
        .filter_map(|h| {
            let folder = h.rules.as_ref()?.folder.as_ref()?;
            (!is_inside_downloads(folder) && hook_active(approvals, h)).then(|| folder.clone())
        })
        .collect();
    folders.sort();
    folders.dedup();
    folders
}

pub fn download_rule(hook: &HookSpec) -> Option<Option<String>> {
    let rules = hook.rules.as_ref()?;
    Some(
        rules
            .folder
            .as_ref()
            .filter(|f| download_folder_allowed(f, std::slice::from_ref(f)))
            .cloned(),
    )
}

pub fn download_answer(answer: &Value, approved: &[String]) -> Option<String> {
    answer
        .get("folder")
        .and_then(Value::as_str)
        .filter(|f| download_folder_allowed(f, approved))
        .map(str::to_owned)
}

#[derive(Clone, Debug, PartialEq)]
pub struct DownloadAsk {
    pub url: String,
    pub filename: String,
    pub mime: String,
    pub size: f64,
    pub path: String,
    pub profile: Option<String>,
}

pub fn download_data(ask: &DownloadAsk) -> Value {
    let origin = url_parts(&ask.url)
        .filter(|p| p.authority)
        .map(|p| origin_of(&p));
    json!({
        "url": ask.url,
        "origin": origin,
        "filename": ask.filename,
        "mime": ask.mime,
        "size": ask.size,
        "path": ask.path,
        "profile": ask.profile,
    })
}

static OPENINGS: PerScope<HashMap<TabId, String>> = PerScope::new();
static PERMISSIONS: PerScope<HashMap<String, String>> = PerScope::new();

fn hold_opening(key: &TabId, id: Option<&str>) {
    let previous = OPENINGS.with(|held| match id {
        Some(id) => held.insert(key.clone(), id.to_owned()),
        None => held.remove(key),
    });
    if let Some(previous) = previous {
        cancel(&previous);
    }
}

pub fn typed_opening_waits(tab: &TabId) -> bool {
    OPENINGS.with(|held| held.contains_key(tab))
}

fn opening_still_held(key: &TabId, id: &str) -> bool {
    OPENINGS.with(|held| {
        if held.get(key).map(String::as_str) == Some(id) {
            held.remove(key);
            return true;
        }
        false
    })
}

pub fn forget_permission(request_id: &str) {
    let id = PERMISSIONS.with(|asked| asked.remove(request_id));
    if let Some(id) = id {
        cancel(&id);
    }
}

pub fn permission_being_decided(request_id: &str) -> bool {
    PERMISSIONS.with(|asked| asked.contains_key(request_id))
}

fn permission_still_asked(request_id: &str, id: &str) -> bool {
    PERMISSIONS.with(|asked| {
        if asked.get(request_id).map(String::as_str) == Some(id) {
            asked.remove(request_id);
            return true;
        }
        false
    })
}

pub struct OpeningAsk {
    pub url: String,
    pub via: &'static str,
    pub window: Option<WindowId>,
    pub tab: Option<TabId>,
    pub profile: Option<ProfileId>,
}

impl AppCoordinator {
    pub(crate) fn decide_opening_then(
        &self,
        ask: OpeningAsk,
        then: impl FnOnce(&AppCoordinator, Option<Opening>) + 'static,
    ) {
        let key = ask.tab.clone().filter(|_| ask.via == "typed");
        if let Some(key) = &key {
            hold_opening(key, None);
        }
        if !is_gated_url(&ask.url) {
            return then(self, None);
        }
        let state = self.store().snapshot();
        if !opening_eligible(&state, ask.window.as_ref(), ask.profile.as_ref()) {
            return then(self, None);
        }
        let (hooks, approvals) = self.active_decide_hooks();
        let active = |hook: &HookSpec| hook_active(&approvals, hook);
        let url = ask.url.clone();
        let found = deciding(
            &hooks,
            &active,
            "tab.opening",
            |h| opening_applies(h, &url),
            |h| opening_rule(h, &url),
        );
        let data = json!({
            "url": ask.url,
            "via": ask.via,
            "windowId": ask.window.as_ref().map(WindowId::as_str),
            "tabId": ask.tab.as_ref().map(TabId::as_str),
            "profile": ask.profile.as_ref().map(ProfileId::as_str),
        });
        let hook = match found {
            None | Some(Found::Verdict(None)) => return then(self, None),
            Some(Found::Verdict(Some(verdict))) => {
                ardia_telemetry::counts::count("cli_decide_rules_applied");
                return then(self, Some(verdict));
            }
            Some(Found::Program(hook)) => hook,
        };
        let Some(asked) = request(
            &self.clock(),
            &hook,
            "tab.opening",
            program_data(&hook, data),
        ) else {
            return then(self, None);
        };
        if let Some(key) = &key {
            hold_opening(key, Some(&asked.id));
        }
        let id = asked.id.clone();
        let me = self.weak();
        self.spawn(async move {
            let answer = asked.answer.await.ok().flatten();
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Some(key) = &key
                && !opening_still_held(key, &id)
            {
                return;
            }
            let verdict = answer
                .filter(|a| !a.is_null())
                .and_then(|a| opening_answer(&a, &url));
            then(&me, verdict);
        });
    }

    pub(crate) fn decide_link_then(
        &self,
        url: String,
        source: LinkSource,
        then: impl FnOnce(&AppCoordinator, Option<LinkVerdict>) + 'static,
    ) {
        let state = self.store().snapshot();
        let (hooks, approvals) = self.active_decide_hooks();
        let active = |hook: &HookSpec| hook_active(&approvals, hook);
        let found = deciding(
            &hooks,
            &active,
            "link.opening",
            |h| link_applies(h, &url, &source),
            |h| link_rule(&state, h),
        );
        let shown = link_data(&url, &source);
        let hook = match found {
            None | Some(Found::Verdict(None)) => return then(self, None),
            Some(Found::Verdict(verdict)) => return then(self, verdict),
            Some(Found::Program(hook)) => hook,
        };
        let data = program_data(&hook, shown);
        let Some(asked) = request(&self.clock(), &hook, "link.opening", data) else {
            return then(self, None);
        };
        let me = self.weak();
        self.spawn(async move {
            let answer = asked.answer.await.ok().flatten();
            let Some(me) = me.upgrade() else {
                return;
            };
            let state = me.store().snapshot();
            let verdict = answer
                .filter(|a| !a.is_null())
                .and_then(|a| link_answer(&state, &a));
            then(&me, verdict);
        });
    }

    pub(crate) fn decide_permission_then(
        &self,
        tab: &TabId,
        request_id: &str,
        origin: &str,
        kinds: &[String],
        then: impl FnOnce(&AppCoordinator, PermissionVerdict) + 'static,
    ) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return then(self, PermissionVerdict::Ask);
        };
        if !eligible_tab(&state, tab.as_str()) {
            return then(self, PermissionVerdict::Ask);
        }
        let (hooks, approvals) = self.active_decide_hooks();
        let active = |hook: &HookSpec| hook_active(&approvals, hook);
        let found = deciding(
            &hooks,
            &active,
            "permission.requested",
            |h| permission_applies(h, origin, kinds),
            permission_rule,
        );
        let data = json!({
            "origin": origin,
            "kinds": kinds,
            "windowId": listed.window_id.as_str(),
            "tabId": tab.as_str(),
            "profile": listed.profile_id.as_str(),
        });
        let hook = match found {
            Some(Found::Verdict(Some(PermissionVerdict::Deny))) => {
                return then(self, PermissionVerdict::Deny);
            }
            None | Some(Found::Verdict(_)) => return then(self, PermissionVerdict::Ask),
            Some(Found::Program(hook)) => hook,
        };
        let Some(asked) = request(&self.clock(), &hook, "permission.requested", data) else {
            return then(self, PermissionVerdict::Ask);
        };
        PERMISSIONS.with(|held| held.insert(request_id.to_owned(), asked.id.clone()));
        let id = asked.id.clone();
        let request_id = request_id.to_owned();
        let me = self.weak();
        self.spawn(async move {
            let answer = asked.answer.await.ok().flatten();
            let Some(me) = me.upgrade() else {
                return;
            };
            if !permission_still_asked(&request_id, &id) {
                return;
            }
            let verdict = answer
                .filter(|a| !a.is_null())
                .map_or(PermissionVerdict::Ask, |a| permission_answer(&a));
            then(&me, verdict);
        });
    }
}

const MAX_HOOK_PROVIDER_ROWS: usize = 8;
const HOOK_QUERY_TEXT_LIMIT: usize = 2048;
const HOOK_ROW_TEXT_LIMIT: usize = 300;

fn utf16_prefix(text: &str, limit: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= limit
        })
        .collect()
}

pub fn hook_provider_rows(answer: &Value) -> Vec<ProviderRow> {
    let Some(items) = answer.as_array() else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for item in items {
        if rows.len() >= MAX_HOOK_PROVIDER_ROWS {
            break;
        }
        let Some(fields) = item.as_object() else {
            continue;
        };
        let Some(title) = fields
            .get("title")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
        else {
            continue;
        };
        let Some(url) = fields.get("url").and_then(Value::as_str).and_then(web_url) else {
            continue;
        };
        let icon = fields
            .get("icon")
            .and_then(Value::as_str)
            .filter(|i| i.starts_with("http:") || i.starts_with("https:") || i.starts_with("sf:"))
            .map(str::to_owned);
        rows.push(ProviderRow {
            title: utf16_prefix(title, HOOK_ROW_TEXT_LIMIT),
            url: format_url(&url),
            subtitle: fields
                .get("subtitle")
                .and_then(Value::as_str)
                .map(|s| utf16_prefix(s, HOOK_ROW_TEXT_LIMIT)),
            icon,
        });
    }
    rows
}

pub fn hook_provider_id(hook: &HookSpec) -> String {
    format!(
        "{}{}",
        ardia_ui::omnibox::hero::HOOK_PROVIDER_PREFIX,
        hook.name
    )
}

impl AppCoordinator {
    pub(crate) fn hook_providers(&self) -> Vec<PluginProvider> {
        self.active_omnibox_hooks()
            .into_iter()
            .filter(|hook| serving_connection(hook).is_some())
            .filter_map(|hook| {
                let omnibox = hook.omnibox.as_ref()?;
                Some(PluginProvider {
                    id: hook_provider_id(&hook),
                    title: omnibox.title.clone(),
                    keyword: omnibox.keyword.clone(),
                    global: omnibox.global,
                })
            })
            .collect()
    }

    pub(crate) fn query_hook_provider(
        &self,
        id: &str,
        text: &str,
    ) -> oneshot::Receiver<Vec<ProviderRow>> {
        let (reply, rows) = oneshot::channel();
        let hook = self
            .active_omnibox_hooks()
            .into_iter()
            .find(|hook| hook_provider_id(hook) == id && serving_connection(hook).is_some());
        let asked = hook.and_then(|hook| {
            let keyword = hook.omnibox.as_ref().and_then(|o| o.keyword.clone());
            let data = json!({
                "text": utf16_prefix(text, HOOK_QUERY_TEXT_LIMIT),
                "keyword": keyword,
            });
            request(&self.clock(), &hook, "omnibox.query", data)
        });
        let Some(asked) = asked else {
            let _ = reply.send(Vec::new());
            return rows;
        };
        let Asked { id, answer } = asked;
        self.spawn(async move {
            let mut reply = reply;
            let answered = {
                let gone = reply.cancellation();
                futures::pin_mut!(gone);
                match futures::future::select(answer, gone).await {
                    futures::future::Either::Left((answer, _)) => Some(answer.ok().flatten()),
                    futures::future::Either::Right(_) => None,
                }
            };
            let Some(answer) = answered else {
                cancel(&id);
                return;
            };
            let found = answer.as_ref().map(hook_provider_rows).unwrap_or_default();
            let _ = reply.send(found);
        });
        rows
    }
}

impl AppCoordinator {
    pub(crate) fn decide_download_then(
        &self,
        ask: DownloadAsk,
        approved: Vec<String>,
        then: impl FnOnce(&AppCoordinator, Option<String>) + 'static,
    ) {
        if ask
            .profile
            .as_deref()
            .is_some_and(|p| ProfileId::new(p).is_incognito())
        {
            return then(self, None);
        }
        let (hooks, approvals) = self.active_decide_hooks();
        let active = |hook: &HookSpec| hook_active(&approvals, hook);
        let found = deciding(
            &hooks,
            &active,
            "download.deciding",
            |h| url_applies(h, &ask.url),
            download_rule,
        );
        let hook = match found {
            None => return then(self, None),
            Some(Found::Verdict(verdict)) => {
                if verdict.is_some() {
                    ardia_telemetry::counts::count("cli_decide_rules_applied");
                }
                return then(self, verdict);
            }
            Some(Found::Program(hook)) => hook,
        };
        let data = program_data(&hook, download_data(&ask));
        let Some(asked) = request(&self.clock(), &hook, "download.deciding", data) else {
            return then(self, None);
        };
        let me = self.weak();
        self.spawn(async move {
            let answer = asked.answer.await.ok().flatten();
            let Some(me) = me.upgrade() else {
                return;
            };
            let folder = answer
                .filter(|a| !a.is_null())
                .and_then(|a| download_answer(&a, &approved));
            then(&me, folder);
        });
    }
}

thread_local! {
    static PASSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn passing_gate<R>(run: impl FnOnce() -> R) -> R {
    let before = PASSED.replace(true);
    let out = run();
    PASSED.set(before);
    out
}

pub enum Gated {
    Proceed(Action),
    Done(Outcome),
    Fail(ardia_state::ActionError),
}

type Settled = std::rc::Rc<std::cell::RefCell<Option<Option<Opening>>>>;

impl AppCoordinator {
    pub(crate) fn decide_now_or_later(
        &self,
        ask: OpeningAsk,
        later: impl FnOnce(&AppCoordinator, Option<Opening>) + 'static,
    ) -> Option<Option<Opening>> {
        let waiting = std::rc::Rc::new(std::cell::Cell::new(true));
        let settled: Settled = std::rc::Rc::default();
        let (sync_waiting, sync_settled) = (waiting.clone(), settled.clone());
        self.decide_opening_then(ask, move |me, verdict| {
            if sync_waiting.get() {
                *sync_settled.borrow_mut() = Some(verdict);
            } else {
                later(me, verdict);
            }
        });
        waiting.set(false);
        settled.borrow_mut().take()
    }

    pub(crate) fn gate_opening_action(&self, action: Action) -> Gated {
        if PASSED.get() {
            return Gated::Proceed(action);
        }
        match action {
            Action::Navigate { tab, input } => {
                let state = self.store().snapshot();
                let Some(listed) = state.tab(tab.as_str()) else {
                    return Gated::Proceed(Action::Navigate { tab, input });
                };
                let url = ardia_state::omnibox::url::resolve_input(
                    &input,
                    &state.default_search_engine().url,
                );
                let ask = OpeningAsk {
                    url,
                    via: "typed",
                    window: Some(listed.window_id.clone()),
                    tab: Some(tab.clone()),
                    profile: Some(listed.profile_id.clone()),
                };
                let later_tab = tab.clone();
                let later_input = input.clone();
                let settled = self.decide_now_or_later(ask, move |me, verdict| {
                    let input = match verdict {
                        Some(Opening::Cancel) => return,
                        Some(Opening::Url(target)) => target,
                        None => later_input,
                    };
                    if me.store().snapshot().tab(later_tab.as_str()).is_some() {
                        let _ = passing_gate(|| {
                            me.dispatch_action(Action::Navigate {
                                tab: later_tab,
                                input,
                            })
                        });
                    }
                });
                match settled {
                    None => Gated::Done(Outcome::default()),
                    Some(Some(Opening::Cancel)) => Gated::Done(Outcome::default()),
                    Some(Some(Opening::Url(target))) => {
                        Gated::Proceed(Action::Navigate { tab, input: target })
                    }
                    Some(None) => Gated::Proceed(Action::Navigate { tab, input }),
                }
            }
            Action::NewTab { window, tab }
                if tab.snapshot.is_none()
                    && tab.opener.is_none()
                    && tab.url.as_deref().is_some_and(is_gated_url) =>
            {
                let state = self.store().snapshot();
                let url = tab.url.clone().unwrap_or_default();
                let profile = tab
                    .profile
                    .clone()
                    .or_else(|| state.window(window.as_str()).map(|w| w.profile_id.clone()));
                let ask = OpeningAsk {
                    url: url.clone(),
                    via: "newTab",
                    window: Some(window.clone()),
                    tab: None,
                    profile,
                };
                let opened: std::rc::Rc<std::cell::RefCell<Option<TabId>>> = std::rc::Rc::default();
                let later_opened = opened.clone();
                let settled = self.decide_now_or_later(ask, move |me, verdict| {
                    let Some(id) = later_opened.borrow_mut().take() else {
                        return;
                    };
                    let state = me.store().snapshot();
                    let untouched = state
                        .tab(id.as_str())
                        .is_some_and(|t| t.url.is_empty() || t.url == "about:blank");
                    if !untouched {
                        return;
                    }
                    let _ = passing_gate(|| match verdict {
                        Some(Opening::Cancel) => me.dispatch_action(Action::CloseTabs {
                            tabs: vec![id],
                            last_closes_window: false,
                        }),
                        Some(Opening::Url(target)) => me.dispatch_action(Action::Navigate {
                            tab: id,
                            input: target,
                        }),
                        None => me.dispatch_action(Action::Navigate {
                            tab: id,
                            input: url,
                        }),
                    });
                });
                match settled {
                    Some(Some(Opening::Cancel)) => Gated::Done(Outcome::default()),
                    Some(Some(Opening::Url(target))) => Gated::Proceed(Action::NewTab {
                        window,
                        tab: NewTab {
                            url: Some(target),
                            ..tab
                        },
                    }),
                    Some(None) => Gated::Proceed(Action::NewTab { window, tab }),
                    None => {
                        let blank = Action::NewTab {
                            window,
                            tab: NewTab { url: None, ..tab },
                        };
                        match passing_gate(|| self.dispatch_action(blank)) {
                            Ok(outcome) => {
                                *opened.borrow_mut() = outcome.tab.clone();
                                Gated::Done(outcome)
                            }
                            Err(err) => Gated::Fail(err),
                        }
                    }
                }
            }
            Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile,
                url: Some(url),
                frame,
            } if is_gated_url(&url)
                && ardia_state::new_tab_home::home_url(&self.store().snapshot().settings)
                    .as_deref()
                    == Some(url.as_str()) =>
            {
                self.gate_home_window(profile, url, frame)
            }
            other => Gated::Proceed(other),
        }
    }

    fn gate_home_window(
        &self,
        profile: Option<ProfileId>,
        url: String,
        frame: Option<ardia_state::model::Frame>,
    ) -> Gated {
        let kind = ardia_state::windows::WindowKind::Main;
        let ask = OpeningAsk {
            url: url.clone(),
            via: "newTab",
            window: None,
            tab: None,
            profile: profile.clone(),
        };
        let opened: std::rc::Rc<std::cell::RefCell<Option<TabId>>> = std::rc::Rc::default();
        let later_opened = opened.clone();
        let later_url = url.clone();
        let settled = self.decide_now_or_later(ask, move |me, verdict| {
            let Some(id) = later_opened.borrow_mut().take() else {
                return;
            };
            let untouched = me
                .store()
                .snapshot()
                .tab(id.as_str())
                .is_some_and(|t| ardia_state::tabs::is_blank_address(&t.url));
            let target = match verdict {
                Some(Opening::Cancel) => return,
                Some(Opening::Url(target)) => target,
                None => later_url,
            };
            if untouched {
                let _ = passing_gate(|| {
                    me.dispatch_action(Action::Navigate {
                        tab: id,
                        input: target,
                    })
                });
            }
        });
        let window = |url: Option<String>| Action::OpenWindow {
            kind,
            profile: profile.clone(),
            url,
            frame,
        };
        match settled {
            Some(Some(Opening::Cancel)) => Gated::Proceed(window(None)),
            Some(Some(Opening::Url(target))) => Gated::Proceed(window(Some(target))),
            Some(None) => Gated::Proceed(window(Some(url))),
            None => match passing_gate(|| self.dispatch_action(window(None))) {
                Ok(outcome) => {
                    *opened.borrow_mut() = outcome.tab.clone();
                    Gated::Done(outcome)
                }
                Err(err) => Gated::Fail(err),
            },
        }
    }
}

pub fn plan_routed(
    state: &BrowserState,
    profile: Option<ProfileId>,
    open: Option<OpenAs>,
    window: Option<WindowId>,
    url: &str,
    batch: crate::links::Batch,
) -> LinkPlan {
    let profile = profile.unwrap_or_else(|| state.last_active_profile());
    let open = open.unwrap_or(if state.settings.open_links_in_little_ardia {
        OpenAs::LittleArdia
    } else {
        OpenAs::Tab
    });
    let open = if open == OpenAs::LittleArdia
        && (batch.len != 1 || !ardia_state::engines::is_web_page_url(url))
    {
        OpenAs::Tab
    } else {
        open
    };
    match open {
        OpenAs::Window => LinkPlan::NewWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile,
        },
        OpenAs::LittleArdia => LinkPlan::NewWindow {
            kind: ardia_state::windows::WindowKind::LittleArdia,
            profile,
        },
        OpenAs::Tab => match window.or_else(|| state.main_window_for(Some(&profile)).cloned()) {
            Some(window) => LinkPlan::NewTab {
                window,
                profile,
                group: None,
            },
            None => LinkPlan::NewWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sink;

    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn listening(connection: u64) {
        let writer: crate::control_events::Writer =
            std::sync::Arc::new(parking_lot::Mutex::new(Box::new(Sink)));
        crate::control_events::connected(connection, writer);
    }

    fn serial() -> crate::control_scope::Entered {
        crate::control_scope::ControlScope::isolated()
    }

    fn held_clock() -> (Clock, Instant) {
        let clock = Clock::default();
        let now = Instant::now();
        clock.set(move || now);
        (clock, now)
    }

    #[test]
    fn another_coordinators_first_hook_load_leaves_pending_decisions_alone() {
        let _serial = serial();
        let connection = 9_310_002;
        let (sender, _receiver) = oneshot::channel();
        with_desk(|desk| {
            desk.pending.insert(
                "kept-1".into(),
                Pending {
                    connection,
                    generation: 78,
                    hook: "Mine".into(),
                    revision: "r1".into(),
                    deadline: Instant::now() + Duration::from_secs(60),
                    clock: Clock::default(),
                    reply: Some(sender),
                },
            );
        });
        let other = crate::automation_rules::tests::coordinator_with_hooks(
            r#"{"hooks": [{"name": "Other", "on": "tab.opening", "match": ["*://other.test/*"], "run": ["/bin/cat"]}]}"#,
        );
        assert_eq!(other.1.loaded_hooks().len(), 1);
        let kept = with_desk(|desk| desk.pending.remove("kept-1").is_some());
        assert!(
            kept,
            "loading another folder's hooks never cancels this decision"
        );
    }

    #[test]
    fn an_answer_that_waits_for_the_desk_past_its_deadline_is_refused() {
        let _serial = serial();
        let scope = ControlScope::current();
        let connection = 9_310_001;
        let (sender, mut receiver) = oneshot::channel();
        with_desk(|desk| {
            desk.responders.insert(
                connection,
                Responder {
                    generation: 77,
                    served: vec![("Late".into(), "r1".into())],
                },
            );
            desk.pending.insert(
                "late-1".into(),
                Pending {
                    connection,
                    generation: 77,
                    hook: "Late".into(),
                    revision: "r1".into(),
                    deadline: std::time::Instant::now() + std::time::Duration::from_millis(150),
                    clock: Clock::default(),
                    reply: Some(sender),
                },
            );
        });
        let (held, holding) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            scope.run(|| {
                with_desk(|_| {
                    let _ = held.send(());
                    std::thread::sleep(std::time::Duration::from_millis(400));
                });
            });
        });
        holding.recv().expect("the desk is held");
        let answered = std::thread::spawn(move || {
            scope.run(|| {
                answer(
                    connection,
                    &json!({"decide": "late-1", "answer": {"url": "https://x.test/"}}),
                )
            })
        });
        holder.join().expect("holder");
        let answered = answered.join().expect("answer");
        with_desk(|desk| desk.responders.remove(&connection));
        assert!(answered.is_err(), "{answered:?}");
        assert!(!matches!(receiver.try_recv(), Ok(Some(Some(_)))));
    }

    fn hooks(doc: Value) -> Vec<HookSpec> {
        let read = parse_hooks_document(&doc);
        assert!(read.problems.is_empty(), "{:?}", read.problems);
        read.hooks
    }

    #[test]
    fn urls_are_read_strictly_and_fail_closed() {
        let parts = web_url("HTTPS://Example.COM:443/a?b=1#c").expect("reads");
        assert_eq!(format_url(&parts), "https://example.com/a?b=1#c");
        assert_eq!(origin_of(&parts), "https://example.com");
        for bad in [
            "https://evil.example\\@bank.example/",
            "https://user@bank.example/",
            "https://ex%61mple.com/",
            "http://127.1/",
            "http://0177.0.0.1/",
            "http://0x7f.0.0.1/",
            "http://2130706433/",
            "http://[::FFFF]/",
            "http://[0:0:0:0:0:0:0:1]/",
            "https://example.com:0443/",
            "https://example.com:0/",
            "https://example.com:65536/",
            "https://exa mple.com/",
            "ftp://example.com/",
            "https:///path",
        ] {
            assert!(web_url(bad).is_none(), "{bad}");
        }
        assert!(web_url("http://127.0.0.1:8080/").is_some());
        assert!(web_url("http://[::1]/").is_some());
        assert_eq!(canonical_ipv6("0:0:0:0:0:0:0:1").as_deref(), Some("::1"));
        assert_eq!(
            canonical_ipv6("2001:db8:0:0:1:0:0:1").as_deref(),
            Some("2001:db8::1:0:0:1")
        );
    }

    #[test]
    fn idn_hosts_become_punycode_and_anything_ambiguous_still_fails_closed() {
        let formatted = |href: &str| url_parts(href).map(|parts| format_url(&parts));
        for href in [
            "https://bücher.de/x",
            "https://BÜCHER.de/x",
            "https://xn--bcher-kva.de/x",
        ] {
            assert_eq!(
                formatted(href).as_deref(),
                Some("https://xn--bcher-kva.de/x"),
                "{href}"
            );
        }
        assert!(web_url("https://xn--bnk-sna.example/x").is_some());
        assert!(same_origin(
            "https://bücher.de/a",
            "https://xn--bcher-kva.de/b"
        ));
        assert!(pattern_matches(
            "https://*.xn--bcher-kva.de/*",
            "https://shop.bücher.de/x"
        ));
        assert!(pattern_matches(
            "https://bücher.de/*",
            "https://xn--bcher-kva.de/x"
        ));
        for href in [
            "https://straße.de/",
            "https://bücher。de/",
            "https://ｂücher.de/",
            "https://bü cher.de/",
            "https://bü%63her.de/",
            "https://аррӏе.com/",
            "https://evil.example\\@bücher.de/",
            "https://u@bücher.de/",
        ] {
            assert!(url_parts(href).is_none(), "{href}");
        }
    }

    #[test]
    fn rewrites_follow_templates_and_strip_only_on_the_same_origin() {
        let rules = [Rewrite {
            pattern: "*://example.com/*".into(),
            to: "{origin}{path}".into(),
        }];
        assert_eq!(
            rewrite_of(&rules, "https://example.com/a?utm=1#x"),
            Some(Some("https://example.com/a".into()))
        );
        assert_eq!(rewrite_of(&rules, "https://other.com/a"), None);
        let away = [Rewrite {
            pattern: "*://example.com/*".into(),
            to: "https://mirror.test{path}{query}".into(),
        }];
        assert_eq!(
            rewrite_of(&away, "https://example.com/p?q=1"),
            Some(Some("https://mirror.test/p?q=1".into()))
        );
        let unsafe_target = [Rewrite {
            pattern: "*://example.com/*".into(),
            to: "javascript:alert(1)".into(),
        }];
        assert_eq!(
            rewrite_of(&unsafe_target, "https://example.com/"),
            Some(None)
        );
        assert_eq!(
            rewrite_of(&rules, "https://evil.example\\@example.com/"),
            None
        );
    }

    #[test]
    fn decide_hooks_take_the_first_hook_that_applies_in_file_order() {
        let list = hooks(json!({"hooks": [
            {"name": "Strip", "on": "tab.opening", "match": ["*://a.test/*"], "rewrite": [{"match": "*://a.test/*", "to": "{origin}{path}"}]},
            {"name": "Block", "on": "tab.opening", "match": ["*://b.test/*"], "cancel": true},
            {"name": "Ask", "on": "tab.opening", "run": ["/bin/cat"]}
        ]}));
        let all = |_: &HookSpec| true;
        let decide = |url: &str| {
            deciding(
                &list,
                &all,
                "tab.opening",
                |h| opening_applies(h, url),
                |h| opening_rule(h, url),
            )
        };
        assert!(matches!(
            decide("https://a.test/x?y=1"),
            Some(Found::Verdict(Some(Opening::Url(u)))) if u == "https://a.test/x"
        ));
        assert!(matches!(
            decide("https://b.test/"),
            Some(Found::Verdict(Some(Opening::Cancel)))
        ));
        assert!(matches!(decide("https://c.test/"), Some(Found::Program(h)) if h.name == "Ask"));
        let none = |_: &HookSpec| false;
        assert!(
            deciding(
                &list,
                &none,
                "tab.opening",
                |_| true,
                |h| opening_rule(h, "https://a.test/")
            )
            .is_none()
        );
    }

    #[test]
    fn answers_are_read_like_the_old_app() {
        let url = "https://a.test/";
        assert_eq!(
            opening_answer(&json!({"cancel": true}), url),
            Some(Opening::Cancel)
        );
        assert_eq!(
            opening_answer(&json!({"url": "https://b.test"}), url),
            Some(Opening::Url("https://b.test/".into()))
        );
        assert_eq!(opening_answer(&json!({"url": url}), url), None);
        assert_eq!(
            opening_answer(&json!({"url": "file:///etc/passwd"}), url),
            None
        );
        assert_eq!(opening_answer(&json!([1]), url), None);
        assert_eq!(
            permission_answer(&json!({"permission": "deny"})),
            PermissionVerdict::Deny
        );
        assert_eq!(
            permission_answer(&json!({"permission": "allow"})),
            PermissionVerdict::Ask
        );
        let state = BrowserState::default();
        assert_eq!(
            link_answer(&state, &json!({"drop": true})),
            Some(LinkVerdict::Drop)
        );
        assert_eq!(link_answer(&state, &json!({"open": "boat"})), None);
        assert_eq!(link_answer(&state, &json!({"profile": "Nobody"})), None);
        assert_eq!(
            link_answer(&state, &json!({"open": "window"})),
            Some(LinkVerdict::Route {
                profile: None,
                open: Some(OpenAs::Window),
                window: None
            })
        );
        assert_eq!(
            program_data(
                &hooks(json!({"hooks": [{"name": "P", "on": "tab.opening", "run": ["/bin/cat"]}]}))
                    [0],
                json!({"url": "https://a.test/p?secret=1#f"})
            ),
            json!({"url": "https://a.test/p"})
        );
    }

    #[test]
    fn served_hooks_need_the_same_revision_in_hooks_json_and_one_server() {
        let file = json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "run": ["/bin/cat"]},
            {"name": "Log", "on": "tab.opened", "run": ["/bin/cat"]}
        ]});
        let _serial = serial();
        let (clock, _) = held_clock();
        listening(9001);
        let loaded = hooks(file.clone());
        let raws = file["hooks"].clone();
        let (served, revisions) = serve_hooks(9001, Some(&raws), &loaded).expect("served");
        assert_eq!(served, vec!["Ask".to_owned()]);
        assert_eq!(revisions["Ask"], json!(loaded[0].revision));
        let (other, _) = serve_hooks(9002, Some(&raws), &loaded).expect("served");
        assert!(other.is_empty());
        let edited = json!([{"name": "Ask", "on": "tab.opening", "run": ["/bin/echo"]}]);
        let (stale, _) = serve_hooks(9003, Some(&edited), &loaded).expect("served");
        assert!(stale.is_empty());
        assert_eq!(
            serve_hooks(9004, Some(&json!("x")), &loaded).expect_err("refused"),
            "hooks must be a list of at most 100 hooks from hooks.json"
        );
        assert_eq!(serving_connection(&loaded[0]), Some(9001));
        let asked = request(
            &clock,
            &loaded[0],
            "tab.opening",
            json!({"url": "https://a.test/"}),
        )
        .expect("asked");
        let wrong =
            answer(9002, &json!({"decide": asked.id, "answer": {}})).expect_err("not theirs");
        assert!(
            wrong
                .message
                .ends_with("(late, answered, cancelled or someone else's)")
        );
        assert_eq!(
            answer(
                9001,
                &json!({"decide": asked.id, "answer": {"cancel": true}})
            ),
            Ok(json!({"ok": true}))
        );
        let got = futures::executor::block_on(asked.answer).expect("answered");
        assert_eq!(got, Some(json!({"cancel": true})));
        let late = answer(9001, &json!({"decide": asked.id, "answer": {}})).expect_err("late");
        assert_eq!(late.code, "bad_request");
        let bad = request(&clock, &loaded[0], "tab.opening", json!({})).expect("asked");
        assert_eq!(
            answer(9001, &json!({"decide": bad.id, "answer": 3}))
                .expect_err("bad")
                .message,
            "answer must be an object, a list or null; Ardia used its default"
        );
        assert_eq!(
            futures::executor::block_on(bad.answer).expect("settled"),
            None
        );
        assert_eq!(
            answer(9001, &json!({})).expect_err("no id").message,
            "answer: Decide is required."
        );
        let dropped = request(&clock, &loaded[0], "tab.opening", json!({})).expect("asked");
        drop_responder(9001);
        assert_eq!(
            futures::executor::block_on(dropped.answer).expect("settled"),
            None
        );
        assert!(request(&clock, &loaded[0], "tab.opening", json!({})).is_none());
        for connection in [9002, 9003] {
            drop_responder(connection);
        }
        crate::control_events::closed(9001);
    }

    #[test]
    fn an_answer_past_its_deadline_is_refused_even_before_the_timer_runs() {
        let _serial = serial();
        let (clock, now) = held_clock();
        listening(9301);
        let loaded =
            hooks(json!({"hooks": [{"name": "Late", "on": "tab.opening", "run": ["/bin/cat"]}]}));
        let raws = json!([{"name": "Late", "on": "tab.opening", "run": ["/bin/cat"]}]);
        serve_hooks(9301, Some(&raws), &loaded).expect("served");
        let asked = request(&clock, &loaded[0], "tab.opening", json!({})).expect("asked");
        with_desk(|desk| {
            if let Some(pending) = desk.pending.get_mut(&asked.id) {
                pending.deadline = now;
            }
        });
        let late = answer(
            9301,
            &json!({"decide": asked.id, "answer": {"cancel": true}}),
        );
        assert!(late.is_err(), "{late:?}");
        assert_eq!(
            futures::executor::block_on(asked.answer).expect("settled"),
            None
        );
        drop_responder(9301);
        crate::control_events::closed(9301);
    }

    #[test]
    fn a_decision_past_its_deadline_uses_the_default() {
        let loaded =
            hooks(json!({"hooks": [{"name": "Slow", "on": "tab.opening", "run": ["/bin/cat"]}]}));
        let raws = json!([{"name": "Slow", "on": "tab.opening", "run": ["/bin/cat"]}]);
        let _serial = serial();
        listening(9101);
        serve_hooks(9101, Some(&raws), &loaded).expect("served");
        let asked =
            request(&Clock::default(), &loaded[0], "tab.opening", json!({})).expect("asked");
        assert_eq!(
            futures::executor::block_on(asked.answer).expect("settled"),
            None
        );
        assert!(answer(9101, &json!({"decide": asked.id})).is_err());
        drop_responder(9101);
        crate::control_events::closed(9101);
    }

    #[test]
    fn an_injected_clock_expires_a_decision_at_its_deadline() {
        let _serial = serial();
        let (clock, now) = held_clock();
        let connection = 9102;
        listening(connection);
        let raws = json!([{"name": "Slow", "on": "tab.opening", "run": ["/bin/cat"]}]);
        let loaded = hooks(json!({"hooks": raws}));
        serve_hooks(connection, Some(&raws), &loaded).expect("served");
        let asked = request(&clock, &loaded[0], "tab.opening", json!({})).expect("asked");
        let due = now + deadline_of("tab.opening");
        clock.set(move || due);
        assert_eq!(futures::executor::block_on(asked.answer), Ok(None));
        assert!(answer(connection, &json!({"decide": asked.id})).is_err());
        crate::control_events::closed(connection);
    }

    #[test]
    fn dropping_an_unanswered_decision_cancels_it_before_its_deadline() {
        let _serial = serial();
        let (clock, _) = held_clock();
        let connection = 9103;
        listening(connection);
        let raws = json!([{"name": "Ask", "on": "tab.opening", "run": ["/bin/cat"]}]);
        let loaded = hooks(json!({"hooks": raws}));
        serve_hooks(connection, Some(&raws), &loaded).expect("served");
        let asked = request(&clock, &loaded[0], "tab.opening", json!({})).expect("asked");
        drop(asked.answer);
        assert!(answer(connection, &json!({"decide": asked.id})).is_err());
        crate::control_events::closed(connection);
    }

    fn strict_web_target(target: &str) -> bool {
        let Ok(parsed) = url::Url::parse(target) else {
            return false;
        };
        matches!(parsed.scheme(), "http" | "https")
            && parsed.host_str().is_some_and(|h| !h.is_empty())
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && !target
                .chars()
                .any(|c| (c as u32) <= 0x20 || c == '\u{7f}' || c == '\\')
    }

    #[test]
    fn the_shared_hostile_inputs_never_open_route_or_answer_anything() {
        let _serial = serial();
        let (clock, _) = held_clock();
        listening(9201);
        let state = BrowserState::default();
        let loaded = hooks(
            json!({"hooks": [{"name": "Hostile", "on": "tab.opening", "run": ["/bin/cat"]}]}),
        );
        let raws = json!([{"name": "Hostile", "on": "tab.opening", "run": ["/bin/cat"]}]);
        serve_hooks(9201, Some(&raws), &loaded).expect("served");
        for raw in crate::control_ops::tests::shared_hostile_raw() {
            let asked = request(
                &clock,
                &loaded[0],
                "tab.opening",
                json!({"url": "https://a.test/"}),
            )
            .expect("asked");
            let line = format!(
                r#"{{"id":1,"method":"answer","params":{{"decide":"{}","answer":{raw}}}}}"#,
                asked.id
            );
            let parsed = crate::control_protocol::parse_request(line.as_bytes());
            let Ok(request) = parsed else {
                assert!(
                    serde_json::from_str::<Value>(&raw).is_err(),
                    "the wire refused {raw}, which is valid JSON"
                );
                cancel(&asked.id);
                let _ = futures::executor::block_on(asked.answer);
                continue;
            };
            let value = request.params.get("answer").cloned().unwrap_or(Value::Null);
            let answered = answer(9201, &request.params);
            let settled = futures::executor::block_on(asked.answer).expect("settled");
            match &value {
                Value::Null | Value::Object(_) | Value::Array(_) => {
                    assert!(answered.is_ok(), "{raw}");
                    assert_eq!(settled, Some(value.clone()));
                }
                _ => {
                    assert!(answered.is_err(), "{raw}");
                    assert_eq!(settled, None);
                }
            }
            assert!(answer(9201, &json!({ "decide": value })).is_err());
            assert!(
                answer(9201, &request.params).is_err(),
                "an answer is taken once"
            );
        }
        for value in crate::control_ops::tests::shared_hostile_values() {
            let text = value.as_str().unwrap_or_default();
            if let Some(Opening::Url(target)) =
                opening_answer(&json!({ "url": value }), "https://a.test/")
            {
                assert!(strict_web_target(&target), "{target:?}");
            }
            assert!(opening_answer(&value, "https://a.test/").is_none() || value.is_object());
            assert!(link_answer(&state, &json!({ "profile": value })).is_none());
            assert!(link_answer(&state, &json!({ "window": value })).is_none());
            assert!(
                link_answer(&state, &json!({ "open": value })).is_none()
                    || text == "tab"
                    || text == "window"
                    || text == "littleArdia"
            );
            if let Some(parts) = url_parts(text) {
                assert!(
                    !format_url(&parts)
                        .chars()
                        .any(|c| (c as u32) <= 0x20 || c == '\\')
                );
            }
            let _ = apply_template(text, "https://a.test/p?q#h");
            if let Some(Some(target)) = rewrite_of(
                &[Rewrite {
                    pattern: "*://a.test/*".into(),
                    to: text.into(),
                }],
                "https://a.test/",
            ) {
                assert!(strict_web_target(&target), "{text:?} -> {target:?}");
            }
            let rows = hook_provider_rows(
                &json!([{ "title": value, "url": value, "subtitle": value, "icon": value }]),
            );
            for row in rows {
                assert!(strict_web_target(&row.url), "{:?}", row.url);
                assert!(!row.title.trim().is_empty());
                assert!(row.icon.as_deref().is_none_or(|icon| {
                    icon.starts_with("http:")
                        || icon.starts_with("https:")
                        || icon.starts_with("sf:")
                }));
            }
            if let Some(folder) = download_answer(&json!({ "folder": value }), &[]) {
                let components = crate::download_mover::folder_components(&folder)
                    .expect("an answered folder is a plain folder under home");
                assert_eq!(components.first().map(String::as_str), Some("Downloads"));
                assert!(!folder.chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}'));
            }
            assert!(serve_hooks(9201, Some(&json!([value])), &loaded).is_err());
            serve_hooks(9201, Some(&raws), &loaded).expect("served again");
        }
        drop_responder(9201);
        crate::control_events::closed(9201);
    }

    #[test]
    fn hook_provider_rows_are_read_like_the_old_address_bar() {
        let long = "x".repeat(400);
        let mut many: Vec<Value> = vec![
            json!({"title": "Docs", "url": "HTTPS://Docs.Example.com:443/a?b#c", "subtitle": long, "icon": "sf:doc"}),
            json!({"title": "  ", "url": "https://blank.test/"}),
            json!({"title": "Script", "url": "javascript:alert(1)"}),
            json!({"title": "Icon", "url": "https://i.test/", "icon": "file:///etc/passwd"}),
            json!("text"),
        ];
        many.extend(
            (0..10).map(
                |i| json!({"title": format!("Row {i}"), "url": format!("https://r.test/{i}")}),
            ),
        );
        let rows = hook_provider_rows(&Value::Array(many));
        assert_eq!(rows.len(), MAX_HOOK_PROVIDER_ROWS);
        assert_eq!(rows[0].url, "https://docs.example.com/a?b#c");
        assert_eq!(rows[0].subtitle.as_deref().map(str::len), Some(300));
        assert_eq!(rows[0].icon.as_deref(), Some("sf:doc"));
        assert_eq!(rows[1].title, "Icon");
        assert_eq!(rows[1].icon, None);
        assert!(hook_provider_rows(&json!({"title": "x", "url": "https://a.test/"})).is_empty());
        assert_eq!(utf16_prefix("a\u{1F600}b", 2), "a");
    }

    #[test]
    fn permission_hooks_match_kinds_and_origin() {
        let list = hooks(json!({"hooks": [
            {"name": "NoCam", "on": "permission.requested", "kinds": ["camera"], "permission": "deny"}
        ]}));
        let all = |_: &HookSpec| true;
        let decide = |origin: &str, kinds: &[String]| {
            deciding(
                &list,
                &all,
                "permission.requested",
                |h| permission_applies(h, origin, kinds),
                permission_rule,
            )
        };
        assert!(matches!(
            decide("https://a.test", &["camera".into()]),
            Some(Found::Verdict(Some(PermissionVerdict::Deny)))
        ));
        assert!(decide("https://a.test", &["microphone".into()]).is_none());
    }

    #[test]
    fn download_hooks_pick_allowed_folders_like_the_old_app() {
        assert!(download_folder_allowed("~/Downloads", &[]));
        assert!(download_folder_allowed("~/Downloads/Sorted", &[]));
        for folder in [
            "/tmp",
            "~/",
            "~",
            "~/Downloads/",
            "~/Downloads/../Documents",
            "~/Downloads/./x",
            "~/Downloads//x",
            "~/Documents",
        ] {
            assert!(!download_folder_allowed(folder, &[]), "{folder}");
        }
        let approved = vec!["~/Docs/Finance".to_owned()];
        assert!(download_folder_allowed("~/Docs/Finance", &approved));
        assert!(download_folder_allowed("~/Docs/Finance/2026", &approved));
        assert!(!download_folder_allowed("~/Docs/FinanceX", &approved));
        assert!(!download_folder_allowed("~/Docs", &approved));

        let list = hooks(json!({"hooks": [
            {"name": "Pdfs", "on": "download.deciding", "match": ["*://a.test/*"], "folder": "~/Downloads/Pdfs"},
            {"name": "Bills", "on": "download.deciding", "match": ["*://b.test/*"], "folder": "~/Docs/Bills"},
            {"name": "Ask", "on": "download.deciding", "run": ["/bin/cat"]}
        ]}));
        let none = Approvals::default();
        assert!(hook_active(&none, &list[0]));
        assert!(!hook_active(&none, &list[1]));
        assert!(approved_download_folders(&list, &none).is_empty());
        let mut approvals = Approvals::default();
        for hook in &list {
            if let Some(rule) = approval_for(hook) {
                approvals.approve(rule, 1.0);
            }
        }
        assert_eq!(
            approved_download_folders(&list, &approvals),
            ["~/Docs/Bills"]
        );
        let active = |hook: &HookSpec| hook_active(&approvals, hook);
        let decide = |url: &str| {
            deciding(
                &list,
                &active,
                "download.deciding",
                |h| url_applies(h, url),
                download_rule,
            )
        };
        assert!(
            matches!(decide("https://a.test/x.pdf"), Some(Found::Verdict(Some(f))) if f == "~/Downloads/Pdfs")
        );
        assert!(
            matches!(decide("https://b.test/bill.pdf"), Some(Found::Verdict(Some(f))) if f == "~/Docs/Bills")
        );
        assert!(matches!(decide("https://c.test/"), Some(Found::Program(h)) if h.name == "Ask"));

        assert_eq!(
            download_answer(&json!({"folder": "~/Downloads/Sorted"}), &[]),
            Some("~/Downloads/Sorted".to_owned())
        );
        assert_eq!(
            download_answer(&json!({"folder": "~/Docs/Bills"}), &[]),
            None
        );
        assert_eq!(
            download_answer(
                &json!({"folder": "~/Docs/Bills/2026"}),
                &["~/Docs/Bills".to_owned()]
            ),
            Some("~/Docs/Bills/2026".to_owned())
        );
        assert_eq!(download_answer(&json!({"folder": 3}), &[]), None);
        assert_eq!(download_answer(&json!(["~/Downloads"]), &[]), None);

        let data = download_data(&DownloadAsk {
            url: "https://a.test/x.pdf?token=1".into(),
            filename: "x.pdf".into(),
            mime: "application/pdf".into(),
            size: 12.0,
            path: "/home/x.pdf".into(),
            profile: None,
        });
        assert_eq!(data["origin"], json!("https://a.test"));
        assert_eq!(
            program_data(&list[2], data)["url"],
            json!("https://a.test/x.pdf")
        );
        let blob = download_data(&DownloadAsk {
            url: "data:text/plain,hi".into(),
            filename: String::new(),
            mime: String::new(),
            size: 0.0,
            path: String::new(),
            profile: None,
        });
        assert_eq!(blob["origin"], Value::Null);
    }
}
