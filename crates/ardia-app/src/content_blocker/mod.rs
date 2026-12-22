mod bridge_read;
mod grammar;
mod hold;
mod hold_lifecycle;
mod launch;
pub mod menu_pick;
pub mod migration;
pub mod pick;
pub mod scripts;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ardia_engine::{
    EngineEvent, EngineProfileId, EngineResult, EngineTabId, EngineWindowId, OpenTab, Rect, Reply,
    TabCommand,
};
use ardia_state::{
    Action, ProfileId, TabId,
    windows::{Toast, ToastKind},
};
use ardia_ui::site::model::{
    BlockerList, BlockerStats, ContentBlockerCommand, ContentBlockerView, HiddenElement,
    HiddenList, covers_host, hiding_host, parse_hiding_filter,
};
use ardia_ui::{HostCommand, UiHost as _, host_data::HostTopics};
use futures::channel::oneshot;
use serde_json::{Value, json};

pub use grammar::{MAX_HIDING_FILTER, hidden_list, hiding_filter, savable_picked_selector};
pub use launch::{LAUNCH_READ_FOR, LAUNCH_READ_LONGEST_WAIT, LAUNCH_RECOVERY_FOR, slow_start_wait};
pub use migration::migrate_legacy_storage;
pub use scripts::{is_blocked_page, opens_behind};

use crate::coordinator::AppCoordinator;
use scripts::{PickerKeys, PickerOp};

pub const OP_SECONDS: Duration = Duration::from_secs(20);
pub const ATTEMPTS: u32 = 40;
pub const RETRY_AFTER: Duration = Duration::from_millis(250);
pub const PAGE_IDLE: Duration = Duration::from_secs(10);
pub const SETTLE_AFTER_LAUNCH: Duration = Duration::from_millis(1500);
pub const INHERIT_FOR: Duration = Duration::from_secs(180);
pub const PAGE_LOAD_LIMIT: Duration = Duration::from_secs(10);
pub const NAVIGATION_HOLD_FOR: Duration = Duration::from_secs(10);

type ProfileLock = Arc<futures::lock::Mutex<()>>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct PickerDocument {
    tab: EngineTabId,
    browser_id: i32,
    commits: i32,
}

#[derive(Default)]
enum ExtensionLookup {
    #[default]
    Pending,
    Resolved(Option<PathBuf>),
}

#[derive(Default)]
pub struct BlockerBook {
    extension: ExtensionLookup,
    loaded: HashMap<EngineProfileId, String>,
    pages: HashMap<EngineProfileId, (EngineWindowId, EngineTabId)>,
    locks: HashMap<EngineProfileId, ProfileLock>,
    idle_deadlines: HashMap<EngineProfileId, Instant>,
    idle_watching: HashSet<EngineProfileId>,
    default_profile: Option<EngineProfileId>,
    launch: hold::Launch<EngineProfileId>,
    holds: hold::Holds<EngineProfileId>,
    stand_in: bool,
    view: Option<ContentBlockerView>,
    session: HashMap<ProfileId, Vec<String>>,
    picking: HashSet<TabId>,
    keys: Option<Arc<PickerKeys>>,
    fail_next: bool,
    idle_after: Option<Duration>,
    menu_point: Option<menu_pick::MenuPoint>,
    launch_deadline: Option<Instant>,
    launch_reading: bool,
    launch_read_due: Option<Instant>,
    inheriting: HashMap<EngineProfileId, Option<Instant>>,
}

impl BlockerBook {
    fn lock_for(&mut self, profile: EngineProfileId) -> ProfileLock {
        Arc::clone(self.locks.entry(profile).or_default())
    }

    fn keys(&mut self) -> Arc<PickerKeys> {
        Arc::clone(self.keys.get_or_insert_with(|| Arc::new(PickerKeys::new())))
    }

    pub fn session_filters(&self, profile: &ProfileId) -> &[String] {
        self.session.get(profile).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn is_busy(&self, profile: EngineProfileId) -> bool {
        self.locks
            .get(&profile)
            .is_some_and(|lock| lock.try_lock().is_none())
    }

    pub(crate) fn forget_profile(&mut self, profile: EngineProfileId) {
        self.loaded.remove(&profile);
        self.pages.remove(&profile);
        self.locks.remove(&profile);
        self.idle_deadlines.remove(&profile);
        self.idle_watching.remove(&profile);
        self.launch.forget(profile);
        self.holds.release(profile);
        if self.default_profile == Some(profile) {
            self.default_profile = None;
        }
    }
}

pub fn bundled_extension_in(resources: &Path) -> Option<PathBuf> {
    let path = resources.join("Extensions").join("ublock");
    path.join("manifest.json").is_file().then_some(path)
}

pub fn bundled_extension() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    bundled_extension_in(&dir.join("Resources"))
        .or_else(|| bundled_extension_in(&dir.parent()?.join("Resources")))
}

fn count(value: Option<&Value>) -> u64 {
    value
        .and_then(Value::as_f64)
        .map_or(0, |n| n.max(0.0) as u64)
}

