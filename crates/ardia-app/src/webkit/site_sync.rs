mod navigation;

pub use ardia_webkit::site_sync::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::model::PageEngine;
use ardia_state::{ProfileId, TabId};
use futures::FutureExt as _;
use futures::future::LocalBoxFuture;
use parking_lot::Mutex;

use super::site_data::{
    self, Base, CarryPriority, PageCookie, bare_domain, cookie_reaches_host, domain_of_key,
    host_of_origin, site_of_host, touch, web_origin, with_ledger,
};
use super::site_gate;
use super::telemetry::{self, SiteDataCarry, SiteDataSkip};
use crate::coordinator::AppCoordinator;
use crate::counted::{Counted, Token, token};

struct ObservedDeletion {
    at: Instant,
    fingerprint: String,
    grants: Arc<HashMap<String, u64>>,
}

struct CookieSnapshot {
    epoch: u64,
    keys: Base,
    prints: Prints,
}

#[derive(Default)]
struct CookieObservations {
    writing_domains: HashMap<String, usize>,
    refreshing_domains: HashSet<String>,
    queued_domains: HashSet<String>,
    snapshot: Option<CookieSnapshot>,
    in_flight: Option<u64>,
    pending: Option<Counted<CookieObservation>>,
    deletions: BTreeMap<String, ObservedDeletion>,
    unconfirmed_deletions: BTreeMap<String, ObservedDeletion>,
}

struct CookieObservation {
    epoch: u64,
    grants: HashMap<String, u64>,
    announce: bool,
}

impl CookieObservation {
    fn include(&mut self, other: &Self) {
        if self.epoch == other.epoch {
            self.grants.extend(
                other
                    .grants
                    .iter()
                    .map(|(origin, grant)| (origin.clone(), *grant)),
            );
            self.announce |= other.announce;
        }
    }

    fn fingerprint(
        self,
        at: Instant,
        cookies: &[PageCookie],
        grants_at_snapshot: HashMap<String, u64>,
    ) -> CookieUpdate {
        CookieUpdate {
            snapshot: CookieSnapshot {
                epoch: self.epoch,
                keys: cookie_fingerprints(cookies),
                prints: fingerprints(cookies),
            },
            observation: self,
            at,
            grants_at_snapshot,
        }
    }
}

struct CookieUpdate {
    observation: CookieObservation,
    at: Instant,
    snapshot: CookieSnapshot,
    grants_at_snapshot: HashMap<String, u64>,
}

impl CookieObservations {
    fn request(&mut self, observation: CookieObservation) -> Option<CookieObservation> {
        if self.in_flight.is_none() {
            self.in_flight = Some(observation.epoch);
            return Some(observation);
        }
        if let Some(pending) = &mut self.pending
            && pending.get().epoch == observation.epoch
        {
            pending.get_mut().include(&observation);
        } else {
            self.pending = Some(Counted::new(observation));
        }
        None
    }

    fn finish(&mut self, epoch: u64) -> Option<Counted<CookieObservation>> {
        let next = self.pending.take().filter(|next| next.get().epoch == epoch);
        self.in_flight = next.as_ref().map(|next| next.get().epoch);
        self.refreshing_domains = std::mem::take(&mut self.queued_domains);
        next
    }

    fn queued_grants(&self, epoch: u64) -> HashMap<String, u64> {
        self.pending
            .as_ref()
            .map(Counted::get)
            .filter(|pending| pending.epoch == epoch)
            .map_or_else(HashMap::new, |pending| pending.grants.clone())
    }

    fn settle(&mut self, update: CookieUpdate, current: &HashMap<String, u64>) -> Vec<String> {
        let CookieUpdate {
            observation,
            at,
            snapshot,
            grants_at_snapshot,
        } = update;
        let before = self.snapshot.replace(snapshot);
        let Some(before) = before else {
            return Vec::new();
        };
        let snapshot = self.snapshot.as_ref().unwrap();
        let mut changed = if observation.announce {
            changed_domains(&before.prints, &snapshot.prints)
        } else {
            Vec::new()
        };
        let muted = |domain: &str| {
            self.writing_domains.contains_key(domain)
                || self.refreshing_domains.contains(domain)
                || self.queued_domains.contains(domain)
        };
        changed.retain(|domain| !muted(domain));
        if before.epoch != snapshot.epoch {
            self.deletions.clear();
            self.unconfirmed_deletions.clear();
            return changed;
        }
        self.deletions.retain(|key, deletion| {
            !snapshot.keys.contains_key(key)
                && at.saturating_duration_since(deletion.at) < RECENT_WEBKIT_VISIT
        });

        let pending = self
            .pending
            .as_mut()
            .map(Counted::get_mut)
            .filter(|pending| pending.epoch == snapshot.epoch);
        let grants = Arc::new(observation.grants);
        let hosts: Vec<_> = grants.keys().map(|origin| host_of_origin(origin)).collect();
        let pending = pending.map(|next| {
            let mut queued = grants_at_snapshot;
            retain_unchanged_grants(&mut queued, &next.grants);
            let hosts: Vec<_> = queued.keys().map(|origin| host_of_origin(origin)).collect();
            (Arc::new(queued), hosts)
        });

        let shared_grants = pending.as_ref().map_or_else(
            || grants.clone(),
            |(queued, _)| {
                let mut shared = (*grants).clone();
                shared.extend(
                    queued
                        .iter()
                        .map(|(origin, grant)| (origin.clone(), *grant)),
                );
                Arc::new(shared)
            },
        );

        let awaiting_confirmation = std::mem::take(&mut self.unconfirmed_deletions);
        for (key, fingerprint) in before.keys {
            if snapshot.keys.contains_key(&key) {
                continue;
            }
            let domain = domain_of_key(&key);
            if muted(domain.trim_matches('.')) {
                continue;
            }
            if hosts.iter().any(|host| cookie_reaches_host(domain, host)) {
                changed.push(bare_domain(domain));
                self.deletions.insert(
                    key,
                    ObservedDeletion {
                        at,
                        fingerprint,
                        grants: shared_grants.clone(),
                    },
                );
            } else if let Some((queued, hosts)) = &pending
                && hosts.iter().any(|host| cookie_reaches_host(domain, host))
            {
                self.unconfirmed_deletions.insert(
                    key,
                    ObservedDeletion {
                        at,
                        fingerprint,
                        grants: queued.clone(),
                    },
                );
            }
        }
        for (key, deletion) in awaiting_confirmation {
            let domain = domain_of_key(&key);
            if !muted(domain.trim_matches('.'))
                && !snapshot.keys.contains_key(&key)
                && at.saturating_duration_since(deletion.at) < RECENT_WEBKIT_VISIT
                && deletion.grants.iter().any(|(origin, grant)| {
                    current.get(origin) == Some(grant)
                        && cookie_reaches_host(domain, &host_of_origin(origin))
                })
            {
                changed.push(bare_domain(domain));
                self.deletions.insert(key, deletion);
            }
        }
        changed.sort_unstable();
        changed.dedup();
        changed.truncate(MAX_CHANGED_DOMAINS);
        changed
    }
}

