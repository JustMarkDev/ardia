use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_state::model::PageEngine;
use ardia_state::settings::{EngineMode, Settings};
use futures::channel::oneshot;

use super::site_data::{
    self, Base, Ledger, PageCookie, cookie_fingerprint, cookie_key, host_of_origin, needs_carry,
};

pub trait CookieObserver: Send + Sync {
    #[cfg(target_os = "macos")]
    fn cookies_changed_in(&self, profile: String);
}

pub const PUSH_DELAY: Duration = Duration::from_millis(400);
pub const SETTLE_PUSH: Duration = Duration::from_millis(3_000);
pub const CHANGE_DEBOUNCE: Duration = Duration::from_millis(300);
pub const UNDER_WAY_POLL: Duration = Duration::from_millis(50);
pub const MAX_CHANGED_DOMAINS: usize = 200;
pub const MAX_KNOWN_SITES: usize = 20;
pub const RECENT_WEBKIT_VISIT: Duration = Duration::from_secs(5);

pub type Prints = BTreeMap<String, u64>;

pub fn fingerprints(cookies: &[PageCookie]) -> Prints {
    let mut sorted: Vec<&PageCookie> = cookies.iter().collect();
    sorted.sort_by(|a, b| {
        (a.domain.as_str(), a.name.as_str(), a.path.as_str()).cmp(&(
            b.domain.as_str(),
            b.name.as_str(),
            b.path.as_str(),
        ))
    });
    let mut hashers: BTreeMap<String, DefaultHasher> = BTreeMap::new();
    for cookie in sorted {
        let domain = cookie.domain.trim_matches('.').to_lowercase();
        let hasher = hashers.entry(domain).or_default();
        cookie.name.hash(hasher);
        cookie.path.hash(hasher);
        cookie.value.hash(hasher);
        let minutes = if cookie.expires > 0.0 {
            (cookie.expires / 60.0).floor() as i64
        } else {
            -1
        };
        minutes.hash(hasher);
    }
    hashers
        .into_iter()
        .map(|(domain, hasher)| (domain, hasher.finish()))
        .collect()
}

pub fn cookie_fingerprints(cookies: &[PageCookie]) -> Base {
    cookies
        .iter()
        .map(|cookie| (cookie_key(cookie), cookie_fingerprint(cookie)))
        .collect()
}

pub fn changed_domains(was: &Prints, now: &Prints) -> Vec<String> {
    let all: std::collections::BTreeSet<&String> = was.keys().chain(now.keys()).collect();
    all.into_iter()
        .filter(|domain| was.get(*domain) != now.get(*domain))
        .take(MAX_CHANGED_DOMAINS)
        .cloned()
        .collect()
}

pub fn known_sites(ledger: &Ledger, profile: &str, sites: &[String]) -> Vec<String> {
    let Some(p) = ledger.get(profile) else {
        return Vec::new();
    };
    let mut found: Vec<String> = Vec::new();
    let mut add = |site: &str| {
        if !found.iter().any(|known| known == site) {
            found.push(site.to_owned());
        }
    };
    for site in sites {
        if p.sites
            .get(site)
            .is_some_and(|entry| entry.at.get(PageEngine::Webkit).is_some())
        {
            add(site);
        }
        for (name, entry) in &p.sites {
            if entry.at.get(PageEngine::Webkit).is_some() && entry.hops.contains(site) {
                add(name);
            }
        }
    }
    found.truncate(MAX_KNOWN_SITES);
    found
}

pub fn site_uses_webkit(
    settings: &Settings,
    ledger: &Ledger,
    profile: &str,
    site: &str,
    origin: &str,
) -> bool {
    background_carry_enabled(settings)
        && (settings.engine_mode == EngineMode::Webkit
            || settings.page_engine == PageEngine::Webkit
            || ardia_state::engines::chosen_engine(settings, origin) == Some(PageEngine::Webkit)
            || settings.website_engines.iter().any(|(rule, engine)| {
                *engine == PageEngine::Webkit
                    && site_data::site_of_host(&host_of_origin(rule)) == site
            })
            || ledger.get(profile).is_some_and(|p| {
                p.sites
                    .get(site)
                    .is_some_and(|entry| entry.at.get(PageEngine::Webkit).is_some())
                    || p.sites.values().any(|entry| {
                        entry.at.get(PageEngine::Webkit).is_some()
                            && entry.hops.iter().any(|hop| hop == site)
                    })
            }))
}