pub fn parse_state(read: &Value) -> Option<ContentBlockerView> {
    let lists = read.get("lists")?.as_array()?;
    let lists: Vec<BlockerList> = lists
        .iter()
        .filter_map(|list| {
            let id = list.get("id")?.as_str()?.to_owned();
            let group = list
                .get("group")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let flag = |key: &str| list.get(key).and_then(Value::as_bool).unwrap_or(false);
            Some(BlockerList {
                title: list
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_owned(),
                category: scripts::category(&id, group).to_owned(),
                enabled: flag("enabled"),
                default_on: flag("defaultOn"),
                filters: count(list.get("filters")),
                failed: flag("failed"),
                id,
            })
        })
        .collect();
    let allowed_hosts = read
        .get("allowedHosts")
        .and_then(Value::as_array)
        .map(|hosts| {
            hosts
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let enabled = read
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(ContentBlockerView {
        enabled,
        version: read
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        lists,
        allowed_hosts,
        stats: BlockerStats {
            ready: true,
            enabled,
            network_filters: count(read.get("networkFilters")),
            cosmetic_filters: count(read.get("cosmeticFilters")),
            error: None,
        },
    })
}

pub fn webkit_settings(view: &ContentBlockerView) -> Value {
    let lists: Vec<&str> = view
        .lists
        .iter()
        .filter(|list| list.enabled)
        .map(|list| list.id.as_str())
        .collect();
    json!({ "enabled": view.enabled, "lists": lists, "allowedHosts": view.allowed_hosts })
}

pub fn unavailable(version: String, error: String) -> ContentBlockerView {
    ContentBlockerView {
        version,
        stats: BlockerStats {
            error: Some(error),
            ..BlockerStats::default()
        },
        ..ContentBlockerView::default()
    }
}

fn keep_known_version(view: &mut ContentBlockerView, known: Option<&ContentBlockerView>) {
    if let Some(known) = known.filter(|_| view.version.is_empty()) {
        view.version.clone_from(&known.version);
    }
}

pub fn delay(duration: Duration) -> oneshot::Receiver<()> {
    crate::counted::sleep_under("ardia-blocker-timer", duration)
}

struct Inheriting(Weak<AppCoordinator>, EngineProfileId);

impl Drop for Inheriting {
    fn drop(&mut self) {
        if let Some(me) = self.0.upgrade() {
            me.bridge.lock().blocker.inheriting.remove(&self.1);
        }
    }
}

enum BlockerLoad {
    Done(Result<String, String>),
    Asked(Reply<Option<String>>),
}

async fn finish_blocker_load(
    me: &Weak<AppCoordinator>,
    profile: EngineProfileId,
    load: BlockerLoad,
) -> Result<String, String> {
    match load {
        BlockerLoad::Done(loaded) => loaded,
        BlockerLoad::Asked(reply) => {
            let answer = reply.await;
            upgrade(me)?.blocker_loaded(profile, answer)
        }
    }
}

fn upgrade(me: &Weak<AppCoordinator>) -> Result<Arc<AppCoordinator>, String> {
    me.upgrade().ok_or_else(|| "unavailable".to_owned())
}

fn tab_on(me: &AppCoordinator, tab: EngineTabId, origin: &str) -> Result<bool, String> {
    let engine = me.engine().ok_or("unavailable")?;
    let info = engine.tab_info(tab).map_err(|_| "closed".to_owned())?;
    if info.closed {
        return Err("closed".into());
    }
    if !info.url.is_empty() && !info.url.starts_with(origin) && !info.loading {
        return Err(format!("not the extension page: {}", info.url));
    }
    Ok(!info.loading && info.url.starts_with(origin))
}

async fn page_loaded(
    me: &Weak<AppCoordinator>,
    tab: EngineTabId,
    origin: &str,
    launch_deadline: Option<Instant>,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let coordinator = upgrade(me)?;
        if launch_deadline.is_some_and(|end| coordinator.clock_now() >= end) {
            return Err("the launch read timed out".into());
        }
        if tab_on(&coordinator, tab, origin)? {
            return Ok(());
        }
        drop(coordinator);
        if started.elapsed() > PAGE_LOAD_LIMIT {
            return Err("the extension page didn't load".into());
        }
        if delay(Duration::from_millis(50)).await.is_err() {
            return Err("the extension page's wait timer didn't start".into());
        }
    }
}

fn blocker_profile_alive(engine: &dyn ardia_engine::BrowserEngine, id: EngineProfileId) -> bool {
    engine.profile_info(id).is_ok_and(|info| !info.destroyed)
}

impl AppCoordinator {
    fn blocker_extension(&self) -> Option<PathBuf> {
        let mut bridge = self.bridge.lock();
        if matches!(bridge.blocker.extension, ExtensionLookup::Pending) {
            bridge.blocker.extension = ExtensionLookup::Resolved(bundled_extension());
        }
        match &bridge.blocker.extension {
            ExtensionLookup::Resolved(path) => path.clone(),
            ExtensionLookup::Pending => None,
        }
    }

    fn loaded_blocker_profiles(&self) -> Vec<EngineProfileId> {
        self.bridge.lock().blocker.loaded.keys().copied().collect()
    }

    fn blocker_default_profile(&self) -> Option<EngineProfileId> {
        let engine = self.engine()?;
        let alive = |id: &EngineProfileId| blocker_profile_alive(engine.as_ref(), *id);
        if let Some(configured) = self.configured_default_profile().filter(alive) {
            self.bridge.lock().blocker.default_profile = Some(configured);
            return Some(configured);
        }
        let known = self.bridge.lock().blocker.default_profile;
        if let Some(known) = known {
            if alive(&known) {
                return Some(known);
            }
            self.close_blocker_for_profile(known);
        }
        if let Some(id) = engine.default_profile().ok().filter(alive) {
            self.bridge.lock().blocker.default_profile = Some(id);
            return Some(id);
        }
        let stand_in = self.loaded_blocker_profiles().into_iter().find(alive)?;
        self.bridge.lock().blocker.default_profile = Some(stand_in);
        Some(stand_in)
    }

    fn configured_default_profile(&self) -> Option<EngineProfileId> {
        self.engine_profile(&ProfileId::new(
            &self.store.snapshot().settings.default_profile_id,
        ))
    }

    fn blocker_load(&self, profile: EngineProfileId) -> BlockerLoad {
        if let Some(id) = self.bridge.lock().blocker.loaded.get(&profile) {
            return BlockerLoad::Done(Ok(id.clone()));
        }
        let Some(path) = self.blocker_extension() else {
            return BlockerLoad::Done(Err("not loaded".into()));
        };
        let Some(engine) = self.engine() else {
            return BlockerLoad::Done(Err("unavailable".into()));
        };
        let mut reply = engine.load_component_extension(profile, &path.to_string_lossy());
        match reply.try_take() {
            Some(answer) => BlockerLoad::Done(self.blocker_loaded(profile, answer)),
            None => BlockerLoad::Asked(reply),
        }
    }

    fn blocker_loaded(
        &self,
        profile: EngineProfileId,
        answer: EngineResult<Option<String>>,
    ) -> Result<String, String> {
        match answer {
            Ok(Some(id)) if !id.is_empty() => {
                if id != scripts::EXTENSION_ID {
                    log::debug!("the content blocker loaded as {id}");
                }
                self.bridge
                    .lock()
                    .blocker
                    .loaded
                    .insert(profile, id.clone());
                Ok(id)
            }
            other => {
                log::warn!("[blocker] component load failed ({other:?})");
                Err("not loaded".into())
            }
        }
    }

    async fn blocker_window(
        &self,
        profile: EngineProfileId,
        deadline: Instant,
        validate: impl Fn() -> Result<(), String>,
    ) -> Result<crate::hidden_windows::HiddenReservation, String> {
        for _ in 0..4 {
            let reservation = self
                .reserve_hidden(
                    profile,
                    crate::hidden_windows::Purpose::Blocker,
                    Rect::new(0.0, 0.0, 400.0, 300.0),
                    deadline,
                    &validate,
                )
                .await?;
            if self.hidden_window_open(reservation.window) {
                return Ok(reservation);
            }
            let stale = reservation.window;
            drop(reservation);
            self.close_hidden(stale);
        }
        Err("no hidden window".to_owned())
    }

    fn blocker_page(
        &self,
        profile: EngineProfileId,
        extension: &str,
        window: EngineWindowId,
    ) -> Result<EngineTabId, String> {
        let engine = self.engine().ok_or("unavailable")?;
        let known = self.bridge.lock().blocker.pages.get(&profile).copied();
        if let Some((owner, tab)) = known
            && owner == window
            && engine
                .tabs_for_profile(window, profile)
                .map_err(|problem| problem.to_string())?
                .contains(&tab)
            && engine.tab_info(tab).is_ok_and(|info| !info.closed)
        {
            return Ok(tab);
        }
        let opened = engine.open_tab(
            window,
            OpenTab {
                url: format!("{}{}", scripts::origin_of(extension), scripts::PAGE_FILE),
                profile,
                foreground: true,
                container: None,
            },
        );
        let tab = opened.map_err(|problem| problem.to_string())?;
        self.hidden_tab_added(window, tab);
        self.bridge
            .lock()
            .blocker
            .pages
            .insert(profile, (window, tab));
        Ok(tab)
    }

    pub(crate) fn close_blocker_for_profile(&self, profile: EngineProfileId) {
        self.release_blocker_navigations(profile, Err("the profile closed".into()));
        self.close_blocker_page(profile);
        self.close_blocker_window(profile);
        self.bridge.lock().blocker.forget_profile(profile);
    }

    fn close_blocker_page(&self, profile: EngineProfileId) {
        if !self.may_close_hidden() {
            return;
        }
        let tab = self.bridge.lock().blocker.pages.remove(&profile);
        if let (Some((window, tab)), Some(engine)) = (tab, self.engine())
            && engine
                .tabs_for_profile(window, profile)
                .is_ok_and(|tabs| tabs.contains(&tab))
        {
            let _ = engine.tab_command(tab, TabCommand::CloseNow);
        }
    }

    fn close_blocker_window(&self, profile: EngineProfileId) {
        for window in self.hidden(|book| {
            book.windows_of(Some(profile), Some(crate::hidden_windows::Purpose::Blocker))
        }) {
            self.close_hidden(window);
        }
    }

    fn close_blocker_page_when_idle(&self, profile: EngineProfileId) {
        let now = self.clock_now();
        let (should_spawn, mut wait) = {
            let mut bridge = self.bridge.lock();
            let idle = bridge.blocker.idle_after.unwrap_or(PAGE_IDLE);
            bridge.blocker.idle_deadlines.insert(profile, now + idle);
            let should_spawn = bridge.blocker.idle_watching.insert(profile);
            (should_spawn, idle)
        };
        if !should_spawn {
            return;
        }
        let weak = self.weak();
        self.spawn(async move {
            loop {
                let timed = delay(wait).await.is_ok();
                let Some(me) = weak.upgrade() else {
                    return;
                };
                let now = me.clock_now();
                let next = {
                    let mut bridge = me.bridge.lock();
                    let Some(&deadline) = bridge.blocker.idle_deadlines.get(&profile) else {
                        bridge.blocker.idle_watching.remove(&profile);
                        return;
                    };
                    if timed && deadline > now {
                        Some(deadline - now)
                    } else {
                        bridge.blocker.idle_deadlines.remove(&profile);
                        bridge.blocker.idle_watching.remove(&profile);
                        None
                    }
                };
                if let Some(remaining) = next {
                    wait = remaining;
                    continue;
                }
                me.close_idle_blocker_window(profile);
                return;
            }
        });
    }

    fn close_idle_blocker_window(&self, profile: EngineProfileId) {
        let lock = self.bridge.lock().blocker.lock_for(profile);
        if let Some(_idle) = lock.try_lock() {
            let still_due = !self
                .bridge
                .lock()
                .blocker
                .idle_deadlines
                .contains_key(&profile);
            if still_due {
                self.close_blocker_window(profile);
            }
        }
    }

    pub(crate) fn blocker_call(
        &self,
        profile: EngineProfileId,
        expression: String,
        loads_profile: bool,
    ) -> impl std::future::Future<Output = Result<Value, String>> + 'static {
        self.blocker_call_with_submission(profile, expression, loads_profile, None, None)
    }

    fn blocker_call_with_submission(
        &self,
        profile: EngineProfileId,
        expression: String,
        loads_profile: bool,
        submitted: Option<Arc<AtomicBool>>,
        launch_deadline: Option<Instant>,
    ) -> impl std::future::Future<Output = Result<Value, String>> + 'static {
        let me = self.weak();
        let lock = self.bridge.lock().blocker.lock_for(profile);
        let ticket = submitted
            .as_ref()
            .and_then(|_| crate::request_ticket::current());
        async move {
            let _turn = lock.lock().await;
            let deadline = launch::call_deadline(upgrade(&me)?.clock_now(), launch_deadline);
            let mut attempts = ATTEMPTS;
            let mut held: Option<crate::hidden_windows::HiddenReservation> = None;
            let outcome = loop {
                let coordinator = upgrade(&me)?;
                if let Err(problem) = crate::request_ticket::check_write(ticket.as_ref()) {
                    break Err(problem.message);
                }
                if coordinator.clock_now() >= deadline {
                    break Err("the call timed out".to_owned());
                }
                if !loads_profile
                    && !coordinator
                        .bridge
                        .lock()
                        .blocker
                        .loaded
                        .contains_key(&profile)
                {
                    break Err("profile gone".to_owned());
                }
                let load = coordinator.blocker_load(profile);
                drop(coordinator);
                let extension = match finish_blocker_load(&me, profile, load).await {
                    Ok(id) => id,
                    Err(error) => break Err(error),
                };
                let coordinator = upgrade(&me)?;
                if coordinator.clock_now() >= deadline {
                    break Err("the call timed out".to_owned());
                }
                let origin = scripts::origin_of(&extension);
                if held
                    .as_ref()
                    .is_some_and(|reservation| !coordinator.hidden_window_open(reservation.window))
                {
                    held = None;
                }
                if held.is_none() {
                    match coordinator
                        .blocker_window(profile, deadline, || {
                            crate::request_ticket::check_write(ticket.as_ref())
                                .map_err(|e| e.message)?;
                            coordinator
                                .bridge
                                .lock()
                                .blocker
                                .locks
                                .get(&profile)
                                .filter(|current| Arc::ptr_eq(current, &lock))
                                .map(|_| ())
                                .ok_or_else(|| "profile gone".to_owned())
                        })
                        .await
                    {
                        Ok(reservation) => held = Some(reservation),
                        Err(error) => break Err(error),
                    }
                }
                let window = held.as_ref().map(|reservation| reservation.window);
                let tab = match window
                    .ok_or_else(|| "no hidden window".to_owned())
                    .and_then(|window| coordinator.blocker_page(profile, &extension, window))
                {
                    Ok(tab) => tab,
                    Err(error) => {
                        if let Some(reservation) = held.take() {
                            let stale = reservation.window;
                            drop(reservation);
                            coordinator.close_hidden(stale);
                        }
                        coordinator.close_blocker_page(profile);
                        let loaded = loads_profile
                            || coordinator
                                .bridge
                                .lock()
                                .blocker
                                .loaded
                                .contains_key(&profile);
                        let now = coordinator.clock_now();
                        drop(coordinator);
                        if attempts > 0 && now < deadline && loaded {
                            attempts -= 1;
                            if delay(RETRY_AFTER).await.is_ok() {
                                continue;
                            }
                        }
                        break Err(error);
                    }
                };
                drop(coordinator);
                let page_deadline = launch_deadline.map(|_| deadline);
                let attempt = match page_loaded(&me, tab, &origin, page_deadline).await {
                    Ok(()) => {
                        let coordinator = upgrade(&me)?;
                        if let Err(problem) = crate::request_ticket::check_write(ticket.as_ref()) {
                            break Err(problem.message);
                        }
                        let left = deadline.saturating_duration_since(coordinator.clock_now());
                        if left.is_zero() {
                            break Err("the call timed out".to_owned());
                        }
                        let fail_next =
                            std::mem::take(&mut coordinator.bridge.lock().blocker.fail_next)
                                && expression != "null";
                        let script = scripts::prelude(
                            fail_next,
                            &extension,
                            left.as_millis() as u64,
                            &expression,
                        );
                        let reply = coordinator.engine().is_some().then(|| {
                            if let Some(submitted) = &submitted {
                                submitted.store(true, Ordering::Release);
                            }
                            coordinator.evaluate_engine_tab(
                                tab,
                                &script,
                                Some(left + Duration::from_secs(2)),
                            )
                        });
                        drop(coordinator);
                        match reply {
                            None => Err("unavailable".to_owned()),
                            Some(reply) => match reply.await {
                                Some(answer) => scripts::answer(Some(answer)),
                                None => {
                                    let timed_out = upgrade(&me)
                                        .map(|coordinator| coordinator.clock_now() >= deadline)
                                        .unwrap_or(true);
                                    Err(if timed_out {
                                        "the call timed out".to_owned()
                                    } else {
                                        "no answer".to_owned()
                                    })
                                }
                            },
                        }
                    }
                    Err(error) => Err(error),
                };
                match attempt {
                    Ok(value) => break Ok(value),
                    Err(error) => {
                        let coordinator = upgrade(&me)?;
                        let on_own_page = tab_on(&coordinator, tab, &origin).unwrap_or(false)
                            || error.contains("uBlock Origin");
                        if loads_profile
                            && (error.contains("not the extension page")
                                || error.contains("uBlock Origin never started"))
                        {
                            coordinator.bridge.lock().blocker.loaded.remove(&profile);
                        }
                        let loaded = loads_profile
                            || coordinator
                                .bridge
                                .lock()
                                .blocker
                                .loaded
                                .contains_key(&profile);
                        coordinator.close_blocker_page(profile);
                        let now = coordinator.clock_now();
                        drop(coordinator);
                        if attempts > 0
                            && now < deadline
                            && loaded
                            && scripts::retriable(&error, on_own_page)
                        {
                            attempts -= 1;
                            if delay(RETRY_AFTER).await.is_ok() {
                                continue;
                            }
                        }
                        break Err(error);
                    }
                }
            };
            if let Some(coordinator) = me.upgrade() {
                if let Err(error) = &outcome {
                    log::info!("[blocker] profile {profile}: {error}");
                }
                coordinator.close_blocker_page_when_idle(profile);
            }
            drop(held);
            outcome
        }
    }

    pub(crate) fn content_blocker_profile_loaded(&self, profile: &ProfileId, id: EngineProfileId) {
        if profile.is_incognito() {
            return;
        }
        let already = self.bridge.lock().blocker.loaded.contains_key(&id);
        if already {
            return;
        }
        self.hold_blocker_navigations(id);
        match self.blocker_load(id) {
            BlockerLoad::Done(loaded) => {
                self.content_blocker_extension_loaded(profile, id, loaded);
            }
            BlockerLoad::Asked(reply) => {
                let me = self.weak();
                let profile = profile.clone();
                self.spawn(async move {
                    let answer = reply.await;
                    if let Some(me) = me.upgrade() {
                        let loaded = me.blocker_loaded(id, answer);
                        me.content_blocker_extension_loaded(&profile, id, loaded);
                    }
                });
            }
        }
    }

    fn content_blocker_extension_loaded(
        &self,
        profile: &ProfileId,
        id: EngineProfileId,
        loaded: Result<String, String>,
    ) {
        let is_default = self.blocker_default_profile() == Some(id);
        let next = self
            .bridge
            .lock()
            .blocker
            .launch
            .loaded(id, is_default, loaded.is_ok());
        if let Err(error) = loaded {
            log::info!("[blocker] the content blocker didn't load into {profile}: {error}");
            self.release_blocker_navigations(
                id,
                Err(format!("uBlock Origin didn't load: {error}")),
            );
        }
        match next {
            hold::Next::WarmItself => {
                if self.configured_default_profile() != Some(id) {
                    self.bridge.lock().blocker.stand_in = true;
                }
                self.warm_blocker(id);
            }
            hold::Next::WarmDefault => match self.blocker_default_profile() {
                Some(default) => {
                    self.hold_blocker_navigations(default);
                    self.warm_blocker(default);
                }
                None => self.blocker_default_settled(),
            },
            hold::Next::Settle => self.blocker_default_settled(),
            hold::Next::Inherit => self.inherit_default(id),
            hold::Next::Wait | hold::Next::Skip => {}
        }
    }

    fn blocker_default_settled(&self) {
        let Some(waiting) = self.bridge.lock().blocker.launch.settle() else {
            return;
        };
        for profile in waiting {
            self.inherit_default(profile);
        }
        self.read_content_blocker_at_launch();
    }

    fn inherit_default(&self, profile: EngineProfileId) {
        let me = self.weak();
        let clock = self.clock();
        let generation = {
            let mut bridge = self.bridge.lock();
            bridge.blocker.inheriting.insert(profile, None);
            bridge.blocker.holds.generation(profile)
        };
        let inheriting = Inheriting(me.clone(), profile);
        let mut follow = self.follow_default(Some(vec![profile]));
        self.spawn(async move {
            let _inheriting = inheriting;
            let started = clock.now();
            for retry in 0.. {
                let error = match follow.await {
                    Ok(()) => hold_lifecycle::lists_settled(&me, profile, generation)
                        .await
                        .err(),
                    Err(error) => Some(format!(
                        "the default profile's settings didn't apply: {error}"
                    )),
                };
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                coordinator.finish_blocker_hold(
                    profile,
                    generation,
                    error.clone().map_or(Ok(()), Err),
                );
                let Some(error) = error else {
                    return;
                };
                let loaded = coordinator
                    .bridge
                    .lock()
                    .blocker
                    .loaded
                    .contains_key(&profile);
                if !loaded {
                    return;
                }
                if clock.now().saturating_duration_since(started) >= INHERIT_FOR {
                    ardia_telemetry::counts::count("content_blocker_inherit_gave_up");
                    log::warn!(
                        "[blocker] a profile didn't take the default profile's settings: {error}"
                    );
                    return;
                }
                let due = clock.now() + slow_start_wait(retry);
                coordinator
                    .bridge
                    .lock()
                    .blocker
                    .inheriting
                    .insert(profile, Some(due));
                drop(coordinator);
                if clock
                    .sleep_until("ardia-blocker-inherit", due)
                    .await
                    .is_err()
                {
                    return;
                }
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                let still_loaded = {
                    let mut bridge = coordinator.bridge.lock();
                    bridge.blocker.inheriting.insert(profile, None);
                    bridge.blocker.loaded.contains_key(&profile)
                        && (bridge.blocker.holds.generation(profile))
                            .is_none_or(|held| Some(held) == generation)
                };
                if !still_loaded || coordinator.is_shutting_down() {
                    return;
                }
                ardia_telemetry::counts::count("content_blocker_inherit_retried");
                follow = coordinator.follow_default(Some(vec![profile]));
            }
        });
    }

    fn follow_default(
        &self,
        profiles: Option<Vec<EngineProfileId>>,
    ) -> impl std::future::Future<Output = Result<(), String>> + 'static + use<> {
        let me = self.weak();
        let default = self.blocker_default_profile();
        let profiles: Vec<EngineProfileId> =
            profiles.unwrap_or_else(|| self.bridge.lock().blocker.loaded.keys().copied().collect());
        let profiles: Vec<EngineProfileId> = profiles
            .into_iter()
            .filter(|profile| Some(*profile) != default)
            .collect();
        async move {
            let Some(default) = default else {
                return Err("unavailable".into());
            };
            if profiles.is_empty() {
                return Ok(());
            }
            let read = upgrade(&me)?.blocker_call(default, scripts::READ.into(), true);
            let settings = read.await?;
            if !settings.is_object() {
                return Err("no settings to copy".into());
            }
            let mut failed = None;
            for profile in profiles {
                let follow = upgrade(&me)?.blocker_call(
                    profile,
                    scripts::script_with(scripts::FOLLOW, std::slice::from_ref(&settings)),
                    false,
                );
                if let Err(error) = follow.await
                    && error != "profile gone"
                {
                    failed.get_or_insert(error);
                }
            }
            failed.map_or(Ok(()), Err)
        }
    }

    pub fn content_blocker_view(&self) -> Option<ContentBlockerView> {
        self.bridge.lock().blocker.view.clone()
    }

    pub fn refresh_content_blocker(&self) {
        if let Some(default) = self.blocker_default_profile() {
            let needs_reset = {
                let bridge = self.bridge.lock();
                !bridge.blocker.is_busy(default)
                    && bridge
                        .blocker
                        .view
                        .as_ref()
                        .is_some_and(|view| !view.stats.ready || view.stats.error.is_some())
            };
            if needs_reset {
                self.close_blocker_page(default);
                self.close_blocker_window(default);
            }
        }
        self.reread_content_blocker(0);
    }

    fn reread_content_blocker(&self, moved_so_far: u32) {
        let Some(read) = self.read_content_blocker(None) else {
            return;
        };
        let me = self.weak();
        self.spawn(async move {
            let end = read.await;
            if bridge_read::refresh_reads_again(end, moved_so_far)
                && let Some(me) = me.upgrade()
            {
                ardia_telemetry::counts::count("content_blocker_read_moved");
                me.reread_content_blocker(moved_so_far + 1);
            }
        });
    }

    fn read_content_blocker(
        &self,
        deadline: Option<Instant>,
    ) -> Option<impl std::future::Future<Output = bridge_read::ReadEnd> + 'static> {
        let default = self.blocker_default_profile()?;
        let user_filters =
            scripts::with_hiding_rules(crate::webkit::content_rules::user_filters::READ_SCRIPT);
        let state = if deadline.is_some() {
            format!(
                "Promise.all([{}, {user_filters}]).then(([state, text]) => ({{ ...state, userFilters: text }}))",
                scripts::STATE
            )
        } else {
            scripts::STATE.into()
        };
        let read = self.blocker_call_with_submission(default, state, true, None, deadline);
        let me = self.weak();
        Some(async move {
            let mut view = match read.await {
                Ok(read) => match parse_state(&read) {
                    Some(view) => {
                        crate::webkit::content_rules::settings_changed(webkit_settings(&view));
                        if let Some(text) = read.get("userFilters").and_then(Value::as_str) {
                            crate::webkit::content_rules::user_filters_text(text.to_owned());
                        }
                        view
                    }
                    None => unavailable(String::new(), "unavailable".into()),
                },
                Err(error) => unavailable(String::new(), error),
            };
            let mut answered = view.stats.error.is_none();
            let user_filters = if let Some(me) = me.upgrade() {
                let source_now = me.bridge.lock().blocker.default_profile;
                if bridge_read::read_end(default, source_now, answered)
                    == bridge_read::ReadEnd::Moved
                {
                    return bridge_read::ReadEnd::Moved;
                }
                let changed = {
                    let mut bridge = me.bridge.lock();
                    let current = &mut bridge.blocker.view;
                    keep_known_version(&mut view, current.as_ref());
                    let superseded = deadline.is_some()
                        && !answered
                        && current
                            .as_ref()
                            .is_some_and(|view| view.stats.error.is_none());
                    answered |= superseded;
                    !superseded && current.replace(view.clone()) != Some(view)
                };
                if changed {
                    me.signal.emit(HostTopics::SITE);
                }
                (answered && deadline.is_none())
                    .then(|| me.blocker_call(default, user_filters, true))
            } else {
                None
            };
            if let Some(user_filters) = user_filters
                && let Ok(Value::String(text)) = user_filters.await
            {
                crate::webkit::content_rules::user_filters_text(text);
            }
            bridge_read::read_end(default, None, answered)
        })
    }

    fn blocker_changed(&self, follow: bool) {
        self.refresh_content_blocker();
        if !follow {
            return;
        }
        let follow = self.follow_default(None);
        self.spawn(async move {
            if let Err(error) = follow.await {
                log::warn!("[blocker] the other profiles didn't take the change: {error}");
            }
        });
    }

    pub fn content_blocker_command(
        &self,
        command: ContentBlockerCommand,
    ) -> oneshot::Receiver<Result<Value, String>> {
        let (answer, reply) = oneshot::channel();
        let expression = match &command {
            ContentBlockerCommand::Refresh => {
                self.refresh_content_blocker();
                let _ = answer.send(Ok(Value::Null));
                return reply;
            }
            ContentBlockerCommand::SetEnabled(on) => {
                scripts::script_with(scripts::SET_ENABLED, &[json!(on), json!(on)])
            }
            ContentBlockerCommand::SetListEnabled { id, enabled } => {
                scripts::script_with(scripts::SET_LIST, &[json!(id), json!(enabled)])
            }
            ContentBlockerCommand::AddList(url) => {
                scripts::script_with(scripts::ADD_LIST, &[json!(url)])
            }
            ContentBlockerCommand::RemoveList(id) => {
                scripts::script_with(scripts::REMOVE_LIST, &[json!(id)])
            }
            ContentBlockerCommand::SetAllowed { host, allowed } => scripts::script_with(
                scripts::SET_ALLOWED,
                &[json!(allowed), json!(host.to_ascii_lowercase())],
            ),
            ContentBlockerCommand::RemoveAllowed(host) => {
                scripts::script_with(scripts::REMOVE_ALLOWED, &[json!(host.to_ascii_lowercase())])
            }
        };
        let Some(default) = self.blocker_default_profile() else {
            let _ = answer.send(Err("unavailable".into()));
            return reply;
        };
        let submitted = Arc::new(AtomicBool::new(false));
        let call = self.blocker_call_with_submission(
            default,
            expression,
            true,
            Some(submitted.clone()),
            None,
        );
        let adds_list = matches!(command, ContentBlockerCommand::AddList(_));
        let removes_list = matches!(command, ContentBlockerCommand::RemoveList(_));
        let me = self.weak();
        self.spawn(async move {
            let result = call.await;
            note_blocker_write(adds_list, removes_list, &result);
            let submitted = submitted.load(Ordering::Acquire);
            if let Some(me) = me.upgrade()
                && (submitted || crate::request_ticket::live())
            {
                crate::request_ticket::under(None, || me.blocker_changed(submitted));
            }
            let _ = answer.send(result);
        });
        reply
    }

    pub(crate) fn set_site_blocking(&self, tab: &TabId, on: bool) {
        let state = self.store.snapshot();
        let Some(current) = state.tab(tab.as_str()).cloned() else {
            return;
        };
        let host = ardia_state::omnibox::url::host_of(&current.url).to_ascii_lowercase();
        if host.is_empty() {
            return;
        }
        let asked = self.content_blocker_command(ContentBlockerCommand::SetAllowed {
            host: host.clone(),
            allowed: !on,
        });
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let failed = !matches!(asked.await, Ok(Ok(_)));
            let Some(me) = me.upgrade() else {
                return;
            };
            if failed {
                let now = ardia_state::store::now_ms();
                me.dispatch_quietly(Action::PushToast {
                    window: current.window_id.clone(),
                    toast: Toast {
                        id: now.max(0) as u64,
                        kind: ToastKind::Error,
                        message: format!(
                            "Couldn't Change the Ad Blocker. Blocking on {host} is as it was. Try again."
                        ),
                        action: None,
                        icon: Some("exclamationmark.triangle".into()),
                        created_at: now,
                        expires_at: Some(now + 6_000),
                    },
                });
            } else {
                me.send(HostCommand::Reload(tab, false));
            }
        });
    }

    fn saved_engine_profile(&self, profile: &ProfileId) -> Option<EngineProfileId> {
        let saved = if profile.is_incognito() {
            profile.incognito_original()
        } else {
            profile.clone()
        };
        self.engine_profile(&saved)
    }

    pub(crate) fn hidden_elements_on(
        &self,
        tab: &TabId,
    ) -> Option<impl std::future::Future<Output = Option<HiddenList>> + 'static> {
        let state = self.store.snapshot();
        let current = state.tab(tab.as_str())?;
        let host = hiding_host(&current.url)?;
        let session = self
            .bridge
            .lock()
            .blocker
            .session_filters(&current.profile_id)
            .to_vec();
        let read = self
            .saved_engine_profile(&current.profile_id)
            .map(|profile| {
                self.blocker_call(
                    profile,
                    scripts::with_hiding_rules(scripts::READ_HIDDEN),
                    true,
                )
            });
        Some(async move {
            let kept: Vec<String> = match read {
                Some(read) => read
                    .await
                    .ok()
                    .and_then(|value| serde_json::from_value(value).ok())
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            Some(hidden_list(host, &kept, &session))
        })
    }

    fn picker(
        &self,
        tab: &TabId,
        op: PickerOp,
        args: &[Value],
    ) -> Option<futures::future::LocalBoxFuture<'static, Option<Value>>> {
        let keys = self.bridge.lock().blocker.keys();
        let engine_tab = self.engine_tab(tab)?;
        self.engine()?;
        Some(self.evaluate_engine_tab(engine_tab, &scripts::picker_call(&keys, op, args), None))
    }

    fn unhide_in_open_tabs(&self, profile: &ProfileId, elements: &[HiddenElement]) {
        let state = self.store.snapshot();
        let saved = self.saved_engine_profile(profile);
        for tab in state.tabs.values() {
            let Some(host) = hiding_host(&tab.url) else {
                continue;
            };
            if self.saved_engine_profile(&tab.profile_id) != saved {
                continue;
            }
            let selectors: Vec<Value> = elements
                .iter()
                .filter(|element| covers_host(&element.host, &host))
                .map(|element| json!(element.selector))
                .collect();
            if !selectors.is_empty()
                && let Some(reply) =
                    self.picker(&tab.id, PickerOp::Unhide, &[Value::Array(selectors)])
            {
                self.spawn(async move {
                    let _ = reply.await;
                });
            }
        }
    }

    pub(crate) fn restore_hidden(&self, tab: &TabId, filters: Vec<String>) {
        let state = self.store.snapshot();
        let Some(current) = state.tab(tab.as_str()).cloned() else {
            return;
        };
        let session: HashSet<String> = self
            .bridge
            .lock()
            .blocker
            .session_filters(&current.profile_id)
            .iter()
            .filter(|filter| filters.contains(filter))
            .cloned()
            .collect();
        let elements: Vec<HiddenElement> = filters
            .iter()
            .filter_map(|filter| parse_hiding_filter(filter, session.contains(filter)))
            .collect();
        if !session.is_empty()
            && let Some(kept) = self
                .bridge
                .lock()
                .blocker
                .session
                .get_mut(&current.profile_id)
        {
            kept.retain(|filter| !session.contains(filter));
        }
        self.unhide_in_open_tabs(&current.profile_id, &elements);
        let kept: Vec<String> = filters
            .iter()
            .filter(|filter| !session.contains(*filter))
            .cloned()
            .collect();
        let call = (!kept.is_empty())
            .then(|| self.saved_engine_profile(&current.profile_id))
            .flatten()
            .map(|profile| {
                self.blocker_call(
                    profile,
                    scripts::with_hiding_rules(&scripts::script_with(
                        scripts::RESTORE,
                        &[json!(kept)],
                    )),
                    true,
                )
            });
        let me = self.weak();
        let tab = tab.clone();
        let restoring = elements.len() as u64;
        let restored: Vec<HiddenElement> = elements.into_iter().filter(|e| !e.session).collect();
        self.spawn(async move {
            if let Some(call) = call
                && let Err(error) = call.await
            {
                ardia_telemetry::counts::count("hidden_element_write_failures");
                log::warn!("hidden elements weren't restored: {error}");
            } else {
                ardia_telemetry::counts::add("hidden_elements_restored", restoring);
            }
            let Some(me) = me.upgrade() else {
                return;
            };
            if !restored.is_empty() {
                me.reload_covered_tabs(&current.profile_id, &restored);
            }
            me.hidden_elements_changed_for_settings();
            me.refresh_hidden_elements(&tab);
        });
    }

    pub(crate) fn profile_hidden_filters(
        &self,
        profile: &ProfileId,
    ) -> Option<impl std::future::Future<Output = Result<Vec<String>, String>> + 'static> {
        let engine_profile = self.saved_engine_profile(profile)?;
        let read = self.blocker_call(
            engine_profile,
            scripts::with_hiding_rules(scripts::READ_HIDDEN),
            true,
        );
        Some(async move {
            let value = read.await?;
            Ok(serde_json::from_value::<Vec<String>>(value).unwrap_or_default())
        })
    }

    pub(crate) fn profile_user_filters(
        &self,
        profile: &ProfileId,
    ) -> Option<impl std::future::Future<Output = Result<Value, String>> + 'static> {
        let engine_profile = self.saved_engine_profile(profile)?;
        Some(self.blocker_call(
            engine_profile,
            scripts::with_hiding_rules(scripts::READ_USER_FILTERS),
            true,
        ))
    }

    pub(crate) fn save_profile_user_filters(
        &self,
        profile: &ProfileId,
        expected: &str,
        text: &str,
    ) -> Option<impl std::future::Future<Output = Result<Value, String>> + 'static> {
        let engine_profile = self.saved_engine_profile(profile)?;
        Some(self.blocker_call(
            engine_profile,
            scripts::save_user_filters(expected, text),
            true,
        ))
    }

    pub(crate) fn restore_profile_hidden(
        &self,
        profile: &ProfileId,
        filters: Vec<String>,
    ) -> Option<impl std::future::Future<Output = Result<(), String>> + 'static> {
        let engine_profile = self.saved_engine_profile(profile)?;
        let elements: Vec<HiddenElement> = filters
            .iter()
            .filter_map(|filter| parse_hiding_filter(filter, false))
            .collect();
        self.unhide_in_open_tabs(profile, &elements);
        let call = self.blocker_call(
            engine_profile,
            scripts::with_hiding_rules(&scripts::script_with(scripts::RESTORE, &[json!(filters)])),
            true,
        );
        let me = self.weak();
        let profile = profile.clone();
        Some(async move {
            call.await?;
            if let Some(me) = me.upgrade() {
                me.reload_covered_tabs(&profile, &elements);
            }
            Ok(())
        })
    }

    fn reload_covered_tabs(&self, profile: &ProfileId, restored: &[HiddenElement]) {
        let state = self.store.snapshot();
        let saved = self.saved_engine_profile(profile);
        for tab in state.tabs.values() {
            let Some(host) = hiding_host(&tab.url) else {
                continue;
            };
            let covered = restored
                .iter()
                .any(|element| covers_host(&element.host, &host));
            if covered
                && self.saved_engine_profile(&tab.profile_id) == saved
                && self.engine_tab(&tab.id).is_some()
            {
                self.send(HostCommand::Reload(tab.id.clone(), false));
            }
        }
    }

    pub(crate) fn refresh_hidden_elements(&self, tab: &TabId) {
        let Some(read) = self.hidden_elements_on(tab) else {
            self.store_hidden(tab, None);
            return;
        };
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let list = read.await;
            if let Some(me) = me.upgrade() {
                me.store_hidden(&tab, list);
            }
        });
    }

    fn picker_document(&self, tab: &TabId) -> Option<PickerDocument> {
        let tab = self.engine_tab(tab)?;
        let info = self.engine()?.tab_info(tab).ok()?;
        Some(PickerDocument {
            tab,
            browser_id: info.browser_id,
            commits: info.committed_document_count,
        })
    }

    pub(crate) fn start_hiding_element(&self, tab: &TabId) {
        self.start_hiding_element_at(tab, None);
    }

    pub(crate) fn start_hiding_element_at(&self, tab: &TabId, point: Option<[f64; 2]>) {
        let state = self.store.snapshot();
        let Some(current) = state.tab(tab.as_str()).cloned() else {
            return;
        };
        let Some(host) = hiding_host(&current.url) else {
            return;
        };
        if self.bridge.lock().blocker.picking.contains(tab) {
            if let Some(reply) = self.picker(tab, PickerOp::Cancel, &[]) {
                self.spawn(async move {
                    let _ = reply.await;
                });
            }
            return;
        }
        if point.is_some() {
            ardia_telemetry::counts::count("element_picker_context_menu_starts");
        }
        if self.reader_status(tab).active {
            self.send(HostCommand::ToggleReader(tab.clone()));
        }
        let Some(document) = self.picker_document(tab) else {
            return;
        };
        if let Some(engine) = self.engine() {
            let _ = engine.tab_command(document.tab, TabCommand::Focus);
        }
        let page = self.tab_views(tab).and_then(|views| views.page_view);
        let armed = pick::arm(page);
        let Some(start) = self.picker(tab, PickerOp::Start, &menu_pick::start_args(point)) else {
            pick::take(armed, None);
            return;
        };
        self.bridge.lock().blocker.picking.insert(tab.clone());
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let result = start.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            me.bridge.lock().blocker.picking.remove(&tab);
            let confirmed = pick::take(armed, result.as_ref());
            if me.picker_document(&tab) == Some(document) {
                me.finish_pick(&tab, &current, &host, document, result, confirmed);
            }
        });
    }

    fn finish_pick(
        &self,
        tab: &TabId,
        before: &ardia_state::tabs::Tab,
        host: &str,
        document: PickerDocument,
        result: Option<Value>,
        confirmed: bool,
    ) {
        let offered = result
            .as_ref()
            .and_then(|r| r.get("selector"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let refused = result
            .as_ref()
            .and_then(|r| r.get("refused"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if refused {
            ardia_telemetry::counts::count("element_picks_refused");
            if result
                .as_ref()
                .and_then(|r| r.get("notUnique"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                ardia_telemetry::counts::count("element_picks_not_unique");
            }
        } else if offered.is_some() && !confirmed {
            ardia_telemetry::counts::count("element_picks_unconfirmed");
        }
        let state = self.store.snapshot();
        let same_page = state.tab(tab.as_str()).is_some_and(|now| {
            hiding_host(&now.url).as_deref() == Some(host) && now.profile_id == before.profile_id
        });
        let picked = offered
            .clone()
            .filter(|_| !refused && confirmed && same_page);
        let unhide = |selector: &str| {
            if let Some(reply) = self.picker(tab, PickerOp::Unhide, &[json!([selector])]) {
                self.spawn(async move {
                    let _ = reply.await;
                });
            }
        };
        let Some(picked) = picked else {
            if let Some(offered) = offered {
                unhide(&offered);
            }
            ardia_telemetry::counts::count("element_picker_cancels");
            return;
        };
        let filter =
            savable_picked_selector(&picked).and_then(|savable| hiding_filter(host, &savable));
        let Some(filter) = filter else {
            ardia_telemetry::counts::count("element_picks_unsavable");
            ardia_telemetry::counts::count("element_picker_cancels");
            unhide(&picked);
            return;
        };
        let selector = filter[filter.find("##").map_or(0, |at| at + 2)..].to_owned();
        if selector != picked {
            ardia_telemetry::counts::count("hidden_element_selectors_escaped");
        }
        ardia_telemetry::counts::count("elements_hidden");
        if before.profile_id.is_incognito() {
            ardia_telemetry::counts::count("elements_hidden_private");
        }
        if selector != picked
            && let Some(apply) = self.picker(tab, PickerOp::Apply, &[json!([selector])])
        {
            let me = self.weak();
            let tab = tab.clone();
            self.spawn(async move {
                let _ = apply.await;
                if let Some(me) = me.upgrade()
                    && me.picker_document(&tab) == Some(document)
                    && let Some(reply) = me.picker(&tab, PickerOp::Unhide, &[json!([picked])])
                {
                    let _ = reply.await;
                }
            });
        }
        if before.profile_id.is_incognito() {
            {
                let mut bridge = self.bridge.lock();
                let kept = bridge
                    .blocker
                    .session
                    .entry(before.profile_id.clone())
                    .or_default();
                if !kept.contains(&filter) {
                    kept.push(filter);
                }
            }
            self.refresh_hidden_elements(tab);
            return;
        }
        let Some(profile) = self.saved_engine_profile(&before.profile_id) else {
            return;
        };
        let call = self.blocker_call(
            profile,
            scripts::with_hiding_rules(&scripts::script_with(scripts::HIDE, &[json!([filter])])),
            true,
        );
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            if let Err(error) = call.await {
                ardia_telemetry::counts::count("hidden_element_write_failures");
                log::warn!("the hidden element wasn't saved: {error}");
            }
            if let Some(me) = me.upgrade() {
                me.hidden_elements_changed_for_settings();
                me.refresh_hidden_elements(&tab);
            }
        });
    }

    pub(crate) fn note_blocker_event(&self, event: &EngineEvent) {
        if let EngineEvent::LoadingChanged {
            tab,
            loading: false,
        } = event
        {
            self.apply_session_hiding(*tab);
        }
    }

    fn apply_session_hiding(&self, engine_tab: EngineTabId) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        let state = self.store.snapshot();
        let Some(current) = state.tab(tab.as_str()) else {
            return;
        };
        if !current.profile_id.is_incognito() {
            return;
        }
        let Some(host) = hiding_host(&current.url) else {
            return;
        };
        let session = self
            .bridge
            .lock()
            .blocker
            .session_filters(&current.profile_id)
            .to_vec();
        let selectors: Vec<Value> = session
            .iter()
            .filter_map(|filter| parse_hiding_filter(filter, true))
            .filter(|element| covers_host(&element.host, &host))
            .map(|element| json!(element.selector))
            .collect();
        if !selectors.is_empty()
            && let Some(reply) = self.picker(&tab, PickerOp::Apply, &[Value::Array(selectors)])
        {
            self.spawn(async move {
                let _ = reply.await;
            });
        }
    }

    pub fn set_content_blocker_extension(&self, path: Option<PathBuf>) {
        self.bridge.lock().blocker.extension = ExtensionLookup::Resolved(path);
    }

    pub fn content_blocker_launch_reading(&self) -> bool {
        self.bridge.lock().blocker.launch_reading
    }

    pub fn content_blocker_launch_read_due(&self) -> Option<Instant> {
        let bridge = self.bridge.lock();
        bridge
            .blocker
            .launch_reading
            .then_some(bridge.blocker.launch_read_due)
            .flatten()
    }

    pub fn set_content_blocker_idle(&self, idle: Duration) {
        self.bridge.lock().blocker.idle_after = Some(idle);
    }
}

fn note_blocker_write(adds_list: bool, removes_list: bool, result: &Result<Value, String>) {
    let failed = match result {
        Ok(value) => value.get("failed").and_then(Value::as_bool) == Some(true),
        Err(_) => true,
    };
    let field = match (adds_list, removes_list, failed) {
        (true, _, true) => "content_blocker_custom_list_add_failures",
        (true, _, false) => "content_blocker_custom_lists_added",
        (_, true, false) => "content_blocker_custom_lists_removed",
        (_, _, true) => "content_blocker_write_failures",
        _ => return,
    };
    ardia_telemetry::counts::count(field);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::ProfileCommand;
    use serde_json::json;

    #[test]
    fn the_app_hands_its_blocker_view_to_the_site_menu_and_settings() {
        use ardia_engine::MockBrowserEngine;
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};

        let _scope = crate::control_scope::ControlScope::isolated();
        let engine = Arc::new(MockBrowserEngine::started());
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let view = ContentBlockerView {
            enabled: true,
            ..ContentBlockerView::default()
        };
        app.bridge.lock().blocker.view = Some(view.clone());
        assert_eq!(
            ardia_ui::host::UiHost::content_blocker(app.as_ref()),
            Some(view)
        );
    }

    #[test]
    fn a_loaded_profile_inherits_blocker_settings_under_an_expired_socket_ticket() {
        use ardia_engine::BrowserEngine;
        use ardia_engine::mock::MockCall;
        use ardia_ui::sidebar::pager;

        let world = crate::tab_lifecycle::tests::World::new(0);
        let (app, engine) = (world.app, world.engine);
        engine.set_evaluator(|_, code| {
            let value = if code.contains("whitelist: [...t.whitelist].sort()") {
                json!({"lists": ["easylist"], "whitelist": ["news.example"]})
            } else {
                Value::Null
            };
            Ok(Some(json!({"value": value})))
        });
        let start = Instant::now();
        app.set_clock(move || start);
        let window = app.store().snapshot().window_order[0].clone();
        let work = ProfileId::from("work");
        pager::with_pager(window.as_str(), |pager| {
            pager.sync(&ProfileId::from("home"), Some(0), start);
            pager.page_to(&work, 1, start, true);
        });
        assert!(pager::active(window.as_str()));
        app.set_content_blocker_extension(Some("blocker-fixture".into()));
        let profile = futures::executor::block_on(engine.load_profile("Profile 1")).unwrap();
        app.bridge.lock().blocker.launch.settle();
        let ticket = crate::request_ticket::Ticket::admitted(
            Default::default(),
            Duration::ZERO,
            Arc::default(),
        );
        crate::request_ticket::under(Some(ticket), || {
            app.content_blocker_profile_loaded(&ProfileId::from("work"), profile);
        });

        app.poll_parked();
        assert!(engine.calls().iter().any(|call| matches!(call,
            MockCall::Profile(id, ProfileCommand::HoldNavigationsUntilRulesetsOf { .. }) if *id == profile)));
        app.set_clock(move || start + Duration::from_millis(40));
        app.poll_parked();
        assert!(pager::active(window.as_str()));
        let assert_held = || {
            assert!(!engine.calls().iter().any(|call| matches!(
                call,
                MockCall::Window(_, ardia_engine::WindowCommand::SetInternal { on: true })
                    | MockCall::Profile(
                        _,
                        ProfileCommand::ReleaseNavigationHoldReady
                            | ProfileCommand::ReleaseNavigationHold { .. }
                    )
            )));
        };
        assert_held();
        let settled = start + Duration::from_secs(1);
        app.set_clock(move || settled);
        app.poll_parked();
        assert!(!pager::active(window.as_str()));
        assert_held();
        app.set_clock(move || settled + Duration::from_millis(40));

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            app.pump();
            app.poll_parked();
            let calls = engine.calls();
            if let Some(command) = calls.iter().find_map(|call| match call {
                MockCall::Profile(
                    id,
                    command @ (ProfileCommand::ReleaseNavigationHoldReady
                    | ProfileCommand::ReleaseNavigationHold { .. }),
                ) if *id == profile => Some(command),
                _ => None,
            }) {
                assert_eq!(*command, ProfileCommand::ReleaseNavigationHoldReady);
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no blocker navigation hold was released"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_profile_closed_while_swiping_cannot_resume_an_old_blocker_call() {
        use ardia_engine::{BrowserEngine, mock::MockCall};
        use ardia_ui::sidebar::pager;
        use futures::FutureExt;

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = world.app;
        let profile = futures::executor::block_on(world.engine.load_profile("Profile 1")).unwrap();
        let start = Instant::now();
        app.set_clock(move || start);
        let window = app.store().snapshot().window_order[0].clone();
        pager::with_pager(window.as_str(), |pager| {
            pager.sync(&ProfileId::from("home"), Some(0), start);
            pager.page_to(&ProfileId::from("work"), 1, start, true);
        });
        let load = || {
            app.bridge
                .lock()
                .blocker
                .loaded
                .insert(profile, scripts::EXTENSION_ID.into());
        };
        load();
        let mut call = std::pin::pin!(app.blocker_call(profile, "null".into(), false));
        assert!(call.as_mut().now_or_never().is_none());
        app.close_blocker_for_profile(profile);
        load();
        let settled = start + Duration::from_secs(1);
        pager::with_pager(window.as_str(), |pager| pager.position(settled));
        app.set_clock(move || settled);
        assert_eq!(call.now_or_never(), Some(Err("profile gone".into())));
        assert!(!world.engine.calls().iter().any(|call| matches!(
            call,
            MockCall::Window(_, ardia_engine::WindowCommand::SetInternal { on: true })
        )));
    }

    #[test]
    fn a_profile_still_loading_gets_the_blocker_once_the_engine_answers() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};

        let engine = Arc::new(MockBrowserEngine::started());
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.set_content_blocker_extension(Some("blocker-fixture".into()));
        app.start();
        app.pump();
        let profile = futures::executor::block_on(engine.load_profile("Profile 1")).unwrap();
        app.bridge.lock().blocker.launch.settle();
        app.bridge.lock().blocker.default_profile = EngineProfileId::from_raw(999_999);
        engine.defer_component_loads(true);
        app.content_blocker_profile_loaded(&ProfileId::from("work"), profile);
        app.pump();
        app.poll_parked();
        assert!(
            !app.bridge.lock().blocker.loaded.contains_key(&profile),
            "nothing is loaded before the engine answers"
        );

        engine.finish_component_loads();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            app.pump();
            app.poll_parked();
            let held = engine.calls().iter().any(|call| {
                matches!(
                    call,
                    MockCall::Profile(id, ProfileCommand::HoldNavigationsUntilRulesetsOf { .. })
                        if *id == profile
                )
            });
            if held && app.bridge.lock().blocker.loaded.contains_key(&profile) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the late answer never loaded the blocker into the profile"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_profile_whose_load_ends_after_the_default_settled_still_inherits_its_settings() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
        use std::sync::atomic::AtomicUsize;

        let engine = Arc::new(MockBrowserEngine::started());
        let reads = Arc::new(AtomicUsize::new(0));
        engine.set_evaluator({
            let reads = Arc::clone(&reads);
            move |_, code| {
                let value = if code.contains("whitelist: [...t.whitelist].sort()") {
                    reads.fetch_add(1, Ordering::SeqCst);
                    json!({"lists": ["easylist"], "whitelist": []})
                } else {
                    Value::Null
                };
                Ok(Some(json!({"value": value})))
            }
        });
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.set_content_blocker_extension(Some("blocker-fixture".into()));
        app.start();
        app.pump();
        let default = futures::executor::block_on(engine.load_profile("Profile 1")).unwrap();
        let other = futures::executor::block_on(engine.load_profile("Profile 2")).unwrap();
        app.bridge.lock().blocker.default_profile = Some(default);
        app.bridge
            .lock()
            .blocker
            .loaded
            .insert(default, "blocker-id".into());

        engine.defer_component_loads(true);
        app.content_blocker_profile_loaded(&ProfileId::from("work"), other);
        assert!(
            !app.bridge.lock().blocker.launch.settled(),
            "still launching"
        );
        app.blocker_default_settled();
        engine.defer_component_loads(false);
        engine.finish_component_loads();

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            app.pump();
            app.poll_parked();
            if reads.load(Ordering::SeqCst) > 0 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the profile whose load ended late never read the default's settings"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            !app.bridge.lock().blocker.launch.is_waiting(),
            "nothing is left waiting for a launch that already settled"
        );
    }

    struct SlowDefault {
        app: Arc<AppCoordinator>,
        other: EngineProfileId,
        now: Arc<parking_lot::Mutex<Instant>>,
        started: Instant,
        reads: Arc<std::sync::atomic::AtomicUsize>,
        follows: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl SlowDefault {
        fn wakes_after(wake: Option<Duration>) -> SlowDefault {
            use ardia_engine::{BrowserEngine, MockBrowserEngine};
            use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
            use std::sync::atomic::AtomicUsize;

            let engine = Arc::new(MockBrowserEngine::started());
            let started = Instant::now();
            let now = Arc::new(parking_lot::Mutex::new(started));
            let reads = Arc::new(AtomicUsize::new(0));
            let follows = Arc::new(AtomicUsize::new(0));
            engine.set_evaluator({
                let (now, reads, follows) =
                    (Arc::clone(&now), Arc::clone(&reads), Arc::clone(&follows));
                move |_, code| {
                    if code.contains("whitelist: [...t.whitelist].sort()") {
                        let read = reads.fetch_add(1, Ordering::SeqCst) + 1;
                        let awake =
                            wake.is_some_and(|after| *now.lock() >= started + after);
                        if !awake {
                            return Ok(Some(
                                json!({"error": format!("uBlock Origin: timed out ({read})")}),
                            ));
                        }
                        return Ok(Some(
                            json!({"value": {"lists": ["easylist"], "whitelist": ["news.example"]}}),
                        ));
                    }
                    if code.contains("const want = ") {
                        follows.fetch_add(1, Ordering::SeqCst);
                    }
                    Ok(Some(json!({"value": Value::Null})))
                }
            });
            let store = Arc::new(BrowserStore::in_memory(
                BrowserState::default(),
                IdGen::new(1),
            ));
            let app =
                AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
            let reading = Arc::clone(&now);
            app.set_clock(move || *reading.lock());
            app.set_content_blocker_extension(Some("blocker-fixture".into()));
            app.start();
            app.pump();
            let default = futures::executor::block_on(engine.load_profile("Profile 1")).unwrap();
            let other = futures::executor::block_on(engine.load_profile("Profile 2")).unwrap();
            app.bridge.lock().blocker.default_profile = Some(default);
            app.bridge
                .lock()
                .blocker
                .loaded
                .insert(default, "blocker-id".into());
            app.content_blocker_profile_loaded(&ProfileId::from("work"), other);
            app.blocker_default_settled();
            SlowDefault {
                app,
                other,
                now,
                started,
                reads,
                follows,
            }
        }

        fn follows(&self) -> usize {
            self.follows.load(Ordering::SeqCst)
        }

        fn inheriting(&self) -> Option<Option<Instant>> {
            self.app
                .bridge
                .lock()
                .blocker
                .inheriting
                .get(&self.other)
                .copied()
        }

        fn next_retry(&self) -> Option<Option<Instant>> {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                self.app.pump();
                self.app.poll_parked();
                let now = *self.now.lock();
                if self.follows() > 0 {
                    return None;
                }
                match self.inheriting() {
                    None => return Some(None),
                    Some(Some(due)) if due > now => return Some(Some(due)),
                    _ => {}
                }
                assert!(
                    Instant::now() < deadline,
                    "the inherit never settled at {}s",
                    self.elapsed().as_secs()
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn elapsed(&self) -> Duration {
            self.now.lock().saturating_duration_since(self.started)
        }

        fn run(&self) -> Vec<(Duration, bool)> {
            let mut timeline = Vec::new();
            loop {
                match self.next_retry() {
                    None => {
                        timeline.push((self.elapsed(), true));
                        return timeline;
                    }
                    Some(None) => {
                        timeline.push((self.elapsed(), false));
                        return timeline;
                    }
                    Some(Some(due)) => {
                        timeline.push((self.elapsed(), false));
                        *self.now.lock() = due;
                        self.app.clock().moved();
                    }
                }
            }
        }
    }

    fn described(timeline: &[(Duration, bool)]) -> String {
        timeline
            .iter()
            .map(|(at, inherited)| {
                format!(
                    "{}s:{}",
                    at.as_secs(),
                    if *inherited { "inherited" } else { "failed" }
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_profile_opened_at_launch_inherits_from_a_default_blocker_that_wakes_after_a_rosetta_cold_start()
     {
        let launch = SlowDefault::wakes_after(Some(Duration::from_secs(60)));
        let timeline = launch.run();
        let described = described(&timeline);
        eprintln!("inherit timeline: {described}");
        let (last, inherited) = *timeline.last().expect("tried at least once");
        assert!(
            inherited,
            "the profile gave up inheriting at {}s with uBlock Origin ready at 60s: {described}",
            last.as_secs()
        );
        assert!(
            last >= Duration::from_secs(60) && last <= Duration::from_secs(68),
            "{described}"
        );
        assert_eq!(launch.follows(), 1);
        assert_eq!(launch.reads.load(Ordering::SeqCst), timeline.len());
    }

    #[test]
    fn a_profile_stops_asking_a_default_blocker_that_never_answers() {
        let launch = SlowDefault::wakes_after(None);
        let timeline = launch.run();
        let described = described(&timeline);
        let (last, inherited) = *timeline.last().expect("tried at least once");
        assert!(!inherited, "{described}");
        assert!(last >= INHERIT_FOR, "gave up at {}s", last.as_secs());
        assert!(
            last < INHERIT_FOR + LAUNCH_READ_LONGEST_WAIT,
            "gave up at {}s",
            last.as_secs()
        );
        assert_eq!(launch.follows(), 0);
        let reads = launch.reads.load(Ordering::SeqCst);
        assert_eq!(reads, timeline.len());
        assert!(reads <= 30, "{reads} reads in {}s", last.as_secs());
    }

    #[test]
    fn a_profile_closed_while_its_inherit_waits_stops_asking() {
        let launch = SlowDefault::wakes_after(None);
        let Some(Some(due)) = launch.next_retry() else {
            panic!("the first inherit should fail and wait");
        };
        let reads = launch.reads.load(Ordering::SeqCst);
        launch
            .app
            .bridge
            .lock()
            .blocker
            .forget_profile(launch.other);
        *launch.now.lock() = due;
        launch.app.clock().moved();
        assert_eq!(launch.next_retry(), Some(None));
        assert_eq!(launch.reads.load(Ordering::SeqCst), reads);
        assert_eq!(launch.follows(), 0);
    }

    #[test]
    fn a_settings_copy_left_from_before_a_close_cannot_end_the_reopened_profiles_hold() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};
        use std::sync::atomic::AtomicUsize;

        let engine = Arc::new(MockBrowserEngine::started());
        let read_ok = Arc::new(AtomicBool::new(false));
        let follow_ok = Arc::new(AtomicBool::new(false));
        let follows = Arc::new(AtomicUsize::new(0));
        engine.set_evaluator({
            let (read_ok, follow_ok, follows) = (
                Arc::clone(&read_ok),
                Arc::clone(&follow_ok),
                Arc::clone(&follows),
            );
            move |_, code| {
                if code.contains("whitelist: [...t.whitelist].sort()") {
                    if !read_ok.load(Ordering::SeqCst) {
                        return Ok(Some(json!({"error": "uBlock Origin: no reply"})));
                    }
                    return Ok(Some(
                        json!({"value": {"lists": ["easylist"], "whitelist": []}}),
                    ));
                }
                if code.contains("const want = ") {
                    if follows.fetch_add(1, Ordering::SeqCst) == 0 {
                        return Ok(Some(json!({"error": "uBlock Origin: getLists: failed"})));
                    }
                    if !follow_ok.load(Ordering::SeqCst) {
                        return Ok(Some(json!({"error": "uBlock Origin: no reply"})));
                    }
                }
                Ok(Some(json!({"value": Value::Null})))
            }
        });
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.set_content_blocker_extension(Some("blocker-fixture".into()));
        app.start();
        app.pump();
        let other = futures::executor::block_on(engine.load_profile("Profile 2")).unwrap();
        assert_ne!(app.blocker_default_profile(), Some(other));
        app.bridge.lock().blocker.launch.settle();
        let pump_for = |wait: Duration| {
            let until = Instant::now() + wait;
            while Instant::now() < until {
                app.pump();
                app.poll_parked();
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let pump_until = |done: &dyn Fn() -> bool, what: &str| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done() {
                assert!(Instant::now() < deadline, "{what}");
                app.pump();
                app.poll_parked();
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let work = ProfileId::from("work");

        app.content_blocker_profile_loaded(&work, other);
        pump_for(Duration::from_millis(300));
        assert!(engine.holds_navigations(other));
        app.close_blocker_for_profile(other);
        assert!(!engine.holds_navigations(other));
        app.content_blocker_profile_loaded(&work, other);
        assert!(engine.holds_navigations(other));

        read_ok.store(true, Ordering::SeqCst);
        pump_until(
            &|| follows.load(Ordering::SeqCst) >= 2,
            "the settings copies never reached the reopened profile",
        );
        pump_for(Duration::from_millis(300));
        assert!(
            engine.holds_navigations(other),
            "a settings copy from before the close ended the reopened profile's hold"
        );

        follow_ok.store(true, Ordering::SeqCst);
        pump_until(
            &|| !engine.holds_navigations(other),
            "the reopened profile's own settings copy never released it",
        );
        let releases: Vec<ProfileCommand> = engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                ardia_engine::mock::MockCall::Profile(
                    id,
                    command @ (ProfileCommand::ReleaseNavigationHold { .. }
                    | ProfileCommand::ReleaseNavigationHoldReady),
                ) if id == other => Some(command),
                _ => None,
            })
            .collect();
        assert_eq!(
            releases.last(),
            Some(&ProfileCommand::ReleaseNavigationHoldReady)
        );
    }

    #[test]
    fn an_inherit_waiting_to_retry_stops_once_its_profile_reopens_under_a_new_hold() {
        let launch = SlowDefault::wakes_after(None);
        let Some(Some(due)) = launch.next_retry() else {
            panic!("the first inherit should fail and wait");
        };
        let reads = launch.reads.load(Ordering::SeqCst);
        {
            let mut bridge = launch.app.bridge.lock();
            bridge.blocker.forget_profile(launch.other);
            bridge
                .blocker
                .loaded
                .insert(launch.other, "blocker-id".into());
            assert!(bridge.blocker.holds.hold(launch.other).is_some());
        }
        *launch.now.lock() = due;
        launch.app.clock().moved();
        assert_eq!(launch.next_retry(), Some(None));
        assert_eq!(launch.reads.load(Ordering::SeqCst), reads);
    }

    #[test]
    fn a_profile_standing_in_for_the_default_stays_the_source_while_others_load() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};

        let engine = Arc::new(MockBrowserEngine::started());
        let engine_default = engine.default_profile().expect("the engine's default");
        engine
            .release_profile(engine_default)
            .expect("no live engine default");
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.set_content_blocker_extension(Some("blocker-fixture".into()));
        let work = futures::executor::block_on(engine.load_profile("Profile 1")).unwrap();
        let personal = futures::executor::block_on(engine.load_profile("Profile 2")).unwrap();
        assert_eq!(app.configured_default_profile(), None);
        app.bridge
            .lock()
            .blocker
            .loaded
            .insert(work, "blocker-id".into());
        assert_eq!(app.blocker_default_profile(), Some(work));
        app.bridge
            .lock()
            .blocker
            .loaded
            .insert(personal, "blocker-id".into());
        for _ in 0..8 {
            assert_eq!(app.blocker_default_profile(), Some(work));
        }
        assert_eq!(app.bridge.lock().blocker.default_profile, Some(work));
    }

    #[test]
    fn state_reads_map_like_the_old_driver() {
        let view = parse_state(
            &json!({
                "lists": [
                    {"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "defaultOn": true, "filters": 12, "failed": false},
                    {"id": "fanboy-cookiemonster", "group": "annoyances", "enabled": false},
                    {"title": "no id"}
                ],
                "networkFilters": 900, "cosmeticFilters": 40, "enabled": true,
                "allowedHosts": ["example.com", 3], "version": "1.77.0"
            }),
        )
        .expect("a state");
        assert_eq!(view.version, "1.77.0");
        assert!(view.enabled && view.stats.ready);
        assert_eq!(view.lists.len(), 2);
        assert_eq!(view.lists[1].category, "cookies");
        assert_eq!(view.lists[1].title, "fanboy-cookiemonster");
        assert_eq!(view.allowed_hosts, vec!["example.com".to_owned()]);
        assert_eq!(view.stats.network_filters, 900);
        assert!(view.allows("www.example.com"));
        assert!(parse_state(&json!({})).is_none());
        let off = unavailable("v".into(), "not loaded".into());
        assert!(!off.stats.ready && off.stats.error.as_deref() == Some("not loaded"));
    }

    #[test]
    fn a_link_onto_the_blocked_page_opens_behind() {
        let blocked = format!(
            "chrome-extension://{}/document-blocked.html?details=x",
            scripts::EXTENSION_ID
        );
        assert!(is_blocked_page(&blocked));
        assert!(opens_behind("foreground_tab", &blocked));
        assert!(opens_behind("popup", &blocked));
        assert!(!opens_behind("background_tab", &blocked));
        assert!(!opens_behind("current_tab", &blocked));
        assert!(!opens_behind("foreground_tab", "https://example.com/"));
        assert!(!is_blocked_page(
            "chrome-extension://otherextensionidxxxxxxxxxxxxxxxx/document-blocked.html"
        ));
        assert!(!is_blocked_page(&format!(
            "chrome-extension://{}/dashboard.html",
            scripts::EXTENSION_ID
        )));
    }

    #[test]
    fn hiding_filters_follow_the_picker_grammar() {
        assert_eq!(
            hiding_filter("example.com", " div.ad > span:nth-of-type(2) ").as_deref(),
            Some("example.com##div.ad > span:nth-of-type(2)")
        );
        assert_eq!(
            hiding_filter("example.com", "div[data-testid=\"promo\"]").as_deref(),
            Some("example.com##div[data-testid=\"promo\"]")
        );
        assert!(hiding_filter("example.com", "div:has(.x)").is_none());
        assert!(hiding_filter("example.com", "div { color: red }").is_none());
        assert!(hiding_filter("example.com", "#\\31 23").is_some());
        assert_eq!(
            savable_picked_selector("div[data-qa=\"a{b}\"]").as_deref(),
            Some("div[data-qa=\"a\\7b b\\7d \"]")
        );
        assert_eq!(savable_picked_selector("a\nb"), None);
        let list = hidden_list(
            "news.example.com".into(),
            &["example.com##.ad".into(), "other.org##.ad".into()],
            &["news.example.com##.promo".into()],
        );
        assert_eq!(list.elements.len(), 2);
        assert!(list.elements[1].session);
    }

    #[test]
    fn a_failed_read_keeps_the_version_an_earlier_one_reported() {
        let answered = parse_state(&json!({"lists": [], "version": "1.77.0"})).unwrap();
        let mut failed = unavailable(String::new(), "timed out".into());
        keep_known_version(&mut failed, None);
        assert_eq!(failed.version, "");
        keep_known_version(&mut failed, Some(&answered));
        assert_eq!(failed.version, "1.77.0");
        let mut updated = parse_state(&json!({"lists": [], "version": "1.78.0"})).unwrap();
        keep_known_version(&mut updated, Some(&answered));
        assert_eq!(updated.version, "1.78.0");
    }

    #[test]
    fn the_bundled_extension_is_found_under_resources() {
        let root = std::env::temp_dir().join(format!("ardia-blocker-test-{}", std::process::id()));
        let ext = root.join("Extensions").join("ublock");
        std::fs::create_dir_all(&ext).expect("scratch dir");
        assert_eq!(bundled_extension_in(&root), None);
        std::fs::write(ext.join("manifest.json"), r#"{"version": "1.77.0"}"#).expect("manifest");
        assert_eq!(bundled_extension_in(&root), Some(ext));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_destroyed_cached_default_profile_recovers_on_refresh() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::{BrowserState, BrowserStore, ids::IdGen};

        let engine = Arc::new(MockBrowserEngine::started());
        engine.set_evaluator(|_, code| {
            if !code.contains("chrome-extension://") {
                return Ok(None);
            }
            if code.contains("fetch('/assets/assets.json')") {
                return Ok(Some(json!({"value": {
                    "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                    "networkFilters": 10, "cosmeticFilters": 2, "enabled": true,
                    "allowedHosts": []
                }})));
            }
            Ok(Some(json!({"value": Value::Null})))
        });
        let stale = futures::executor::block_on(engine.load_profile("Profile 1")).expect("temp");
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.set_content_blocker_extension(Some("blocker-fixture".into()));
        app.start();
        app.pump();
        app.bridge.lock().blocker.default_profile = Some(stale);
        engine
            .release_profile(stale)
            .expect("release cached profile");

        app.refresh_content_blocker();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            app.pump();
            app.poll_parked();
            if let Some(view) = app.content_blocker_view() {
                assert!(
                    view.stats.ready && view.stats.error.is_none(),
                    "refresh should recover from a destroyed cached default profile: {view:?}"
                );
                break;
            }
            assert!(Instant::now() < deadline, "blocker refresh never finished");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
