pub mod oauth;
pub mod session;
pub mod sources;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use ardia_state::live::{
    CompletionState, FolderError, FolderState, LiveAccount, LiveCommand, LiveError, LiveErrorKind,
    LiveFilters, LiveFolder, LiveItem, LiveSourceId, LiveState, order_items,
};
use ardia_state::model::LiveItem as TabLiveItem;
use ardia_state::{Action, BrowserStore, NewTab, TabId, WindowId};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::net::Transport;
use crate::secrets::SecretStore;
use session::{CoordinatorSessionRunner, SessionPageRunner};
use sources::{Endpoints, GithubAuth, GithubClient, Net};

pub const CANONICAL_DOC: &str = "live.canonical.json";
pub const LEGACY_DOC: &str = "live.json";
const TICK: Duration = Duration::from_secs(30);
const STARTUP_DELAY_MS: i64 = 2500;
const SAVE_DELAY_MS: i64 = 800;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;
pub type MainWork = Box<dyn FnOnce(&LiveHub) + Send>;
pub type MainRunner = Arc<dyn Fn(MainWork) + Send + Sync>;

enum Job {
    Refresh {
        folder: String,
        interactive: bool,
        asked: u64,
    },
    CheckSession {
        profile: String,
    },
    Focus,
    Wake,
}

fn source_slot(source: LiveSourceId) -> usize {
    match source {
        LiveSourceId::Github => 0,
        LiveSourceId::Bitbucket => 1,
        LiveSourceId::Notion => 2,
        LiveSourceId::Confluence => 3,
        LiveSourceId::Gdrive => 4,
    }
}

#[derive(Clone, Copy)]
struct FetchRun {
    interactive: bool,
    asked: u64,
    github_gen: u64,
    source_gen: u64,
}

type FetchKey = (LiveSourceId, Option<i64>, Option<String>, String, u64);
type Fetched = Result<Vec<LiveItem>, LiveError>;
type ResolveKey = (LiveSourceId, Option<i64>, Vec<(String, String)>, u64);
type Resolved = Result<HashMap<String, CompletionState>, LiveError>;

pub struct LiveHub {
    me: Weak<LiveHub>,
    state: Mutex<Arc<LiveState>>,
    envelope: Mutex<Map<String, Value>>,
    dir: Option<PathBuf>,
    secrets: SecretStore,
    transport: Option<Arc<dyn Transport>>,
    session: Mutex<Option<Arc<dyn SessionPageRunner>>>,
    endpoints: Endpoints,
    github: Mutex<GithubClient>,
    github_auth: Mutex<GithubAuth>,
    github_ui: Mutex<()>,
    github_generation: AtomicU64,
    source_generations: [AtomicU64; 5],
    github_connect_seq: AtomicU64,
    github_paused_until: AtomicI64,
    jobs: Mutex<Option<Sender<crate::counted::Counted<Job>>>>,
    timers: Mutex<Vec<(i64, crate::counted::Counted<Timer>)>>,
    notify: Mutex<Vec<Notify>>,
    store: Option<Arc<BrowserStore>>,
    counter: AtomicU64,
    inflight: Mutex<HashSet<String>>,
    next_auto_at: Mutex<HashMap<String, i64>>,
    fetch_clock: AtomicU64,
    shared_fetches: Mutex<HashMap<FetchKey, (u64, bool, bool, Fetched)>>,
    shared_resolves: Mutex<HashMap<ResolveKey, (u64, bool, bool, Resolved)>>,
    main: Mutex<Option<MainRunner>>,
    last_saved: Mutex<Option<Value>>,
    revision: AtomicU64,
}

#[derive(Clone, Debug, PartialEq)]
enum Timer {
    Finish {
        folder: String,
        ids: Vec<String>,
        github_gen: Option<u64>,
    },
    Save,
    Startup,
}

fn read_doc(dir: &std::path::Path) -> (Map<String, Value>, Value) {
    if let Ok(bytes) = std::fs::read(dir.join(CANONICAL_DOC))
        && let Ok(Value::Object(envelope)) = serde_json::from_slice::<Value>(&bytes)
    {
        let payload = envelope.get("payload").cloned().unwrap_or(Value::Null);
        return (envelope, payload);
    }
    let legacy = std::fs::read(dir.join(LEGACY_DOC))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(Value::Null);
    (Map::new(), legacy)
}

impl LiveHub {
    pub fn new(
        dir: Option<PathBuf>,
        secrets: SecretStore,
        transport: Option<Arc<dyn Transport>>,
        endpoints: Endpoints,
        store: Option<Arc<BrowserStore>>,
    ) -> Arc<LiveHub> {
        let (envelope, payload) = dir.as_deref().map(read_doc).unwrap_or_default();
        let state = LiveState::from_saved(payload, now_ms());
        Arc::new_cyclic(|me| LiveHub {
            me: me.clone(),
            state: Mutex::new(Arc::new(state)),
            envelope: Mutex::new(envelope),
            dir,
            secrets,
            transport,
            session: Mutex::new(None),
            endpoints,
            github: Mutex::new(GithubClient::default()),
            github_auth: Mutex::new(GithubAuth::default()),
            github_ui: Mutex::new(()),
            github_generation: AtomicU64::new(0),
            source_generations: std::array::from_fn(|_| AtomicU64::new(0)),
            github_connect_seq: AtomicU64::new(0),
            github_paused_until: AtomicI64::new(0),
            jobs: Mutex::new(None),
            timers: Mutex::new(Vec::new()),
            notify: Mutex::new(Vec::new()),
            store,
            counter: AtomicU64::new(0),
            inflight: Mutex::new(HashSet::new()),
            next_auto_at: Mutex::new(HashMap::new()),
            fetch_clock: AtomicU64::new(0),
            shared_fetches: Mutex::new(HashMap::new()),
            shared_resolves: Mutex::new(HashMap::new()),
            main: Mutex::new(None),
            last_saved: Mutex::new(None),
            revision: AtomicU64::new(1),
        })
    }

    pub fn set_main_runner(&self, runner: MainRunner) {
        *self.main.lock() = Some(runner);
    }

    pub fn set_session_runner(&self, runner: Arc<dyn SessionPageRunner>) {
        *self.session.lock() = Some(runner);
    }

    fn has_session_runner(&self) -> bool {
        self.session.lock().is_some()
    }

    fn github_uses_token(&self, net: &Net, state: &LiveState) -> bool {
        state.accounts.contains_key(&LiveSourceId::Github)
            || matches!(
                net.secrets
                    .read(&net.endpoints.account(LiveSourceId::Github)),
                crate::secrets::SecretRead::Found(_) | crate::secrets::SecretRead::Error
            )
    }

    pub(crate) fn on_main(&self, work: MainWork) {
        let runner = self.main.lock().clone();
        match runner {
            Some(runner) => runner(work),
            None => work(self),
        }
    }

