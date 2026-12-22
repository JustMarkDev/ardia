mod after_events;
pub(crate) mod deferred;

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value, json};

use crate::choice::{Saved, Shown, WatchCheck, WatchEnd, no_watch, opt_out};
use crate::consent::{self, Consent};
use crate::context::AppInfo;
use crate::ids::{now_ms, utc_day, uuidv4, uuidv7};
use crate::local::{LocalReading, LocalStore};
use crate::sanitize::clean_properties;
use crate::store;
use crate::wire::{
    self, EVENTS_SCOPE, LOGS_SCOPE, Level, LogRecord, Outcome, QueuedEvent, event_record,
    log_record, logs_request,
};

pub const LOGS_URL: &str = "https://ardia.dev/otel/v1/logs";
pub const INGEST_KEY_HEADER: &str = "X-Ardia-Key";
pub const APP_INGEST_KEY: &str = "ak_app_41b5d0762fd8ade6949ac2ac";
pub const MAX_BODY_BYTES: usize = 500_000;
pub const QUEUE_DOC: &str = "telemetry-queue.json";
pub const QUEUE_VERSION: u64 = 1;
pub const MAX_EVENTS: usize = 1000;
pub const MAX_LOGS: usize = 200;
pub const BATCH_SIZE: usize = 100;
pub const FLUSH_DELAY: Duration = Duration::from_secs(30);
pub const URGENT_FLUSH_DELAY: Duration = Duration::from_secs(3);
const URGENT_LOCAL_DELAY: Duration = Duration::from_millis(150);
pub const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);
const FIRST_BACKOFF: Duration = Duration::from_secs(30);
const PERSIST_DELAY: Duration = Duration::from_secs(2);
const CHANNEL_CAPACITY: usize = 4096;
const QUIT_SAVE_DEADLINE: Duration = Duration::from_secs(1);
const LONGEST_STOP: Duration = Duration::from_secs(60);
pub const LOCAL_KEEP_DAYS: i64 = 7;
pub use crate::local::COUNT_EVENTS;

pub trait Poster: Send + Sync {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &[u8]) -> u16;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostKind {
    Events,
    Logs,
    Daily,
}

