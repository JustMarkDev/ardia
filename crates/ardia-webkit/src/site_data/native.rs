use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use block2::RcBlock;
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSCopying, NSDate, NSDictionary, NSError, NSHTTPCookie, NSHTTPCookieDomain,
    NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookieSameSiteLax,
    NSHTTPCookieSameSitePolicy, NSHTTPCookieSameSiteStrict, NSHTTPCookieSecure, NSHTTPCookieValue,
    NSPoint, NSRect, NSSet, NSSize, NSString, NSURL, NSURLRequest,
};
use objc2_web_kit::{
    WKContentWorld, WKHTTPCookieStore, WKNavigation, WKNavigationDelegate, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataRecord, WKWebsiteDataStore,
};

use super::{
    MAX_WEBKIT_COOKIES, PageCookie, StorageChange, StorageItems, WebKitRead, WebKitWritten,
};

pub const MAX_BYTES: usize = 2_000_000;
pub const JOB_DEADLINE: Duration = Duration::from_secs(1);
pub const IDLE_CLOSE: Duration = Duration::from_secs(10);
pub const BLANK_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title></title>";

const PLAIN_KEYS: [&str; 16] = [
    "Name",
    "Value",
    "Domain",
    "Path",
    "Expires",
    "Secure",
    "Version",
    "Port",
    "Discard",
    "Comment",
    "CommentURL",
    "OriginURL",
    "Max-Age",
    "SameSite",
    "HttpOnly",
    "Created",
];

pub fn read_script() -> String {
    format!(
        r#"const limit = {MAX_BYTES};
const wellFormed = (text) => {{
  if (typeof text.isWellFormed === "function") return text.isWellFormed();
  try {{ encodeURIComponent(text); return true; }} catch {{ return false; }}
}};
const items = [];
let size = 0;
for (let i = 0; i < localStorage.length; i++) {{
  const key = localStorage.key(i);
  const value = localStorage.getItem(key);
  if (key === null || value === null) continue;
  if (!wellFormed(key) || !wellFormed(value)) return JSON.stringify(null);
  size += key.length + value.length;
  if (size > limit) return JSON.stringify(null);
  items.push([key, value]);
}}
return JSON.stringify(items);"#
    )
}

pub fn write_script(change: &StorageChange) -> String {
    let set = serde_json::to_string(&change.set).unwrap_or_else(|_| "[]".into());
    let remove = serde_json::to_string(&change.remove).unwrap_or_else(|_| "[]".into());
    format!(
        r#"const set = JSON.parse({});
const remove = JSON.parse({});
let count = 0;
for (const [key, value] of set) {{
  try {{ localStorage.setItem(key, value); count++; }} catch {{}}
}}
for (const key of remove) {{ localStorage.removeItem(key); count++; }}
return JSON.stringify(count);"#,
        serde_json::Value::String(set),
        serde_json::Value::String(remove)
    )
}

pub fn root_url(origin: &str) -> Option<String> {
    super::web_origin(origin).map(|o| format!("{o}/"))
}

fn private(profile: &str) -> bool {
    profile.contains('@')
}

fn store(profile: &str) -> Option<Retained<WKWebsiteDataStore>> {
    if private(profile) {
        return None;
    }
    crate::page::store_for(profile, false)
}

fn store_for_clear(profile: &str) -> Option<Retained<WKWebsiteDataStore>> {
    crate::page::store_for(profile, private(profile))
}

fn partitioned(cookie: &NSHTTPCookie) -> bool {
    let Some(properties) = cookie.properties() else {
        return false;
    };
    properties.allKeys().iter().any(|key| {
        let key = key.to_string();
        !PLAIN_KEYS.contains(&key.as_str()) && key.to_lowercase().contains("partition")
    })
}

