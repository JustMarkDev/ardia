pub(crate) mod oauth;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime};

use ardia_state::sync_engine::scope::TransportError;
use ardia_state::sync_engine::sync_core::is_tag;
use md5::{Digest, Md5};
use parking_lot::Mutex;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

pub(super) use oauth::{Credentials, configured};

const API: &str = "https://www.googleapis.com/";
const ROOT: &str = "ardia-sync-v1.root.";
const PREFIX: &str = "ardia-sync-v1.";
const BINARY: &str = "application/octet-stream";
const METADATA_LIMIT: usize = 4 * 1024 * 1024;
pub(super) const MEDIA_LIMIT: usize = 4_000_000;
const CYCLE_LIMIT: Duration = Duration::from_secs(24);

fn accept_blocking_stream(listener: &TcpListener) -> io::Result<TcpStream> {
    let (stream, _) = listener.accept()?;
    stream.set_nonblocking(false)?;
    Ok(stream)
}

static HTTP: LazyLock<Option<(tokio::runtime::Runtime, reqwest::Client)>> = LazyLock::new(|| {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let client = reqwest::Client::builder()
        .redirect_policy(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()
        .ok()?;
    Some((runtime, client))
});

#[derive(Debug, thiserror::Error)]
pub(super) enum Problem {
    #[error("Google Drive is unavailable. Check your connection and try again.")]
    Unavailable,
    #[error("The Google Drive sync marker isn’t visible yet.")]
    MarkerNotVisible,
    #[error("Reconnect Google Drive to keep syncing.")]
    Access,
    #[error("Google Drive is limiting sync requests.")]
    Limited,
    #[error("Google Drive’s storage or daily quota was reached.")]
    Quota,
    #[error("Google Drive returned an incomplete sync response.")]
    Invalid,
    #[error("This sync file is too large for Google Drive sync.")]
    TooLarge,
    #[error("This Google Drive sync was deleted. Set up a new sync instead.")]
    Deleted,
}

impl From<Problem> for io::Error {
    fn from(value: Problem) -> Self {
        Self::other(value)
    }
}

impl From<Problem> for TransportError {
    fn from(value: Problem) -> Self {
        Self::Unreadable(value.to_string())
    }
}

struct Response {
    status: StatusCode,
    headers: reqwest::header::HeaderMap,
    body: Vec<u8>,
}

impl Response {
    fn json(&self) -> Result<Value, Problem> {
        serde_json::from_slice(&self.body).map_err(|_| Problem::Invalid)
    }

    fn string_header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }
}

fn http(
    at: Instant,
    method: Method,
    url: Url,
    headers: &[(&str, &str)],
    body: Option<Vec<u8>>,
    size: usize,
    media: bool,
) -> Result<Response, Problem> {
    #[cfg(test)]
    let url = tests::redirect(url);
    let remaining = at
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(12));
    if remaining.is_zero() {
        return Err(Problem::Unavailable);
    }
    let (runtime, client) = HTTP.as_ref().ok_or(Problem::Unavailable)?;
    let mut request = client.request(method, url).timeout(remaining);
    for (k, v) in headers {
        request = request.header(*k, *v);
    }
    if let Some(body) = body {
        request = request.body(body);
    }
    runtime.block_on(async move {
        let mut answer = request.send().await.map_err(|_| Problem::Unavailable)?;
        let status = answer.status();
        let cap = if status.is_success() { size } else { 32 * 1024 };
        let mut body = Vec::new();
        if answer.content_length().is_some_and(|len| len > cap as u64) {
            if !media && status.is_success() {
                return Err(Problem::Invalid);
            }
        } else {
            loop {
                match answer.chunk().await {
                    Ok(Some(chunk)) if body.len() + chunk.len() <= cap => {
                        body.extend_from_slice(&chunk)
                    }
                    Ok(Some(_)) if !media && status.is_success() => return Err(Problem::Invalid),
                    Ok(Some(_)) => {
                        body.clear();
                        break;
                    }
                    Ok(None) => break,
                    Err(_) => return Err(Problem::Unavailable),
                }
            }
        }
        Ok(Response {
            status,
            headers: answer.headers().clone(),
            body,
        })
    })
}

fn endpoint(path: &str, params: &[(&str, &str)]) -> Url {
    let mut url = Url::parse(API)
        .expect("Google Drive URL")
        .join(path)
        .expect("Google Drive path");
    if !params.is_empty() {
        url.query_pairs_mut().extend_pairs(params);
    }
    url
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
    pub size: u64,
    modified: SystemTime,
}

