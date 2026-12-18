use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::Services;
use ardia_state::control_scope::PerScope;
use futures::FutureExt as _;
use futures::future::LocalBoxFuture;
use parking_lot::Mutex;
use serde_json::Value;

use super::telemetry::{self, SiteDataSkip};

mod cookies;
mod drm_storage;
mod ledger;
mod merge;
#[cfg(target_os = "macos")]
pub mod native;
#[cfg_attr(target_os = "macos", path = "site_data/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "site_data/stub.rs")]
mod platform;
mod writes;

pub use cookies::*;
pub use drm_storage::{
    DrmStorageKind, classify_drm_storage, foreign_webkit_drm_entries, plan_origin_storage_carry,
};
pub use ledger::*;
pub use merge::{
    CarryCause, Merged, SiteReach, SourceWins, merge_into, merge_site_cookies, merge_site_storage,
};
pub use platform::{WebKitClearSnapshot, execute_webkit_site_clear, snapshot_webkit_site_clear};
pub use writes::*;

pub type StillWanted = std::rc::Rc<dyn Fn() -> bool>;
pub type StorageItems = Vec<(String, String)>;

pub const DOC: &str = "site-data-carry.json";
pub const DOC_VERSION: u64 = 1;
pub const CARRY_DEADLINE: Duration = Duration::from_millis(1500);
pub const LOOKUP_DEADLINE: Duration = Duration::from_millis(400);
pub const SAVE_DELAY: Duration = Duration::from_secs(5);
pub const MAX_SITES: usize = 400;
pub const MAX_ORIGINS: usize = 6;
pub const MAX_HOPS: usize = 6;
pub const MAX_COOKIE_KEYS: usize = 20_000;
pub const MAX_STORAGE_ORIGINS: usize = 400;
pub const TOUCH_STEP_MS: f64 = 5_000.0;
pub const HOP_WINDOW_MS: f64 = 3.0 * 60_000.0;
pub const MAX_READ_DOMAINS: usize = 64;
pub const MAX_WEBKIT_COOKIES: usize = 4000;
pub const MAX_EXPORTED: usize = 500;
pub const RECENT_LIMIT: usize = 30;

pub type Base = BTreeMap<String, String>;

pub fn web_origin(url: &str) -> Option<String> {
    super::site_settings::origin_of(url)
}

pub fn host_of_origin(origin: &str) -> String {
    url::Url::parse(origin)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
        .unwrap_or_default()
}

pub async fn with_deadline<T: 'static>(
    work: impl Future<Output = T> + 'static,
    limit: Duration,
    fallback: T,
) -> T {
    let timeout = crate::counted::sleep_under("ardia-site-data-deadline", limit);
    let work = work.fuse();
    let timeout = timeout.fuse();
    futures::pin_mut!(work, timeout);
    futures::select! {
        answer = work => answer,
        _ = timeout => fallback,
    }
}

#[derive(Default)]
struct Book {
    ledger: Option<Ledger>,
    path: Option<PathBuf>,
    save_pending: bool,
    clears: HashMap<String, u64>,
    clearing: HashMap<String, usize>,
    writing: HashMap<String, usize>,
}

static DOMAINS: PerScope<HashMap<String, String>> = PerScope::new();
static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<T>(run: impl FnOnce(&mut Book) -> T) -> T {
    let mut guard = BOOK.lock();
    run(guard.get_or_insert_with(Book::default))
}

pub const CLEAR_WAIT: Duration = Duration::from_millis(1500);

pub fn clear_epoch(profile: &str) -> u64 {
    with_book(|book| book.clears.get(profile).copied().unwrap_or(0))
}

pub fn invalidate_profile_epoch(profile: &str) {
    with_book(|book| *book.clears.entry(profile.to_owned()).or_default() += 1);
}

fn clearing_now(profile: &str) -> bool {
    with_book(|book| book.clearing.contains_key(profile))
}

pub fn writes_in_flight(profile: &str) -> usize {
    with_book(|book| book.writing.get(profile).copied().unwrap_or(0))
}

pub fn write_allowed(profile: &str, epoch: u64) -> bool {
    with_book(|book| {
        book.clears.get(profile).copied().unwrap_or(0) == epoch
            && !book.clearing.contains_key(profile)
    })
}

pub fn claim_write(profile: &str, epoch: u64) -> Option<WriteClaim> {
    with_book(|book| {
        let current = book.clears.get(profile).copied().unwrap_or(0);
        if current != epoch || book.clearing.contains_key(profile) {
            return None;
        }
        *book.writing.entry(profile.to_owned()).or_insert(0) += 1;
        Some(WriteClaim(profile.to_owned()))
    })
}

pub struct WriteClaim(String);

impl Drop for WriteClaim {
    fn drop(&mut self) {
        with_book(|book| {
            if let Some(count) = book.writing.get_mut(&self.0) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    book.writing.remove(&self.0);
                }
            }
        });
    }
}