fn engine_entry(cookie: &NSHTTPCookie) -> PageCookie {
    let expires = cookie
        .expiresDate()
        .map(|date| date.timeIntervalSince1970())
        .unwrap_or(-1.0);
    let policy = cookie.sameSitePolicy().map(|p| p.to_string());
    let same_site = match policy.as_deref() {
        Some(p) if unsafe { p == NSHTTPCookieSameSiteStrict.to_string() } => Some("Strict".into()),
        Some(p) if unsafe { p == NSHTTPCookieSameSiteLax.to_string() } => Some("Lax".into()),
        _ => None,
    };
    PageCookie {
        name: cookie.name().to_string(),
        value: cookie.value().to_string(),
        domain: cookie.domain().to_string(),
        path: cookie.path().to_string(),
        expires,
        session: cookie.isSessionOnly(),
        http_only: cookie.isHTTPOnly(),
        secure: cookie.isSecure(),
        same_site,
        partition_key: None,
        partition_key_opaque: None,
    }
}

fn http_cookie(cookie: &PageCookie, now_seconds: f64) -> Option<Retained<NSHTTPCookie>> {
    if cookie.name.is_empty()
        || cookie.domain.is_empty()
        || cookie.partition_key.as_ref().is_some_and(|v| !v.is_null())
        || cookie.partition_key_opaque == Some(true)
    {
        return None;
    }
    let path = if cookie.path.is_empty() {
        "/"
    } else {
        &cookie.path
    };
    let mut keys: Vec<Retained<NSString>> = Vec::new();
    let mut values: Vec<Retained<AnyObject>> = Vec::new();
    let mut push = |key: &NSString, value: Retained<AnyObject>| {
        keys.push(key.copy());
        values.push(value);
    };
    let text = |s: &str| -> Retained<AnyObject> {
        Retained::into_super(Retained::into_super(NSString::from_str(s)))
    };
    unsafe {
        push(NSHTTPCookieName, text(&cookie.name));
        push(NSHTTPCookieValue, text(&cookie.value));
        push(NSHTTPCookieDomain, text(&cookie.domain));
        push(NSHTTPCookiePath, text(path));
        if cookie.secure {
            push(NSHTTPCookieSecure, text("TRUE"));
        }
    }
    if cookie.http_only {
        push(&NSString::from_str("HttpOnly"), text("TRUE"));
    }
    if !cookie.session && cookie.expires > 0.0 {
        if cookie.expires <= now_seconds {
            return None;
        }
        let date = NSDate::dateWithTimeIntervalSince1970(cookie.expires);
        unsafe {
            push(
                NSHTTPCookieExpires,
                Retained::into_super(Retained::into_super(date)),
            )
        };
    }
    match cookie.same_site.as_deref() {
        Some("None") => {}
        Some("Strict") => unsafe {
            push(
                NSHTTPCookieSameSitePolicy,
                text(&NSHTTPCookieSameSiteStrict.to_string()),
            )
        },
        _ => unsafe {
            push(
                NSHTTPCookieSameSitePolicy,
                text(&NSHTTPCookieSameSiteLax.to_string()),
            )
        },
    }
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let dictionary = NSDictionary::from_retained_objects(&key_refs, &values);
    unsafe { NSHTTPCookie::cookieWithProperties(&dictionary) }
}

fn all_cookies(
    cookie_store: &WKHTTPCookieStore,
    completed: impl FnOnce() + 'static,
) -> oneshot::Receiver<Vec<Retained<NSHTTPCookie>>> {
    let (answer, reply) = oneshot::channel();
    let answer = RefCell::new(Some((answer, completed)));
    let block = RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
        let list = unsafe { cookies.as_ref() }.to_vec();
        if let Some((answer, completed)) = answer.borrow_mut().take() {
            completed();
            let _ = answer.send(list);
        }
    });
    unsafe { cookie_store.getAllCookies(&block) };
    reply
}

fn after_each(count: usize, done: impl FnOnce() + 'static) -> Rc<dyn Fn()> {
    let left = Rc::new(RefCell::new(count));
    let done = Rc::new(RefCell::new(Some(done)));
    if count == 0
        && let Some(done) = done.borrow_mut().take()
    {
        done();
    }
    Rc::new(move || {
        let mut left = left.borrow_mut();
        *left = left.saturating_sub(1);
        if *left == 0
            && let Some(done) = done.borrow_mut().take()
        {
            done();
        }
    })
}

pub fn read(
    profile: &str,
    domains: &[String],
    origins: &[String],
) -> LocalBoxFuture<'static, Option<WebKitRead>> {
    read_with_cookie_completion(profile, domains, origins, || {}, Rc::new(|| true), || true)
}

