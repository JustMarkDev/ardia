pub use ardia_webkit::site_data::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::{EngineTabId, Services};
use ardia_state::TabId;
use ardia_state::engines::tab_engine;
use ardia_state::model::PageEngine;
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::{LocalBoxFuture, Shared, WeakShared};
use parking_lot::Mutex;
use serde_json::{Value, json};

mod chromium_proof;

use super::site_sync::WebKitStoreBinding;
use super::telemetry::{self, SiteDataCarry, SiteDataChromiumWrites, SiteDataSkip};
use crate::coordinator::AppCoordinator;
use chromium_proof::{
    ChromiumDeletionProof, CookieWriteContext, filter_chromium_cookie_writes, restore_base_key,
};

type ChromiumWritten = (u64, u64, u64, HashSet<String>, u64, u64);

#[derive(Default)]
struct Book {
    under_way: HashMap<CarryKey, u64>,
    next_carry: u64,
    commits: HashMap<String, CommitLog>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<T>(run: impl FnOnce(&mut Book) -> T) -> T {
    let mut guard = BOOK.lock();
    run(guard.get_or_insert_with(Book::default))
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct CarryKey {
    store: String,
    profile: Option<ardia_state::ProfileId>,
    site: String,
    origin: Option<String>,
    to: PageEngine,
    cause: CarryCause,
}

pub(super) fn carry_under_way(key: &CarryKey) -> bool {
    with_book(|book| book.under_way.contains_key(key))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CarryPriority {
    Foreground,
    Background(Instant),
}

impl CarryPriority {
    fn is_live(self, now: Instant) -> bool {
        match self {
            Self::Foreground => true,
            Self::Background(deadline) => now < deadline,
        }
    }
}

type CarryWork = LocalBoxFuture<'static, SiteDataCarry>;

#[derive(Clone)]
struct RunningCarry {
    generation: u64,
    liveness: Rc<CarryLiveness>,
    work: WeakShared<CarryWork>,
}

struct CarryParticipant {
    still: Option<StillWanted>,
    priority: CarryPriority,
    liveness: std::rc::Weak<CarryLiveness>,
}

impl Drop for CarryParticipant {
    fn drop(&mut self) {
        if let Some(liveness) = self.liveness.upgrade() {
            liveness.deadline_changed.wake();
            if self.priority == CarryPriority::Foreground
                && !liveness.has_foreground_waiter()
                && let Ok(ready) = CARRY_LANES.try_with(|lanes| lanes.borrow_mut().grant_ready())
            {
                wake_lane_waiters(ready);
            }
        }
    }
}

struct CarryLiveness {
    store: Option<StillWanted>,
    participants: std::cell::RefCell<Vec<std::rc::Weak<CarryParticipant>>>,
    has_background: std::cell::Cell<bool>,
    deadline_changed: futures::task::AtomicWaker,
}

impl CarryLiveness {
    fn join(
        self: &Rc<Self>,
        still: Option<StillWanted>,
        priority: CarryPriority,
    ) -> Rc<CarryParticipant> {
        let participant = Rc::new(CarryParticipant {
            still,
            priority,
            liveness: Rc::downgrade(self),
        });
        if matches!(priority, CarryPriority::Background(_)) {
            self.has_background.set(true);
        }
        {
            let mut participants = self.participants.borrow_mut();
            participants.retain(|participant| participant.strong_count() > 0);
            participants.push(Rc::downgrade(&participant));
        }
        self.deadline_changed.wake();
        participant
    }

    fn is_current(&self) -> bool {
        self.store.as_ref().is_none_or(|still| still())
            && self
                .participants
                .borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .any(|participant| participant.still.as_ref().is_none_or(|still| still()))
    }

    fn has_foreground_waiter(&self) -> bool {
        self.participants
            .borrow()
            .iter()
            .filter_map(std::rc::Weak::upgrade)
            .any(|participant| participant.priority == CarryPriority::Foreground)
    }

    async fn wait_for_write_deadline(&self, clock: crate::clock::Clock) {
        let mut scheduled = None;
        std::future::poll_fn(|cx| {
            self.deadline_changed.register(cx.waker());
            if !self.has_background.get() || self.has_foreground_waiter() {
                scheduled = None;
                return std::task::Poll::Pending;
            }
            let deadline = self
                .participants
                .borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .filter_map(|participant| match participant.priority {
                    CarryPriority::Foreground => None,
                    CarryPriority::Background(deadline) => Some(deadline),
                })
                .max();
            let Some(deadline) = deadline else {
                return std::task::Poll::Ready(());
            };
            let left = deadline.saturating_duration_since(clock.now());
            if left.is_zero() {
                return std::task::Poll::Ready(());
            }
            let (scheduled_deadline, timer) = scheduled.get_or_insert_with(|| {
                (
                    deadline,
                    crate::counted::sleep_under("ardia-carry-write-deadline", left),
                )
            });
            if *scheduled_deadline != deadline {
                *scheduled_deadline = deadline;
                *timer = crate::counted::sleep_under("ardia-carry-write-deadline", left);
            }
            std::pin::Pin::new(timer).poll(cx).map(|_| ())
        })
        .await;
    }
}

thread_local! {
    static RUNNING_CARRIES: std::cell::RefCell<HashMap<CarryKey, RunningCarry>> =
        std::cell::RefCell::new(HashMap::new());
}

fn running_carry(key: &CarryKey) -> Option<RunningCarry> {
    let generation = with_book(|book| book.under_way.get(key).copied())?;
    RUNNING_CARRIES.with(|running| {
        running
            .borrow()
            .get(key)
            .filter(|carry| carry.generation == generation)
            .cloned()
    })
}

#[cfg(test)]
fn running_carry_wanted(key: &CarryKey) -> Option<bool> {
    running_carry(key).map(|current| current.liveness.is_current())
}

fn await_carry(work: Shared<CarryWork>, participant: Rc<CarryParticipant>) -> CarryWork {
    async move {
        let _participant = participant;
        work.await
    }
    .boxed_local()
}

fn claimed_carry<F: Future<Output = SiteDataCarry> + 'static>(
    key: CarryKey,
    store: Option<StillWanted>,
    still: Option<StillWanted>,
    priority: CarryPriority,
    work: impl FnOnce(Rc<CarryClaim>, StillWanted) -> F,
) -> CarryWork {
    let running = running_carry(&key);
    if let Some(current) = &running
        && current.liveness.is_current()
        && let Some(work) = current.work.upgrade()
    {
        return await_carry(work, current.liveness.join(still, priority));
    }
    if running.is_none() && carry_under_way(&key) {
        return super::site_sync::until_carried(key);
    }
    let generation = with_book(|book| {
        book.next_carry += 1;
        book.under_way.insert(key.clone(), book.next_carry);
        book.next_carry
    });
    let liveness = Rc::new(CarryLiveness {
        store,
        participants: Default::default(),
        has_background: Default::default(),
        deadline_changed: Default::default(),
    });
    let participant = liveness.join(still, priority);
    let claim = Rc::new(CarryClaim {
        key: key.clone(),
        generation,
        liveness: Rc::clone(&liveness),
    });
    let wanted = {
        let liveness = Rc::clone(&liveness);
        Rc::new(move || liveness.is_current())
    };
    let work = work(Rc::clone(&claim), wanted);
    let work = async move {
        let carry = work.await;
        drop(claim);
        carry
    }
    .boxed_local()
    .shared();
    RUNNING_CARRIES.with(|running| {
        running.borrow_mut().insert(
            key,
            RunningCarry {
                generation,
                liveness,
                work: work.downgrade().expect("the carry has not been polled"),
            },
        );
    });
    await_carry(work, participant)
}

struct SiteClearGuard(Option<String>);

impl Drop for SiteClearGuard {
    fn drop(&mut self) {
        if let Some(profile) = self.0.take() {
            end_site_data_clear(None, &profile, false, false);
        }
    }
}

const MAX_RECENT_COMMITS: usize = 64;

#[derive(Default)]
struct CommitLog {
    count: u64,
    recent: std::collections::VecDeque<(u64, Vec<String>, Vec<String>)>,
}

fn commit_count(profile: &str) -> u64 {
    with_book(|book| book.commits.get(profile).map_or(0, |log| log.count))
}

fn note_commit(profile: &str, domains: &[String], origins: &[String]) {
    with_book(|book| {
        let log = book.commits.entry(profile.to_owned()).or_default();
        log.count += 1;
        let at = log.count;
        log.recent
            .push_back((at, domains.to_vec(), origins.to_vec()));
        if log.recent.len() > MAX_RECENT_COMMITS {
            log.recent.pop_front();
        }
    });
}

fn shares_domain(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| covered_by(x, b)) || b.iter().any(|y| covered_by(y, a))
}

fn mutation_scopes_overlap(
    domains: &[String],
    origins: &[String],
    other_domains: &[String],
    other_origins: &[String],
) -> bool {
    shares_domain(domains, other_domains)
        || origins.iter().any(|origin| other_origins.contains(origin))
}

fn committed_since(profile: &str, seen: u64, domains: &[String], origins: &[String]) -> bool {
    with_book(|book| {
        let Some(log) = book.commits.get(profile) else {
            return false;
        };
        if log.count == seen {
            return false;
        }
        let since: Vec<_> = log.recent.iter().filter(|(at, _, _)| *at > seen).collect();
        if (since.len() as u64) < log.count - seen {
            return true;
        }
        since
            .iter()
            .any(|(_, committed_domains, committed_origins)| {
                mutation_scopes_overlap(committed_domains, committed_origins, domains, origins)
            })
    })
}

#[derive(Default)]
struct Lanes {
    next_turn: u64,
    active: Vec<(u64, LaneKey)>,
    waiting: std::collections::VecDeque<LaneWaiter>,
}

struct LaneWaiter {
    id: u64,
    key: LaneKey,
    turn: oneshot::Sender<()>,
    carry: Option<Rc<CarryLiveness>>,
}

impl LaneWaiter {
    fn foreground(&self) -> bool {
        self.carry
            .as_ref()
            .is_none_or(|carry| carry.has_foreground_waiter())
    }
}

impl Lanes {
    fn next_ready(&self) -> Option<usize> {
        let mut reserved: Vec<&LaneKey> = Vec::new();
        for foreground in [true, false] {
            for (index, waiter) in self.waiting.iter().enumerate() {
                if waiter.foreground() != foreground {
                    continue;
                }
                if self.active.iter().any(|(_, key)| key.overlaps(&waiter.key)) {
                    reserved.push(&waiter.key);
                } else if !reserved.iter().any(|key| key.overlaps(&waiter.key)) {
                    return Some(index);
                }
            }
        }
        None
    }

    fn grant_ready(&mut self) -> Vec<oneshot::Sender<()>> {
        self.waiting.retain(|waiter| !waiter.turn.is_canceled());
        let mut ready = Vec::new();
        while let Some(index) = self.next_ready() {
            let Some(waiter) = self.waiting.remove(index) else {
                break;
            };
            self.active.push((waiter.id, waiter.key));
            ready.push(waiter.turn);
        }
        ready
    }
}

#[derive(Clone, PartialEq, Eq)]
enum LaneKey {
    StoreCommit {
        store: String,
        site: String,
        domains: Vec<String>,
        origins: Vec<String>,
    },
    OriginWrite {
        store: String,
        origin: String,
    },
}

impl LaneKey {
    fn commit(store: &str, site: &str, domains: &[String], origins: &[String]) -> Self {
        Self::StoreCommit {
            store: store.to_owned(),
            site: site.to_owned(),
            domains: domains.to_vec(),
            origins: origins.to_vec(),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::StoreCommit {
                    store,
                    site,
                    domains,
                    origins,
                },
                Self::StoreCommit {
                    store: other_store,
                    site: other_site,
                    domains: other_domains,
                    origins: other_origins,
                },
            ) => {
                store == other_store
                    && (site == other_site
                        || mutation_scopes_overlap(domains, origins, other_domains, other_origins))
            }
            _ => self == other,
        }
    }
}

thread_local! {
    static CARRY_LANES: std::cell::RefCell<Lanes> = std::cell::RefCell::default();
}

pub(super) struct LaneTurn(u64);

fn wake_lane_waiters(ready: Vec<oneshot::Sender<()>>) {
    for turn in ready {
        let _ = turn.send(());
    }
}

impl Drop for LaneTurn {
    fn drop(&mut self) {
        if let Ok(ready) = CARRY_LANES.try_with(|lanes| {
            let mut lanes = lanes.borrow_mut();
            lanes.active.retain(|(id, _)| *id != self.0);
            lanes.waiting.retain(|waiter| waiter.id != self.0);
            lanes.grant_ready()
        }) {
            wake_lane_waiters(ready);
        }
    }
}

#[cfg(test)]
fn enter_commit_lane(profile: &str, site: &str) -> LocalBoxFuture<'static, LaneTurn> {
    enter_lane(LaneKey::commit(profile, site, &[site.into()], &[]), None)
}

pub(super) fn enter_storage_write_lane(
    profile: &str,
    origin: &str,
) -> LocalBoxFuture<'static, LaneTurn> {
    enter_lane(
        LaneKey::OriginWrite {
            store: profile.to_owned(),
            origin: origin.to_owned(),
        },
        None,
    )
}

fn enter_lane(key: LaneKey, carry: Option<Rc<CarryLiveness>>) -> LocalBoxFuture<'static, LaneTurn> {
    async move {
        let (turn, wait) = oneshot::channel();
        let (guard, ready) = CARRY_LANES.with(|lanes| {
            let mut lanes = lanes.borrow_mut();
            lanes.next_turn += 1;
            let id = lanes.next_turn;
            lanes.waiting.push_back(LaneWaiter {
                id,
                key,
                turn,
                carry,
            });
            (LaneTurn(id), lanes.grant_ready())
        });
        wake_lane_waiters(ready);
        let _ = wait.await;
        guard
    }
    .boxed_local()
}

struct CarryClaim {
    key: CarryKey,
    generation: u64,
    liveness: Rc<CarryLiveness>,
}

impl Drop for CarryClaim {
    fn drop(&mut self) {
        with_book(|book| {
            if book.under_way.get(&self.key) == Some(&self.generation) {
                book.under_way.remove(&self.key);
            }
        });
        let _ = RUNNING_CARRIES.try_with(|running| {
            let mut running = running.borrow_mut();
            if running
                .get(&self.key)
                .is_some_and(|carry| carry.generation == self.generation)
            {
                running.remove(&self.key);
            }
        });
    }
}

#[derive(Clone, Debug, Default)]
struct ChromiumRead {
    cookies: Vec<PageCookie>,
    storage: BTreeMap<String, Option<StorageItems>>,
    page: Option<EngineTabId>,
}

type CookieReadCompleted = Box<dyn FnOnce()>;

#[derive(Default)]
struct WebKitReadGrants {
    cookies: HashMap<String, u64>,
    storage: HashMap<String, u64>,
}

#[cfg(test)]
type WebKitReadFixture = Box<
    dyn FnOnce(CookieReadCompleted, StillWanted) -> LocalBoxFuture<'static, Option<WebKitRead>>,
>;

#[cfg(test)]
type WebKitWriteFixture = Box<
    dyn FnOnce(
        Vec<PageCookie>,
        BTreeMap<String, StorageChange>,
        Option<StillWanted>,
        MutationSubmitted,
    ) -> LocalBoxFuture<'static, Option<WebKitWritten>>,
>;

#[cfg(test)]
thread_local! {
    static WEBKIT_WRITE_FIXTURE: std::cell::RefCell<Option<WebKitWriteFixture>> = const { std::cell::RefCell::new(None) };
    static WEBKIT_READ_FIXTURE: std::cell::RefCell<Option<WebKitReadFixture>> = const { std::cell::RefCell::new(None) };
}

struct CarryWrite {
    webkit_restore: Option<(u64, Vec<String>)>,
    chromium_deletions: Option<ChromiumDeletionProof>,
    binding: WebKitStoreBinding,
    site: String,
    to: PageEngine,
    data_dir: Option<PathBuf>,
    put: Vec<PageCookie>,
    drop: Vec<PageCookie>,
    storage: BTreeMap<String, StorageChange>,
    page: Option<EngineTabId>,
    cookie_base: Base,
    webkit_expiries: BTreeMap<String, i64>,
    cookies: Merged<PageCookie>,
    storage_merges: Vec<(String, Base, Merged<String>)>,
    conflicts: u64,
    moved_page_values: u64,
    skipped_drm: u64,
    writing: bool,
    present: Vec<PageCookie>,
    still: Option<StillWanted>,
    write: Rc<CarryMutation>,
}

struct CarryMutation {
    store: String,
    domains: Vec<String>,
    origins: Vec<String>,
    submitted: std::cell::Cell<bool>,
    expired: std::cell::Cell<bool>,
}

impl CarryMutation {
    fn new(store: &str, domains: Vec<String>, origins: Vec<String>) -> Rc<Self> {
        Rc::new(Self {
            store: store.to_owned(),
            domains,
            origins,
            submitted: Default::default(),
            expired: Default::default(),
        })
    }

    fn publish(&self) {
        if self.submitted.get() {
            note_commit(&self.store, &self.domains, &self.origins);
        }
    }
}

struct SettleMutation(Rc<CarryMutation>);

impl Drop for SettleMutation {
    fn drop(&mut self) {
        self.0.publish();
    }
}

fn parse_items(value: &Value) -> Option<StorageItems> {
    let list = value
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())?;
    Some(
        list.iter()
            .filter_map(|pair| {
                let pair = pair.as_array()?;
                Some((
                    pair.first()?.as_str()?.to_owned(),
                    pair.get(1)?.as_str()?.to_owned(),
                ))
            })
            .collect(),
    )
}

impl AppCoordinator {
    pub fn clear_one_site(
        &self,
        engine: Arc<dyn ardia_engine::BrowserEngine>,
        dir: String,
        carry_profile: String,
        origin: String,
        reach: SiteReach,
    ) -> oneshot::Receiver<ardia_engine::EngineResult<Value>> {
        let (answer, reply) = oneshot::channel();
        let change = self.begin_site_change();
        let settled = begin_site_data_clear(&carry_profile);
        let guard = SiteClearGuard(Some(carry_profile.clone()));
        let data_dir = self.config().data_dir.clone();
        let host = web_origin(&origin)
            .map(|o| host_of_origin(&o))
            .unwrap_or_default();
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.spawn_under(consent, async move {
            let _guard = guard;
            let drained = settled.await;
            let off_the_record = carry_profile.contains('@');
            let mut cleared = Services::new(engine.as_ref(), &dir)
                .sites()
                .clear_data_in(&origin, off_the_record, reach == SiteReach::EveryContainer)
                .await;
            let mut wk_cookies = 0u64;
            let mut local_ok = drained;
            if let Ok(value) = cleared.as_mut() {
                let engine_domain = value
                    .as_object_mut()
                    .and_then(|obj| obj.remove("domain"))
                    .and_then(|d| d.as_str().map(bare_domain))
                    .filter(|d| !d.is_empty());
                if !host.is_empty() {
                    let (target_site, site_resolved) = if let Some(domain) = engine_domain {
                        remember_domain(&host, &domain);
                        (domain, true)
                    } else {
                        let looked_up =
                            resolve_domains_with_engine(Arc::clone(&engine), vec![host.clone()])
                                .await;
                        if let Some(site) = looked_up.get(&host) {
                            (site.clone(), true)
                        } else {
                            (host.clone(), false)
                        }
                    };
                    let mut all_candidates = ledger_site_clear_candidates(
                        data_dir.as_deref(),
                        &carry_profile,
                        &target_site,
                    );
                    let (wk_snapshot, wk_candidates, listed_ok) =
                        snapshot_webkit_site_clear(&carry_profile, &target_site).await;
                    all_candidates.extend(wk_candidates);
                    let mut resolved =
                        resolve_domains_with_engine(Arc::clone(&engine), all_candidates.clone())
                            .await;
                    if site_resolved {
                        resolved.insert(host.clone(), target_site.clone());
                    }
                    let all_candidates_resolved = all_candidates
                        .iter()
                        .all(|h| resolved.contains_key(&bare_domain(h)));
                    let (deleted, webkit_ok) =
                        execute_webkit_site_clear(wk_snapshot, &target_site, &resolved).await;
                    wk_cookies = deleted;
                    let chromium_cookies_ok =
                        value.get("cookies").and_then(Value::as_u64).is_some();
                    let chromium_storage_ok = value
                        .get("storage")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let scope_ok =
                        site_resolved && listed_ok && all_candidates_resolved && webkit_ok;
                    forget_site_bases(
                        data_dir.as_deref(),
                        &carry_profile,
                        &target_site,
                        &resolved,
                        chromium_cookies_ok && scope_ok,
                        chromium_storage_ok && scope_ok,
                    );
                    local_ok = drained && scope_ok;
                }
                if let Some(obj) = value.as_object_mut() {
                    if let Some(n) = obj.get("cookies").and_then(Value::as_u64) {
                        obj.insert("cookies".into(), json!(n + wk_cookies));
                    }
                    let chromium_storage =
                        obj.get("storage").and_then(Value::as_bool).unwrap_or(false);
                    obj.insert("storage".into(), json!(chromium_storage && local_ok));
                }
            }
            drop(_guard);
            drop(change);
            let _ = answer.send(cleared);
        });
        reply
    }

    pub fn carries_site_data(&self) -> bool {
        self.store()
            .snapshot()
            .settings
            .engine_switch_carries_site_data
    }