pub fn webkit_in_use(settings: &Settings, ledger: &Ledger, profile: &str) -> bool {
    if !background_carry_enabled(settings) {
        return false;
    }
    settings.engine_mode == EngineMode::Webkit
        || settings
            .website_engines
            .values()
            .any(|engine| *engine == PageEngine::Webkit)
        || ledger.get(profile).is_some_and(|p| {
            p.sites
                .values()
                .any(|entry| entry.at.get(PageEngine::Webkit).is_some())
        })
}

pub fn needs_webkit_preflight(
    ledger: Option<&site_data::ProfileLedger>,
    site: &str,
    origin: &str,
    open_in_chromium: bool,
) -> bool {
    let entry = ledger.and_then(|ledger| ledger.sites.get(site));
    needs_carry(entry, PageEngine::Webkit, open_in_chromium)
        || ledger.is_some_and(|ledger| {
            let host = host_of_origin(origin);
            ledger
                .cookies
                .keys()
                .any(|key| site_data::cookie_reaches_host(site_data::domain_of_key(key), &host))
                || ledger
                    .storage
                    .get(origin)
                    .is_some_and(|saved| !saved.is_empty())
        })
}

pub fn background_carry_enabled(settings: &Settings) -> bool {
    settings.engine_switch_carries_site_data && settings.engine_mode != EngineMode::Chromium
}

type WebKitVisit = (String, String);

struct ProvisionalVisit {
    visit: WebKitVisit,
    reconciled: bool,
}

#[derive(Default)]
pub struct WebKitVisits {
    current: HashMap<TabId, WebKitVisit>,
    provisional_visits: HashMap<TabId, ProvisionalVisit>,
    recent: HashMap<WebKitVisit, Instant>,
    checked: HashMap<WebKitVisit, u64>,
    next_grant: u64,
    revisions: HashMap<String, u64>,
}

impl WebKitVisits {
    pub fn is_checked(&self, profile: &str, origin: &str) -> bool {
        self.checked
            .contains_key(&(profile.to_owned(), origin.to_owned()))
    }
    #[cfg(feature = "test-hooks")]
    pub fn provisional_reconciled(&self, tab: &TabId) -> Option<bool> {
        self.provisional_visits
            .get(tab)
            .map(|visit| visit.reconciled)
    }
    #[cfg(feature = "test-hooks")]
    pub fn no_provisional_visits(&self) -> bool {
        self.provisional_visits.is_empty()
    }

    fn prune_checked(&mut self, now: Instant) {
        self.recent
            .retain(|_, at| now.saturating_duration_since(*at) < RECENT_WEBKIT_VISIT);
        let retained: HashSet<_> = self
            .current
            .values()
            .chain(self.provisional_visits.values().map(|load| &load.visit))
            .chain(self.recent.keys())
            .collect();
        self.checked.retain(|visit, _| retained.contains(visit));
    }

    pub fn note(&mut self, tab: &TabId, next: Option<WebKitVisit>, now: Instant) {
        if self.current.get(tab) == next.as_ref() {
            return;
        }
        self.prune_checked(now);
        if let Some(previous) = self.current.remove(tab) {
            self.recent.insert(previous, now);
        }
        if let Some(next) = next {
            let provisional = self
                .provisional_visits
                .get(tab)
                .is_some_and(|load| load.visit == next)
                .then(|| self.provisional_visits.remove(tab))
                .flatten();
            let returning = self.recent.remove(&next).is_some();
            if !self.current.values().any(|visit| visit == &next) {
                if returning {
                    *self.revisions.entry(next.0.clone()).or_default() += 1;
                }
                self.checked.remove(&next);
            }
            if provisional.is_some_and(|load| load.reconciled) && !self.checked.contains_key(&next)
            {
                self.next_grant += 1;
                self.checked.insert(next.clone(), self.next_grant);
            }
            self.current.insert(tab.clone(), next);
        }
    }