pub fn read_with_cookie_completion(
    profile: &str,
    domains: &[String],
    origins: &[String],
    completed: impl FnOnce() + 'static,
    still: super::StillWanted,
    foreground: impl Fn() -> bool + 'static,
) -> LocalBoxFuture<'static, Option<WebKitRead>> {
    let Some(store) = still().then(|| store(profile)).flatten() else {
        return futures::future::ready(None).boxed_local();
    };
    let wanted: Vec<String> = domains
        .iter()
        .map(|d| d.to_lowercase())
        .filter(|d| !d.is_empty())
        .collect();
    let profile = profile.to_owned();
    let origins = origins.to_vec();
    async move {
        if !still() {
            return None;
        }
        let cookie_store = unsafe { store.httpCookieStore() };
        let all = all_cookies(&cookie_store, completed).await.ok()?;
        if !still() {
            return None;
        }
        let cookies: Vec<PageCookie> = all
            .iter()
            .filter(|c| super::covered_by(&c.domain().to_string(), &wanted) && !partitioned(c))
            .take(MAX_WEBKIT_COOKIES)
            .map(|c| engine_entry(c))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let origins = origins.into_iter().filter_map(|origin| {
            let root = root_url(&origin)?;
            seen.insert(root.clone()).then_some((origin, root))
        });
        super::finish_webkit_read(cookies, origins, &still, |root| {
            run_job(
                reader_key(&profile, foreground()),
                &store,
                root,
                read_script(),
                None,
                Some(still.clone()),
                None,
            )
            .map(|value| {
                value
                    .ok()
                    .flatten()
                    .as_deref()
                    .and_then(|text| serde_json::from_str::<Option<StorageItems>>(text).ok())
                    .flatten()
            })
        })
        .await
    }
    .boxed_local()
}

pub struct SiteClearSnapshot {
    store: Option<Retained<WKWebsiteDataStore>>,
    types: Option<Retained<NSSet<NSString>>>,
    cookies: Vec<Retained<NSHTTPCookie>>,
    records: Vec<Retained<WKWebsiteDataRecord>>,
}

impl SiteClearSnapshot {
    fn empty() -> Self {
        Self {
            store: None,
            types: None,
            cookies: Vec::new(),
            records: Vec::new(),
        }
    }
}

pub fn snapshot_site_clear(
    profile: &str,
    target_site: &str,
) -> LocalBoxFuture<'static, (SiteClearSnapshot, Vec<String>, bool)> {
    let target = super::bare_domain(target_site);
    if target.is_empty() {
        return futures::future::ready((SiteClearSnapshot::empty(), Vec::new(), false))
            .boxed_local();
    }
    let Some(store) = store_for_clear(profile) else {
        return futures::future::ready((SiteClearSnapshot::empty(), Vec::new(), true))
            .boxed_local();
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return futures::future::ready((SiteClearSnapshot::empty(), Vec::new(), false))
            .boxed_local();
    };
    if !private(profile) {
        close(profile);
    }
    let types = unsafe { WKWebsiteDataStore::allWebsiteDataTypes(mtm) };
    async move {
        let cookie_store = unsafe { store.httpCookieStore() };
        let mut candidates = Vec::new();
        let mut ok = true;
        let cookies = match all_cookies(&cookie_store, || {}).await {
            Ok(all) => {
                for cookie in &all {
                    if let Some(host) =
                        super::suffix_subdomain_of(&cookie.domain().to_string(), &target)
                    {
                        candidates.push(host);
                    }
                }
                all
            }
            Err(_) => {
                ok = false;
                Vec::new()
            }
        };
        let (fetched_tx, fetched_rx) = oneshot::channel::<Vec<Retained<WKWebsiteDataRecord>>>();
        let fetched_tx = RefCell::new(Some(fetched_tx));
        let carried = crate::counted::carried();
        let fetch_block = RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
            let _counting = carried.enter();
            let list = unsafe { records.as_ref() }.to_vec();
            if let Some(tx) = fetched_tx.borrow_mut().take() {
                let _ = tx.send(list);
            }
        });
        unsafe { store.fetchDataRecordsOfTypes_completionHandler(&types, &fetch_block) };
        let records = match fetched_rx.await {
            Ok(records) => {
                for record in &records {
                    let name = unsafe { record.displayName() }.to_string();
                    if let Some(host) = super::suffix_subdomain_of(&name, &target) {
                        candidates.push(host);
                    }
                }
                records
            }
            Err(_) => {
                ok = false;
                Vec::new()
            }
        };
        (
            SiteClearSnapshot {
                store: Some(store),
                types: Some(types),
                cookies,
                records,
            },
            candidates,
            ok,
        )
    }
    .boxed_local()
}