impl Entry {
    pub fn age(&self) -> i64 {
        SystemTime::now()
            .duration_since(self.modified)
            .map_or(0, |age| age.as_millis().min(i64::MAX as u128) as i64)
    }
}

#[derive(Default)]
pub(super) struct Backoff {
    until: Option<Instant>,
    steps: u32,
}

impl Backoff {
    fn admit(&self) -> Result<(), Problem> {
        if self.until.is_some_and(|until| until > Instant::now()) {
            Err(Problem::Limited)
        } else {
            Ok(())
        }
    }

    fn limit(&mut self, reply: &Response) {
        let jitter = u64::from(uuid::Uuid::new_v4().as_bytes()[0]) * 4;
        let automatic = Duration::from_millis((500_u64 << self.steps.min(6)) + jitter);
        let hinted = reply
            .string_header("retry-after")
            .and_then(|value| {
                value
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .map(Duration::from_secs)
                    .or_else(|| {
                        let stamp = jiff::fmt::rfc2822::DateTimeParser::new()
                            .parse_timestamp(value)
                            .ok()?;
                        SystemTime::try_from(stamp)
                            .ok()?
                            .duration_since(SystemTime::now())
                            .ok()
                    })
            })
            .unwrap_or_default();
        self.until =
            Instant::now().checked_add(automatic.max(hinted.min(Duration::from_secs(86_400))));
        self.steps = self.steps.saturating_add(1);
    }
}

pub(super) struct Drive {
    pub credentials: Arc<Credentials>,
    at: Instant,
    chain_ok: Mutex<Option<bool>>,
    read_budget: Mutex<ReadBudget>,
}

struct ReadBudget {
    started: bool,
    preferred: Option<String>,
    requests: usize,
    bytes: u64,
}

impl Drive {
    pub fn new(credentials: Arc<Credentials>) -> Self {
        Self {
            credentials,
            at: Instant::now() + CYCLE_LIMIT,
            chain_ok: Mutex::new(None),
            read_budget: Mutex::new(ReadBudget {
                started: false,
                preferred: None,
                requests: 0,
                bytes: 0,
            }),
        }
    }

    pub fn begin_read(&self) {
        let mut budget = self.read_budget.lock();
        if !budget.started {
            budget.started = true;
            budget.preferred = self.credentials.waiting_scopes.lock().pop_front();
            let now = Instant::now();
            self.credentials
                .rejected_copies
                .lock()
                .retain(|_, until| *until > now);
        }
    }

    pub fn prioritize<T>(&self, scope: &str, by_name: BTreeMap<String, T>) -> Vec<(String, T)> {
        let mut pairs: Vec<_> = by_name.into_iter().collect();
        if let Some(last) = self.credentials.last_read.lock().get(scope) {
            let start = pairs.partition_point(|(id, _)| id <= last);
            pairs.rotate_left(start);
        }
        pairs
    }

    pub fn has_read_time(&self) -> bool {
        self.at.saturating_duration_since(Instant::now()) > Duration::from_secs(13)
    }

    pub fn admit_read(&self, scope: &str, id: &str, size: u64) -> bool {
        let mut budget = self.read_budget.lock();
        if budget
            .preferred
            .as_ref()
            .is_some_and(|preferred| preferred != scope)
            || budget.requests >= 24
            || budget.bytes >= MEDIA_LIMIT as u64
            || !self.has_read_time()
        {
            let mut waiting = self.credentials.waiting_scopes.lock();
            if !waiting.iter().any(|pending| pending == scope) {
                waiting.push_back(scope.to_owned());
            }
            return false;
        }
        budget.requests += 1;
        budget.bytes += size.min(MEDIA_LIMIT as u64);
        self.credentials
            .last_read
            .lock()
            .insert(scope.to_owned(), id.to_owned());
        true
    }

    pub fn finish_read(&self, scope: &str) {
        let mut budget = self.read_budget.lock();
        if budget.preferred.as_deref() == Some(scope) {
            budget.preferred = None;
        }
    }

    pub fn rejected(&self, row: &Entry) -> bool {
        self.credentials
            .rejected_copies
            .lock()
            .get(row)
            .is_some_and(|until| *until > Instant::now())
    }

    pub fn reject_copy(&self, row: Entry) {
        let mut rejected = self.credentials.rejected_copies.lock();
        if rejected.len() < 4096 {
            rejected.insert(row, Instant::now() + Duration::from_secs(300));
        }
    }

