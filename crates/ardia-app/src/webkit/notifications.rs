use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::btree_map::OccupiedEntry;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use ardia_engine::{PermissionRequest, PermissionResult};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, TabId};
use serde_json::{Value, json};

use super::services::{self, PageMessage, js_string, url_origin};
use super::site_answers::{self, NOTIFICATIONS};
use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::notifications::{
    NotificationResponse, Notifier, PostReport, Responder, RichNotification,
};

pub const REQUEST_PREFIX: &str = "wk-notify-";
pub const SHOWN_PER_SCOPE: usize = 50;
pub const POSTED_KEPT: usize = 400;
pub const ICON_TIMEOUT: Duration = Duration::from_secs(3);
pub const MAX_ICON_DATA_URI: usize = 1_049_600;

#[derive(Clone, Debug)]
struct Asked {
    tab: TabId,
    page_ids: Vec<String>,
    origin: String,
    profile: String,
}

pub const WAITERS_PER_PROMPT: usize = 64;

#[derive(Debug, PartialEq, Eq)]
enum Asking {
    New(String),
    Joined,
    Full,
    Gone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShownEntry {
    pub wire: String,
    pub profile: String,
    pub tag: String,
    pub scope: String,
    pub origin: String,
    pub entry: Value,
}

#[derive(Clone, Debug, PartialEq)]
struct Posted {
    answered: bool,
    closed: bool,
    submitted: bool,
    engine: String,
    post: u64,
}

#[derive(Default)]
struct PostSlot {
    confirmed: Option<Posted>,
    submissions: BTreeMap<u64, Posted>,
    withdraw_when_settled: bool,
}

#[derive(Default)]
struct ClosedPosts {
    native: Vec<String>,
    submissions: Vec<(String, u64)>,
}

impl PostSlot {
    fn should_withdraw(&self) -> bool {
        self.withdraw_when_settled && !self.submissions.values().any(|entry| entry.submitted)
    }

    fn current(&self) -> Option<&Posted> {
        self.submissions
            .last_key_value()
            .map(|(_, post)| post)
            .or(self.confirmed.as_ref())
    }
}

pub use ardia_webkit::notification_workers::WorkerNote;

#[derive(Clone, Debug, PartialEq)]
pub struct WebNote {
    pub wire: String,
    pub title: String,
    pub body: String,
    pub icon: Option<String>,
    pub tag: String,
    pub silent: bool,
    pub origin: String,
}

#[derive(Default)]
struct Book {
    asked: HashMap<String, Asked>,
    shown: HashMap<String, Vec<ShownEntry>>,
    posted: HashMap<String, PostSlot>,
    next_post: u64,
    sequence: u64,
    next_request: u64,
    documents: HashMap<TabId, u64>,
}

impl Book {
    fn document(&self, tab: &TabId) -> u64 {
        self.documents.get(tab).copied().unwrap_or(0)
    }

    fn ask_in(
        &mut self,
        document: u64,
        tab: &TabId,
        page_id: &str,
        origin: &str,
        profile: &str,
    ) -> Asking {
        if self.document(tab) != document {
            return Asking::Gone;
        }
        self.ask(tab, page_id, origin, profile)
    }

    fn ask(&mut self, tab: &TabId, page_id: &str, origin: &str, profile: &str) -> Asking {
        if let Some(waiting) = self
            .asked
            .values_mut()
            .find(|a| a.tab == *tab && a.origin == origin && a.profile == profile)
        {
            if waiting.page_ids.len() >= WAITERS_PER_PROMPT {
                return Asking::Full;
            }
            waiting.page_ids.push(page_id.to_owned());
            return Asking::Joined;
        }
        self.next_request += 1;
        let request_id = format!("{REQUEST_PREFIX}{}", self.next_request);
        self.asked.insert(
            request_id.clone(),
            Asked {
                tab: tab.clone(),
                page_ids: vec![page_id.to_owned()],
                origin: origin.to_owned(),
                profile: profile.to_owned(),
            },
        );
        Asking::New(request_id)
    }
}

pub fn forget_asks(tab: &TabId) -> Vec<String> {
    with_book(|book| {
        *book.documents.entry(tab.clone()).or_insert(0) += 1;
        let gone: Vec<String> = book
            .asked
            .iter()
            .filter(|(_, asked)| asked.tab == *tab)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &gone {
            book.asked.remove(id);
        }
        gone
    })
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);
static COORDINATOR: Mutex<Option<Weak<AppCoordinator>>> = Mutex::new(None);
static LAUNCH: OnceLock<String> = OnceLock::new();

fn with_book<R>(run: impl FnOnce(&mut Book) -> R) -> R {
    let mut slot = BOOK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    run(slot.get_or_insert_with(Book::default))
}

pub(crate) fn coordinator() -> Option<Arc<AppCoordinator>> {
    COORDINATOR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(Weak::upgrade)
}

fn launch() -> &'static str {
    LAUNCH.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let seed = format!("{nanos}-{}", std::process::id());
        use sha2::Digest as _;
        let digest = sha2::Sha256::digest(seed.as_bytes());
        digest[..4].iter().map(|b| format!("{b:02x}")).collect()
    })
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

pub fn mac_id(profile: &str, origin: &str, tag: &str, wire: &str) -> String {
    if tag.is_empty() {
        format!("web:{wire}")
    } else {
        format!("web:{}|{origin}#{tag}", hex(profile))
    }
}

pub fn page_wire_id(tab: &TabId, id: &str) -> String {
    format!("wk-n{}-t{}-{id}", launch(), hex(tab.as_str()))
}

pub fn live_page(wire: &str) -> Option<(TabId, String)> {
    let rest = wire.strip_prefix(&format!("wk-n{}-t", launch()))?;
    let (tab, id) = rest.split_once('-')?;
    Some((TabId::from(unhex(tab)?.as_str()), id.to_owned()))
}

fn next_wire() -> String {
    let next = with_book(|book| {
        book.sequence += 1;
        book.sequence
    });
    format!("wk-n{}-{next}", launch())
}

pub fn reply_script(detail: &Value) -> String {
    format!(
        "document.dispatchEvent(new CustomEvent(\"ardia:notification-reply\", {{ detail: {} }}))",
        js_string(&detail.to_string())
    )
}