    pub fn snapshot(&self) -> Arc<LiveState> {
        Arc::clone(&self.state.lock())
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn subscribe(&self, notify: Notify) {
        self.notify.lock().push(notify);
    }

    fn changed(&self, persist: bool) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        if persist {
            self.schedule(now_ms() + SAVE_DELAY_MS, Timer::Save);
        }
        let listeners: Vec<Notify> = self.notify.lock().clone();
        for listener in listeners {
            listener();
        }
    }

    fn source_gen(&self, source: LiveSourceId) -> u64 {
        self.source_generations[source_slot(source)].load(Ordering::Acquire)
    }

    fn bump_source_gen(&self, source: LiveSourceId) {
        self.source_generations[source_slot(source)].fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn mark_accounts_changed(&self, source: LiveSourceId) {
        let guard = self.state.lock();
        self.bump_source_gen(source);
        self.next_auto_at.lock().retain(|id, _| {
            guard
                .folders
                .get(id)
                .is_some_and(|f| !f.sources.contains(&source))
        });
    }

    pub fn update<R>(&self, persist: bool, change: impl FnOnce(&mut LiveState) -> R) -> R {
        let out = {
            let mut guard = self.state.lock();
            let before_accounts = guard.accounts.clone();
            let before_folders = guard.folders.clone();
            let state = Arc::make_mut(&mut guard);
            let out = change(state);
            if state.accounts != before_accounts {
                for src in [
                    LiveSourceId::Github,
                    LiveSourceId::Bitbucket,
                    LiveSourceId::Notion,
                    LiveSourceId::Confluence,
                    LiveSourceId::Gdrive,
                ] {
                    if state.accounts.get(&src) != before_accounts.get(&src) {
                        self.bump_source_gen(src);
                    }
                }
                self.next_auto_at.lock().retain(|id, _| {
                    state.folders.get(id).is_some_and(|f| {
                        f.sources
                            .iter()
                            .all(|src| state.accounts.get(src) == before_accounts.get(src))
                    })
                });
            } else if state.folders != before_folders {
                let mut next_auto = self.next_auto_at.lock();
                next_auto.retain(|id, _| {
                    state
                        .folders
                        .get(id)
                        .is_some_and(|f| before_folders.get(id) == Some(f))
                });
            }
            out
        };
        self.changed(persist);
        out
    }

    fn schedule(&self, at: i64, timer: Timer) {
        let mut timers = self.timers.lock();
        if timer == Timer::Save && timers.iter().any(|(_, t)| *t.get() == Timer::Save) {
            timers.retain(|(_, t)| *t.get() != Timer::Save);
        }
        timers.push((at, crate::counted::Counted::new(timer)));
        drop(timers);
        self.send(Job::Wake);
    }

    fn ask_refresh(&self, folder: String, interactive: bool) {
        let asked = self.fetch_clock.load(Ordering::Acquire);
        self.send(Job::Refresh {
            folder,
            interactive,
            asked,
        });
    }

    fn ask_refresh_github_folders(&self) {
        let live = self.snapshot();
        for id in live.folder_order.clone() {
            if live
                .folders
                .get(&id)
                .is_some_and(|f| f.sources.contains(&LiveSourceId::Github))
            {
                self.ask_refresh(id, false);
            }
        }
    }

    fn check_github_session(&self, profile: &str) {
        let _counting = crate::counted::carried().enter();
        let Some(runner) = self.session.lock().clone() else {
            return;
        };
        let live = self.snapshot();
        if live.accounts.contains_key(&LiveSourceId::Github) {
            return;
        }
        let (_, status) =
            session::fetch_github_session(runner.as_ref(), profile, LiveFilters::default());
        self.update(false, |s| s.record_github_session(profile, status));
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = self.jobs.lock().as_ref() {
            let _ = jobs.send(crate::counted::Counted::new(job));
        }
    }

    pub fn save_now(&self) -> bool {
        let Some(dir) = &self.dir else {
            return false;
        };
        let payload = self.snapshot().saved();
        if self.last_saved.lock().as_ref() == Some(&payload) {
            ardia_telemetry::counts::count("live_saves_unchanged");
            return true;
        }
        let mut envelope = self.envelope.lock();
        let revision = envelope
            .get("revision")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            + 1;
        envelope.entry("format").or_insert(json!(1));
        envelope.insert("revision".into(), json!(revision));
        envelope.insert("payload".into(), payload.clone());
        for key in [
            "clients",
            "generations",
            "incarnations",
            "owners",
            "tombstones",
        ] {
            envelope.entry(key).or_insert(json!({}));
        }
        envelope
            .entry("epoch")
            .or_insert_with(|| json!(uuid::Uuid::new_v4().to_string()));
        let Ok(bytes) = serde_json::to_vec(&Value::Object(envelope.clone())) else {
            return false;
        };
        let temp = dir.join(format!("{CANONICAL_DOC}.tmp"));
        let written = std::fs::write(&temp, bytes).is_ok()
            && std::fs::rename(&temp, dir.join(CANONICAL_DOC)).is_ok();
        if written {
            ardia_telemetry::counts::count("live_saves_written");
            *self.last_saved.lock() = Some(payload);
        }
        written
    }

    pub fn start(self: &Arc<Self>) {
        let (sender, receiver) = channel();
        *self.jobs.lock() = Some(sender);
        self.schedule(now_ms() + STARTUP_DELAY_MS, Timer::Startup);
        let hub = Arc::downgrade(self);
        let spawned = std::thread::Builder::new()
            .name("ardia-live".into())
            .spawn(move || worker(hub, receiver));
        if let Err(problem) = spawned {
            log::warn!("live folders couldn't start: {problem}");
        }
        self.sync_tabs();
    }

    pub fn note_focus(&self) {
        self.send(Job::Focus);
    }

    pub fn paused_until(&self, source: LiveSourceId) -> Option<i64> {
        if source != LiveSourceId::Github {
            return None;
        }
        let until = self.github_paused_until.load(Ordering::Acquire);
        (until > now_ms()).then_some(until)
    }

    pub fn status_text(&self, folder: &str) -> String {
        let now = now_ms();
        let source = self
            .snapshot()
            .status
            .get(folder)
            .and_then(|s| s.error.as_ref().map(|e| e.source));
        self.snapshot()
            .status_text(folder, now, source.and_then(|s| self.paused_until(s)))
    }

    pub(crate) fn new_folder_id(&self) -> String {
        let n = self.counter.fetch_add(1, Ordering::Relaxed) + 1;
        format!("lf-{}-{}", radix36(now_ms() as u64), radix36(n))
    }

    pub fn command(&self, command: LiveCommand) {
        let now = now_ms();
        match command {
            LiveCommand::Refresh { folder, manual } => {
                if manual {
                    self.update(true, |s| s.unhide(&folder));
                }
                self.ask_refresh(folder, manual);
            }
            LiveCommand::CreateFolder {
                window,
                kind,
                sources,
                name,
            } => {
                let Some(profile) = self.window_profile(&window) else {
                    return;
                };
                let id = self.new_folder_id();
                let id = self.update(true, |s| {
                    let connected = s.connected_sources(kind);
                    let sources = sources.or((!connected.is_empty()).then_some(connected));
                    let id = s.create_folder(id, &profile, kind, sources, now);
                    if let Some(name) = name {
                        s.update_folder(&id, |f| f.name = name);
                    }
                    id
                });
                self.ask_refresh(id, true);
            }
            LiveCommand::RemoveFolder { folder } => {
                self.close_folder_tabs(&folder);
                self.update(true, |s| s.remove_folder(&folder));
            }
            LiveCommand::OpenItem {
                window,
                folder,
                item,
                background,
            } => self.open_item(&window, &folder, &item, background),
            LiveCommand::Connect {
                source,
                token,
                user,
                site,
            } => {
                if let Err(error) = self.connect(source, &token, user.as_deref(), site.as_deref()) {
                    log::debug!("couldn't connect {}: {}", source.key(), error.message);
                }
            }
            LiveCommand::Disconnect { source } => {
                if source == LiveSourceId::Github {
                    let disconnect_seq = self.begin_github_connect();
                    let async_disconnect = self.main.lock().is_some();
                    if async_disconnect && let Some(live) = self.me.upgrade() {
                        let token = crate::counted::token();
                        if let Err(problem) =
                            crate::counted::thread_under("live-disconnect", token, move || {
                                live.disconnect_github_at(disconnect_seq);
                            })
                        {
                            log::warn!("couldn't disconnect GitHub in the background: {problem}");
                        }
                    } else {
                        self.disconnect_github_at(disconnect_seq);
                    }
                } else if self.secrets.delete(&self.endpoints.account(source)) {
                    self.update(true, |s| s.set_account(source, None));
                }
            }
            LiveCommand::SetGithubSession { on } => {
                self.update(true, |s| {
                    s.apply_local(&LiveCommand::SetGithubSession { on }, now);
                });
                self.bump_source_gen(LiveSourceId::Github);
                self.shared_fetches.lock().clear();
                self.ask_refresh_github_folders();
            }
            LiveCommand::CheckGithubSession { profile } => {
                self.update(false, |s| {
                    if matches!(
                        s.github_sessions.get(&profile),
                        Some(ardia_state::live::GithubSessionStatus::CheckFailed { .. })
                    ) {
                        s.record_github_session(&profile, None);
                    }
                });
                self.send(Job::CheckSession { profile });
            }
            other => {
                let changed = match &other {
                    LiveCommand::SetOptions { folder, .. }
                    | LiveCommand::SetQuery { folder, .. } => Some(folder.clone()),
                    _ => None,
                };
                self.update(true, |s| s.apply_local(&other, now));
                if let Some(folder) = changed {
                    self.ask_refresh(folder, false);
                }
                self.sync_tabs();
            }
        }
    }

    fn window_profile(&self, window: &WindowId) -> Option<String> {
        let store = self.store.as_ref()?;
        let state = store.snapshot();
        let w = state.window(window.as_str())?;
        (w.kind != ardia_state::windows::WindowKind::Incognito)
            .then(|| w.profile_id.as_str().to_owned())
    }

    fn set_account_state(
        &self,
        source: LiveSourceId,
        account: Option<LiveAccount>,
        next_github_gen: Option<u64>,
    ) {
        let _ui = (source == LiveSourceId::Github).then(|| self.github_ui.lock());
        let mut guard = self.state.lock();
        let state = Arc::make_mut(&mut guard);
        state.set_account(source, account);
        self.bump_source_gen(source);
        self.next_auto_at.lock().retain(|id, _| {
            state
                .folders
                .get(id)
                .is_some_and(|f| !f.sources.contains(&source))
        });
        if source == LiveSourceId::Github {
            if let Some(next_gen) = next_github_gen {
                self.github_generation.store(next_gen, Ordering::Release);
            }
            let pending: Vec<(String, Vec<String>)> = state
                .completing
                .iter()
                .map(|(folder, ids)| {
                    (
                        folder.clone(),
                        ids.iter()
                            .filter(|id| id.starts_with("github:"))
                            .cloned()
                            .collect::<Vec<_>>(),
                    )
                })
                .filter(|(_, ids)| !ids.is_empty())
                .collect();
            for (folder, ids) in pending {
                state.finish_completing(&folder, &ids);
            }
        }
    }

    pub(crate) fn begin_github_connect(&self) -> u64 {
        self.github_connect_seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub(crate) fn is_current_github_connect(&self, seq: Option<u64>) -> bool {
        seq.is_none_or(|s| self.github_connect_seq.load(Ordering::Acquire) == s)
    }

    fn disconnect_github_at(&self, disconnect_seq: u64) -> bool {
        let disconnected = {
            let mut auth = self.github_auth.lock();
            if auth.last_connect_seq() > disconnect_seq {
                return false;
            }
            if self
                .secrets
                .delete(&self.endpoints.account(LiveSourceId::Github))
            {
                let next_gen = auth.bump_generation();
                self.github_paused_until.store(0, Ordering::Release);
                self.set_account_state(LiveSourceId::Github, None, Some(next_gen));
                true
            } else {
                false
            }
        };
        if disconnected {
            self.changed(true);
        }
        disconnected
    }

    pub fn connect_github_tokens(&self, tokens: sources::GithubTokens) -> Result<(), LiveError> {
        self.connect_github_tokens_unless(tokens, None, None)
    }

    pub(crate) fn connect_github_tokens_unless(
        &self,
        tokens: sources::GithubTokens,
        cancel: Option<&AtomicBool>,
        seq: Option<u64>,
    ) -> Result<(), LiveError> {
        let seq = seq.unwrap_or_else(|| self.begin_github_connect());
        let is_cancelled = || {
            cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
                || self.github_connect_seq.load(Ordering::Acquire) != seq
        };
        if is_cancelled() {
            return Err(LiveError::new(LiveErrorKind::SignedOut, "Cancelled"));
        }
        let transport = self
            .transport
            .as_deref()
            .ok_or_else(|| LiveError::new(LiveErrorKind::Network, "Couldn't connect"))?;
        let net = Net {
            transport,
            endpoints: &self.endpoints,
            secrets: &self.secrets,
        };
        let now = now_ms();
        let viewer = GithubClient::default().viewer(&net, &tokens.access_token, now)?;
        if is_cancelled() {
            return Err(LiveError::new(LiveErrorKind::SignedOut, "Cancelled"));
        }
        let (login, name, avatar) = viewer.ok_or_else(|| {
            LiveError::new(LiveErrorKind::SignedOut, "GitHub didn't accept the token")
        })?;
        let account = sources::account(login, name, avatar, now);
        let stored = if tokens.refresh_token.is_some() {
            sources::stored_github_tokens(&tokens)
        } else {
            tokens.access_token
        };
        {
            let mut auth = self.github_auth.lock();
            if is_cancelled() {
                return Err(LiveError::new(LiveErrorKind::SignedOut, "Cancelled"));
            }
            let account_key = self.endpoints.account(LiveSourceId::Github);
            let previous = self.secrets.read(&account_key);
            if is_cancelled() {
                return Err(LiveError::new(LiveErrorKind::SignedOut, "Cancelled"));
            }
            if !self.secrets.set(&account_key, &stored) {
                return Err(LiveError::new(
                    LiveErrorKind::Other,
                    "The Keychain didn't save the sign-in",
                ));
            }
            if is_cancelled() {
                match previous {
                    crate::secrets::SecretRead::Found(old) => {
                        let _ = self.secrets.set(&account_key, &old);
                    }
                    crate::secrets::SecretRead::Missing => {
                        let _ = self.secrets.delete(&account_key);
                    }
                    crate::secrets::SecretRead::Error => {}
                }
                return Err(LiveError::new(LiveErrorKind::SignedOut, "Cancelled"));
            }
            let next_gen = auth.bump_generation();
            auth.record_connect_seq(seq);
            self.github_paused_until.store(0, Ordering::Release);
            self.set_account_state(LiveSourceId::Github, Some(account), Some(next_gen));
        }
        self.changed(true);
        Ok(())
    }

    pub fn connect(
        &self,
        source: LiveSourceId,
        typed: &str,
        user: Option<&str>,
        site: Option<&str>,
    ) -> Result<(), LiveError> {
        let token = typed.trim();
        if source == LiveSourceId::Github {
            return self.connect_github_tokens(sources::GithubTokens {
                access_token: token.to_owned(),
                refresh_token: None,
                expires_at: None,
                client_id: None,
            });
        }
        let transport = self
            .transport
            .as_deref()
            .ok_or_else(|| LiveError::new(LiveErrorKind::Network, "Couldn't connect"))?;
        let net = Net {
            transport,
            endpoints: &self.endpoints,
            secrets: &self.secrets,
        };
        let now = now_ms();
        let account = match source {
            LiveSourceId::Github => unreachable!(),
            LiveSourceId::Bitbucket => {
                let user = user.unwrap_or_default().trim().to_owned();
                let (me, _) = net.request(
                    "GET",
                    &format!("{}/user", self.endpoints.bitbucket()),
                    &[("Authorization", sources::basic(&user, token))],
                    None,
                )?;
                self.update(true, |s| s.config.bitbucket_user = user.clone());
                sources::account(
                    me.get("account_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    me.get("display_name")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    me.pointer("/links/avatar/href")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    now,
                )
            }
            LiveSourceId::Notion => {
                let headers = [
                    ("Authorization", sources::bearer(token)),
                    ("Notion-Version", "2022-06-28".to_owned()),
                ];
                let (me, _) = net.request(
                    "GET",
                    &format!("{}/users/me", self.endpoints.notion()),
                    &headers,
                    None,
                )?;
                let workspace = me
                    .pointer("/bot/workspace_name")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let login = workspace
                    .clone()
                    .or_else(|| me.get("name").and_then(Value::as_str).map(str::to_owned))
                    .unwrap_or_else(|| "Notion".into());
                sources::account(login, workspace, None, now)
            }
            LiveSourceId::Confluence => {
                let email = user.unwrap_or_default().trim().to_owned();
                let base = site
                    .unwrap_or_default()
                    .trim()
                    .trim_end_matches('/')
                    .to_owned();
                let base = if base.starts_with("http://") || base.starts_with("https://") {
                    base
                } else {
                    format!("https://{base}")
                };
                let (me, _) = net.request(
                    "GET",
                    &format!(
                        "{}/wiki/rest/api/user/current",
                        self.endpoints.confluence(&base)
                    ),
                    &[("Authorization", sources::basic(&email, token))],
                    None,
                )?;
                self.update(true, |s| {
                    s.config.confluence_site = base.clone();
                    s.config.confluence_email = email.clone();
                });
                sources::account(
                    me.get("accountId")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    me.get("displayName")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    None,
                    now,
                )
            }
            LiveSourceId::Gdrive => {
                return Err(LiveError::new(
                    LiveErrorKind::Other,
                    "Google Drive connects through its sign-in page",
                ));
            }
        };
        if !self.secrets.set(&self.endpoints.account(source), token) {
            return Err(LiveError::new(
                LiveErrorKind::Other,
                "The Keychain didn't save the sign-in",
            ));
        }
        self.update(true, |s| s.set_account(source, Some(account)));
        self.mark_accounts_changed(source);
        Ok(())
    }

    fn fetch_source(
        &self,
        net: &Net,
        state: &LiveState,
        source: LiveSourceId,
        folder: &LiveFolder,
        run: FetchRun,
        use_github_session: bool,
    ) -> Fetched {
        let session_profile = (source == LiveSourceId::Github && use_github_session)
            .then(|| folder.profile_id.clone());
        let key: FetchKey = (
            source,
            state.accounts.get(&source).map(|a| a.connected_at),
            session_profile,
            serde_json::to_string(&folder.filters).unwrap_or_default(),
            if source == LiveSourceId::Github {
                run.github_gen
            } else {
                run.source_gen
            },
        );
        let shared = self
            .shared_fetches
            .lock()
            .get(&key)
            .filter(|(finished, was_interactive, held, _)| {
                *finished > run.asked && (!run.interactive || *was_interactive || !*held)
            })
            .map(|(_, _, _, fetched)| fetched.clone());
        if let Some(fetched) = shared {
            ardia_telemetry::counts::count("live_source_fetches_shared");
            return fetched;
        }
        ardia_telemetry::counts::count("live_source_fetches");
        let (fetched, held) =
            self.fetch_source_now(net, state, source, folder, run, use_github_session);
        if (source != LiveSourceId::Github
            || self.github_generation.load(Ordering::Acquire) == run.github_gen)
            && self.source_gen(source) == run.source_gen
        {
            let mut shared = self.shared_fetches.lock();
            let finished = self.fetch_clock.fetch_add(1, Ordering::AcqRel) + 1;
            shared.insert(key, (finished, run.interactive, held, fetched.clone()));
        }
        fetched
    }

    fn fetch_source_now(
        &self,
        net: &Net,
        state: &LiveState,
        source: LiveSourceId,
        folder: &LiveFolder,
        run: FetchRun,
        use_github_session: bool,
    ) -> (Fetched, bool) {
        let now = now_ms();
        match source {
            LiveSourceId::Github => {
                if use_github_session {
                    let runner = self.session.lock().clone();
                    if let Some(runner) = runner {
                        let (fetched, status) = session::fetch_github_session(
                            runner.as_ref(),
                            &folder.profile_id,
                            folder.filters,
                        );
                        self.update(false, |s| {
                            s.record_github_session(&folder.profile_id, status)
                        });
                        return (fetched, false);
                    }
                }
                let mut github = self.github.lock();
                let res = github.fetch_folder_for_gen(
                    sources::GithubFetch {
                        auth: &self.github_auth,
                        net,
                        state,
                        interactive: run.interactive,
                        now,
                    },
                    folder,
                    run.github_gen,
                );
                let held = github.was_held();
                let paused = github.paused_until(now_ms()).unwrap_or(0);
                drop(github);
                let auth = self.github_auth.lock();
                if auth.generation() == run.github_gen {
                    self.github_paused_until.store(paused, Ordering::Release);
                }
                (res, held)
            }
            LiveSourceId::Bitbucket => (sources::fetch_bitbucket(net, state, folder), false),
            LiveSourceId::Notion => (sources::fetch_notion(net, state), false),
            LiveSourceId::Confluence => (sources::fetch_confluence(net, state), false),
            LiveSourceId::Gdrive => (sources::fetch_drive(net, state, now), false),
        }
    }

    fn resolve_gone(
        &self,
        net: &Net,
        state: &LiveState,
        source: LiveSourceId,
        items: &[LiveItem],
        run: FetchRun,
    ) -> Resolved {
        let mut ids: Vec<(String, String)> = items
            .iter()
            .map(|it| (it.id.clone(), format!("{:?}", it.section)))
            .collect();
        ids.sort();
        let key: ResolveKey = (
            source,
            state.accounts.get(&source).map(|a| a.connected_at),
            ids,
            if source == LiveSourceId::Github {
                run.github_gen
            } else {
                run.source_gen
            },
        );
        let shared = self
            .shared_resolves
            .lock()
            .get(&key)
            .filter(|(finished, was_interactive, held, _)| {
                *finished > run.asked && (!run.interactive || *was_interactive || !*held)
            })
            .map(|(_, _, _, resolved)| resolved.clone());
        if let Some(resolved) = shared {
            return resolved;
        }
        let (resolved, held) = match source {
            LiveSourceId::Github => {
                if !self.github_uses_token(net, state) && self.has_session_runner() {
                    return Ok(HashMap::new());
                }
                let mut github = self.github.lock();
                let res = github.resolve_gone_for_gen(
                    sources::GithubFetch {
                        auth: &self.github_auth,
                        net,
                        state,
                        interactive: run.interactive,
                        now: now_ms(),
                    },
                    items,
                    run.github_gen,
                );
                let held = github.was_held();
                let paused = github.paused_until(now_ms()).unwrap_or(0);
                drop(github);
                let auth = self.github_auth.lock();
                if auth.generation() == run.github_gen {
                    self.github_paused_until.store(paused, Ordering::Release);
                }
                (res, held)
            }
            LiveSourceId::Bitbucket => (sources::resolve_bitbucket(net, state, items), false),
            _ => (Ok(HashMap::new()), false),
        };
        if (source != LiveSourceId::Github
            || self.github_generation.load(Ordering::Acquire) == run.github_gen)
            && self.source_gen(source) == run.source_gen
        {
            let mut shared = self.shared_resolves.lock();
            let finished = self.fetch_clock.fetch_add(1, Ordering::AcqRel) + 1;
            shared.insert(key, (finished, run.interactive, held, resolved.clone()));
        }
        resolved
    }

    pub fn refresh_folder(&self, folder_id: &str, interactive: bool) {
        let asked = self.fetch_clock.load(Ordering::Acquire);
        self.refresh_folder_asked(folder_id, interactive, asked);
    }

    fn refresh_folder_asked(&self, folder_id: &str, interactive: bool, asked: u64) {
        let _counting = crate::counted::carried().enter();
        if !self.inflight.lock().insert(folder_id.to_owned()) {
            return;
        }
        self.run(folder_id, interactive, asked);
        self.inflight.lock().remove(folder_id);
    }

    fn forget_shared_fetches(&self) {
        if self.inflight.lock().is_empty() {
            self.shared_fetches.lock().clear();
            self.shared_resolves.lock().clear();
        }
    }

    fn refresh_folders(&self, folders: Vec<String>, interactive: bool) {
        let asked = self.fetch_clock.load(Ordering::Acquire);
        for folder in folders {
            self.refresh_folder_asked(&folder, interactive, asked);
        }
    }

    fn run(&self, folder_id: &str, interactive: bool, asked: u64) {
        let (before, folder, source_gens, github_gen) = {
            let guard = self.state.lock();
            let Some(folder) = guard.folders.get(folder_id).cloned() else {
                return;
            };
            let source_gens: Vec<(LiveSourceId, u64)> = folder
                .sources
                .iter()
                .map(|src| (*src, self.source_gen(*src)))
                .collect();
            let github_gen = self.github_generation.load(Ordering::Acquire);
            (Arc::clone(&guard), folder, source_gens, github_gen)
        };
        let Some(transport) = self.transport.as_deref() else {
            return;
        };
        let net = Net {
            transport,
            endpoints: &self.endpoints,
            secrets: &self.secrets,
        };
        let had_fetch = before
            .status
            .get(folder_id)
            .and_then(|s| s.last_fetch)
            .is_some();
        self.update(false, |s| {
            s.set_status(folder_id, |st| {
                st.state = if had_fetch {
                    FolderState::Updating
                } else {
                    FolderState::Initializing
                }
            })
        });
        let has_github = folder.sources.contains(&LiveSourceId::Github);
        let use_github_session = has_github
            && !before.github_session_off
            && !self.github_uses_token(&net, &before)
            && self.has_session_runner();
        let mut fetched: Vec<LiveItem> = Vec::new();
        let mut failed: Vec<(LiveSourceId, LiveError)> = Vec::new();
        for (source, source_gen) in &source_gens {
            let fetch_run = FetchRun {
                interactive,
                asked,
                github_gen,
                source_gen: *source_gen,
            };
            match self.fetch_source(
                &net,
                &before,
                *source,
                &folder,
                fetch_run,
                use_github_session,
            ) {
                Ok(items) => fetched.extend(items),
                Err(error) => failed.push((*source, error)),
            }
        }
        let landed = self.snapshot();
        let Some(current) = landed.folders.get(folder_id) else {
            return;
        };
        if has_github && self.github_generation.load(Ordering::Acquire) != github_gen {
            self.update(false, |s| {
                s.set_status(folder_id, |st| st.state = FolderState::Idle)
            });
            if folder.sources.iter().any(|s| *s != LiveSourceId::Github)
                || landed.accounts.contains_key(&LiveSourceId::Github)
                || self.has_session_runner()
            {
                self.ask_refresh(folder_id.to_owned(), interactive);
            }
            return;
        }
        if current.sources != folder.sources || current.filters != folder.filters {
            self.update(false, |s| {
                s.set_status(folder_id, |st| st.state = FolderState::Idle)
            });
            self.ask_refresh(folder_id.to_owned(), interactive);
            return;
        }
        let from_failed = |it: &LiveItem| failed.iter().any(|(s, _)| *s == it.source);
        let listed_by_filters = |it: &LiveItem| match it.section {
            Some(
                ardia_state::live::PullRequestSection::Review
                | ardia_state::live::PullRequestSection::Team,
            ) => folder.filters.review_requests,
            _ => folder.filters.authored,
        };
        let shown = current.shown();
        let ids: HashSet<&str> = fetched.iter().map(|it| it.id.as_str()).collect();
        let animating: HashSet<String> = landed
            .completing
            .get(folder_id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let missing: Vec<LiveItem> = landed
            .items
            .get(folder_id)
            .into_iter()
            .flatten()
            .chain(landed.hidden.get(folder_id).into_iter().flatten())
            .filter(|it| {
                !ids.contains(it.id.as_str())
                    && !animating.contains(&it.id)
                    && folder.sources.contains(&it.source)
                    && !from_failed(it)
                    && listed_by_filters(it)
                    && shown(it)
            })
            .cloned()
            .collect();
        let mut gone = HashMap::new();
        let mut unresolved = HashSet::new();
        let mut resolve_failed: Vec<(LiveSourceId, LiveError)> = Vec::new();
        let mut seen = HashSet::new();
        for source in missing.iter().map(|it| it.source) {
            if seen.insert(source) {
                let of_source: Vec<LiveItem> = missing
                    .iter()
                    .filter(|it| it.source == source)
                    .cloned()
                    .collect();
                let run = FetchRun {
                    interactive,
                    asked,
                    github_gen,
                    source_gen: source_gens
                        .iter()
                        .find(|(s, _)| *s == source)
                        .map_or(0, |(_, g)| *g),
                };
                match self.resolve_gone(&net, &landed, source, &of_source, run) {
                    Ok(found) => gone.extend(found),
                    Err(error) => {
                        unresolved.extend(of_source.into_iter().map(|it| it.id));
                        resolve_failed.push((source, error));
                    }
                }
            }
        }
        let fetched_ids: HashSet<String> = fetched.iter().map(|it| it.id.clone()).collect();
        let warning = if failed.is_empty() {
            folder
                .sources
                .contains(&LiveSourceId::Github)
                .then(|| self.github.lock().warning())
                .flatten()
                .map(|w| (LiveSourceId::Github, w))
        } else {
            None
        };
        let leaving = {
            let auth = has_github.then(|| self.github_auth.lock());
            if auth
                .as_ref()
                .is_some_and(|guard| guard.generation() != github_gen)
            {
                drop(auth);
                self.update(false, |s| {
                    s.set_status(folder_id, |st| st.state = FolderState::Idle)
                });
                if folder.sources.iter().any(|s| *s != LiveSourceId::Github)
                    || self.snapshot().accounts.contains_key(&LiveSourceId::Github)
                    || self.has_session_runner()
                {
                    self.ask_refresh(folder_id.to_owned(), interactive);
                }
                return;
            }
            let mut guard = self.state.lock();
            let accounts_changed = source_gens.iter().any(|(src, expected_gen)| {
                self.source_gen(*src) != *expected_gen
                    || guard.accounts.get(src) != before.accounts.get(src)
            });
            let folder_changed = guard
                .folders
                .get(folder_id)
                .is_none_or(|f| f.sources != folder.sources || f.filters != folder.filters);
            if accounts_changed || folder_changed {
                let exists = guard.folders.contains_key(folder_id);
                let any_connected = folder.sources.iter().any(|src| {
                    guard.accounts.contains_key(src)
                        || (*src == LiveSourceId::Github && self.has_session_runner())
                });
                if exists {
                    let s = Arc::make_mut(&mut guard);
                    s.set_status(folder_id, |st| st.state = FolderState::Idle);
                }
                drop(guard);
                drop(auth);
                self.changed(false);
                if exists && any_connected {
                    self.ask_refresh(folder_id.to_owned(), interactive);
                }
                return;
            }
            let s = Arc::make_mut(&mut guard);
            s.hide_new_repos(folder_id, &fetched);
            let shown = s.folders.get(folder_id).map(LiveFolder::shown);
            if let Some(shown) = shown.as_ref() {
                let unshown: HashSet<&str> = missing
                    .iter()
                    .filter(|it| !shown(it))
                    .map(|it| it.id.as_str())
                    .collect();
                gone.retain(|id, _| !unshown.contains(id.as_str()));
            }
            let prev = s.items.get(folder_id).cloned().unwrap_or_default();
            let animating: HashSet<String> = s
                .completing
                .get(folder_id)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let mut next: Vec<LiveItem> = fetched
                .iter()
                .filter(|it| shown.as_ref().is_none_or(|shown| shown(it)))
                .cloned()
                .collect();
            next.extend(
                prev.iter()
                    .filter(|it| {
                        (from_failed(it) || unresolved.contains(&it.id))
                            && !animating.contains(&it.id)
                    })
                    .cloned(),
            );
            let had_failure = !failed.is_empty() || !resolve_failed.is_empty();
            let leaving = if let Some((source, error)) = failed.first()
                && failed.len() == folder.sources.len()
                && prev.is_empty()
                && !had_fetch
            {
                s.set_status(folder_id, |st| {
                    st.state = FolderState::Error;
                    st.error = Some(FolderError {
                        kind: error.kind,
                        message: error.message.clone(),
                        source: *source,
                    });
                });
                Vec::new()
            } else {
                order_items(&mut next);
                let succeeded: HashSet<LiveSourceId> = folder
                    .sources
                    .iter()
                    .copied()
                    .filter(|id| !failed.iter().any(|(s, _)| s == id))
                    .collect();
                let leaving = s.apply_fetch(
                    folder_id,
                    next,
                    &gone,
                    now_ms(),
                    &HashSet::new(),
                    &succeeded,
                );
                if let Some((source, error)) = failed
                    .first()
                    .or(resolve_failed.first())
                    .cloned()
                    .or(warning)
                {
                    s.set_status(folder_id, |st| {
                        st.state = FolderState::Error;
                        st.error = Some(FolderError {
                            kind: error.kind,
                            message: error.message,
                            source,
                        });
                        if had_failure {
                            st.last_fetch = before.status.get(folder_id).and_then(|s| s.last_fetch);
                        }
                    });
                }
                leaving
            };
            {
                let mut next_auto = self.next_auto_at.lock();
                if !had_failure {
                    next_auto.remove(folder_id);
                } else {
                    let now = now_ms();
                    let normal = now.saturating_add(folder.kind.interval_ms());
                    let until = folder
                        .sources
                        .iter()
                        .map(|&src| {
                            let f = failed.iter().find(|(s, _)| *s == src).map(|(_, e)| e.kind);
                            let r = resolve_failed
                                .iter()
                                .find(|(s, _)| *s == src)
                                .map(|(_, e)| e.kind);
                            if f == Some(LiveErrorKind::RateLimited)
                                || r == Some(LiveErrorKind::RateLimited)
                            {
                                self.paused_until(src)
                                    .filter(|&t| t > now)
                                    .unwrap_or(normal)
                            } else if matches!(
                                f,
                                Some(LiveErrorKind::SignedOut | LiveErrorKind::NotConfigured)
                            ) && !(src == LiveSourceId::Github && use_github_session)
                            {
                                i64::MAX
                            } else {
                                normal
                            }
                        })
                        .min()
                        .unwrap_or(normal);
                    next_auto.insert(folder_id.to_owned(), until);
                }
            }
            drop(guard);
            drop(auth);
            self.changed(true);
            leaving
        };
        let folder = folder_id.to_owned();
        let finish_github_gen = has_github.then_some(github_gen);
        self.on_main(Box::new(move |hub: &LiveHub| {
            hub.mark_completed_tabs_for(&folder, &gone, &fetched_ids, finish_github_gen);
            hub.sync_tabs();
        }));
        if !leaving.is_empty() {
            self.schedule(
                now_ms() + ardia_state::live::COMPLETION_MS,
                Timer::Finish {
                    folder: folder_id.to_owned(),
                    ids: leaving,
                    github_gen: finish_github_gen,
                },
            );
        }
    }

    fn open_item(&self, window: &WindowId, folder: &str, item_id: &str, background: bool) {
        let Some(store) = &self.store else {
            return;
        };
        let live = self.snapshot();
        let Some(item) = live.folder_item(folder, item_id).cloned() else {
            return;
        };
        self.update(true, |s| {
            s.mark_read(folder, Some(&[item_id.to_owned()]));
        });
        let state = store.snapshot();
        let existing = state
            .view_tabs(window.as_str(), None)
            .into_iter()
            .find(|t| {
                t.live_item
                    .as_ref()
                    .is_some_and(|l| l.item_id == item_id && l.folder_id == folder)
            });
        if let Some(tab) = existing {
            let id = tab.id.clone();
            if tab.pinned_url.as_deref() != Some(item.url.as_str()) {
                let _ = store.dispatch(Action::SetTabLiveItem {
                    tab: id.clone(),
                    live_item: tab.live_item.clone(),
                    home: Some(Some(item.url)),
                });
            }
            if !background {
                let _ = store.dispatch(Action::ActivateTab { tab: id });
            }
            return;
        }
        let Ok(outcome) = store.dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(item.url.clone()),
                background,
                ..NewTab::default()
            },
        }) else {
            return;
        };
        let completed = live
            .completed
            .get(folder)
            .is_some_and(|c| c.iter().any(|c| c.item.id == item_id && c.state.ended()));
        if let Some(tab) = outcome.tab {
            let _ = store.dispatch(Action::SetTabLiveItem {
                tab,
                live_item: Some(TabLiveItem {
                    folder_id: folder.to_owned(),
                    item_id: item_id.to_owned(),
                    completed,
                }),
                home: Some(Some(item.url)),
            });
        }
    }

    fn close_folder_tabs(&self, folder: &str) {
        let Some(store) = &self.store else {
            return;
        };
        let tabs: Vec<TabId> = store
            .snapshot()
            .tabs
            .values()
            .filter(|t| t.live_item.as_ref().is_some_and(|l| l.folder_id == folder))
            .map(|t| t.id.clone())
            .collect();
        if !tabs.is_empty() {
            let _ = store.dispatch(Action::CloseTabs {
                tabs,
                last_closes_window: false,
            });
        }
    }

    fn github_snapshot(&self, expected_gen: Option<u64>) -> (Arc<LiveState>, bool) {
        let guard = self.state.lock();
        let gh_stale =
            expected_gen.is_some_and(|g| self.github_generation.load(Ordering::Acquire) != g);
        (Arc::clone(&guard), gh_stale)
    }

    fn mark_completed_tabs_for(
        &self,
        folder: &str,
        gone: &HashMap<String, CompletionState>,
        listed: &HashSet<String>,
        expected_gen: Option<u64>,
    ) {
        let Some(store) = &self.store else {
            return;
        };
        let _ui = expected_gen.map(|_| self.github_ui.lock());
        let (live, gh_stale) = self.github_snapshot(expected_gen);
        let allow_item = |id: &str| !gh_stale || !id.starts_with("github:");
        let hidden: HashSet<String> = live
            .hidden
            .get(folder)
            .map(|h| h.iter().map(|it| it.id.clone()).collect())
            .unwrap_or_default();
        let state = store.snapshot();
        for tab in state.tabs.values() {
            let Some(r) = tab.live_item.as_ref().filter(|l| l.folder_id == folder) else {
                continue;
            };
            if !allow_item(&r.item_id) {
                continue;
            }
            let ended = gone.get(&r.item_id).is_some_and(|g| g.ended());
            let next = if ended && !hidden.contains(&r.item_id) && !r.completed {
                Some(true)
            } else if r.completed && listed.contains(&r.item_id) {
                Some(false)
            } else {
                None
            };
            if let Some(completed) = next {
                let _ = store.dispatch(Action::SetTabLiveItem {
                    tab: tab.id.clone(),
                    live_item: Some(TabLiveItem {
                        completed,
                        ..r.clone()
                    }),
                    home: None,
                });
            }
        }
        self.close_completed_tabs_with(&live, Some(folder), allow_item);
    }

    fn close_completed_tabs_with(
        &self,
        live: &LiveState,
        only_folder: Option<&str>,
        allow_item: impl Fn(&str) -> bool,
    ) {
        let Some(store) = &self.store else {
            return;
        };
        let state = store.snapshot();
        let shown: HashSet<TabId> = state
            .windows
            .values()
            .filter_map(|w| state.active_tab(w.id.as_str()).map(|t| t.id.clone()))
            .collect();
        let tabs: Vec<TabId> = state
            .tabs
            .values()
            .filter(|t| {
                let Some(r) = &t.live_item else {
                    return false;
                };
                only_folder.is_none_or(|f| r.folder_id == f)
                    && allow_item(&r.item_id)
                    && (!r.item_id.starts_with("github:")
                        || live.accounts.contains_key(&LiveSourceId::Github))
                    && r.completed
                    && live
                        .folders
                        .get(&r.folder_id)
                        .is_some_and(|f| !f.show_completed)
                    && !shown.contains(&t.id)
                    && t.pin.is_none()
                    && !t.live.audible
                    && !live
                        .items
                        .get(&r.folder_id)
                        .is_some_and(|i| i.iter().any(|it| it.id == r.item_id))
            })
            .map(|t| t.id.clone())
            .collect();
        if !tabs.is_empty() {
            ardia_telemetry::counts::add("live_completed_tabs_closed", tabs.len() as u64);
            let _ = store.dispatch(Action::CloseTabs {
                tabs,
                last_closes_window: false,
            });
        }
    }

    pub fn sync_tabs(&self) {
        let Some(store) = &self.store else {
            return;
        };
        let live = self.snapshot();
        let state = store.snapshot();
        for tab in state.tabs.values() {
            let Some(r) = &tab.live_item else {
                continue;
            };
            if !live.folders.contains_key(&r.folder_id) {
                let _ = store.dispatch(Action::SetTabLiveItem {
                    tab: tab.id.clone(),
                    live_item: None,
                    home: None,
                });
                continue;
            }
            if tab.pin.is_some() || !live.items.contains_key(&r.folder_id) {
                continue;
            }
            let home = live
                .folder_item(&r.folder_id, &r.item_id)
                .map(|i| i.url.clone());
            if home != tab.pinned_url {
                let _ = store.dispatch(Action::SetTabLiveItem {
                    tab: tab.id.clone(),
                    live_item: Some(r.clone()),
                    home: Some(home),
                });
            }
        }
        let profiles: HashSet<String> = state
            .profiles
            .keys()
            .map(|p| p.as_str().to_owned())
            .collect();
        let orphaned: Vec<String> = live
            .folders
            .values()
            .filter(|f| !profiles.contains(&f.profile_id))
            .map(|f| f.id.clone())
            .collect();
        if !orphaned.is_empty() && !profiles.is_empty() {
            self.update(true, |s| {
                for id in &orphaned {
                    s.remove_folder(id);
                }
            });
        }
    }

    fn take_due(&self, now: i64) -> (Vec<crate::counted::Counted<Timer>>, Option<i64>) {
        let mut timers = self.timers.lock();
        let (due, later): (Vec<_>, Vec<_>) = timers.drain(..).partition(|(at, _)| *at <= now);
        *timers = later;
        let next = timers.iter().map(|(at, _)| *at).min();
        (due.into_iter().map(|(_, t)| t).collect(), next)
    }

    fn due_folders(&self, max_age: Option<i64>) -> Vec<String> {
        let now = now_ms();
        let live = self.snapshot();
        let next_auto = self.next_auto_at.lock();
        live.folder_order
            .iter()
            .filter(|id| {
                if let Some(&retry_at) = next_auto.get(id.as_str()) {
                    return now >= retry_at;
                }
                let age = max_age.unwrap_or_else(|| {
                    live.folders
                        .get(*id)
                        .map_or(i64::MAX, |f| f.kind.interval_ms())
                });
                live.due(id, age, now)
            })
            .cloned()
            .collect()
    }
}

fn radix36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

fn worker(hub: std::sync::Weak<LiveHub>, jobs: Receiver<crate::counted::Counted<Job>>) {
    let mut next_tick = now_ms() + TICK.as_millis() as i64;
    loop {
        let Some(live) = hub.upgrade() else {
            return;
        };
        let now = now_ms();
        let (due, next_timer) = live.take_due(now);
        for timer in due {
            timer.run(|timer| match timer {
                Timer::Finish {
                    folder,
                    ids,
                    github_gen,
                } => {
                    let updated = {
                        let _auth = github_gen.map(|_| live.github_auth.lock());
                        let gh_stale = github_gen
                            .is_some_and(|g| live.github_generation.load(Ordering::Acquire) != g);
                        let active_ids: Vec<String> = if gh_stale {
                            ids.into_iter()
                                .filter(|id| !id.starts_with("github:"))
                                .collect()
                        } else {
                            ids
                        };
                        if active_ids.is_empty() {
                            false
                        } else {
                            let mut guard = live.state.lock();
                            Arc::make_mut(&mut guard).finish_completing(&folder, &active_ids);
                            true
                        }
                    };
                    if updated {
                        live.changed(true);
                        live.on_main(Box::new(move |hub: &LiveHub| {
                            let _ui = github_gen.map(|_| hub.github_ui.lock());
                            let (live, gh_stale) = hub.github_snapshot(github_gen);
                            hub.close_completed_tabs_with(&live, Some(&folder), |id| {
                                !gh_stale || !id.starts_with("github:")
                            });
                        }));
                    }
                }
                Timer::Save => {
                    live.save_now();
                }
                Timer::Startup => {
                    let now = now_ms();
                    let snapshot = live.snapshot();
                    let next_auto = live.next_auto_at.lock();
                    let folders: Vec<String> = snapshot
                        .folder_order
                        .iter()
                        .filter(|id| next_auto.get(id.as_str()).is_none_or(|&t| now >= t))
                        .cloned()
                        .collect();
                    drop(next_auto);
                    live.refresh_folders(folders, false);
                }
            });
        }
        let has_folders = !live.snapshot().folder_order.is_empty();
        if has_folders && now >= next_tick {
            next_tick = now + TICK.as_millis() as i64;
            let token = crate::counted::current_period();
            ardia_telemetry::counts::counting_under(token, || {
                live.refresh_folders(live.due_folders(None), false);
            });
        }
        let idle = !has_folders && next_timer.is_none();
        if idle {
            live.forget_shared_fetches();
        }
        drop(live);
        let received = if idle {
            match jobs.recv() {
                Ok(job) => Ok(job),
                Err(_) => return,
            }
        } else {
            let wait_until = match (has_folders, next_timer) {
                (true, Some(timer)) => timer.min(next_tick),
                (true, None) => next_tick,
                (false, Some(timer)) => timer,
                (false, None) => unreachable!(),
            };
            let wait = Duration::from_millis(
                (wait_until - now_ms()).clamp(1, TICK.as_millis() as i64) as u64,
            );
            jobs.recv_timeout(wait)
        };
        match received {
            Ok(job) => job.run(|job| match job {
                Job::Refresh {
                    folder,
                    interactive,
                    asked,
                } => {
                    if let Some(live) = hub.upgrade() {
                        live.refresh_folder_asked(&folder, interactive, asked);
                    }
                }
                Job::CheckSession { profile } => {
                    if let Some(live) = hub.upgrade() {
                        live.check_github_session(&profile);
                    }
                }
                Job::Focus => {
                    if let Some(live) = hub.upgrade() {
                        live.refresh_folders(
                            live.due_folders(Some(ardia_state::live::STALE_ON_FOCUS_MS)),
                            false,
                        );
                    }
                }
                Job::Wake => {}
            }),
            Err(RecvTimeoutError::Timeout) => {
                if let Some(live) = hub.upgrade() {
                    live.forget_shared_fetches();
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

static HUB: OnceLock<Arc<LiveHub>> = OnceLock::new();

pub fn hub() -> Option<&'static Arc<LiveHub>> {
    HUB.get()
}

pub fn install(hub: Arc<LiveHub>) -> &'static Arc<LiveHub> {
    HUB.get_or_init(|| hub)
}

#[cfg(test)]
mod tests;

impl crate::coordinator::AppCoordinator {
    pub fn start_live(&self) -> &'static Arc<LiveHub> {
        if let Some(hub) = hub() {
            return hub;
        }
        let created = LiveHub::new(
            self.data_dir(),
            SecretStore::for_instance(self.config.data_dir.as_deref(), self.config.scratch),
            crate::net::shared_when_first_used(),
            Endpoints::from_env(),
            Some(Arc::clone(&self.store)),
        );
        created.set_session_runner(CoordinatorSessionRunner::new(self.weak()));
        let weak = self.weak();
        created.set_main_runner(Arc::new(move |work: MainWork| {
            if let Some(coordinator) = weak.upgrade() {
                coordinator.post(move |_| {
                    if let Some(hub) = hub() {
                        work(hub);
                    }
                });
            }
        }));
        let signal = self.weak();
        created.subscribe(Arc::new(move || {
            if let Some(coordinator) = signal.upgrade() {
                coordinator
                    .signal
                    .emit(ardia_ui::host_data::HostTopics::PEOPLE);
            }
        }));
        let hub = install(created);
        hub.start();
        self.start_calendar(Arc::clone(hub));
        self.start_report();
        hub
    }
}