    pub(crate) fn learn_domains(&self, hosts: Vec<String>) -> LocalBoxFuture<'static, ()> {
        let wanted: Vec<String> = hosts
            .into_iter()
            .map(|h| bare_domain(&h))
            .filter(|h| !h.is_empty() && !knows_host(h))
            .take(256)
            .collect();
        let Some(engine) = self.engine().filter(|_| !wanted.is_empty()) else {
            return futures::future::ready(()).boxed_local();
        };
        let reply = Services::new(engine.as_ref(), "")
            .sites()
            .registrable_domains(&wanted);
        let work = async move {
            if let Ok(value) = reply.await
                && let Some(domains) = value.get("domains").and_then(Value::as_array)
            {
                for (host, domain) in wanted.iter().zip(domains) {
                    if let Some(domain) = domain.as_str() {
                        remember_domain(host, domain);
                    }
                }
            }
        };
        with_deadline(work, LOOKUP_DEADLINE, ()).boxed_local()
    }

    fn live_chromium_pages(&self, profile: &str) -> Vec<(EngineTabId, Option<String>)> {
        let state = self.store().snapshot();
        #[expect(
            clippy::needless_collect,
            reason = "the collect releases the bridge lock before the state lookups"
        )]
        let bound: Vec<(TabId, EngineTabId)> = self
            .bridge
            .lock()
            .tabs
            .iter()
            .map(|(tab, engine_tab)| (tab.clone(), *engine_tab))
            .collect();
        bound
            .into_iter()
            .filter_map(|(tab, engine_tab)| {
                let listed = state.tab(tab.as_str())?;
                (!listed.is_incognito()
                    && state.engine_profile(&listed.profile_id) == profile
                    && tab_engine(&state, tab.as_str()) == PageEngine::Chromium)
                    .then(|| (engine_tab, web_origin(&listed.url)))
            })
            .collect()
    }

    pub(crate) fn open_in(&self, profile: &str, site: &str, engine: PageEngine) -> bool {
        let state = self.store().snapshot();
        state.tabs.values().any(|tab| {
            !tab.is_incognito()
                && state.engine_profile(&tab.profile_id) == profile
                && web_origin(&tab.url).is_some_and(|o| site_of_host(&host_of_origin(&o)) == site)
                && tab_engine(&state, tab.id.as_str()) == engine
                && (super::page::has(&tab.id) || self.engine_tab(&tab.id).is_some())
        })
    }

    fn profile_dir_of(&self, profile: &str) -> Option<String> {
        let state = self.store().snapshot();
        let id = state
            .profiles
            .values()
            .find(|p| p.engine_profile() == profile)
            .map(|p| p.id.clone())?;
        self.service_profile_dir(&id)
    }

    fn cookies_blocked(&self, profile: &str, origin: &str) -> LocalBoxFuture<'static, bool> {
        let (Some(engine), Some(dir)) = (self.engine(), self.profile_dir_of(profile)) else {
            return futures::future::ready(false).boxed_local();
        };
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(origin);
        async move {
            reply
                .await
                .ok()
                .and_then(|v| {
                    v.get("cookies")?
                        .get("value")?
                        .as_str()
                        .map(|s| s == "block")
                })
                .unwrap_or(false)
        }
        .boxed_local()
    }

    fn read_chromium(
        &self,
        profile: &str,
        domains: &[String],
        origins: &[String],
        still: StillWanted,
    ) -> LocalBoxFuture<'static, Option<ChromiumRead>> {
        let Some(engine) = self.engine() else {
            return futures::future::ready(None).boxed_local();
        };
        let pages: Vec<EngineTabId> = self
            .live_chromium_pages(profile)
            .into_iter()
            .take(3)
            .map(|(tab, _)| tab)
            .collect();
        let dir = self.profile_dir_of(profile);
        let wanted: Vec<String> = domains
            .iter()
            .map(|d| d.to_lowercase())
            .filter(|d| !d.is_empty())
            .take(MAX_READ_DOMAINS)
            .collect();
        let origins = origins.to_vec();
        async move {
            let began = Instant::now();
            let mut read: Option<(EngineTabId, Vec<PageCookie>)> = None;
            for page in &pages {
                if !still() {
                    return None;
                }
                let answer = engine
                    .devtools_call(
                        *page,
                        "Network.getAllCookies",
                        None,
                        Duration::from_millis(1000),
                    )
                    .await;
                if let Ok(answer) = answer
                    && let Some(list) = answer.get("cookies").and_then(Value::as_array)
                {
                    let cookies = list
                        .iter()
                        .filter_map(cookie_from_devtools)
                        .filter(|c| covered_by(&bare_domain(&c.domain), &wanted))
                        .collect();
                    read = Some((*page, cookies));
                    break;
                }
            }
            if !wanted.is_empty() && !pages.is_empty() {
                telemetry::note_cookie_jar_read(
                    read.is_some(),
                    began.elapsed().as_secs_f64() * 1000.0,
                );
            }
            let (page, cookies) = read?;
            let mut storage = BTreeMap::new();
            if let Some(dir) = dir {
                for origin in origins {
                    if !still() {
                        return None;
                    }
                    let reply = Services::new(engine.as_ref(), &dir)
                        .sites()
                        .read_storage(&origin)
                        .await;
                    storage.insert(origin, reply.ok().as_ref().and_then(parse_items));
                }
            }
            Some(ChromiumRead {
                cookies,
                storage,
                page: Some(page),
            })
        }
        .boxed_local()
    }

    fn read_webkit(
        &self,
        profile: &str,
        domains: &[String],
        origins: &[String],
        completed: CookieReadCompleted,
        still: StillWanted,
        liveness: Rc<CarryLiveness>,
    ) -> LocalBoxFuture<'static, Option<WebKitRead>> {
        #[cfg(test)]
        if let Some(read) = WEBKIT_READ_FIXTURE.with(|fixture| fixture.borrow_mut().take()) {
            return read(completed, still);
        }
        #[cfg(target_os = "macos")]
        {
            native::read_with_cookie_completion(
                profile,
                domains,
                origins,
                completed,
                still,
                move || liveness.has_foreground_waiter(),
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (profile, domains, origins, completed, still, liveness);
            futures::future::ready(None).boxed_local()
        }
    }

    async fn read_webkit_with_grants(
        &self,
        profile: &str,
        domains: &[String],
        origins: &[String],
        still: StillWanted,
        liveness: Rc<CarryLiveness>,
    ) -> (Option<WebKitRead>, WebKitReadGrants) {
        let mut cookies = self.active_webkit_origins_with_checked_data(profile);
        let cookie_grants = Rc::new(std::cell::Cell::new(None));
        let completed = {
            let cookie_grants = cookie_grants.clone();
            let coordinator = self.weak();
            let profile = profile.to_owned();
            Box::new(move || {
                if let Some(coordinator) = coordinator.upgrade() {
                    super::site_sync::retain_unchanged_grants(
                        &mut cookies,
                        &coordinator.active_webkit_origins_with_checked_data(&profile),
                    );
                    cookie_grants.set(Some(cookies));
                }
            })
        };
        let read = self
            .read_webkit(profile, domains, origins, completed, still, liveness)
            .await;
        let mut storage = cookie_grants.take().unwrap_or_default();
        let cookies = storage.clone();
        super::site_sync::retain_unchanged_grants(
            &mut storage,
            &self.active_webkit_origins_with_checked_data(profile),
        );
        (read, WebKitReadGrants { cookies, storage })
    }

    fn write_webkit(
        profile: &str,
        epoch: u64,
        set: Vec<PageCookie>,
        remove: Vec<PageCookie>,
        storage: BTreeMap<String, StorageChange>,
        still: Option<StillWanted>,
        submitted: MutationSubmitted,
    ) -> LocalBoxFuture<'static, Option<WebKitWritten>> {
        #[cfg(test)]
        if let Some(write) = WEBKIT_WRITE_FIXTURE.with(|fixture| fixture.borrow_mut().take()) {
            return write(set, storage, still, submitted);
        }
        #[cfg(target_os = "macos")]
        {
            native::write_tracked(profile, epoch, set, remove, storage, still, Some(submitted))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (profile, epoch, set, remove, storage, still, submitted);
            futures::future::ready(None).boxed_local()
        }
    }

    async fn write_chromium(&self, plan: &mut CarryWrite) -> Option<ChromiumWritten> {
        let engine = self.engine()?;
        let CarryWrite {
            binding,
            page,
            put: set,
            drop: remove,
            storage,
            present,
            still,
            cookie_base,
            cookies: cookie_merge,
            storage_merges,
            chromium_deletions,
            write,
            ..
        } = plan;
        let profile = binding.store.as_str();
        let epoch = binding.epoch;
        let dir = self.profile_dir_of(profile);
        let allowed =
            || write_allowed(profile, epoch) && still.as_ref().is_none_or(|still| still());
        let mut cookies = 0;
        let mut removed = 0;
        let mut same_site_kept = 0;
        let mut replaced = 0;
        let now_seconds = now_ms() / 1000.0;
        let present: HashMap<String, &PageCookie> = present
            .iter()
            .filter(|c| usable_cookie(c, now_seconds))
            .map(|c| (cookie_key(c), c))
            .collect();
        if let Some(proof) = chromium_deletions
            && (!remove.is_empty() || !set.is_empty())
        {
            filter_chromium_cookie_writes(
                CookieWriteContext {
                    app: self,
                    profile,
                    epoch,
                    proof,
                    cookie_base,
                    present: &present,
                },
                cookie_merge,
                set,
                remove,
            );
        }
        if !set.is_empty() || !remove.is_empty() {
            if !allowed() {
                return None;
            }
            let live = self.live_chromium_pages(profile);
            let page = live
                .iter()
                .find(|(id, _)| Some(*id) == *page)
                .or_else(|| live.first())
                .map(|(id, _)| *id)?;
            write.submitted.set(true);
            let sent: Vec<PageCookie> = set
                .iter()
                .map(|c| keep_chromium_same_site(c, present.get(&cookie_key(c)).copied()))
                .collect();
            let sets: Vec<_> = sent
                .iter()
                .map(|cookie| {
                    engine.devtools_call(
                        page,
                        "Network.setCookie",
                        Some(chromium_cookie(cookie)),
                        Duration::from_millis(1000),
                    )
                })
                .collect();
            let removals: Vec<_> = remove
                .iter()
                .map(|cookie| {
                    engine.devtools_call(
                        page,
                        "Network.deleteCookies",
                        Some(removal(cookie)),
                        Duration::from_millis(1000),
                    )
                })
                .collect();
            let (answers, removed_answers) = futures::future::join(
                futures::future::join_all(sets),
                futures::future::join_all(removals),
            )
            .await;
            if answers.iter().chain(&removed_answers).all(Result::is_err) {
                return None;
            }
            cookies = answers
                .iter()
                .filter(|answer| {
                    answer
                        .as_ref()
                        .is_ok_and(|a| a.get("success") == Some(&Value::Bool(true)))
                })
                .count() as u64;
            removed = removed_answers.iter().filter(|a| a.is_ok()).count() as u64;
            if cookies >= sent.len() as u64 {
                same_site_kept = sent.iter().zip(set.iter()).filter(|(s, c)| s != c).count() as u64;
                replaced = set
                    .iter()
                    .filter(|c| {
                        present
                            .get(&cookie_key(c))
                            .is_some_and(|p| p.value != c.value)
                    })
                    .count() as u64;
            }
        }
        let mut stored = 0;
        let mut landed = HashSet::new();
        if let Some(dir) = dir {
            for (origin, change) in storage.iter_mut() {
                let _turn = if change.remove.is_empty() {
                    None
                } else {
                    Some(enter_storage_write_lane(profile, origin).await)
                };
                if !allowed() {
                    break;
                }
                if let Some(proof) = chromium_deletions.as_ref()
                    && !change.remove.is_empty()
                    && proof.read.storage.get(origin).is_none_or(|grant| {
                        self.webkit_origins_with_checked_data(profile).get(origin) != Some(grant)
                    })
                {
                    change.remove.clear();
                    if let Some((_, before, merged)) =
                        storage_merges.iter_mut().find(|(key, _, _)| key == origin)
                    {
                        for (key, _) in merged.drop.drain(..) {
                            restore_base_key(before, &mut merged.base, &key);
                        }
                    }
                }
                if change.set.is_empty() && change.remove.is_empty() {
                    landed.insert(origin.clone());
                    continue;
                }
                let wanted = (change.set.len() + change.remove.len()) as u64;
                let set = Value::Array(change.set.iter().map(|(k, v)| json!([k, v])).collect());
                write.submitted.set(true);
                let reply = Services::new(engine.as_ref(), &dir)
                    .sites()
                    .write_storage(origin, set, &change.remove)
                    .await;
                let reply = reply.ok();
                let stopped = reply
                    .as_ref()
                    .and_then(|v| v.get("stoppedByClear").and_then(Value::as_bool))
                    == Some(true);
                let written = reply
                    .and_then(|v| v.get("written").and_then(Value::as_u64))
                    .unwrap_or(0);
                stored += written;
                if stopped {
                    ardia_telemetry::counts::count("site_data_writes_stopped_by_engine_clear");
                    break;
                }
                if written >= wanted {
                    landed.insert(origin.clone());
                }
            }
        }
        Some((cookies, removed, stored, landed, same_site_kept, replaced))
    }

    fn export_webkit_cookies(
        &self,
        profile: &str,
        cookies: Vec<PageCookie>,
        visit: Option<(String, f64)>,
    ) -> LocalBoxFuture<'static, u64> {
        let (Some(engine), Some(dir)) = (self.engine(), self.profile_dir_of(profile)) else {
            return futures::future::ready(0).boxed_local();
        };
        let wire: Vec<Value> = cookies
            .iter()
            .take(MAX_EXPORTED)
            .map(|cookie| {
                let created = visit
                    .as_ref()
                    .filter(|(site, _)| {
                        if knows_host(&cookie.domain) {
                            site_of_host(&cookie.domain) == *site
                        } else {
                            covered_by(&cookie.domain, std::slice::from_ref(site))
                        }
                    })
                    .map(|(_, at)| *at);
                export_wire(cookie, created)
            })
            .collect();
        if wire.is_empty() {
            return futures::future::ready(0).boxed_local();
        }
        let reply = Services::new(engine.as_ref(), &dir).call_secret(
            "ac_cookies_import",
            json!({ "cookies": wire, "replaceOlder": true }),
        );
        async move {
            let Ok(value) = reply.await else {
                return 0;
            };
            let imported = value.get("imported").and_then(Value::as_u64).unwrap_or(0);
            let replaced = value.get("replaced").and_then(Value::as_u64).unwrap_or(0);
            let same_site_kept = value
                .get("sameSiteKept")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let stopped = value
                .get("stoppedByClear")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if stopped > 0 {
                ardia_telemetry::counts::add("site_data_writes_stopped_by_engine_clear", stopped);
            }
            for _ in 0..replaced.min(MAX_EXPORTED as u64) {
                telemetry::note_webkit_count("cookieReplaced");
            }
            for _ in 0..same_site_kept.min(replaced).min(MAX_EXPORTED as u64) {
                telemetry::note_webkit_count("cookieSameSiteKept");
            }
            imported + replaced
        }
        .boxed_local()
    }

    pub fn carry_site(
        self: &Arc<Self>,
        profile: String,
        site: String,
        to: PageEngine,
        origin: Option<String>,
    ) -> LocalBoxFuture<'static, SiteDataCarry> {
        let binding = WebKitStoreBinding::new(self, profile, None);
        self.carry_site_while(
            binding,
            site,
            CarryRoute {
                to,
                cause: CarryCause::Sync,
            },
            origin,
            None,
            CarryPriority::Foreground,
        )
    }

    pub(super) fn carry_site_while(
        self: &Arc<Self>,
        binding: WebKitStoreBinding,
        site: String,
        CarryRoute { to, cause }: CarryRoute,
        origin: Option<String>,
        still: Option<StillWanted>,
        priority: CarryPriority,
    ) -> LocalBoxFuture<'static, SiteDataCarry> {
        if !self.carries_site_data() {
            return futures::future::ready(SiteDataCarry::default()).boxed_local();
        }
        let key = CarryKey {
            store: binding.store.clone(),
            profile: binding.owner_id().cloned(),
            site: site.clone(),
            origin: origin.clone(),
            to,
            cause,
        };
        let me = Arc::clone(self);
        let consent = ardia_telemetry::counts::consent_in_scope();
        let store: StillWanted = {
            let weak = self.weak();
            let binding = binding.clone();
            Rc::new(move || {
                weak.upgrade()
                    .is_some_and(|app| binding.store_is_current(&app))
            })
        };
        let participant: StillWanted = {
            let weak = self.weak();
            let binding = binding.clone();
            Rc::new(move || {
                weak.upgrade().is_some_and(|app| {
                    priority.is_live(app.clock_now()) && binding.is_current(&app)
                }) && still.as_ref().is_none_or(|still| still())
            })
        };
        claimed_carry(
            key,
            Some(store),
            Some(participant),
            priority,
            move |carrying, wanted| {
                ardia_telemetry::counts::counting_in(consent, async move {
                    me.carry_now(
                        binding,
                        &site,
                        CarryRoute { to, cause },
                        origin.as_deref(),
                        wanted,
                        carrying,
                    )
                    .await
                })
            },
        )
    }

    async fn carry_now(
        self: &Arc<Self>,
        binding: WebKitStoreBinding,
        site: &str,
        CarryRoute { to, cause }: CarryRoute,
        origin: Option<&str>,
        wanted: StillWanted,
        carrying: Rc<CarryClaim>,
    ) -> SiteDataCarry {
        let profile = binding.store.as_str();
        let epoch = binding.epoch;
        let data_dir = self.config().data_dir.clone();
        settle_clears(profile).await;
        if !wanted() {
            return SiteDataCarry::default();
        }
        if to == PageEngine::Chromium
            && cause == CarryCause::Sync
            && !self.has_webkit_source(profile, site)
        {
            return SiteDataCarry::default();
        }
        let entry = with_ledger(data_dir.as_deref(), |ledger| {
            if let Some(origin) = origin {
                note_origin(ledger, profile, site, origin);
            }
            site_entry(ledger, profile, site).clone()
        });
        let mut known: Vec<String> = origin.map(str::to_owned).into_iter().collect();
        for o in &entry.origins {
            if !known.contains(o) {
                known.push(o.clone());
            }
        }
        let mut candidates: Vec<String> = vec![site.to_owned()];
        for hop in &entry.hops {
            if !candidates.contains(hop) {
                candidates.push(hop.clone());
            }
        }
        let mut origins = Vec::new();
        let mut blocked_hosts = Vec::new();
        for (i, o) in known.iter().enumerate() {
            let blocked = self.cookies_blocked(profile, o).await;
            if !wanted() {
                return SiteDataCarry::default();
            }
            if blocked {
                if i == 0 && origin.is_some() {
                    telemetry::note_site_data_skip(SiteDataSkip::Blocked);
                    return SiteDataCarry::default();
                }
                blocked_hosts.push(host_of_origin(o));
            } else {
                origins.push(o.clone());
            }
        }
        let mut domains = Vec::new();
        for d in &candidates {
            let blocked = self.cookies_blocked(profile, &format!("https://{d}")).await;
            if !wanted() {
                return SiteDataCarry::default();
            }
            let blocked = blocked || self.cookies_blocked(profile, &format!("http://{d}")).await;
            if !wanted() {
                return SiteDataCarry::default();
            }
            if blocked {
                blocked_hosts.push(d.clone());
            } else {
                domains.push(d.clone());
            }
        }
        let commit_lane = LaneKey::commit(profile, site, &domains, &origins);
        let (turn, mut restore_revision, chromium, webkit, mut webkit_origins) = loop {
            let restore_revision = self.webkit_restore_revision(profile);
            let seen = commit_count(profile);
            let chromium = self
                .read_chromium(profile, &domains, &origins, wanted.clone())
                .await;
            if !wanted() {
                return SiteDataCarry::default();
            }
            let (webkit, webkit_origins) = self
                .read_webkit_with_grants(
                    profile,
                    &domains,
                    &origins,
                    wanted.clone(),
                    carrying.liveness.clone(),
                )
                .await;
            if !wanted() {
                return SiteDataCarry::default();
            }
            let turn = enter_lane(commit_lane.clone(), Some(Rc::clone(&carrying.liveness))).await;
            if !wanted() {
                return SiteDataCarry::default();
            }
            if !committed_since(profile, seen, &domains, &origins) {
                break (turn, restore_revision, chromium, webkit, webkit_origins);
            }
        };
        let Some(mut webkit) = webkit else {
            return SiteDataCarry::default();
        };
        let mut chromium = chromium;
        let reaches = |cookie: &PageCookie, host: &str| {
            let domain = bare_domain(&cookie.domain);
            domain == host
                || domain.ends_with(&format!(".{host}"))
                || (cookie.domain.starts_with('.')
                    && (host == domain || host.ends_with(&format!(".{domain}"))))
        };
        let jar_before = webkit.cookies.len() + chromium.as_ref().map_or(0, |c| c.cookies.len());
        if !blocked_hosts.is_empty() {
            webkit
                .cookies
                .retain(|c| !blocked_hosts.iter().any(|h| reaches(c, h)));
            if let Some(chromium) = &mut chromium {
                chromium
                    .cookies
                    .retain(|c| !blocked_hosts.iter().any(|h| reaches(c, h)));
            }
        }
        let jar_after = webkit.cookies.len() + chromium.as_ref().map_or(0, |c| c.cookies.len());
        telemetry::note_site_data_blocked_cookies((jar_before - jar_after) as u64);
        let from = other(to);
        let now = now_ms();
        let now_seconds = now / 1000.0;
        let (cookie_base, mut webkit_expiries) = with_ledger(data_dir.as_deref(), |ledger| {
            ledger
                .entry(profile.to_owned())
                .or_default()
                .scoped_base(&domains, &blocked_hosts)
        });
        let Some(chromium) = chromium else {
            if from == PageEngine::Chromium {
                telemetry::note_site_data_skip(SiteDataSkip::ChromiumUnreadable);
                return SiteDataCarry::default();
            }
            let changed: Vec<PageCookie> = cookie_map(&webkit.cookies, now_seconds)
                .into_iter()
                .filter(|(key, c)| cookie_base.get(key) != Some(&cookie_fingerprint(c)))
                .map(|(_, c)| c)
                .collect();
            if !wanted() {
                return SiteDataCarry::default();
            }
            let Some(claim) = claim_write(profile, epoch) else {
                ardia_telemetry::counts::count("site_data_carries_dropped_by_clear");
                return SiteDataCarry::default();
            };
            let export_app = self.clone();
            let export_profile = profile.to_owned();
            let can_export = wanted.clone();
            let visit = entry.at.webkit.map(|at| (site.to_owned(), at));
            let write = CarryMutation::new(profile, domains, origins);
            let exported = self.spawn_carry_write(turn, carrying, write.clone(), async move {
                let _claim = claim;
                let _settle = SettleMutation(write.clone());
                if !can_export() || changed.is_empty() {
                    return 0;
                }
                write.submitted.set(true);
                export_app
                    .export_webkit_cookies(&export_profile, changed, visit)
                    .await
            });
            let cookies = exported.await.unwrap_or(0);
            if cookies > 0 && wanted() && !webkit_time_recorded(data_dir.as_deref(), profile, site)
            {
                telemetry::note_site_data_chromium_writes(SiteDataChromiumWrites {
                    no_webkit_record: cookies,
                    ..SiteDataChromiumWrites::default()
                });
            }
            telemetry::note_site_data_skip(SiteDataSkip::CookieOnlyFallback);
            let carry = SiteDataCarry {
                cookies,
                ..SiteDataCarry::default()
            };
            telemetry::note_site_data_carry(PageEngine::Chromium, carry);
            return carry;
        };
        let open_source = self.open_in(profile, site, from);
        let open_dest = self.open_in(profile, site, to);
        let wins = source_is_newer(Some(&entry), to, open_source, open_dest);
        let source_wins = cause.source_wins(wins, to, open_dest, site);
        let current_origins = self.webkit_origins_with_checked_data(profile);
        super::site_sync::retain_unchanged_grants(&mut webkit_origins.cookies, &current_origins);
        super::site_sync::retain_unchanged_grants(&mut webkit_origins.storage, &current_origins);
        let observed_deletions =
            self.observed_cookie_deletions(profile, epoch, &cookie_base, &current_origins);
        let webkit_hosts: HashSet<String> = webkit_origins
            .cookies
            .keys()
            .map(|origin| host_of_origin(origin))
            .collect();
        let (source_cookies, dest_cookies, source_storage, dest_storage) =
            if from == PageEngine::Chromium {
                (
                    &chromium.cookies,
                    &webkit.cookies,
                    &chromium.storage,
                    &webkit.storage,
                )
            } else {
                (
                    &webkit.cookies,
                    &chromium.cookies,
                    &webkit.storage,
                    &chromium.storage,
                )
            };
        let cookies = merge_site_cookies(
            source_cookies,
            dest_cookies,
            &cookie_base,
            &mut webkit_expiries,
            now_seconds,
            source_wins.clone(),
            to,
            |key| {
                let domain = domain_of_key(key);
                observed_deletions.contains_key(key)
                    || webkit_hosts
                        .iter()
                        .any(|host| cookie_reaches_host(domain, host))
            },
        );
        let moved_page_values = if source_wins.both_present_within.is_empty() {
            0
        } else {
            moved_page_values(&cookies, dest_cookies, &cookie_base, now_seconds)
        };
        let mut conflicts = cookies.conflicts;
        let mut held = cookies.held;
        let mut skipped_drm = 0u64;
        let mut storage: BTreeMap<String, StorageChange> = BTreeMap::new();
        let mut storage_merges: Vec<(String, Base, Merged<String>)> = Vec::new();
        let storage_bases = with_ledger(data_dir.as_deref(), |ledger| {
            ledger
                .entry(profile.to_owned())
                .or_default()
                .storage
                .clone()
        });
        let mut checked_origins = Vec::new();
        for o in &origins {
            let host = host_of_origin(o);
            let has_storage_base = storage_bases.get(o).is_some_and(|base| !base.is_empty());
            let storage_readable = matches!(
                (source_storage.get(o), dest_storage.get(o)),
                (Some(Some(_)), Some(Some(_)))
            );
            if to == PageEngine::Webkit && covered_by(&host, &domains) {
                if cookies
                    .divergent
                    .iter()
                    .any(|key| cookie_reaches_host(domain_of_key(key), &host))
                {
                    if self.revoke_webkit_restore(profile, o) == restore_revision + 1 {
                        restore_revision += 1;
                    }
                } else if storage_readable || !has_storage_base {
                    checked_origins.push(o.clone());
                }
            }
            let before = storage_bases.get(o).cloned().unwrap_or_default();
            let src = source_storage.get(o).and_then(Option::as_ref);
            let dst = dest_storage.get(o).and_then(Option::as_ref);
            let Some((change, merged)) = plan_origin_storage_carry(
                src,
                dst,
                &before,
                wins,
                to,
                webkit_origins.storage.contains_key(o),
            ) else {
                continue;
            };
            conflicts += merged.conflicts;
            held += merged.held;
            skipped_drm += merged.skipped_drm;
            if let Some(change) = change {
                storage.insert(o.clone(), change);
            }
            storage_merges.push((o.clone(), before, merged));
        }
        if held > 0 {
            telemetry::note_site_data_skip(SiteDataSkip::UntrustedDrops);
        }
        let put: Vec<PageCookie> = cookies.put.iter().map(|(_, c)| c.clone()).collect();
        let drop: Vec<PageCookie> = cookies.drop.iter().map(|(_, c)| c.clone()).collect();
        let writing = !put.is_empty() || !drop.is_empty() || !storage.is_empty();
        if !wanted() {
            return SiteDataCarry::default();
        }
        let Some(claim) = claim_write(profile, epoch) else {
            ardia_telemetry::counts::count("site_data_carries_dropped_by_clear");
            return SiteDataCarry::default();
        };
        let write = CarryMutation::new(profile, domains, origins);
        let plan = CarryWrite {
            webkit_restore: (!checked_origins.is_empty())
                .then_some((restore_revision, checked_origins)),
            chromium_deletions: (to == PageEngine::Chromium).then_some(ChromiumDeletionProof {
                read: webkit_origins,
                observed: observed_deletions,
            }),
            binding,
            site: site.to_owned(),
            to,
            data_dir,
            put,
            drop,
            storage,
            page: chromium.page,
            cookie_base,
            webkit_expiries,
            cookies,
            storage_merges,
            conflicts,
            moved_page_values,
            skipped_drm,
            writing,
            present: chromium.cookies.clone(),
            still: Some(wanted),
            write: write.clone(),
        };
        self.spawn_carry_write(turn, carrying, write, self.clone().write_carry(plan, claim))
            .await
            .unwrap_or_default()
    }

    fn spawn_carry_write<T: Default + 'static>(
        &self,
        turn: LaneTurn,
        carrying: Rc<CarryClaim>,
        write: Rc<CarryMutation>,
        work: impl Future<Output = T> + 'static,
    ) -> oneshot::Receiver<T> {
        let (finished, settled) = oneshot::channel();
        let clock = self.clock();
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.spawn_under(consent, async move {
            let deadline = carrying.liveness.wait_for_write_deadline(clock).fuse();
            let work = work.fuse();
            futures::pin_mut!(work, deadline);
            let result = futures::select_biased! {
                _ = deadline => None,
                result = work => Some(result),
            };
            let expired = result.is_none();
            if expired {
                write.expired.set(true);
                write.publish();
            }
            let _ = finished.send(result.unwrap_or_default());
            if expired && write.submitted.get() {
                work.await;
            }
            drop(turn);
        });
        settled
    }

    async fn write_carry(
        self: Arc<Self>,
        mut plan: CarryWrite,
        claim: WriteClaim,
    ) -> SiteDataCarry {
        let _settle = SettleMutation(plan.write.clone());
        let still = plan.still.take();
        let write = plan.write.clone();
        plan.still = Some(Rc::new(move || {
            !write.expired.get() && still.as_ref().is_none_or(|still| still())
        }));
        if !write_allowed(&plan.binding.store, plan.binding.epoch) {
            ardia_telemetry::counts::count("site_data_carries_dropped_by_clear");
            return SiteDataCarry::default();
        }
        if plan.still.as_ref().is_some_and(|still| !still()) {
            return SiteDataCarry::default();
        }
        let chromium_written = if plan.writing && plan.to == PageEngine::Chromium {
            let Some(written) = self.write_chromium(&mut plan).await else {
                telemetry::note_site_data_skip(SiteDataSkip::Failure);
                return SiteDataCarry::default();
            };
            Some(written)
        } else {
            None
        };
        let CarryWrite {
            webkit_restore,
            binding,
            site,
            to,
            data_dir,
            put,
            drop,
            storage,
            cookie_base,
            mut webkit_expiries,
            cookies,
            storage_merges,
            conflicts,
            moved_page_values,
            skipped_drm,
            writing,
            still,
            write,
            ..
        } = plan;
        let profile = binding.store.as_str();
        let epoch = binding.epoch;
        let site = site.as_str();
        let mut landed_cookies = None;
        let (written_cookies, written_removed, written_storage, landed, same_site_kept, replaced) =
            if let Some(written) = chromium_written {
                written
            } else if writing {
                let mutation = write.clone();
                let submitted = Rc::new(move || mutation.submitted.set(true));
                let _guard = self.begin_webkit_cookie_write(
                    profile,
                    put.iter()
                        .chain(&drop)
                        .map(|c| bare_domain(&c.domain))
                        .collect(),
                );
                match Self::write_webkit(
                    profile,
                    epoch,
                    put.clone(),
                    drop.clone(),
                    storage.clone(),
                    still.clone(),
                    submitted,
                )
                .await
                {
                    Some(w) => {
                        landed_cookies = w.landed_cookies;
                        (w.cookies, w.removed, w.storage, w.storage_origins, 0, 0)
                    }
                    None => {
                        telemetry::note_site_data_skip(SiteDataSkip::Failure);
                        return SiteDataCarry::default();
                    }
                }
            } else {
                (0, 0, 0, HashSet::new(), 0, 0)
            };
        let cookies_landed =
            written_cookies >= put.len() as u64 && written_removed >= drop.len() as u64;
        let carry = SiteDataCarry {
            cookies: written_cookies,
            removed: written_removed,
            storage: written_storage,
            conflicts,
        };
        if clear_epoch(profile) != epoch {
            std::mem::drop(claim);
            ardia_telemetry::counts::count("site_data_carries_dropped_by_clear");
            return carry;
        }
        if write.expired.get() || !binding.store_is_current(&self) {
            return carry;
        }
        if cookies_landed && moved_page_values > 0 {
            ardia_telemetry::counts::add("site_data_moved_page_values_carried", moved_page_values);
        }
        if skipped_drm > 0 {
            ardia_telemetry::counts::add("site_data_engine_media_storage_skipped", skipped_drm);
        }
        let scrubbed_drm: u64 = storage
            .iter()
            .filter(|(o, _)| landed.contains(*o))
            .map(|(_, ch)| ch.remove_if.len() as u64)
            .sum();
        if scrubbed_drm > 0 {
            ardia_telemetry::counts::add("site_data_foreign_drm_storage_removed", scrubbed_drm);
        }
        if to == PageEngine::Chromium {
            telemetry::note_site_data_chromium_writes(SiteDataChromiumWrites {
                same_site_kept,
                replaced,
                no_webkit_record: if webkit_time_recorded(data_dir.as_deref(), profile, site) {
                    0
                } else {
                    written_cookies + written_removed
                },
            });
        }
        let reconciled = cookies_landed && storage.keys().all(|o| landed.contains(o));
        if reconciled
            && still.as_ref().is_none_or(|still| still())
            && let Some((revision, checked_origins)) = webkit_restore
        {
            self.note_webkit_restored(profile, checked_origins, revision);
        }
        with_ledger(data_dir.as_deref(), |ledger| {
            let p = ledger.entry(profile.to_owned()).or_default();
            for key in cookie_base.keys() {
                p.cookies.remove(key);
                p.webkit_cookie_expiries.remove(key);
            }
            let mut base = cookies.base;
            for (key, _) in cookies.put {
                if let Some(actual) = &landed_cookies
                    && let Some(fingerprint) = actual.get(&key)
                {
                    webkit_expiries.remove(&key);
                    base.insert(key, fingerprint.clone());
                } else if landed_cookies.is_some() || !cookies_landed {
                    restore_base_key(&cookie_base, &mut base, &key);
                } else {
                    webkit_expiries.remove(&key);
                }
            }
            for (key, _) in cookies.drop {
                if landed_cookies
                    .as_ref()
                    .map_or(!cookies_landed, |actual| actual.contains_key(&key))
                {
                    restore_base_key(&cookie_base, &mut base, &key);
                }
            }
            webkit_expiries.retain(|key, _| base.contains_key(key));
            p.webkit_cookie_expiries.extend(webkit_expiries);
            p.cookies.extend(base);
            for (o, before, merged) in &storage_merges {
                let keys: Vec<String> = merged
                    .put
                    .iter()
                    .map(|(k, _)| k.clone())
                    .chain(merged.drop.iter().map(|(k, _)| k.clone()))
                    .collect();
                let landed_here = !storage.contains_key(o) || landed.contains(o);
                p.storage.insert(
                    o.clone(),
                    settled_base(before, &merged.base, &keys, landed_here),
                );
            }
            if reconciled {
                site_entry(ledger, profile, site).carried.set(to, now_ms());
            }
            if let Some(p) = ledger.get_mut(profile) {
                cap_bases(p);
            }
        });
        std::mem::drop(claim);
        if writing {
            save_now();
        } else {
            save_soon();
        }
        telemetry::note_site_data_carry(to, carry);
        carry
    }

    pub fn carry_for_tab(
        self: &Arc<Self>,
        tab: &TabId,
        url: &str,
        to: PageEngine,
        still: Option<StillWanted>,
    ) -> LocalBoxFuture<'static, u64> {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return futures::future::ready(0).boxed_local();
        };
        let Some(origin) = web_origin(url).filter(|_| !listed.is_incognito()) else {
            return futures::future::ready(0).boxed_local();
        };
        let owner = listed.profile_id.clone();
        let profile_generation = listed.profile_generation;
        let profile = state.engine_profile(&owner);
        let binding = WebKitStoreBinding::new(self, profile, Some(owner.clone()));
        let tab = tab.clone();
        let weak = self.weak();
        let tab_is_current: StillWanted = Rc::new(move || {
            weak.upgrade().is_some_and(|app| {
                app.store().read(|state| {
                    state.tab(tab.as_str()).is_some_and(|tab| {
                        tab.profile_id == owner && tab.profile_generation == profile_generation
                    })
                })
            }) && still.as_ref().is_none_or(|still| still())
        });
        self.carry_origin_while(binding, origin, to, tab_is_current)
    }

    fn carry_origin_while(
        self: &Arc<Self>,
        binding: WebKitStoreBinding,
        origin: String,
        to: PageEngine,
        still: StillWanted,
    ) -> LocalBoxFuture<'static, u64> {
        let me = Arc::clone(self);
        async move {
            if !binding.is_current(&me) || !still() {
                return 0;
            }
            let host = host_of_origin(&origin);
            me.learn_domains(vec![host.clone()]).await;
            if !binding.is_current(&me) || !still() {
                return 0;
            }
            let site = site_of_host(&host);
            if site.is_empty() {
                return 0;
            }
            me.carry_site_while(
                binding,
                site,
                CarryRoute {
                    to,
                    cause: CarryCause::PageMove,
                },
                Some(origin),
                Some(still),
                CarryPriority::Foreground,
            )
            .await
            .cookies
        }
        .boxed_local()
    }

    pub(super) fn carry_sign_in_for_origin(
        self: &Arc<Self>,
        binding: WebKitStoreBinding,
        origin: String,
        to: PageEngine,
        still: StillWanted,
    ) -> LocalBoxFuture<'static, u64> {
        finish_sign_in_carry(self.carry_origin_while(binding, origin, to, still), to)
    }

    pub fn carry_sign_in(
        self: &Arc<Self>,
        tab: &TabId,
        url: &str,
        to: PageEngine,
        still: Option<StillWanted>,
    ) -> LocalBoxFuture<'static, u64> {
        finish_sign_in_carry(self.carry_for_tab(tab, url, to, still), to)
    }

    pub fn carry_recent_sites(self: &Arc<Self>, to: PageEngine) -> LocalBoxFuture<'static, ()> {
        let from = other(to);
        let data_dir = self.config().data_dir.clone();
        let mut jobs: Vec<(String, String, f64)> = with_ledger(data_dir.as_deref(), |ledger| {
            ledger
                .iter()
                .flat_map(|(profile, p)| {
                    p.sites.iter().filter_map(move |(site, entry)| {
                        let at = entry.at.get(from).unwrap_or(0.0);
                        (needs_carry(Some(entry), to, false) && at > 0.0)
                            .then(|| (profile.clone(), site.clone(), at))
                    })
                })
                .collect()
        });
        jobs.sort_by(|a, b| b.2.total_cmp(&a.2));
        jobs.truncate(RECENT_LIMIT);
        let me = Arc::clone(self);
        let work = async move {
            for (profile, site, _) in jobs {
                me.carry_site(profile, site, to, None).await;
            }
        };
        with_deadline(work, CARRY_DEADLINE, ()).boxed_local()
    }
}