    pub fn chains(&self) -> Result<HashSet<String>, Problem> {
        let found = self.list(ROOT, true)?;
        let (mut chains, mut deleted) = (HashSet::new(), HashSet::new());
        for row in found.into_iter().filter(|row| row.size == 0) {
            let Some((tag, kind)) = row
                .name
                .strip_prefix(ROOT)
                .and_then(|name| name.split_once('.'))
            else {
                continue;
            };
            match kind {
                "chain" => {
                    chains.insert(tag.to_owned());
                }
                "deleted" => {
                    deleted.insert(tag.to_owned());
                }
                _ => {}
            }
        }
        Ok(chains.difference(&deleted).cloned().collect())
    }

    pub fn state(&self, chain: &str) -> Result<bool, Problem> {
        let mut cached = self.chain_ok.lock();
        if let Some(exists) = *cached {
            return Ok(exists);
        }
        let found = self.list(&format!("{ROOT}{chain}."), true)?;
        let mark = |suffix: &str| {
            found
                .iter()
                .any(|row| row.name.ends_with(suffix) && row.size == 0)
        };
        let exists = match (mark(".deleted"), mark(".chain")) {
            (true, _) => false,
            (false, true) => true,
            (false, false) => return Err(Problem::MarkerNotVisible),
        };
        *cached = Some(exists);
        Ok(exists)
    }

    pub fn create_chain(&self, chain: &str) -> Result<(), Problem> {
        let found = self.list(&format!("{ROOT}{chain}."), true)?;
        if found
            .iter()
            .any(|row| row.name.ends_with(".deleted") && row.size == 0)
        {
            return Err(Problem::Deleted);
        }
        if !found
            .iter()
            .any(|row| row.name.ends_with(".chain") && row.size == 0)
        {
            self.create(&format!("{ROOT}{chain}.chain"), &[])?;
        }
        *self.chain_ok.lock() = Some(true);
        Ok(())
    }

    pub fn delete_chain(&self, chain: &str) -> Result<(), Problem> {
        let prefix = format!("{PREFIX}{chain}.");
        let deleted = format!("{ROOT}{chain}.deleted");
        let markers = self.list(&format!("{ROOT}{chain}."), true)?;
        self.list(&prefix, true)?;
        if !markers
            .iter()
            .any(|row| row.name == deleted && row.size == 0)
        {
            self.create(&deleted, &[])?;
        }
        let mut files = self.list(&prefix, true)?;
        files.sort_by_key(|row| row.name.ends_with(".scope"));
        for row in files
            .into_iter()
            .chain(markers.into_iter().filter(|row| row.name != deleted))
        {
            self.delete(&row)?;
        }
        *self.chain_ok.lock() = Some(false);
        Ok(())
    }

    pub fn scope(&self, chain: &str, scope: &str) -> Result<BTreeMap<String, Vec<Entry>>, Problem> {
        let prefix = format!("{PREFIX}{chain}.{scope}.");
        let mut rows = BTreeMap::<String, Vec<Entry>>::new();
        for row in self.list(&prefix, true)? {
            if let Some(id) = row
                .name
                .strip_prefix(&prefix)
                .and_then(|name| name.strip_suffix(".nns"))
            {
                rows.entry(id.to_owned()).or_default().push(row);
            }
        }
        Ok(rows)
    }

    pub fn candidates(&self, chain: &str, scope: &str, id: &str) -> Result<Vec<Entry>, Problem> {
        self.list(&format!("{PREFIX}{chain}.{scope}.{id}.nns"), false)
    }

    pub fn write(&self, chain: &str, scope: &str, id: &str, data: &[u8]) -> Result<(), Problem> {
        let marker = format!("{PREFIX}{chain}.{scope}.scope");
        if !self.list(&marker, false)?.iter().any(|row| row.size == 0) {
            self.create(&marker, &[])?;
        }
        self.create(&format!("{PREFIX}{chain}.{scope}.{id}.nns"), data)
    }

