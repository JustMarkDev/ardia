use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ardia_engine::{BrowserEngine, EngineError};
use ardia_state::TabId;
use futures::future::Either;
use serde_json::{Value, json};

use super::devtools::{forget_inspection, inspection_events, watch_inspection};
use super::kit::{failed, now, tab_of};
use super::tab_engine::engine_tab;
use super::table::{Done, SocketMethod, method};
use super::targets::{STOPPED, Serving, timer};
use crate::control_scope::PerScope;
use crate::coordinator::AppCoordinator;

pub const BUDGET: Duration = Duration::from_millis(1400);
pub const WATCH_EVERY: Duration = Duration::from_secs(2);
const WATCH_FLOOR: Duration = Duration::from_millis(100);
const WATCH_AT_ONCE: usize = 4;
const ENGINE_SESSIONS: usize = 32;
const CLOSE_ROOM: Duration = Duration::from_millis(150);
const CHECK_EVERY: Duration = Duration::from_millis(50);
const SETTLE: Duration = Duration::from_millis(150);
const STEP_MS: u64 = 700;
const MAX_FRAMES: usize = 16;
const MAX_FRAME_TEXT: usize = 512;
const WORLD: &str = "ardia-challenge";
const POLICY_OFF: &str = "DevTools is turned off for this tab by your administrator";
const OWN_PAGE: &str = "Ardia's own and chrome:// pages can't be read";
const OWN_SCHEMES: &[&str] = &[
    "chrome:",
    "chrome-untrusted:",
    "chrome-search:",
    "devtools:",
    "ardia:",
];
const OPAQUE_SCHEMES: &[&str] = &["data:", "javascript:", "blob:", "filesystem:"];
pub const SHOWN: &str = "challenge.shown";
pub const CLEARED: &str = "challenge.cleared";

pub struct Frame {
    pub host: &'static str,
    pub path: &'static str,
    pub hash: Option<(&'static str, &'static str)>,
}

const fn frame(host: &'static str, path: &'static str) -> Frame {
    Frame {
        host,
        path,
        hash: None,
    }
}

const fn hashed(host: &'static str, key: &'static str, value: &'static str) -> Frame {
    Frame {
        host,
        path: "",
        hash: Some((key, value)),
    }
}

pub struct Provider {
    pub provider: &'static str,
    pub kind: &'static str,
    pub widgets: &'static [&'static str],
    pub iframes: &'static [Frame],
    pub frames: &'static [Frame],
    pub tokens: &'static [&'static str],
    pub solved: &'static [&'static str],
}

const RECAPTCHA_ANCHOR: &[Frame] = &[
    frame("google.com", "/recaptcha/api2/anchor"),
    frame("google.com", "/recaptcha/enterprise/anchor"),
    frame("recaptcha.net", "/recaptcha/api2/anchor"),
    frame("recaptcha.net", "/recaptcha/enterprise/anchor"),
];

const ARKOSE: &[Frame] = &[frame("arkoselabs.com", ""), frame("funcaptcha.com", "")];

pub const PROVIDERS: &[Provider] = &[
    Provider {
        provider: "cloudflare",
        kind: "interstitial",
        widgets: &[
            "#challenge-form",
            "#challenge-stage",
            "#challenge-running",
            "#cf-challenge-running",
            ".cf-browser-verification",
        ],
        iframes: &[],
        frames: &[],
        tokens: &[],
        solved: &["#challenge-success-text"],
    },
    Provider {
        provider: "recaptcha",
        kind: "image",
        widgets: &[
            "iframe[src*=\"/recaptcha/api2/bframe\"]",
            "iframe[src*=\"/recaptcha/enterprise/bframe\"]",
        ],
        iframes: &[
            frame("google.com", "/recaptcha/api2/bframe"),
            frame("google.com", "/recaptcha/enterprise/bframe"),
            frame("recaptcha.net", "/recaptcha/api2/bframe"),
            frame("recaptcha.net", "/recaptcha/enterprise/bframe"),
        ],
        frames: &[],
        tokens: &[
            "textarea[name=\"g-recaptcha-response\"]",
            "#g-recaptcha-response",
        ],
        solved: &[],
    },
    Provider {
        provider: "recaptcha",
        kind: "checkbox",
        widgets: &[
            "iframe[src*=\"/recaptcha/api2/anchor\"]:not([src*=\"size=invisible\"])",
            "iframe[src*=\"/recaptcha/enterprise/anchor\"]:not([src*=\"size=invisible\"])",
            ".g-recaptcha:not([data-size=\"invisible\"]):not(button):not(input)",
        ],
        iframes: RECAPTCHA_ANCHOR,
        frames: RECAPTCHA_ANCHOR,
        tokens: &[
            "textarea[name=\"g-recaptcha-response\"]",
            "#g-recaptcha-response",
        ],
        solved: &["#recaptcha-anchor[aria-checked=\"true\"]"],
    },
    Provider {
        provider: "hcaptcha",
        kind: "image",
        widgets: &["iframe[src*=\"hcaptcha.com\"][src*=\"frame=challenge\"]"],
        iframes: &[hashed("hcaptcha.com", "frame", "challenge")],
        frames: &[],
        tokens: &["textarea[name=\"h-captcha-response\"]"],
        solved: &[],
    },
    Provider {
        provider: "hcaptcha",
        kind: "checkbox",
        widgets: &[
            "iframe[src*=\"hcaptcha.com\"][src*=\"frame=checkbox\"]:not([src*=\"checkbox-invisible\"])",
            ".h-captcha:not([data-size=\"invisible\"]):not(button):not(input)",
        ],
        iframes: &[hashed("hcaptcha.com", "frame", "checkbox")],
        frames: &[hashed("hcaptcha.com", "frame", "checkbox")],
        tokens: &["textarea[name=\"h-captcha-response\"]"],
        solved: &["#checkbox[aria-checked=\"true\"]"],
    },
    Provider {
        provider: "turnstile",
        kind: "checkbox",
        widgets: &[
            "iframe[src*=\"challenges.cloudflare.com\"]",
            ".cf-turnstile",
        ],
        iframes: &[frame("challenges.cloudflare.com", "")],
        frames: &[frame(
            "challenges.cloudflare.com",
            "/cdn-cgi/challenge-platform",
        )],
        tokens: &["input[name=\"cf-turnstile-response\"]"],
        solved: &[],
    },
    Provider {
        provider: "geetest",
        kind: "slider",
        widgets: &[
            ".geetest_holder",
            ".geetest_captcha",
            ".geetest_panel_box",
            ".geetest_box_wrap",
            ".geetest_radar_btn",
        ],
        iframes: &[],
        frames: &[],
        tokens: &[
            "input[name=\"geetest_validate\"]",
            "input[name=\"captcha_output\"]",
        ],
        solved: &[".geetest_success", ".geetest_lock_success"],
    },
    Provider {
        provider: "arkose",
        kind: "puzzle",
        widgets: &[
            "iframe[src*=\"arkoselabs.com\"]",
            "iframe[src*=\"funcaptcha.com\"]",
            "#FunCaptcha",
        ],
        iframes: ARKOSE,
        frames: ARKOSE,
        tokens: &["input[name=\"fc-token\"]", "#FunCaptcha-Token"],
        solved: &[],
    },
];