#[derive(Clone, Copy)]
pub(super) struct CarryRoute {
    pub(super) to: PageEngine,
    pub(super) cause: CarryCause,
}

fn moved_page_values(
    cookies: &Merged<PageCookie>,
    dest: &[PageCookie],
    base: &Base,
    now_seconds: f64,
) -> u64 {
    let dest = cookie_map(dest, now_seconds);
    cookies
        .put
        .iter()
        .filter(|(key, _)| {
            dest.get(key)
                .is_some_and(|d| base.get(key) != Some(&cookie_fingerprint(d)))
        })
        .count() as u64
}

fn finish_sign_in_carry(
    work: LocalBoxFuture<'static, u64>,
    to: PageEngine,
) -> LocalBoxFuture<'static, u64> {
    async move {
        let count = with_deadline(work, CARRY_DEADLINE, 0).await;
        telemetry::note_cookies_carried(to, count);
        count
    }
    .boxed_local()
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::slice::from_ref;
    use std::sync::atomic::{AtomicU64, Ordering};

    use PageEngine::{Chromium, Webkit};
    use ardia_engine::mock::MockCall;
    use ardia_engine::mock_gate::HeldKind;
    use ardia_engine::{EngineError, MockBrowserEngine};
    use ardia_state::actions::{NewTab, PageUpdate, ProfilePatch};
    use ardia_state::model::TabPin;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::settings::{EngineMode, SettingsPatch};
    use ardia_state::windows::WindowKind;
    use ardia_state::{Action, BrowserState, BrowserStore, ProfileId};
    use ardia_telemetry::{SharingSource, consent_now};
    use futures::executor::block_on;
    use futures::future;

    use super::*;
    use crate::webkit::site_sync::scheduled;

    type Fut<T> = LocalBoxFuture<'static, T>;
    type TaskQueue = Rc<RefCell<Vec<Fut<()>>>>;
    type St = BTreeMap<String, StorageChange>;
    type ClearRx = oneshot::Receiver<ardia_engine::EngineResult<Value>>;
    type Cookies = Vec<PageCookie>;
    type Still = Option<StillWanted>;
    type Carry = SiteDataCarry;

    struct TelemetryGuard(crate::telemetry::test_client::Started);

    impl TelemetryGuard {
        fn new(sharing: bool) -> Self {
            let guard = Self(crate::telemetry::test_client::start(sharing));
            telemetry::set_allowed(true);
            let _ = guard.take();
            guard
        }

        fn set_sharing(&self, on: bool) {
            self.0.client.set_sharing(on, SharingSource::Settings, None);
        }

        fn take(&self) -> serde_json::Map<String, Value> {
            telemetry::take_for(consent_now().as_ref())
        }

        fn assert_carry_counts(&self, kept: u64, replaced: u64, no_rec: Option<u64>) {
            let c = self.take();
            assert_eq!(c["site_data_same_site_kept"], kept);
            assert_eq!(c["site_data_chromium_values_replaced"], replaced);
            if let Some(n) = no_rec {
                assert_eq!(c["site_data_chromium_writes_no_webkit_record"], n);
            }
        }
    }

    impl Drop for TelemetryGuard {
        fn drop(&mut self) {
            telemetry::set_allowed(false);
        }
    }

    struct Harness {
        app: Arc<AppCoordinator>,
        mock: Arc<MockBrowserEngine>,
        profile: String,
        page: EngineTabId,
        tab: TabId,
    }

    fn mk_profile(name: impl Into<String>) -> Action {
        Action::CreateProfile {
            name: name.into(),
            color: None,
            icon: None,
        }
    }

    impl Harness {
        fn new(launch: &str) -> Self {
            Self::at(launch, "https://app.test/home")
        }

        fn site(site: &str) -> (Self, String) {
            let origin = format!("https://{site}");
            (Self::at(site, &origin), origin)
        }

        fn at(launch: &str, url: &str) -> Self {
            let session = SessionData::fresh(LoadOptions::default());
            let state = BrowserState::from_session(session, 1_795_000_000_000);
            let ids = ardia_state::ids::IdGen::with_launch(launch);
            let store = Arc::new(BrowserStore::in_memory(state, ids));
            let mock = Arc::new(MockBrowserEngine::started());
            let app = AppCoordinator::new(store, mock.clone(), crate::CoordinatorConfig::default());
            app.start();
            let act = |a| app.dispatch_action(a).unwrap();
            let own = act(mk_profile(format!("carry {launch}"))).profile.unwrap();
            let win = Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(own),
                url: None,
                frame: None,
            };
            let window = act(win).window.unwrap();
            let tab = NewTab {
                url: Some(url.into()),
                ..Default::default()
            };
            let tab = act(Action::NewTab { window, tab }).tab.unwrap();
            app.pump();
            let page = app.engine_tab(&tab).expect("live Chromium page");
            let snap = app.store().snapshot();
            let profile = snap.engine_profile(&snap.tab(tab.as_str()).unwrap().profile_id);
            assert!(!profile.is_empty());
            Self {
                app,
                mock,
                profile,
                page,
                tab,
            }
        }

        fn pid(&self) -> ProfileId {
            ProfileId::new(&self.profile)
        }

        fn act(&self, action: Action) -> ardia_state::Outcome {
            self.app.dispatch_action(action).unwrap()
        }

        fn quiet(&self, action: Action) -> ardia_state::Outcome {
            self.app.dispatch_quietly(action).unwrap()
        }

        fn mode(&self) -> EngineMode {
            self.app.store().snapshot().settings.engine_mode
        }

        fn tab_profile(&self, tab: &TabId) -> ProfileId {
            self.app.store().read(|s| s.tabs[tab].profile_id.clone())
        }

        fn binding(&self, profile: Option<ProfileId>) -> WebKitStoreBinding {
            WebKitStoreBinding::new(&self.app, self.profile.clone(), profile)
        }

        fn carry(&self, s: &str, to: PageEngine, o: Option<String>) -> Fut<Carry> {
            self.app.carry_site(self.profile.clone(), s.into(), to, o)
        }

        fn carry_tab(&self, tab: &TabId, url: &str, to: PageEngine) -> Fut<u64> {
            self.app.carry_for_tab(tab, url, to, None)
        }

        fn carry_bg(&self, s: &str, to: PageEngine, o: String) -> Fut<Carry> {
            let b = self.binding(None);
            self.app.carry_in_background(b, s.into(), to, Some(o))
        }

        fn grant(&self, o: &str) -> Option<u64> {
            let m = self.app.webkit_origins_with_checked_data(&self.profile);
            m.get(o).copied()
        }

        fn commit(&self, tab: &TabId, origin: &str) {
            self.app.note_webkit_commit(tab, &self.profile, origin);
        }

        fn restore(&self, tab: &TabId, o: &str) {
            self.commit(tab, o);
            let r = self.app.webkit_restore_revision(&self.profile);
            self.app
                .note_webkit_restored(&self.profile, vec![o.into()], r);
        }

        fn gate<'a>(
            &'a self,
            o: &str,
            t: Fut<()>,
            done: impl FnOnce() + 'a,
        ) -> LocalBoxFuture<'a, ()> {
            let b = self.binding(None);
            self.app
                .run_site_gate(b, o.into(), Instant::now(), t, done)
                .boxed_local()
        }

        fn preflight<'a>(
            &'a self,
            b: &'a WebKitStoreBinding,
            o: &'a str,
            exp: Instant,
        ) -> LocalBoxFuture<'a, bool> {
            self.app.begin_webkit_preflight(b, o, exp).boxed_local()
        }

        fn share_profile(&self, name: &str) -> (ProfileId, ProfileId) {
            let (orig, other) = (self.pid(), self.act(mk_profile(name)).profile.unwrap());
            self.act(Action::ShareProfileData {
                profile: other.clone(),
                with: orig.clone(),
            });
            (orig, other)
        }

        fn retire_profile(&self) {
            let (e, profile) = (clear_epoch(&self.profile), self.pid());
            self.act(Action::DeleteProfile { profile });
            assert!(clear_epoch(&self.profile) > e);
        }

        fn new_tab(&self, profile: Option<ProfileId>, url: &str) -> TabId {
            let window = self
                .app
                .store()
                .read(|s| s.tabs[&self.tab].window_id.clone());
            let tab = NewTab {
                profile,
                url: Some(url.into()),
                ..Default::default()
            };
            self.act(Action::NewTab { window, tab }).tab.unwrap()
        }

        fn close_tab(&self, tab: TabId) {
            self.quiet(Action::CloseTabs {
                tabs: vec![tab],
                last_closes_window: false,
            });
        }

        fn move_tab(&self, tab: &TabId, profile: ProfileId) {
            self.quiet(Action::MoveTabsToProfile {
                tabs: vec![tab.clone()],
                profile,
                before: None,
                background: true,
            });
        }

        fn attach_fg(&self) -> TaskQueue {
            let fg: TaskQueue = Rc::new(RefCell::new(vec![]));
            let q = fg.clone();
            self.app.attach_spawner(move |t| q.borrow_mut().push(t));
            fg
        }

        fn install_clock(&self) -> Arc<AtomicU64> {
            let (t0, ms) = (Instant::now(), Arc::new(AtomicU64::new(0)));
            let c = ms.clone();
            self.app
                .set_clock(move || t0 + Duration::from_millis(c.load(Ordering::Relaxed)));
            ms
        }

        fn mock_svc(&self, n: &'static str, body: Value) {
            self.mock
                .set_service_handler(n, move |_, _| Ok(body.clone()));
        }

        fn mock_ls_login(&self) {
            let b = json!({ "items": [["login", "fake-storage"]] });
            self.mock_svc("ac_local_storage_read", b);
        }

        fn mock_clear(&self, cookies: u64, storage: bool, dom: Option<&str>) {
            let mut body = json!({ "cookies": cookies, "storage": storage });
            if let Some(d) = dom {
                body["domain"] = json!(d);
            }
            self.mock_svc("ac_site_data_clear", body);
        }

        fn set_cookies(&self, cs: Cookies) {
            let b = json!({ "cookies": cs });
            self.mock
                .set_devtools_handler("Network.getAllCookies", move |_, _| Ok(b.clone()));
        }

        fn accept(&self, refused: &'static [&'static str]) {
            self.mock
                .set_devtools_handler("Network.setCookie", move |_, p| {
                    let n = p["name"].as_str().unwrap_or_default();
                    Ok(json!({ "success": !refused.contains(&n) }))
                });
        }

        fn allow_empty_cookies(&self) {
            self.set_cookies(vec![]);
            self.accept(&[]);
        }

        fn hold_domains(&self, host: &'static str) {
            self.mock_svc("ac_registrable_domains", json!({ "domains": [host] }));
            self.mock.gate().hold_services(&["ac_registrable_domains"]);
        }

        fn hold_devtools(&self, methods: &'static [&'static str]) {
            self.mock.gate().hold(move |k| {
                matches!(k, HeldKind::DevTools { method, .. } if methods.contains(&method.as_str()))
            });
        }

        fn take_held(&self, ctx: &str) -> u64 {
            let h = self.mock.gate().held();
            let [one] = h
                .try_into()
                .unwrap_or_else(|h: Vec<_>| panic!("one {ctx}: {h:?}"));
            one.id
        }

        fn release_and_poll(&self, id: u64) {
            assert!(self.mock.gate().release(id));
            self.app.poll_parked();
        }

        fn flush_gate(&self) {
            let g = self.mock.gate();
            g.stop_holding();
            g.release_all();
        }

        fn svc_calls(&self, target: &str) -> usize {
            let is = |c: &&MockCall| matches!(c, MockCall::Service { name, .. } if name == target);
            self.mock.calls().iter().filter(is).count()
        }

        fn devtools_calls(&self, target: &str) -> usize {
            let is = |c: &&MockCall| matches!(c, MockCall::DevTools(_, m, _) if m == target);
            self.mock.calls().iter().filter(is).count()
        }

        fn sent_same_sites(&self) -> BTreeMap<String, (String, Option<String>)> {
            let mut out = BTreeMap::new();
            for c in self.mock.calls() {
                if let MockCall::DevTools(_, m, Some(p)) = c
                    && m == "Network.setCookie"
                {
                    let n = p["name"].as_str().unwrap_or_default().to_owned();
                    let v = p["value"].as_str().unwrap_or_default().to_owned();
                    out.insert(n, (v, p["sameSite"].as_str().map(str::to_owned)));
                }
            }
            out
        }

        fn ledger<T>(&self, f: impl FnOnce(&mut ProfileLedger) -> T) -> T {
            with_ledger(None, |l| f(l.entry(self.profile.clone()).or_default()))
        }

        fn touch_webkit(&self, site: &str, o: Option<&str>) {
            with_ledger(None, |l| touch(l, &self.profile, site, Webkit, now_ms(), o));
        }

        fn seed_fp(&self, o: &str, k: &str, v: &str) {
            let fp = storage_fingerprint(v);
            self.ledger(|e| e.storage.entry(o.into()).or_default().insert(k.into(), fp));
        }

        fn seed_site(&self, cs: &[&str], os: &[&str]) {
            self.ledger(|e| {
                for &k in cs {
                    e.cookies.insert(k.into(), "f|1".into());
                }
                for &o in os {
                    e.storage
                        .entry(o.into())
                        .or_default()
                        .insert("k".into(), "v".into());
                }
            });
        }

        fn assert_keys(&self, cs: &[(&str, bool)], os: &[(&str, bool)]) {
            self.ledger(|e| {
                for &(k, ok) in cs {
                    assert_eq!(e.cookies.contains_key(k), ok, "cookie {k}");
                }
                for &(o, ok) in os {
                    assert_eq!(e.storage.contains_key(o), ok, "storage {o}");
                }
            });
        }

        fn poll_until<T>(&self, msg: &str, mut ready: impl FnMut() -> Option<T>) -> T {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(v) = ready() {
                    return v;
                }
                assert!(Instant::now() < deadline, "{msg}");
                self.app.pump();
                self.app.poll_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn clear_one(&self, p: &str, o: &str) -> ClearRx {
            let d = self.app.profile_dir_of(&self.profile).unwrap();
            self.app.clear_one_site(
                self.mock.clone(),
                d,
                p.into(),
                o.into(),
                SiteReach::OwnStorage,
            )
        }

        fn run_clear(&self, p: &str, o: &str) -> Value {
            let mut c = self.clear_one(p, o);
            self.poll_until("clear timeout", || (&mut c).now_or_never())
                .unwrap()
                .unwrap()
        }

        fn carry_back(&self, s: &str, ch: Cookies, wk: Cookies, rec: bool) -> Carry {
            let now = now_ms() / 1000.0;
            let (w, c) = (cookie_map(&wk, now), cookie_map(&ch, now));
            let fp = cookie_fingerprint;
            let cs = merge_into(
                &w,
                &c,
                &Base::new(),
                fp,
                |_, _| true,
                |_| false,
                |_| false,
                |_| true,
            );
            if rec {
                self.touch_webkit(s, None);
            }
            block_on(self.write_carry(s, cs, St::new(), ch, None))
        }

        fn write(&self, s: &str, put: Cookies, drop: Cookies, st: St, still: Still) -> Fut<Carry> {
            let kv = |cs: &[PageCookie]| cs.iter().map(|c| (cookie_key(c), c.clone())).collect();
            let cs = Merged {
                put: kv(&put),
                drop: kv(&drop),
                divergent: Vec::new(),
                base: cookie_base(&put),
                conflicts: 0,
                held: 0,
                skipped_drm: 0,
            };
            self.write_carry(s, cs, st, vec![], still)
        }

        fn write_carry(
            &self,
            s: &str,
            cookies: Merged<PageCookie>,
            storage: St,
            present: Cookies,
            still: Still,
        ) -> Fut<Carry> {
            let claim = claim_write(&self.profile, clear_epoch(&self.profile)).unwrap();
            let plan = CarryWrite {
                webkit_restore: None,
                chromium_deletions: None,
                binding: self.binding(None),
                site: s.into(),
                to: Chromium,
                data_dir: None,
                put: cookies.put.iter().map(|(_, c)| c.clone()).collect(),
                drop: cookies.drop.iter().map(|(_, c)| c.clone()).collect(),
                storage,
                page: Some(self.page),
                cookie_base: Base::new(),
                webkit_expiries: BTreeMap::new(),
                cookies,
                storage_merges: vec![],
                conflicts: 0,
                moved_page_values: 0,
                skipped_drm: 0,
                writing: true,
                present,
                still,
                write: CarryMutation::new(&self.profile, vec![s.into()], vec![]),
            };
            Arc::clone(&self.app).write_carry(plan, claim).boxed_local()
        }
    }

    fn pending<F: Future + Unpin>(f: &mut F) -> bool {
        f.now_or_never().is_none()
    }

    fn on_read(f: WebKitReadFixture) {
        WEBKIT_READ_FIXTURE.with(|cell| cell.replace(Some(f)));
    }

    fn read_ok(read: WebKitRead) {
        on_read(Box::new(move |done, _| {
            done();
            future::ready(Some(read)).boxed_local()
        }));
    }

    fn set_none_read() {
        on_read(Box::new(|_, _| future::ready(None).boxed_local()));
    }

    fn hold_read(read: WebKitRead) -> oneshot::Sender<()> {
        let (tx, rx) = oneshot::channel();
        on_read(Box::new(move |done, _| {
            async move {
                rx.await.unwrap();
                done();
                Some(read)
            }
            .boxed_local()
        }));
        tx
    }

    fn storage_read(entries: &[(&str, &[(&str, &str)])]) -> WebKitRead {
        let map = |xs: &[(&str, &str)]| xs.iter().map(|&(k, v)| (k.into(), v.into())).collect();
        let storage = entries
            .iter()
            .map(|&(o, xs)| (o.into(), Some(map(xs))))
            .collect();
        WebKitRead {
            storage,
            ..Default::default()
        }
    }

    fn mock_webkit_write(
        want: Option<&'static str>,
        wait: Option<oneshot::Receiver<()>>,
    ) -> Rc<Cell<usize>> {
        let hits = Rc::new(Cell::new(0));
        let h = hits.clone();
        let cb: WebKitWriteFixture = Box::new(move |cookies, _, _, submitted| {
            assert_eq!(cookies.len(), 1);
            if let Some(v) = want {
                assert_eq!(cookies[0].value, v);
            }
            async move {
                h.set(h.get() + 1);
                if let Some(rx) = wait {
                    rx.await.ok()?;
                }
                submitted();
                Some(WebKitWritten {
                    cookies: 1,
                    ..Default::default()
                })
            }
            .boxed_local()
        });
        WEBKIT_WRITE_FIXTURE.with(|cell| cell.replace(Some(cb)));
        hits
    }

    fn signed_in(name: &str, value: &str, ss: Option<&str>, secure: bool) -> PageCookie {
        PageCookie {
            name: name.into(),
            value: value.into(),
            domain: "app.test".into(),
            path: "/".into(),
            expires: now_ms() / 1000.0 + 30.0 * 86_400.0,
            secure,
            same_site: ss.map(str::to_owned),
            ..Default::default()
        }
    }

    fn domain_cookie(d: &str, n: &str, v: &str) -> PageCookie {
        let mut c = signed_in(n, v, None, true);
        c.domain = d.into();
        c
    }

    fn login_cookie(name: &str, value: &str) -> PageCookie {
        signed_in(name, value, None, true)
    }

    fn cookie(name: &str, value: &str) -> PageCookie {
        PageCookie {
            name: name.into(),
            value: value.into(),
            domain: ".a.com".into(),
            path: "/".into(),
            session: true,
            ..Default::default()
        }
    }

    fn test_cookie_read(d: &str) -> WebKitRead {
        WebKitRead {
            cookies: vec![domain_cookie(d, "login", "fake-session")],
            ..Default::default()
        }
    }

    fn cookie_base(cs: &[PageCookie]) -> Base {
        cs.iter()
            .map(|c| (cookie_key(c), cookie_fingerprint(c)))
            .collect()
    }

    fn two_site_origins(site: &str) -> (String, String) {
        let (a, b) = (format!("https://a.{site}"), format!("https://b.{site}"));
        remember_domain(&host_of_origin(&a), site);
        remember_domain(&host_of_origin(&b), site);
        (a, b)
    }

    fn storage_map(origins: &[&str]) -> St {
        let ch = StorageChange {
            set: vec![("k".into(), "v".into())],
            remove: vec![],
            remove_if: vec![],
        };
        origins.iter().map(|&o| (o.into(), ch.clone())).collect()
    }

    #[test]
    fn clearing_site_data_fences_carries_and_reports_active_write_timeout() {
        let p = "clear-coordination";
        with_ledger(None, |l| {
            let e = l.entry(p.into()).or_default();
            e.cookies.insert("a.com|/|sid".into(), "f|1".into())
        });
        let before = clear_epoch(p);
        let running = claim_write(p, before).unwrap();
        let mut settled = begin_site_data_clear(p);
        assert!(pending(&mut settled));
        assert!(claim_write(p, before).is_none() && claim_write(p, clear_epoch(p)).is_none());
        drop(running);
        block_on(settled);
        end_site_data_clear(None, p, true, false);
        assert!(claim_write(p, before).is_none() && with_ledger(None, |l| l[p].cookies.is_empty()));
        let after = clear_epoch(p);
        assert!(after > before && claim_write(p, after).is_some() && writes_in_flight(p) == 0);

        let p = "clear-still-writing";
        let epoch = clear_epoch(p);
        let running = claim_write(p, epoch).unwrap();
        let began = Instant::now();
        assert!(!block_on(begin_site_data_clear(p)));
        assert!(began.elapsed() >= CLEAR_WAIT && !write_allowed(p, epoch));
        drop(running);
        end_site_data_clear(None, p, false, false);
        assert!(!write_allowed(p, epoch) && write_allowed(p, clear_epoch(p)));
        assert!(block_on(begin_site_data_clear(p)));
        end_site_data_clear(None, p, false, false);
    }

    #[test]
    fn webkit_cookies_reach_chromium_only_through_the_secret_call() {
        let h = Harness::new("secret-cookies");
        h.mock.set_service_handler("ac_cookies_import", |_, args| {
            let sent = args["cookies"].as_array().map_or(0, Vec::len) as u64;
            Ok(json!({ "imported": sent, "replaced": 0 }))
        });
        let cs = vec![cookie("sid", "hunter2-cookie")];
        assert_eq!(
            block_on(h.app.export_webkit_cookies(&h.profile, cs, None)),
            1
        );
        let calls = h.mock.calls();
        let is_imp = |c: &&MockCall| matches!(c, MockCall::Service { name, .. } if name == "ac_cookies_import");
        let imports: Vec<&MockCall> = calls.iter().filter(is_imp).collect();
        assert_eq!(imports.len(), 1);
        assert!(matches!(imports[0], MockCall::Service { args, .. } if args == &json!("<secret>")));
        assert!(!format!("{calls:?}").contains("hunter2-cookie"));
        let svc = ardia_engine::ServiceName::new("ac_cookies_import").unwrap();
        assert!(svc.is_secret());
    }

    #[test]
    fn cookies_webkit_hands_back_count_same_site_kept_and_stopped_by_clear() {
        let guard = TelemetryGuard::new(true);
        let h = Harness::new("same-site-kept-export");
        let resp = json!({ "imported": 1, "replaced": 2, "sameSiteKept": 3 });
        h.mock_svc("ac_cookies_import", resp);
        let cs = vec![cookie("a", "1"), cookie("b", "2"), cookie("c", "3")];
        assert_eq!(
            block_on(h.app.export_webkit_cookies(&h.profile, cs, None)),
            3
        );
        let c = guard.take();
        assert_eq!(c["webkit_cookies_replaced"], 2);
        assert_eq!(c["webkit_cookies_same_site_kept"], 2);
        drop(guard);

        let _started = crate::telemetry::test_client::start_isolated(true);
        let h = Harness::new("cookie-import-stopped");
        let resp = json!({ "imported": 0, "replaced": 0, "sameSiteKept": 0, "stoppedByClear": 2 });
        h.mock_svc("ac_cookies_import", resp);
        let take = || ardia_telemetry::counts::take(consent_now().as_ref());
        let _ = take();
        let fut =
            h.app
                .export_webkit_cookies(&h.profile, vec![cookie("a", "1"), cookie("b", "2")], None);
        let got = block_on(ardia_telemetry::counts::counting_in(consent_now(), fut));
        assert_eq!(
            (
                got,
                take()["site_data_writes_stopped_by_engine_clear"].as_u64()
            ),
            (0, Some(2))
        );
    }

    #[test]
    fn a_clear_begun_with_sharing_off_never_counts_its_wait_after_sharing_turns_on() {
        let guard = TelemetryGuard::new(false);
        let p = "clear-consent";
        let running = claim_write(p, clear_epoch(p)).unwrap();
        let waiting = begin_site_data_clear(p);
        guard.set_sharing(true);
        assert!(consent_now().is_some() && !block_on(waiting));
        let fields = guard.take();
        drop(running);
        end_site_data_clear(None, p, false, false);
        let got = fields
            .get("site_data_clear_wait_timeouts")
            .and_then(Value::as_u64);
        assert_eq!(got, Some(0));
    }

    #[test]
    fn chromium_navigation_does_not_carry_unrelated_site_after_netflix_webkit_visit() {
        let site = "unrelated.test";
        let (h, origin) = Harness::site(site);
        assert_eq!(h.mode(), EngineMode::Automatic);
        h.touch_webkit("netflix.com", Some("https://www.netflix.com"));
        remember_domain(site, site);
        h.app
            .note_chromium_address(&h.tab, &format!("{origin}/next"));
        assert!(!scheduled(&h.profile, site, Webkit));
        h.touch_webkit(site, Some(&origin));
        h.app
            .note_chromium_address(&h.tab, &format!("{origin}/back"));
        assert!(scheduled(&h.profile, site, Webkit));
    }

    #[test]
    fn note_webkit_page_settled_with_needs_restore_does_not_schedule_chromium_carry() {
        let site = "settle-restore.test";
        let (h, origin) = Harness::site(site);
        remember_domain(site, site);
        h.commit(&h.tab, &origin);
        h.app
            .note_webkit_page_settled(&h.tab, &origin, &origin, false);
        assert!(scheduled(&h.profile, site, Webkit));
        assert!(!scheduled(&h.profile, site, Chromium));
        assert!(webkit_time_recorded(None, &h.profile, site));
    }

    #[test]
    fn cookie_only_fallback_dates_only_the_settled_webkit_site() {
        let _scope = ardia_state::control_scope::ControlScope::isolated();
        let host = "www.settle-fallback.test";
        let subdomain = "auth.settle-fallback.test";
        let site = "settle-fallback.test";
        let hop = "redirect-fallback.test";
        let origin = format!("https://{host}");
        let h = Harness::at("settle-fallback", &origin);
        h.mock_svc("ac_registrable_domains", json!({ "domains": [site] }));
        h.app
            .note_webkit_page_settled(&h.tab, &origin, &origin, false);
        let recorded = h.poll_until("settled WebKit visit", || {
            h.ledger(|p| p.sites.get(site)?.at.webkit)
        });
        assert!(recorded > 0.0);
        assert!(!knows_host(subdomain));
        h.ledger(|p| {
            let entry = p.sites.get_mut(site).unwrap();
            assert!(entry.origins.contains(&origin));
            entry.hops.push(hop.into());
        });
        h.app.bridge.lock().tabs.clear();
        assert!(h.app.live_chromium_pages(&h.profile).is_empty());
        let mut read = test_cookie_read(host);
        read.cookies
            .push(domain_cookie(subdomain, "session", "fresh"));
        read.cookies.push(domain_cookie(hop, "theme", "blue"));
        read_ok(read);
        h.mock
            .set_service_handler("ac_cookies_import", move |_, args| {
                assert_eq!(args["replaceOlder"], true);
                let cookies = args["cookies"].as_array().unwrap();
                assert_eq!(cookies.len(), 3);
                let find = |domain| cookies.iter().find(|c| c["domain"] == domain).unwrap();
                assert!(find(hop).get("created").is_none());
                assert_eq!(find(host)["created"].as_f64(), Some(recorded));
                assert_eq!(find(subdomain)["created"].as_f64(), Some(recorded));
                Ok(json!({ "replaced": 2 }))
            });
        let mut carry = h.carry(site, Chromium, Some(origin));
        let result = h.poll_until("fallback carry", || (&mut carry).now_or_never());
        assert_eq!(result.cookies, 2);
        assert_eq!(h.devtools_calls("Network.getAllCookies"), 0);
    }

    #[test]
    fn sync_carry_to_chromium_skips_sites_without_webkit_record_including_cookie_only_fallback() {
        for (site, readable) in [("skip-readable.test", true), ("skip-fallback.test", false)] {
            let (h, origin) = Harness::site(site);
            if readable {
                h.allow_empty_cookies();
            } else {
                h.mock_svc("ac_cookies_import", json!({"imported": 1}));
            }
            read_ok(test_cookie_read(site));
            let result = block_on(h.carry_bg(site, Chromium, origin.clone()));
            assert_eq!(result, Carry::default());
            assert_eq!(h.devtools_calls("Network.getAllCookies"), 0);
            assert_eq!(h.svc_calls("ac_cookies_import"), 0);
            h.touch_webkit(site, Some(&origin));
            assert_eq!(block_on(h.carry_bg(site, Chromium, origin)).cookies, 1);
        }
    }

    #[test]
    fn webkit_write_does_not_bounce_back_to_chromium_via_cookie_observer() {
        let site = "self-write.test";
        let (h, origin) = Harness::site(site);
        remember_domain(site, site);
        remember_domain("other-writer.test", "other-writer.test");
        h.touch_webkit("other-writer.test", None);
        let login = domain_cookie(site, "login", "fixture");
        h.touch_webkit(site, Some(&origin));
        h.restore(&h.tab, &origin);
        h.app.hold_cookie_observation(&h.profile, false)(from_ref(&login));
        h.set_cookies(vec![]);
        h.ledger(|p| p.cookies = cookie_base(from_ref(&login)));
        read_ok(WebKitRead {
            cookies: vec![login.clone()],
            ..Default::default()
        });
        let app = h.app.clone();
        let profile = h.profile.clone();
        WEBKIT_WRITE_FIXTURE.with(|cell| {
            cell.replace(Some(Box::new(move |_, _, _, submitted| {
                submitted();
                app.hold_cookie_observation(&profile, true)(&[domain_cookie(
                    "other-writer.test",
                    "pref",
                    "en",
                )]);
                future::ready(Some(WebKitWritten {
                    removed: 1,
                    ..Default::default()
                }))
                .boxed_local()
            })))
        });
        assert_eq!(block_on(h.carry(site, Webkit, Some(origin))).removed, 1);
        let grants = h.app.webkit_origins_with_checked_data(&h.profile);
        assert!(
            h.app
                .observed_cookie_deletions(
                    &h.profile,
                    clear_epoch(&h.profile),
                    &cookie_base(&[login]),
                    &grants
                )
                .is_empty()
        );
        assert!(!scheduled(&h.profile, site, Chromium));
        assert!(scheduled(&h.profile, "other-writer.test", Chromium));
    }

    #[test]
    fn unverified_webkit_cookie_drop_does_not_commit_base_or_wipe_chromium() {
        let site = "rejected-cookie.test";
        let (h, origin) = Harness::site(site);
        h.touch_webkit(site, Some(&origin));
        h.commit(&h.tab, &origin);
        let login = domain_cookie(site, "login", "fixture");
        let mut kept = domain_cookie(site, "language", "en");
        h.set_cookies(vec![login, kept.clone()]);
        kept.expires -= 86_400.0;
        let actual = cookie_base(from_ref(&kept));
        let landed = kept.clone();
        read_ok(WebKitRead::default());
        WEBKIT_WRITE_FIXTURE.with(|cell| {
            cell.replace(Some(Box::new(move |put, _, _, submitted| {
                assert_eq!(put.len(), 2);
                submitted();
                future::ready(Some(verified_cookie_writes(
                    &put,
                    &[],
                    &[landed],
                    now_ms() / 1000.0,
                )))
                .boxed_local()
            })))
        });
        assert_eq!(
            block_on(h.carry(site, Webkit, Some(origin.clone()))).cookies,
            1
        );
        assert!(h.grant(&origin).is_none());
        h.ledger(|p| {
            assert_eq!(p.cookies, actual);
            assert!(p.sites[site].carried.get(Webkit).is_none());
        });
        read_ok(WebKitRead {
            cookies: vec![kept],
            ..Default::default()
        });
        block_on(h.carry(site, Chromium, Some(origin)));
        assert_eq!(h.devtools_calls("Network.deleteCookies"), 0);
    }

    #[test]
    fn unchecked_webkit_cannot_replace_a_shared_chromium_login() {
        let h = Harness::new("unchecked-webkit-replacement");
        let login = shared_sign_in_webkit_since_lost(&h);
        h.touch_webkit("app.test", Some("https://app.test"));
        h.accept(&[]);
        block_on(h.carry("app.test", Chromium, None));
        assert_eq!(h.devtools_calls("Network.setCookie"), 0);
        h.ledger(|p| assert_eq!(p.cookies, cookie_base(&[login])));
    }

    #[test]
    fn skipped_webkit_values_do_not_grant_restore_authority() {
        let origin = "https://app.test";
        for shared in [true, false] {
            let h = Harness::new(&format!("divergent-webkit-{shared}"));
            h.commit(&h.tab, origin);
            shared_sign_in_webkit_since_lost(&h);
            if !shared {
                h.ledger(|p| p.cookies.clear());
            }
            let sent = capture_webkit_writes();
            block_on(h.carry("app.test", Webkit, Some(origin.into())));
            assert_eq!(sent.borrow().len(), 1);
            assert!(h.grant(origin).is_none());
        }
    }

    #[test]
    fn expiry_only_difference_preserves_webkit_restore_authority() {
        let (h, origin) = Harness::site("expiry-only.test");
        h.commit(&h.tab, &origin);
        let chromium = domain_cookie("expiry-only.test", "login", "shared");
        let mut webkit = chromium.clone();
        webkit.expires -= 7.0 * 86_400.0;
        h.ledger(|p| p.cookies = cookie_base(from_ref(&chromium)));
        h.set_cookies(vec![chromium]);
        read_ok(WebKitRead {
            cookies: vec![webkit],
            ..Default::default()
        });
        block_on(h.carry("expiry-only.test", Webkit, Some(origin.clone())));
        assert!(h.grant(&origin).is_some());
    }

    #[test]
    fn divergent_restore_revokes_only_the_affected_webkit_grant() {
        let h = Harness::new("divergent-restore");
        let origin = "https://app.test";
        let peer = "https://peer.app.test";
        let second = TabId::new("second");
        h.restore(&TabId::new("peer"), peer);
        let peer_grant = h.grant(peer).unwrap();
        h.commit(&h.tab, origin);
        h.app.bridge.lock().webkit.committed_sites.begin_load(
            Some(&second),
            &h.profile,
            origin,
            Instant::now(),
        );
        h.restore(&h.tab, origin);
        assert!(h.grant(origin).is_some());
        shared_sign_in_webkit_since_lost(&h);
        let _sent = capture_webkit_writes();
        block_on(h.carry("app.test", Webkit, Some(origin.into())));
        assert!(h.grant(origin).is_none());
        h.commit(&second, origin);
        assert!(h.grant(origin).is_none());
        assert_eq!(h.grant(peer), Some(peer_grant));
    }

    #[test]
    fn revoked_restore_invalidates_stale_observations_until_rechecked() {
        let h = Harness::new("revoked-restore-revision");
        let origin = "https://app.test";
        h.commit(&h.tab, origin);
        let stale_revision = h.app.webkit_restore_revision(&h.profile);
        h.app.revoke_webkit_restore(&h.profile, origin);
        h.app
            .note_webkit_restored(&h.profile, vec![origin.into()], stale_revision);
        assert!(h.grant(origin).is_none());
        let fresh_revision = h.app.webkit_restore_revision(&h.profile);
        assert!(fresh_revision > stale_revision);
        h.app
            .note_webkit_restored(&h.profile, vec![origin.into()], fresh_revision);
        assert!(h.grant(origin).is_some());
    }

    #[test]
    fn later_webkit_expiry_clamp_survives_a_carry_and_ledger_reload() {
        let (h, origin) = Harness::site("later-clamp.test");
        h.touch_webkit("later-clamp.test", Some(&origin));
        h.restore(&h.tab, &origin);
        let now = now_ms() / 1000.0;
        let mut chromium = domain_cookie("later-clamp.test", "login", "shared");
        chromium.expires = now + 400.0 * 86_400.0;
        let mut webkit = chromium.clone();
        webkit.expires = now + 7.0 * 86_400.0;
        let base = cookie_base(from_ref(&chromium));
        h.ledger(|p| p.cookies = base.clone());
        h.set_cookies(vec![chromium.clone()]);
        read_ok(WebKitRead {
            cookies: vec![webkit],
            ..Default::default()
        });
        block_on(h.carry("later-clamp.test", Chromium, Some(origin)));
        assert_eq!(h.devtools_calls("Network.setCookie"), 0);
        let saved = h.ledger(|p| ledger_json(&Ledger::from([(h.profile.clone(), p.clone())])));
        let restored = read_ledger(&saved);
        let profile = &restored[&h.profile];
        assert_eq!(profile.cookies, base);
        let (saved_base, mut expiries) = profile.scoped_base(&["later-clamp.test".into()], &[]);
        for (day, expect_drop) in [(6.0, true), (8.0, false)] {
            let merged = merge_site_cookies(
                &[],
                from_ref(&chromium),
                &saved_base,
                &mut expiries,
                now + day * 86_400.0,
                SourceWins::default(),
                Chromium,
                |_| true,
            );
            assert_eq!(merged.drop.len(), usize::from(expect_drop));
        }
    }

    #[test]
    fn webkit_absence_cannot_delete_a_rotated_chromium_login() {
        let login = cookie("login", "rotated");
        let base = cookie_base(&[cookie("login", "shared")]);
        let merged = merge_site_cookies(
            &[],
            &[login],
            &base,
            &mut BTreeMap::new(),
            1.0,
            SourceWins::when_one_side_missing(true),
            Chromium,
            |_| true,
        );
        assert!(merged.drop.is_empty());
        assert_eq!(merged.base, base);
    }

    #[test]
    fn expired_webkit_copy_cannot_delete_a_live_chromium_login() {
        let mut chromium = login_cookie("login", "shared");
        chromium.expires = 400.0 * 86_400.0;
        let mut webkit = chromium.clone();
        webkit.expires = 7.0 * 86_400.0;
        for expires in [chromium.expires, webkit.expires + 30.0] {
            chromium.expires = expires;
            let base = verified_cookie_writes(from_ref(&chromium), &[], from_ref(&webkit), 1.0)
                .landed_cookies
                .unwrap();
            let merged = merge_site_cookies(
                from_ref(&webkit),
                from_ref(&chromium),
                &base,
                &mut BTreeMap::new(),
                webkit.expires,
                SourceWins::when_one_side_missing(true),
                Chromium,
                |_| true,
            );
            assert!(merged.drop.is_empty());
            assert_eq!(merged.base, base);
        }
    }

    #[test]
    fn skipped_webkit_expiry_clamp_preserves_the_shared_base() {
        let chromium = login_cookie("login", "shared");
        let base = cookie_base(from_ref(&chromium));
        let mut webkit = chromium.clone();
        webkit.expires -= 86_400.0;
        let merged = merge_site_cookies(
            &[webkit],
            &[chromium],
            &base,
            &mut BTreeMap::new(),
            1.0,
            SourceWins::default(),
            Chromium,
            |_| true,
        );
        assert!(merged.put.is_empty());
        assert_eq!(merged.base, base);
    }

    #[test]
    fn webkit_replacements_require_the_same_grant_at_write_time() {
        let h = Harness::new("webkit-replacement-revoked");
        let origin = "https://app.test";
        let login = shared_sign_in_webkit_since_lost(&h);
        h.touch_webkit("app.test", Some(origin));
        h.restore(&h.tab, origin);
        h.accept(&[]);
        let fg = h.attach_fg();
        let mut carry = h.carry("app.test", Chromium, None);
        assert!(pending(&mut carry));
        let writer = fg.borrow_mut().pop().unwrap();
        h.app.leave_webkit_site(&h.tab);
        h.restore(&h.tab, origin);
        block_on(writer);
        block_on(carry);
        assert_eq!(h.devtools_calls("Network.setCookie"), 0);
        h.ledger(|p| assert_eq!(p.cookies, cookie_base(&[login])));
    }

    #[test]
    fn webkit_expiry_clamp_same_value_does_not_overwrite_chromium_cookie() {
        let mut chromium = login_cookie("login", "fixture");
        chromium.expires = 2_000_000_000.0;
        let base = cookie_base(from_ref(&chromium));
        let mut webkit = chromium.clone();
        for (expiry, session, expected) in [
            (1_900_000_000.0, false, 0),
            (-1.0, true, 0),
            (2_100_000_000.0, false, 1),
        ] {
            webkit.expires = expiry;
            webkit.session = session;
            let merged = merge_site_cookies(
                from_ref(&webkit),
                from_ref(&chromium),
                &base,
                &mut BTreeMap::new(),
                1_800_000_000.0,
                SourceWins::default(),
                Chromium,
                |_| true,
            );
            assert_eq!(merged.put.len(), expected);
        }
    }

    #[test]
    fn site_data_carry_honors_cookie_completion_and_observed_logout() {
        let cases: [(&str, &[&str]); 7] = [
            ("before-redirect", &["login"]),
            ("during-obs", &["login"]),
            ("shared-logout", &["login"]),
            ("after-depart", &[]),
            ("during-storage", &["login", "remember"]),
            ("during-cookies", &[]),
            ("returned", &[]),
        ];
        for (case, deleted) in cases {
            let h = Harness::new(&format!("carry-boundary-{case}"));
            let (tab, out) = (TabId::new("observed-webkit"), "https://signed-out.test");
            let shared = case == "shared-logout";
            let origin = if shared {
                "https://first.app.test"
            } else {
                "https://app.test"
            };
            let dom = if shared { ".app.test" } else { "app.test" };
            let baseline = [
                domain_cookie(dom, "login", "fake-session"),
                login_cookie("remember", "fake-preference"),
            ];
            h.ledger(|e| e.cookies.extend(cookie_base(&baseline)));
            h.touch_webkit("app.test", Some(origin));
            h.set_cookies(baseline.to_vec());
            h.mock
                .set_devtools_handler("Network.deleteCookies", |_, _| Ok(json!({})));
            h.restore(&tab, origin);
            if !matches!(case, "during-storage" | "during-cookies" | "returned") {
                h.app.hold_cookie_observation(&h.profile, false)(&baseline);
                if case == "after-depart" {
                    h.app.leave_webkit_site(&tab);
                }
                let observed = h.app.hold_cookie_observation(&h.profile, false);
                if case == "during-obs" {
                    h.commit(&tab, out);
                }
                if shared {
                    h.app.leave_webkit_site(&tab);
                    let (tab2, o2) = (TabId::new("second-origin"), "https://second.app.test");
                    h.restore(&tab2, o2);
                    h.app.queue_cookie_observation(h.profile.clone(), true);
                    h.commit(&tab2, out);
                    observed(&baseline[1..]);
                    h.commit(&tab, origin);
                    assert!(h.grant(origin).is_none() && h.grant(o2).is_some());
                } else {
                    observed(&baseline[1..]);
                }
                if case == "before-redirect" {
                    h.commit(&tab, out);
                }
            }

            let (resume, suspended) = oneshot::channel();
            let at = Rc::new(Cell::new(None));
            let reached = at.clone();
            let ds = case == "during-storage";
            let phase = if ds { "storage" } else { "cookies" };
            on_read(Box::new(move |done, _| {
                async move {
                    if ds {
                        done();
                        reached.set(Some(phase));
                        suspended.await.unwrap();
                    } else {
                        reached.set(Some(phase));
                        suspended.await.unwrap();
                        done();
                    }
                    Some(WebKitRead::default())
                }
                .boxed_local()
            }));
            let mut carry = h.carry("app.test", Chromium, None);
            assert!(pending(&mut carry) && at.get() == Some(phase), "{case}");
            match case {
                "during-storage" | "during-cookies" => h.app.leave_webkit_site(&tab),
                "returned" => {
                    h.commit(&tab, "https://app.test:8443");
                    h.restore(&tab, origin);
                }
                _ => {}
            }
            resume.send(()).unwrap();
            block_on(carry);
            let mut removed = vec![];
            for c in h.mock.calls() {
                if let MockCall::DevTools(_, m, Some(p)) = c
                    && m == "Network.deleteCookies"
                    && let Some(n) = p["name"].as_str()
                {
                    removed.push(n.to_owned());
                }
            }
            removed.sort();
            assert_eq!(removed, deleted, "{case}");
        }
    }

    #[test]
    fn site_data_carry_rechecks_deletion_grants_in_the_foreground_writer() {
        for revoke in [false, true] {
            let h = Harness::new(&format!("carry-writer-revoke-{revoke}"));
            let (tab, origin) = (TabId::new("writer-origin"), "https://app.test");
            let login = login_cookie("login", "fake-session");
            let (key, fp) = (cookie_key(&login), cookie_fingerprint(&login));
            let before = Base::from([("login".into(), storage_fingerprint("fake-storage"))]);
            h.ledger(|e| e.cookies.insert(key.clone(), fp.clone()));
            h.touch_webkit("app.test", Some(origin));
            h.seed_fp(origin, "login", "fake-storage");
            h.set_cookies(vec![login]);
            h.mock_ls_login();
            h.mock
                .set_devtools_handler("Network.deleteCookies", |_, _| Ok(json!({})));
            h.mock_svc("ac_local_storage_write", json!({ "written": 1 }));

            h.restore(&tab, origin);
            read_ok(storage_read(&[(origin, &[])]));
            let fg = h.attach_fg();
            let prev = fg.borrow().len();
            let mut carry = h.carry("app.test", Chromium, None);
            assert!(pending(&mut carry) && writes_in_flight(&h.profile) == 1);
            assert_eq!(fg.borrow().len(), prev + 1);
            let writer = fg.borrow_mut().pop().unwrap();
            let del = || h.devtools_calls("Network.deleteCookies");
            let ls = || h.svc_calls("ac_local_storage_write");
            assert_eq!((del(), ls()), (0, 0));
            if revoke {
                h.app.leave_webkit_site(&tab);
                h.commit(&tab, origin);
                assert!(h.grant(origin).is_none());
            }
            block_on(writer);
            let result = block_on(carry);
            let exp = usize::from(!revoke);
            assert_eq!((del(), ls(), result.removed), (exp, exp, exp as u64));
            h.ledger(|e| {
                assert_eq!(e.cookies.get(&key), revoke.then_some(&fp));
                let want = if revoke { before.clone() } else { Base::new() };
                assert_eq!(e.storage[origin], want);
            });
        }
    }

    #[test]
    fn site_data_carry_serializes_a_same_origin_preflight_with_chromium_deletes() {
        let h = Harness::new("carry-storage-preflight");
        let (origin, tab) = ("https://app.test", TabId::new("storage-delete-visit"));
        let b = h.binding(None);
        h.seed_fp(origin, "login", "fake-storage");
        h.touch_webkit("app.test", Some(origin));
        h.set_cookies(vec![]);
        h.mock_ls_login();
        h.mock
            .set_service_handler("ac_local_storage_write", move |_, d| {
                assert_eq!(d["origin"], origin);
                assert_eq!(d["remove"], json!(["login"]));
                Ok(json!({ "written": 1 }))
            });
        h.mock.gate().hold_services(&["ac_local_storage_write"]);
        h.restore(&tab, origin);
        let grant = h.grant(origin).unwrap();
        read_ok(storage_read(&[(origin, &[])]));

        let fg = h.attach_fg();
        let mut carry = h.carry("app.test", Chromium, None);
        assert!(pending(&mut carry));
        let mut writer = fg.borrow_mut().pop().unwrap();
        assert!(pending(&mut writer));
        let deletion = h.take_held("Chromium deletion batch");

        h.app.leave_webkit_site(&tab);
        let exp = Instant::now() + Duration::from_secs(60);
        let mut preflight = h.preflight(&b, origin, exp);
        assert!(pending(&mut preflight) && h.grant(origin) == Some(grant));
        let other = h.preflight(&b, "https://unrelated.test", exp);
        assert_eq!(other.now_or_never(), Some(true));
        assert!(h.mock.gate().release(deletion));
        block_on(writer);
        assert_eq!(block_on(carry).storage, 1);
        assert!(preflight.now_or_never() == Some(true) && h.grant(origin).is_none());
    }

    #[test]
    fn site_data_carry_releases_a_timed_out_gate_without_revoking_an_active_batch() {
        let h = Harness::new("carry-gate-deadline");
        let (origin, tab) = ("https://app.test", TabId::new("gate-deadline-visit"));
        h.restore(&tab, origin);
        let grant = h.grant(origin).unwrap();
        h.app.leave_webkit_site(&tab);

        let deletion = block_on(enter_storage_write_lane(&h.profile, origin));
        let b = h.binding(None);
        let (expire, timeout) = oneshot::channel::<()>();
        let released = Rc::new(Cell::new(0));
        let r = released.clone();
        let t = timeout.map(|_| ()).boxed_local();
        let mut gate = h.gate(origin, t, move || r.set(r.get() + 1));
        assert!(pending(&mut gate) && released.get() == 0);
        expire.send(()).unwrap();
        assert_eq!(gate.now_or_never(), Some(()));
        assert_eq!((released.get(), h.grant(origin)), (1, Some(grant)));
        drop(deletion);
        let now = Instant::now();
        assert_eq!(h.preflight(&b, origin, now).now_or_never(), Some(false));
        assert_eq!(h.grant(origin), Some(grant));
        let lane = enter_storage_write_lane(&h.profile, origin);
        assert!(lane.now_or_never().is_some());
    }

    #[test]
    fn site_data_carry_bulk_switch_handles_tab_and_unsaved_check_changes() {
        let set_webkit = |h: &Harness, ask: bool| {
            let mut p = SettingsPatch::new().set("engineMode", "webkit");
            if !ask {
                p = p.set("engineSwitchAsksAboutUnsavedWork", false);
            }
            h.quiet(Action::UpdateSettings {
                patch: p,
                from_sync: false,
            });
        };
        let mock_import_one = |h: &Harness| {
            h.mock.set_service_handler("ac_cookies_import", |_, d| {
                assert_eq!(d["cookies"].as_array().unwrap().len(), 1);
                Ok(json!({ "imported": 1 }))
            });
        };
        let hold_check = |h: &Harness| {
            set_webkit(h, true);
            h.mock.set_evaluator(|_, _| Ok(Some(Value::Bool(false))));
            h.mock.gate().hold(
                |k| matches!(k, HeldKind::Evaluate { code, .. } if code.contains("defaultValue")),
            );
            h.app.change_engine_mode(EngineMode::Automatic);
            h.take_held("unsaved-work check")
        };
        let set_url = |h: &Harness, url: String| {
            let update = PageUpdate {
                url: Some(url),
                ..Default::default()
            };
            h.quiet(Action::UpdatePage {
                tab: h.tab.clone(),
                update,
            });
        };

        let host = "bulk-switch-survivor.test";
        let (h, origin) = Harness::site(host);
        h.new_tab(None, &format!("{origin}/second"));
        set_webkit(&h, false);
        let [first, survivor] = h.app.store().read(|s| {
            let mut ids = vec![];
            for t in s.tabs.values() {
                if t.profile_id.as_str() == h.profile
                    && web_origin(&t.url).as_deref() == Some(origin.as_str())
                {
                    assert_eq!(tab_engine(s, t.id.as_str()), Webkit);
                    ids.push(t.id.clone());
                }
            }
            ids.try_into().unwrap()
        });
        h.hold_domains(host);
        mock_import_one(&h);
        read_ok(test_cookie_read(host));
        h.app.change_engine_mode(EngineMode::Automatic);
        let lookup = h.take_held("site lookup");
        h.close_tab(first);
        h.release_and_poll(lookup);
        WEBKIT_READ_FIXTURE.with(|f| f.borrow_mut().take());
        h.app.store().read(|s| {
            assert_eq!(s.settings.engine_mode, EngineMode::Automatic);
            assert!(s.tabs.contains_key(&survivor) && tab_engine(s, survivor.as_str()) == Chromium);
        });
        assert_eq!(h.svc_calls("ac_cookies_import"), 1);

        let host = "rechecked-document-carry.test";
        let h = Harness::at("rechecked-document-carry", &format!("https://{host}/first"));
        mock_import_one(&h);
        let check = hold_check(&h);
        set_url(&h, format!("https://{host}/second"));
        h.app.note_document(&h.tab, Webkit);
        read_ok(test_cookie_read(host));
        h.mock.gate().stop_holding();
        h.release_and_poll(check);
        assert!(h.mode() == EngineMode::Automatic && h.svc_calls("ac_cookies_import") > 0);

        let host = "bulk-switch-fragment.test";
        let h = Harness::at("bulk-switch-fragment", &format!("https://{host}/home#one"));
        let check = hold_check(&h);
        set_url(&h, format!("https://{host}/home#two"));
        h.hold_domains(host);
        h.release_and_poll(check);
        let lookup = h.take_held("site lookup");
        set_none_read();
        h.release_and_poll(lookup);
        assert_eq!(h.mode(), EngineMode::Automatic);
        let exp = format!("https://{host}");
        h.ledger(|e| assert_eq!(e.sites[host].origins, [exp]));

        let host = "bulk-switch-old-site.test";
        let h = Harness::at("bulk-switch-moved", &format!("https://{host}/"));
        let target = h.quiet(mk_profile("Bulk switch dest")).profile.unwrap();
        let check = hold_check(&h);
        h.move_tab(&h.tab, target.clone());
        let new_host = "bulk-switch-new-site.test";
        let new_url = format!("https://{new_host}/");
        remember_domain(new_host, new_host);
        set_url(&h, new_url.clone());
        assert_eq!(h.tab_profile(&h.tab), target);
        assert_eq!(h.app.store().read(|s| s.tabs[&h.tab].url.clone()), new_url);
        h.hold_domains(host);
        read_ok(WebKitRead::default());
        h.release_and_poll(check);
        assert!(h.mock.gate().held().is_empty() && h.mode() == EngineMode::Automatic);
        with_ledger(None, |l| {
            assert!(l[target.as_str()].sites.contains_key(new_host));
            for k in [&h.profile, target.as_str()] {
                assert!(!l.get(k).is_some_and(|e| e.sites.contains_key(host)));
            }
        });
    }

    #[test]
    fn site_data_carry_navigation_finishes_while_background_read_is_pending() {
        let site = "foreground-carry.test";
        let (bg_origin, origin) = two_site_origins(site);
        let h = Harness::at("foreground-carry", &origin);
        h.touch_webkit(site, None);
        let host = host_of_origin(&origin);
        h.set_cookies(vec![domain_cookie(&host, "login", "chromium-session")]);
        let finish_read = hold_read(WebKitRead::default());
        let mut bg = h.carry_bg(site, Chromium, bg_origin);
        assert!(pending(&mut bg));

        read_ok(WebKitRead::default());
        let written = mock_webkit_write(Some("chromium-session"), None);
        let (expire, timeout) = oneshot::channel::<()>();
        let mut gate = h.gate(&origin, timeout.map(|_| ()).boxed_local(), || {});
        let done = !pending(&mut gate);
        if !done {
            expire.send(()).unwrap();
            assert_eq!(gate.now_or_never(), Some(()));
        }
        assert_eq!((done, written.get()), (true, 1));
        assert!(pending(&mut bg));
        drop(bg);
        assert!(finish_read.send(()).is_err());
    }

    #[test]
    fn site_data_carry_identical_joiner_survives_starting_waiters_deadline() {
        let site = "queued-identical-carry.test";
        let (h, origin) = Harness::site(site);
        let second = h.new_tab(None, &origin);
        h.allow_empty_cookies();
        read_ok(test_cookie_read(site));
        let active = enter_commit_lane(&h.profile, site).now_or_never().unwrap();
        let short = h.carry_tab(&h.tab, &origin, Chromium);
        let (expire, deadline) = oneshot::channel::<()>();
        let mut starter = Box::pin(async move {
            let (short, deadline) = (short.fuse(), deadline.fuse());
            futures::pin_mut!(short, deadline);
            futures::select_biased! { _ = deadline => None, count = short => Some(count) }
        });
        let mut joiner = h.carry_tab(&second, &origin, Chromium);
        assert!(pending(&mut starter) && pending(&mut joiner));
        expire.send(()).unwrap();
        assert_eq!(starter.now_or_never(), Some(None));
        drop(active);
        assert_eq!(joiner.now_or_never(), Some(1));
        assert!(h.sent_same_sites().contains_key("login"));
    }

    #[test]
    fn site_data_carry_retired_writer_still_advances_shared_commit_log() {
        let site = "retired-shared-writer.test";
        let (h, origin) = Harness::site(site);
        let (original, survivor) = h.share_profile("Surviving store owner");
        let survivor_binding = h.binding(Some(survivor));
        h.allow_empty_cookies();
        h.hold_devtools(&["Network.setCookie"]);

        let seen = commit_count(&h.profile);
        read_ok(test_cookie_read(site));
        let mut writing = h.carry_tab(&h.tab, &origin, Chromium);
        assert!(pending(&mut writing));
        let write = h.take_held("Network.setCookie");
        let mut waiting = enter_commit_lane(&h.profile, site);
        assert!(pending(&mut waiting));
        h.act(Action::DeleteProfile { profile: original });
        assert!(survivor_binding.store_is_current(&h.app));

        h.release_and_poll(write);
        assert!(waiting.now_or_never().is_some());
        assert!(committed_since(&h.profile, seen, &[site.into()], &[origin]));
    }

    #[test]
    fn site_data_carry_expired_background_writer_fences_overlapping_carries() {
        let site = "expiring-background-write.test";
        let other = "ready-foreground-write.test";
        let (origin, other_origin) = (format!("https://{site}"), format!("https://{other}"));
        let h = Harness::at("expiring-background-write", &other_origin);
        h.touch_webkit(site, None);
        let elapsed = h.install_clock();

        let session = Arc::new(Mutex::new("A".to_owned()));
        let reads = Arc::new(Mutex::new(vec![]));
        let (rs, rv, ro) = (session.clone(), reads.clone(), origin.clone());
        h.mock
            .set_service_handler("ac_local_storage_read", move |_, a| {
                if a["origin"] != ro {
                    return Ok(json!({ "items": [] }));
                }
                let v = rs.lock().clone();
                rv.lock().push(v.clone());
                Ok(json!({ "items": [["session", v]] }))
            });
        let (ws, wo) = (session.clone(), origin.clone());
        h.mock
            .set_service_handler("ac_local_storage_write", move |_, a| {
                assert_eq!(a["origin"], wo);
                let v = a["set"][0][1].as_str().unwrap();
                if v == "C" {
                    *ws.lock() = v.to_owned();
                } else {
                    assert_eq!(v, "B");
                }
                Ok(json!({ "written": 1 }))
            });
        h.set_cookies(vec![domain_cookie(other, "login", "chromium-session")]);
        h.seed_fp(&origin, "session", "A");

        let gate = h.mock.gate();
        gate.hold_services(&["ac_local_storage_write"]);
        read_ok(storage_read(&[(&origin, &[("session", "B")])]));
        let mut bg = h.carry_bg(site, Chromium, origin.clone());
        assert!(pending(&mut bg));
        let late = h.take_held("held background write");
        gate.stop_holding();
        elapsed.store(CARRY_DEADLINE.as_millis() as u64, Ordering::Relaxed);
        h.app.poll_parked();
        assert_eq!(bg.now_or_never(), Some(Carry::default()));

        read_ok(WebKitRead::default());
        let wrote = mock_webkit_write(None, None);
        let other_gate = h.gate(&other_origin, future::pending().boxed_local(), || {});
        assert_eq!((other_gate.now_or_never(), wrote.get()), (Some(()), 1));

        let c_read = || storage_read(&[(&origin, &[("session", "C")])]);
        read_ok(c_read());
        let mut overlapping = h.carry(site, Chromium, Some(origin.clone()));
        let before_reply = (&mut overlapping).now_or_never();
        let value_before = session.lock().clone();
        let seen = commit_count(&h.profile);
        if before_reply.is_none() {
            read_ok(c_read());
        }
        *session.lock() = "B".into();
        h.release_and_poll(late);

        let receipt = before_reply.or_else(|| overlapping.now_or_never()).unwrap();
        assert_eq!((value_before.as_str(), session.lock().as_str()), ("A", "C"));
        assert_eq!(receipt.storage, 1);
        assert_eq!(reads.lock().as_slice(), ["A", "A", "B"]);
        let dom = [site.into()];
        assert!(committed_since(&h.profile, seen, &dom, from_ref(&origin)));
        let fp = storage_fingerprint("C");
        h.ledger(|e| assert_eq!(e.storage[&origin]["session"], fp));
    }

    #[test]
    fn site_data_carry_expired_webkit_cookie_read_releases_its_fence() {
        let site = "expiring-webkit-cookie-read.test";
        let (h, origin) = Harness::site(site);
        let elapsed = h.install_clock();
        h.set_cookies(vec![domain_cookie(site, "login", "chromium-session")]);
        read_ok(WebKitRead::default());
        let (finish_read, read) = oneshot::channel::<()>();
        let started = mock_webkit_write(None, Some(read));
        let mut bg = h.carry_bg(site, Webkit, origin);
        let before = commit_count(&h.profile);
        assert!(pending(&mut bg) && started.get() == 1);
        let mut overlapping = enter_commit_lane(&h.profile, site);
        assert!(pending(&mut overlapping));

        elapsed.store(CARRY_DEADLINE.as_millis() as u64, Ordering::Relaxed);
        h.app.poll_parked();
        assert_eq!(bg.now_or_never(), Some(Carry::default()));
        assert!(overlapping.now_or_never().is_some() && finish_read.is_canceled());
        assert_eq!(commit_count(&h.profile), before);
    }

    #[test]
    fn site_data_carry_shared_store_survives_starter_profile_deletion() {
        let site = "shared-store-carry.test";
        let (h, origin) = Harness::site(site);
        let (original, other) = h.share_profile("Surviving carry owner");
        let second = h.new_tab(Some(other.clone()), &origin);
        assert_eq!(h.tab_profile(&second), other);
        assert_eq!(h.app.store().read(|s| s.engine_profile(&other)), h.profile);
        let (survivor_page, first_page) = (h.app.engine_tab(&second).unwrap(), h.page);
        h.mock
            .set_devtools_handler("Network.getAllCookies", move |tab, _| {
                if tab == first_page {
                    Ok(json!({ "cookies": [] }))
                } else {
                    Err(EngineError::failed("wrong tab"))
                }
            });
        h.accept(&[]);
        let release = hold_read(WebKitRead::default());
        let mut starter = h.carry_tab(&h.tab, &origin, Chromium);
        assert!(pending(&mut starter));
        let resume = hold_read(test_cookie_read(site));
        let mut survivor = h.carry_tab(&second, &origin, Chromium);
        assert!(pending(&mut survivor));

        let epoch = clear_epoch(&h.profile);
        h.act(Action::DeleteProfile { profile: original });
        assert_eq!(clear_epoch(&h.profile), epoch);
        assert!(h.app.store().read(|s| s.tabs.contains_key(&second)));
        resume.send(()).unwrap();
        release.send(()).unwrap();
        assert!(starter.now_or_never() == Some(0) && survivor.now_or_never() == Some(1));
        let is_set = |c: &MockCall| {
            matches!(
                c, MockCall::DevTools(t, m, Some(a)) if *t == survivor_page && m == "Network.setCookie" && a["name"] == "login"
            )
        };
        assert!(h.mock.calls().iter().any(is_set));
    }

    #[test]
    fn site_data_carry_surviving_origin_copies_its_own_storage() {
        let site = "separate-origin-storage.test";
        let (first_url, second_url) = two_site_origins(site);
        let h = Harness::at("separate-origin-storage", &first_url);
        let second = h.new_tab(None, &second_url);
        h.set_cookies(vec![]);
        h.mock_svc("ac_local_storage_read", json!({ "items": [] }));
        h.mock_svc("ac_local_storage_write", json!({ "written": 1 }));

        let release = hold_read(WebKitRead::default());
        let mut starter = h.carry_tab(&h.tab, &first_url, Chromium);
        assert!(pending(&mut starter));
        h.ledger(|e| assert_eq!(e.sites[site].origins, [first_url]));

        let resume = hold_read(storage_read(&[(&second_url, &[("login", "fake-storage")])]));
        let mut survivor = h.carry_tab(&second, &second_url, Chromium);
        assert!(pending(&mut survivor));
        h.close_tab(h.tab.clone());
        resume.send(()).unwrap();
        release.send(()).unwrap();
        assert!(starter.now_or_never() == Some(0) && survivor.now_or_never() == Some(0));
        let exp = storage_fingerprint("fake-storage");
        h.ledger(|e| assert_eq!(e.storage[&second_url].get("login"), Some(&exp)));
        assert_eq!(h.svc_calls("ac_local_storage_write"), 1);
    }

    #[test]
    fn site_data_carry_blocked_origin_and_duplicate_tab_requests() {
        let site = "separate-origin-policy.test";
        let (first_url, second_url) = two_site_origins(site);
        let h = Harness::at("separate-origin-policy", &first_url);
        let second = h.new_tab(None, &second_url);
        let blocked = first_url.clone();
        h.mock
            .set_service_handler("ac_site_settings_get", move |_, d| {
                let v = if d["origin"] == blocked {
                    "block"
                } else {
                    "allow"
                };
                Ok(json!({ "cookies": { "value": v } }))
            });
        let gate = h.mock.gate();
        gate.hold_services(&["ac_site_settings_get"]);
        h.allow_empty_cookies();
        let mut starter = h.carry_tab(&h.tab, &first_url, Chromium);
        assert!(pending(&mut starter) && gate.held().len() == 1);
        gate.stop_holding();
        read_ok(test_cookie_read(&host_of_origin(&second_url)));
        let allowed = h.carry_tab(&second, &second_url, Chromium);
        assert_eq!(allowed.now_or_never(), Some(1));
        assert!(h.sent_same_sites().contains_key("login"));
        assert_eq!((gate.release_all(), starter.now_or_never()), (1, Some(0)));

        let site = "same-origin-carry-tabs.test";
        let (h, origin) = Harness::site(site);
        let second = h.new_tab(None, &format!("{origin}/second"));
        h.allow_empty_cookies();
        let release = hold_read(test_cookie_read(site));
        let mut starter = h.carry_tab(&h.tab, &origin, Chromium);
        let mut survivor = h.carry_tab(&second, &origin, Chromium);
        assert!(pending(&mut starter) && pending(&mut survivor));
        h.close_tab(h.tab.clone());
        release.send(()).unwrap();
        assert!(starter.now_or_never() == Some(1) && survivor.now_or_never() == Some(1));
        assert_eq!(h.devtools_calls("Network.setCookie"), 1);
    }

    #[test]
    fn site_data_carry_abandons_stale_lookups_on_move_top_app_or_delete() {
        fn abandoned(h: &Harness, host: &'static str, mutate: impl FnOnce()) {
            h.hold_domains(host);
            let url = format!("https://{host}/");
            let mut carry = h.app.carry_sign_in(&h.tab, &url, Webkit, None);
            assert!(pending(&mut carry));
            let lookup = h.take_held("domain lookup");
            mutate();
            assert!(h.mock.gate().release(lookup));
            assert_eq!(block_on(carry), 0);
            WEBKIT_READ_FIXTURE.with(|f| f.borrow_mut().take());
            assert!(knows_host(host) && !h.ledger(|e| e.sites.contains_key(host)));
        }

        let h = Harness::new("top-app-carry-round-trip");
        let (original, other) = h.share_profile("Top App carry destination");
        for id in [&original, &other] {
            let patch = ProfilePatch {
                share_top_apps: Some(true),
                ..Default::default()
            };
            h.act(Action::UpdateProfile {
                profile: id.clone(),
                patch,
            });
        }
        h.act(Action::PinTabs {
            tabs: vec![h.tab.clone()],
            pin: Some(TabPin::TILE),
        });
        h.app.pump();
        abandoned(&h, "top-app-carry-round-trip.test", || {
            let win = h.app.store().read(|s| s.tabs[&h.tab].window_id.clone());
            for profile in [other, original] {
                h.quiet(Action::SwitchProfile {
                    window: win.clone(),
                    profile: profile.clone(),
                });
                if h.tab_profile(&h.tab) != profile {
                    let mirror = h.app.store().read(|s| {
                        s.tabs
                            .values()
                            .find(|c| {
                                c.profile_id == profile
                                    && c.pin.as_ref().is_some_and(|p| p.is_tile())
                                    && c.id != h.tab
                            })
                            .unwrap()
                            .id
                            .clone()
                    });
                    h.quiet(Action::ActivateTab { tab: mirror });
                }
                assert_eq!(h.tab_profile(&h.tab), profile);
                assert_eq!(h.app.engine_tab(&h.tab), Some(h.page));
            }
            set_none_read();
        });

        let h = Harness::new("carry-profile-round-trip");
        let original = h.pid();
        let other = h.quiet(mk_profile("Carry round trip")).profile.unwrap();
        abandoned(&h, "carry-profile-round-trip.test", || {
            h.move_tab(&h.tab, other);
            h.move_tab(&h.tab, original.clone());
            assert_eq!(h.tab_profile(&h.tab), original);
            set_none_read();
        });

        let h = Harness::new("carry-mode-switch-moved");
        let target = h.app.store().read(|s| {
            s.profiles
                .keys()
                .find(|id| id.as_str() != h.profile)
                .cloned()
                .unwrap()
        });
        abandoned(&h, "moved-carry-mode-switch.test", || {
            let binding = h.binding(Some(h.pid()));
            h.move_tab(&h.tab, target.clone());
            assert!(binding.store_is_current(&h.app) && h.tab_profile(&h.tab) == target);
        });

        let h = Harness::new("carry-mode-switch-deleted");
        let host = "deleted-carry-mode-switch.test";
        assert!(!knows_host(host));
        let did_read = Rc::new(Cell::new(false));
        let spy = did_read.clone();
        abandoned(&h, host, || {
            h.retire_profile();
            on_read(Box::new(move |_, _| {
                spy.set(true);
                future::ready(None).boxed_local()
            }));
        });
        assert!(!did_read.get());
    }

    #[test]
    fn site_data_carry_stops_chromium_storage_reads_after_its_binding_retires() {
        for during_storage in [false, true] {
            let h = Harness::new(&format!("carry-chromium-retired-{during_storage}"));
            let (first, second) = ("https://app.test", "https://later.app.test");
            with_ledger(None, |l| {
                note_origin(l, &h.profile, "app.test", first);
                note_origin(l, &h.profile, "app.test", second);
            });
            h.set_cookies(vec![]);
            h.mock_svc("ac_local_storage_read", json!({ "items": [] }));
            let gate = h.mock.gate();
            if during_storage {
                gate.hold_services(&["ac_local_storage_read"]);
            } else {
                gate.hold(|k| k.label().starts_with("Network.getAllCookies"));
            }
            let mut carry = h.carry("app.test", Webkit, Some(first.into()));
            assert!(pending(&mut carry));
            let read = h.take_held("Chromium read");
            let exp = usize::from(during_storage);
            assert_eq!(h.svc_calls("ac_local_storage_read"), exp);
            h.retire_profile();
            gate.stop_holding();
            assert!(gate.release(read));
            assert_eq!(block_on(carry), Carry::default());
            assert_eq!(h.svc_calls("ac_local_storage_read"), exp);
        }
    }

    #[test]
    fn site_data_carry_records_a_landed_webkit_write_after_its_owner_retires() {
        for partial in [false, true] {
            let h = Harness::new(&format!("carry-record-after-retire-{partial}"));
            let (site, origin, later) = ("app.test", "https://app.test", "https://later.app.test");
            remember_domain(site, site);
            with_ledger(None, |l| note_origin(l, &h.profile, site, later));
            let login = login_cookie("login", "fake-session");
            let (login_key, fp) = (cookie_key(&login), cookie_fingerprint(&login));
            h.set_cookies(vec![login]);
            h.mock_ls_login();
            h.commit(&TabId::new("write-retirement-active-visit"), origin);
            assert!(h.grant(origin).is_none());
            let seen = commit_count(&h.profile);
            read_ok(storage_read(&[(origin, &[]), (later, &[])]));
            let (complete, completion) = oneshot::channel::<()>();
            let submitted = Rc::new(RefCell::new(vec![]));
            let started = submitted.clone();
            let write_fn: WebKitWriteFixture = Box::new(move |cookies, storage, still, on_sub| {
                assert_eq!((cookies.len(), storage.len()), (1, 2));
                let mut done = Some(completion);
                async move {
                    on_sub();
                    let init = WebKitWritten {
                        cookies: 1,
                        ..Default::default()
                    };
                    let still = still.unwrap();
                    let w = write_webkit_storage(init, storage, still.as_ref(), |next, ch| {
                        assert_eq!(ch.set.len(), 1);
                        started.borrow_mut().push(next.to_owned());
                        let hit = (next == origin) == partial;
                        let hold = if hit { done.take() } else { None };
                        async move {
                            if let Some(h) = hold {
                                h.await.unwrap();
                            }
                            1
                        }
                    })
                    .await;
                    Some(w)
                }
                .boxed_local()
            });
            WEBKIT_WRITE_FIXTURE.with(|cell| cell.replace(Some(write_fn)));
            let fg = h.attach_fg();
            let binding = h.binding(Some(h.pid()));
            let mut carry = h.app.carry_sign_in(&h.tab, origin, Webkit, None);
            assert!(pending(&mut carry));
            let mut writer = fg.borrow_mut().pop().unwrap();
            assert!(pending(&mut writer));
            let expected = &[origin, later][..if partial { 1 } else { 2 }];
            assert_eq!(submitted.borrow().as_slice(), expected);
            let (domains, origins) = ([site.into()], [origin.into(), later.into()]);
            let mut waiter = enter_commit_lane(&h.profile, site);
            assert!(pending(&mut waiter) && !committed_since(&h.profile, seen, &domains, &origins));

            let tabs = vec![h.tab.clone()];
            h.act(Action::CloseTabs {
                tabs,
                last_closes_window: false,
            });
            let closed = h.app.store().read(|s| s.tab(h.tab.as_str()).is_none());
            assert!(closed && binding.store_is_current(&h.app));
            complete.send(()).unwrap();
            block_on(writer);
            assert_eq!(block_on(carry), 1);
            assert_eq!(submitted.borrow().as_slice(), expected);
            assert!(waiter.now_or_never().is_some());
            assert!(committed_since(&h.profile, seen, &domains, &origins));
            h.ledger(|e| {
                let sfp = storage_fingerprint("fake-storage");
                assert_eq!(e.cookies.get(&login_key), Some(&fp));
                assert_eq!(e.storage[origin].get("login"), Some(&sfp));
                assert_eq!(e.storage[later].get("login"), (!partial).then_some(&sfp));
                assert_eq!(e.sites[site].carried.get(Webkit).is_some(), !partial);
            });
            assert!(h.grant(origin).is_none());
        }
    }

    #[test]
    fn site_data_carry_stops_webkit_reads_when_a_profile_is_deleted() {
        for in_storage in [false, true] {
            let h = Harness::new(&format!("carry-deleted-profile-{in_storage}"));
            let origin = "https://app.test";
            h.touch_webkit("app.test", Some(origin));
            h.set_cookies(vec![]);
            let (release, suspended) = oneshot::channel();
            let (reached, reads) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
            let (w, s) = (reached.clone(), reads.clone());
            on_read(Box::new(move |done, still| {
                async move {
                    let mut rx = Some(suspended);
                    if !in_storage {
                        w.set(true);
                        rx.take().unwrap().await.unwrap();
                    }
                    done();
                    let os =
                        [origin, "https://second.app.test"].map(|o| (o.into(), format!("{o}/")));
                    finish_webkit_read(vec![], os, &still, |_| {
                        s.set(s.get() + 1);
                        w.set(true);
                        let rx = rx.take();
                        async move {
                            if let Some(rx) = rx {
                                rx.await.unwrap();
                            }
                            Some(vec![])
                        }
                    })
                    .await
                }
                .boxed_local()
            }));
            let mut carry = h.carry("app.test", Chromium, None);
            assert!(pending(&mut carry) && reached.get());
            h.retire_profile();
            release.send(()).unwrap();
            assert_eq!(block_on(carry), Carry::default());
            assert_eq!(reads.get(), usize::from(in_storage));
            assert_eq!(writes_in_flight(&h.profile), 0);
        }
    }

    #[test]
    fn a_cookie_carried_back_into_chromium_keeps_the_same_site_webkit_cannot_tell_apart() {
        let guard = TelemetryGuard::new(true);
        let h = Harness::new("same-site-kept");
        h.accept(&[]);
        let (none, lax, strict) = (Some("None"), Some("Lax"), Some("Strict"));
        let cases = [
            ("__Secure-3PSID", none, None, true, none),
            ("lax_default", None, lax, true, None),
            ("explicit_lax", lax, lax, true, lax),
            ("now_strict", lax, strict, true, strict),
            ("now_lax", none, lax, true, lax),
            ("now_insecure", none, None, false, None),
        ];
        let pair = |&(n, c, w, s, _): &(&str, Option<&str>, Option<&str>, bool, Option<&str>)| {
            (signed_in(n, "c1", c, true), signed_in(n, "w2", w, s))
        };
        let (ch, wk): (Vec<_>, Vec<_>) = cases.iter().map(pair).unzip();
        assert_eq!(h.carry_back("kept.test", ch, wk, false).cookies, 6);
        let sent = h.sent_same_sites();
        for (name, _, _, _, expect_ss) in cases {
            assert_eq!(sent[name], ("w2".to_owned(), expect_ss.map(str::to_owned)));
        }
        guard.assert_carry_counts(2, 6, Some(6));
    }

    #[test]
    fn same_site_counts_require_acceptance_and_ignore_partitioned_cookies() {
        let guard = TelemetryGuard::new(true);
        let h = Harness::new("same-site-refused");
        let ch = vec![signed_in("sid", "c1", Some("None"), true)];
        let mut fresh = login_cookie("fresh", "new");
        fresh.session = true;
        let wk = vec![login_cookie("sid", "w2"), fresh];
        h.accept(&["fresh"]);
        let c = h.carry_back("refused.test", ch.clone(), wk.clone(), false);
        assert_eq!(c.cookies, 1);
        guard.assert_carry_counts(0, 0, Some(1));
        let carried = h.ledger(|e| e.sites.get("refused.test")?.carried.get(Chromium));
        assert_eq!(carried, None);
        h.accept(&[]);
        assert_eq!(h.carry_back("recorded.test", ch, wk, true).cookies, 2);
        guard.assert_carry_counts(1, 1, Some(0));
        drop(guard);

        let base = || signed_in("sid", "p1", Some("None"), true);
        let (mut c1, mut c2) = (base(), base());
        c1.partition_key = Some(json!({ "topLevelSite": "https://top.test" }));
        c2.partition_key_opaque = Some(true);
        for (launch, site, part) in [
            ("same-site-partitioned", "partitioned.test", c1),
            ("same-site-opaque", "opaque.test", c2),
        ] {
            let guard = TelemetryGuard::new(true);
            let h = Harness::new(launch);
            h.accept(&[]);
            h.carry_back(site, vec![part], vec![login_cookie("sid", "w2")], false);
            assert_eq!(h.sent_same_sites()["sid"], ("w2".to_owned(), None));
            guard.assert_carry_counts(0, 0, None);
        }
    }

    #[test]
    fn chromium_cookie_writes_batch_record_commits_and_honor_staleness() {
        let lc = login_cookie;
        let put_only = |h: &Harness, s, p| h.write(s, p, vec![], St::new(), None);

        let h = Harness::new("same-site-together");
        h.accept(&[]);
        h.hold_devtools(&["Network.setCookie"]);
        let mut writing = put_only(
            &h,
            "together.test",
            vec![lc("a", "1"), lc("b", "2"), lc("c", "3")],
        );
        assert!(pending(&mut writing) && h.mock.gate().held().len() == 3);
        h.flush_gate();
        assert_eq!(block_on(writing).cookies, 3);

        let h = Harness::new("same-site-stale");
        h.accept(&[]);
        let stale: StillWanted = Rc::new(|| false);
        let put = vec![lc("sid", "w2")];
        let carry = block_on(h.write("stale-write.test", put, vec![], St::new(), Some(stale)));
        assert_eq!(carry, Carry::default());
        assert!(h.sent_same_sites().is_empty());

        let h = Harness::new("carry-one-submission");
        h.accept(&[]);
        h.hold_devtools(&["Network.setCookie", "Network.deleteCookies"]);
        let (put, drop_c) = (vec![lc("set-me", "1")], vec![lc("drop-me", "1")]);
        let mut writing = h.write("one-submission.test", put, drop_c, St::new(), None);
        assert!(pending(&mut writing));
        let held = h.mock.gate().held();
        let has = |p| held.iter().any(|x| x.kind.label().starts_with(p));
        assert!(has("Network.setCookie") && has("Network.deleteCookies"));
        h.flush_gate();
        let carry = block_on(writing);
        assert_eq!((carry.cookies, carry.removed), (1, 1));

        let h = Harness::new("lane-records");
        h.accept(&[]);
        let before = commit_count(&h.profile);
        block_on(put_only(&h, "records.test", vec![lc("recorded", "1")]));
        let dom = ["records.test".into()];
        assert!(
            commit_count(&h.profile) > before && committed_since(&h.profile, before, &dom, &[])
        );
    }

    #[test]
    fn commit_lanes_serialize_prioritize_reserve_and_fence_linked_scopes() {
        let enter = enter_commit_lane;
        let ready = |f: Fut<LaneTurn>| f.now_or_never().is_some();
        let take = |f: Fut<LaneTurn>| f.now_or_never().unwrap();
        let sv = |xs: &[&str]| xs.iter().map(|&x| x.into()).collect::<Vec<String>>();
        let lane = |s, site, d, o, l| enter_lane(LaneKey::commit(s, site, &sv(d), &sv(o)), l);
        let bg_live = || {
            let l = Rc::new(CarryLiveness {
                store: None,
                participants: Default::default(),
                has_background: Default::default(),
                deadline_changed: Default::default(),
            });
            let dl = Instant::now() + CARRY_DEADLINE;
            let p = l.join(None, CarryPriority::Background(dl));
            (l, p)
        };
        let (ex, d2) = ("example.test", &["a.test", "b.test"]);

        let p = "lane-turns";
        let first = block_on(enter(p, ex));
        let (mut left, mut next) = (enter(p, ex), enter(p, ex));
        assert!(pending(&mut left) && pending(&mut next));
        drop((left, first));
        let turn = take(next);
        assert!(ready(enter("lane-other-profile", ex)));
        let mut after = enter(p, ex);
        assert!(pending(&mut after));
        drop(turn);
        assert!(ready(after));

        let p = "lane-granted";
        let first = block_on(enter(p, ex));
        let (mut granted, mut behind) = (enter(p, ex), enter(p, ex));
        assert!(pending(&mut granted) && pending(&mut behind));
        drop((first, granted));
        assert!(ready(behind));

        let p = "carry-priority";
        let active = take(enter(p, ex));
        let (l, _bg) = bg_live();
        let ex1 = [ex];
        let (mut bg, mut fg) = (lane(p, ex, &ex1, &[], Some(l)), enter(p, ex));
        assert!(pending(&mut bg) && pending(&mut fg));
        drop(active);
        assert!(pending(&mut bg));
        drop(take(fg));
        assert!(ready(bg));

        let p = "carry-downgraded";
        let active_b = take(enter(p, "b.test"));
        let (l, _bg) = bg_live();
        let fg_part = l.join(None, CarryPriority::Foreground);
        let (mut both, mut only_a) = (lane(p, "a.test", d2, &[], Some(l)), enter(p, "a.test"));
        assert!(pending(&mut both) && pending(&mut only_a));
        drop(fg_part);
        drop(take(only_a));
        assert!(pending(&mut both));
        drop(active_b);
        assert!(ready(both));

        let p = "carry-reserved";
        let (first_a, first_b) = (take(enter(p, "a.test")), take(enter(p, "b.test")));
        let mut both = lane(p, "a.test", d2, &[], None);
        let (mut next_a, mut next_b) = (enter(p, "a.test"), enter(p, "b.test"));
        assert!(pending(&mut both) && pending(&mut next_a) && pending(&mut next_b));
        drop(first_a);
        assert!(pending(&mut next_a) && ready(enter(p, "unrelated.test")));
        drop(first_b);
        let both = take(both);
        assert!(pending(&mut next_a) && pending(&mut next_b));
        drop(both);
        assert!(ready(next_a) && ready(next_b));

        let p = "carry-linked";
        let d = &["a.example.test", "linked.test"];
        let o = &["https://storage.test"];
        let active = take(lane(p, "a.example.test", d, o, None));
        let mut linked = enter(p, "login.linked.test");
        let mut shared = lane(p, "b.example.test", &[], o, None);
        assert!(pending(&mut linked) && pending(&mut shared) && ready(enter(p, "unrelated.test")));
        drop(active);
        assert!(ready(linked) && ready(shared));
    }

    #[test]
    fn a_carry_reads_again_when_an_overlapping_commit_landed_after_its_read() {
        let p = "lane-commits";
        let seen = commit_count(p);
        assert!(!committed_since(p, seen, &["a.example".into()], &[]));
        note_commit(p, &["a.example".into()], &[]);
        assert!(committed_since(p, seen, &["login.a.example".into()], &[]));
        assert!(!committed_since(p, seen, &["b.example".into()], &[]));
        note_commit(p, &[], &["https://c.example".into()]);
        assert!(committed_since(p, seen, &[], &["https://c.example".into()]));
        let now = commit_count(p);
        for i in 0..=MAX_RECENT_COMMITS {
            note_commit(p, &[format!("z{i}.example")], &[]);
        }
        assert!(committed_since(p, now, &["b.example".into()], &[]));
    }

    #[test]
    fn stale_or_engine_stopped_storage_writes_stop_the_carry() {
        let h = Harness::new("stale-before-storage");
        h.accept(&[]);
        h.mock_svc("ac_local_storage_write", json!({ "written": 1 }));
        let asked = Rc::new(Cell::new(0u32));
        let c = Rc::clone(&asked);
        let still: StillWanted = Rc::new(move || {
            c.set(c.get() + 1);
            c.get() <= 2
        });
        let st = storage_map(&["https://storage.test"]);
        let put = vec![login_cookie("written-first", "1")];
        let carry = block_on(h.write("storage.test", put, vec![], st, Some(still)));
        assert!(asked.get() >= 3 && (carry.cookies, carry.storage) == (1, 0));

        let h = Harness::new("engine-stopped-write");
        h.accept(&[]);
        let resp = json!({ "written": 0, "stoppedByClear": true });
        h.mock_svc("ac_local_storage_write", resp);
        let st = storage_map(&["https://app.example.com", "https://login.example.com"]);
        let carried = block_on(h.write("example.com", vec![], vec![], st, None));
        assert_eq!(h.svc_calls("ac_local_storage_write"), 1);
        assert_eq!(carried.storage, 0);
    }

    #[test]
    fn clearing_a_site_fences_carries_and_keeps_fence_if_receiver_drops() {
        let h = Harness::new("site-clear-fence");
        h.accept(&[]);
        remember_domain("app.example.com", "example.com");
        remember_domain("example.com", "example.com");
        let (c1, c2) = ("sid\u{1}.example.com\u{1}/", "other\u{1}.other.net\u{1}/");
        let (o1, o2) = ("https://app.example.com", "https://other.net");
        h.seed_site(&[c1, c2], &[o1, o2]);
        h.mock_svc("ac_local_storage_write", json!({ "written": 1 }));
        h.mock_clear(0, true, None);
        let st = storage_map(&["https://app.example.com", "https://login.example.com"]);
        let carry = h.write("example.com", vec![], vec![], st, None);
        let mut clear = h.clear_one(&h.profile, o1);
        assert_eq!(h.svc_calls("ac_local_storage_write"), 0);
        assert_eq!(block_on(carry).storage, 0);
        h.poll_until("clear timeout", || (&mut clear).now_or_never())
            .unwrap()
            .unwrap();
        assert!(write_allowed(&h.profile, clear_epoch(&h.profile)));
        h.assert_keys(&[(c1, false), (c2, true)], &[(o1, false), (o2, true)]);

        let h = Harness::new("site-clear-drop");
        remember_domain("example.com", "example.com");
        h.mock_clear(1, true, None);
        h.mock.gate().hold_services(&["ac_site_data_clear"]);
        let before = clear_epoch(&h.profile);
        let clear = h.clear_one(&h.profile, "https://example.com");
        h.poll_until("clear ran", || {
            (!h.mock.gate().held().is_empty()).then_some(())
        });
        drop(clear);
        h.app.pump();
        h.app.poll_parked();
        let allowed = || write_allowed(&h.profile, clear_epoch(&h.profile));
        assert!(!allowed());
        h.flush_gate();
        h.poll_until("fence released", || allowed().then_some(()));
        assert!(clear_epoch(&h.profile) > before);
    }

    #[test]
    fn clearing_a_private_suffix_leaves_sibling_tenants_alone() {
        let h = Harness::new("private-suffix-clear");
        h.mock_clear(1, true, Some("github.io"));
        h.mock
            .set_service_handler("ac_registrable_domains", |_, args| {
                let map_host = |h: &Value| {
                    let n = h.as_str().unwrap_or_default();
                    let alice = n == "alice.github.io" || n.ends_with(".alice.github.io");
                    json!(if alice { "alice.github.io" } else { n })
                };
                let hosts = args["hosts"].as_array().into_iter().flatten();
                Ok(json!({ "domains": hosts.map(map_host).collect::<Vec<_>>() }))
            });
        let (c1, c2) = (
            "root\u{1}.github.io\u{1}/",
            "tenant\u{1}.alice.github.io\u{1}/",
        );
        let (o1, o2) = ("https://github.io", "https://alice.github.io");
        h.seed_site(&[c1, c2], &[o1, o2]);
        assert_eq!(h.run_clear(&h.profile, o1)["storage"], true);
        h.assert_keys(&[(c1, false), (c2, true)], &[(o1, false), (o2, true)]);
    }

    #[test]
    fn clearing_a_site_handles_domain_resolution_storage_failure_and_private_tabs() {
        for (dom, sub_fail, eng_seed, ok) in [
            ("uncached-engine.test", true, true, true),
            ("unresolved-clear.test", true, false, true),
            ("failed-clear.test", false, true, false),
        ] {
            let h = Harness::new(dom);
            h.mock_clear(u64::from(ok), ok, eng_seed.then_some(dom));
            if sub_fail {
                let err = EngineError::failed("fail");
                h.mock
                    .set_service_handler("ac_registrable_domains", move |_, _| Err(err.clone()));
            }
            let (ck, origin) = (format!("sid\u{1}.{dom}\u{1}/"), format!("https://{dom}"));
            if eng_seed {
                h.seed_site(&[&ck], &[&origin]);
            }
            let url = if sub_fail {
                format!("https://sub.{dom}")
            } else {
                origin.clone()
            };
            let val = h.run_clear(&h.profile, &url);
            assert_eq!(val["storage"], eng_seed && ok, "{dom}");
            if eng_seed && ok {
                assert!(val.get("domain").is_none());
            }
            if eng_seed {
                h.assert_keys(&[(&ck, false)], &[(&origin, !ok)]);
            }
        }

        let h = Harness::new("private-clear-otr");
        h.mock_clear(1, true, Some("private-clear.test"));
        let c = "regular\u{1}.private-clear.test\u{1}/";
        h.seed_site(&[c], &[]);
        let val = h.run_clear(
            &format!("incognito@{}", h.profile),
            "https://private-clear.test",
        );
        assert_eq!(val["storage"], true);
        let is_otr = |x: &MockCall| {
            matches!(
                x, MockCall::Service { name, args, .. } if name == "ac_site_data_clear" && args["offTheRecord"] == true
            )
        };
        assert!(h.mock.calls().iter().any(is_otr));
        h.assert_keys(&[(c, true)], &[]);
    }

    #[test]
    fn a_profile_wide_site_clear_asks_the_engine_to_sweep_every_container() {
        let h = Harness::new("site-clear-containers");
        h.mock_clear(0, true, Some("everywhere.test"));
        let sweeps = |h: &Harness| {
            h.mock
                .calls()
                .iter()
                .filter(|x| {
                    matches!(
                        x, MockCall::Service { name, args, .. } if name == "ac_site_data_clear" && args["containers"] == true
                    )
                })
                .count()
        };
        h.run_clear(&h.profile, "https://everywhere.test");
        assert_eq!(
            sweeps(&h),
            0,
            "a tab's own clear leaves containers to their tabs"
        );
        let d = h.app.profile_dir_of(&h.profile).unwrap();
        let mut reply = h.app.clear_one_site(
            h.mock.clone(),
            d,
            h.profile.clone(),
            "https://everywhere.test".into(),
            SiteReach::EveryContainer,
        );
        h.poll_until("clear timeout", || (&mut reply).now_or_never())
            .unwrap()
            .unwrap();
        assert_eq!(sweeps(&h), 1);
    }

    #[test]
    fn ledger_saves_honor_the_consent_snapshot_from_when_the_operation_began() {
        let guard = TelemetryGuard::new(true);
        let sub = format!("ardia-no-such-dir-{}/missing/{DOC}", std::process::id());
        let unwritable = std::env::temp_dir().join(sub);
        write_ledger_file(&unwritable, "{}", None);
        let before = guard.take()["site_data_failures"].as_u64().unwrap_or(0);
        write_ledger_file(&unwritable, "{}", consent_now());
        let after = guard.take()["site_data_failures"].as_u64().unwrap_or(0);
        assert_eq!((before, after), (0, 1));
        drop(guard);

        let guard = TelemetryGuard::new(true);
        let sharing = |on: bool| {
            guard.set_sharing(on);
            let deadline = Instant::now() + Duration::from_secs(3);
            while consent_now().is_some() != on {
                assert!(Instant::now() < deadline, "sharing never changed");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let h = Harness::new("clear-consent");
        let writing = claim_write(&h.profile, clear_epoch(&h.profile)).unwrap();
        sharing(false);
        let req = ardia_ui::host::ClearBrowsingData {
            history: false,
            site_data: true,
            since: None,
            started_at: 0,
        };
        let mut cleared = h.app.clear_browsing_data_for(h.pid(), req);
        h.app.pump();
        h.app.poll_parked();
        sharing(true);
        SAVES_ASKED.with(|a| a.borrow_mut().clear());
        drop(writing);
        let _ = h.poll_until("clear timeout", || (&mut cleared).now_or_never());
        let asked = SAVES_ASKED.with(|a| a.borrow().clone());
        assert!(!asked.is_empty() && asked.iter().all(Option::is_none));
    }

    #[test]
    fn claimed_carry_deduplication_deadlines_and_staleness() {
        fn fg<F: Future<Output = Carry> + 'static>(
            k: &CarryKey,
            still: Still,
            work: impl FnOnce(Rc<CarryClaim>, StillWanted) -> F,
        ) -> CarryWork {
            claimed_carry(k.clone(), None, still, CarryPriority::Foreground, work)
        }
        let key_for = |site: &str, to| CarryKey {
            store: "p".into(),
            profile: None,
            site: site.into(),
            origin: None,
            to,
            cause: CarryCause::Sync,
        };
        let c = |cookies| Carry {
            cookies,
            ..Default::default()
        };
        let hang = |k: &CarryKey, s| fg(k, s, |_, _| future::pending());
        let noop = |k: &CarryKey| fg(k, None, |_, _| async { Carry::default() });

        let key = key_for("joined.example", Webkit);
        let (finish, finished) = oneshot::channel::<()>();
        let running = fg(&key, Some(Rc::new(|| true)), move |_, _| async move {
            let _ = finished.await;
            c(5)
        });
        let mut joined = noop(&key);
        assert!(pending(&mut joined));
        let _ = finish.send(());
        assert_eq!(
            (block_on(running).cookies, block_on(joined).cookies),
            (5, 5)
        );

        let key = key_for("dropped.example", Webkit);
        let carry = hang(&key, None);
        assert!(carry_under_way(&key));
        drop(carry);
        assert!(!carry_under_way(&key));
        let again = noop(&key);
        assert!(carry_under_way(&key) && block_on(again) == Carry::default());
        assert!(!carry_under_way(&key));

        let key = key_for("writing.example", Chromium);
        let writer: Rc<RefCell<Option<Rc<CarryClaim>>>> = Rc::default();
        let held = Rc::clone(&writer);
        let carry = fg(&key, None, move |claim, _| {
            held.replace(Some(claim));
            future::pending()
        });
        drop(carry);
        assert!(carry_under_way(&key));
        writer.replace(None);
        assert!(!carry_under_way(&key));

        let key = key_for("stale.example", Webkit);
        let running = hang(&key, Some(Rc::new(|| false)));
        let fresh: StillWanted = Rc::new(|| true);
        let joined = fg(&key, Some(fresh.clone()), move |_, _| async move { c(7) });
        assert_eq!(block_on(joined).cookies, 7);
        assert!(!carry_under_way(&key));
        drop(running);
        let wanted = hang(&key, Some(fresh));
        assert_eq!(running_carry_wanted(&key), Some(true));
        let blocked = fg(&key, None, move |_, _| async move { c(9) });
        assert!(blocked.now_or_never().is_none());
        drop(wanted);
        assert!(!carry_under_way(&key));
    }

    #[test]
    fn fingerprints_and_chromium_cookie_conversion() {
        assert_eq!(fingerprint_of(""), "1efc4f.ztntfp.0");
        assert_eq!(fingerprint_of("abc"), "gr5f8k.7aigaz.3");
        assert_eq!(fingerprint_of("h\u{e9}llo\u{1f600}"), "sgty4o.1w0v1v6.7");
        assert_ne!(fingerprint_of("abc"), fingerprint_of("abd"));
        let mut c = cookie("sid", "1");
        for created in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert!(export_wire(&c, created).get("created").is_none());
        }
        assert_eq!(cookie_key(&c), "sid\u{1}.a.com\u{1}/");
        assert!(cookie_fingerprint(&c).ends_with("|s"));
        c.domain = "a.com".into();
        c.secure = true;
        c.same_site = Some("None".into());
        let wire = chromium_cookie(&c);
        assert_eq!(wire["url"], "https://a.com/");
        assert_eq!(wire["sameSite"], "None");
        c.secure = false;
        assert!(chromium_cookie(&c).get("sameSite").is_none());
        let raw = json!({ "name": "n", "value": "v", "domain": ".x.com", "path": "/", "expires": -1, "session": true });
        assert!(cookie_from_devtools(&raw).unwrap().session);
        assert!(
            covered_by(".x.com", &["x.com".into()]) && !covered_by("evilx.com", &["x.com".into()])
        );
    }

    #[test]
    fn three_way_merge_follows_the_old_rules() {
        let (a, b, fp) = (cookie("a", "1"), cookie("b", "2"), cookie_fingerprint);
        let map = |cs: &[PageCookie]| -> BTreeMap<String, PageCookie> {
            cs.iter().map(|c| (cookie_key(c), c.clone())).collect()
        };
        let run = |s: &BTreeMap<_, _>, d: &BTreeMap<_, _>, b: &Base, n, del| {
            merge_into(
                s,
                d,
                b,
                fp,
                move |_, _| n,
                |_| false,
                move |_| del,
                |_| true,
            )
        };
        let (source, dest) = (map(&[a.clone(), b.clone()]), map(&[b]));
        let merged = run(&source, &dest, &Base::new(), true, true);
        assert_eq!((merged.put.len(), merged.base.len()), (1, 2));
        assert_eq!(merged.put[0].1.name, "a");
        let base = cookie_base(from_ref(&a));
        let held = run(&dest, &source, &base, true, false);
        assert_eq!((held.held, held.drop.is_empty()), (1, true));
        assert_eq!(run(&dest, &source, &base, true, true).drop.len(), 1);
        let (mine, theirs) = (map(&[cookie("a", "9")]), map(&[cookie("a", "7")]));
        let conflict = run(&mine, &theirs, &base, false, true);
        assert_eq!((conflict.conflicts, conflict.put.is_empty()), (1, true));
    }

    #[test]
    fn merge_site_cookies_handles_hop_purges_host_matching_restores_and_rotations() {
        for (d, h, exp) in [
            (".google.com", "mail.google.com", true),
            ("accounts.google.com", "accounts.google.com", true),
            ("accounts.google.com", "mail.google.com", false),
            (".google.com", "notgoogle.com", false),
            (".google.com", "google.com.example", false),
        ] {
            assert_eq!(cookie_reaches_host(d, h), exp, "{d} -> {h}");
        }

        let (ck, key, fp) = (cookie, cookie_key, cookie_fingerprint);
        let mut acct = ck("__Secure-3PSIDTS", "signed-in");
        acct.domain = ".google.com".into();
        let app = ck("app-session", "signed-in");
        let cs = [acct.clone(), app.clone()];
        let base = cookie_base(&cs);
        let open = |k: &str| cookie_reaches_host(domain_of_key(k), "auth.a.com");
        let wins = SourceWins::when_one_side_missing;
        let gone = merge_site_cookies(
            &[],
            &cs,
            &base,
            &mut BTreeMap::new(),
            1.0,
            wins(true),
            Chromium,
            open,
        );
        let ak = key(&app);
        assert_eq!(gone.drop, vec![(ak.clone(), app)]);
        assert!(
            !gone.base.contains_key(&ak) && gone.held == 1 && gone.base[&key(&acct)] == fp(&acct)
        );

        let merge = |s: &[PageCookie], d: &[PageCookie], b: &Base, n, to| {
            merge_site_cookies(s, d, b, &mut BTreeMap::new(), 1.0, wins(n), to, |_| false)
        };
        let first = ck("account", "new");
        let m = merge(from_ref(&first), &[], &Base::new(), false, Webkit);
        assert_eq!(
            (m.put, m.held, m.conflicts),
            (vec![(key(&first), first)], 0, 0)
        );

        let (kept, refreshed) = (ck("account", "seed"), ck("account", "refreshed"));
        let (k, base) = (key(&kept), cookie_base(from_ref(&kept)));
        for latest in [kept, refreshed] {
            let r = merge(from_ref(&latest), &[], &base, false, Webkit);
            assert_eq!((r.put, r.held), (vec![(k.clone(), latest)], 1));
        }

        let (orig, rot) = (ck("LOGIN_INFO", "shared"), ck("LOGIN_INFO", "refreshed"));
        let (k, base) = (key(&orig), cookie_base(from_ref(&orig)));
        let m = merge_site_cookies(
            from_ref(&rot),
            &[orig],
            &base,
            &mut BTreeMap::new(),
            1.0,
            wins(false),
            Chromium,
            open,
        );
        assert_eq!(m.put, vec![(k.clone(), rot.clone())]);
        assert_eq!((m.base[&k].as_str(), m.conflicts), (fp(&rot).as_str(), 0));

        let orig = ck("__Secure-3PSIDTS", "shared");
        let ch = ck("__Secure-3PSIDTS", "fresh-in-chromium");
        let wk = ck("__Secure-3PSIDTS", "older-in-webkit");
        let base = cookie_base(from_ref(&orig));
        for base in [&base, &Base::new()] {
            for (s, d, to) in [(&wk, &ch, Chromium), (&ch, &wk, Webkit)] {
                let m = merge(from_ref(s), from_ref(d), base, true, to);
                assert!(m.put.is_empty() && m.drop.is_empty());
                assert_eq!((m.base, m.conflicts), (base.clone(), 1));
            }
        }
    }

    fn capture_webkit_writes() -> Rc<RefCell<Vec<PageCookie>>> {
        let sent = Rc::new(RefCell::new(vec![]));
        let seen = sent.clone();
        let cb: WebKitWriteFixture = Box::new(move |cookies, _, _, submitted| {
            let count = cookies.len() as u64;
            seen.borrow_mut().extend(cookies);
            submitted();
            future::ready(Some(WebKitWritten {
                cookies: count,
                ..Default::default()
            }))
            .boxed_local()
        });
        WEBKIT_WRITE_FIXTURE.with(|cell| cell.replace(Some(cb)));
        sent
    }

    fn signed_out_webkit_copy() -> (PageCookie, PageCookie) {
        let session = login_cookie("NetflixId", "signed-in-session");
        let secure = login_cookie("SecureNetflixId", "signed-in-secure");
        read_ok(WebKitRead {
            cookies: vec![login_cookie("NetflixId", "signed-out-visitor")],
            ..Default::default()
        });
        (session, secure)
    }

    #[test]
    fn moving_a_signed_in_page_to_webkit_replaces_the_signed_out_copy_webkit_kept() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let take = || ardia_telemetry::counts::take(consent_now().as_ref());
        let _ = take();
        let h = Harness::new("move-sign-in-over-webkit-copy");
        let (session, secure) = signed_out_webkit_copy();
        h.set_cookies(vec![session.clone(), secure]);
        let sent = capture_webkit_writes();
        let move_page = h
            .app
            .carry_sign_in(&h.tab, "https://app.test", Webkit, None);
        let carried = block_on(ardia_telemetry::counts::counting_in(
            consent_now(),
            move_page,
        ));
        assert_eq!(carried, 2);
        assert_eq!(
            take()["site_data_moved_page_values_carried"].as_u64(),
            Some(1)
        );
        let values: BTreeMap<String, String> = sent
            .borrow()
            .iter()
            .map(|c| (c.name.clone(), c.value.clone()))
            .collect();
        assert_eq!(values["NetflixId"], "signed-in-session");
        assert_eq!(values["SecureNetflixId"], "signed-in-secure");
        h.ledger(|e| {
            assert_eq!(
                e.cookies.get(&cookie_key(&session)),
                Some(&cookie_fingerprint(&session))
            );
            assert!(e.sites["app.test"].carried.get(Webkit).is_some());
        });
    }

    fn shared_sign_in_webkit_since_lost(h: &Harness) -> PageCookie {
        let (session, secure) = signed_out_webkit_copy();
        h.set_cookies(vec![session.clone(), secure]);
        h.ledger(|e| e.cookies.extend(cookie_base(from_ref(&session))));
        session
    }

    #[test]
    fn moving_a_page_into_webkit_replaces_a_shared_sign_in_webkit_since_lost() {
        let h = Harness::new("move-over-drifted-webkit-copy");
        let session = shared_sign_in_webkit_since_lost(&h);
        let sent = capture_webkit_writes();
        let move_page = h
            .app
            .carry_sign_in(&h.tab, "https://app.test", Webkit, None);
        assert_eq!(block_on(move_page), 2);
        let values: BTreeMap<String, String> = sent
            .borrow()
            .iter()
            .map(|c| (c.name.clone(), c.value.clone()))
            .collect();
        assert_eq!(values["NetflixId"], "signed-in-session");
        h.ledger(|e| {
            assert_eq!(
                e.cookies.get(&cookie_key(&session)),
                Some(&cookie_fingerprint(&session))
            );
        });
    }

    #[test]
    fn a_sync_carry_leaves_a_webkit_copy_that_drifted_from_a_shared_sign_in() {
        let h = Harness::new("sync-keeps-drifted-webkit-copy");
        shared_sign_in_webkit_since_lost(&h);
        let sent = capture_webkit_writes();
        let carried = block_on(h.carry("app.test", Webkit, Some("https://app.test".into())));
        assert_eq!(carried.cookies, 1);
        let names: Vec<String> = sent.borrow().iter().map(|c| c.name.clone()).collect();
        assert_eq!(names, vec!["SecureNetflixId".to_owned()]);
    }

    #[test]
    fn a_sync_carry_to_webkit_keeps_a_copy_both_engines_hold_and_carries_the_rest() {
        let h = Harness::new("sync-keeps-webkit-rotation");
        let (session, secure) = signed_out_webkit_copy();
        h.set_cookies(vec![session.clone(), secure]);
        let sent = capture_webkit_writes();
        let carried = block_on(h.carry("app.test", Webkit, Some("https://app.test".into())));
        assert_eq!(carried.cookies, 1);
        let names: Vec<String> = sent.borrow().iter().map(|c| c.name.clone()).collect();
        assert_eq!(names, vec!["SecureNetflixId".to_owned()]);
        h.ledger(|e| assert!(!e.cookies.contains_key(&cookie_key(&session))));
    }

    #[test]
    fn only_a_page_moving_into_webkit_with_no_webkit_copy_open_replaces_its_own_site_values() {
        use CarryCause::{PageMove, Sync};
        for (cause, to, open_in_dest, replaces) in [
            (PageMove, Webkit, false, true),
            (PageMove, Webkit, true, false),
            (PageMove, Chromium, false, false),
            (Sync, Webkit, false, false),
            (Sync, Chromium, false, false),
        ] {
            for newer in [false, true] {
                let wins = cause.source_wins(newer, to, open_in_dest, "app.test");
                let within = if replaces {
                    vec!["app.test".to_owned()]
                } else {
                    vec![]
                };
                assert_eq!(
                    wins.both_present_within, within,
                    "{cause:?} {to:?} {open_in_dest}"
                );
                assert_eq!(wins.one_side_missing, newer);
            }
        }

        let wins = PageMove.source_wins(false, Webkit, false, "app.test");
        let on = |d: &str, v: &str| domain_cookie(d, "sid", v);
        for (domain, carried) in [
            ("app.test", true),
            (".app.test", true),
            ("www.app.test", true),
            ("accounts.hop.test", false),
            (".hop.test", false),
        ] {
            let (chromium, webkit) = (on(domain, "signed-in"), on(domain, "signed-out"));
            for (base, conflicts) in [(Base::new(), 1), (cookie_base(from_ref(&chromium)), 0)] {
                let m = merge_site_cookies(
                    from_ref(&chromium),
                    from_ref(&webkit),
                    &base,
                    &mut BTreeMap::new(),
                    now_ms() / 1000.0,
                    wins.clone(),
                    Webkit,
                    |_| false,
                );
                let put = if carried {
                    vec![(cookie_key(&chromium), chromium.clone())]
                } else {
                    vec![]
                };
                assert_eq!((m.put, m.conflicts), (put, conflicts), "{domain}");
            }
        }
    }

    #[test]
    fn moving_a_signed_out_webkit_page_to_chromium_keeps_the_chromium_sign_in() {
        let h = Harness::new("move-signed-out-to-chromium");
        let (session, _) = signed_out_webkit_copy();
        h.set_cookies(vec![session]);
        h.accept(&[]);
        let move_page = h
            .app
            .carry_sign_in(&h.tab, "https://app.test", Chromium, None);
        let carried = block_on(move_page);
        assert_eq!(carried, 0);
        assert!(!h.sent_same_sites().contains_key("NetflixId"));
    }

    #[test]
    fn the_ledger_tracks_sites_and_round_trips() {
        let mut l = Ledger::new();
        let t = |l: &mut Ledger, ts, o| touch(l, "", "a.com", Chromium, ts, o);
        assert!(t(&mut l, 10_000.0, Some("https://a.com")) && !t(&mut l, 11_000.0, None));
        assert!(add_hop(&mut l, "", "a.com", "login.b.com"));
        assert!(needs_carry(Some(&l[""].sites["a.com"]), Webkit, false));
        site_entry(&mut l, "", "a.com")
            .carried
            .set(Webkit, 20_000.0);
        let e = l[""].sites["a.com"].clone();
        assert!(!needs_carry(Some(&e), Webkit, false) && needs_carry(Some(&e), Webkit, true));
        l.get_mut("")
            .unwrap()
            .cookies
            .insert("x\u{1}a.com\u{1}/".into(), "f|s".into());
        let back = read_ledger(&ledger_json(&l));
        assert!(back[""].sites["a.com"].hops == ["login.b.com"] && back[""].cookies.is_empty());
        assert!(source_is_newer(Some(&e), Webkit, false, false));
        assert!(!source_is_newer(Some(&e), Chromium, false, false));
    }
}