#[derive(Default)]
struct SyncState {
    trails: HashMap<TabId, Vec<(String, f64)>>,
    hooked: bool,
    next_timer: u64,
    timers: HashMap<String, u64>,
    observations: HashMap<String, CookieObservations>,
    tab_urls: HashMap<TabId, String>,
}

static SYNC: Mutex<Option<SyncState>> = Mutex::new(None);

fn with_sync<T>(run: impl FnOnce(&mut SyncState) -> T) -> T {
    let mut guard = SYNC.lock();
    run(guard.get_or_insert_with(SyncState::default))
}

pub(super) fn until_carried(key: site_data::CarryKey) -> LocalBoxFuture<'static, SiteDataCarry> {
    async move {
        let began = Instant::now();
        while site_data::carry_under_way(&key) && began.elapsed() < site_data::CARRY_DEADLINE {
            if sleeper(UNDER_WAY_POLL).await.is_err() {
                break;
            }
        }
        SiteDataCarry::default()
    }
    .boxed_local()
}

fn carry_key(profile: &str, site: &str, to: PageEngine) -> String {
    format!("{profile}|{site}|{to:?}")
}

#[cfg(test)]
pub(super) fn scheduled(profile: &str, site: &str, to: PageEngine) -> bool {
    with_sync(|sync| sync.timers.contains_key(&carry_key(profile, site, to)))
}

#[derive(Clone)]
pub(super) struct WebKitStoreBinding {
    pub(super) store: String,
    owner: Option<(ProfileId, u64)>,
    page: Option<site_gate::Owner>,
    pub(super) epoch: u64,
}

impl WebKitStoreBinding {
    pub(super) fn new(app: &AppCoordinator, store: String, owner: Option<ProfileId>) -> Self {
        let epoch = site_data::clear_epoch(&store);
        let owner = owner.map(|owner| {
            let binding_epoch = app.webkit_profile_binding_epoch(&owner);
            (owner, binding_epoch)
        });
        Self {
            store,
            owner,
            page: None,
            epoch,
        }
    }

    pub(super) fn owner_id(&self) -> Option<&ProfileId> {
        self.owner.as_ref().map(|(owner, _)| owner)
    }

    pub(super) fn is_current(&self, app: &AppCoordinator) -> bool {
        self.store_is_current(app)
            && self
                .page
                .as_ref()
                .is_none_or(|page| super::page::generation(&page.tab) == Some(page.generation))
    }

    pub(super) fn store_is_current(&self, app: &AppCoordinator) -> bool {
        site_data::clear_epoch(&self.store) == self.epoch
            && match &self.owner {
                Some((owner, epoch)) => {
                    app.webkit_profile_binding_epoch(owner) == *epoch
                        && app.store().read(|state| {
                            state
                                .profiles
                                .get(owner)
                                .is_some_and(|profile| profile.engine_profile() == self.store)
                        })
                }
                None => app.webkit_cookie_profile_exists(&self.store),
            }
    }
}

pub(super) struct WebKitCookieWrite<'a> {
    app: &'a AppCoordinator,
    profile: &'a str,
    domains: HashSet<String>,
}

impl Drop for WebKitCookieWrite<'_> {
    fn drop(&mut self) {
        if self.domains.is_empty() {
            return;
        }
        with_sync(|sync| {
            let Some(book) = sync.observations.get_mut(self.profile) else {
                return;
            };
            for domain in self.domains.drain() {
                let Some(count) = book.writing_domains.get_mut(&domain) else {
                    continue;
                };
                *count -= 1;
                if *count == 0 {
                    book.writing_domains.remove(&domain);
                    if book.in_flight.is_some() {
                        book.queued_domains.insert(domain);
                    } else {
                        book.refreshing_domains.insert(domain);
                    }
                }
            }
        });
        self.app
            .queue_cookie_observation(self.profile.to_owned(), false);
    }
}