    fn list(&self, name: &str, prefix: bool) -> Result<Vec<Entry>, Problem> {
        let comparison = if prefix { "contains" } else { "=" };
        let filter = format!(
            "trashed = false and 'appDataFolder' in parents and name {comparison} '{name}'"
        );
        let mut url = endpoint(
            "drive/v3/files",
            &[
                ("spaces", "appDataFolder"),
                ("q", &filter),
                ("pageSize", "1000"),
                (
                    "fields",
                    "nextPageToken,incompleteSearch,files(id,name,size,modifiedTime,mimeType)",
                ),
            ],
        );
        let mut next = HashSet::new();
        let mut entries = BTreeMap::new();
        loop {
            let response = self.call(Method::GET, url.clone(), &[], None, METADATA_LIMIT, false)?;
            let page: Page =
                serde_json::from_slice(&response.body).map_err(|_| Problem::Invalid)?;
            if page.incomplete_search {
                return Err(Problem::Invalid);
            }
            for row in page.files {
                let scoped = if prefix {
                    row.name.starts_with(name)
                } else {
                    row.name == name
                };
                if !scoped || !valid_name(&row.name) || row.mime_type != BINARY {
                    continue;
                }
                let entry = row.checked()?;
                if entries.get(&entry.id).is_some_and(|old| old != &entry) {
                    return Err(Problem::Invalid);
                }
                entries.insert(entry.id.clone(), entry);
            }
            let Some(token) = page.next_page_token.filter(|token| !token.is_empty()) else {
                break;
            };
            if token.len() > 4096 || next.len() >= 256 || !next.insert(token.clone()) {
                return Err(Problem::Invalid);
            }
            url.query_pairs_mut().clear().extend_pairs([
                ("spaces", "appDataFolder"),
                ("q", &filter),
                ("pageSize", "1000"),
                (
                    "fields",
                    "nextPageToken,incompleteSearch,files(id,name,size,modifiedTime,mimeType)",
                ),
                ("pageToken", &token),
            ]);
        }
        Ok(entries.into_values().collect())
    }

    pub fn download(&self, row: &Entry) -> Result<Option<Vec<u8>>, Problem> {
        if !(1..=MEDIA_LIMIT as u64).contains(&row.size) {
            return Ok(None);
        }
        let answer = self.call(
            Method::GET,
            endpoint(&format!("drive/v3/files/{}", row.id), &[("alt", "media")]),
            &[],
            None,
            row.size as usize,
            true,
        )?;
        Ok(
            (answer.status == StatusCode::OK && answer.body.len() as u64 == row.size)
                .then_some(answer.body),
        )
    }

    pub fn delete(&self, row: &Entry) -> Result<(), Problem> {
        self.call(
            Method::DELETE,
            endpoint(&format!("drive/v3/files/{}", row.id), &[]),
            &[],
            None,
            0,
            false,
        )?;
        Ok(())
    }

    fn create(&self, name: &str, bytes: &[u8]) -> Result<(), Problem> {
        if !valid_name(name) {
            return Err(Problem::Invalid);
        }
        if bytes.len() > MEDIA_LIMIT {
            return Err(Problem::TooLarge);
        }
        let ids = self
            .call(
                Method::GET,
                endpoint(
                    "drive/v3/files/generateIds",
                    &[("count", "1"), ("space", "appDataFolder")],
                ),
                &[],
                None,
                METADATA_LIMIT,
                false,
            )?
            .json()?;
        let id = ids
            .get("ids")
            .and_then(|ids| ids.get(0))
            .and_then(Value::as_str)
            .filter(|s| valid_id(s))
            .ok_or(Problem::Invalid)?;
        let metadata =
            json!({"id": id, "name": name, "parents": ["appDataFolder"], "mimeType": BINARY});
        let boundary = uuid::Uuid::new_v4().simple().to_string();
        let content_type = format!("multipart/related; boundary={boundary}");
        let mut body = format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{boundary}\r\nContent-Type: {BINARY}\r\n\r\n").into_bytes();
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let send = |body| {
            self.call(
                Method::POST,
                endpoint(
                    "upload/drive/v3/files",
                    &[("uploadType", "multipart"), ("fields", "id")],
                ),
                &[("content-type", &content_type)],
                Some(body),
                METADATA_LIMIT,
                false,
            )
        };
        let made = match send(body.clone()) {
            Err(Problem::Unavailable) => send(body),
            reply => reply,
        };
        match made {
            Ok(reply)
                if reply.status.is_success()
                    && reply
                        .json()
                        .ok()
                        .is_some_and(|body| body.get("id").and_then(Value::as_str) == Some(id)) =>
            {
                Ok(())
            }
            Ok(_) | Err(Problem::Unavailable) => self.confirm(id, name, bytes),
            Err(other) => Err(other),
        }
    }