const PROBE: &str = "((rows) => {\
const faded = (el) => { for (let up = el; up; up = up.parentElement) { if (Number(getComputedStyle(up).opacity) <= 0) { return true; } } return false; };\
const across = (low, high, room) => Math.min(high, room) - Math.max(low, 0);\
const seen = (el) => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el); \
return r.width > 1 && r.height > 1 && across(r.left, r.right, innerWidth) > 1 && across(r.top, r.bottom, innerHeight) > 1 \
&& s.visibility !== 'hidden' && s.display !== 'none' && !faded(el); };\
const full = (el) => typeof el.value === 'string' && el.value.trim().length > 0;\
const all = (scope, sels) => { const out = []; sels.forEach((sel) => scope.querySelectorAll(sel).forEach((el) => { if (!out.includes(el)) { out.push(el); } })); return out; };\
const roots = (sels) => { const found = all(document, sels); return found.filter((el) => !found.some((other) => other !== el && other.contains(el))); };\
const owns = (marker, el) => el.contains(marker) || marker.contains(el);\
const near = (row, el) => { for (let up = el.parentElement; up; up = up.parentElement) { const tokens = all(up, row.tokens); \
if (tokens.length > 0) { return roots(row.widgets).filter((w) => up.contains(w) || w.contains(up)).length === 1 && tokens.some(full); } } return false; };\
const at = (address, f) => { let u; try { u = new URL(address, location.href); } catch (e) { return false; } \
const host = u.hostname.toLowerCase(); if (host !== f.host && !host.endsWith('.' + f.host)) { return false; } \
if (!u.pathname.includes(f.path)) { return false; } \
return !f.hash || new URLSearchParams(u.hash.slice(1)).get(f.hash[0]) === f.hash[1]; };\
const ours = (row, el) => el.tagName !== 'IFRAME' || row.iframes.some((f) => at(el.src, f));\
const here = location.href;\
const INVISIBLE = ['size=invisible', 'frame=checkbox-invisible'];\
const roomy = innerWidth > 1 && innerHeight > 1;\
const shown = Array.from(document.querySelectorAll('iframe')).filter(seen).slice(0, 32).map((el) => el.src || 'about:blank');\
const hits = [];\
const solved = [];\
rows.forEach((row, index) => {\
const tokens = all(document, row.tokens);\
const lone = roots(row.widgets).length <= 1;\
const alone = lone && tokens.length <= 1;\
const markers = all(document, row.solved);\
const here_solved = (alone && tokens.some(full)) || ((lone || row.whole) && markers.length > 0);\
if (here_solved) { solved.push(index); }\
const widgets = [];\
row.widgets.forEach((sel) => document.querySelectorAll(sel).forEach((el) => { \
if (widgets.length < 8 && seen(el) && ours(row, el) && !widgets.some((w) => w === el || w.contains(el) || el.contains(w))) { widgets.push(el); } }));\
widgets.forEach((el) => { const r = el.getBoundingClientRect(); \
hits.push({ row: index, box: { x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height) }, \
frame: el.tagName === 'IFRAME' && el.src ? el.src : here, solved: near(row, el) || markers.some((marker) => owns(marker, el)) || here_solved }); });\
const framed = roomy && !INVISIBLE.some((part) => here.includes(part)) && row.frames.some((f) => at(here, f));\
if (framed) { hits.push({ row: index, box: null, frame: here, solved: here_solved }); }\
});\
return { url: here, hits, solved, shown };\
})";

fn frame_json(frames: &[Frame]) -> Value {
    Value::Array(
        frames
            .iter()
            .map(|f| {
                json!({
                    "host": f.host,
                    "path": f.path,
                    "hash": f.hash.map(|(key, value)| json!([key, value])),
                })
            })
            .collect(),
    )
}

fn probe_expression() -> String {
    let rows: Vec<Value> = PROVIDERS
        .iter()
        .map(|row| {
            json!({
                "widgets": row.widgets,
                "iframes": frame_json(row.iframes),
                "frames": frame_json(row.frames),
                "tokens": row.tokens,
                "solved": row.solved,
                "whole": row.kind == "interstitial",
            })
        })
        .collect();
    format!("{PROBE}({})", Value::Array(rows))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub row: Option<usize>,
    pub solved: bool,
    pub frame: Option<String>,
    pub area: Option<Value>,
    pub skipped: Vec<&'static str>,
    pub stale: bool,
    pub partial: bool,
    pub reason: Option<&'static str>,
    pub frames: usize,
}

impl Found {
    fn because(reason: &'static str) -> Self {
        Self {
            reason: Some(reason),
            ..Self::default()
        }
    }

    fn own_page() -> Self {
        Self {
            reason: Some("webui"),
            skipped: vec!["webui"],
            ..Self::default()
        }
    }

    fn navigated(frames: usize) -> Self {
        Self {
            stale: true,
            reason: Some("navigated"),
            frames,
            ..Self::default()
        }
    }

    pub fn provider(&self) -> Option<&'static Provider> {
        self.row.and_then(|row| PROVIDERS.get(row))
    }

    pub fn present(&self) -> bool {
        self.provider().is_some()
    }

    pub fn state(&self) -> Option<&'static str> {
        self.provider()
            .map(|_| if self.solved { "solved" } else { "open" })
    }

    pub fn answer(&self, tab: &TabId, took: Duration) -> Value {
        let row = self.provider();
        json!({
            "tab": tab.as_str(),
            "present": self.present(),
            "provider": row.map(|r| r.provider),
            "kind": row.map(|r| r.kind),
            "state": self.state(),
            "frame": self.frame.as_deref().map(frame_address),
            "box": self.area,
            "frames": self.frames,
            "skipped": self.skipped,
            "stale": self.stale,
            "reason": self.reason,
            "tookMs": took.as_millis() as u64,
        })
    }

    fn settles(&self) -> bool {
        !self.stale && matches!(self.reason, None | Some("webui") | Some("policy"))
    }
}

pub fn frame_address(url: &str) -> String {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(scheme) = OPAQUE_SCHEMES.iter().find(|s| lower.starts_with(**s)) {
        return (*scheme).to_owned();
    }
    let bare = match url::Url::parse(trimmed) {
        Ok(mut parsed) => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        Err(_) => trimmed.to_owned(),
    };
    bare.chars().take(MAX_FRAME_TEXT).collect()
}

#[derive(Clone, PartialEq, Eq)]
struct Address {
    full: String,
    bare: String,
    origin: String,
}

fn address_of(url: &str) -> Option<Address> {
    let mut parsed = url::Url::parse(url.trim()).ok()?;
    if !matches!(parsed.origin(), url::Origin::Tuple(..)) {
        let opaque = format!("{}:", parsed.scheme());
        return Some(Address {
            full: opaque.clone(),
            bare: opaque.clone(),
            origin: opaque,
        });
    }
    let full = parsed.to_string();
    parsed.set_fragment(None);
    Some(Address {
        full,
        bare: parsed.to_string(),
        origin: parsed.origin().ascii_serialization(),
    })
}