pub async fn settle_clears(profile: &str) {
    let began = Instant::now();
    while clearing_now(profile) && began.elapsed() < CLEAR_WAIT {
        let _ = super::site_sync::sleeper(super::site_sync::UNDER_WAY_POLL).await;
    }
}

pub fn begin_site_data_clear(profile: &str) -> LocalBoxFuture<'static, bool> {
    let consent = ardia_telemetry::counts::consent_in_scope();
    with_book(|book| {
        *book.clears.entry(profile.to_owned()).or_insert(0) += 1;
        *book.clearing.entry(profile.to_owned()).or_insert(0) += 1;
    });
    let cancelled = platform::cancel_queued_writes(profile);
    if cancelled > 0 {
        ardia_telemetry::counts::add_for(
            consent.as_ref(),
            "site_data_writes_cancelled_by_clear",
            cancelled as u64,
        );
    }
    let profile = profile.to_owned();
    ardia_telemetry::counts::counting_in(consent, async move {
        let began = Instant::now();
        while writes_in_flight(&profile) > 0 {
            if began.elapsed() >= CLEAR_WAIT {
                telemetry::note_site_data_skip(SiteDataSkip::ClearWaitTimeout);
                return false;
            }
            let _ = super::site_sync::sleeper(super::site_sync::UNDER_WAY_POLL).await;
        }
        true
    })
    .boxed_local()
}

pub fn suffix_subdomain_of(host: &str, target_site: &str) -> Option<String> {
    let bare = bare_domain(host);
    let target = bare_domain(target_site);
    if bare.is_empty() || target.is_empty() || bare == target {
        return None;
    }
    bare.ends_with(&format!(".{target}")).then_some(bare)
}

pub fn same_registrable_site_in(
    candidate_host: &str,
    target_site: &str,
    resolved: &HashMap<String, String>,
) -> bool {
    let bare = bare_domain(candidate_host);
    let target = bare_domain(target_site);
    if bare.is_empty() || target.is_empty() {
        return false;
    }
    if bare == target {
        return true;
    }
    bare.ends_with(&format!(".{target}")) && resolved.get(&bare).is_some_and(|site| site == &target)
}

pub fn ledger_site_clear_candidates(
    data_dir: Option<&Path>,
    profile: &str,
    target_site: &str,
) -> Vec<String> {
    with_ledger(data_dir, |ledger| {
        let Some(p) = ledger.get(profile) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for key in p.cookies.keys() {
            if let Some(host) = suffix_subdomain_of(domain_of_key(key), target_site) {
                out.push(host);
            }
        }
        for origin in p.storage.keys() {
            if let Some(host) = suffix_subdomain_of(&host_of_origin(origin), target_site) {
                out.push(host);
            }
        }
        out
    })
}

pub fn forget_site_bases(
    data_dir: Option<&Path>,
    profile: &str,
    target_site: &str,
    resolved: &HashMap<String, String>,
    cookies: bool,
    storage: bool,
) {
    let target = bare_domain(target_site);
    if target.is_empty() || (!cookies && !storage) {
        return;
    }
    let changed = with_ledger(data_dir, |ledger| {
        let Some(p) = ledger.get_mut(profile) else {
            return false;
        };
        let cookies_before = p.cookies.len();
        let storage_before = p.storage.len();
        if cookies {
            p.cookies
                .retain(|key, _| !same_registrable_site_in(domain_of_key(key), &target, resolved));
            p.prune_cookie_expiries();
        }
        if storage {
            p.storage.retain(|origin, _| {
                !same_registrable_site_in(&host_of_origin(origin), &target, resolved)
            });
        }
        p.cookies.len() != cookies_before || p.storage.len() != storage_before
    });
    if changed {
        save_now();
    }
}

pub fn resolve_domains_with_engine(
    engine: Arc<dyn ardia_engine::BrowserEngine>,
    hosts: Vec<String>,
) -> LocalBoxFuture<'static, HashMap<String, String>> {
    let mut resolved = HashMap::new();
    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    DOMAINS.with(|domains| {
        for host in hosts {
            let bare = bare_domain(&host);
            if bare.is_empty() || !seen.insert(bare.clone()) {
                continue;
            }
            if let Some(site) = domains.get(&bare) {
                resolved.insert(bare, site.clone());
            } else {
                missing.push(bare);
            }
        }
    });
    if missing.is_empty() {
        return futures::future::ready(resolved).boxed_local();
    }
    async move {
        for chunk in missing.chunks(256) {
            let chunk_vec = chunk.to_vec();
            let reply = Services::new(engine.as_ref(), "")
                .sites()
                .registrable_domains(&chunk_vec);
            let work = async move {
                let mut batch = Vec::new();
                if let Ok(value) = reply.await
                    && let Some(domains) = value.get("domains").and_then(Value::as_array)
                {
                    for (host, domain) in chunk_vec.iter().zip(domains) {
                        if let Some(domain) = domain.as_str() {
                            let site = bare_domain(domain);
                            if !site.is_empty()
                                && (host == &site || host.ends_with(&format!(".{site}")))
                            {
                                remember_domain(host, &site);
                                batch.push((host.clone(), site));
                            }
                        }
                    }
                }
                batch
            };
            for (host, site) in with_deadline(work, LOOKUP_DEADLINE, Vec::new()).await {
                resolved.insert(host, site);
            }
        }
        resolved
    }
    .boxed_local()
}