    fn confirm(&self, id: &str, name: &str, bytes: &[u8]) -> Result<(), Problem> {
        let row = self
            .call(
                Method::GET,
                endpoint(
                    &format!("drive/v3/files/{id}"),
                    &[("fields", "id,name,size,mimeType,md5Checksum")],
                ),
                &[],
                None,
                METADATA_LIMIT,
                false,
            )?
            .json()?;
        let digest = format!("{:x}", Md5::digest(bytes));
        if row.get("id").and_then(Value::as_str) == Some(id)
            && row.get("name").and_then(Value::as_str) == Some(name)
            && row.get("mimeType").and_then(Value::as_str) == Some(BINARY)
            && row
                .get("size")
                .and_then(Value::as_str)
                .and_then(|size| size.parse().ok())
                == Some(bytes.len())
            && row.get("md5Checksum").and_then(Value::as_str) == Some(&digest)
        {
            Ok(())
        } else {
            Err(Problem::Unavailable)
        }
    }

    fn call(
        &self,
        method: Method,
        url: Url,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
        cap: usize,
        media: bool,
    ) -> Result<Response, Problem> {
        self.credentials.backoff.lock().admit()?;
        let token = self.credentials.token(self.at)?;
        let bearer = format!("Bearer {}", token.as_str());
        let mut headers = headers.to_vec();
        headers.push(("authorization", &bearer));
        let delete = method == Method::DELETE;
        let create = method == Method::POST;
        let reply = http(self.at, method, url, &headers, body, cap, media)?;
        match reply.status {
            code if code == StatusCode::TOO_MANY_REQUESTS
                || code == StatusCode::FORBIDDEN && is_rate_limit(&reply) =>
            {
                self.credentials.backoff.lock().limit(&reply);
                Err(Problem::Limited)
            }
            StatusCode::FORBIDDEN
                if has_reason(
                    &reply,
                    &[
                        "storageQuotaExceeded",
                        "dailyLimitExceeded",
                        "activeItemCreationLimitExceeded",
                    ],
                ) =>
            {
                Err(Problem::Quota)
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                self.credentials.refused(reply.status, token.as_str());
                Err(Problem::Access)
            }
            code if code.is_success()
                || create && code == StatusCode::CONFLICT
                || (delete || media) && code == StatusCode::NOT_FOUND =>
            {
                *self.credentials.backoff.lock() = Backoff::default();
                Ok(reply)
            }
            _ => Err(Problem::Unavailable),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    next_page_token: Option<String>,
    #[serde(default)]
    incomplete_search: bool,
    files: Vec<Metadata>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    id: String,
    name: String,
    size: Option<String>,
    modified_time: Option<String>,
    mime_type: String,
}

impl Metadata {
    fn checked(self) -> Result<Entry, Problem> {
        let size = self
            .size
            .and_then(|s| s.parse().ok())
            .ok_or(Problem::Invalid)?;
        let modified = self
            .modified_time
            .as_deref()
            .and_then(|s| s.parse::<jiff::Timestamp>().ok())
            .and_then(|time| SystemTime::try_from(time).ok())
            .ok_or(Problem::Invalid)?;
        if !valid_id(&self.id) {
            return Err(Problem::Invalid);
        }
        Ok(Entry {
            id: self.id,
            name: self.name,
            size,
            modified,
        })
    }
}

fn valid_id(id: &str) -> bool {
    (1..=256).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn valid_name(name: &str) -> bool {
    let Some(name) = name.strip_prefix(PREFIX) else {
        return false;
    };
    match name.split('.').collect::<Vec<_>>().as_slice() {
        ["root", chain, "chain" | "deleted"] => is_tag(chain),
        [chain, scope, "scope"] => is_tag(chain) && is_tag(scope),
        [chain, scope, id, "nns"] => is_tag(chain) && is_tag(scope) && is_tag(id),
        _ => false,
    }
}

fn is_rate_limit(reply: &Response) -> bool {
    has_reason(reply, &["rateLimitExceeded", "userRateLimitExceeded"])
}

fn has_reason(reply: &Response, reasons: &[&str]) -> bool {
    reply.json().ok().is_some_and(|json| {
        json.pointer("/error/errors")
            .and_then(Value::as_array)
            .is_some_and(|errors| {
                errors.iter().any(|error| {
                    error
                        .get("reason")
                        .and_then(Value::as_str)
                        .is_some_and(|reason| reasons.contains(&reason))
                })
            })
    })
}