fn visible_frames(frames: &[Value]) -> Vec<bool> {
    let mut visible: Vec<bool> = frames
        .iter()
        .map(|facts| facts["top"].as_bool() == Some(true))
        .collect();
    let read: Vec<Option<Address>> = frames
        .iter()
        .zip(&visible)
        .map(|(facts, top)| facts["url"].as_str().filter(|_| !*top).and_then(address_of))
        .collect();
    let lone = |key: fn(&Address) -> &String, address: &Address, shown: &[Address]| {
        shown.iter().filter(|s| key(s) == key(address)).count() == 1
            && read
                .iter()
                .flatten()
                .filter(|r| key(r) == key(address))
                .count()
                == 1
    };
    loop {
        let shown: Vec<Address> = frames
            .iter()
            .zip(&visible)
            .filter(|(_, seen)| **seen)
            .flat_map(|(facts, _)| facts["shown"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .filter_map(address_of)
            .collect();
        let mut grew = false;
        for (address, seen) in read.iter().zip(visible.iter_mut()) {
            let Some(address) = address.as_ref().filter(|_| !*seen) else {
                continue;
            };
            if shown.iter().any(|s| s.full == address.full)
                || lone(|a| &a.bare, address, &shown)
                || lone(|a| &a.origin, address, &shown)
            {
                *seen = true;
                grew = true;
            }
        }
        if !grew {
            return visible;
        }
    }
}

struct Candidate {
    row: usize,
    frame: Option<String>,
    area: Option<Value>,
}

pub fn merged(frames: &[Value]) -> Found {
    let mut found = Found {
        frames: frames.len(),
        ..Found::default()
    };
    let visible = visible_frames(frames);
    let mut solved: HashSet<(&'static str, String)> = HashSet::new();
    let mut inside: HashMap<(&'static str, String), usize> = HashMap::new();
    let mut open_inside: HashSet<(&'static str, String)> = HashSet::new();
    let mut candidates: Vec<Candidate> = Vec::new();
    for (facts, _) in frames.iter().zip(&visible).filter(|(_, seen)| **seen) {
        let here: HashSet<usize> = facts["solved"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|index| index.as_u64().map(|i| i as usize))
            .collect();
        for hit in facts["hits"].as_array().into_iter().flatten() {
            let Some(row) = hit["row"]
                .as_u64()
                .map(|i| i as usize)
                .filter(|i| *i < PROVIDERS.len())
            else {
                continue;
            };
            let frame = hit["frame"].as_str().map(str::to_owned);
            let marked = hit["solved"].as_bool() == Some(true) || here.contains(&row);
            if let Some(frame) = frame.as_ref() {
                let key = (PROVIDERS[row].provider, frame.clone());
                if facts["url"].as_str() == Some(frame.as_str()) {
                    *inside.entry(key.clone()).or_default() += 1;
                    if !marked {
                        open_inside.insert(key.clone());
                    }
                }
                if marked {
                    solved.insert(key);
                }
            }
            let area = hit.get("box").filter(|b| b.is_object()).cloned();
            match candidates
                .iter_mut()
                .find(|kept| kept.row == row && kept.frame == frame)
            {
                Some(kept) => kept.area = kept.area.take().or(area),
                None => candidates.push(Candidate { row, frame, area }),
            }
        }
    }
    let is_solved = |candidate: &Candidate| {
        candidate.frame.as_ref().is_some_and(|frame| {
            let key = (PROVIDERS[candidate.row].provider, frame.clone());
            let shared = inside.get(&key).is_some_and(|count| *count > 1);
            solved.contains(&key) && !(shared && open_inside.contains(&key))
        })
    };
    let best = candidates
        .iter()
        .enumerate()
        .min_by_key(|(order, candidate)| (is_solved(candidate), candidate.row, *order))
        .map(|(_, candidate)| candidate);
    if let Some(best) = best {
        found.row = Some(best.row);
        found.solved = is_solved(best);
        found.frame = best.frame.clone();
        found.area = best.area.clone().or_else(|| {
            candidates
                .iter()
                .filter(|other| {
                    other.row != best.row
                        && PROVIDERS[other.row].provider == PROVIDERS[best.row].provider
                })
                .find_map(|other| other.area.clone())
        });
    }
    found
}

fn own_page(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    OWN_SCHEMES.iter().any(|scheme| lower.starts_with(scheme))
}

fn fresh_owner() -> String {
    with_book(|book| {
        book.owners += 1;
        format!("challenge-{}", book.owners)
    })
}

enum Refusal {
    Policy,
    OwnPage,
    Other,
}

fn refusal(problem: &EngineError) -> Refusal {
    match problem {
        EngineError::Service { message, .. } if message == POLICY_OFF => Refusal::Policy,
        EngineError::Service { message, .. } if message == OWN_PAGE => Refusal::OwnPage,
        _ => Refusal::Other,
    }
}

struct Session {
    engine: std::sync::Arc<dyn BrowserEngine>,
    profile: String,
    owner: String,
    session: i64,
}

impl Session {
    async fn open(
        c: &AppCoordinator,
        tab: &TabId,
        read_by: Instant,
        deadline: Instant,
    ) -> Result<Self, Box<Found>> {
        let (Some(engine), Some(target)) = (c.engine(), engine_tab(c, tab)) else {
            return Err(Box::new(Found::because("nopage")));
        };
        let owner = fresh_owner();
        let losses_seen = super::devtools::losses();
        let open = json!({ "tab": target.chrome_tab, "owner": owner, "scope": "full" });
        let opening =
            engine.call_service("ac_cli_devtools_open", &target.profile, &open.to_string());
        let left = read_by.saturating_duration_since(Instant::now());
        let opened = match futures::future::select(opening, timer(left)).await {
            Either::Left((Ok(opened), _)) => opened,
            Either::Left((Err(problem), _)) => {
                return Err(Box::new(match refusal(&problem) {
                    Refusal::Policy => Found::because("policy"),
                    Refusal::OwnPage => Found::own_page(),
                    Refusal::Other => Found::because("failed"),
                }));
            }
            Either::Right((_, opening)) => {
                let late_owner = owner.clone();
                let profile = target.profile.clone();
                c.spawn(async move {
                    let Ok(opened) = opening.await else {
                        return;
                    };
                    if let Some(session) = opened.get("session").and_then(Value::as_i64) {
                        let close = json!({ "session": session, "owner": late_owner });
                        drop(engine.call_service(
                            "ac_cli_devtools_close",
                            &profile,
                            &close.to_string(),
                        ));
                    }
                });
                return Err(Box::new(Found::because("timeout")));
            }
        };
        let session = opened.get("session").and_then(Value::as_i64).unwrap_or(0);
        watch_inspection(session, &target.profile, &owner);
        let held = Self {
            engine,
            profile: target.profile,
            owner,
            session,
        };
        let alive = Box::pin(super::devtools::opened_alive(
            held.engine.as_ref(),
            session,
            &held.owner,
            &held.profile,
            losses_seen,
        ));
        let left = read_by.saturating_duration_since(Instant::now());
        let lost = match futures::future::select(alive, timer(left)).await {
            Either::Left((true, _)) => None,
            Either::Left((false, _)) => Some("closed"),
            Either::Right(_) => Some("timeout"),
        };
        if let Some(reason) = lost {
            held.close(deadline).await;
            return Err(Box::new(Found::because(reason)));
        }
        Ok(held)
    }

    async fn send(
        &self,
        method: &str,
        params: Value,
        child: Option<&str>,
    ) -> Result<Value, EngineError> {
        let mut args = json!({
            "session": self.session,
            "owner": self.owner,
            "method": method,
            "params": params,
            "timeoutMs": STEP_MS,
        });
        if let Some(child) = child {
            args["sessionId"] = json!(child);
        }
        let reply = self
            .engine
            .call_service("ac_cli_devtools_send", &self.profile, &args.to_string())
            .await?;
        Ok(reply.get("result").cloned().unwrap_or(json!({})))
    }

    async fn close(self, deadline: Instant) {
        forget_inspection(self.session);
        let close = json!({ "session": self.session, "owner": self.owner });
        let closing =
            self.engine
                .call_service("ac_cli_devtools_close", &self.profile, &close.to_string());
        let left = deadline.saturating_duration_since(Instant::now());
        let _ = futures::future::select(closing, timer(left)).await;
    }
}

struct FrameRef {
    id: String,
    url: String,
}

fn frames_of(tree: &Value, out: &mut Vec<FrameRef>) {
    let frame = &tree["frame"];
    if let Some(id) = frame["id"].as_str() {
        out.push(FrameRef {
            id: id.to_owned(),
            url: frame["url"].as_str().unwrap_or_default().to_owned(),
        });
    }
    for child in tree["childFrames"].as_array().into_iter().flatten() {
        frames_of(child, out);
    }
}

fn loader_of(tree: &Value) -> Option<String> {
    tree.pointer("/frameTree/frame/loaderId")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[derive(Default)]
struct Read {
    facts: Vec<Value>,
    skipped: Vec<&'static str>,
    policy: bool,
    blind: bool,
    partial: bool,
    attempts: usize,
}

impl Read {
    fn skip(&mut self, why: &'static str) {
        if !self.skipped.contains(&why) {
            self.skipped.push(why);
        }
    }

    fn unread(&mut self) {
        self.partial = true;
        self.skip("unread");
    }

    fn spent(&mut self) -> bool {
        if self.attempts < MAX_FRAMES {
            return false;
        }
        self.partial = true;
        self.skip("frames");
        true
    }

    fn note(&mut self, problem: &EngineError, top: bool) {
        match refusal(problem) {
            Refusal::Policy => self.policy = true,
            Refusal::OwnPage => self.skip("webui"),
            Refusal::Other if top => self.blind = true,
            Refusal::Other => self.unread(),
        }
    }
}

async fn read_session(
    session: &Session,
    child: Option<&str>,
    expression: &str,
    read: &mut Read,
) -> Option<String> {
    if read.spent() {
        return None;
    }
    let tree = match session.send("Page.getFrameTree", json!({}), child).await {
        Ok(tree) => tree,
        Err(problem) => {
            read.note(&problem, child.is_none());
            return None;
        }
    };
    let loader = loader_of(&tree);
    let mut frames = Vec::new();
    frames_of(&tree["frameTree"], &mut frames);
    for (index, frame) in frames.into_iter().enumerate() {
        if own_page(&frame.url) {
            read.skip("webui");
            continue;
        }
        if read.spent() {
            break;
        }
        read.attempts += 1;
        let top = child.is_none() && index == 0;
        if !read_frame(session, child, expression, &frame, top, read).await {
            if top {
                read.blind = true;
            } else {
                read.unread();
            }
        }
    }
    loader
}

async fn read_frame(
    session: &Session,
    child: Option<&str>,
    expression: &str,
    frame: &FrameRef,
    top: bool,
    read: &mut Read,
) -> bool {
    let world = session
        .send(
            "Page.createIsolatedWorld",
            json!({ "frameId": frame.id, "worldName": WORLD, "grantUniveralAccess": false }),
            child,
        )
        .await;
    let context = match world {
        Ok(world) => world["executionContextId"].as_i64(),
        Err(problem) => {
            read.note(&problem, false);
            None
        }
    };
    let Some(context) = context else {
        return false;
    };
    let evaluated = session
        .send(
            "Runtime.evaluate",
            json!({ "expression": expression, "contextId": context, "returnByValue": true }),
            child,
        )
        .await;
    match evaluated {
        Ok(answer) if answer.get("exceptionDetails").is_none() => {
            match answer.pointer("/result/value").filter(|v| v.is_object()) {
                Some(facts) => {
                    let mut facts = facts.clone();
                    facts["top"] = json!(top);
                    read.facts.push(facts);
                    true
                }
                None => false,
            }
        }
        Ok(_) => false,
        Err(problem) => {
            read.note(&problem, false);
            false
        }
    }
}

fn attached_children(session: i64) -> Vec<(String, String)> {
    let mut children = Vec::new();
    for (method, params) in inspection_events(session).unwrap_or_default() {
        if method != "Target.attachedToTarget" {
            continue;
        }
        let info = &params["targetInfo"];
        if info["type"].as_str() != Some("iframe") {
            continue;
        }
        if let Some(child) = params["sessionId"].as_str() {
            children.push((
                child.to_owned(),
                info["url"].as_str().unwrap_or_default().to_owned(),
            ));
        }
    }
    children
}

async fn read_all(session: &Session, expression: &str) -> Found {
    let mut read = Read::default();
    let auto = session
        .send(
            "Target.setAutoAttach",
            json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true }),
            None,
        )
        .await;
    if let Err(problem) = &auto {
        read.note(problem, false);
    }
    if read.policy {
        return Found::because("policy");
    }
    let (before, _) = futures::join!(
        read_session(session, None, expression, &mut read),
        timer(SETTLE)
    );
    for (child, url) in attached_children(session.session) {
        if own_page(&url) {
            read.skip("webui");
            continue;
        }
        if read.spent() {
            break;
        }
        read_session(session, Some(&child), expression, &mut read).await;
    }
    if read.policy {
        return Found::because("policy");
    }
    let after = session
        .send("Page.getFrameTree", json!({}), None)
        .await
        .ok()
        .and_then(|tree| loader_of(&tree));
    let mut found = merged(&read.facts);
    found.skipped = read.skipped;
    found.partial = read.partial;
    if read.blind {
        return Found {
            skipped: found.skipped,
            frames: found.frames,
            ..Found::because("failed")
        };
    }
    if before.is_some() && after.is_some() && before != after {
        return Found::navigated(found.frames);
    }
    found
}

async fn until_unwanted(wanted: &dyn Fn() -> bool) {
    while wanted() {
        let _ = timer(CHECK_EVERY).await;
    }
}

async fn look_with(
    c: &AppCoordinator,
    tab: &TabId,
    deadline: Instant,
    wanted: &dyn Fn() -> bool,
) -> Found {
    let state = now(c);
    let Some(listed) = state.tab(tab.as_str()) else {
        return Found::because("closed");
    };
    if own_page(&listed.url) {
        return Found::own_page();
    }
    if !wanted() {
        return Found::because("stopped");
    }
    let url_before = listed.url.clone();
    let read_by = deadline.checked_sub(CLOSE_ROOM).unwrap_or(deadline);
    let mut found = match Session::open(c, tab, read_by, deadline).await {
        Ok(session) => {
            let found = if wanted() {
                let left = read_by.saturating_duration_since(Instant::now());
                let expression = probe_expression();
                let reading = Box::pin(read_all(&session, &expression));
                let stop = futures::future::select(timer(left), Box::pin(until_unwanted(wanted)));
                match futures::future::select(reading, stop).await {
                    Either::Left((found, _)) => found,
                    Either::Right((Either::Left(_), _)) => Found::because("timeout"),
                    Either::Right((Either::Right(_), _)) => Found::because("stopped"),
                }
            } else {
                Found::because("stopped")
            };
            session.close(deadline).await;
            found
        }
        Err(found) => *found,
    };
    if !wanted() {
        found = Found::because("stopped");
    }
    let Some(url_after) = now(c).tab(tab.as_str()).map(|t| t.url.clone()) else {
        return Found::because("closed");
    };
    let moved = url_after != url_before || committed_while_probing(tab);
    if moved && !found.stale {
        found = Found::navigated(found.frames);
    }
    found
}

fn count_explicit(found: &Found) {
    ardia_telemetry::counts::count("cli_challenge_probes");
    if found.present() {
        ardia_telemetry::counts::count("cli_challenge_found");
    }
    if found.reason == Some("policy") {
        ardia_telemetry::counts::count("cli_challenge_policy");
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub provider: &'static str,
    pub kind: &'static str,
    pub state: &'static str,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    row: usize,
    document: u64,
}

#[derive(Default)]
struct Book {
    seen: HashMap<TabId, Seen>,
    open: HashMap<TabId, Shown>,
    documents: HashMap<TabId, u64>,
    watching: bool,
    probing: HashSet<TabId>,
    committed: HashSet<TabId>,
    owners: u64,
    watch_looks: usize,
}

static BOOK: PerScope<Book> = PerScope::new();

fn with_book<R>(run: impl FnOnce(&mut Book) -> R) -> R {
    BOOK.with(run)
}

pub fn seen(tab: &str) -> Option<Seen> {
    with_book(|book| book.seen.get(&TabId::new(tab)).cloned())
}

pub fn seen_row(tab: &str) -> Value {
    match seen(tab) {
        Some(seen) => json!({
            "provider": seen.provider,
            "kind": seen.kind,
            "state": seen.state,
            "seenAt": seen.at,
        }),
        None => Value::Null,
    }
}

pub fn navigated(tab: &TabId) {
    with_book(|book| {
        book.seen.remove(tab);
        *book.documents.entry(tab.clone()).or_default() += 1;
        if book.probing.contains(tab) {
            book.committed.insert(tab.clone());
        }
    });
}

fn committed_while_probing(tab: &TabId) -> bool {
    with_book(|book| book.committed.contains(tab))
}

fn same_provider(one: usize, other: usize) -> bool {
    PROVIDERS[one].provider == PROVIDERS[other].provider
}

fn event_of(row: usize, state: Option<&'static str>) -> Value {
    json!({ "provider": PROVIDERS[row].provider, "kind": PROVIDERS[row].kind, "state": state })
}

fn transitions(tab: &TabId, found: &Found) -> Vec<(&'static str, Value)> {
    if !found.settles() || (found.partial && !found.present()) {
        return Vec::new();
    }
    let row = found.provider();
    with_book(|book| {
        match row {
            Some(row) => {
                book.seen.insert(
                    tab.clone(),
                    Seen {
                        provider: row.provider,
                        kind: row.kind,
                        state: found.state().unwrap_or("open"),
                        at: ardia_state::store::now_ms(),
                    },
                );
            }
            None => {
                book.seen.remove(tab);
            }
        }
        let document = book.documents.get(tab).copied().unwrap_or_default();
        let open = found
            .row
            .filter(|_| !found.solved)
            .map(|row| Shown { row, document });
        let was = book.open.get(tab).copied();
        let mut out = Vec::new();
        match (open, was) {
            (Some(now), Some(was)) if now == was => {}
            (Some(now), was) => {
                if let Some(was) = was.filter(|was| !same_provider(was.row, now.row)) {
                    out.push((CLEARED, event_of(was.row, None)));
                }
                book.open.insert(tab.clone(), now);
                out.push((SHOWN, event_of(now.row, Some("open"))));
            }
            (None, Some(was)) => {
                book.open.remove(tab);
                let extra = match found.row {
                    Some(row) if same_provider(row, was.row) => event_of(row, found.state()),
                    _ => event_of(was.row, None),
                };
                out.push((CLEARED, extra));
            }
            (None, None) => {}
        }
        out
    })
}

pub fn record(tab: &TabId, found: &Found) {
    for (name, extra) in transitions(tab, found) {
        ardia_telemetry::counts::count(if name == SHOWN {
            "cli_challenge_shown"
        } else {
            "cli_challenge_cleared"
        });
        crate::control_events::note_challenge(tab, name, extra);
    }
}

pub fn remembers(tab: &str) -> bool {
    let tab = TabId::new(tab);
    with_book(|book| {
        book.seen.contains_key(&tab)
            || book.open.contains_key(&tab)
            || book.documents.contains_key(&tab)
    })
}

pub fn forget_closed(state: &ardia_state::BrowserState) {
    with_book(|book| {
        book.seen.retain(|tab, _| state.tab(tab.as_str()).is_some());
        book.open.retain(|tab, _| state.tab(tab.as_str()).is_some());
        book.documents
            .retain(|tab, _| state.tab(tab.as_str()).is_some());
    });
}

fn watching_wanted() -> bool {
    crate::control_events::wanted(SHOWN) || crate::control_events::wanted(CLEARED)
}

fn watched_tabs(c: &AppCoordinator) -> Vec<TabId> {
    let state = now(c);
    let mut tabs: Vec<TabId> = crate::control_tabs::holds_left()
        .into_iter()
        .map(|held| held.tab)
        .collect();
    for tab in super::devtools::attached_tabs() {
        let tab = TabId::new(tab);
        if !tabs.contains(&tab) {
            tabs.push(tab);
        }
    }
    tabs.retain(|tab| crate::control_methods::eligible_tab(&state, tab.as_str()));
    tabs
}

fn handed_over(c: &AppCoordinator, tab: &TabId) -> bool {
    c.handoff_card(tab).is_some_and(|card| !card.collapsed)
}

fn watch_wanted(c: &AppCoordinator, tab: &TabId) -> bool {
    watching_wanted() && !handed_over(c, tab) && watched_tabs(c).contains(tab)
}

struct WatchGuard;

impl Drop for WatchGuard {
    fn drop(&mut self) {
        with_book(|book| book.watching = false);
    }
}

struct ProbeGuard(TabId);

impl Drop for ProbeGuard {
    fn drop(&mut self) {
        with_book(|book| {
            book.probing.remove(&self.0);
            book.committed.remove(&self.0);
        });
    }
}

fn try_claim_probe(tab: &TabId) -> Option<ProbeGuard> {
    with_book(|book| {
        let claimed = book.probing.insert(tab.clone());
        if claimed {
            book.committed.remove(tab);
        }
        claimed
    })
    .then(|| ProbeGuard(tab.clone()))
}

fn watch_slots(watch_looks: usize, live_sessions: usize, probing: usize) -> usize {
    WATCH_AT_ONCE
        .saturating_sub(watch_looks)
        .min(ENGINE_SESSIONS.saturating_sub(live_sessions + probing))
}

struct WatchLook;

impl WatchLook {
    fn take() -> Self {
        with_book(|book| book.watch_looks += 1);
        Self
    }
}

impl Drop for WatchLook {
    fn drop(&mut self) {
        with_book(|book| book.watch_looks = book.watch_looks.saturating_sub(1));
    }
}

fn free_watch_slots() -> usize {
    let live = super::devtools::live_sessions();
    with_book(|book| watch_slots(book.watch_looks, live, book.probing.len()))
}

fn due_in_turn(tabs: Vec<TabId>, due: &HashMap<TabId, Instant>, now: Instant) -> Vec<TabId> {
    let mut ready: Vec<(Option<Instant>, usize, TabId)> = tabs
        .into_iter()
        .enumerate()
        .filter_map(|(order, tab)| {
            let at = due.get(&tab).copied();
            at.is_none_or(|at| at <= now).then_some((at, order, tab))
        })
        .collect();
    ready.sort_by_key(|(at, order, _)| (*at, *order));
    ready.into_iter().map(|(_, _, tab)| tab).collect()
}

fn next_wake(due: &HashMap<TabId, Instant>) -> Duration {
    let now = Instant::now();
    due.values()
        .min()
        .map_or(WATCH_EVERY, |at| at.saturating_duration_since(now))
        .clamp(WATCH_FLOOR, WATCH_EVERY)
}

pub fn watch(c: &AppCoordinator) {
    if !watching_wanted() {
        return;
    }
    let running = with_book(|book| {
        let running = std::mem::replace(&mut book.watching, true);
        if !running {
            book.open.clear();
        }
        running
    });
    if running {
        return;
    }
    let weak = c.weak();
    c.spawn(async move {
        let _watching = WatchGuard;
        let mut due: HashMap<TabId, Instant> = HashMap::new();
        let mut waiting = false;
        loop {
            let _ = timer(if waiting {
                WATCH_FLOOR
            } else {
                next_wake(&due)
            })
            .await;
            let Some(c) = weak.upgrade() else {
                break;
            };
            if !watching_wanted() {
                break;
            }
            forget_closed(&now(&c));
            let tabs = watched_tabs(&c);
            due.retain(|tab, _| tabs.contains(tab));
            let started = Instant::now();
            waiting = false;
            for tab in due_in_turn(tabs, &due, started) {
                if free_watch_slots() == 0 {
                    waiting = true;
                    break;
                }
                due.insert(tab.clone(), started + WATCH_EVERY);
                if !watch_wanted(&c, &tab) {
                    continue;
                }
                let Some(probe) = try_claim_probe(&tab) else {
                    continue;
                };
                let look = WatchLook::take();
                let weak = c.weak();
                c.spawn(async move {
                    let _look = look;
                    let Some(c) = weak.upgrade() else {
                        return;
                    };
                    let wanted = || watch_wanted(&c, &tab);
                    let found = look_with(&c, &tab, started + BUDGET, &wanted).await;
                    if wanted() {
                        record(&tab, &found);
                    }
                    drop(probe);
                });
            }
        }
    });
}

fn challenge(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = now(c);
    let tab = match tab_of(&state, params.get("tab")) {
        Ok(tab) => tab.id.clone(),
        Err(problem) => return done(Err(problem)),
    };
    let serving = Serving::new(c, connection, "tabs.challenge");
    let weak = c.weak();
    c.spawn(async move {
        let started = Instant::now();
        let deadline = started + BUDGET;
        let probe = loop {
            if let Some(guard) = try_claim_probe(&tab) {
                break Some(guard);
            }
            if Instant::now() >= deadline {
                break None;
            }
            let _ = timer(Duration::from_millis(50)).await;
            if let Err(problem) = serving.still() {
                return done(Err(problem));
            }
        };
        let Some(_probe) = probe else {
            let found = Found::because("timeout");
            count_explicit(&found);
            return done(Ok(found.answer(&tab, started.elapsed())));
        };
        if let Err(problem) = serving.still() {
            return done(Err(problem));
        }
        let Some(coordinator) = weak.upgrade() else {
            return done(Err(failed(STOPPED)));
        };
        let wanted = || serving.serving();
        let found = look_with(&coordinator, &tab, deadline, &wanted).await;
        if let Err(problem) = serving.still() {
            return done(Err(problem));
        }
        count_explicit(&found);
        record(&tab, &found);
        drop(_probe);
        forget_closed(&now(&coordinator));
        drop(coordinator);
        done(Ok(found.answer(&tab, started.elapsed())))
    });
}

pub const METHODS: &[SocketMethod] = &[method! {
    "tabs.challenge", false, Later(challenge) wait Some(Duration::from_secs(10)), "{tab, present, provider, kind, state, frame, box, frames, skipped, stale, reason, tookMs}",
    "Whether a known bot challenge is on a tab: reCAPTCHA, hCaptcha, Cloudflare Turnstile, Cloudflare's managed interstitial, GeeTest or Arkose, in the page or its iframes. Ardia looks in an isolated world the page can't see and changes nothing; it never solves one. present: false when none is known, with reason policy when an administrator turned DevTools off, webui for Ardia's own and chrome:// pages, nopage for a tab with no page, closed when the tab closed, timeout or failed. stale: true with reason navigated when the tab navigated while Ardia looked. state is open, or solved once the provider's answer token is filled. Hand an open one to the person with tabs.handoff",
    json!({ "type": "object", "properties": {
        "tab": { "type": "string", "description": "A tab id from windows or tabs.list" }
    }, "required": ["tab"], "additionalProperties": false })
}];

#[cfg(test)]
#[path = "challenge_probe_tests.rs"]
mod probe_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn row_of(provider: &str, kind: &str) -> usize {
        PROVIDERS
            .iter()
            .position(|row| row.provider == provider && row.kind == kind)
            .expect("a row")
    }

    #[test]
    fn every_provider_is_in_the_table_and_every_row_is_plain_data() {
        let providers: HashSet<&str> = PROVIDERS.iter().map(|row| row.provider).collect();
        for wanted in [
            "recaptcha",
            "hcaptcha",
            "turnstile",
            "cloudflare",
            "geetest",
            "arkose",
        ] {
            assert!(providers.contains(wanted), "{wanted} has no row");
        }
        for row in PROVIDERS {
            assert!(!row.widgets.is_empty(), "{} has no widget", row.provider);
            let addresses = row
                .iframes
                .iter()
                .chain(row.frames)
                .flat_map(|f| [f.host, f.path]);
            for text in row
                .widgets
                .iter()
                .copied()
                .chain(addresses)
                .chain(row.tokens.iter().copied())
                .chain(row.solved.iter().copied())
            {
                assert!(!text.contains('`') && !text.contains("${"), "{text}");
            }
        }
        let expression = probe_expression();
        assert!(expression.starts_with("((rows) =>"));
        assert!(expression.contains("g-recaptcha-response"));
    }

    #[test]
    fn the_first_row_wins_and_a_token_alone_decides_only_the_state() {
        let checkbox = row_of("recaptcha", "checkbox");
        let found = merged(&[
            json!({ "url": "https://a.test/", "top": true, "hits": [{ "row": checkbox, "box": { "x": 1, "y": 2, "width": 300, "height": 70 }, "frame": "https://www.google.com/recaptcha/api2/anchor?k=1" }], "solved": [] }),
        ]);
        assert!(found.present());
        assert_eq!(found.state(), Some("open"));
        assert_eq!(
            found.frame.as_deref(),
            Some("https://www.google.com/recaptcha/api2/anchor?k=1")
        );
        let spoofed = merged(&[
            json!({ "url": "https://a.test/", "top": true, "hits": [], "solved": [checkbox] }),
        ]);
        assert!(
            !spoofed.present(),
            "a filled token without a widget is no challenge"
        );
        let solved = merged(&[
            json!({ "url": "https://a.test/", "top": true, "hits": [{ "row": checkbox, "box": null, "frame": "https://a.test/" }], "solved": [checkbox] }),
        ]);
        assert_eq!(solved.state(), Some("solved"));
        let interstitial = row_of("cloudflare", "interstitial");
        let turnstile = row_of("turnstile", "checkbox");
        let both = merged(&[
            json!({ "url": "https://cf.test/", "top": true, "hits": [{ "row": turnstile, "frame": "https://challenges.cloudflare.com/x" }, { "row": interstitial, "frame": "https://cf.test/" }], "solved": [] }),
        ]);
        assert_eq!(both.provider().map(|r| r.provider), Some("cloudflare"));
        assert_eq!(both.provider().map(|r| r.kind), Some("interstitial"));
    }

    #[test]
    fn a_solved_signal_counts_only_for_the_widget_it_belongs_to() {
        let checkbox = row_of("recaptcha", "checkbox");
        let other = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": ["https://www.google.com/recaptcha/api2/anchor?k=2"], "hits": [{ "row": checkbox, "box": { "x": 0, "y": 400, "width": 304, "height": 78 }, "frame": "https://www.google.com/recaptcha/api2/anchor?k=2", "solved": false }], "solved": [] }),
            json!({ "url": "https://www.google.com/recaptcha/api2/anchor?k=1", "hits": [{ "row": checkbox, "box": null, "frame": "https://www.google.com/recaptcha/api2/anchor?k=1", "solved": true }], "solved": [checkbox] }),
        ]);
        assert_eq!(
            other.frame.as_deref(),
            Some("https://www.google.com/recaptcha/api2/anchor?k=2")
        );
        assert_eq!(
            other.state(),
            Some("open"),
            "another widget's token leaves the reported one open"
        );
        let own = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": ["https://www.google.com/recaptcha/api2/anchor?k=1"], "hits": [{ "row": checkbox, "box": { "x": 0, "y": 0, "width": 304, "height": 78 }, "frame": "https://www.google.com/recaptcha/api2/anchor?k=1", "solved": false }], "solved": [] }),
            json!({ "url": "https://www.google.com/recaptcha/api2/anchor?k=1", "hits": [{ "row": checkbox, "box": null, "frame": "https://www.google.com/recaptcha/api2/anchor?k=1", "solved": true }], "solved": [checkbox] }),
        ]);
        assert_eq!(
            own.state(),
            Some("solved"),
            "the widget's own frame can mark it solved"
        );
        let scoped = merged(&[
            json!({ "url": "https://a.test/", "top": true, "hits": [{ "row": checkbox, "box": { "x": 0, "y": 0, "width": 304, "height": 78 }, "frame": "https://www.google.com/recaptcha/api2/anchor?k=1", "solved": true }], "solved": [] }),
        ]);
        assert_eq!(scoped.state(), Some("solved"));
        let anchor = "https://www.google.com/recaptcha/api2/anchor?k=1";
        let twins = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": [anchor], "hits": [{ "row": checkbox, "box": { "x": 0, "y": 0, "width": 304, "height": 78 }, "frame": anchor, "solved": false }], "solved": [] }),
            json!({ "url": anchor, "hits": [{ "row": checkbox, "box": null, "frame": anchor, "solved": true }], "solved": [checkbox] }),
            json!({ "url": anchor, "hits": [{ "row": checkbox, "box": null, "frame": anchor, "solved": false }], "solved": [] }),
        ]);
        assert_eq!(
            twins.state(),
            Some("open"),
            "two widgets behind the same frame address, one still open, can't be told apart"
        );
        let both_done = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": [anchor], "hits": [], "solved": [] }),
            json!({ "url": anchor, "hits": [{ "row": checkbox, "box": null, "frame": anchor, "solved": true }], "solved": [checkbox] }),
            json!({ "url": anchor, "hits": [{ "row": checkbox, "box": null, "frame": anchor, "solved": true }], "solved": [checkbox] }),
        ]);
        assert_eq!(both_done.state(), Some("solved"));
    }

    #[test]
    fn a_widget_found_in_a_child_frame_keeps_the_hosts_box() {
        let checkbox = row_of("recaptcha", "checkbox");
        let found = merged(&[
            json!({ "url": "https://a.test/", "top": true, "hits": [{ "row": checkbox, "box": { "x": 0, "y": 0, "width": 304, "height": 78 }, "frame": "https://a.test/" }], "solved": [] }),
            json!({ "url": "https://www.google.com/recaptcha/api2/anchor", "hits": [{ "row": checkbox, "box": null, "frame": "https://www.google.com/recaptcha/api2/anchor" }], "solved": [] }),
        ]);
        assert_eq!(found.frames, 2);
        assert_eq!(
            found.area.as_ref().map(|b| b["width"].clone()),
            Some(json!(304))
        );
    }

    #[test]
    fn a_frame_without_a_box_never_borrows_another_widgets_box() {
        let checkbox = row_of("recaptcha", "checkbox");
        let first = "https://www.google.com/recaptcha/api2/anchor?k=1";
        let second = "https://www.google.com/recaptcha/api2/anchor?k=2";
        let found = merged(&[
            json!({ "url": first, "hits": [{ "row": checkbox, "box": null, "frame": first }], "solved": [] }),
            json!({ "url": "https://a.test/", "top": true, "shown": [first, second], "hits": [{ "row": checkbox, "box": { "x": 0, "y": 400, "width": 304, "height": 78 }, "frame": second }], "solved": [] }),
        ]);
        assert_eq!(found.frame.as_deref(), Some(first));
        assert_eq!(
            found.area, None,
            "the second widget's box isn't the first one's"
        );
        let same = merged(&[
            json!({ "url": first, "hits": [{ "row": checkbox, "box": null, "frame": first }], "solved": [] }),
            json!({ "url": "https://a.test/", "top": true, "shown": [first], "hits": [{ "row": checkbox, "box": { "x": 0, "y": 0, "width": 304, "height": 78 }, "frame": first }], "solved": [] }),
        ]);
        assert_eq!(
            same.area.as_ref().map(|b| b["width"].clone()),
            Some(json!(304)),
            "the host's box for the same frame fills it"
        );
    }

    #[test]
    fn a_commit_counts_only_while_its_tab_is_being_probed() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tab = TabId::new("t-commit");
        navigated(&tab);
        let probe = try_claim_probe(&tab).expect("a free tab");
        assert!(
            !committed_while_probing(&tab),
            "a commit before the probe began isn't one during it"
        );
        navigated(&tab);
        assert!(committed_while_probing(&tab));
        drop(probe);
        assert!(!committed_while_probing(&tab));
        assert!(
            with_book(|book| book.committed.is_empty()),
            "nothing is kept once the probe ends"
        );
    }

    #[test]
    fn invisible_recaptcha_and_hcaptcha_are_never_a_widget() {
        let expression = probe_expression();
        for row in PROVIDERS.iter().filter(|row| {
            matches!(row.provider, "recaptcha" | "hcaptcha") && row.kind == "checkbox"
        }) {
            for widget in row.widgets {
                assert!(
                    widget.contains(":not("),
                    "{} {widget} must leave out its invisible variant",
                    row.provider
                );
            }
        }
        assert!(
            expression.contains("size=invisible")
                && expression.contains("frame=checkbox-invisible")
        );
    }

    #[test]
    fn own_pages_are_never_probed() {
        assert!(own_page("chrome://settings"));
        assert!(own_page("ardia://newtab"));
        assert!(own_page("DEVTOOLS://x"));
        assert!(!own_page("https://chrome.example/"));
    }

    #[test]
    fn a_challenge_is_announced_once_and_cleared_once() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tab = TabId::new("t-challenge");
        let open = Found {
            row: Some(row_of("hcaptcha", "checkbox")),
            ..Found::default()
        };
        let shown = |tab: &TabId| with_book(|book| book.open.contains_key(tab));
        record(&tab, &open);
        assert!(shown(&tab));
        assert_eq!(seen(tab.as_str()).map(|s| s.provider), Some("hcaptcha"));
        record(&tab, &open);
        assert!(shown(&tab));
        navigated(&tab);
        assert_eq!(
            seen(tab.as_str()),
            None,
            "a navigation forgets the challenge"
        );
        assert!(
            shown(&tab),
            "but it stays announced until a probe clears it"
        );
        record(&tab, &Found::because("timeout"));
        assert!(shown(&tab), "a probe that didn't finish changes nothing");
        record(&tab, &Found::because("failed"));
        assert!(
            shown(&tab),
            "a read that couldn't see the page changes nothing"
        );
        record(&tab, &Found::default());
        assert!(!shown(&tab));
        assert_eq!(seen_row(tab.as_str()), Value::Null);
    }

    #[test]
    fn a_different_challenge_on_the_next_page_is_announced_again() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tab = TabId::new("t-next-challenge");
        let recaptcha = Found {
            row: Some(row_of("recaptcha", "checkbox")),
            ..Found::default()
        };
        let hcaptcha = Found {
            row: Some(row_of("hcaptcha", "checkbox")),
            ..Found::default()
        };
        let announced = |tab: &TabId| with_book(|book| book.open.get(tab).map(|shown| shown.row));
        let names = |events: Vec<(&'static str, Value)>| {
            events
                .into_iter()
                .map(|(name, extra)| (name, extra["provider"].clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(transitions(&tab, &recaptcha)),
            [(SHOWN, json!("recaptcha"))]
        );
        assert_eq!(announced(&tab), recaptcha.row);
        navigated(&tab);
        assert_eq!(
            names(transitions(&tab, &hcaptcha)),
            [(CLEARED, json!("recaptcha")), (SHOWN, json!("hcaptcha"))],
            "the replaced challenge clears before the new one shows"
        );
        assert_eq!(
            announced(&tab),
            hcaptcha.row,
            "the new challenge is the announced one"
        );
        assert!(transitions(&tab, &hcaptcha).is_empty());
        assert_eq!(announced(&tab), hcaptcha.row);
    }

    #[test]
    fn a_checkbox_that_escalates_to_images_is_one_challenge_until_solved() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tab = TabId::new("t-escalates");
        let checkbox = Found {
            row: Some(row_of("recaptcha", "checkbox")),
            ..Found::default()
        };
        let images = Found {
            row: Some(row_of("recaptcha", "image")),
            ..Found::default()
        };
        let names = |events: Vec<(&'static str, Value)>| {
            events
                .into_iter()
                .map(|(name, extra)| (name, extra["kind"].clone(), extra["state"].clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(transitions(&tab, &checkbox)),
            [(SHOWN, json!("checkbox"), json!("open"))]
        );
        assert_eq!(
            names(transitions(&tab, &images)),
            [(SHOWN, json!("image"), json!("open"))],
            "the image puzzle is the same challenge growing, not one that cleared"
        );
        let solved = Found {
            solved: true,
            ..checkbox
        };
        assert_eq!(
            names(transitions(&tab, &solved)),
            [(CLEARED, json!("checkbox"), json!("solved"))]
        );
    }

    #[test]
    fn the_same_challenge_on_a_new_document_is_announced_again() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tab = TabId::new("t-same-next-document");
        let open = Found {
            row: Some(row_of("turnstile", "checkbox")),
            ..Found::default()
        };
        assert_eq!(transitions(&tab, &open).len(), 1);
        assert!(transitions(&tab, &open).is_empty());
        navigated(&tab);
        let again = transitions(&tab, &open);
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0].0, SHOWN);
    }

    #[test]
    fn a_partial_read_that_finds_nothing_keeps_the_open_challenge() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tab = TabId::new("t-partial");
        let open = Found {
            row: Some(row_of("hcaptcha", "checkbox")),
            ..Found::default()
        };
        record(&tab, &open);
        let partial = Found {
            partial: true,
            ..Found::default()
        };
        assert!(transitions(&tab, &partial).is_empty());
        assert_eq!(seen(tab.as_str()).map(|s| s.provider), Some("hcaptcha"));
        let solved_partly = Found {
            solved: true,
            partial: true,
            ..open
        };
        let cleared = transitions(&tab, &solved_partly);
        assert_eq!(cleared.len(), 1, "a solved widget it did read still counts");
        assert_eq!(cleared[0].0, CLEARED);
        assert_eq!(cleared[0].1["provider"], "hcaptcha");
        assert_eq!(cleared[0].1["state"], "solved");
    }

    #[test]
    fn a_cleared_event_names_the_challenge_that_went_away() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tab = TabId::new("t-gone");
        let open = Found {
            row: Some(row_of("geetest", "slider")),
            ..Found::default()
        };
        record(&tab, &open);
        let cleared = transitions(&tab, &Found::default());
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared[0].0, CLEARED);
        assert_eq!(cleared[0].1["provider"], "geetest");
        assert_eq!(cleared[0].1["kind"], "slider");
        assert_eq!(cleared[0].1["state"], Value::Null);
    }

    #[test]
    fn an_open_widget_wins_over_a_solved_one_of_the_same_kind_and_a_higher_row() {
        let checkbox = row_of("recaptcha", "checkbox");
        let first = "https://www.google.com/recaptcha/api2/anchor?k=1";
        let second = "https://www.google.com/recaptcha/api2/anchor?k=2";
        let found = merged(&[json!({ "url": "https://a.test/", "top": true, "hits": [
            { "row": checkbox, "box": { "x": 0, "y": 0, "width": 304, "height": 78 }, "frame": first, "solved": true },
            { "row": checkbox, "box": { "x": 0, "y": 200, "width": 304, "height": 78 }, "frame": second, "solved": false }
        ], "solved": [] })]);
        assert_eq!(found.state(), Some("open"));
        assert_eq!(found.frame.as_deref(), Some(second));
        assert_eq!(
            found.area.as_ref().map(|b| b["y"].clone()),
            Some(json!(200))
        );
        let interstitial = row_of("cloudflare", "interstitial");
        let turnstile = row_of("turnstile", "checkbox");
        let found = merged(&[json!({ "url": "https://cf.test/", "top": true, "hits": [
            { "row": interstitial, "frame": "https://cf.test/", "solved": true },
            { "row": turnstile, "frame": "https://challenges.cloudflare.com/x", "solved": false }
        ], "solved": [] })]);
        assert_eq!(found.provider().map(|r| r.provider), Some("turnstile"));
        assert_eq!(found.state(), Some("open"));
    }

    #[test]
    fn evidence_from_a_frame_without_a_visible_iframe_is_ignored() {
        let checkbox = row_of("hcaptcha", "checkbox");
        let inner =
            "https://newassets.hcaptcha.com/captcha/v1/a/static/hcaptcha.html#frame=checkbox";
        let child = json!({ "url": inner, "hits": [{ "row": checkbox, "box": null, "frame": inner }], "solved": [] });
        let hidden = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": [], "hits": [], "solved": [] }),
            child.clone(),
        ]);
        assert!(!hidden.present(), "a hidden iframe shows no challenge");
        let elsewhere = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": ["https://ads.example/x"], "hits": [], "solved": [] }),
            child.clone(),
        ]);
        assert!(!elsewhere.present());
        let shown_twin =
            "https://newassets.hcaptcha.com/captcha/v1/a/static/hcaptcha.html#frame=checkbox&id=1";
        let hidden_twin =
            "https://newassets.hcaptcha.com/captcha/v1/a/static/hcaptcha.html#frame=checkbox&id=0";
        let twins = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": [shown_twin], "hits": [], "solved": [] }),
            json!({ "url": shown_twin, "hits": [], "solved": [] }),
            json!({ "url": hidden_twin, "hits": [{ "row": checkbox, "box": null, "frame": hidden_twin }], "solved": [] }),
        ]);
        assert!(
            !twins.present(),
            "a visible twin with the same path doesn't show the hidden one"
        );
        let turnstile = row_of("turnstile", "checkbox");
        let landed = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": ["https://forms.partner.example/signup"], "hits": [], "solved": [] }),
            json!({ "url": "https://forms.partner.example/signup?step=1", "hits": [{ "row": turnstile, "box": { "x": 0, "y": 0, "width": 300, "height": 65 }, "frame": "https://forms.partner.example/signup?step=1" }], "solved": [] }),
        ]);
        assert!(
            landed.present(),
            "the one embed from that origin still counts after a redirect"
        );
        let hidden_parent = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": [], "hits": [], "solved": [] }),
            json!({ "url": "https://embed.example/", "shown": [inner], "hits": [], "solved": [] }),
            child.clone(),
        ]);
        assert!(
            !hidden_parent.present(),
            "an iframe listed by a frame nobody sees isn't visible"
        );
        let visible = merged(&[
            json!({ "url": "https://a.test/", "top": true, "shown": ["https://embed.example/"], "hits": [], "solved": [] }),
            json!({ "url": "https://embed.example/", "shown": [inner.replace("#frame=checkbox", "#frame=checkbox&id=2")], "hits": [], "solved": [] }),
            child,
        ]);
        assert!(
            visible.present(),
            "a chain of visible iframes shows the one frame at that address, whatever its fragment"
        );
    }

    #[test]
    fn a_frame_address_drops_payloads_and_credentials_and_stays_short() {
        assert_eq!(frame_address("data:text/html;base64,PHNjcmlwdD4="), "data:");
        assert_eq!(frame_address("JavaScript:alert(1)"), "javascript:");
        assert_eq!(
            frame_address("https://user:secret@www.google.com/recaptcha/api2/anchor?k=1"),
            "https://www.google.com/recaptcha/api2/anchor?k=1"
        );
        let long = format!("https://a.test/{}", "x".repeat(4000));
        assert_eq!(frame_address(&long).chars().count(), MAX_FRAME_TEXT);
        let found = Found {
            row: Some(row_of("arkose", "puzzle")),
            frame: Some("https://u:p@client-api.arkoselabs.com/fc/gc/".into()),
            ..Found::default()
        };
        assert_eq!(
            found.answer(&TabId::new("t"), Duration::ZERO)["frame"],
            "https://client-api.arkoselabs.com/fc/gc/"
        );
    }

    #[test]
    fn the_watcher_never_runs_more_looks_than_its_slots_and_a_finished_look_frees_one() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let tabs: Vec<TabId> = (0..40).map(|n| TabId::new(format!("tab-{n}"))).collect();
        let mut running = Vec::new();
        for tab in &tabs {
            if free_watch_slots() == 0 {
                break;
            }
            let probe = try_claim_probe(tab).expect("a free tab");
            running.push((WatchLook::take(), probe));
        }
        assert_eq!(
            running.len(),
            WATCH_AT_ONCE,
            "never more at once than the slots"
        );
        let explicit = try_claim_probe(&tabs[39]).expect("an explicit probe");
        assert_eq!(free_watch_slots(), 0);
        running.pop();
        assert_eq!(free_watch_slots(), 1, "a finished look frees its slot");
        drop(explicit);
        running.clear();
        assert_eq!(free_watch_slots(), WATCH_AT_ONCE);
        assert!(with_book(
            |book| book.probing.is_empty() && book.watch_looks == 0
        ));
    }

    #[test]
    fn the_watcher_leaves_room_for_every_other_devtools_session() {
        assert_eq!(watch_slots(0, 0, 0), WATCH_AT_ONCE);
        assert_eq!(watch_slots(1, 0, 1), WATCH_AT_ONCE - 1);
        assert_eq!(watch_slots(WATCH_AT_ONCE, 0, WATCH_AT_ONCE), 0);
        assert_eq!(watch_slots(0, ENGINE_SESSIONS - 2, 0), 2);
        assert_eq!(watch_slots(1, ENGINE_SESSIONS - 3, 1), 2);
        assert_eq!(watch_slots(0, ENGINE_SESSIONS, 0), 0);
        assert_eq!(watch_slots(0, ENGINE_SESSIONS + 5, 3), 0);
    }

    #[test]
    fn due_tabs_go_never_looked_first_then_longest_waiting_and_none_starves() {
        let start = Instant::now();
        let tabs: Vec<TabId> = (0..20).map(|n| TabId::new(format!("tab-{n}"))).collect();
        let mut due: HashMap<TabId, Instant> = HashMap::new();
        due.insert(tabs[0].clone(), start + Duration::from_millis(300));
        due.insert(tabs[1].clone(), start + Duration::from_millis(100));
        due.insert(tabs[2].clone(), start + WATCH_EVERY);
        due.insert(tabs[3].clone(), start + Duration::from_millis(200));
        let order = due_in_turn(tabs.clone(), &due, start + Duration::from_millis(500));
        let mut expected: Vec<TabId> = tabs[4..].to_vec();
        expected.extend([tabs[1].clone(), tabs[3].clone(), tabs[0].clone()]);
        assert_eq!(order, expected, "a tab not yet due waits its turn");

        let mut clock = start;
        let mut due: HashMap<TabId, Instant> = HashMap::new();
        let mut last: HashMap<TabId, Instant> = HashMap::new();
        for _ in 0..60 {
            let slots = watch_slots(0, ENGINE_SESSIONS - 3, 0);
            for tab in due_in_turn(tabs.clone(), &due, clock)
                .into_iter()
                .take(slots)
            {
                due.insert(tab.clone(), clock + WATCH_EVERY);
                last.insert(tab, clock);
            }
            clock += WATCH_FLOOR * 5;
        }
        for tab in &tabs {
            let since = last.get(tab).map(|at| clock.duration_since(*at));
            assert!(
                since.is_some_and(|since| since <= Duration::from_secs(6)),
                "{tab:?} starved: {since:?}"
            );
        }
    }
}