#[derive(Clone, Debug, Default)]
pub struct CaptureOptions {
    pub urgent: bool,
    pub persist: bool,
    pub at: Option<i64>,
    pub uuid: Option<String>,
    pub raw: Option<Map<String, Value>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharingSource {
    Settings,
    Onboarding,
    Ask,
    Watch,
    WatchEnded,
}

impl SharingSource {
    pub fn as_str(self) -> &'static str {
        match self {
            SharingSource::Settings => "settings",
            SharingSource::Onboarding => "onboarding",
            SharingSource::Ask => "ask",
            SharingSource::Watch => "watch",
            SharingSource::WatchEnded => "watch_ended",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AskPlacement {
    pub shown_tabs: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviousSession {
    Clean,
    Unclean,
    None,
}

impl PreviousSession {
    pub fn as_str(self) -> &'static str {
        match self {
            PreviousSession::Clean => "clean",
            PreviousSession::Unclean => "unclean",
            PreviousSession::None => "none",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientSession {
    pub previous: PreviousSession,
    pub updated_from: Option<String>,
    pub last_launch_at: Option<i64>,
    pub last_quit_at: Option<i64>,
    pub first_of_version: bool,
    pub cold_nth: Option<i64>,
    pub version_since: Option<i64>,
}

pub struct Config {
    pub data_dir: PathBuf,
    pub info: AppInfo,
    pub url: Option<String>,
    pub poster: Option<Arc<dyn Poster>>,
    pub continuing: bool,
    pub launch_props: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendRule {
    pub url: String,
    pub events: bool,
    pub daily: bool,
}

impl SendRule {
    pub fn new(info: &AppInfo, url_override: Option<&str>) -> SendRule {
        let url_override = url_override.filter(|url| !url.is_empty());
        let shipped = !info.dev && !info.isolated;
        SendRule {
            url: url_override.unwrap_or(LOGS_URL).to_owned(),
            events: url_override.is_some() || shipped,
            daily: url_override.is_some() || shipped,
        }
    }

    pub fn allows(&self, kind: PostKind) -> bool {
        match kind {
            PostKind::Daily => self.daily,
            PostKind::Events | PostKind::Logs => self.events,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PostStats {
    epoch: String,
    bytes: u64,
    requests: u64,
    failed: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevState {
    pub queued_events: usize,
    pub queued_logs: usize,
    pub dropped_while_off: u64,
    pub dropped_full: u64,
    pub requests: u64,
    pub dry_runs: u64,
}

type Hook = Arc<dyn Fn() + Send + Sync>;
type ReadingHook = Arc<dyn Fn(LocalReading, u64, Option<Consent>) + Send + Sync>;

#[derive(Clone)]
enum TimerHook {
    Plain(Hook),
    WithLocalReading(ReadingHook),
    Rescheduling(Arc<dyn Fn() -> Option<Duration> + Send + Sync>),
}

pub const WATCH_DAYS: i64 = 14;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const WATCH_CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
const WATCH_CHECK_FLOOR: Duration = Duration::from_secs(1);
const SKIPPED_POST: u16 = 0;

thread_local! {
    static ON_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

enum Msg {
    Event {
        record: QueuedEvent,
        epoch: String,
        persist: bool,
        urgent: bool,
        dedupe: bool,
    },
    Log {
        record: LogRecord,
        epoch: String,
    },
    Local {
        day: String,
        line: String,
    },
    SaveChoice,
    PeriodChanged,
    Flush(Option<SyncSender<()>>),
    Posted {
        generation: u64,
        status: u16,
    },
    Persist {
        ack: Option<SyncSender<bool>>,
    },
    WorkAdded,
    State(SyncSender<DevState>),
    LocalReading(SyncSender<(LocalReading, u64)>),
    ClearLocal(SyncSender<()>),
    Shutdown(SyncSender<bool>),
}

pub struct Client {
    dir: PathBuf,
    info: RwLock<AppInfo>,
    saved: Mutex<Saved>,
    revision: AtomicU64,
    published: Mutex<u64>,
    written: Mutex<u64>,
    watch_steady: Mutex<Option<Instant>>,
    session: Mutex<String>,
    history: RwLock<deferred::History>,
    upcoming_id: Mutex<Option<String>>,
    tx: SyncSender<Msg>,
    added: Mutex<Added>,
    send: SendRule,
    poster: Option<Arc<dyn Poster>>,
    continuing: bool,
    dropped_while_off: AtomicU64,
    dropped_full: AtomicU64,
    ending: AtomicBool,
    gate: crate::gate::WriteGate,
    pub(crate) layout_note_lock: Mutex<()>,
    requests: AtomicU64,
    dry_runs: AtomicU64,
    post_stats: Mutex<Option<PostStats>>,
    session_start: Mutex<Option<ClientSession>>,
    scope: crate::scope::Carried,
}

type WatchListener = Arc<dyn Fn() + Send + Sync>;
static WATCH_LISTENERS: Mutex<Vec<WatchListener>> = Mutex::new(Vec::new());

pub fn on_watch_change(listener: impl Fn() + Send + Sync + 'static) {
    WATCH_LISTENERS.lock().push(Arc::new(listener));
}

fn notify_watch_change() {
    let listeners: Vec<WatchListener> = WATCH_LISTENERS.lock().clone();
    for listener in listeners {
        listener();
    }
}

pub fn client() -> Option<Arc<Client>> {
    crate::scope::here(|scope| scope.client.read().clone())
}

fn set_current(client: Option<Arc<Client>>) -> Option<Arc<Client>> {
    crate::scope::here(|scope| std::mem::replace(&mut *scope.client.write(), client))
}

pub fn start(config: Config) -> (Arc<Client>, ClientSession) {
    if let Some(old) = set_current(None) {
        old.shutdown();
    }
    let (client, rx) = build(config);
    let ended = client.end_lapsed_watch(now_ms());
    client.publish_initial();
    let (jobs, job_rx) = mpsc::channel::<Job>();
    {
        let client = client.clone();
        let results = client.tx.clone();
        let scope = client.scope.clone();
        scope.start_utility("ardia-telemetry-upload", move || {
            upload_loop(client, job_rx, results)
        });
    }
    let worker = Worker::new(client.clone(), jobs);
    let scope = client.scope.clone();
    scope.start_utility("ardia-telemetry", move || worker.run(rx));
    set_current(Some(client.clone()));
    if let Some((reason, turned_sharing_on)) = ended {
        client.capture_watch_ended(reason, turned_sharing_on, None);
        if turned_sharing_on {
            client.capture_turned_off_by_watch();
        }
    }
    let session = client.begin_session(client.continuing);
    *client.session_start.lock() = Some(session.clone());
    schedule_watch_check(&client);
    (client, session)
}

fn build(config: Config) -> (Arc<Client>, Receiver<Msg>) {
    let (tx, rx) = mpsc::sync_channel(CHANNEL_CAPACITY);
    let saved = Saved::read(&config.data_dir);
    let send = SendRule::new(&config.info, config.url.as_deref());
    let client = Arc::new(Client {
        dir: config.data_dir.clone(),
        info: RwLock::new(config.info),
        saved: Mutex::new(saved),
        revision: AtomicU64::new(0),
        published: Mutex::new(0),
        written: Mutex::new(0),
        watch_steady: Mutex::new(None),
        session: Mutex::new(String::new()),
        history: RwLock::default(),
        upcoming_id: Mutex::new(None),
        tx,
        added: Mutex::default(),
        send,
        poster: config.poster,
        continuing: config.continuing,
        dropped_while_off: AtomicU64::new(0),
        dropped_full: AtomicU64::new(0),
        ending: AtomicBool::new(false),
        gate: crate::gate::WriteGate::default(),
        layout_note_lock: Mutex::new(()),
        requests: AtomicU64::new(0),
        dry_runs: AtomicU64::new(0),
        post_stats: Mutex::new(None),
        session_start: Mutex::new(None),
        scope: crate::scope::Carried::here(),
    });
    (client, rx)
}

pub fn stop() {
    if let Some(client) = set_current(None) {
        client.shutdown();
    }
}

pub fn stop_within(wait: Duration) -> bool {
    set_current(None).is_none_or(|client| client.shutdown_within(wait))
}

struct Job {
    generation: u64,
    epoch: String,
    kind: PostKind,
    body: String,
}

fn upload_loop(client: Arc<Client>, jobs: Receiver<Job>, results: SyncSender<Msg>) {
    while let Ok(job) = jobs.recv() {
        let status = dispatch(&client, &job);
        if results
            .send(Msg::Posted {
                generation: job.generation,
                status,
            })
            .is_err()
        {
            break;
        }
    }
}

fn dispatch(client: &Client, job: &Job) -> u16 {
    if client.temporary_sharing_lapsed(now_ms()) {
        client.check_watch(now_ms());
        return SKIPPED_POST;
    }
    if !consent::still_valid(Consent::from_epoch(&job.epoch).as_ref()) {
        return SKIPPED_POST;
    }
    client.post_in(job.kind, job.body.as_bytes(), &job.epoch)
}

fn schedule_watch_check(client: &Arc<Client>) {
    let Some(delay) = client.watch_check_delay(now_ms()) else {
        return;
    };
    let watched = Arc::downgrade(client);
    client.add_timer(
        delay,
        None,
        TimerHook::Rescheduling(Arc::new(move || {
            let client = watched.upgrade()?;
            client.check_watch(now_ms());
            client.watch_check_delay(now_ms())
        })),
    );
}

impl Client {
    fn publish_initial(&self) {
        let changed = {
            let mut published = self.published.lock();
            let (revision, sharing, epoch) = {
                let saved = self.saved.lock();
                (
                    self.revision.load(Ordering::SeqCst),
                    saved.sharing(),
                    saved.epoch(),
                )
            };
            *published = revision;
            if !self.deliver(Msg::SaveChoice) && !self.ending.load(Ordering::Acquire) {
                self.write_saved();
            }
            self.scope
                .with(|scope| consent::publish_period_in(scope, sharing, epoch.as_deref()))
        };
        if changed {
            consent::notify_period_change();
        }
    }

    fn end_lapsed_watch(&self, now: i64) -> Option<(WatchEnd, bool)> {
        let verdict = self.saved.lock().check_watch(now, None);
        *self.watch_steady.lock() = Some(Instant::now());
        match verdict {
            WatchCheck::Ended(reason) => Some((reason, self.finish_watch(now))),
            WatchCheck::Running { counted_ms, .. } => {
                self.save(Map::from_iter([
                    ("watchCountedMs".to_owned(), json!(counted_ms)),
                    ("watchCheckedAt".to_owned(), json!(now)),
                ]));
                None
            }
            WatchCheck::Idle => None,
        }
    }

    fn finish_watch(&self, now: i64) -> bool {
        let (patch, turned_sharing_on) = {
            let saved = self.saved.lock();
            if saved.number("sharingUntil").is_some() {
                let mut patch = opt_out(&saved, now);
                patch.insert("watchEndedNotice".into(), json!(saved.text("watchReport")));
                (patch, true)
            } else {
                (no_watch(None), false)
            }
        };
        self.save(patch);
        turned_sharing_on
    }

    fn capture_watch_ended(
        &self,
        reason: WatchEnd,
        turned_sharing_on: bool,
        consent: Option<&Consent>,
    ) {
        let props = Map::from_iter([
            ("reason".to_owned(), json!(reason.as_str())),
            ("turned_sharing_on".to_owned(), json!(turned_sharing_on)),
        ]);
        self.capture("watch_ended", &props, consent, CaptureOptions::default());
    }

    fn capture_turned_off_by_watch(&self) {
        let props = Map::from_iter([(
            "source".to_owned(),
            json!(SharingSource::WatchEnded.as_str()),
        )]);
        self.capture(
            "sharing_turned_off",
            &props,
            consent::consent_now().as_ref(),
            CaptureOptions::default(),
        );
    }

    pub fn check_watch(&self, now: i64) -> Option<WatchEnd> {
        let (verdict, turned_sharing_on) = {
            let mut saved = self.saved.lock();
            let mut last = self.watch_steady.lock();
            let at = Instant::now();
            let steady_ms = last.map(|previous| at.duration_since(previous).as_millis() as i64);
            let verdict = saved.check_watch(now, steady_ms);
            if !matches!(verdict, WatchCheck::Ended(_)) {
                *last = Some(at);
            }
            if let WatchCheck::Running { counted_ms, .. } = verdict {
                saved.apply(Map::from_iter([
                    ("watchCountedMs".to_owned(), json!(counted_ms)),
                    ("watchCheckedAt".to_owned(), json!(now)),
                ]));
                self.revision.fetch_add(1, Ordering::SeqCst);
            }
            (verdict, saved.number("sharingUntil").is_some())
        };
        match verdict {
            WatchCheck::Idle => None,
            WatchCheck::Running { .. } => {
                if self.publish() {
                    consent::notify_period_change();
                }
                None
            }
            WatchCheck::Ended(reason) => {
                self.capture_watch_ended(
                    reason,
                    turned_sharing_on,
                    consent::consent_now().as_ref(),
                );
                if self.finish_watch(now) {
                    self.capture_turned_off_by_watch();
                }
                notify_watch_change();
                Some(reason)
            }
        }
    }

    fn steady_since_check_ms(&self) -> i64 {
        self.watch_steady
            .lock()
            .map_or(0, |at| at.elapsed().as_millis() as i64)
    }

    pub fn stop_watch(&self) {
        let now = now_ms();
        let (watching, turned_sharing_on) = {
            let saved = self.saved.lock();
            (
                saved.text("watchReport").is_some(),
                saved.number("sharingUntil").is_some(),
            )
        };
        if !watching {
            return;
        }
        self.capture_watch_ended(
            WatchEnd::Stopped,
            turned_sharing_on,
            consent::consent_now().as_ref(),
        );
        let patch = {
            let saved = self.saved.lock();
            if turned_sharing_on {
                opt_out(&saved, now)
            } else {
                no_watch(saved.text("watchEndedNotice"))
            }
        };
        self.save(patch);
        if turned_sharing_on {
            self.capture_turned_off_by_watch();
        }
        notify_watch_change();
    }

    pub fn start_watch(self: &Arc<Self>, report: &str, days: i64) {
        let now = now_ms();
        let span = days.clamp(1, WATCH_DAYS) * DAY_MS;
        let until = now + span;
        let (sharing, was_sharing) = {
            let saved = self.saved.lock();
            (
                saved.sharing(),
                saved.sharing() && saved.number("sharingUntil").is_none(),
            )
        };
        if !sharing {
            self.ensure_install_id();
            self.set_sharing(true, SharingSource::Watch, None);
        }
        {
            let mut saved = self.saved.lock();
            let mut last = self.watch_steady.lock();
            saved.apply(Map::from_iter([
                ("watchReport".to_owned(), json!(report)),
                ("watchStartedAt".to_owned(), json!(now)),
                ("watchUntil".to_owned(), json!(until)),
                (
                    "sharingUntil".to_owned(),
                    if was_sharing {
                        Value::Null
                    } else {
                        json!(until)
                    },
                ),
                ("watchCountedMs".to_owned(), json!(0)),
                ("watchCheckedAt".to_owned(), json!(now)),
                ("watchEndedNotice".to_owned(), Value::Null),
            ]));
            *last = Some(Instant::now());
            self.revision.fetch_add(1, Ordering::SeqCst);
        }
        if self.publish() {
            consent::notify_period_change();
        }
        let props = Map::from_iter([
            ("days".to_owned(), json!(span / DAY_MS)),
            ("turned_sharing_on".to_owned(), json!(!was_sharing)),
        ]);
        self.capture(
            "watch_started",
            &props,
            consent::consent_now().as_ref(),
            CaptureOptions::default(),
        );
        schedule_watch_check(self);
        notify_watch_change();
    }

    pub fn watch_status(&self) -> Option<(String, i64, bool)> {
        let saved = self.saved.lock();
        Some((
            saved.text("watchReport")?,
            saved.number("watchUntil")?,
            saved.number("sharingUntil").is_some(),
        ))
    }

    fn temporary_sharing_lapsed(&self, now: i64) -> bool {
        let saved = self.saved.lock();
        let steady = self.steady_since_check_ms();
        saved.number("sharingUntil").is_some_and(|until| {
            now >= until || matches!(saved.check_watch(now, Some(steady)), WatchCheck::Ended(_))
        })
    }

    fn watch_check_delay(&self, now: i64) -> Option<Duration> {
        let saved = self.saved.lock();
        let steady = self.steady_since_check_ms();
        match saved.check_watch(now, Some(steady)) {
            WatchCheck::Running { left_ms, .. } => Some(
                Duration::from_millis(left_ms.max(0) as u64)
                    .clamp(WATCH_CHECK_FLOOR, WATCH_CHECK_EVERY),
            ),
            WatchCheck::Ended(_) => Some(WATCH_CHECK_FLOOR),
            WatchCheck::Idle => None,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.dir
    }

    pub fn info(&self) -> AppInfo {
        self.info.read().clone()
    }

    pub fn shown(&self) -> Shown {
        self.saved.lock().shown()
    }

    pub fn saved_number(&self, field: &str) -> Option<i64> {
        self.saved.lock().number(field)
    }

    pub fn saved_text(&self, field: &str) -> Option<String> {
        self.saved.lock().text(field)
    }

    pub fn is_sharing(&self) -> bool {
        self.saved.lock().sharing()
    }

    pub fn session_id(&self) -> String {
        let mut session = self.session.lock();
        if session.is_empty() {
            *session = uuidv7();
        }
        session.clone()
    }

    pub fn session_start(&self) -> Option<ClientSession> {
        self.session_start.lock().clone()
    }

    pub fn post(&self, kind: PostKind, body: &[u8]) -> u16 {
        self.post_in(kind, body, &consent::consent_epoch())
    }

    fn post_in(&self, kind: PostKind, body: &[u8], epoch: &str) -> u16 {
        let Some(poster) = self.poster.as_ref().filter(|_| self.send.allows(kind)) else {
            self.dry_runs.fetch_add(1, Ordering::Relaxed);
            return 200;
        };
        self.requests.fetch_add(1, Ordering::Relaxed);
        let status = poster.post(
            &self.send.url,
            &[
                ("Content-Type", "application/json"),
                (INGEST_KEY_HEADER, APP_INGEST_KEY),
            ],
            body,
        );
        self.note_post(epoch, body.len() as u64, !(200..300).contains(&status));
        status
    }

    fn note_post(&self, epoch: &str, bytes: u64, failed: bool) {
        if epoch.is_empty() || epoch != consent::consent_epoch() {
            return;
        }
        let mut stats = self.post_stats.lock();
        let current = match stats.as_mut() {
            Some(current) if current.epoch == epoch => current,
            _ => stats.insert(PostStats {
                epoch: epoch.to_owned(),
                ..PostStats::default()
            }),
        };
        current.bytes += bytes;
        current.requests += 1;
        current.failed += u64::from(failed);
    }

    pub fn post_requests(&self, consent: Option<&Consent>) -> u64 {
        let stats = self.post_stats.lock();
        match (stats.as_ref(), consent) {
            (Some(stats), Some(consent)) if stats.epoch == consent.epoch() => stats.requests,
            _ => 0,
        }
    }

    pub fn take_post_stats(&self, consent: Option<&Consent>) -> (u64, u64, u64) {
        let Some(consent) = consent.filter(|consent| consent::still_valid(Some(consent))) else {
            return (0, 0, 0);
        };
        match self
            .post_stats
            .lock()
            .take_if(|stats| stats.epoch == consent.epoch())
        {
            Some(taken) => (taken.bytes, taken.requests, taken.failed),
            None => (0, 0, 0),
        }
    }

    pub fn local_reading(&self) -> Option<(LocalReading, u64)> {
        if ON_WORKER.try_with(std::cell::Cell::get).unwrap_or(false) {
            return None;
        }
        self.ask_by(Msg::LocalReading, Instant::now() + Duration::from_secs(3))
    }

    fn deliver(&self, msg: Msg) -> bool {
        match self.tx.try_send(msg) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.dropped_full.fetch_add(1, Ordering::Relaxed);
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    fn save(&self, patch: Map<String, Value>) {
        {
            let mut saved = self.saved.lock();
            saved.apply(patch);
            self.revision.fetch_add(1, Ordering::SeqCst);
        }
        if self.publish() {
            consent::notify_period_change();
        }
    }

    fn publish(&self) -> bool {
        let mut published = self.published.lock();
        let (revision, sharing, epoch) = {
            let saved = self.saved.lock();
            (
                self.revision.load(Ordering::SeqCst),
                saved.sharing(),
                saved.epoch(),
            )
        };
        if revision <= *published {
            return false;
        }
        *published = revision;
        let changed = self
            .scope
            .with(|scope| consent::publish_period_in(scope, sharing, epoch.as_deref()));
        if !self.deliver(Msg::SaveChoice) && !self.ending.load(Ordering::Acquire) {
            self.write_saved();
        }
        if changed {
            self.deliver(Msg::PeriodChanged);
        }
        changed
    }

    fn write_saved(&self) -> bool {
        self.gate.write(|| self.write_saved_now()).unwrap_or(false)
    }

    fn write_saved_now(&self) -> bool {
        let mut written = self.written.lock();
        let (revision, bytes) = {
            let saved = self.saved.lock();
            (self.revision.load(Ordering::SeqCst), saved.to_json())
        };
        if revision <= *written {
            return true;
        }
        let landed = store::write_atomic(&Saved::path(&self.dir), &bytes).is_ok();
        if landed {
            *written = revision;
        }
        landed
    }

    pub fn capture(
        &self,
        event: &'static str,
        props: &Map<String, Value>,
        consent: Option<&Consent>,
        options: CaptureOptions,
    ) -> bool {
        self.capture_event(event, props, consent, options, None)
    }

    fn capture_event(
        &self,
        event: &'static str,
        props: &Map<String, Value>,
        consent: Option<&Consent>,
        options: CaptureOptions,
        deferred: Option<deferred::Delivery>,
    ) -> bool {
        let sharing = consent::still_valid(consent);
        if !sharing && COUNT_EVENTS.contains(&event) {
            self.dropped_while_off.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let (install_id, delivery) = self.event_delivery(deferred, sharing);
        let at = options.at.unwrap_or_else(now_ms);
        let mut properties = self.info.read().context(&self.session_id(), delivery.watch);
        for (key, value) in clean_properties(props) {
            properties.insert(key, value);
        }
        if let Some(raw) = options.raw {
            for (key, value) in raw {
                properties.insert(key, value);
            }
        }
        let record = QueuedEvent {
            uuid: options.uuid.clone().unwrap_or_else(uuidv7),
            event: event.to_owned(),
            distinct_id: install_id.unwrap_or_default(),
            timestamp: crate::ids::iso_timestamp(at),
            properties,
        };
        if delivery.local
            && let Some(line) = crate::local::event_line(&record, at, sharing)
        {
            self.deliver(Msg::Local {
                day: utc_day(at),
                line,
            });
        }
        if !sharing {
            self.dropped_while_off.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let epoch = consent.map(|c| c.epoch().to_owned()).unwrap_or_default();
        self.deliver(Msg::Event {
            record,
            epoch,
            persist: options.persist,
            urgent: options.urgent,
            dedupe: options.uuid.is_some(),
        })
    }

    pub fn log(
        &self,
        level: Level,
        message: &str,
        attributes: &Map<String, Value>,
        consent: Option<&Consent>,
    ) {
        let sharing = consent::still_valid(consent);
        let at = now_ms();
        let mut with_session = Map::new();
        for (key, value) in attributes {
            if matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
                with_session.insert(key.clone(), value.clone());
            }
        }
        with_session.insert("$session_id".into(), json!(self.session_id()));
        let mut line = Map::new();
        line.insert("at".into(), json!(at));
        line.insert("kind".into(), json!("log"));
        line.insert("sent".into(), json!(sharing));
        line.insert(
            "level".into(),
            json!(if level == Level::Error {
                "error"
            } else {
                "warn"
            }),
        );
        line.insert("message".into(), json!(message));
        line.insert("attributes".into(), Value::Object(with_session.clone()));
        self.deliver(Msg::Local {
            day: utc_day(at),
            line: Value::Object(line).to_string(),
        });
        if !sharing {
            return;
        }
        let epoch = consent.map(|c| c.epoch().to_owned()).unwrap_or_default();
        self.deliver(Msg::Log {
            record: log_record(level, message, &with_session, at),
            epoch,
        });
    }

    pub fn flush(&self) {
        self.deliver(Msg::Flush(None));
    }

    pub fn flush_now(&self, deadline: Duration) -> bool {
        let (ack, done) = mpsc::sync_channel(1);
        self.tx.try_send(Msg::Flush(Some(ack))).is_ok() && done.recv_timeout(deadline).is_ok()
    }

    fn add_timer(&self, first: Duration, every: Option<Duration>, hook: TimerHook) {
        self.added.lock().timers.push(Timer {
            due: Instant::now() + first,
            every,
            hook,
        });
        self.wake();
    }

    fn schedule(&self, delay: Duration) {
        self.added.lock().schedules.push(delay);
        self.wake();
    }

    fn wake(&self) {
        let _ = self.tx.try_send(Msg::WorkAdded);
    }

    pub fn every(
        &self,
        first: Duration,
        every: Option<Duration>,
        hook: impl Fn() + Send + Sync + 'static,
    ) {
        self.add_timer(first, every, TimerHook::Plain(Arc::new(hook)));
    }

    pub fn rescheduling(
        &self,
        first: Duration,
        hook: impl Fn() -> Option<Duration> + Send + Sync + 'static,
    ) {
        self.add_timer(first, None, TimerHook::Rescheduling(Arc::new(hook)));
    }

    pub fn every_with_local_reading(
        &self,
        first: Duration,
        every: Option<Duration>,
        hook: impl Fn(LocalReading, u64, Option<Consent>) + Send + Sync + 'static,
    ) {
        self.add_timer(first, every, TimerHook::WithLocalReading(Arc::new(hook)));
    }

    pub fn upcoming_install_id(&self) -> String {
        if let Some(id) = self.saved.lock().install_id() {
            return id;
        }
        self.upcoming_id.lock().get_or_insert_with(uuidv4).clone()
    }

    pub fn ensure_install_id(&self) -> String {
        if let Some(id) = self.saved.lock().install_id() {
            return id;
        }
        let id = self.upcoming_install_id();
        self.save(Map::from_iter([
            ("sharing".to_owned(), json!(false)),
            ("installId".to_owned(), json!(id)),
        ]));
        id
    }

    pub fn set_sharing(&self, on: bool, source: SharingSource, placement: Option<AskPlacement>) {
        let now = now_ms();
        let (sharing, install_id, ask_done) = {
            let saved = self.saved.lock();
            (
                saved.sharing(),
                saved.install_id(),
                saved.number("askDoneAt"),
            )
        };
        let mut patch = Map::new();
        patch.insert("decidedAt".into(), json!(now));
        patch.insert("askDoneAt".into(), json!(ask_done.unwrap_or(now)));
        if on == sharing {
            self.save(patch);
            return;
        }
        if !on {
            let patch = opt_out(&self.saved.lock(), now);
            self.save(patch);
            let props = Map::from_iter([("source".to_owned(), json!(source.as_str()))]);
            self.capture(
                "sharing_turned_off",
                &props,
                consent::consent_now().as_ref(),
                CaptureOptions::default(),
            );
            return;
        }
        let info = self.info();
        patch.insert("sharing".into(), json!(true));
        patch.insert(
            "installId".into(),
            json!(install_id.unwrap_or_else(|| self.upcoming_install_id())),
        );
        patch.insert("crashCursor".into(), json!(now));
        patch.insert("lastVersion".into(), json!(info.app_version));
        patch.insert("lastBuild".into(), json!(info.app_build));
        patch.insert("settingsDay".into(), Value::Null);
        patch.insert("sessionOpen".into(), json!(true));
        self.save(patch);
        let mut props = Map::from_iter([("source".to_owned(), json!(source.as_str()))]);
        if let Some(placement) = placement {
            props.insert("ask_place".into(), json!("new_tab_corner"));
            props.insert("ask_shown_tabs".into(), json!(placement.shown_tabs));
        }
        self.capture(
            "sharing_turned_on",
            &props,
            consent::consent_now().as_ref(),
            CaptureOptions::default(),
        );
    }

    pub fn dismiss_ask(&self) {
        self.save(Map::from_iter([("askDoneAt".to_owned(), json!(now_ms()))]));
    }

    fn rotate_install_id(&self) -> String {
        let install_id = uuidv4();
        let (keeps_sharing, had_session) = {
            let saved = self.saved.lock();
            (
                saved.sharing() && saved.number("sharingUntil").is_none(),
                saved.text("sessionId").is_some(),
            )
        };
        let session = {
            let mut current = self.session.lock();
            *current = uuidv7();
            current.clone()
        };
        let mut patch = no_watch(None);
        patch.shift_remove("watchEndedNotice");
        patch.insert("sharing".into(), json!(keeps_sharing));
        patch.insert("installId".into(), json!(install_id));
        patch.insert(
            "sessionId".into(),
            if had_session {
                json!(session)
            } else {
                Value::Null
            },
        );
        patch.insert("context".into(), Value::Null);
        self.save(patch);
        install_id
    }

    pub fn save_fields(&self, patch: Map<String, Value>) {
        self.save(patch);
    }

    fn begin_session(&self, continuing: bool) -> ClientSession {
        let info = self.info();
        let saved = self.saved.lock().clone();
        if continuing {
            *self.session.lock() = saved.text("sessionId").unwrap_or_else(uuidv7);
            if saved.flag("sessionOpen") {
                self.save(Map::from_iter([
                    ("sessionOpen".to_owned(), json!(true)),
                    ("sessionId".to_owned(), json!(self.session_id())),
                ]));
            }
            self.schedule(Duration::from_secs(2));
            return ClientSession {
                previous: PreviousSession::Clean,
                updated_from: None,
                last_launch_at: saved.number("lastLaunchAt"),
                last_quit_at: saved.number("lastQuitAt"),
                first_of_version: false,
                cold_nth: None,
                version_since: saved.number("versionSince"),
            };
        }
        let last_version = saved.text("lastVersion");
        let previous = match (&last_version, saved.flag("sessionOpen")) {
            (None, _) => PreviousSession::None,
            (Some(_), true) => PreviousSession::Unclean,
            (Some(_), false) => PreviousSession::Clean,
        };
        let updated_from = last_version
            .clone()
            .filter(|last| *last != info.app_version);
        let last_build = saved.text("lastBuild");
        let first_of_version = last_version.as_deref() != Some(info.app_version.as_str())
            || (last_build.is_some() && last_build != info.app_build);
        let started_at = info.process_start.unwrap_or_else(now_ms);
        let cohort = next_launch_cohort(
            saved.number("lastLaunchAt"),
            saved.number("versionSince"),
            saved.number("versionColdLaunches"),
            first_of_version,
            started_at,
            info.boot_time,
        );
        let mut patch = Map::new();
        patch.insert("sessionOpen".into(), json!(true));
        patch.insert("sessionId".into(), json!(self.session_id()));
        patch.insert("lastVersion".into(), json!(info.app_version));
        patch.insert("lastBuild".into(), json!(info.app_build));
        patch.insert("lastLaunchAt".into(), json!(started_at));
        patch.insert("versionSince".into(), json!(cohort.version_since));
        patch.insert(
            "versionColdLaunches".into(),
            json!(cohort.version_cold_launches),
        );
        let crash_floor = now_ms() - LOCAL_KEEP_DAYS * 86_400_000;
        if !saved.sharing() && saved.number("crashCursor").unwrap_or(0) < crash_floor {
            patch.insert("crashCursor".into(), json!(crash_floor));
        }
        self.save(patch);
        let delay = if previous == PreviousSession::Unclean {
            2
        } else {
            10
        };
        self.schedule(Duration::from_secs(delay));
        ClientSession {
            previous,
            updated_from,
            last_launch_at: saved.number("lastLaunchAt"),
            last_quit_at: saved.number("lastQuitAt"),
            first_of_version,
            cold_nth: cohort.cold_nth,
            version_since: cohort.version_since,
        }
    }

    pub fn end_session(&self) -> bool {
        self.save(Map::from_iter([
            ("sessionOpen".to_owned(), json!(false)),
            ("sessionId".to_owned(), Value::Null),
            ("lastQuitAt".to_owned(), json!(now_ms())),
        ]));
        let saved = self.persist_now(QUIT_SAVE_DEADLINE);
        if !saved {
            log::warn!("the end of the session wasn't recorded in time");
        }
        saved
    }

    pub fn end_session_by(&self, deadline: std::time::Instant) -> bool {
        self.save(Map::from_iter([
            ("sessionOpen".to_owned(), json!(false)),
            ("sessionId".to_owned(), Value::Null),
            ("lastQuitAt".to_owned(), json!(now_ms())),
        ]));
        self.shutdown_by(deadline)
    }

    pub fn begin_ending(&self) {
        self.ending.store(true, Ordering::Release);
    }

    pub fn seal_by(&self, deadline: std::time::Instant) -> bool {
        self.gate.seal_by(deadline)
    }

    pub fn sealed(&self) -> bool {
        self.gate.sealed()
    }

    pub(crate) fn write_under_profile<R>(&self, work: impl FnOnce() -> R) -> Option<R> {
        self.gate.write(work)
    }

    pub fn persist_by(&self, deadline: Instant) -> bool {
        self.ask_by(|ack| Msg::Persist { ack: Some(ack) }, deadline)
            .unwrap_or(false)
    }

    fn ask_by<T>(&self, ask: impl FnOnce(SyncSender<T>) -> Msg, deadline: Instant) -> Option<T> {
        let (answer, answered) = mpsc::sync_channel(1);
        if !self.enqueue_by(ask(answer), deadline) {
            return None;
        }
        answered
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
    }

    fn enqueue_by(&self, message: Msg, deadline: Instant) -> bool {
        let mut message = message;
        loop {
            match self.tx.try_send(message) {
                Ok(()) => return true,
                Err(TrySendError::Disconnected(_)) => return false,
                Err(TrySendError::Full(back)) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return false;
                    }
                    message = back;
                    std::thread::sleep(remaining.min(Duration::from_millis(5)));
                }
            }
        }
    }

    pub fn persist_now(&self, wait: Duration) -> bool {
        self.persist_by(Instant::now() + wait)
    }

    pub fn dev_state(&self) -> DevState {
        let mut state = self
            .ask_by(Msg::State, Instant::now() + Duration::from_secs(2))
            .unwrap_or_default();
        state.dropped_while_off = self.dropped_while_off.load(Ordering::Relaxed);
        state.dropped_full = self.dropped_full.load(Ordering::Relaxed);
        state.requests = self.requests.load(Ordering::Relaxed);
        state.dry_runs = self.dry_runs.load(Ordering::Relaxed);
        state
    }

    fn shutdown_by(&self, deadline: Instant) -> bool {
        self.ask_by(Msg::Shutdown, deadline).unwrap_or(false)
    }

    fn shutdown(&self) {
        self.shutdown_within(Duration::from_secs(3));
    }

    fn shutdown_within(&self, wait: Duration) -> bool {
        self.shutdown_by(Instant::now() + wait.min(LONGEST_STOP))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchCohort {
    pub version_since: Option<i64>,
    pub version_cold_launches: Option<i64>,
    pub cold_nth: Option<i64>,
}

pub fn next_launch_cohort(
    last_launch_at: Option<i64>,
    version_since: Option<i64>,
    version_cold_launches: Option<i64>,
    first_of_version: bool,
    started_at: i64,
    boot_time: Option<i64>,
) -> LaunchCohort {
    let cold = match (boot_time, last_launch_at) {
        (Some(boot), Some(last)) => Some(last < boot),
        _ => None,
    };
    if first_of_version {
        let cold = cold == Some(true);
        return LaunchCohort {
            version_since: Some(started_at),
            version_cold_launches: Some(i64::from(cold)),
            cold_nth: cold.then_some(1),
        };
    }
    let count = version_cold_launches.map(|before| before + i64::from(cold == Some(true)));
    LaunchCohort {
        version_since,
        version_cold_launches: count,
        cold_nth: if cold == Some(true) { count } else { None },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Events,
    Logs,
}

struct Drain {
    generation: u64,
    lane: Lane,
    size: usize,
    batch: Vec<u64>,
}

enum DrainEnd {
    Done,
    Failed,
}

struct Timer {
    due: Instant,
    every: Option<Duration>,
    hook: TimerHook,
}

#[derive(Default)]
struct Added {
    timers: Vec<Timer>,
    schedules: Vec<Duration>,
}

struct Worker {
    client: Arc<Client>,
    jobs: Sender<Job>,
    events: VecDeque<(u64, QueuedEvent)>,
    logs: VecDeque<(u64, LogRecord)>,
    seq: u64,
    generation: u64,
    queue_epoch: Option<String>,
    flush_due: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u32,
    drain: Option<Drain>,
    flush_waiters: Vec<SyncSender<()>>,
    persist_due: Option<Instant>,
    local: LocalStore,
    timers: Vec<Timer>,
}

impl Worker {
    fn new(client: Arc<Client>, jobs: Sender<Job>) -> Worker {
        let local = LocalStore::new(
            client.dir.join("Telemetry").join("local"),
            client.gate.clone(),
        );
        Worker {
            client,
            jobs,
            events: VecDeque::new(),
            logs: VecDeque::new(),
            seq: 0,
            generation: 0,
            queue_epoch: None,
            flush_due: None,
            retry_at: None,
            failures: 0,
            drain: None,
            flush_waiters: Vec::new(),
            persist_due: None,
            local,
            timers: Vec::new(),
        }
    }

    fn queue_path(&self) -> PathBuf {
        self.client.dir.join(QUEUE_DOC)
    }

    fn sharing(&self) -> bool {
        self.queue_epoch.is_some()
    }

    fn notify_flush_waiters(&mut self) {
        for waiter in self.flush_waiters.drain(..) {
            let _ = waiter.send(());
        }
    }

    fn sync_period(&mut self) {
        let current = consent::consent_now().map(|consent| consent.epoch().to_owned());
        if current == self.queue_epoch {
            return;
        }
        self.queue_epoch = current;
        self.generation += 1;
        self.drain = None;
        self.notify_flush_waiters();
        self.failures = 0;
        self.retry_at = None;
        self.flush_due = None;
        self.events.clear();
        self.logs.clear();
        self.persist();
        if self.sharing() {
            self.schedule_flush(FLUSH_DELAY);
        }
    }

    fn queue_bytes(&self) -> u64 {
        self.events
            .iter()
            .map(|(_, record)| serde_json::to_vec(record).map_or(0, |b| b.len()))
            .chain(
                self.logs
                    .iter()
                    .map(|(_, record)| serde_json::to_vec(record).map_or(0, |b| b.len())),
            )
            .sum::<usize>() as u64
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn load_queue(&mut self) {
        self.queue_epoch = consent::consent_now().map(|consent| consent.epoch().to_owned());
        let stored = stored_queue(&self.queue_path(), self.queue_epoch.as_deref());
        if self.sharing() {
            for event in stored.0 {
                let seq = self.next_seq();
                self.events.push_back((seq, event));
            }
            for log in stored.1 {
                let seq = self.next_seq();
                self.logs.push_back((seq, log));
            }
        } else if !stored.0.is_empty() || !stored.1.is_empty() || self.queue_path().exists() {
            self.persist();
        }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        let _ = ON_WORKER.try_with(|on| on.set(true));
        self.load_queue();
        self.local.prune(now_ms());
        loop {
            self.take_added();
            let next = [
                self.flush_due,
                self.persist_due,
                self.local.due(),
                self.timers.iter().map(|t| t.due).min(),
            ]
            .into_iter()
            .flatten()
            .min();
            let message = match next {
                Some(due) => {
                    let wait = due.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(wait) {
                        Ok(message) => Some(message),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                None => match rx.recv() {
                    Ok(message) => Some(message),
                    Err(_) => break,
                },
            };
            if let Some(message) = message
                && !self.handle(message)
            {
                break;
            }
            self.run_due();
        }
    }

    fn take_added(&mut self) {
        let added = std::mem::take(&mut *self.client.added.lock());
        self.timers.extend(added.timers);
        for delay in added.schedules {
            self.schedule_flush(delay);
        }
    }

    fn run_due(&mut self) {
        self.sync_period();
        let now = Instant::now();
        if self.persist_due.is_some_and(|due| due <= now) {
            self.persist();
        }
        if self.local.due().is_some_and(|due| due <= now) {
            let _ = self.local.flush();
        }
        if self.flush_due.is_some_and(|due| due <= now) {
            self.flush_due = None;
            self.start_flush();
        }
        let mut fired = Vec::new();
        for timer in &mut self.timers {
            if timer.due <= now {
                fired.push(timer.hook.clone());
                timer.due = timer.every.map_or(now, |every| now + every);
            }
        }
        self.timers
            .retain(|timer| timer.every.is_some() || timer.due > now);
        for hook in fired {
            match hook {
                TimerHook::Plain(hook) => hook(),
                TimerHook::WithLocalReading(hook) => {
                    let consent = consent::consent_now();
                    self.sync_period();
                    let reading = self.local.take_reading(now_ms());
                    let current =
                        consent.as_ref().map(Consent::epoch) == self.queue_epoch.as_deref();
                    let queue_bytes = if current { self.queue_bytes() } else { 0 };
                    hook(reading, queue_bytes, consent);
                }
                TimerHook::Rescheduling(hook) => {
                    if let Some(next) = hook() {
                        self.timers.push(Timer {
                            due: Instant::now() + next,
                            every: None,
                            hook: TimerHook::Rescheduling(hook),
                        });
                    }
                }
            }
        }
        self.local.prune_if_due(now_ms());
    }

    fn handle(&mut self, message: Msg) -> bool {
        self.sync_period();
        match message {
            Msg::Event {
                record,
                epoch,
                persist,
                urgent,
                dedupe,
            } => {
                if self.queue_epoch.as_deref() != Some(epoch.as_str()) {
                    return true;
                }
                if dedupe
                    && self
                        .events
                        .iter()
                        .any(|(_, queued)| queued.uuid == record.uuid)
                {
                    self.schedule_persist(persist);
                    return true;
                }
                let seq = self.next_seq();
                self.events.push_back((seq, record));
                while self.events.len() > MAX_EVENTS {
                    self.events.pop_front();
                }
                self.schedule_persist(persist);
                if urgent {
                    self.local.flush_by(Instant::now() + URGENT_LOCAL_DELAY);
                    self.schedule_flush(URGENT_FLUSH_DELAY);
                } else {
                    self.schedule_flush(FLUSH_DELAY);
                }
            }
            Msg::Log { record, epoch } => {
                if self.queue_epoch.as_deref() != Some(epoch.as_str()) {
                    return true;
                }
                let seq = self.next_seq();
                self.logs.push_back((seq, record));
                while self.logs.len() > MAX_LOGS {
                    self.logs.pop_front();
                }
                self.schedule_persist(false);
                self.schedule_flush(FLUSH_DELAY);
            }
            Msg::Local { day, line } => self.local.record(day, line),
            Msg::SaveChoice => {
                self.client.write_saved();
            }
            Msg::PeriodChanged => {}
            Msg::Flush(ack) => {
                self.flush_due = None;
                self.start_flush();
                if let Some(ack) = ack {
                    if self.drain.is_some() {
                        self.flush_waiters.push(ack);
                    } else {
                        let _ = ack.send(());
                    }
                }
            }
            Msg::Posted { generation, status } => self.posted(generation, status),
            Msg::Persist { ack } => {
                let landed = self.persist();
                let _ = self.local.flush();
                if let Some(ack) = ack {
                    let _ = ack.send(landed);
                }
            }
            Msg::WorkAdded => self.take_added(),
            Msg::State(answer) => {
                let _ = answer.send(DevState {
                    queued_events: self.events.len(),
                    queued_logs: self.logs.len(),
                    ..DevState::default()
                });
            }
            Msg::LocalReading(answer) => {
                let queue_bytes = self.queue_bytes();
                let _ = answer.send((self.local.take_reading(now_ms()), queue_bytes));
            }
            Msg::ClearLocal(ack) => {
                self.local.clear();
                let _ = ack.send(());
            }
            Msg::Shutdown(ack) => {
                self.notify_flush_waiters();
                let persisted = self.persist();
                let saved = self.client.write_saved();
                let logged = self.local.flush();
                let _ = ack.send(persisted && saved && logged);
                return false;
            }
        }
        true
    }

    fn schedule_persist(&mut self, now: bool) {
        if now {
            self.persist();
        } else if self.persist_due.is_none() {
            self.persist_due = Some(Instant::now() + PERSIST_DELAY);
        }
    }

    fn persist(&mut self) -> bool {
        self.persist_due = None;
        let doc = json!({
            "events": self.events.iter().map(|(_, e)| e).collect::<Vec<_>>(),
            "logs": self.logs.iter().map(|(_, l)| l).collect::<Vec<_>>(),
            "epoch": self.queue_epoch,
            "version": QUEUE_VERSION,
        });
        let Ok(bytes) = serde_json::to_vec(&doc) else {
            return false;
        };
        let queue = self.queue_path();
        self.client
            .gate
            .write(|| store::write_atomic(&queue, &bytes).is_ok())
            .unwrap_or(false)
    }

    fn schedule_flush(&mut self, delay: Duration) {
        if !self.sharing() {
            return;
        }
        let mut due = Instant::now() + delay;
        if let Some(retry) = self.retry_at {
            due = due.max(retry);
        }
        if self.flush_due.is_some_and(|current| current <= due) {
            return;
        }
        self.flush_due = Some(due);
    }

    fn start_flush(&mut self) {
        if !self.sharing() || self.drain.is_some() {
            return;
        }
        self.drain = Some(Drain {
            generation: self.generation,
            lane: Lane::Events,
            size: BATCH_SIZE,
            batch: Vec::new(),
        });
        self.next_batch();
    }

    fn next_batch(&mut self) {
        loop {
            let Some(drain) = self.drain.as_mut() else {
                return;
            };
            let info = self.client.info();
            let resource = info.resource();
            let (ids, body) = match drain.lane {
                Lane::Events => {
                    let batch: Vec<&(u64, QueuedEvent)> =
                        self.events.iter().take(drain.size).collect();
                    let engine = info.engine_version;
                    let records: Vec<LogRecord> = batch
                        .iter()
                        .map(|(_, event)| {
                            let missing_engine = event
                                .properties
                                .get("engine_version")
                                .is_none_or(Value::is_null);
                            match (&engine, missing_engine) {
                                (Some(engine), true) => {
                                    let mut event = event.clone();
                                    event
                                        .properties
                                        .insert("engine_version".into(), json!(engine));
                                    event_record(&event)
                                }
                                _ => event_record(event),
                            }
                        })
                        .collect();
                    (
                        batch.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
                        logs_request(&resource, EVENTS_SCOPE, &records),
                    )
                }
                Lane::Logs => {
                    let batch: Vec<&(u64, LogRecord)> = self.logs.iter().take(drain.size).collect();
                    let records: Vec<LogRecord> = batch.iter().map(|(_, l)| l.clone()).collect();
                    (
                        batch.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
                        logs_request(&resource, LOGS_SCOPE, &records),
                    )
                }
            };
            if ids.is_empty() {
                if drain.lane == Lane::Events {
                    drain.lane = Lane::Logs;
                    drain.size = BATCH_SIZE;
                    continue;
                }
                self.finish(DrainEnd::Done);
                return;
            }
            if body.len() > MAX_BODY_BYTES && ids.len() > 1 {
                drain.size = ids.len().div_ceil(2);
                continue;
            }
            drain.batch = ids;
            let kind = if drain.lane == Lane::Events {
                PostKind::Events
            } else {
                PostKind::Logs
            };
            let job = Job {
                generation: drain.generation,
                epoch: self.queue_epoch.clone().unwrap_or_default(),
                kind,
                body,
            };
            if self.jobs.send(job).is_err() {
                self.finish(DrainEnd::Failed);
            }
            return;
        }
    }

    fn posted(&mut self, generation: u64, status: u16) {
        if generation != self.generation {
            return;
        }
        let Some(drain) = self.drain.as_mut() else {
            return;
        };
        let count = drain.batch.len();
        match wire::outcome(status, count) {
            Outcome::Retry => {
                self.finish(DrainEnd::Failed);
                return;
            }
            Outcome::Split => drain.size = count.div_ceil(2),
            Outcome::Sent | Outcome::Drop => {
                let sent: HashSet<u64> = drain.batch.drain(..).collect();
                match drain.lane {
                    Lane::Events => self.events.retain(|(seq, _)| !sent.contains(seq)),
                    Lane::Logs => self.logs.retain(|(seq, _)| !sent.contains(seq)),
                }
            }
        }
        self.next_batch();
    }

    fn finish(&mut self, end: DrainEnd) {
        self.drain = None;
        self.persist();
        match end {
            DrainEnd::Failed => {
                self.failures += 1;
                self.retry_at = Some(Instant::now() + backoff_after(self.failures));
                self.schedule_flush(Duration::ZERO);
            }
            DrainEnd::Done => {
                self.failures = 0;
                self.retry_at = None;
            }
        }
        self.notify_flush_waiters();
    }
}

pub fn backoff_after(failures: u32) -> Duration {
    FIRST_BACKOFF
        .saturating_mul(2u32.saturating_pow(failures.saturating_sub(1)))
        .min(MAX_BACKOFF)
}

fn stored_queue(path: &Path, epoch: Option<&str>) -> (Vec<QueuedEvent>, Vec<LogRecord>) {
    let Some(Value::Object(doc)) = store::read_json(path) else {
        return (Vec::new(), Vec::new());
    };
    if doc.get("version").and_then(Value::as_u64) != Some(QUEUE_VERSION)
        || doc.get("epoch").and_then(Value::as_str) != epoch
    {
        return (Vec::new(), Vec::new());
    }
    let list = |key: &str| {
        doc.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let events = list("events")
        .into_iter()
        .filter(wire::is_event)
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect();
    let logs = list("logs")
        .into_iter()
        .filter(wire::is_log)
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect();
    (events, logs)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[derive(Default)]
    struct Counting {
        posts: AtomicUsize,
    }

    impl Poster for Counting {
        fn post(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> u16 {
            self.posts.fetch_add(1, Ordering::SeqCst);
            200
        }
    }

    struct Harness {
        _dir: tempfile::TempDir,
        client: Arc<Client>,
        worker: Worker,
        jobs: Receiver<Job>,
        poster: Arc<Counting>,
        _messages: Receiver<Msg>,
    }

    fn harness(sharing: bool) -> Harness {
        harness_doc(
            json!({"version": 2, "sharing": sharing, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "epoch": "period-a"}),
        )
    }

    #[test]
    fn a_busy_consent_period_keeps_the_switch_local_even_if_sharing_resumes() {
        let _scope = crate::scope::isolated();
        let h = harness(true);
        set_current(Some(h.client.clone()));
        let pending = crate::scope::here(|scope| {
            let _publishing = scope.period.write();
            deferred::DeferredCapture::try_current().expect("local capture")
        });
        pending.at_frame(now_ms())("profile_switched", &Map::new());
        set_current(None);
        let mut messages = h
            ._messages
            .try_iter()
            .filter(|msg| !matches!(msg, Msg::SaveChoice));
        let Some(Msg::Local { line, .. }) = messages.next() else {
            panic!("missing local switch");
        };
        let record: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(record["sent"], false);
        assert!(record["distinct_id"].is_null());
        assert!(messages.next().is_none());
    }

    fn delayed_switch() -> impl FnOnce() {
        let pending = deferred::DeferredCapture::try_current().unwrap();
        let capture = pending.at_frame(now_ms());
        move || capture("profile_switched", &Map::new())
    }

    #[test]
    fn deferred_switch_uses_the_watch_at_the_frame_even_when_standing_sharing_continues() {
        let _serial = consent::TEST_PERIOD.lock();
        let _scope = crate::scope::isolated();
        let h = harness(true);
        set_current(Some(h.client.clone()));
        let before = delayed_switch();
        h.client.start_watch("FB-1", 1);
        before();
        let busy = {
            let _writer = h.client.saved.lock();
            delayed_switch()
        };
        busy();
        let during = delayed_switch();
        h.client.stop_watch();
        during();
        set_current(None);
        let tags: Vec<_> = h
            ._messages
            .try_iter()
            .filter_map(|msg| match msg {
                Msg::Event { record, .. } if record.event == "profile_switched" => {
                    Some(record.properties.get("watch_report").cloned())
                }
                _ => None,
            })
            .collect();
        assert_eq!(tags, [None, None, Some(json!("FB-1"))]);
    }

    #[test]
    fn deferred_switch_forgets_feedback_after_opt_out_even_if_sharing_resumes() {
        let _serial = consent::TEST_PERIOD.lock();
        for reenable in [false, true] {
            let _scope = crate::scope::isolated();
            let h = harness(true);
            set_current(Some(h.client.clone()));
            h.client.start_watch("FB-1", 1);
            let pending = delayed_switch();
            h.client.set_sharing(false, SharingSource::Settings, None);
            if reenable {
                h.client.set_sharing(true, SharingSource::Settings, None);
            }
            pending();
            set_current(None);
            let mut switches = 0;
            for message in h._messages.try_iter() {
                match message {
                    Msg::Local { line, .. } => {
                        let row: Value = serde_json::from_str(&line).unwrap();
                        if row["event"] == "profile_switched" {
                            switches += 1;
                            assert_eq!(row["sent"], false);
                            assert!(row["distinct_id"].is_null());
                            assert!(row["properties"].get("watch_report").is_none());
                        }
                    }
                    Msg::Event { record, .. } => assert_ne!(record.event, "profile_switched"),
                    _ => {}
                }
            }
            assert_eq!(switches, 1);
        }
    }

    #[test]
    fn deferred_switch_cannot_follow_a_direct_install_id_replacement() {
        let _scope = crate::scope::isolated();
        let h = harness(true);
        set_current(Some(h.client.clone()));
        let pending = delayed_switch();
        h.client.replace_install_id();
        pending();
        set_current(None);
        assert!(
            !h._messages
                .try_iter()
                .any(|msg| matches!(msg, Msg::Local { .. } | Msg::Event { .. }))
        );
    }

    #[test]
    fn deferred_switch_can_queue_behind_an_unacknowledged_local_clear() {
        let _scope = crate::scope::isolated();
        let h = harness(true);
        set_current(Some(h.client.clone()));
        let done = h.client.enqueue_local_clear().unwrap();
        let queued = delayed_switch();
        queued();
        set_current(None);
        let mut messages = h
            ._messages
            .try_iter()
            .filter(|msg| !matches!(msg, Msg::SaveChoice));
        let Some(Msg::ClearLocal(ack)) = messages.next() else {
            panic!("missing clear")
        };
        assert!(matches!(messages.next(), Some(Msg::Local { .. })));
        assert!(matches!(messages.next(), Some(Msg::Event { .. })));
        ack.send(()).unwrap();
        assert!(done.try_recv().is_ok());
    }

    fn watch_harness(started: i64, until: i64) -> Harness {
        harness_doc(
            json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "epoch": "period-w", "watchReport": "FB-1", "watchStartedAt": started, "watchUntil": until, "sharingUntil": until, "watchCountedMs": 0, "watchCheckedAt": started}),
        )
    }

    fn harness_doc(doc: Value) -> Harness {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("telemetry.json"), doc.to_string()).expect("doc");
        let poster = Arc::new(Counting::default());
        let (client, messages) = build(Config {
            data_dir: dir.path().to_path_buf(),
            info: AppInfo {
                app_version: "9.9.9".into(),
                isolated: true,
                ..AppInfo::default()
            },
            url: Some("http://127.0.0.1:9/otel/v1/logs".into()),
            poster: Some(poster.clone()),
            continuing: false,
            launch_props: Map::new(),
        });
        client.publish_initial();
        let (job_tx, jobs) = mpsc::channel();
        let mut worker = Worker::new(client.clone(), job_tx);
        worker.load_queue();
        Harness {
            _dir: dir,
            client,
            worker,
            jobs,
            poster,
            _messages: messages,
        }
    }

    pub(crate) fn with_a_stopped_worker(
        test: impl FnOnce(&Client, &dyn Fn(usize), &dyn Fn() -> Vec<String>),
    ) {
        let _serial = consent::TEST_PERIOD.lock();
        let _scope = crate::scope::isolated();
        let h = harness(true);
        h.client
            .save_fields(Map::from_iter([("crashCursor".to_owned(), json!(1))]));
        let fill_all_but = |free: usize| {
            while h.client.tx.try_send(Msg::Flush(None)).is_ok() {}
            h._messages.try_iter().take(free).for_each(drop);
        };
        let sent = || {
            let messages = h._messages.try_iter();
            let events = messages.filter_map(|message| match message {
                Msg::Event { record, .. } => Some(record.uuid),
                _ => None,
            });
            events.collect()
        };
        test(&h.client, &fill_all_but, &sent);
    }

    fn event(name: &str) -> QueuedEvent {
        QueuedEvent {
            uuid: uuidv7(),
            event: name.to_owned(),
            distinct_id: "11111111-2222-4333-8444-555555555555".into(),
            timestamp: crate::ids::iso_timestamp(now_ms()),
            properties: Map::new(),
        }
    }

    fn queue_event(h: &mut Harness, name: &str) {
        h.worker.handle(Msg::Event {
            record: event(name),
            epoch: consent::consent_epoch(),
            persist: false,
            urgent: false,
            dedupe: false,
        });
    }

    #[test]
    fn urgent_events_expedite_only_a_pending_local_batch_without_deferring_it() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(true);
        let now = Instant::now();
        h.worker.local.flush_by(now);
        assert!(h.worker.local.due().is_none());
        h.worker.handle(Msg::Local {
            day: utc_day(now_ms()),
            line: "{}".to_owned(),
        });
        let normal = h.worker.local.due().unwrap();
        h.worker.handle(Msg::Event {
            record: event("app_stuck"),
            epoch: consent::consent_epoch(),
            persist: false,
            urgent: true,
            dedupe: false,
        });
        let urgent = h.worker.local.due().unwrap();
        assert!(urgent <= normal);
        assert!(urgent <= Instant::now() + URGENT_LOCAL_DELAY);
        h.worker.local.flush_by(now);
        h.worker.local.flush_by(normal);
        assert_eq!(h.worker.local.due(), Some(now));
    }

    #[test]
    fn a_batch_queued_before_sharing_turns_off_is_never_posted() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(true);
        queue_event(&mut h, "translate_used");
        h.worker.handle(Msg::Log {
            record: log_record(Level::Warn, "x", &Map::new(), now_ms()),
            epoch: consent::consent_epoch(),
        });
        h.worker.handle(Msg::Flush(None));
        let first = h.jobs.try_recv().expect("first batch");
        h.client.set_sharing(false, SharingSource::Settings, None);
        h.worker.handle(Msg::Posted {
            generation: first.generation,
            status: 200,
        });
        let mut queued = vec![first];
        queued.extend(h.jobs.try_iter());
        for job in &queued {
            dispatch(&h.client, job);
        }
        assert_eq!(h.poster.posts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_sealed_client_writes_nothing_more_under_the_profile() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(true);
        let queue = h.worker.queue_path();
        let saved = Saved::path(&h.client.dir);
        let saved_before = std::fs::read(&saved).ok();
        let _ = std::fs::remove_file(&queue);
        let local = h.client.dir.join("Telemetry").join("local");
        let _ = std::fs::remove_dir_all(&local);
        assert!(h.client.seal_by(Instant::now() + Duration::from_secs(5)));
        queue_event(&mut h, "translate_used");
        h.worker
            .local
            .record(crate::ids::utc_day(now_ms()), "{\"at\":1}".to_owned());
        h.client
            .save(Map::from_iter([("sessionOpen".to_owned(), json!(false))]));
        let (ack, landed) = mpsc::sync_channel(1);
        h.worker.handle(Msg::Persist { ack: Some(ack) });
        assert_eq!(landed.try_recv(), Ok(false));
        let (ack, done) = mpsc::sync_channel(1);
        h.worker.handle(Msg::Shutdown(ack));
        assert_eq!(
            done.try_recv(),
            Ok(false),
            "the acknowledgement says nothing landed"
        );
        assert!(!queue.exists(), "no queue written after the seal");
        assert_eq!(
            std::fs::read(&saved).ok(),
            saved_before,
            "the saved state isn't rewritten after the seal"
        );
        h.worker.local.prune(now_ms());
        h.worker.local.clear();
        assert!(!local.exists(), "no local log written after the seal");
        assert_eq!(
            h.worker.local.due(),
            None,
            "a refused flush leaves no deadline to spin on"
        );
    }

    #[test]
    fn a_persist_between_a_period_change_and_its_notice_never_relabels_the_old_queue() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(true);
        queue_event(&mut h, "translate_used");
        h.client.replace_install_id();
        let current = h.client.saved.lock().epoch();
        h.worker.handle(Msg::Persist { ack: None });
        let stored = stored_queue(&h.worker.queue_path(), current.as_deref());
        assert!(stored.0.is_empty());
    }

    static NESTED: Mutex<Option<Arc<Client>>> = Mutex::new(None);

    #[test]
    fn a_save_that_publishes_late_never_restores_sharing_after_an_opt_out() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(false);
        static LISTENING: std::sync::Once = std::sync::Once::new();
        LISTENING.call_once(|| {
            consent::on_period_change(|| {
                let nested = NESTED.lock().take();
                if let Some(client) = nested {
                    client.set_sharing(false, SharingSource::Settings, None);
                }
            });
        });
        *NESTED.lock() = Some(h.client.clone());
        h.client.set_sharing(true, SharingSource::Settings, None);
        NESTED.lock().take();
        while let Ok(message) = h._messages.try_recv() {
            h.worker.handle(message);
        }
        assert!(!h.client.is_sharing());
        assert!(consent::consent_now().is_none());
        let on_disk = Saved::read(&h.client.dir);
        assert!(!on_disk.sharing());
    }

    #[test]
    fn a_batch_is_not_admitted_once_temporary_sharing_has_run_out() {
        let _serial = consent::TEST_PERIOD.lock();
        let now = now_ms();
        let mut h = watch_harness(now - 1_000, now + 60_000);
        queue_event(&mut h, "translate_used");
        h.worker.handle(Msg::Flush(None));
        let job = h.jobs.try_recv().expect("batch");
        h.client.saved.lock().apply(Map::from_iter([
            ("watchUntil".to_owned(), json!(now - 1)),
            ("sharingUntil".to_owned(), json!(now - 1)),
        ]));
        dispatch(&h.client, &job);
        assert_eq!(h.poster.posts.load(Ordering::SeqCst), 0);
        assert!(consent::consent_now().is_none());
    }

    #[test]
    fn a_batch_is_not_admitted_after_the_monotonic_watch_deadline_when_the_clock_rolls_back() {
        let _serial = consent::TEST_PERIOD.lock();
        let now = now_ms();
        let mut h = watch_harness(now - 1_000, now + 60_000);
        queue_event(&mut h, "translate_used");
        h.worker.handle(Msg::Flush(None));
        let job = h.jobs.try_recv().expect("batch");
        h.client.saved.lock().apply(Map::from_iter([(
            "watchCheckedAt".to_owned(),
            json!(now + 10_000),
        )]));
        *h.client.watch_steady.lock() = Instant::now().checked_sub(Duration::from_secs(70));
        dispatch(&h.client, &job);
        assert_eq!(h.poster.posts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_watch_check_never_resets_the_monotonic_anchor_before_it_saves_the_counted_time() {
        let _serial = consent::TEST_PERIOD.lock();
        let now = now_ms();
        let h = watch_harness(now - 1_000, now + 60_000);
        h.client.saved.lock().apply(Map::from_iter([(
            "watchCheckedAt".to_owned(),
            json!(now + 10_000),
        )]));
        let anchor = Instant::now().checked_sub(Duration::from_secs(70));
        *h.client.watch_steady.lock() = anchor;
        let held = h.client.saved.lock();
        let client = h.client.clone();
        let checker = std::thread::spawn(move || client.check_watch(now_ms()));
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline && *h.client.watch_steady.lock() == anchor {
            std::thread::yield_now();
        }
        let steady = h.client.steady_since_check_ms();
        let lapsed = matches!(
            held.check_watch(now_ms(), Some(steady)),
            WatchCheck::Ended(_)
        );
        drop(held);
        let _ = checker.join();
        assert!(
            lapsed,
            "the uploader saw a fresh anchor with the old counted time and admitted a post past the deadline"
        );
        assert_eq!(h.poster.posts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn starting_a_watch_turns_sharing_on_for_its_days_and_tells_its_listeners() {
        let _serial = consent::TEST_PERIOD.lock();
        static HEARD: AtomicUsize = AtomicUsize::new(0);
        static LISTENING: std::sync::Once = std::sync::Once::new();
        LISTENING.call_once(|| on_watch_change(|| _ = HEARD.fetch_add(1, Ordering::SeqCst)));
        let h = harness(false);
        let heard = HEARD.load(Ordering::SeqCst);
        let before = now_ms();
        h.client.start_watch("FB-9", 30);
        assert!(h.client.is_sharing());
        assert!(consent::consent_now().is_some());
        let (report, until, turned_on) = h.client.watch_status().expect("watching");
        assert_eq!(report, "FB-9");
        assert!(turned_on);
        assert!(until >= before + WATCH_DAYS * DAY_MS && until <= now_ms() + WATCH_DAYS * DAY_MS);
        assert_eq!(h.client.saved_number("sharingUntil"), Some(until));
        assert!(HEARD.load(Ordering::SeqCst) > heard);
        let heard = HEARD.load(Ordering::SeqCst);
        h.client.stop_watch();
        assert!(!h.client.is_sharing());
        assert!(HEARD.load(Ordering::SeqCst) > heard);
        let kept = harness(true);
        kept.client.start_watch("FB-10", 14);
        assert_eq!(
            kept.client
                .watch_status()
                .map(|(_, _, turned_on)| turned_on),
            Some(false)
        );
        assert_eq!(kept.client.saved_number("sharingUntil"), None);
        kept.client.stop_watch();
        assert!(kept.client.is_sharing());
    }

    #[test]
    fn stopping_a_watch_turns_off_the_sharing_it_turned_on_without_an_ended_notice() {
        let _serial = consent::TEST_PERIOD.lock();
        let now = now_ms();
        let h = watch_harness(now - 1_000, now + 60_000);
        assert_eq!(
            h.client.watch_status(),
            Some(("FB-1".to_owned(), now + 60_000, true))
        );
        h.client.stop_watch();
        assert!(!h.client.is_sharing());
        assert!(consent::consent_now().is_none());
        assert_eq!(h.client.watch_status(), None);
        assert_eq!(h.client.saved_text("watchEndedNotice"), None);
    }

    #[test]
    fn the_watch_timer_never_blocks_the_worker_on_its_own_full_channel() {
        let _serial = consent::TEST_PERIOD.lock();
        let now = now_ms();
        let mut h = watch_harness(now - 1_000, now + 60_000);
        set_current(Some(h.client.clone()));
        schedule_watch_check(&h.client);
        while let Ok(message) = h._messages.try_recv() {
            h.worker.handle(message);
        }
        for timer in &mut h.worker.timers {
            timer.due = Instant::now();
        }
        while h.client.tx.try_send(Msg::Flush(None)).is_ok() {}
        let messages = std::mem::replace(&mut h._messages, mpsc::sync_channel(1).1);
        let (done, finished) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            h.worker.run_due();
            let _ = done.send(());
            h
        });
        let finished = finished.recv_timeout(Duration::from_secs(60)).is_ok();
        while messages.try_recv().is_ok() {}
        let _ = worker.join();
        set_current(None);
        assert!(finished);
    }

    #[test]
    fn a_stale_reader_never_erases_the_current_period_post_stats() {
        let _serial = consent::TEST_PERIOD.lock();
        let h = harness(true);
        let stale = consent::consent_now();
        h.client.replace_install_id();
        let current = consent::consent_now();
        assert_ne!(stale, current);
        let epoch = consent::consent_epoch();
        h.client.note_post(&epoch, 120, false);
        assert_eq!(h.client.take_post_stats(stale.as_ref()), (0, 0, 0));
        assert_eq!(h.client.take_post_stats(None), (0, 0, 0));
        assert_eq!(h.client.take_post_stats(current.as_ref()), (120, 1, 0));
        assert_eq!(h.client.take_post_stats(current.as_ref()), (0, 0, 0));
    }

    #[test]
    fn the_hourly_byte_count_never_goes_out_under_a_later_period() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(true);
        queue_event(&mut h, "translate_used");
        let first = consent::consent_now();
        let client = h.client.clone();
        h.client.every(Duration::ZERO, None, move || {
            client.replace_install_id();
        });
        let seen = Arc::new(Mutex::new(None));
        let record = seen.clone();
        h.client
            .every_with_local_reading(Duration::ZERO, None, move |_, bytes, consent| {
                *record.lock() = Some((bytes, consent));
            });
        h.worker.take_added();
        h.worker.run_due();
        let (bytes, consent) = seen.lock().clone().expect("hook ran");
        assert!(bytes == 0 || consent == first);
    }

    fn with_a_full_queue(
        call: impl FnOnce(&Client) + Send + 'static,
        check: impl FnOnce(&mut Harness),
    ) {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(true);
        while h.client.tx.try_send(Msg::Flush(None)).is_ok() {}
        let client = h.client.clone();
        let (done, finished) = mpsc::channel();
        let caller = std::thread::spawn(move || {
            call(&client);
            let _ = done.send(());
        });
        let returned = finished.recv_timeout(Duration::from_secs(60)).is_ok();
        while h._messages.try_recv().is_ok() {}
        let _ = caller.join();
        assert!(returned, "the caller waited for a full queue");
        check(&mut h);
    }

    #[test]
    fn a_full_queue_never_holds_a_caller_past_its_limit() {
        with_a_full_queue(
            |client| {
                assert!(!client.persist_now(Duration::from_millis(20)));
                assert!(client.local_reading().is_none());
                assert_eq!(client.dev_state().queued_events, 0);
            },
            |_| {},
        );
    }

    #[test]
    fn a_session_end_that_misses_its_limit_says_so() {
        with_a_full_queue(|client| assert!(!client.end_session()), |_| {});
    }

    #[test]
    fn a_full_queue_loses_no_timer_and_no_first_upload_and_counts_no_lost_event() {
        with_a_full_queue(
            |client| {
                client.every(Duration::ZERO, None, || {});
                client.rescheduling(Duration::ZERO, || None);
                client.every_with_local_reading(Duration::ZERO, None, |_, _, _| {});
                client.schedule(Duration::from_secs(2));
            },
            |h| {
                assert!(h.worker.flush_due.is_none());
                h.worker.take_added();
                assert_eq!(h.worker.timers.len(), 3);
                assert!(h.worker.flush_due.is_some());
                assert_eq!(h.client.dropped_full.load(Ordering::Relaxed), 0);
            },
        );
    }

    #[test]
    fn a_timer_added_while_the_worker_sleeps_still_runs() {
        let _serial = consent::TEST_PERIOD.lock();
        let Harness {
            _dir,
            client,
            worker,
            _messages: messages,
            ..
        } = harness(false);
        let running = std::thread::spawn(move || worker.run(messages));
        let asked = client.ask_by(Msg::State, Instant::now() + Duration::from_secs(60));
        assert!(asked.is_some());
        std::thread::sleep(Duration::from_millis(50));
        let (ran, waiting) = mpsc::channel();
        client.every(Duration::ZERO, None, move || {
            let _ = ran.send(());
        });
        let fired = waiting.recv_timeout(Duration::from_secs(60)).is_ok();
        client.shutdown_within(Duration::from_secs(60));
        running.join().unwrap();
        assert!(fired, "nothing woke the sleeping worker");
    }

    #[test]
    fn stop_within_returns_when_the_command_channel_is_full() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(false);
        set_current(Some(h.client.clone()));
        while h.client.tx.try_send(Msg::Flush(None)).is_ok() {}
        let messages = std::mem::replace(&mut h._messages, mpsc::sync_channel(1).1);
        let wait = Duration::from_millis(20);
        let scope = crate::scope::Carried::here();
        let (done, finished) = mpsc::channel();
        let stopper = std::thread::spawn(move || {
            scope.run(|| {
                let started = Instant::now();
                let stopped = stop_within(wait);
                let _ = done.send((stopped, started.elapsed()));
            });
        });
        let result = finished.recv_timeout(Duration::from_secs(60));
        let mut drained = 0usize;
        while messages.try_recv().is_ok() {
            drained += 1;
        }
        let _ = stopper.join();
        set_current(None);
        let (stopped, elapsed) = result.expect("stop_within blocked on a full channel");
        assert!(!stopped);
        assert!(elapsed >= wait);
        assert_eq!(drained, CHANNEL_CAPACITY);
        assert!(client().is_none());
    }

    #[test]
    fn shutdown_within_returns_when_the_worker_never_acknowledges_shutdown() {
        let _serial = consent::TEST_PERIOD.lock();
        let mut h = harness(false);
        let messages = std::mem::replace(&mut h._messages, mpsc::sync_channel(1).1);
        let client = h.client.clone();
        let wait = Duration::from_millis(20);
        let (done, finished) = mpsc::channel();
        let stopper = std::thread::spawn(move || {
            let started = Instant::now();
            let stopped = client.shutdown_within(wait);
            let _ = done.send((stopped, started.elapsed()));
        });
        let result = finished.recv_timeout(Duration::from_secs(60));
        let mut saw_shutdown = false;
        while let Ok(message) = messages.try_recv() {
            if matches!(message, Msg::Shutdown(_)) {
                saw_shutdown = true;
            }
        }
        let _ = stopper.join();
        let (stopped, elapsed) = result.expect("shutdown_within blocked waiting for ack");
        assert!(!stopped);
        assert!(elapsed >= wait);
        assert!(saw_shutdown);
    }
}