fn text(data: &Value, key: &str) -> String {
    data.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub fn scope_of(data: &Value, origin: &str) -> Option<String> {
    let raw = data.get("scope")?.as_str()?;
    let url = url::Url::parse(raw).ok()?;
    (url_origin(url.as_str()).as_deref() == Some(origin)).then(|| url.to_string())
}

fn shown_key(profile: &str, scope: &str) -> String {
    let store = if profile.contains('@') {
        format!("private@{}", profile.split('@').next().unwrap_or_default())
    } else {
        profile.to_owned()
    };
    format!("{store}|{scope}")
}

pub fn remember_shown(entry: ShownEntry) -> Option<String> {
    with_book(|book| {
        let key = shown_key(&entry.profile, &entry.scope);
        let mut replaced = None;
        if !entry.tag.is_empty()
            && let Some(old) = book
                .shown
                .get(&key)
                .and_then(|list| list.iter().find(|e| e.tag == entry.tag))
                .map(|e| e.wire.clone())
        {
            forget_in(book, &old);
            replaced = Some(old);
        }
        let list = book.shown.entry(key).or_default();
        list.retain(|e| e.wire != entry.wire);
        list.push(entry);
        if list.len() > SHOWN_PER_SCOPE {
            let extra = list.len() - SHOWN_PER_SCOPE;
            list.drain(..extra);
        }
        replaced
    })
}

fn forget_in(book: &mut Book, wire: &str) -> Option<ShownEntry> {
    let mut found = None;
    book.shown.retain(|_, list| {
        if let Some(at) = list.iter().position(|e| e.wire == wire) {
            found = Some(list.remove(at));
        }
        !list.is_empty()
    });
    found
}

pub fn forget_shown(wire: &str) -> Option<ShownEntry> {
    with_book(|book| forget_in(book, wire))
}

pub fn shows(wire: &str, profile: &str, origin: &str) -> bool {
    let site = format!("{}/", shown_key(profile, origin));
    with_book(|book| {
        book.shown
            .iter()
            .any(|(key, list)| key.starts_with(&site) && list.iter().any(|e| e.wire == wire))
    })
}

pub fn listed(profile: &str, scope: &str, tag: &str) -> Vec<Value> {
    with_book(|book| {
        book.shown
            .get(&shown_key(profile, scope))
            .map(|list| {
                list.iter()
                    .filter(|e| tag.is_empty() || e.tag == tag)
                    .map(|e| {
                        let mut entry = e.entry.clone();
                        if let Some(map) = entry.as_object_mut() {
                            map.insert("id".into(), Value::String(e.wire.clone()));
                        }
                        entry
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

impl Book {
    fn note_posted(&mut self, id: &str, engine: &str) -> u64 {
        if !self.posted.contains_key(id)
            && self.posted.len() >= POSTED_KEPT
            && let Some(oldest) = self
                .posted
                .iter()
                .min_by_key(|(_, slot)| slot.current().map(|post| post.post))
                .map(|(id, _)| id.clone())
        {
            self.posted.remove(&oldest);
        }
        self.next_post = self.next_post.wrapping_add(1);
        let slot = self.posted.entry(id.to_owned()).or_default();
        slot.submissions.retain(|_, entry| entry.submitted);
        if slot.submissions.len() == POSTED_KEPT {
            slot.submissions.pop_first();
        }
        slot.submissions.insert(
            self.next_post,
            Posted {
                answered: false,
                closed: false,
                submitted: false,
                engine: engine.to_owned(),
                post: self.next_post,
            },
        );
        self.next_post
    }

    fn submitted(&mut self, id: &str, post: u64) -> bool {
        let Some(entry) = self
            .posted
            .get_mut(id)
            .and_then(|slot| slot.submissions.last_entry())
            .filter(|entry| *entry.key() == post)
            .map(OccupiedEntry::into_mut)
        else {
            return false;
        };
        entry.submitted = true;
        true
    }

    fn settle_post(&mut self, id: &str, post: u64, failed: bool) -> bool {
        let Some(slot) = self.posted.get_mut(id) else {
            return false;
        };
        let Some(entry) = slot.submissions.remove(&post) else {
            return false;
        };
        if !failed {
            slot.withdraw_when_settled = entry.closed;
            slot.confirmed = (!entry.closed).then_some(entry);
            slot.submissions.retain(|token, _| *token > post);
        }
        let should_withdraw = slot.should_withdraw();
        if slot.current().is_none() && !should_withdraw {
            self.posted.remove(id);
        }
        should_withdraw
    }

    fn take_deferred_withdrawal(&mut self, id: &str) -> bool {
        let Some(slot) = self
            .posted
            .get_mut(id)
            .filter(|slot| slot.should_withdraw())
        else {
            return false;
        };
        slot.withdraw_when_settled = false;
        if slot.current().is_none() {
            self.posted.remove(id);
        }
        true
    }

    fn invalidate_confirmed(&mut self, id: &str, post: u64) {
        let Some(slot) = self.posted.get_mut(id) else {
            return;
        };
        if slot
            .confirmed
            .as_ref()
            .is_some_and(|entry| entry.post == post)
        {
            slot.confirmed = None;
            if slot.submissions.is_empty() {
                self.posted.remove(id);
            }
        }
    }

    fn respond(&mut self, id: &str, engine: Option<&str>, post: Option<u64>, action: &str) -> bool {
        let (Some(engine), Some(post), Some(slot)) = (engine, post, self.posted.get_mut(id)) else {
            return false;
        };
        let newest = slot.submissions.last_key_value().map(|(token, _)| *token);
        let submitted = slot
            .submissions
            .get_mut(&post)
            .filter(|entry| entry.submitted || newest == Some(post));
        let from_submission = submitted.is_some();
        let entry =
            submitted.or_else(|| slot.confirmed.as_mut().filter(|entry| entry.post == post));
        let Some(entry) =
            entry.filter(|entry| entry.engine == engine && !entry.answered && !entry.closed)
        else {
            return false;
        };
        if action == "click" {
            entry.answered = true;
        } else if from_submission {
            slot.withdraw_when_settled = false;
            slot.confirmed = None;
            slot.submissions.retain(|token, _| *token > post);
            if slot.submissions.is_empty() {
                self.posted.remove(id);
            }
        } else {
            self.invalidate_confirmed(id, post);
        }
        true
    }

    fn close_engine(&mut self, engine: &str) -> ClosedPosts {
        let mut closed = ClosedPosts::default();
        self.posted.retain(|id, slot| {
            let closes_confirmed = slot
                .confirmed
                .as_ref()
                .is_some_and(|entry| entry.engine == engine);
            let has_other_post = slot.confirmed.is_some()
                || slot
                    .submissions
                    .values()
                    .any(|entry| entry.submitted && entry.engine != engine);
            if has_other_post && !closes_confirmed {
                slot.submissions.retain(|token, entry| {
                    if entry.engine != engine {
                        return true;
                    }
                    if entry.submitted && !entry.closed {
                        closed.submissions.push((id.clone(), *token));
                    }
                    entry.closed = true;
                    entry.submitted
                });
                return slot.current().is_some() || slot.withdraw_when_settled;
            }
            let closes_submission = slot
                .submissions
                .values()
                .any(|entry| entry.submitted && entry.engine == engine);
            let defer_withdrawal = closes_confirmed
                && !closes_submission
                && slot.submissions.values().any(|entry| entry.submitted);
            let withdraw = closes_submission || (closes_confirmed && !defer_withdrawal);
            if closes_confirmed || withdraw {
                slot.confirmed = None;
                slot.withdraw_when_settled = defer_withdrawal;
            }
            if withdraw {
                closed.native.push(id.clone());
            }
            slot.submissions
                .retain(|_, entry| entry.engine != engine && !(withdraw && entry.submitted));
            slot.current().is_some() || slot.withdraw_when_settled
        });
        closed
    }
}

fn note_posted(id: &str, engine: &str) -> u64 {
    with_book(|book| book.note_posted(id, engine))
}

#[cfg(test)]
fn settle_post(id: &str, post: u64, failed: bool) {
    with_book(|book| book.settle_post(id, post, failed));
}

fn posted_entry(id: &str) -> Option<Posted> {
    with_book(|book| book.posted.get(id).and_then(PostSlot::current).cloned())
}

pub fn count(name: &str) {
    super::telemetry::note_webkit_count(name);
}

pub fn prime(profile: &str) {
    if let Some(c) = coordinator() {
        let profile = profile.to_owned();
        c.post(move |c| c.prime_webkit_answers(&profile));
    }
}

pub fn site_label(origin: &str) -> String {
    url::Url::parse(origin)
        .ok()
        .and_then(|u| {
            let host = u.host_str()?.to_owned();
            Some(match u.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| origin.to_owned())
}

fn icon_bytes(icon: &str) -> Option<(Vec<u8>, &'static str)> {
    if let Some(rest) = icon.strip_prefix("data:image/") {
        if icon.len() > MAX_ICON_DATA_URI {
            return None;
        }
        let (header, payload) = rest.split_once(',')?;
        let subtype = header.split(';').next().unwrap_or_default();
        let bytes = if header.to_ascii_lowercase().ends_with(";base64") {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(payload.trim())
                .ok()?
        } else {
            percent_decode(payload)
        };
        return Some((
            bytes,
            super::notification_hub::icon_extension(&format!("image/{subtype}"), ""),
        ));
    }
    None
}

pub const ICON_SIDE: u32 = 64;
pub const MAX_FETCHED_ICON_BYTES: usize = 2 * 1024 * 1024;

pub fn is_remote_icon(icon: &str) -> bool {
    icon.starts_with("https://") || icon.starts_with("http://")
}

pub fn icon_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let source = ardia_ui::primitives::web_image::thumbnail(bytes, ICON_SIDE)?;
    let (width, height) = source.dimensions();
    let longest = width.max(height);
    if longest == 0 {
        return None;
    }
    let side = ICON_SIDE.min(longest);
    let scale = side as f64 / longest as f64;
    let fitted_width = ((width as f64 * scale).round() as u32).clamp(1, side);
    let fitted_height = ((height as f64 * scale).round() as u32).clamp(1, side);
    let fitted = image::imageops::resize(
        &source,
        fitted_width,
        fitted_height,
        image::imageops::FilterType::CatmullRom,
    );
    let mut square = image::RgbaImage::new(side, side);
    image::imageops::overlay(
        &mut square,
        &fitted,
        i64::from((side - fitted_width) / 2),
        i64::from((side - fitted_height) / 2),
    );
    let mut png = std::io::Cursor::new(Vec::new());
    square.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

pub fn write_icon_file(id: &str, png: &[u8]) -> Option<PathBuf> {
    if png.is_empty() {
        return None;
    }
    use sha2::Digest as _;
    use std::io::Write as _;
    let named: String = sha2::Sha256::digest(id.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let post = uuid::Uuid::new_v4().simple();
    let file = std::env::temp_dir().join(format!("ac-notification-{named}-{post}.png"));
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        open.mode(0o600);
    }
    let mut out = open.open(&file).ok()?;
    if out.write_all(png).is_err() {
        drop(out);
        let _ = std::fs::remove_file(&file);
        return None;
    }
    Some(file)
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(value) = text
                .get(at + 1..at + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(value);
            at += 3;
            continue;
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

pub fn icon_file(id: &str, icon: &str) -> Option<PathBuf> {
    icon_file_or_failure(id, icon).0
}

fn icon_file_or_failure(id: &str, icon: &str) -> (Option<PathBuf>, Option<&'static str>) {
    let Some((bytes, _)) = icon_bytes(icon) else {
        return (None, None);
    };
    if bytes.is_empty() || bytes.len() > super::notification_hub::MAX_ICON_BYTES {
        return (None, None);
    }
    match icon_png(&bytes) {
        Some(png) => (write_icon_file(id, &png), None),
        None => (None, Some("undecodable")),
    }
}

pub const WEB_NOTIFICATION_FAILED_EVENT: &str = "web_notification_failed";
const KNOWN_ERROR_DOMAINS: [&str; 5] = [
    "UNErrorDomain",
    "NSCocoaErrorDomain",
    "NSPOSIXErrorDomain",
    "NSOSStatusErrorDomain",
    "WinRT",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SentWeb {
    pub title_length: usize,
    pub body_length: usize,
    pub icon_requested: bool,
    pub icon_failure: Option<&'static str>,
}

pub fn fetched_icon_failure(bytes: Option<&[u8]>) -> Option<&'static str> {
    match bytes {
        None => Some("download_failed"),
        Some([]) => Some("empty"),
        Some(bytes) if bytes.len() > MAX_FETCHED_ICON_BYTES => Some("too_large"),
        Some(_) => None,
    }
}

pub fn local_icon_failure(icon: &str) -> Option<&'static str> {
    match icon_bytes(icon) {
        None => Some("invalid_url"),
        Some((bytes, _)) if bytes.is_empty() => Some("empty"),
        Some((bytes, _)) if bytes.len() > super::notification_hub::MAX_ICON_BYTES => {
            Some("too_large")
        }
        Some(_) => None,
    }
}

pub fn web_failure_properties(
    sent: &SentWeb,
    icon_sent: bool,
    report: &crate::notifications::PostReport,
) -> serde_json::Map<String, serde_json::Value> {
    use crate::notifications::IconPosted;
    use serde_json::json;
    let icon_status = match &report.icon {
        IconPosted::Attached | IconPosted::Copied => "attached",
        IconPosted::Rejected(_) => "attachment_rejected",
        IconPosted::None if sent.icon_requested => sent.icon_failure.unwrap_or("download_failed"),
        IconPosted::None => "none",
    };
    let mut props = serde_json::Map::new();
    props.insert("title_length".into(), json!(sent.title_length));
    props.insert("body_length".into(), json!(sent.body_length));
    props.insert("icon_requested".into(), json!(sent.icon_requested));
    props.insert("icon_sent".into(), json!(icon_sent));
    props.insert("icon_status".into(), json!(icon_status));
    props.insert("via_shim".into(), json!(true));
    props.insert("threw".into(), json!(false));
    if let Some(code) = report.error_code {
        props.insert("error_code".into(), json!(code));
    }
    if let Some(domain) = &report.error_domain {
        let known = KNOWN_ERROR_DOMAINS
            .iter()
            .find(|known| *known == domain)
            .copied()
            .unwrap_or("other");
        props.insert("error_domain".into(), json!(known));
    }
    if let IconPosted::Rejected(Some(code)) = report.icon {
        props.insert("icon_error_code".into(), json!(code));
    }
    props
}

fn info_field<'a>(rich: &'a RichNotification, key: &str) -> Option<&'a str> {
    rich.info
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn still_owns(rich: &RichNotification) -> bool {
    let Some(entry) = posted_entry(&rich.id) else {
        return false;
    };
    let post = rich.post_token();
    Some(entry.engine.as_str()) == info_field(rich, "engineId") && post == Some(entry.post)
}

struct TempIcon(Option<PathBuf>);

impl TempIcon {
    fn new(path: Option<PathBuf>) -> Self {
        Self(path)
    }

    fn path(&self) -> Option<PathBuf> {
        self.0.clone()
    }

    fn keep(&mut self) {
        self.0 = None;
    }

    fn settle(&mut self, report: &PostReport) {
        if !report.failed && report.icon == crate::notifications::IconPosted::Attached {
            self.keep();
        } else if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for TempIcon {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn fetched_icon_file(id: &str, bytes: Option<Vec<u8>>) -> Option<PathBuf> {
    let bytes = bytes.filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_FETCHED_ICON_BYTES)?;
    write_icon_file(id, &icon_png(&bytes)?)
}

pub fn worker_notification(
    note: WorkerNote,
    register: impl FnOnce(&WorkerNote, &str) -> Option<String> + 'static,
) {
    let Some(c) = coordinator() else {
        return;
    };
    let profile = note.profile.clone();
    let origin = note.origin.clone();
    c.load_webkit_answers(&profile, &origin, move |c| {
        if site_answers::answer(&note.profile, &note.origin, NOTIFICATIONS) != Some(true) {
            return;
        }
        let tab = c.webkit_notification_tab(&note.profile, &note.origin);
        let wire = next_wire();
        if let Some(replaced) = register(&note, &wire) {
            c.close_web_notification(&replaced);
        }
        count("workerShownNotification");
        if let Some(tab) = tab {
            c.show_web_notification(
                &tab,
                WebNote {
                    wire,
                    title: note.title,
                    body: note.body,
                    icon: None,
                    tag: note.tag,
                    silent: note.silent,
                    origin: note.origin,
                },
            );
        }
    });
}

pub fn open_worker_window(profile: &str, origin: Option<&str>, held: &str, url: &str) -> bool {
    let opener = origin
        .and_then(|origin| super::page::live_tab_for(profile, Some(origin)))
        .or_else(|| super::page::live_tab_for(profile, None));
    let Some((tab, sink)) = opener else {
        let Some(c) = coordinator() else {
            return false;
        };
        let (profile, held, url) = (profile.to_owned(), held.to_owned(), url.to_owned());
        c.post(move |c| c.open_worker_window_in_profile(&profile, &held, &url));
        return true;
    };
    sink(
        tab,
        super::WebKitEvent::OpenPopup {
            held: held.to_owned(),
            url: url.to_owned(),
            background: false,
        },
    );
    true
}

pub fn worker_window_for(
    state: &ardia_state::BrowserState,
    profile: &str,
) -> Option<(ardia_state::WindowId, ardia_state::ProfileId)> {
    let ordered = state.window_order.iter().chain(
        state
            .windows
            .keys()
            .filter(|id| !state.window_order.contains(id)),
    );
    for id in ordered {
        let Some(window) = state.window(id.as_str()) else {
            continue;
        };
        if window.kind == WindowKind::Main && state.engine_profile(&window.profile_id) == profile {
            return Some((id.clone(), window.profile_id.clone()));
        }
    }
    None
}

impl AppCoordinator {
    pub(crate) fn open_worker_window_in_profile(&self, profile: &str, held: &str, url: &str) {
        let state = self.store().snapshot();
        match worker_window_for(&state, profile) {
            Some((window, profile_id)) => {
                self.adopt_held_tab(window, profile_id, None, held, url.to_owned(), false)
            }
            None => super::page::drop_held(held),
        }
    }

    pub(crate) fn install_webkit_notifications(&self) {
        super::host::install();
        *COORDINATOR
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(self.weak());
        super::host::install_notification_responder(|| self.notification_responder());
    }

    fn notification_responder(&self) -> Responder {
        let me = self.weak();
        Arc::new(move |response| {
            if let Some(c) = me.upgrade() {
                c.post(move |c| {
                    c.handle_notification_response(&response);
                });
            }
        })
    }

    fn webkit_notify_reply(&self, tab: &TabId, detail: Value) {
        services::run(tab, None, &reply_script(&detail), None);
    }

    fn webkit_tab_profile(&self, tab: &TabId) -> Option<(String, bool)> {
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str())?;
        Some((
            state.engine_profile(&listed.profile_id),
            listed.is_incognito(),
        ))
    }

    fn webkit_page_site(&self, tab: &TabId) -> Option<String> {
        services::page_url(tab).and_then(|url| url_origin(&url))
    }

    fn webkit_notification_tab(&self, profile: &str, origin: &str) -> Option<TabId> {
        let state = self.store().snapshot();
        let matching: Vec<&Arc<ardia_state::tabs::Tab>> = state
            .tabs
            .values()
            .filter(|tab| {
                state
                    .window(tab.window_id.as_str())
                    .is_some_and(|w| w.kind != WindowKind::Incognito)
                    && state.engine_profile(&tab.profile_id) == profile
                    && url_origin(&tab.url).as_deref() == Some(origin)
            })
            .collect();
        let active = matching.iter().find(|tab| {
            state
                .window(tab.window_id.as_str())
                .and_then(|w| w.active_tab())
                .is_some_and(|active| active == &tab.id)
        });
        active.or(matching.first()).map(|tab| tab.id.clone())
    }

    pub(crate) fn webkit_share_notification_permission(&self, tab: &TabId) {
        let Some(origin) = self.webkit_page_site(tab) else {
            return;
        };
        let Some((profile, _)) = self.webkit_tab_profile(tab) else {
            return;
        };
        let tab = tab.clone();
        self.load_webkit_answers(&profile.clone(), &origin.clone(), move |c| {
            if c.webkit_page_site(&tab).as_deref() != Some(origin.as_str()) {
                return;
            }
            let value = match site_answers::answer(&profile, &origin, NOTIFICATIONS) {
                Some(true) => "granted",
                Some(false) => "denied",
                None => "default",
            };
            log::debug!("{tab} shares notification permission {value} for {origin}");
            c.webkit_answers_changed(&profile, &origin);
            c.webkit_notify_reply(&tab, json!({ "type": "permission", "value": value }));
        });
    }

    pub(crate) fn webkit_notification(&self, tab: &TabId, message: &PageMessage) {
        let data = message.data.clone();
        let (Some(kind), Some(id)) = (
            data.get("type").and_then(Value::as_str).map(str::to_owned),
            data.get("id").and_then(Value::as_str).map(str::to_owned),
        ) else {
            return;
        };
        let page = self.webkit_page_site(tab);
        let Some(origin) = message.origin.clone().filter(|o| Some(o) == page.as_ref()) else {
            return;
        };
        let Some((profile, private)) = self.webkit_tab_profile(tab) else {
            return;
        };
        match kind.as_str() {
            "list" => {
                let items = scope_of(&data, &origin)
                    .map(|scope| listed(&profile, &scope, &text(&data, "tag")))
                    .unwrap_or_default();
                self.webkit_notify_reply(tab, json!({ "type": "list", "id": id, "items": items }));
            }
            "request" => self.request_webkit_notifications(tab, &id, &origin, &profile),
            "show" => {
                if private {
                    return;
                }
                let persistent = data.get("persistent").and_then(Value::as_bool) == Some(true);
                let scope = scope_of(&data, &origin);
                if persistent && scope.is_none() {
                    return;
                }
                let tab = tab.clone();
                self.load_webkit_answers(&profile.clone(), &origin.clone(), move |c| {
                    if site_answers::answer(&profile, &origin, NOTIFICATIONS) != Some(true)
                        || c.webkit_page_site(&tab).as_deref() != Some(origin.as_str())
                    {
                        return;
                    }
                    let wire = if persistent {
                        next_wire()
                    } else {
                        page_wire_id(&tab, &id)
                    };
                    if persistent && let Some(scope) = scope {
                        let entry = json!({
                            "title": text(&data, "title"),
                            "body": text(&data, "body"),
                            "icon": text(&data, "icon"),
                            "tag": text(&data, "tag"),
                            "data": data.get("data").cloned().unwrap_or(Value::Null),
                            "silent": data.get("silent").and_then(Value::as_bool).unwrap_or(false),
                            "requireInteraction": data.get("requireInteraction").and_then(Value::as_bool).unwrap_or(false),
                            "timestamp": data.get("timestamp").cloned().unwrap_or_else(|| json!(now_ms())),
                        });
                        let replaced = remember_shown(ShownEntry {
                            wire: wire.clone(),
                            profile: profile.clone(),
                            tag: text(&data, "tag"),
                            scope,
                            origin: origin.clone(),
                            entry,
                        });
                        if let Some(replaced) = replaced {
                            c.close_web_notification(&replaced);
                        }
                    }
                    let icon = Some(text(&data, "icon")).filter(|icon| !icon.is_empty());
                    c.show_web_notification(
                        &tab,
                        WebNote {
                            wire,
                            title: text(&data, "title"),
                            body: text(&data, "body"),
                            icon,
                            tag: text(&data, "tag"),
                            silent: data.get("silent").and_then(Value::as_bool).unwrap_or(false),
                            origin,
                        },
                    );
                    count(if persistent {
                        "workerNotification"
                    } else {
                        "notification"
                    });
                });
            }
            "close" => {
                let wire = if id.starts_with("wk-n") {
                    id.clone()
                } else {
                    page_wire_id(tab, &id)
                };
                if id.starts_with("wk-n") && !shows(&wire, &profile, &origin) {
                    return;
                }
                forget_shown(&wire);
                self.close_web_notification(&wire);
            }
            _ => {}
        }
    }

    fn request_webkit_notifications(&self, tab: &TabId, id: &str, origin: &str, profile: &str) {
        let tab = tab.clone();
        let id = id.to_owned();
        let origin = origin.to_owned();
        let profile = profile.to_owned();
        let document = with_book(|book| book.document(&tab));
        let consent = crate::counted::token();
        self.load_webkit_answers(&profile.clone(), &origin.clone(), move |c| {
            if with_book(|book| book.document(&tab)) != document {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    "webkit_notification_asks_after_page_left",
                    1,
                );
                return;
            }
            if let Some(decided) = site_answers::answer(&profile, &origin, NOTIFICATIONS) {
                c.webkit_answers_changed(&profile, &origin);
                let value = if decided { "granted" } else { "denied" };
                c.webkit_notify_reply(&tab, json!({ "type": "answer", "id": id, "value": value }));
                return;
            }
            let request_id =
                match with_book(|book| book.ask_in(document, &tab, &id, &origin, &profile)) {
                    Asking::New(request_id) => request_id,
                    Asking::Joined | Asking::Gone => return,
                    Asking::Full => {
                        c.webkit_notify_reply(
                            &tab,
                            json!({ "type": "answer", "id": id, "value": "denied" }),
                        );
                        return;
                    }
                };
            let request = PermissionRequest {
                id: request_id,
                origin,
                permissions: vec![NOTIFICATIONS.into()],
                extra: Default::default(),
            };
            if c.turned_down_unasked(&request) {
                return;
            }
            if c.bridge.lock().prompts.permission(&tab, &request) {
                c.publish_prompts(&tab);
            }
        });
    }

    pub(crate) fn webkit_resolve_notification_permission(
        &self,
        request_id: &str,
        result: PermissionResult,
        remember: bool,
    ) -> bool {
        if !request_id.starts_with(REQUEST_PREFIX) {
            return false;
        }
        let Some(asked) = with_book(|book| book.asked.remove(request_id)) else {
            return true;
        };
        let allowed = result == PermissionResult::Accept;
        if remember && result != PermissionResult::Dismiss {
            self.set_webkit_answer(&asked.profile, &asked.origin, NOTIFICATIONS, Some(allowed));
        }
        if self.webkit_page_site(&asked.tab).as_deref() == Some(asked.origin.as_str()) {
            let value = if allowed { "granted" } else { "denied" };
            for page_id in &asked.page_ids {
                self.webkit_notify_reply(
                    &asked.tab,
                    json!({ "type": "answer", "id": page_id, "value": value }),
                );
            }
        }
        true
    }

    #[doc(hidden)]
    pub fn use_notifier(&self, notifier: Arc<dyn Notifier>) -> bool {
        self.web_notifier.set(notifier).is_ok()
    }

    pub(crate) fn web_notifier(&self) -> &dyn Notifier {
        self.web_notifier
            .get_or_init(|| {
                crate::notifications::system(
                    self.config.background,
                    Some(self.notification_responder()),
                )
            })
            .as_ref()
    }

    fn withdraw_settled_notification(&self, id: String) {
        if with_book(|book| book.take_deferred_withdrawal(&id)) {
            self.web_notifier().remove(&[id]);
        }
    }

    fn post_web(
        &self,
        rich: &RichNotification,
        mut icon: TempIcon,
        sent: SentWeb,
        consent: crate::counted::Token,
    ) {
        let icon_sent = rich.icon.is_some();
        let id = rich.id.clone();
        let Some(post) = rich.post_token() else {
            return;
        };
        if !with_book(|book| book.submitted(&id, post)) {
            return;
        }
        let async_failure = {
            let sent = sent.clone();
            let consent = consent.clone();
            let id = id.clone();
            Box::new(move |report: PostReport| {
                with_book(|book| book.invalidate_confirmed(&id, post));
                ardia_telemetry::capture_for(
                    WEB_NOTIFICATION_FAILED_EVENT,
                    web_failure_properties(&sent, icon_sent, &report),
                    consent.as_ref(),
                );
            })
        };
        let app = self.weak();
        self.web_notifier().post_rich_with_failure(
            rich,
            Box::new(move |report| {
                icon.settle(&report);
                let should_withdraw = with_book(|book| book.settle_post(&id, post, report.failed));
                if should_withdraw && let Some(app) = app.upgrade() {
                    app.post(move |app| app.withdraw_settled_notification(id));
                }
                if report.failed {
                    ardia_telemetry::capture_for(
                        WEB_NOTIFICATION_FAILED_EVENT,
                        web_failure_properties(&sent, icon_sent, &report),
                        consent.as_ref(),
                    );
                }
            }),
            async_failure,
        );
    }

    pub(crate) fn show_web_notification(&self, tab: &TabId, note: WebNote) {
        ardia_telemetry::counts::count("web_notifications_from_shim");
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let private_window = state
            .window(listed.window_id.as_str())
            .is_none_or(|w| w.kind == WindowKind::Incognito);
        if private_window {
            self.act_on_web_notification(&note.wire, "close");
            return;
        }
        crate::control_events::note_notification_shown(
            &state,
            tab,
            &note.origin,
            &note.title,
            &note.body,
        );
        let mac = mac_id(
            listed.profile_id.as_str(),
            &note.origin,
            &note.tag,
            &note.wire,
        );
        let post = note_posted(&mac, &note.wire);
        let rich = RichNotification {
            id: mac,
            title: note.title.clone(),
            body: note.body.clone(),
            subtitle: Some(site_label(&note.origin)),
            silent: note.silent || ardia_state::mute::silenced(&state, listed),
            icon: None,
            thread: Some(note.origin.clone()),
            dismissible: true,
            info: vec![
                ("tabId".into(), tab.to_string()),
                ("windowId".into(), listed.window_id.to_string()),
                ("origin".into(), note.origin.clone()),
                ("engineId".into(), note.wire.clone()),
                ("postToken".into(), post.to_string()),
            ],
        };
        let consent = crate::counted::token();
        let sent = SentWeb {
            title_length: note.title.chars().count(),
            body_length: note.body.chars().count(),
            icon_requested: note.icon.is_some(),
            icon_failure: None,
        };
        let Some(icon) = note.icon else {
            self.post_web(&rich, TempIcon::new(None), sent, consent);
            return;
        };
        let done = Arc::new(AtomicBool::new(false));
        let me = self.weak();
        let fetched_done = Arc::clone(&done);
        let fetched_rich = rich.clone();
        let fetched_me = me.clone();
        let fetch = if is_remote_icon(&icon) {
            match (self.engine(), self.engine_profile(&listed.profile_id)) {
                (Some(engine), Some(profile)) => {
                    Some(engine.fetch_icon(profile, &icon, MAX_FETCHED_ICON_BYTES))
                }
                _ => {
                    self.post_web(
                        &rich,
                        TempIcon::new(None),
                        SentWeb {
                            icon_failure: Some("download_failed"),
                            ..sent
                        },
                        consent,
                    );
                    return;
                }
            }
        } else {
            None
        };
        let (bytes_sent, bytes_arrived) = std::sync::mpsc::channel::<Option<Vec<u8>>>();
        if let Some(reply) = fetch {
            self.spawn(async move {
                let _ = bytes_sent.send(reply.await.ok().flatten());
            });
        } else {
            drop(bytes_sent);
        }
        let carried = crate::counted::carried();
        let fetched_sent = sent.clone();
        let fetched_consent = consent.clone();
        let spawned = std::thread::Builder::new()
            .name("ardia-notification-icon".into())
            .spawn(move || {
                let _counting = carried.enter();
                let (file, failure) = if is_remote_icon(&icon) {
                    let bytes = bytes_arrived.recv_timeout(ICON_TIMEOUT).ok().flatten();
                    let failure = fetched_icon_failure(bytes.as_deref());
                    let png = if failure.is_none() {
                        bytes.as_deref().and_then(icon_png)
                    } else {
                        None
                    };
                    let failure = failure.or_else(|| png.is_none().then_some("undecodable"));
                    (
                        png.and_then(|png| write_icon_file(&fetched_rich.id, &png)),
                        failure,
                    )
                } else {
                    let (file, undecodable) = icon_file_or_failure(&fetched_rich.id, &icon);
                    (file, local_icon_failure(&icon).or(undecodable))
                };
                let file = TempIcon::new(file);
                if fetched_done.swap(true, Ordering::AcqRel) {
                    return;
                }
                let Some(c) = fetched_me.upgrade() else {
                    return;
                };
                {
                    c.post(move |c| {
                        if !still_owns(&fetched_rich) {
                            return;
                        }
                        let icon_path = file.path();
                        let failure = if icon_path.is_some() {
                            None
                        } else {
                            Some(failure.unwrap_or("write_failed"))
                        };
                        c.post_web(
                            &RichNotification {
                                icon: icon_path,
                                ..fetched_rich
                            },
                            file,
                            SentWeb {
                                icon_failure: failure,
                                ..fetched_sent
                            },
                            fetched_consent,
                        );
                    });
                }
            });
        if spawned.is_err() {
            done.store(true, Ordering::Release);
            self.post_web(
                &rich,
                TempIcon::new(None),
                SentWeb {
                    icon_failure: Some("write_failed"),
                    ..sent
                },
                consent,
            );
            return;
        }
        crate::counted::schedule_under("notification-icon-deadline", ICON_TIMEOUT, move || {
            if done.swap(true, Ordering::AcqRel) {
                return;
            }
            if let Some(c) = me.upgrade() {
                c.post(move |c| {
                    if still_owns(&rich) {
                        c.post_web(
                            &rich,
                            TempIcon::new(None),
                            SentWeb {
                                icon_failure: Some("download_failed"),
                                ..sent
                            },
                            consent,
                        );
                    }
                });
            }
        });
    }

    pub(crate) fn close_web_notification(&self, engine: &str) {
        let closed = with_book(|book| book.close_engine(engine));
        if !closed.native.is_empty() {
            self.web_notifier().remove(&closed.native);
        }
        for (id, token) in closed.submissions {
            if self.web_notifier().cancel_queued_post(&id, token)
                && with_book(|book| book.settle_post(&id, token, true))
            {
                self.withdraw_settled_notification(id);
            }
        }
    }

    pub(crate) fn handle_notification_response(&self, response: &NotificationResponse) -> bool {
        self.handle_notification_response_with_activation(response, super::host::activate_on_click)
    }

    fn handle_notification_response_with_activation(
        &self,
        response: &NotificationResponse,
        activate: impl FnOnce(&str),
    ) -> bool {
        if response.id.starts_with("meeting:") {
            activate(&response.action);
            return true;
        }
        if response.id == crate::handoff::NOTICE_ID {
            self.open_handoff_notice(response, activate);
            return true;
        }
        if response.id == super::notification_hub::ENGINE_RESPONSE_ID {
            activate(&response.action);
            ardia_telemetry::counts::count("worker_notification_responses");
            return true;
        }
        if !response.id.starts_with("web:") {
            return false;
        }
        let info: HashMap<&str, &str> = response
            .info
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let engine = info.get("engineId").copied();
        let post = info.get("postToken").and_then(|v| v.parse::<u64>().ok());
        let current = with_book(|book| book.respond(&response.id, engine, post, &response.action));
        if !current {
            return true;
        }
        activate(&response.action);
        let state = self.store().snapshot();
        let tab = info
            .get("tabId")
            .and_then(|tab| state.tab(tab))
            .map(|tab| (tab.id.clone(), tab.window_id.clone()));
        if let Some((tab, window)) = &tab
            && response.action == "click"
        {
            count("notificationClicked");
            ardia_telemetry::counts::count("web_notification_clicks");
            self.dispatch_quietly(Action::ActivateTab { tab: tab.clone() });
            self.effect(ShellEffect::ActivateNotification {
                window: window.clone(),
                token: response.activation_token.clone(),
            });
            self.mark_dirty();
        }
        if let Some(engine) = engine {
            self.act_on_web_notification(engine, &response.action);
        }
        true
    }

    fn open_handoff_notice(&self, response: &NotificationResponse, activate: impl FnOnce(&str)) {
        if response.action != "click" {
            return;
        }
        let expected = response
            .info
            .iter()
            .find(|(key, _)| key == "handoff")
            .map(|(_, id)| id.as_str());
        let state = self.store().snapshot();
        let Some((tab, window)) = response
            .info
            .iter()
            .find(|(key, _)| key == "tabId")
            .and_then(|(_, tab)| state.tab(tab))
            .filter(|tab| match expected {
                Some(id) => self.handoff_card(&tab.id).is_some_and(|card| card.id == id),
                None => self.handoff_held(&tab.id),
            })
            .map(|tab| (tab.id.clone(), tab.window_id.clone()))
        else {
            return;
        };
        ardia_telemetry::counts::count("cli_handoff_notice_clicks");
        self.dispatch_quietly(Action::ActivateTab { tab });
        activate(&response.action);
        self.effect(ShellEffect::ActivateNotification {
            window,
            token: response.activation_token.clone(),
        });
    }

    pub(crate) fn act_on_web_notification(&self, wire: &str, action: &str) {
        if self.act_on_chromium_page_notification(wire, action) {
            return;
        }
        if super::notification_workers::act_worker(wire, action) {
            return;
        }
        if let Some(page) = forget_shown(wire) {
            super::notification_workers::act_persistent_page(
                &page.profile,
                &page.origin,
                &page.scope,
                page.entry
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                page.entry
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                &page.tag,
                action,
            );
            return;
        }
        if let Some((tab, id)) = live_page(wire) {
            let kind = if action == "click" { "click" } else { "close" };
            self.webkit_notify_reply(&tab, json!({ "type": kind, "id": id }));
        }
    }
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::{IconPosted, PostDone};
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{BrowserState, BrowserStore};
    use std::sync::mpsc;

    fn notes_coordinator(launch: &str, background: bool) -> Arc<AppCoordinator> {
        let state = BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        );
        let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(launch)));
        let engine: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        let cfg = crate::CoordinatorConfig {
            background,
            ..Default::default()
        };
        AppCoordinator::new(store, engine, cfg)
    }

    struct NotesApp(Arc<AppCoordinator>, TabId);

    impl NotesApp {
        fn new(launch: &str) -> Self {
            let app = notes_coordinator(launch, true);
            app.start();
            app.pump();
            let act = Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://notes.example/".into()),
                frame: None,
            };
            let win = app.dispatch_action(act).unwrap().window.unwrap();
            app.pump();
            let snap = app.store().snapshot();
            Self(app, snap.active_tab(win.as_str()).unwrap().id.clone())
        }

        fn click(&self, id: &str, w: &str, post: u64, tok: Option<&str>) -> Option<Option<String>> {
            let res = NotificationResponse {
                id: id.into(),
                action: "click".into(),
                activation_token: tok.map(str::to_owned),
                info: vec![
                    ("tabId".into(), self.1.to_string()),
                    ("engineId".into(), w.into()),
                    ("postToken".into(), post.to_string()),
                ],
            };
            assert!(self.0.handle_notification_response(&res));
            self.0.take_effects().into_iter().find_map(|e| match e {
                ShellEffect::ActivateNotification { token, .. } => Some(token),
                _ => None,
            })
        }
    }

    fn plain_resp(id: &str, action: &str) -> NotificationResponse {
        NotificationResponse {
            id: id.into(),
            action: action.into(),
            activation_token: None,
            info: Vec::new(),
        }
    }

    fn post_visible(id: &str, wire: &str) -> u64 {
        let p = note_posted(id, wire);
        settle_post(id, p, false);
        p
    }

    fn posted_rich(mac: &str, wire: &str, post: u64, icon: Option<PathBuf>) -> RichNotification {
        let info = vec![
            ("engineId".into(), wire.into()),
            ("postToken".into(), post.to_string()),
        ];
        RichNotification {
            id: mac.into(),
            silent: true,
            icon,
            dismissible: true,
            info,
            ..Default::default()
        }
    }

    fn book_click(book: &mut Book, id: &str, engine: &str, post: u64) -> bool {
        book.respond(id, Some(engine), Some(post), "click")
    }

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        png.into_inner()
    }

    #[test]
    fn a_refused_web_notification_reports_the_old_apps_fields() {
        let props = |s: &SentWeb, denied, dom: Option<&str>, error_code, icon| {
            let rep = PostReport {
                failed: dom.is_some(),
                error_domain: dom.map(str::to_owned),
                error_code,
                icon,
            };
            web_failure_properties(s, denied, &rep)
        };
        let sent = SentWeb {
            title_length: 5,
            body_length: 12,
            icon_requested: true,
            icon_failure: None,
        };
        let rej = IconPosted::Rejected(Some(100));
        let p = props(&sent, true, Some("UNErrorDomain"), Some(1), rej);
        assert!(
            p["icon_status"] == "attachment_rejected"
                && p["icon_error_code"] == 100
                && p["error_domain"] == "UNErrorDomain"
                && p["error_code"] == 1
                && p["title_length"] == 5
        );
        let mut keys: Vec<_> = p.keys().cloned().chain(["error_type".into()]).collect();
        keys.sort_unstable();
        let old = &ardia_telemetry::schema::old_events()[WEB_NOTIFICATION_FAILED_EVENT].fields;
        assert_eq!(&keys, old);

        let mut s2 = sent.clone();
        s2.icon_failure = Some("too_large");
        let p = props(&s2, false, Some("SomeOtherDomain"), None, IconPosted::None);
        assert!(p["icon_status"] == "too_large" && p["error_domain"] == "other");
        assert!(!p.contains_key("error_code"));

        let mut s3 = sent;
        s3.icon_requested = false;
        assert_eq!(
            props(&s3, false, None, None, IconPosted::None)["icon_status"],
            "none"
        );

        let code = -2_147_467_259_i64;
        let p = props(
            &SentWeb::default(),
            false,
            Some("WinRT"),
            Some(code),
            IconPosted::None,
        );
        assert!(p["error_domain"] == "WinRT" && p["error_code"] == code);
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_hosted_background_launch_uses_silent_notifiers() {
        let crate::cli::CliOutcome::Run(cfg) =
            crate::cli::parse(["ardia".into(), "--background".into()], &|_| None)
        else {
            panic!("the hosted launch arguments must parse");
        };
        let active = |l, bg| notes_coordinator(l, bg).web_notifier().app_active();
        assert!(cfg.background && !active("fg-notes", false) && active("bg-notes", cfg.background));
        assert!(crate::notifications::system(cfg.background, None).app_active());
    }

    #[test]
    fn an_old_or_removed_notification_cannot_focus_its_tab() {
        let app = NotesApp::new("stale-notifications");
        let (id, wire) = ("web:stale-notifications", "old-notification");
        let (first, second) = (note_posted(id, wire), note_posted(id, wire));
        assert!(app.click(id, wire, first, Some("stale-token")).is_none());
        assert_eq!(posted_entry(id).unwrap().post, second);
        app.0.close_web_notification(wire);
        assert!(app.click(id, wire, second, Some("stale-token")).is_none());
    }

    #[test]
    fn replacement_close_and_activation_through_coordinator() {
        let id = "web:failed-replacement";
        let prev = post_visible(id, "previous");
        let repl = note_posted(id, "replacement");
        settle_post(id, repl, true);
        let r = posted_entry(id).unwrap();
        assert_eq!((r.engine.as_str(), r.post), ("previous", prev));
        with_book(|b| b.posted.remove(id));

        let app = NotesApp::new("overlapping-replacements");
        let id = "web:overlap";
        let vis = post_visible(id, "visible");
        let first = note_posted(id, "first");
        assert!(with_book(|b| b.submitted(id, first)));
        let second = note_posted(id, "second");
        settle_post(id, first, true);
        settle_post(id, second, true);
        let want = Some(Some("tok".into()));
        assert_eq!(app.click(id, "visible", vis, Some("tok")), want);
        app.0.close_web_notification("visible");

        let wire = "bounded-wire";
        let mut book = Book::default();
        for i in 0..405 {
            book.note_posted(&format!("web:bounded-{i}"), wire);
        }
        assert!(
            !book.posted.contains_key("web:bounded-0")
                && book.posted.contains_key("web:bounded-399")
                && book.posted.contains_key("web:bounded-404")
        );
        let latest = note_posted("web:bounded-404", wire);
        let _ = app.0.take_effects();
        let hit = || app.click("web:bounded-404", wire, latest, Some("recent"));
        assert_eq!(hit(), Some(Some("recent".into())));
        assert!(hit().is_none());
        app.0.close_web_notification(wire);

        let m = plain_resp("meeting:focus", "click");
        let got = std::cell::Cell::new(false);
        let handled = app.0.handle_notification_response_with_activation(&m, |r| {
            got.set(r == "click");
        });
        assert!(handled && got.get());

        let stale = plain_resp(crate::handoff::NOTICE_ID, "click");
        let raised = std::cell::Cell::new(false);
        let handled = app
            .0
            .handle_notification_response_with_activation(&stale, |_| raised.set(true));
        assert!(handled, "a handoff notice is always Ardia's own");
        assert!(
            !raised.get(),
            "a notice whose handoff is gone doesn't bring Ardia forward"
        );

        let app = NotesApp::new("close-visible-during-icon-fetch");
        let notifier = Arc::new(crate::notifications::mock::MockNotifier::default());
        assert!(app.0.web_notifier.set(notifier.clone()).is_ok());
        let id = "web:fetch-close";
        let first = post_visible(id, "vis-w");
        let next = note_posted(id, "fetch-w");
        app.0.close_web_notification("vis-w");
        assert_eq!(*notifier.removed.lock(), [id.to_owned()]);
        assert_eq!(posted_entry(id).unwrap().post, next);
        assert!(app.click(id, "vis-w", first, None).is_none());
        assert!(with_book(|b| b.submitted(id, next)));
        app.0.close_web_notification("fetch-w");
    }

    #[test]
    fn closing_a_visible_post_waits_for_its_submitted_replacement() {
        struct Deferred(mpsc::Sender<PostDone>, Mutex<Vec<String>>);

        impl Notifier for Deferred {
            fn post(&self, _: &str, _: &str, _: &str) {
                unreachable!();
            }
            fn post_rich_reporting(&self, _: &RichNotification, done: PostDone) {
                self.0.send(done).expect("post received");
            }
            fn remove(&self, ids: &[String]) {
                self.1.lock().unwrap().extend_from_slice(ids);
            }
            fn app_active(&self) -> bool {
                false
            }
        }

        for failed in [false, true] {
            let app = NotesApp::new("close-during-sub");
            let (tx, rx) = mpsc::channel();
            let notifier = Arc::new(Deferred(tx, Mutex::default()));
            let removed = || notifier.1.lock().unwrap().clone();
            assert!(app.0.web_notifier.set(notifier.clone()).is_ok());
            let id = format!("web:close-sub-{failed}");
            let first = post_visible(&id, "sub-pred");
            let next = note_posted(&id, "sub-repl");
            let rich = posted_rich(&id, "sub-repl", next, None);
            let icon = TempIcon::new(None);
            app.0
                .post_web(&rich, icon, SentWeb::default(), crate::counted::token());
            let report = rx.try_recv().unwrap();
            app.0.close_web_notification("sub-pred");
            assert!(removed().is_empty() && posted_entry(&id).unwrap().post == next);
            assert!(!with_book(|b| book_click(b, &id, "sub-pred", first)));
            report(PostReport {
                failed,
                ..Default::default()
            });
            app.0.pump();
            assert_eq!(removed(), if failed { vec![id.clone()] } else { vec![] });
            assert_eq!(posted_entry(&id).map(|e| e.post), (!failed).then_some(next));
            if !failed {
                app.0.close_web_notification("sub-repl");
            }
        }
    }

    #[test]
    fn book_replacement_and_close_state_machine() {
        let settled = |b: &mut Book, id, w| {
            let p = b.note_posted(id, w);
            assert!(!b.settle_post(id, p, false));
            p
        };
        let submitted = |b: &mut Book, id, w| {
            let p = b.note_posted(id, w);
            assert!(b.submitted(id, p));
            p
        };

        let mut b = Book::default();
        let id = "web:submitted-click";
        let _ = settled(&mut b, id, "visible");
        let repl = submitted(&mut b, id, "replacement");
        let next = b.note_posted(id, "next");
        assert!(book_click(&mut b, id, "replacement", repl));
        b.settle_post(id, repl, false);
        assert!(!book_click(&mut b, id, "replacement", repl));
        assert_eq!(b.posted[id].current().unwrap().post, next);

        let id = "web:queued-close";
        let first = submitted(&mut b, id, "first");
        let second = submitted(&mut b, id, "second");
        let closed = b.close_engine("second");
        assert!(closed.native.is_empty() && closed.submissions == [(id.to_owned(), second)]);
        assert!(!b.settle_post(id, second, true) && !b.settle_post(id, first, false));
        assert!(book_click(&mut b, id, "first", first));

        let id = "web:earlier";
        let earlier = submitted(&mut b, id, "earlier");
        let repl = b.note_posted(id, "repl2");
        b.settle_post(id, repl, true);
        b.settle_post(id, earlier, false);
        assert!(book_click(&mut b, id, "earlier", earlier));

        let id = "web:late-winrt-failure";
        let earlier = settled(&mut b, id, "earlier2");
        let latest = b.note_posted(id, "latest");
        b.invalidate_confirmed(id, earlier);
        assert!(!book_click(&mut b, id, "earlier2", earlier));
        b.settle_post(id, latest, false);
        b.invalidate_confirmed(id, earlier);
        assert_eq!(b.posted[id].current().unwrap().post, latest);
        b.invalidate_confirmed(id, latest);
        assert!(!b.posted.contains_key(id));

        for failed in [false, true] {
            let mut b = Book::default();
            let id = "web:close-submitted-replacement";
            let first = settled(&mut b, id, "predecessor");
            let repl = submitted(&mut b, id, "replacement");
            assert!(b.close_engine("replacement").native.is_empty());
            assert!(!book_click(&mut b, id, "replacement", repl));
            assert_eq!(b.settle_post(id, repl, failed), !failed);
            assert_eq!(b.take_deferred_withdrawal(id), !failed);
            assert_eq!(book_click(&mut b, id, "predecessor", first), failed);
        }
    }

    #[test]
    fn telemetry_counts_shim_and_engine_responses() {
        let taken = |field: &str| {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get(field)
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        let _started = crate::telemetry::test_client::start_isolated(true);
        let app = NotesApp::new("notes-telemetry");
        let _ = taken("web_notifications_from_shim");
        let _ = taken("worker_notification_responses");
        for n in 0..2 {
            let note = WebNote {
                wire: format!("wk-shim-{n}"),
                title: "Hi".into(),
                body: "there".into(),
                icon: None,
                tag: String::new(),
                silent: true,
                origin: "https://notes.example".into(),
            };
            app.0.show_web_notification(&app.1, note);
        }
        assert_eq!(taken("web_notifications_from_shim"), 2);
        let eng = super::super::notification_hub::ENGINE_RESPONSE_ID;
        let other = plain_resp("other:1", "click");
        assert!(app.0.handle_notification_response(&plain_resp(eng, "")));
        assert!(!app.0.handle_notification_response(&other));
        assert_eq!(taken("worker_notification_responses"), 1);
    }

    #[test]
    fn ids_schemes_and_persistent_page_notifications() {
        let (p, scope) = ("w10-notify", "https://a.com/app/");
        let (a, b) = ("https://a.com", "https://b.com");
        assert_eq!(fetched_icon_failure(None), Some("download_failed"));
        assert_eq!(fetched_icon_failure(Some(&[])), Some("empty"));
        assert_eq!(fetched_icon_failure(Some(&[1, 2])), None);
        assert_eq!(local_icon_failure("nonsense"), Some("invalid_url"));

        assert_eq!(mac_id("work", a, "", "w"), "web:w");
        let tagged = mac_id("work", a, "t", "w1");
        assert!(tagged.starts_with("web:") && tagged == mac_id("work", a, "t", "w2"));
        assert!(tagged != mac_id("home", a, "t", "w1") && tagged != mac_id("work", b, "t", "w1"));
        let tab = TabId::from("tab-mw-1");
        let wire = page_wire_id(&tab, "3");
        assert!(wire.starts_with("wk-n") && live_page(&wire) == Some((tab, "3".into())));
        assert_eq!(live_page("wk-n0000-7"), None);
        let js = reply_script(&json!({ "type": "permission" }));
        assert!(js.contains("ardia:notification-reply"));
        assert_eq!(site_label("https://a.com:8443"), "a.com:8443");

        for (w, t, rep) in [
            ("wk-n1", "x", None),
            ("wk-n2", "y", None),
            ("wk-n3", "x", Some("wk-n1")),
        ] {
            let e = ShownEntry {
                wire: w.into(),
                profile: p.into(),
                tag: t.into(),
                scope: scope.into(),
                origin: a.into(),
                entry: json!({ "title": w }),
            };
            assert_eq!(remember_shown(e).as_deref(), rep);
        }
        let items = listed(p, scope, "");
        assert!(items.len() == 2 && items[1]["id"] == "wk-n3" && listed(p, scope, "y").len() == 1);
        assert!(shows("wk-n2", p, a) && !shows("wk-n2", p, b));
        assert_eq!(forget_shown("wk-n2").map(|e| e.tag).as_deref(), Some("y"));
        assert!(!shows("wk-n2", p, a));
        let sc = |u| scope_of(&json!({ "scope": u }), a);
        assert_eq!(sc(scope).as_deref(), Some(scope));
        assert_eq!(sc("https://b.com/"), None);
    }

    #[test]
    fn permission_asks_respect_documents_and_prompt_limits() {
        let a = "https://a.com";
        let new_ask = |r: Asking| match r {
            Asking::New(id) => id,
            other => panic!("expected Asking::New, got {other:?}"),
        };
        let (tab, other) = (TabId::from("tab-ask-commit"), TabId::from("tab-ask-other"));
        let ask = |t: &TabId| new_ask(with_book(|b| b.ask(t, "p1", a, "p")));
        let (old, kept) = (ask(&tab), ask(&other));
        assert_eq!(forget_asks(&tab), vec![old.clone()]);
        assert!(with_book(
            |b| !b.asked.contains_key(&old) && b.asked.contains_key(&kept)
        ));
        assert_ne!(ask(&tab), old);
        let page = super::services::NOTIFY_PAGE_SCRIPT;
        assert!(page.contains(r#"const id = "p" + token + "-" + ++next;"#));
        forget_asks(&tab);
        forget_asks(&other);

        let tab = TabId::from("tab-ask-late");
        let ask_in = |doc, id| with_book(|b| b.ask_in(doc, &tab, id, a, "p"));
        let doc = with_book(|b| b.document(&tab));
        assert!(forget_asks(&tab).is_empty() && ask_in(doc, "pold-1") == Asking::Gone);
        assert!(with_book(|b| b.asked.values().all(|x| x.tab != tab)));
        let fresh = new_ask(ask_in(with_book(|b| b.document(&tab)), "pnew-1"));
        assert!(with_book(|b| b.asked.contains_key(&fresh)));
        forget_asks(&tab);

        let mut book = Book::default();
        let tab = TabId::from("tab-ask-1");
        let req = new_ask(book.ask(&tab, "1", a, "p"));
        assert_eq!(book.ask(&tab, "2", a, "p"), Asking::Joined);
        let _ = new_ask(book.ask(&tab, "3", "https://b.com", "p"));
        let _ = new_ask(book.ask(&TabId::from("tab-ask-2"), "4", a, "p"));
        assert_eq!(book.asked[&req].page_ids, vec!["1", "2"]);
        for n in 2..WAITERS_PER_PROMPT {
            assert_eq!(book.ask(&tab, &format!("x{n}"), a, "p"), Asking::Joined);
        }
        assert_eq!(book.ask(&tab, "over", a, "p"), Asking::Full);
    }

    #[test]
    fn icons_are_fitted_isolated_and_cleaned_up() {
        use base64::Engine as _;

        let rm = |p: &PathBuf| {
            let _ = std::fs::remove_file(p);
        };
        let check_pair = |a: PathBuf, b: PathBuf| {
            let ok = a != b && a.exists() && b.exists();
            rm(&a);
            rm(&b);
            assert!(ok);
        };
        let dims = |bytes: &[u8]| {
            let img = image::load_from_memory(bytes).unwrap();
            (img.width(), img.height())
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(png_of(200, 100));
        let uri = format!("data:image/png;base64,{b64}");
        let pid = std::process::id();
        let file = icon_file(&format!("web:work|https://a.com#t{pid}"), &uri).unwrap();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with(".png") && !name.contains("a-com") && !name.contains("work"));
        let sl = icon_file("web:a/b", &uri).unwrap();
        let da = icon_file("web:a-b", &uri).unwrap();
        check_pair(sl, da);
        assert_eq!(dims(&std::fs::read(&file).unwrap()), (ICON_SIDE, ICON_SIDE));
        rm(&file);
        let bad = "data:image/png;base64,iVBORw0KGgo=";
        assert!(icon_file("web:z", bad).is_none());
        assert!(icon_file("web:y", "javascript:alert(1)").is_none());
        let fail = icon_file_or_failure("web:y", bad);
        assert_eq!(fail, (None, Some("undecodable")));
        assert_eq!(percent_decode("a%20b"), b"a b");

        let png = png_of(16, 16);
        let id = format!("web:replaced{pid}");
        let f1 = write_icon_file(&id, &png).unwrap();
        let f2 = write_icon_file(&id, &png).unwrap();
        check_pair(f1, f2);

        let (mac, wire) = (format!("web:owned{pid}"), "wire-same");
        let (p1, p2) = (note_posted(&mac, wire), note_posted(&mac, wire));
        let file = write_icon_file(&mac, &png).unwrap();
        let guard = TempIcon::new(Some(file.clone()));
        assert!(!still_owns(&posted_rich(&mac, wire, p1, guard.path())));
        assert!(still_owns(&posted_rich(&mac, wire, p2, None)));
        drop(guard);
        assert!(!file.exists());
        with_book(|b| b.posted.remove(&mac));

        for (failed, icon, kept) in [
            (true, IconPosted::None, false),
            (false, IconPosted::Rejected(None), false),
            (false, IconPosted::Copied, false),
            (false, IconPosted::Attached, true),
        ] {
            let rep = PostReport {
                failed,
                icon,
                ..Default::default()
            };
            let file = write_icon_file("web:settled", &png).unwrap();
            let mut guard = TempIcon::new(Some(file.clone()));
            guard.settle(&rep);
            drop(guard);
            let there = file.exists();
            rm(&file);
            assert_eq!(there, kept, "{rep:?}");
        }

        assert_eq!(dims(&icon_png(&png).unwrap()), (16, 16));
        let raw = icon_png(&png_of(50, 300)).unwrap();
        let tall = image::load_from_memory(&raw).unwrap().to_rgba8();
        let px = (tall.get_pixel(0, 32)[3], tall.get_pixel(32, 32)[3]);
        assert_eq!((tall.dimensions(), px), ((64, 64), (0, 255)));
        assert!(icon_png(b"not an image").is_none() && icon_png(&png_of(4097, 1)).is_none());
        for (k, bytes) in [
            ("web:a", None),
            ("web:b", Some(Vec::new())),
            ("web:c", Some(vec![0; MAX_FETCHED_ICON_BYTES + 1])),
        ] {
            assert!(fetched_icon_file(k, bytes).is_none());
        }
        rm(&fetched_icon_file("web:d", Some(png_of(128, 128))).unwrap());
        assert!(is_remote_icon("https://a.example/i.png"));
        assert!(!is_remote_icon("data:image/png;base64,"));
    }

    #[test]
    fn worker_windows_open_in_the_first_main_window_of_the_profile() {
        let app = notes_coordinator("w10n", true);
        let store = app.store();
        assert!(worker_window_for(&store.snapshot(), "").is_none());
        for kind in [WindowKind::Incognito, WindowKind::Main] {
            let act = Action::OpenWindow {
                kind,
                profile: None,
                url: None,
                frame: None,
            };
            let _ = store.dispatch(act);
        }
        let s = store.snapshot();
        let is_main =
            |id: &&ardia_state::WindowId| s.window(id.as_str()).unwrap().kind == WindowKind::Main;
        let main = s.window_order.iter().find(is_main).cloned().unwrap();
        let profile = s.window(main.as_str()).unwrap().profile_id.clone();
        let engine = s.engine_profile(&profile);
        assert_eq!(worker_window_for(&s, &engine), Some((main, profile)));
        assert!(worker_window_for(&s, "someone-else").is_none());
    }
}