pub fn execute_site_clear(
    snapshot: SiteClearSnapshot,
    target_site: &str,
    resolved: &HashMap<String, String>,
) -> LocalBoxFuture<'static, (u64, bool)> {
    let target = super::bare_domain(target_site);
    let (Some(store), Some(types)) = (snapshot.store, snapshot.types) else {
        return futures::future::ready((0, !target.is_empty())).boxed_local();
    };
    if target.is_empty() {
        return futures::future::ready((0, false)).boxed_local();
    }
    let resolved = resolved.clone();
    let cookies = snapshot.cookies;
    let records = snapshot.records;
    async move {
        let cookie_store = unsafe { store.httpCookieStore() };
        let mut ok = true;
        let doomed: Vec<&Retained<NSHTTPCookie>> = cookies
            .iter()
            .filter(|cookie| {
                super::same_registrable_site_in(&cookie.domain().to_string(), &target, &resolved)
            })
            .collect();
        let deleted = doomed.len() as u64;
        if !doomed.is_empty() {
            let (finished, wait) = oneshot::channel::<()>();
            let finished = RefCell::new(Some(finished));
            let tick = after_each(doomed.len(), move || {
                if let Some(finished) = finished.borrow_mut().take() {
                    let _ = finished.send(());
                }
            });
            for cookie in doomed {
                let tick = tick.clone();
                let carried = crate::counted::carried();
                let block = RcBlock::new(move || {
                    let _counting = carried.enter();
                    tick();
                });
                unsafe { cookie_store.deleteCookie_completionHandler(cookie, Some(&block)) };
            }
            if wait.await.is_err() {
                ok = false;
            }
        }
        let matching: Vec<&WKWebsiteDataRecord> = records
            .iter()
            .filter(|record| {
                let name = unsafe { record.displayName() }.to_string();
                super::same_registrable_site_in(&name, &target, &resolved)
            })
            .map(|record| &**record)
            .collect();
        if !matching.is_empty() {
            let to_remove = NSArray::from_slice(&matching);
            let (removed_tx, removed_rx) = oneshot::channel::<()>();
            let removed_tx = RefCell::new(Some(removed_tx));
            let carried = crate::counted::carried();
            let remove_block = RcBlock::new(move || {
                let _counting = carried.enter();
                if let Some(tx) = removed_tx.borrow_mut().take() {
                    let _ = tx.send(());
                }
            });
            unsafe {
                store.removeDataOfTypes_forDataRecords_completionHandler(
                    &types,
                    &to_remove,
                    &remove_block,
                );
            }
            if removed_rx.await.is_err() {
                ok = false;
            }
        }
        (deleted, ok)
    }
    .boxed_local()
}

pub fn write(
    profile: &str,
    epoch: u64,
    set: Vec<PageCookie>,
    remove: Vec<PageCookie>,
    storage: BTreeMap<String, StorageChange>,
    still: Option<super::StillWanted>,
) -> LocalBoxFuture<'static, Option<WebKitWritten>> {
    write_tracked(profile, epoch, set, remove, storage, still, None)
}