    pub fn revoke_checked(&mut self, profile: &str, origin: &str) -> u64 {
        let visit = (profile.to_owned(), origin.to_owned());
        let revision = self.revisions.entry(profile.to_owned()).or_default();
        *revision += 1;
        let next = *revision;
        self.checked.remove(&visit);
        for load in self.provisional_visits.values_mut() {
            if load.visit == visit {
                load.reconciled = false;
            }
        }
        next
    }

    pub fn begin_load(&mut self, tab: Option<&TabId>, profile: &str, origin: &str, now: Instant) {
        let visit = (profile.to_owned(), origin.to_owned());
        if !self.current.values().any(|current| current == &visit) {
            self.revoke_checked(profile, origin);
            self.recent.remove(&visit);
        }
        if let Some(tab) = tab {
            self.provisional_visits.insert(
                tab.clone(),
                ProvisionalVisit {
                    visit,
                    reconciled: false,
                },
            );
        }
        self.prune_checked(now);
    }

    pub fn finish_load(&mut self, tab: &TabId, now: Instant) {
        if self.provisional_visits.remove(tab).is_some() {
            self.prune_checked(now);
        }
    }

    pub fn revision(&self, profile: &str) -> u64 {
        self.revisions.get(profile).copied().unwrap_or(0)
    }

    pub fn record_checked(
        &mut self,
        profile: &str,
        origins: Vec<String>,
        revision: u64,
        now: Instant,
    ) {
        if revision == self.revision(profile) {
            for origin in origins {
                let visit = (profile.to_owned(), origin);
                for load in self
                    .provisional_visits
                    .values_mut()
                    .filter(|load| load.visit == visit)
                {
                    load.reconciled = true;
                }
                self.checked.entry(visit).or_insert_with(|| {
                    self.next_grant += 1;
                    self.next_grant
                });
            }
            self.prune_checked(now);
        }
    }

    pub fn active_origins(&self, profile: &str) -> HashMap<String, u64> {
        self.checked_origins(profile, self.current.values())
    }

    pub fn origins(&self, profile: &str, now: Instant) -> HashMap<String, u64> {
        let recent = self.recent.iter().filter_map(|(visit, at)| {
            (now.saturating_duration_since(*at) < RECENT_WEBKIT_VISIT).then_some(visit)
        });
        self.checked_origins(profile, self.current.values().chain(recent))
    }

    fn checked_origins<'a>(
        &self,
        profile: &str,
        visits: impl Iterator<Item = &'a WebKitVisit>,
    ) -> HashMap<String, u64> {
        visits
            .filter(|visit| visit.0 == profile)
            .filter_map(|visit| {
                self.checked
                    .get(visit)
                    .map(|grant| (visit.1.clone(), *grant))
            })
            .collect()
    }
}

pub fn retain_unchanged_grants(sampled: &mut HashMap<String, u64>, current: &HashMap<String, u64>) {
    sampled.retain(|origin, grant| current.get(origin) == Some(grant));
}