impl AppCoordinator {
    pub(super) fn begin_webkit_cookie_write<'a>(
        &'a self,
        profile: &'a str,
        domains: HashSet<String>,
    ) -> WebKitCookieWrite<'a> {
        if !domains.is_empty() {
            with_sync(|sync| {
                let book = sync.observations.entry(profile.to_owned()).or_default();
                for domain in &domains {
                    *book.writing_domains.entry(domain.clone()).or_default() += 1;
                }
            });
        }
        WebKitCookieWrite {
            app: self,
            profile,
            domains,
        }
    }

    fn webkit_profile_binding_epoch(&self, profile: &ProfileId) -> u64 {
        self.bridge
            .lock()
            .webkit
            .profile_binding_epochs
            .get(profile)
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn advance_webkit_profile_binding_epoch(&self, profile: &ProfileId) {
        *self
            .bridge
            .lock()
            .webkit
            .profile_binding_epochs
            .entry(profile.clone())
            .or_default() += 1;
    }

    pub(crate) fn note_webkit_commit(&self, tab: &TabId, profile: &str, url: &str) {
        let next = web_origin(url).map(|origin| (profile.to_owned(), origin));
        self.bridge
            .lock()
            .webkit
            .committed_sites
            .note(tab, next, Instant::now());
    }

    pub(crate) fn finish_webkit_load(&self, tab: &TabId) {
        self.bridge
            .lock()
            .webkit
            .committed_sites
            .finish_load(tab, Instant::now());
    }

    pub(crate) fn leave_webkit_site(&self, tab: &TabId) {
        let now = Instant::now();
        let mut bridge = self.bridge.lock();
        bridge.webkit.committed_sites.note(tab, None, now);
        bridge.webkit.committed_sites.finish_load(tab, now);
    }

    pub(super) fn active_webkit_origins_with_checked_data(
        &self,
        profile: &str,
    ) -> HashMap<String, u64> {
        self.bridge
            .lock()
            .webkit
            .committed_sites
            .active_origins(profile)
    }

    pub(crate) fn webkit_origins_with_checked_data(&self, profile: &str) -> HashMap<String, u64> {
        self.bridge
            .lock()
            .webkit
            .committed_sites
            .origins(profile, Instant::now())
    }

    pub(crate) fn webkit_restore_revision(&self, profile: &str) -> u64 {
        self.bridge.lock().webkit.committed_sites.revision(profile)
    }

    pub(super) fn revoke_webkit_restore(&self, profile: &str, origin: &str) -> u64 {
        self.bridge
            .lock()
            .webkit
            .committed_sites
            .revoke_checked(profile, origin)
    }

    pub(crate) fn note_webkit_restored(&self, profile: &str, origins: Vec<String>, revision: u64) {
        self.bridge.lock().webkit.committed_sites.record_checked(
            profile,
            origins,
            revision,
            Instant::now(),
        );
    }

    fn carries_site_data_in_background(&self) -> bool {
        background_carry_enabled(&self.store().snapshot().settings)
    }

    pub(super) fn carry_in_background(
        self: &Arc<Self>,
        binding: WebKitStoreBinding,
        site: String,
        to: PageEngine,
        origin: Option<String>,
    ) -> LocalBoxFuture<'static, SiteDataCarry> {
        let deadline = self.clock_now() + site_data::CARRY_DEADLINE;
        let carry = self.carry_for_sync(
            binding,
            site,
            to,
            origin,
            CarryPriority::Background(deadline),
        );
        site_data::with_deadline(carry, site_data::CARRY_DEADLINE, SiteDataCarry::default())
            .boxed_local()
    }

    fn carry_for_sync(
        self: &Arc<Self>,
        binding: WebKitStoreBinding,
        site: String,
        to: PageEngine,
        origin: Option<String>,
        priority: CarryPriority,
    ) -> LocalBoxFuture<'static, SiteDataCarry> {
        let weak = self.weak();
        let still = std::rc::Rc::new(move || {
            weak.upgrade()
                .is_some_and(|app| app.carries_site_data_in_background())
        });
        self.carry_site_while(
            binding,
            site,
            site_data::CarryRoute {
                to,
                cause: site_data::CarryCause::Sync,
            },
            origin,
            Some(still),
            priority,
        )
    }

    fn site_sync_later(
        &self,
        token: Token,
        delay: Duration,
        job: impl FnOnce(&AppCoordinator) + Send + 'static,
    ) {
        self.later_under("ardia-site-sync", token, delay, job);
    }

    #[cfg(test)]
    pub(crate) fn hook_site_gate_here(&self) {
        with_sync(|sync| sync.hooked = false);
        self.sync_site_data_watch();
    }

    pub(crate) fn sync_site_data_watch(&self) {
        site_gate::set_watching(self.offers_webkit() && self.carries_site_data_in_background());
        let first = with_sync(|sync| !std::mem::replace(&mut sync.hooked, true));
        if !first {
            return;
        }
        let me = self.weak();
        site_gate::set_hook(Some(Arc::new(move |id, profile, origin, owner| {
            let Some(coordinator) = me.upgrade() else {
                return;
            };
            let load = token();
            let began = Instant::now();
            coordinator.post_under(load, move |c| {
                c.on_site_gate(id, profile, origin, owner, began)
            });
        })));
    }

    fn on_site_gate(
        &self,
        id: String,
        profile: String,
        origin: String,
        owner: Option<site_gate::Owner>,
        began: Instant,
    ) {
        if owner
            .as_ref()
            .is_some_and(|owner| super::page::generation(&owner.tab) != Some(owner.generation))
        {
            site_gate::release(&id);
            return;
        }
        let Some(me) = self.weak().upgrade() else {
            site_gate::release(&id);
            return;
        };
        let owner_profile = if let Some(owner) = &owner {
            let Some(profile) = self
                .store()
                .read(|state| state.tabs.get(&owner.tab).map(|tab| tab.profile_id.clone()))
            else {
                site_gate::release(&id);
                return;
            };
            Some(profile)
        } else {
            None
        };
        let mut binding = WebKitStoreBinding::new(self, profile, owner_profile);
        binding.page = owner;
        let timeout = crate::counted::sleep_under(
            "ardia-site-data-gate",
            site_gate::GATE_DEADLINE.saturating_sub(began.elapsed()),
        );
        self.spawn_under(token(), async move {
            me.run_site_gate(binding, origin, began, timeout, || site_gate::release(&id))
                .await;
        });
    }

    pub(super) async fn run_site_gate(
        &self,
        binding: WebKitStoreBinding,
        origin: String,
        began: Instant,
        timeout: impl Future,
        proceed: impl FnOnce(),
    ) {
        let work = async {
            if !self
                .begin_webkit_preflight(&binding, &origin, began + site_gate::GATE_DEADLINE)
                .await
            {
                return None;
            }
            self.watch_webkit_cookies(&binding.store);
            let preflight_began = Instant::now();
            let carry = self
                .prepare_webkit_load(binding, origin, |host| self.learn_domains(vec![host]))
                .await?;
            let left = site_gate::CARRY_DEADLINE.saturating_sub(preflight_began.elapsed());
            Some(site_data::with_deadline(carry.map(|_| true), left, false).await)
        }
        .fuse();
        let done = {
            let timeout = timeout.fuse();
            futures::pin_mut!(work, timeout);
            futures::select_biased! {
                _ = timeout => Some(false),
                done = work => done,
            }
        };
        let elapsed = began.elapsed();
        proceed();
        telemetry::note_site_data_gate(
            elapsed.as_secs_f64() * 1000.0,
            done.is_some(),
            done == Some(false),
        );
        log::debug!("a WebKit load waited {elapsed:?} for its site data");
    }

    pub(super) async fn begin_webkit_preflight(
        &self,
        binding: &WebKitStoreBinding,
        origin: &str,
        expires: Instant,
    ) -> bool {
        let _turn = site_data::enter_storage_write_lane(&binding.store, origin).await;
        if Instant::now() >= expires
            || !self.carries_site_data_in_background()
            || !binding.is_current(self)
        {
            return false;
        }
        self.bridge.lock().webkit.committed_sites.begin_load(
            binding.page.as_ref().map(|owner| &owner.tab),
            &binding.store,
            origin,
            Instant::now(),
        );
        true
    }

    fn prepare_webkit_load(
        &self,
        binding: WebKitStoreBinding,
        origin: String,
        learn: impl FnOnce(String) -> LocalBoxFuture<'static, ()>,
    ) -> LocalBoxFuture<'static, Option<LocalBoxFuture<'static, SiteDataCarry>>> {
        let Some(me) = self.weak().upgrade() else {
            return futures::future::ready(None).boxed_local();
        };
        if !self.carries_site_data_in_background()
            || !binding.is_current(self)
            || web_origin(&origin).is_none()
        {
            return futures::future::ready(None).boxed_local();
        }
        let host = host_of_origin(&origin);
        let learn = learn(host.clone());
        async move {
            learn.await;
            if !me.carries_site_data_in_background() || !binding.is_current(&me) {
                return None;
            }
            let profile = &binding.store;
            if !site_data::knows_host(&host) {
                telemetry::note_site_data_skip(SiteDataSkip::SiteUnresolved);
            }
            let site = site_of_host(&host);
            if site.is_empty() {
                return None;
            }
            let data_dir = me.config().data_dir.clone();
            let open = me.open_in(profile, &site, PageEngine::Chromium);
            let wanted = with_ledger(data_dir.as_deref(), |ledger| {
                needs_webkit_preflight(ledger.get(profile), &site, &origin, open)
            });
            if !wanted {
                let changed = with_ledger(data_dir.as_deref(), |ledger| {
                    touch(
                        ledger,
                        profile,
                        &site,
                        PageEngine::Webkit,
                        site_data::now_ms(),
                        Some(&origin),
                    )
                });
                if changed {
                    site_data::save_soon();
                }
                return None;
            }
            Some(me.carry_for_sync(
                binding,
                site,
                PageEngine::Webkit,
                Some(origin),
                CarryPriority::Foreground,
            ))
        }
        .boxed_local()
    }

    pub(crate) fn carry_soon(&self, profile: &str, site: &str, to: PageEngine, delay: Duration) {
        if !self.carries_site_data_in_background() || !self.webkit_cookie_profile_exists(profile) {
            return;
        }
        let key = carry_key(profile, site, to);
        let id = with_sync(|sync| {
            sync.next_timer += 1;
            let id = sync.next_timer;
            sync.timers.insert(key.clone(), id);
            id
        });
        let profile = profile.to_owned();
        let site = site.to_owned();
        let epoch = site_data::clear_epoch(&profile);
        self.site_sync_later(token(), delay, move |c| {
            if site_data::clear_epoch(&profile) != epoch {
                with_sync(|sync| {
                    if sync.timers.get(&key) == Some(&id) {
                        sync.timers.remove(&key);
                    }
                });
                return;
            }
            let due = with_sync(|sync| {
                if sync.timers.get(&key) == Some(&id) {
                    sync.timers.remove(&key);
                    true
                } else {
                    false
                }
            });
            if !due {
                return;
            }
            if !c.carries_site_data_in_background() {
                return;
            }
            if let Some(me) = c.weak().upgrade() {
                log::debug!("carrying {site}'s sign-ins to {to:?} in the background");
                let binding = WebKitStoreBinding {
                    store: profile,
                    owner: None,
                    page: None,
                    epoch,
                };
                let carry = me.carry_in_background(binding, site, to, None);
                c.spawn_under(token(), async move {
                    carry.await;
                });
            }
        });
    }

    fn webkit_cookie_profile_exists(&self, profile: &str) -> bool {
        self.store().read(|state| {
            state
                .profiles
                .values()
                .any(|entry| entry.engine_profile() == profile)
        })
    }

    fn unwatch_cookie_profile(profile: &str) {
        #[cfg(test)]
        COOKIE_UNWATCH_FIXTURE.with(|fixture| {
            if let Some(unwatch) = fixture.borrow_mut().as_mut() {
                unwatch(profile);
            }
        });
        native::unwatch(profile);
    }

    pub(crate) fn forget_webkit_cookie_profile(&self, profile: &str) {
        if self.webkit_cookie_profile_exists(profile) {
            return;
        }
        site_data::invalidate_profile_epoch(profile);
        with_sync(|sync| {
            sync.observations.remove(profile);
        });
        if self.on_main_thread() {
            Self::unwatch_cookie_profile(profile);
        } else {
            let profile = profile.to_owned();
            self.post(move |c| {
                if !c.webkit_cookie_profile_exists(&profile) {
                    Self::unwatch_cookie_profile(&profile);
                }
            });
        }
    }

    fn request_cookie_observation(
        &self,
        profile: &str,
        announce: bool,
    ) -> Option<CookieObservation> {
        let observation = CookieObservation {
            epoch: site_data::clear_epoch(profile),
            grants: if announce {
                self.active_webkit_origins_with_checked_data(profile)
            } else {
                HashMap::new()
            },
            announce,
        };
        with_sync(|sync| {
            if !self.webkit_cookie_profile_exists(profile) {
                return None;
            }
            sync.observations
                .entry(profile.to_owned())
                .or_default()
                .request(observation)
        })
    }

    fn queued_cookie_grants(&self, profile: &str, epoch: u64) -> Option<HashMap<String, u64>> {
        with_sync(|sync| {
            let book = sync.observations.get(profile)?;
            (book.in_flight == Some(epoch)).then(|| book.queued_grants(epoch))
        })
    }

    fn finish_cookie_observation(
        &self,
        profile: &str,
        read_epoch: u64,
        update: Option<CookieUpdate>,
    ) -> Option<(Vec<String>, Option<Counted<CookieObservation>>)> {
        let epoch = site_data::clear_epoch(profile);
        let current = self.webkit_origins_with_checked_data(profile);
        let update = update
            .filter(|update| update.observation.epoch == epoch)
            .map(|mut update| {
                retain_unchanged_grants(&mut update.observation.grants, &current);
                update
            });
        with_sync(|sync| {
            let book = sync.observations.get_mut(profile)?;
            if book.in_flight != Some(read_epoch) {
                return None;
            }
            let changed = update.map_or_else(Vec::new, |update| book.settle(update, &current));
            Some((changed, book.finish(epoch)))
        })
    }

    fn settle_webkit_cookies(
        &self,
        profile: &str,
        read_epoch: u64,
        update: Option<CookieUpdate>,
        schedule_carry: bool,
    ) {
        let Some((changed, next)) = self.finish_cookie_observation(profile, read_epoch, update)
        else {
            return;
        };
        if !changed.is_empty() && schedule_carry {
            log::debug!("WebKit cookies changed for {} domains", changed.len());
            self.on_site_cookies_changed(profile.to_owned(), changed);
        }
        if let Some(next) = next {
            next.run(|observation| self.refresh_webkit_cookies(profile.to_owned(), observation));
        }
    }

    pub(super) fn observed_cookie_deletions(
        &self,
        profile: &str,
        epoch: u64,
        base: &Base,
        current: &HashMap<String, u64>,
    ) -> HashMap<String, Arc<HashMap<String, u64>>> {
        let now = Instant::now();
        with_sync(|sync| {
            let Some(book) = sync.observations.get_mut(profile) else {
                return HashMap::new();
            };
            if book
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| snapshot.epoch != epoch)
            {
                return HashMap::new();
            }
            book.deletions.retain(|_, deletion| {
                now.saturating_duration_since(deletion.at) < RECENT_WEBKIT_VISIT
            });
            book.deletions
                .iter()
                .filter(|(key, deletion)| {
                    base.get(*key) == Some(&deletion.fingerprint)
                        && deletion.grants.iter().any(|(origin, grant)| {
                            current.get(origin) == Some(grant)
                                && cookie_reaches_host(domain_of_key(key), &host_of_origin(origin))
                        })
                })
                .map(|(key, deletion)| (key.clone(), deletion.grants.clone()))
                .collect()
        })
    }

    #[cfg(test)]
    pub(super) fn hold_cookie_observation<'a>(
        &'a self,
        profile: &'a str,
        schedule_carry: bool,
    ) -> impl FnOnce(&[PageCookie]) + 'a {
        let observation = self.request_cookie_observation(profile, true).unwrap();
        move |cookies| {
            let epoch = observation.epoch;
            let Some(queued_grants) = self.queued_cookie_grants(profile, epoch) else {
                return;
            };
            let update = observation.fingerprint(Instant::now(), cookies, queued_grants);
            self.settle_webkit_cookies(profile, epoch, Some(update), schedule_carry);
        }
    }

    fn on_site_cookies_changed(&self, profile: String, domains: Vec<String>) {
        if !self.carries_site_data_in_background() {
            return;
        }
        let bare: Vec<String> = domains.iter().map(|d| bare_domain(d)).collect();
        let learn = self.learn_domains(bare.clone());
        let me = self.weak();
        self.spawn_under(token(), async move {
            learn.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let data_dir = me.config().data_dir.clone();
            let resolved: Vec<String> = bare.iter().map(|domain| site_of_host(domain)).collect();
            let sites = with_ledger(data_dir.as_deref(), |ledger| {
                known_sites(ledger, &profile, &resolved)
            });
            log::trace!("{bare:?} changed in {profile:?}, pushing {sites:?}");
            for site in sites {
                me.carry_soon(
                    &profile,
                    &site,
                    PageEngine::Chromium,
                    CHANGE_DEBOUNCE + PUSH_DELAY,
                );
            }
        });
    }

    pub(crate) fn watch_webkit_cookies(&self, profile: &str) {
        if !self.carries_site_data_in_background()
            || site_gate::private_profile(profile)
            || !self.webkit_cookie_profile_exists(profile)
        {
            return;
        }
        if native::watch(self.weak(), profile) {
            self.queue_cookie_observation(profile.to_owned(), false);
        }
    }

    pub(super) fn queue_cookie_observation(&self, profile: String, announce: bool) {
        if let Some(observation) = self.request_cookie_observation(&profile, announce) {
            self.refresh_webkit_cookies(profile, observation);
        }
    }

    fn refresh_webkit_cookies(&self, profile: String, observation: CookieObservation) {
        if !self.webkit_cookie_profile_exists(&profile) {
            return;
        }
        let me = self.weak();
        let reading = profile.clone();
        let refresh = token();
        let epoch = observation.epoch;
        if native::read_all(&reading, move |cookies| {
            if let Some(coordinator) = me.upgrade() {
                let at = Instant::now();
                let Some(queued_grants) = coordinator.queued_cookie_grants(&profile, epoch) else {
                    return;
                };
                let posted = refresh.clone();
                let fallback = profile.clone();
                let app = coordinator.clone();
                let spawned =
                    crate::counted::thread_under("ardia-cookie-fingerprints", refresh, move || {
                        let update = observation.fingerprint(at, &cookies, queued_grants);
                        app.post_under(posted, move |c| {
                            c.settle_webkit_cookies(&profile, epoch, Some(update), true);
                        });
                    });
                if let Err(problem) = spawned {
                    coordinator.settle_webkit_cookies(&fallback, epoch, None, true);
                    log::debug!("cookie fingerprints didn't start: {problem}");
                }
            }
        }) {
            return;
        }
        self.settle_webkit_cookies(&reading, epoch, None, true);
    }
}