pub fn end_site_data_clear(data_dir: Option<&Path>, profile: &str, site_data: bool, history: bool) {
    with_book(|book| {
        *book.clears.entry(profile.to_owned()).or_insert(0) += 1;
        if let Some(count) = book.clearing.get_mut(profile) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                book.clearing.remove(profile);
            }
        }
    });
    if !site_data && !history {
        return;
    }
    with_ledger(data_dir, |ledger| {
        if let Some(p) = ledger.get_mut(profile) {
            if site_data {
                p.cookies.clear();
                p.webkit_cookie_expiries.clear();
                p.storage.clear();
            }
            if history {
                p.sites.clear();
            }
        }
    });
    save_now();
}

pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn with_ledger<T>(data_dir: Option<&Path>, run: impl FnOnce(&mut Ledger) -> T) -> T {
    with_book(|book| {
        if book.ledger.is_none() {
            let path = data_dir.map(|dir| dir.join(DOC));
            let text = path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            book.ledger = Some(read_ledger(&text));
            book.path = path;
        }
        run(book.ledger.get_or_insert_with(Ledger::new))
    })
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    pub static SAVES_ASKED: std::cell::RefCell<Vec<Option<ardia_telemetry::Consent>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub fn save_now() {
    let consent = ardia_telemetry::counts::consent_in_scope();
    #[cfg(any(test, feature = "test-hooks"))]
    SAVES_ASKED.with(|asked| asked.borrow_mut().push(consent.clone()));
    save_now_under(consent);
}

fn save_now_under(consent: Option<ardia_telemetry::Consent>) {
    let (path, text) = with_book(|book| {
        book.save_pending = false;
        (
            book.path.clone(),
            book.ledger.as_ref().map(ledger_json).unwrap_or_default(),
        )
    });
    let Some(path) = path else {
        return;
    };
    let saving = consent.clone();
    let started = crate::counted::thread_under("ardia-site-data-save", consent, move || {
        write_ledger_file(&path, &text, saving)
    });
    if let Err(problem) = started {
        log::debug!("the site data ledger save didn't start: {problem}");
    }
}

pub fn write_ledger_file(path: &Path, text: &str, consent: Option<ardia_telemetry::Consent>) {
    let staging = path.with_extension("json.tmp");
    if std::fs::write(&staging, text).is_ok() {
        let _ = std::fs::rename(&staging, path);
    } else {
        ardia_telemetry::counts::counting_under(consent, || {
            telemetry::note_site_data_skip(SiteDataSkip::Failure);
        });
    }
}

pub fn save_soon() {
    let start = with_book(|book| !std::mem::replace(&mut book.save_pending, true));
    if start {
        let consent = ardia_telemetry::counts::consent_in_scope();
        let saving = consent.clone();
        let started =
            crate::counted::thread_under("ardia-site-data-save-soon", consent, move || {
                std::thread::sleep(SAVE_DELAY);
                save_now_under(saving);
            });
        if let Err(problem) = started {
            log::debug!("the site data ledger save didn't start: {problem}");
        }
    }
}

pub fn site_of_host(host: &str) -> String {
    let bare = bare_domain(host);
    DOMAINS
        .with(|domains| domains.get(&bare).cloned())
        .unwrap_or(bare)
}

pub fn knows_host(host: &str) -> bool {
    DOMAINS.with(|domains| domains.contains_key(&bare_domain(host)))
}

pub fn remember_domain(host: &str, domain: &str) {
    let bare = bare_domain(host);
    let site = bare_domain(domain);
    if bare.is_empty() || site.is_empty() || !(bare == site || bare.ends_with(&format!(".{site}")))
    {
        return;
    }
    DOMAINS.with(|domains| {
        if domains.len() >= 4000
            && let Some(first) = domains.keys().next().cloned()
        {
            domains.remove(&first);
        }
        domains.insert(bare, site);
    });
}

#[derive(Clone, Debug, Default)]
pub struct WebKitRead {
    pub cookies: Vec<PageCookie>,
    pub storage: BTreeMap<String, Option<StorageItems>>,
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
pub async fn finish_webkit_read<F: Future<Output = Option<StorageItems>>>(
    cookies: Vec<PageCookie>,
    origins: impl IntoIterator<Item = (String, String)>,
    still: &StillWanted,
    mut read_storage: impl FnMut(String) -> F,
) -> Option<WebKitRead> {
    if !still() {
        return None;
    }
    let mut storage = BTreeMap::new();
    for (origin, root) in origins {
        let items = read_storage(root).await;
        if !still() {
            return None;
        }
        storage.insert(origin, items);
    }
    Some(WebKitRead { cookies, storage })
}