pub fn sleeper(delay: Duration) -> oneshot::Receiver<()> {
    crate::counted::sleep_under("ardia-site-sync-timer", delay)
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
pub struct CookieStoreWatch<S> {
    store: S,
    profiles: HashSet<String>,
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
pub fn watch_cookie_store<S>(
    stores: &mut HashMap<usize, CookieStoreWatch<S>>,
    key: usize,
    profile: &str,
    store: impl FnOnce() -> S,
) -> (bool, bool) {
    match stores.entry(key) {
        std::collections::hash_map::Entry::Occupied(mut watched) => {
            (watched.get_mut().profiles.insert(profile.to_owned()), false)
        }
        std::collections::hash_map::Entry::Vacant(watched) => {
            watched.insert(CookieStoreWatch {
                store: store(),
                profiles: HashSet::from([profile.to_owned()]),
            });
            (true, true)
        }
    }
}

#[cfg(any(target_os = "macos", test, feature = "test-hooks"))]
pub fn unwatch_cookie_store<S>(
    stores: &mut HashMap<usize, CookieStoreWatch<S>>,
    profile: &str,
) -> Option<S> {
    let key = stores.iter_mut().find_map(|(key, watched)| {
        (watched.profiles.remove(profile) && watched.profiles.is_empty()).then_some(*key)
    })?;
    stores.remove(&key).map(|watched| watched.store)
}

#[cfg(feature = "test-hooks")]
impl<S> CookieStoreWatch<S> {
    pub fn profiles(&self) -> &HashSet<String> {
        &self.profiles
    }
}

#[cfg(target_os = "macos")]
pub mod native {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Weak;

    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_web_kit::{WKHTTPCookieStore, WKHTTPCookieStoreObserver};

    use super::CookieObserver;
    use super::{CookieStoreWatch, unwatch_cookie_store, watch_cookie_store};
    use crate::site_data::{PageCookie, native as cookies};

    pub struct WatchIvars {
        coordinator: Weak<dyn CookieObserver>,
        stores: RefCell<HashMap<usize, CookieStoreWatch<Retained<WKHTTPCookieStore>>>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "ArdiaGpuiWebKitCookieWatch"]
        #[ivars = WatchIvars]
        pub struct CookieWatch;

        unsafe impl NSObjectProtocol for CookieWatch {}

        unsafe impl WKHTTPCookieStoreObserver for CookieWatch {
            #[unsafe(method(cookiesDidChangeInCookieStore:))]
            unsafe fn changed(&self, cookie_store: &WKHTTPCookieStore) {
                let key = cookie_store as *const WKHTTPCookieStore as usize;
                let profiles = self
                    .ivars()
                    .stores
                    .borrow()
                    .get(&key)
                    .map(|watched| watched.profiles.clone());
                if let (Some(profiles), Some(coordinator)) =
                    (profiles, self.ivars().coordinator.upgrade())
                {
                    for profile in profiles {
                        coordinator.cookies_changed_in(profile);
                    }
                }
            }
        }
    );

    thread_local! {
        static WATCH: RefCell<Option<Retained<CookieWatch>>> = const { RefCell::new(None) };
    }

    fn watcher(coordinator: Weak<dyn CookieObserver>) -> Option<Retained<CookieWatch>> {
        let mtm = MainThreadMarker::new()?;
        Some(WATCH.with(|watch| {
            watch
                .borrow_mut()
                .get_or_insert_with(|| {
                    let this = CookieWatch::alloc(mtm).set_ivars(WatchIvars {
                        coordinator,
                        stores: RefCell::new(HashMap::new()),
                    });
                    unsafe { msg_send![super(this), init] }
                })
                .clone()
        }))
    }

    pub fn watch(coordinator: Weak<dyn CookieObserver>, profile: &str) -> bool {
        let Some(cookie_store) = cookies::cookie_store(profile) else {
            return false;
        };
        let Some(watch) = watcher(coordinator) else {
            return false;
        };
        let key = Retained::as_ptr(&cookie_store) as usize;
        let (registered, first) =
            watch_cookie_store(&mut watch.ivars().stores.borrow_mut(), key, profile, || {
                cookie_store.clone()
            });
        if first {
            unsafe { cookie_store.addObserver(ProtocolObject::from_ref(&*watch)) };
        }
        registered
    }

    pub fn unwatch(profile: &str) {
        WATCH.with(|watch| {
            let watch = watch.borrow().clone();
            if let Some(watch) = watch {
                let store = unwatch_cookie_store(&mut watch.ivars().stores.borrow_mut(), profile);
                if let Some(store) = store {
                    unsafe { store.removeObserver(ProtocolObject::from_ref(&*watch)) };
                }
            }
        });
    }

    pub fn read_all(profile: &str, done: impl FnOnce(Vec<PageCookie>) + 'static) -> bool {
        let Some(cookie_store) = cookies::cookie_store(profile) else {
            return false;
        };
        cookies::every_cookie(&cookie_store, done);
        true
    }
}

#[cfg(not(target_os = "macos"))]
pub mod native {
    use std::sync::Weak;

    use super::CookieObserver;
    use crate::site_data::PageCookie;

    pub fn watch(_: Weak<dyn CookieObserver>, _: &str) -> bool {
        false
    }

    pub fn unwatch(_: &str) {}

    pub fn read_all(_: &str, _: impl FnOnce(Vec<PageCookie>) + 'static) -> bool {
        false
    }
}