#[cfg(test)]
type CookieUnwatchFixture = Box<dyn FnMut(&str)>;

#[cfg(test)]
thread_local! {
    static COOKIE_UNWATCH_FIXTURE: std::cell::RefCell<Option<CookieUnwatchFixture>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
mod tests {
    use super::site_data::{Ledger, cookie_fingerprint, cookie_key};
    use super::*;
    use crate::webkit::site_data::{SiteEntry, merge_into};
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::settings::{EngineMode, Settings};
    use ardia_state::{Action, BrowserState, BrowserStore};
    use futures::channel::oneshot;
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::rc::Rc;
    use std::task::Context;

    const Z: Duration = Duration::ZERO;
    type WatchMap = Rc<RefCell<HashMap<usize, CookieStoreWatch<i32>>>>;
    type Preflight = (
        oneshot::Sender<()>,
        LocalBoxFuture<'static, Option<LocalBoxFuture<'static, SiteDataCarry>>>,
    );

    fn cookie(domain: &str, name: &str, value: &str) -> PageCookie {
        serde_json::from_value(serde_json::json!({
            "name": name, "value": value, "domain": domain, "path": "/", "expires": 1_900_000_000.0
        }))
        .expect("cookie")
    }

    fn observer_app(profiles: &[&str]) -> Arc<AppCoordinator> {
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let id_gen = IdGen::with_launch(profiles[0]);
        let store = Arc::new(BrowserStore::in_memory(state, id_gen));
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        for &name in profiles {
            let act = Action::CreateProfileAs {
                id: ProfileId::new(name),
                name: name.into(),
                color: None,
                icon: None,
            };
            app.dispatch_action(act).unwrap();
        }
        app
    }

    fn delete_profile(app: &AppCoordinator, p: &str) {
        let act = Action::DeleteProfile {
            profile: ProfileId::new(p),
        };
        app.dispatch_action(act).unwrap();
    }

    fn share_profile(app: &AppCoordinator, p: &str, with: &str) {
        let act = Action::ShareProfileData {
            profile: ProfileId::new(p),
            with: ProfileId::new(with),
        };
        app.dispatch_action(act).unwrap();
    }

    fn ledger_has_site(profile: &str, host: &str) -> bool {
        with_ledger(None, |l| {
            l.get(profile).is_some_and(|e| e.sites.contains_key(host))
        })
    }

    fn grants(pairs: &[(&str, u64)]) -> HashMap<String, u64> {
        pairs.iter().map(|&(k, v)| (k.into(), v)).collect()
    }

    fn obs(epoch: u64, pairs: &[(&str, u64)]) -> CookieObservation {
        CookieObservation {
            epoch,
            grants: grants(pairs),
            announce: true,
        }
    }

    fn seeded_obs(now: Instant, ck: &PageCookie, g: &HashMap<String, u64>) -> CookieObservations {
        let mut book = CookieObservations::default();
        let base = book.request(obs(0, &[])).unwrap();
        let update = base.fingerprint(now, std::slice::from_ref(ck), HashMap::new());
        book.settle(update, g);
        assert!(book.finish(0).is_none());
        book
    }

    struct Unwatch(WatchMap, Rc<RefCell<Vec<i32>>>);

    impl Unwatch {
        fn new() -> Self {
            let (w, d): (WatchMap, Rc<RefCell<Vec<i32>>>) = Default::default();
            let (wc, dc) = (w.clone(), d.clone());
            COOKIE_UNWATCH_FIXTURE.with(|f| {
                f.replace(Some(Box::new(move |p| {
                    if let Some(s) = unwatch_cookie_store(&mut wc.borrow_mut(), p) {
                        dc.borrow_mut().push(s);
                    }
                })));
            });
            Self(w, d)
        }

        fn watch(&self, key: usize, p: &str, store: i32) -> (bool, bool) {
            watch_cookie_store(&mut self.0.borrow_mut(), key, p, || store)
        }
    }

    impl Drop for Unwatch {
        fn drop(&mut self) {
            COOKIE_UNWATCH_FIXTURE.with(|f| f.take());
        }
    }

    fn start_in_flight(app: &AppCoordinator, p: &str) -> (u64, CookieUpdate) {
        app.hold_cookie_observation(p, false)(&[cookie("app.test", "login", "signed-in")]);
        let active = app.request_cookie_observation(p, true).unwrap();
        let epoch = active.epoch;
        assert!(app.request_cookie_observation(p, true).is_none());
        with_sync(|s| {
            assert!(s.observations[p].snapshot.is_some() && s.observations[p].pending.is_some())
        });
        let queued = app.queued_cookie_grants(p, epoch).unwrap();
        (epoch, active.fingerprint(Instant::now(), &[], queued))
    }

    fn start_preflight(app: &AppCoordinator, binding: WebKitStoreBinding, host: &str) -> Preflight {
        let (reply, lookup) = oneshot::channel();
        let expected = host.to_owned();
        let mut prepare = app.prepare_webkit_load(binding, format!("https://{host}"), move |req| {
            assert_eq!(req, expected);
            async move {
                lookup.await.unwrap();
                site_data::remember_domain(&expected, &expected);
            }
            .boxed_local()
        });
        let mut cx = Context::from_waker(futures::task::noop_waker_ref());
        assert!(prepare.as_mut().poll(&mut cx).is_pending());
        (reply, prepare)
    }

    struct Visits(WebKitVisits, &'static str, Instant);

    impl Visits {
        fn new(profile: &'static str) -> Self {
            Self(WebKitVisits::default(), profile, Instant::now())
        }

        fn note(&mut self, tab: &str, origin: Option<&str>) {
            let v = origin.map(|o| (self.1.into(), o.into()));
            self.0.note(&TabId::from(tab), v, self.2);
        }

        fn begin(&mut self, tab: &str, origin: &str) {
            let id = TabId::from(tab);
            self.0.begin_load(Some(&id), self.1, origin, self.2);
        }

        fn check(&mut self, origins: &[&str], rev: Option<u64>) {
            let rev = rev.unwrap_or_else(|| self.0.revision(self.1));
            let list = origins.iter().map(|&o| o.into()).collect();
            self.0.record_checked(self.1, list, rev, self.2);
        }

        fn active(&self) -> HashMap<String, u64> {
            self.0.active_origins(self.1)
        }

        fn origins(&self, dt: Duration) -> HashMap<String, u64> {
            self.0.origins(self.1, self.2 + dt)
        }

        fn has(&self, origin: &str, dt: Duration) -> bool {
            self.origins(dt).contains_key(origin)
        }
    }

    #[test]
    fn cookie_observer_detaches_on_delete_and_rebind() {
        let assert_retired = |app: &AppCoordinator, p: &str, epoch, done| {
            assert!(site_data::clear_epoch(p) > epoch);
            let res = app.finish_cookie_observation(p, epoch, Some(done));
            assert!(res.is_none() && !with_sync(|s| s.observations.contains_key(p)));
        };

        let (p, sib) = ("obs-del-1", "obs-del-2");
        let app = observer_app(&[p, sib]);
        let h = Unwatch::new();
        assert_eq!(h.watch(1, p, 42), (true, true));
        assert_eq!(h.watch(1, sib, 42), (true, false));
        let (epoch, done) = start_in_flight(&app, p);
        delete_profile(&app, p);
        assert!(app.queued_cookie_grants(p, epoch).is_none());
        assert_retired(&app, p, epoch, done);
        assert!(app.request_cookie_observation(p, true).is_none() && h.1.borrow().is_empty());
        assert_eq!(h.0.borrow()[&1].profiles(), &HashSet::from([sib.into()]));
        delete_profile(&app, sib);
        assert_eq!(*h.1.borrow(), [42]);
        assert!(h.0.borrow().is_empty());
        drop(h);

        let (p, alias, src) = ("obs-rebind", "obs-rebind-alias", "obs-rebind-src");
        let app = observer_app(&[p, alias, src]);
        share_profile(&app, alias, p);
        let h = Unwatch::new();
        assert_eq!(h.watch(1, p, 42), (true, true));
        assert_eq!(h.watch(2, src, 43), (true, true));
        let binding = WebKitStoreBinding::new(&app, p.into(), Some(ProfileId::new(p)));
        assert!(binding.is_current(&app));
        let (epoch, done) = start_in_flight(&app, p);
        assert_eq!(epoch, binding.epoch);

        share_profile(&app, p, src);
        assert!(!binding.is_current(&app) && site_data::clear_epoch(p) == epoch);
        assert!(with_sync(|s| s.observations[p].snapshot.is_some()) && h.1.borrow().is_empty());

        let act = Action::ShareProfileData {
            profile: ProfileId::new(alias),
            with: ProfileId::new(src),
        };
        app.dispatch_quietly(act).expect("rebind last profile");
        assert_retired(&app, p, epoch, done);
        assert_eq!(*h.1.borrow(), [42]);
        assert_eq!(h.0.borrow()[&2].profiles(), &HashSet::from([src.into()]));
    }

    #[test]
    fn webkit_preflight_abandons_deleted_or_rebound_profiles_before_ledger_or_store_work() {
        for (tag, carry, during) in [
            ("touch", false, true),
            ("read", true, true),
            ("carry", true, false),
        ] {
            let (p, host) = (format!("pf-del-{tag}"), format!("pf-{tag}.example"));
            let app = observer_app(&[&p]);
            if carry {
                let ck = cookie(&host, "login", "signed-in");
                let (k, v) = (cookie_key(&ck), cookie_fingerprint(&ck));
                with_ledger(None, |l| {
                    l.entry(p.clone()).or_default().cookies.insert(k, v)
                });
            }
            let binding = WebKitStoreBinding::new(&app, p.clone(), Some(ProfileId::new(&p)));
            let (reply, prepare) = start_preflight(&app, binding, &host);
            if during {
                delete_profile(&app, &p);
                reply.send(()).unwrap();
                assert!(futures::executor::block_on(prepare).is_none());
            } else {
                reply.send(()).unwrap();
                let task = futures::executor::block_on(prepare).expect("live profile needs carry");
                delete_profile(&app, &p);
                futures::executor::block_on(task);
            }
            assert!(!ledger_has_site(&p, &host));
        }

        let (p, shared, other, host) = ("aba-owner", "aba-shared", "aba-other", "aba.example");
        let app = observer_app(&[p, shared, other]);
        share_profile(&app, p, shared);
        let owner = ProfileId::new(p);
        let binding = WebKitStoreBinding::new(&app, shared.into(), Some(owner.clone()));
        let (store_epoch, bind_epoch) = (binding.epoch, app.webkit_profile_binding_epoch(&owner));
        let (reply, prepare) = start_preflight(&app, binding, host);
        share_profile(&app, p, other);
        share_profile(&app, p, shared);
        assert_eq!(site_data::clear_epoch(shared), store_epoch);
        assert_eq!(app.store().snapshot().engine_profile(&owner), shared);
        assert_eq!(app.webkit_profile_binding_epoch(&owner), bind_epoch + 2);
        reply.send(()).unwrap();
        assert!(futures::executor::block_on(prepare).is_none() && !ledger_has_site(shared, host));
    }

    #[test]
    fn webkit_visits_provisional_commits_respect_revisions_and_peers() {
        let origin = "https://a.test";
        let active_checked = || {
            let mut f = Visits::new("personal");
            f.note("active", Some(origin));
            f.check(&[origin], None);
            f
        };

        let mut f = Visits::new("personal");
        f.note("active", Some(origin));
        f.begin("older", origin);
        let rev = f.0.revision(f.1);
        f.check(&[origin], Some(rev));
        assert!(f.0.provisional_reconciled(&TabId::new("older")) == Some(true));
        f.note("active", None);
        f.begin("newer", origin);
        assert_ne!(f.0.revision(f.1), rev);
        f.note("older", Some(origin));
        assert!(f.active().is_empty() && f.origins(Z).is_empty());

        let mut f = active_checked();
        let mut stale = f.active();
        assert!(stale.contains_key(origin));
        f.begin("loading", origin);
        f.check(&[origin], None);
        f.note("active", None);
        f.note("loading", Some(origin));
        let current = f.active();
        assert!(current.contains_key(origin));
        retain_unchanged_grants(&mut stale, &current);
        assert!(stale.is_empty());

        let mut f = active_checked();
        let old = f.active()[origin];
        f.begin("reconciled", origin);
        f.begin("unchecked", origin);
        f.check(&[origin], None);
        f.begin("unchecked", origin);
        f.note("active", None);
        f.note("unchecked", Some(origin));
        assert!(!f.active().contains_key(origin));
        f.note("reconciled", Some(origin));
        assert_ne!(f.active()[origin], old);
    }

    #[test]
    fn webkit_visits_restoration_cancellation_and_hop_expiry() {
        let (origin, other) = ("https://app.test", "https://other.test");
        let slow = "https://slow.test";

        let mut f = Visits::new("work");
        f.note("reopened", Some(origin));
        f.check(&[origin], Some(0));
        f.note("reopened", None);
        f.begin("reopened", origin);
        f.note("reopened", Some(origin));
        f.check(&[origin], Some(0));
        let cr = Base::from([("session".into(), "retained".into())]);
        let merge = |f: &Visits| {
            let empty = Base::new();
            merge_into(
                &empty,
                &cr,
                &cr,
                String::clone,
                |_, _| true,
                |_| false,
                |_| f.has(origin, Z),
                |_| true,
            )
        };
        assert!(merge(&f).drop.is_empty() && merge(&f).held == 1);
        let rev = f.0.revision(f.1);
        f.0.begin_load(None, "personal", origin, f.2);
        f.check(&[origin], Some(rev));
        assert_eq!(merge(&f).drop.len(), 1);

        let mut f = Visits::new("work");
        f.note("reopened", Some(origin));
        f.note("other", Some(other));
        f.check(&[origin, other], Some(0));
        let sampled = f.origins(Z);
        f.note("reopened", None);
        f.begin("reopened", origin);
        f.check(&[origin], None);
        f.note("reopened", Some(origin));
        let current = f.origins(Z);
        assert!(sampled[origin] != current[origin] && sampled[other] == current[other]);
        f.check(&[origin], None);
        assert_eq!(current, f.origins(Z));

        let mut f = Visits::new("work");
        f.begin("slow", slow);
        f.check(&[slow], None);
        f.2 += RECENT_WEBKIT_VISIT + Duration::from_secs(1);
        f.note("other", Some(other));
        assert!(!f.has(slow, Z));
        f.note("slow", Some(slow));
        assert!(f.has(slow, Z) && f.0.provisional_reconciled(&TabId::from("slow")).is_none());
        f.note("slow", None);
        assert!(f.has(slow, Z) && !f.has(slow, RECENT_WEBKIT_VISIT));

        let mut f = Visits::new("work");
        f.begin("cancelled", slow);
        let rev = f.0.revision(f.1);
        f.check(&[slow], Some(rev));
        f.0.finish_load(&TabId::from("cancelled"), f.2);
        f.check(&[slow], Some(rev));
        f.note("next", Some(slow));
        assert!(!f.has(slow, Z) && f.0.no_provisional_visits());

        let mut f = Visits::new("work");
        f.note("popup", Some("accounts.google.com"));
        f.note("popup", Some("app.test"));
        f.check(&["accounts.google.com", "app.test"], Some(0));
        let sorted = |f: &Visits, dt| {
            let mut v: Vec<_> = f.origins(dt).into_keys().collect();
            v.sort();
            v
        };
        assert_eq!(sorted(&f, Z), ["accounts.google.com", "app.test"]);
        assert!(f.0.origins("personal", f.2).is_empty());
        assert_eq!(sorted(&f, RECENT_WEBKIT_VISIT), ["app.test"]);
        f.2 += RECENT_WEBKIT_VISIT;
        f.note("popup", None);
        assert!(f.origins(RECENT_WEBKIT_VISIT).is_empty());
    }

    #[test]
    fn cookie_observer_absence_retries_and_grant_confirmation() {
        let (now, a) = (Instant::now(), "https://a.test");
        let grant = grants(&[(a, 1)]);
        let login = cookie("a.test", "login", "signed-in");
        let (key, empty) = (cookie_key(&login), HashMap::new());
        let absent_pass = |init: &HashMap<String, u64>, pre: bool, post: bool| {
            let mut book = seeded_obs(now, &login, init);
            let first = book.request(obs(0, &[])).unwrap();
            if pre {
                assert!(book.request(obs(0, &[(a, 1)])).is_none());
            }
            let first = first.fingerprint(now, &[], book.queued_grants(0));
            if post {
                assert!(book.request(obs(0, &[(a, 2)])).is_none());
            }
            book.settle(first, init);
            assert!(book.deletions.is_empty());
            book
        };

        for (valid, expired) in [(true, false), (false, false), (true, true)] {
            let mut book = absent_pass(&grant, true, false);
            assert!(book.finish(0).is_some() && book.finish(0).is_none());
            let retry = book.request(obs(0, &[])).unwrap();
            let cur = if valid {
                grant.clone()
            } else {
                Default::default()
            };
            let at = now + RECENT_WEBKIT_VISIT * u32::from(expired);
            book.settle(retry.fingerprint(at, &[], HashMap::new()), &cur);
            if valid && !expired {
                let d = &book.deletions[&key];
                assert_eq!((d.at, &*d.grants), (now, &grant));
            } else {
                assert!(!book.deletions.contains_key(&key));
            }
            assert!(book.unconfirmed_deletions.is_empty());
        }

        for (returns, before_snap, replaced, revoked) in [
            (false, true, false, false),
            (true, true, false, false),
            (false, false, false, false),
            (false, true, true, false),
            (false, true, false, true),
        ] {
            let mut book = absent_pass(&empty, before_snap, !before_snap || replaced);
            let mut next = book.finish(0).expect("follow-up snapshot");
            if revoked {
                next.get_mut().grants.clear();
            }
            let slice = std::slice::from_ref(&login);
            let cookies = if returns { slice } else { &[] };
            let cur = next.get().grants.clone();
            let changed =
                next.run(|n| book.settle(n.fingerprint(now, cookies, HashMap::new()), &cur));
            let signed_out = !returns && before_snap && !replaced && !revoked;
            assert_eq!(!changed.is_empty(), returns || signed_out);
            assert_eq!(book.deletions.contains_key(&key), signed_out);
            assert!(book.finish(0).is_none());
        }
    }

    #[test]
    fn cookie_observer_coalesces_a_burst_and_keeps_notified_grants() {
        let mut book = CookieObservations::default();
        let (a, b) = ("https://a.test", "https://b.test");
        assert!(book.request(obs(0, &[])).unwrap().grants.is_empty());
        for g in 1..=100 {
            let o = [a, b][(g % 2) as usize];
            assert!(book.request(obs(0, &[(o, g)])).is_none());
        }
        assert!(book.request(obs(0, &[])).is_none());
        let expected = grants(&[(a, 100), (b, 99)]);
        assert_eq!(book.finish(0).expect("follow-up").get().grants, expected);
        assert!(book.finish(0).is_none() && book.request(obs(0, &[])).is_some());
        assert!(book.request(obs(0, &[(a, 100), (b, 99)])).is_none());
        assert!(book.finish(1).is_none() && book.request(obs(1, &[])).is_some());
    }

    #[test]
    fn known_sites_ignores_chromium_only_sites() {
        let mut ledger = Ledger::new();
        let site = "chromium.test";
        touch(
            &mut ledger,
            "p",
            site,
            PageEngine::Chromium,
            100_000.0,
            None,
        );
        assert!(known_sites(&ledger, "p", &[site.into()]).is_empty());
        touch(&mut ledger, "p", site, PageEngine::Webkit, 100_000.0, None);
        assert_eq!(known_sites(&ledger, "p", &[site.into()]), [site]);
    }

    #[test]
    fn fingerprints_known_sites_and_preflight_rules() {
        let fp = |items: &[(&str, &str, &str)]| {
            let list: Vec<_> = items.iter().map(|&(d, n, v)| cookie(d, n, v)).collect();
            fingerprints(&list)
        };
        let a = (".example.com", "sid", "a");
        let b = ("example.com", "lang", "en");
        let c = ("other.test", "x", "1");
        let before = fp(&[a, b, c]);
        assert_eq!((before.len(), &before), (2, &fp(&[c, b, a])));
        let after = fp(&[(".example.com", "sid", "b"), b, c]);
        assert_eq!(changed_domains(&before, &after), vec!["example.com"]);
        let dropped = changed_domains(&before, &fp(&[b]));
        assert_eq!(dropped, vec!["example.com", "other.test"]);

        let mut ledger = Ledger::new();
        let sites = &mut ledger.entry("p".into()).or_default().sites;
        sites.insert("example.com".into(), SiteEntry::default());
        let mut hopped = SiteEntry::default();
        hopped.at.set(PageEngine::Webkit, 5.0);
        hopped.hops.push("auth.test".into());
        sites.insert("app.test".into(), hopped);
        for (p, site, want) in [
            ("p", "example.com", vec![]),
            ("p", "auth.test", vec!["app.test"]),
            ("q", "example.com", vec![]),
        ] {
            assert_eq!(known_sites(&ledger, p, &[site.into()]), want);
        }

        let (site, origin) = ("example.com", "https://mail.example.com");
        let pre = |p: &_| needs_webkit_preflight(Some(p), site, origin, false);
        let mut prof = site_data::ProfileLedger::default();
        let entry = prof.sites.entry(site.into()).or_default();
        entry.at.set(PageEngine::Chromium, 1.0);
        entry.carried.set(PageEngine::Webkit, 2.0);
        assert!(!pre(&prof));
        for (domain, want) in [("accounts.example.com", false), (".example.com", true)] {
            let ck = cookie(domain, "auth", "value");
            prof.cookies
                .insert(cookie_key(&ck), cookie_fingerprint(&ck));
            assert_eq!(pre(&prof), want);
        }
        prof.cookies.clear();
        let stor = BTreeMap::from([("token".into(), "print".into())]);
        prof.storage.insert(origin.into(), stor);
        assert!(pre(&prof));
    }

    #[test]
    fn learned_domains_are_isolated_by_control_scope() {
        use ardia_state::control_scope::ControlScope;

        let _outer = ControlScope::isolated();
        let host = "accounts.scope.test";
        site_data::remember_domain(host, "scope.test");
        ControlScope::fresh().run(|| {
            assert!(!site_data::knows_host(host));
            assert_eq!(site_of_host(host), host);
            site_data::remember_domain(host, host);
        });
        assert_eq!(site_of_host(host), "scope.test");
    }

    #[test]
    fn webkit_scope_includes_site_rules_and_visited_redirects_only_in_their_profile() {
        let mut settings = Settings::default();
        settings
            .website_engines
            .insert("https://video.rule.test".into(), PageEngine::Webkit);
        site_data::remember_domain("video.rule.test", "rule.test");
        with_ledger(None, |ledger| {
            touch(
                ledger,
                "site-scope",
                "app.test",
                PageEngine::Webkit,
                1_000_000.0,
                None,
            );
            site_data::add_hop(ledger, "site-scope", "app.test", "auth.test");
            let uses = |settings: &Settings, profile, site| {
                site_uses_webkit(settings, ledger, profile, site, &format!("https://{site}"))
            };
            assert!(uses(&settings, "site-scope", "rule.test"));
            assert!(uses(&settings, "site-scope", "netflix.com"));
            assert!(uses(&settings, "site-scope", "auth.test"));
            assert!(!uses(&settings, "other-scope", "auth.test"));
            settings.engine_switch_carries_site_data = false;
            assert!(!uses(&settings, "site-scope", "rule.test"));
        });
    }

    #[test]
    fn webkit_in_use_and_background_carry_rules() {
        use EngineMode::*;

        let mut ledger = Ledger::default();
        let mut entry = SiteEntry::default();
        entry.at.set(PageEngine::Webkit, 1.0);
        let work = ledger.entry("work".into()).or_default();
        work.sites.insert("past.test".into(), entry);
        let empty = Ledger::new();

        for (mode, carry, rule, has_ledger, profile, want) in [
            (Chromium, true, true, true, "work", false),
            (Automatic, true, true, true, "work", true),
            (Automatic, false, true, true, "work", false),
            (Automatic, true, false, false, "p", false),
            (Automatic, true, true, false, "p", true),
            (Automatic, true, false, true, "work", true),
            (Webkit, true, false, false, "z", true),
        ] {
            let mut s = Settings {
                engine_mode: mode,
                engine_switch_carries_site_data: carry,
                ..Default::default()
            };
            if rule {
                s.website_engines
                    .insert("https://past.test".into(), PageEngine::Webkit);
            }
            if mode == Chromium {
                assert!(!background_carry_enabled(&s));
            }
            let l = if has_ledger { &ledger } else { &empty };
            assert_eq!(webkit_in_use(&s, l, profile), want);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/integration/chaos_support/site_data.rs"]
mod contract_matrix;

impl CookieObserver for AppCoordinator {
    #[cfg(target_os = "macos")]
    fn cookies_changed_in(&self, profile: String) {
        if self.carries_site_data_in_background() {
            self.queue_cookie_observation(profile, true);
        }
    }
}