pub fn write_tracked(
    profile: &str,
    epoch: u64,
    set: Vec<PageCookie>,
    remove: Vec<PageCookie>,
    storage: BTreeMap<String, StorageChange>,
    still: Option<super::StillWanted>,
    submitted: Option<super::MutationSubmitted>,
) -> LocalBoxFuture<'static, Option<WebKitWritten>> {
    let Some(store) = store(profile) else {
        return futures::future::ready(None).boxed_local();
    };
    let profile = profile.to_owned();
    async move {
        if !super::write_allowed(&profile, epoch) {
            return None;
        }
        let cookie_store = unsafe { store.httpCookieStore() };
        let now = super::now_ms() / 1000.0;
        let made: Vec<Retained<NSHTTPCookie>> =
            set.iter().filter_map(|c| http_cookie(c, now)).collect();
        let all = all_cookies(&cookie_store, || {}).await.ok()?;
        if !super::write_allowed(&profile, epoch) || still.as_ref().is_some_and(|still| !still()) {
            return None;
        }
        let keys: std::collections::HashSet<_> = remove.iter().map(super::cookie_key).collect();
        let doomed: Vec<_> = all
            .iter()
            .filter(|c| {
                !keys.is_empty()
                    && !partitioned(c)
                    && keys.contains(&super::cookie_key(&engine_entry(c)))
            })
            .collect();
        let verifying = !made.is_empty() || !doomed.is_empty();
        let (finished, wait) = oneshot::channel::<()>();
        let finished = RefCell::new(Some(finished));
        let tick = after_each(doomed.len() + made.len(), move || {
            if let Some(finished) = finished.borrow_mut().take() {
                let _ = finished.send(());
            }
        });
        if verifying && let Some(submitted) = &submitted {
            submitted();
        }
        for cookie in doomed {
            let tick = tick.clone();
            let block = RcBlock::new(move || tick());
            unsafe { cookie_store.deleteCookie_completionHandler(cookie, Some(&block)) };
        }
        for cookie in &made {
            let tick = tick.clone();
            let block = RcBlock::new(move || tick());
            unsafe { cookie_store.setCookie_completionHandler(cookie, Some(&block)) };
        }
        let _ = wait.await;
        let result = if verifying {
            let all = all_cookies(&cookie_store, || {}).await.ok()?;
            let cookies: Vec<_> = all
                .iter()
                .filter(|c| !partitioned(c))
                .map(|c| engine_entry(c))
                .collect();
            super::verified_cookie_writes(&set, &remove, &cookies, super::now_ms() / 1000.0)
        } else {
            WebKitWritten::default()
        };
        let written = super::write_webkit_storage(
            result,
            storage,
            || super::write_allowed(&profile, epoch) && still.as_ref().is_none_or(|still| still()),
            |origin, change| {
                let reply = root_url(origin).map(|root| {
                    run_job(
                        ReaderKey {
                            profile: profile.clone(),
                            lane: ReaderLane::Write,
                        },
                        &store,
                        root,
                        write_script(change),
                        Some(epoch),
                        still.clone(),
                        submitted.clone(),
                    )
                });
                async move {
                    let Some(reply) = reply else { return 0 };
                    reply
                        .await
                        .ok()
                        .flatten()
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<u64>(text).ok())
                        .unwrap_or(0)
                }
            },
        )
        .await;
        Some(written)
    }
    .boxed_local()
}

struct Job {
    origin: String,
    script: String,
    writes_under: Option<u64>,
    still: Option<super::StillWanted>,
    submitted: Option<super::MutationSubmitted>,
    done: oneshot::Sender<Option<String>>,
}

impl Job {
    fn may_write(&self, profile: &str) -> bool {
        !self.done.is_canceled()
            && self
                .writes_under
                .is_none_or(|epoch| super::write_allowed(profile, epoch))
            && self.still.as_ref().is_none_or(|still| still())
    }
}

#[derive(Default)]
struct ReaderQueue {
    queue: VecDeque<Job>,
    running: Option<Job>,
}

impl ReaderQueue {
    fn start(&mut self, profile: &str) -> Option<&Job> {
        if self.running.is_some() {
            return None;
        }
        self.running = next_allowed(profile, &mut self.queue);
        self.running.as_ref()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ReaderLane {
    Foreground,
    Background,
    Write,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ReaderKey {
    profile: String,
    lane: ReaderLane,
}

fn reader_key(profile: &str, foreground: bool) -> ReaderKey {
    ReaderKey {
        profile: profile.to_owned(),
        lane: if foreground {
            ReaderLane::Foreground
        } else {
            ReaderLane::Background
        },
    }
}

struct Reader {
    view: Retained<WKWebView>,
    delegate: Retained<ReaderDelegate>,
    jobs: ReaderQueue,
    loaded: Option<String>,
    generation: u64,
    idle: u64,
}

thread_local! {
    static READERS: RefCell<HashMap<ReaderKey, Reader>> = RefCell::new(HashMap::new());
    static READER_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn next_reader_generation() -> u64 {
    READER_GENERATION.with(|next| {
        let generation = next.get() + 1;
        next.set(generation);
        generation
    })
}

pub struct ReaderIvars {
    key: ReaderKey,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiSiteStorageReader"]
    #[ivars = ReaderIvars]
    pub struct ReaderDelegate;

    unsafe impl NSObjectProtocol for ReaderDelegate {}

    unsafe impl WKNavigationDelegate for ReaderDelegate {
        #[unsafe(method(webView:didFinishNavigation:))]
        unsafe fn finished(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
            let url = unsafe { web.URL() }
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string())
                .unwrap_or_default();
            let key = &self.ivars().key;
            if is_current_view(key, web) {
                loaded(key, &url);
            }
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        unsafe fn failed(
            &self,
            web: &WKWebView,
            _navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            let key = &self.ivars().key;
            if is_current_view(key, web) {
                fail_running(key);
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        unsafe fn failed_early(
            &self,
            web: &WKWebView,
            _navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            let key = &self.ivars().key;
            if is_current_view(key, web) {
                fail_running(key);
            }
        }
    }
);

fn is_current_view(key: &ReaderKey, view: &WKWebView) -> bool {
    READERS.with(|readers| {
        readers
            .borrow()
            .get(key)
            .is_some_and(|reader| std::ptr::eq(&*reader.view, view))
    })
}

fn reader_for(key: &ReaderKey, store: &WKWebsiteDataStore) {
    let mtm = match MainThreadMarker::new() {
        Some(mtm) => mtm,
        None => return,
    };
    let same = READERS.with(|readers| {
        readers.borrow().get(key).is_some_and(|reader| {
            let current = unsafe { reader.view.configuration().websiteDataStore() };
            std::ptr::eq(&*current, store)
        })
    });
    if same {
        return;
    }
    close_reader(key);
    let delegate = ReaderDelegate::alloc(mtm).set_ivars(ReaderIvars { key: key.clone() });
    let delegate: Retained<ReaderDelegate> = unsafe { msg_send![super(delegate), init] };
    let view = unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(store);
        WKWebView::initWithFrame_configuration(
            WKWebView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
            &configuration,
        )
    };
    unsafe { view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    READERS.with(|readers| {
        readers.borrow_mut().insert(
            key.clone(),
            Reader {
                view,
                delegate,
                jobs: ReaderQueue::default(),
                loaded: None,
                generation: next_reader_generation(),
                idle: 0,
            },
        );
    });
}

pub fn cookie_store(profile: &str) -> Option<Retained<WKHTTPCookieStore>> {
    store(profile).map(|store| unsafe { store.httpCookieStore() })
}

pub fn every_cookie(
    cookie_store: &WKHTTPCookieStore,
    done: impl FnOnce(Vec<PageCookie>) + 'static,
) {
    let done = RefCell::new(Some(done));
    let block = RcBlock::new(move |cookies: NonNull<NSArray<NSHTTPCookie>>| {
        let list: Vec<PageCookie> = unsafe { cookies.as_ref() }
            .to_vec()
            .iter()
            .filter(|cookie| !partitioned(cookie))
            .map(|cookie| engine_entry(cookie))
            .collect();
        if let Some(done) = done.borrow_mut().take() {
            done(list);
        }
    });
    unsafe { cookie_store.getAllCookies(&block) };
}

pub fn close(profile: &str) {
    let keys: Vec<_> = READERS.with(|readers| {
        readers
            .borrow()
            .keys()
            .filter(|key| key.profile == profile)
            .cloned()
            .collect()
    });
    for key in keys {
        close_reader(&key);
    }
}

fn close_reader(key: &ReaderKey) {
    let removed = READERS.with(|readers| readers.borrow_mut().remove(key));
    if let Some(mut reader) = removed {
        unsafe {
            reader.view.setNavigationDelegate(None);
            reader.view.stopLoading();
        }
        let _ = &reader.delegate;
        if let Some(job) = reader.jobs.running.take() {
            let _ = job.done.send(None);
        }
        for job in reader.jobs.queue.drain(..) {
            let _ = job.done.send(None);
        }
    }
}

pub fn cancel_queued_writes(profile: &str) -> usize {
    let cancelled: Vec<Job> = READERS.with(|readers| {
        let mut readers = readers.borrow_mut();
        let key = ReaderKey {
            profile: profile.to_owned(),
            lane: ReaderLane::Write,
        };
        let Some(reader) = readers.get_mut(&key) else {
            return Vec::new();
        };
        reader.jobs.queue.drain(..).collect()
    });
    let count = cancelled.len();
    for job in cancelled {
        let _ = job.done.send(None);
    }
    count
}

fn run_job(
    key: ReaderKey,
    store: &WKWebsiteDataStore,
    origin: String,
    script: String,
    writes_under: Option<u64>,
    still: Option<super::StillWanted>,
    submitted: Option<super::MutationSubmitted>,
) -> oneshot::Receiver<Option<String>> {
    let (done, reply) = oneshot::channel();
    reader_for(&key, store);
    let queued = READERS.with(|readers| {
        let mut readers = readers.borrow_mut();
        let Some(reader) = readers.get_mut(&key) else {
            return Err(done);
        };
        reader.idle += 1;
        reader.jobs.queue.push_back(Job {
            origin,
            script,
            writes_under,
            still,
            submitted,
            done,
        });
        Ok(())
    });
    match queued {
        Ok(()) => run_next(&key),
        Err(done) => {
            let _ = done.send(None);
        }
    }
    reply
}

fn later(delay: Duration, job: impl FnOnce() + Send + 'static) {
    crate::counted::main_queue::later_under(crate::counted::token(), delay, job);
}

fn next_allowed(profile: &str, queue: &mut VecDeque<Job>) -> Option<Job> {
    while let Some(job) = queue.pop_front() {
        if job.may_write(profile) {
            return Some(job);
        }
        let _ = job.done.send(None);
    }
    None
}

fn run_next(key: &ReaderKey) {
    let start = READERS.with(|readers| {
        let mut readers = readers.borrow_mut();
        let reader = readers.get_mut(key)?;
        if reader.jobs.running.is_some() {
            return None;
        }
        let Some(job) = reader.jobs.start(&key.profile) else {
            let idle = reader.idle;
            let generation = reader.generation;
            let key = key.clone();
            later(IDLE_CLOSE, move || {
                let quiet = READERS.with(|readers| {
                    readers.borrow().get(&key).is_some_and(|r| {
                        r.generation == generation
                            && r.idle == idle
                            && r.jobs.running.is_none()
                            && r.jobs.queue.is_empty()
                    })
                });
                if quiet {
                    close_reader(&key);
                }
            });
            return None;
        };
        reader.generation = next_reader_generation();
        let generation = reader.generation;
        let ready = reader.loaded.as_deref() == Some(job.origin.as_str())
            && unsafe { reader.view.URL() }
                .and_then(|u| u.absoluteString())
                .is_some_and(|u| u.to_string() == job.origin);
        let origin = job.origin.clone();
        if !ready {
            reader.loaded = None;
        }
        Some((generation, ready, origin, reader.view.clone()))
    });
    let Some((generation, ready, origin, view)) = start else {
        return;
    };
    let watched = key.clone();
    later(JOB_DEADLINE, move || {
        let stuck = READERS.with(|readers| {
            readers
                .borrow()
                .get(&watched)
                .is_some_and(|r| r.generation == generation && r.jobs.running.is_some())
        });
        if stuck {
            close_reader(&watched);
        }
    });
    if ready {
        evaluate(key, generation);
        return;
    }
    let Some(url) = NSURL::URLWithString(&NSString::from_str(&origin)) else {
        fail_running(key);
        return;
    };
    let request = NSURLRequest::requestWithURL(&url);
    unsafe {
        view.loadSimulatedRequest_responseHTMLString(&request, &NSString::from_str(BLANK_PAGE));
    }
}

fn loaded(key: &ReaderKey, url: &str) {
    let generation = READERS.with(|readers| {
        let mut readers = readers.borrow_mut();
        let reader = readers.get_mut(key)?;
        let job = reader.jobs.running.as_ref()?;
        (job.origin == url).then(|| {
            reader.loaded = Some(url.to_owned());
            reader.generation
        })
    });
    if let Some(generation) = generation {
        evaluate(key, generation);
    }
}

fn evaluate(key: &ReaderKey, generation: u64) {
    let found = READERS.with(|readers| {
        let readers = readers.borrow();
        let reader = readers.get(key)?;
        let job = reader.jobs.running.as_ref()?;
        Some((
            reader.view.clone(),
            job.script.clone(),
            job.may_write(&key.profile),
            job.submitted.clone(),
        ))
    });
    let Some((view, script, may_write, submitted)) = found else {
        return;
    };
    if !may_write {
        fail_running(key);
        return;
    }
    let mtm = match MainThreadMarker::new() {
        Some(mtm) => mtm,
        None => return,
    };
    let owner = key.clone();
    let block = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
        let text = unsafe { value.as_ref() }
            .and_then(|v| v.downcast_ref::<NSString>())
            .map(|s| s.to_string());
        let job = READERS.with(|readers| {
            let mut readers = readers.borrow_mut();
            let reader = readers.get_mut(&owner)?;
            (reader.generation == generation)
                .then(|| reader.jobs.running.take())
                .flatten()
        });
        if let Some(job) = job {
            let _ = job.done.send(text);
            run_next(&owner);
        }
    });
    if let Some(submitted) = submitted {
        submitted();
    }
    unsafe {
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&script),
            None,
            None,
            &WKContentWorld::pageWorld(mtm),
            Some(&block),
        );
    }
}

fn fail_running(key: &ReaderKey) {
    let job = READERS.with(|readers| {
        let mut readers = readers.borrow_mut();
        let reader = readers.get_mut(key)?;
        reader.loaded = None;
        reader.jobs.running.take()
    });
    if let Some(job) = job {
        let _ = job.done.send(None);
        run_next(key);
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn native_classes_match_their_protocols() {
        use objc2::ClassType as _;
        crate::native_audit::assert_conforms(
            super::ReaderDelegate::class(),
            &[c"WKNavigationDelegate"],
        );
    }

    use super::*;

    #[test]
    fn foreground_storage_read_starts_while_a_background_reader_is_busy() {
        let profile = "native-reader-priority-test";
        let mut readers: HashMap<_, ReaderQueue> = HashMap::new();
        let background = readers.entry(reader_key(profile, false)).or_default();
        let (background_done, _background_reply) = oneshot::channel();
        background.queue.push_back(Job {
            origin: "https://a.example.test/".into(),
            script: read_script(),
            writes_under: None,
            still: None,
            submitted: None,
            done: background_done,
        });
        assert!(background.start(profile).is_some());

        let foreground = readers.entry(reader_key(profile, true)).or_default();
        let (foreground_done, _foreground_reply) = oneshot::channel();
        foreground.queue.push_back(Job {
            origin: "https://b.example.test/".into(),
            script: read_script(),
            writes_under: None,
            still: None,
            submitted: None,
            done: foreground_done,
        });
        assert_eq!(
            foreground.start(profile).map(|job| job.origin.as_str()),
            Some("https://b.example.test/"),
            "a foreground storage read must start before the background reader completes"
        );
    }

    #[test]
    fn storage_scripts_embed_their_arguments_as_json() {
        let change = StorageChange {
            set: vec![("k".into(), "v\"x".into())],
            remove: vec!["gone".into()],
        };
        let script = write_script(&change);
        assert!(script.contains(r#"JSON.parse("[[\"k\",\"v\\\"x\"]]")"#));
        assert!(script.contains(r#"JSON.parse("[\"gone\"]")"#));
        assert!(read_script().contains("const limit = 2000000;"));
        assert_eq!(
            root_url("https://a.com/x?y").as_deref(),
            Some("https://a.com/")
        );
        assert_eq!(root_url("ftp://a.com"), None);
    }
}
