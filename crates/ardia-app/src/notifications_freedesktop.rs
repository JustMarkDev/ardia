use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::channel::{mpsc as async_mpsc, oneshot};
use futures_lite::StreamExt;
use oo7::zbus;
use oo7::zbus::zvariant::{Structure, Value};
use parking_lot::{Condvar, Mutex};

#[cfg(test)]
use super::MAX_PENDING;
use super::has_pending_capacity;
use super::{
    IconPosted, NotificationResponse, Notifier, PostCancellation, PostDone, PostReport, Responder,
    RichNotification,
};
pub use super::{MAX_BODY_BYTES, MAX_TITLE_BYTES, cut, shown_body};

pub const DESTINATION: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";
pub const INTERFACE: &str = "org.freedesktop.Notifications";
pub const MAX_TRACKED: usize = 64;
pub const MAX_EARLY: usize = 16;
const EVICTION_WAIT: Duration = Duration::from_millis(250);
const WITHDRAWAL_SHUTDOWN_WAIT: Duration = Duration::from_millis(200);
const CLOSED_BY_USER: u32 = 2;
const CALL_WAIT: Duration = Duration::from_secs(5);
const PORTAL_DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_INTERFACE: &str = "org.freedesktop.portal.Notification";
const ACTIVATION_WAIT: Duration = Duration::from_secs(5);
const CLOSE_ATTEMPTS: usize = 3;
const MAX_ICON_BYTES: u64 = 1024 * 1024;
static NEXT_ACTION: AtomicU32 = AtomicU32::new(1);
static NEXT_PORTAL_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_WITHDRAWAL: AtomicU64 = AtomicU64::new(1);

fn dbus_text(text: &str, max: usize) -> String {
    cut(&text.replace('\0', ""), max)
}

fn desktop_entry() -> String {
    ardia_ui::window::WindowClass::Main.app_id()
}

pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let entity = match c {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&apos;",
            c => {
                if out.len() + c.len_utf8() > MAX_BODY_BYTES {
                    break;
                }
                out.push(c);
                continue;
            }
        };
        if out.len() + entity.len() > MAX_BODY_BYTES {
            break;
        }
        out.push_str(entity);
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    id: String,
    server: u32,
    dismissible: bool,
    info: Vec<(String, String)>,
    eligible: bool,
    closing: bool,
    clicked: bool,
    action: String,
    activation: Option<(Instant, String)>,
    since: Instant,
}

impl Shown {
    fn withdraw(&mut self) {
        self.eligible = false;
        self.closing = true;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signal {
    Activation(Instant, String),
    Action(String, Option<String>),
    Closed(u32),
}

impl Signal {
    fn matches(&self, expected: &str) -> bool {
        match self {
            Self::Action(action, _) => action == expected,
            _ => true,
        }
    }
}

#[derive(Default)]
pub struct Tracked {
    shown: VecDeque<Shown>,
    withdrawals: HashMap<u32, String>,
    closing_requests: HashMap<u32, u64>,
    early: VecDeque<(u32, Signal)>,
    posting: Option<(Option<u32>, String)>,
}

impl Tracked {
    pub fn forget_all(&mut self) {
        self.shown.clear();
        self.withdrawals.clear();
        self.closing_requests.clear();
        self.finish_post();
    }

    fn begin_post(&mut self, server: Option<u32>, action: &str) {
        self.posting = Some((server, action.to_owned()));
    }

    fn finish_post(&mut self) {
        self.posting = None;
        self.early.clear();
    }

    pub fn server_of(&self, id: &str) -> Option<u32> {
        self.shown
            .iter()
            .rev()
            .find(|s| s.id == id && !s.closing)
            .map(|s| s.server)
    }

    fn demote_eviction_candidate(&mut self, server: u32) {
        if let Some(entry) = self.shown.iter_mut().find(|entry| entry.server == server) {
            entry.since = Instant::now();
        }
    }

    fn defer_withdrawal(&mut self, server: u32) {
        if let Some(index) = self.shown.iter().position(|entry| entry.server == server)
            && let Some(entry) = self.shown.remove(index)
        {
            self.withdrawals.insert(server, entry.id);
        }
    }

    #[cfg(test)]
    fn add(
        &mut self,
        id: &str,
        server: u32,
        dismissible: bool,
        info: Vec<(String, String)>,
        eligible: bool,
    ) -> Option<NotificationResponse> {
        self.add_post(Shown {
            id: id.to_owned(),
            server,
            dismissible,
            info,
            eligible,
            closing: false,
            clicked: false,
            action: String::new(),
            activation: None,
            since: Instant::now(),
        })
    }

    fn add_post(&mut self, shown: Shown) -> Option<NotificationResponse> {
        let server = shown.server;
        self.forget_server(server);
        if shown.closing {
            self.withdrawals.insert(server, shown.id);
            return None;
        }
        if let Some(previous) = self.server_of(&shown.id) {
            self.defer_withdrawal(previous);
        }
        self.shown.push_back(shown);
        let early: Vec<_> = self.early.drain(..).collect();
        let mut answered = None;
        for (heard, signal) in early {
            if heard == server {
                let response = self.apply_signal(server, signal);
                answered = answered.or(response);
            }
        }
        answered
    }

    fn suppress(&mut self, ids: &[String]) {
        for shown in &mut self.shown {
            if ids.contains(&shown.id) {
                shown.withdraw();
            }
        }
    }

    fn closing_servers(&self, ids: Option<&HashSet<String>>) -> Vec<u32> {
        self.shown
            .iter()
            .filter(|shown| shown.closing && ids.is_none_or(|ids| ids.contains(&shown.id)))
            .map(|shown| shown.server)
            .chain(
                self.withdrawals
                    .iter()
                    .filter(|(_, id)| ids.is_none_or(|ids| ids.contains(*id)))
                    .map(|(server, _)| *server),
            )
            .collect()
    }

    fn replacement_needs_withdrawal_slot(&self, id: &str) -> bool {
        self.withdrawals.len() >= MAX_TRACKED && self.server_of(id).is_some()
    }

    fn forget_server(&mut self, server: u32) {
        self.shown.retain(|shown| shown.server != server);
        self.withdrawals.remove(&server);
        self.closing_requests.remove(&server);
    }

    pub fn response(&mut self, server: u32, signal: Signal) -> Option<NotificationResponse> {
        if self.withdrawals.contains_key(&server) {
            if matches!(signal, Signal::Closed(_)) {
                self.forget_server(server);
            }
            return None;
        }
        let matches = |shown: &Shown| shown.server == server && signal.matches(&shown.action);
        if self.shown.iter().any(matches) {
            return self.apply_signal(server, signal);
        }
        if self.posting.as_ref().is_some_and(|(expected, action)| {
            expected.is_none_or(|expected| server == expected) && signal.matches(action)
        }) {
            self.early.push_back((server, signal));
            if self.early.len() > MAX_EARLY {
                self.early.pop_front();
            }
        }
        None
    }

    fn apply_signal(&mut self, server: u32, signal: Signal) -> Option<NotificationResponse> {
        let at = self
            .shown
            .iter()
            .position(|shown| shown.server == server && signal.matches(&shown.action))?;
        let shown = &mut self.shown[at];
        if let Signal::Closed(reason) = signal {
            let shown = self.shown.remove(at)?;
            self.closing_requests.remove(&server);
            return (reason == CLOSED_BY_USER
                && shown.eligible
                && !shown.clicked
                && shown.dismissible)
                .then(|| NotificationResponse {
                    id: shown.id,
                    action: "close".into(),
                    activation_token: None,
                    info: shown.info,
                });
        }
        if !shown.eligible || shown.clicked {
            return None;
        }
        let token = match signal {
            Signal::Activation(received, token) => {
                if let Some(token) = valid_token(token) {
                    shown.activation = Some((received, token));
                }
                return None;
            }
            Signal::Action(_, token) => token,
            Signal::Closed(_) => unreachable!(),
        };
        shown.clicked = true;
        Some(NotificationResponse {
            id: shown.id.clone(),
            action: "click".into(),
            activation_token: token.or_else(|| {
                shown
                    .activation
                    .take()
                    .filter(|(at, _)| at.elapsed() < ACTIVATION_WAIT)
                    .map(|(_, token)| token)
            }),
            info: shown.info.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Backend {
    #[default]
    Desktop,
    Portal,
}

impl Backend {
    const ALL: [Self; 2] = [Self::Desktop, Self::Portal];

    fn other(self) -> Self {
        match self {
            Self::Desktop => Self::Portal,
            Self::Portal => Self::Desktop,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Desktop => 0,
            Self::Portal => 1,
        }
    }

    fn endpoint(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Desktop => (DESTINATION, PATH, INTERFACE),
            Self::Portal => (PORTAL_DESTINATION, PORTAL_PATH, PORTAL_INTERFACE),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Service {
    backend: Backend,
    owner: Option<String>,
    markup: Option<bool>,
    portal_version: Option<u32>,
}

fn portal_id(id: u32) -> String {
    format!("ardia-{}-{id}", std::process::id())
}

#[derive(Default)]
struct BackendState {
    tracked: Mutex<Tracked>,
    service: Mutex<Service>,
}

struct Shared {
    states: [BackendState; 2],
    preferred: Mutex<Backend>,
    responder: Option<Responder>,
    bus: Option<String>,
    withdrawal_backoff: Duration,
}

async fn bus_of(address: Option<&str>) -> zbus::Result<zbus::Connection> {
    match address {
        Some(address) => zbus::connection::Builder::address(address)?.build().await,
        None => zbus::Connection::session().await,
    }
}

impl Shared {
    fn state(&self, backend: Backend) -> &BackendState {
        &self.states[backend.index()]
    }

    fn active_count(&self) -> usize {
        self.states
            .iter()
            .map(|state| state.tracked.lock().shown.len())
            .sum()
    }

    fn adopt(&self, backend: Backend, owner: Option<String>) {
        let state = self.state(backend);
        let mut known = state.service.lock();
        if known.owner != owner {
            state.tracked.lock().forget_all();
            *known = Service {
                backend,
                owner,
                markup: None,
                portal_version: None,
            };
        }
        if known.owner.is_some() {
            *self.preferred.lock() = backend;
        }
    }

    fn answer(&self, response: NotificationResponse) {
        if let Some(responder) = &self.responder {
            responder(response);
        }
    }
}

enum Job {
    Show(RichNotification, Option<PostDone>, Arc<PostCancellation>),
    Remove(HashSet<String>),
}

impl Job {
    fn rejected(self) {
        if let Self::Show(_, Some(done), _) = self {
            done(PostReport {
                failed: true,
                ..PostReport::default()
            });
        }
    }
}

#[derive(Default)]
struct Pending {
    posts: VecDeque<crate::counted::Counted<QueuedJob>>,
    removals: Option<crate::counted::Counted<QueuedJob>>,
    posting: Option<(String, Option<u64>, Arc<PostCancellation>)>,
    withdrawal_started: [u64; 2],
    withdrawal_completed: [u64; 2],
    closed: bool,
}

#[derive(Default)]
struct PostWait {
    waited: [bool; 2],
    pending: Option<(Capacity, u64)>,
}

#[derive(Clone, Copy)]
enum Capacity {
    Withdrawals(Backend),
    Shown(Backend),
}

impl Capacity {
    fn backend(self) -> Backend {
        match self {
            Self::Withdrawals(backend) | Self::Shown(backend) => backend,
        }
    }

    fn is_full(self, shared: &Shared) -> bool {
        match self {
            Self::Withdrawals(backend) => {
                shared.state(backend).tracked.lock().withdrawals.len() >= MAX_TRACKED
            }
            Self::Shown(_) => shared.active_count() >= MAX_TRACKED,
        }
    }
}

struct QueuedJob {
    job: Job,
    wait: PostWait,
}

impl QueuedJob {
    fn id(&self) -> &str {
        let Job::Show(note, _, _) = &self.job else {
            unreachable!();
        };
        &note.id
    }
}

#[derive(Default)]
struct JobQueue {
    pending: Mutex<Pending>,
    ready: Condvar,
}

impl JobQueue {
    fn push(&self, post: Job) {
        let mut pending = self.pending.lock();
        if !has_pending_capacity(pending.posts.len()) {
            drop(pending);
            post.rejected();
        } else {
            pending
                .posts
                .push_back(crate::counted::Counted::new(QueuedJob {
                    job: post,
                    wait: PostWait::default(),
                }));
            self.ready.notify_one();
        }
    }

    fn next_withdrawal_generation(&self, backend: Backend) -> u64 {
        self.pending.lock().withdrawal_started[backend.index()] + 1
    }

    fn withdrawal_started(&self, backend: Backend) -> u64 {
        let mut pending = self.pending.lock();
        let started = &mut pending.withdrawal_started[backend.index()];
        *started += 1;
        *started
    }

    fn withdrawal_finished(&self, backend: Backend, generation: u64) {
        let mut pending = self.pending.lock();
        let completed = &mut pending.withdrawal_completed[backend.index()];
        *completed = (*completed).max(generation);
        self.ready.notify_one();
    }

    fn withdrawal_slot_freed(&self) {
        let _pending = self.pending.lock();
        self.ready.notify_one();
    }

    fn flush_withdrawals(&self, generations: [u64; 2]) {
        let deadline = Instant::now() + WITHDRAWAL_SHUTDOWN_WAIT;
        let mut pending = self.pending.lock();
        while pending
            .withdrawal_completed
            .iter()
            .zip(generations)
            .any(|(&completed, requested)| completed < requested)
        {
            if self.ready.wait_until(&mut pending, deadline).timed_out() {
                break;
            }
        }
    }

    fn defer(&self, job: Job, wait: PostWait) {
        let mut pending = self.pending.lock();
        if let Job::Show(_, _, cancelled) = &job
            && cancelled.cancelled()
        {
            drop(pending);
            if let Job::Show(_, Some(done), cancelled) = job
                && !cancelled.explicitly_cancelled()
            {
                done(PostReport::default());
            }
            return;
        }
        if pending.closed || !has_pending_capacity(pending.posts.len()) {
            drop(pending);
            job.rejected();
        } else {
            pending
                .posts
                .push_front(crate::counted::Counted::new(QueuedJob { job, wait }));
        }
    }

    fn cancel_queued_post(&self, id: &str, token: u64) -> bool {
        let mut pending = self.pending.lock();
        let index = pending.posts.iter().position(|job| {
            matches!(&job.get().job, Job::Show(note, _, _) if note.id == id && note.post_token() == Some(token))
        });
        if index
            .and_then(|index| pending.posts.remove(index))
            .is_some()
        {
            self.ready.notify_one();
            return true;
        }
        pending
            .posting
            .as_ref()
            .is_some_and(|(active_id, active_token, cancellation)| {
                active_id == id && *active_token == Some(token) && cancellation.cancel()
            })
    }

    fn remove(&self, shared: &Shared, ids: &[String]) {
        let mut pending = self.pending.lock();
        let (cancelled, remaining): (VecDeque<_>, VecDeque<_>) = pending
            .posts
            .drain(..)
            .partition(|post| ids.iter().any(|id| id == post.get().id()));
        pending.posts = remaining;
        let posting = pending.posting.as_ref();
        if let Some((id, _, cancelled)) = posting
            && ids.contains(id)
        {
            cancelled.remove();
        }
        let mut relevant: HashSet<_> = ids
            .iter()
            .filter(|id| posting.is_some_and(|(posting, _, _)| posting == *id))
            .cloned()
            .collect();
        for state in &shared.states {
            let mut tracked = state.tracked.lock();
            tracked.suppress(ids);
            relevant.extend(
                tracked
                    .shown
                    .iter()
                    .map(|shown| &shown.id)
                    .chain(tracked.withdrawals.values())
                    .filter(|id| ids.contains(*id))
                    .cloned(),
            );
        }
        if !relevant.is_empty() {
            if let Some(removals) = pending.removals.as_mut()
                && let Job::Remove(ids) = &mut removals.get_mut().job
            {
                ids.extend(relevant);
            } else {
                pending.removals = Some(crate::counted::Counted::new(QueuedJob {
                    job: Job::Remove(relevant),
                    wait: PostWait::default(),
                }));
            }
            self.ready.notify_one();
        }
        if !cancelled.is_empty() {
            self.ready.notify_one();
        }
        drop(pending);
        for job in cancelled {
            job.run(|queued| {
                if let Job::Show(_, Some(done), _) = queued.job {
                    done(PostReport::default());
                }
            });
        }
    }

    fn next(&self, shared: &Shared) -> Option<crate::counted::Counted<QueuedJob>> {
        let mut pending = self.pending.lock();
        pending.posting = None;
        loop {
            if let Some(removals) = pending.removals.take() {
                return Some(removals);
            }
            let mut blocked = HashSet::new();
            let index = pending.posts.iter().position(|post| {
                if !pending.closed
                    && post
                        .get()
                        .wait
                        .pending
                        .is_some_and(|(capacity, generation)| {
                            pending.withdrawal_completed[capacity.backend().index()] < generation
                                && capacity.is_full(shared)
                        })
                {
                    blocked.insert(post.get().id());
                    return false;
                }
                !blocked.contains(post.get().id())
            });
            if let Some(post) = index.and_then(|index| pending.posts.remove(index)) {
                if let Job::Show(note, _, cancelled) = &post.get().job {
                    pending.posting = Some((note.id.clone(), note.post_token(), cancelled.clone()));
                }
                return Some(post);
            }
            if pending.closed {
                return None;
            }
            self.ready.wait(&mut pending);
        }
    }

    fn close(&self) {
        self.pending.lock().closed = true;
        self.ready.notify_one();
    }
}

pub struct DesktopNotifications {
    shared: Arc<Shared>,
    jobs: Mutex<Option<Arc<JobQueue>>>,
}

impl Drop for DesktopNotifications {
    fn drop(&mut self) {
        if let Some(jobs) = self.jobs.get_mut() {
            jobs.close();
        }
    }
}

impl Default for DesktopNotifications {
    fn default() -> Self {
        DesktopNotifications::answering(None, None)
    }
}

fn within_call_wait<T>(work: impl std::future::Future<Output = T>) -> Option<T> {
    async_io::block_on(within_wait(CALL_WAIT, work))
}

async fn within_wait<T>(wait: Duration, work: impl std::future::Future<Output = T>) -> Option<T> {
    futures_lite::future::or(async { Some(work.await) }, async {
        async_io::Timer::after(wait).await;
        None
    })
    .await
}

fn run<T>(work: impl std::future::Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    within_call_wait(work).unwrap_or_else(|| {
        Err(zbus::Error::Failure(
            "the notification service didn't answer".into(),
        ))
    })
}

async fn close(
    connection: &zbus::Connection,
    backend: Backend,
    owner: &str,
    server: u32,
) -> zbus::Result<()> {
    let (_, path, iface) = backend.endpoint();
    let reply = match backend {
        Backend::Desktop => {
            connection
                .call_method(
                    Some(owner),
                    path,
                    Some(iface),
                    "CloseNotification",
                    &(server,),
                )
                .await
        }
        Backend::Portal => {
            connection
                .call_method(
                    Some(owner),
                    path,
                    Some(iface),
                    "RemoveNotification",
                    &(portal_id(server),),
                )
                .await
        }
    };
    match reply {
        Ok(_) => Ok(()),
        Err(zbus::Error::MethodError(name, detail, _))
            if backend == Backend::Desktop
                && ((name.as_str() == "org.freedesktop.DBus.Error.Failed"
                    && detail.as_deref().is_none_or(str::is_empty))
                    || name.as_str() == "org.freedesktop.Notifications.InvalidNotification") =>
        {
            Ok(())
        }
        Err(problem) => Err(problem),
    }
}

async fn service_owner(connection: &zbus::Connection, name: &str) -> zbus::Result<Option<String>> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &(name,),
        )
        .await;
    match reply {
        Ok(reply) => reply.body().deserialize::<String>().map(Some),
        Err(problem) if unavailable(&problem) => Ok(None),
        Err(problem) => Err(problem),
    }
}

fn unavailable(problem: &zbus::Error) -> bool {
    matches!(problem, zbus::Error::MethodError(name, _, _) if matches!(
        name.as_str(),
        "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.AccessDenied"
            | "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.DBus.Error.UnknownInterface"
            | "org.freedesktop.DBus.Error.UnknownObject"
    ))
}

async fn find_owner(
    connection: &zbus::Connection,
    backend: Backend,
    activate: bool,
) -> zbus::Result<Option<String>> {
    let (name, _, _) = backend.endpoint();
    let owner = service_owner(connection, name).await?;
    if owner.is_some() || !activate {
        return Ok(owner);
    }
    match connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "StartServiceByName",
            &(name, 0u32),
        )
        .await
    {
        Ok(_) => service_owner(connection, name).await,
        Err(problem) if unavailable(&problem) => Ok(None),
        Err(problem) => Err(problem),
    }
}

fn valid_token(token: String) -> Option<String> {
    (!token.is_empty() && token.len() <= 4096 && !token.contains('\0')).then_some(token)
}

fn portal_activation(parameters: &[Value<'_>]) -> Option<String> {
    parameters.iter().find_map(|parameter| {
        let token = match parameter {
            Value::Dict(dict) => dict.get::<_, String>(&"activation-token").ok().flatten()?,
            Value::Str(value) => value.to_string(),
            _ => return None,
        };
        valid_token(token)
    })
}

fn parse_signal(backend: Backend, message: &zbus::Message) -> Option<(u32, Signal)> {
    let header = message.header();
    let (_, path, iface) = backend.endpoint();
    if header.path()?.as_str() != path || header.interface()?.as_str() != iface {
        return None;
    }
    match (backend, header.member()?.as_str()) {
        (Backend::Desktop, "ActionInvoked") => {
            let (server, action) = message.body().deserialize::<(u32, String)>().ok()?;
            (action == "default").then_some((server, Signal::Action(action, None)))
        }
        (Backend::Desktop, "NotificationClosed") => {
            let (server, reason) = message.body().deserialize::<(u32, u32)>().ok()?;
            Some((server, Signal::Closed(reason)))
        }
        (Backend::Desktop, "ActivationToken") => {
            let (server, token) = message.body().deserialize::<(u32, String)>().ok()?;
            Some((server, Signal::Activation(Instant::now(), token)))
        }
        (Backend::Portal, "ActionInvoked") => {
            let body = message.body();
            let (id, action, parameters) = body
                .deserialize::<(String, String, Vec<Value<'_>>)>()
                .ok()?;
            let (_, server) = id.rsplit_once('-')?;
            let server = server.parse::<u32>().ok()?;
            (action.starts_with("open-") && id == portal_id(server)).then(|| {
                (
                    server,
                    Signal::Action(action, portal_activation(&parameters)),
                )
            })
        }
        _ => None,
    }
}

const SIGNAL_RULES: [&str; 4] = [
    "type='signal',interface='org.freedesktop.Notifications',path='/org/freedesktop/Notifications'",
    "type='signal',interface='org.freedesktop.portal.Notification',path='/org/freedesktop/portal/desktop'",
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.Notifications'",
    "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.portal.Desktop'",
];

async fn bus_match(connection: &zbus::Connection, method: &str, rule: &str) -> zbus::Result<()> {
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            method,
            &(rule,),
        )
        .await?;
    Ok(())
}

fn owner_changed(shared: &Shared, message: &zbus::Message) -> bool {
    let header = message.header();
    if header.sender().map(|sender| sender.as_str()) != Some("org.freedesktop.DBus")
        || header.interface().map(|interface| interface.as_str()) != Some("org.freedesktop.DBus")
        || header.member().map(|member| member.as_str()) != Some("NameOwnerChanged")
    {
        return false;
    }
    if let Ok((name, old, new)) = message.body().deserialize::<(String, String, String)>() {
        for backend in Backend::ALL {
            let state = shared.state(backend);
            let mut service = state.service.lock();
            if name == backend.endpoint().0
                && service.owner.as_deref() == Some(old.as_str())
                && old != new
            {
                state.tracked.lock().forget_all();
                service.owner = None;
                service.markup = None;
                service.portal_version = None;
            }
        }
    }
    true
}

fn listen(shared: &Arc<Shared>, connection: &zbus::Connection) -> zbus::Result<Arc<AtomicBool>> {
    let stream = zbus::MessageStream::from(connection);
    for (index, rule) in SIGNAL_RULES.iter().enumerate() {
        if let Err(problem) = run(bus_match(connection, "AddMatch", rule)) {
            for installed in &SIGNAL_RULES[..index] {
                let _ = run(bus_match(connection, "RemoveMatch", installed));
            }
            return Err(problem);
        }
    }
    let connection = connection.clone();
    let heard = shared.clone();
    let active = Arc::new(AtomicBool::new(true));
    let listening = active.clone();
    std::thread::Builder::new()
        .name("ardia-notification-responses".into())
        .spawn(move || {
            async_io::block_on(async {
                let mut stream = stream;
                while let Some(Ok(message)) = stream.next().await {
                    if owner_changed(&heard, &message) {
                        continue;
                    }
                    let response = Backend::ALL.into_iter().find_map(|backend| {
                        let (server, signal) = parse_signal(backend, &message)?;
                        let state = heard.state(backend);
                        let service = state.service.lock();
                        let header = message.header();
                        let sender = header.sender()?.as_str();
                        if service.owner.as_deref() != Some(sender) {
                            return None;
                        }
                        state.tracked.lock().response(server, signal)
                    });
                    if let Some(response) = response {
                        heard.answer(response);
                    }
                }
            });
            for rule in SIGNAL_RULES {
                let _ = run(bus_match(&connection, "RemoveMatch", rule));
            }
            listening.store(false, Ordering::Release);
        })
        .map_err(|problem| zbus::Error::Failure(problem.to_string()))?;
    Ok(active)
}

async fn markup_capable(connection: &zbus::Connection, owner: &str) -> zbus::Result<bool> {
    let reply = connection
        .call_method(Some(owner), PATH, Some(INTERFACE), "GetCapabilities", &())
        .await?;
    let capabilities = reply.body().deserialize::<Vec<String>>()?;
    Ok(capabilities.iter().any(|c| c == "body-markup"))
}

async fn notification_portal_version(
    connection: &zbus::Connection,
    owner: &str,
) -> zbus::Result<u32> {
    let reply = connection
        .call_method(
            Some(owner),
            PORTAL_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(PORTAL_INTERFACE, "version"),
        )
        .await?;
    u32::try_from(reply.body().deserialize::<zbus::zvariant::OwnedValue>()?)
        .map_err(zbus::Error::from)
}

fn require_silent_portal(
    shared: &Shared,
    connection: &zbus::Connection,
    owner: &str,
) -> zbus::Result<()> {
    let state = shared.state(Backend::Portal);
    let cached = {
        let service = state.service.lock();
        if service.backend == Backend::Portal && service.owner.as_deref() == Some(owner) {
            service.portal_version
        } else {
            None
        }
    };
    let version = match cached {
        Some(version) => version,
        None => {
            let version = run(notification_portal_version(connection, owner))?;
            let mut service = state.service.lock();
            if service.owner.as_deref() == Some(owner) && service.backend == Backend::Portal {
                service.portal_version = Some(version);
            }
            version
        }
    };
    if version < 2 {
        return Err(zbus::Error::Failure(
            "the notification portal cannot guarantee silence".into(),
        ));
    }
    Ok(())
}

fn adopt_service(
    shared: &Shared,
    connection: &zbus::Connection,
    backend: Backend,
    owner: String,
    capabilities: bool,
) -> Service {
    shared.adopt(backend, Some(owner.clone()));
    let state = shared.state(backend);
    let needs_markup =
        capabilities && backend == Backend::Desktop && state.service.lock().markup.is_none();
    if needs_markup && let Ok(markup) = run(markup_capable(connection, &owner)) {
        let mut known = state.service.lock();
        if known.owner.as_deref() == Some(&owner) && known.backend == backend {
            known.markup = Some(markup);
        }
    }
    state.service.lock().clone()
}

fn service_for_post(
    shared: &Shared,
    connection: &zbus::Connection,
    silent: bool,
) -> zbus::Result<Service> {
    let preferred = *shared.preferred.lock();
    let mut failure = None;
    for backend in [preferred, preferred.other()] {
        match run(find_owner(connection, backend, true)) {
            Ok(Some(owner)) => {
                if silent
                    && backend == Backend::Portal
                    && let Err(problem) = require_silent_portal(shared, connection, &owner)
                {
                    failure = Some(problem);
                    continue;
                }
                return Ok(adopt_service(shared, connection, backend, owner, true));
            }
            Ok(None) => shared.adopt(backend, None),
            Err(problem) => failure = Some(problem),
        }
    }
    Err(failure.unwrap_or_else(|| {
        zbus::Error::Failure("no desktop notification service is available".into())
    }))
}

fn icon_bytes(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_ICON_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (!bytes.is_empty() && bytes.len() as u64 <= MAX_ICON_BYTES).then_some(bytes)
}

fn inline_icon(bytes: &[u8]) -> Option<Value<'static>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let fitted = if decoded.width() > 128 || decoded.height() > 128 {
        decoded.thumbnail(128, 128)
    } else {
        decoded
    };
    let rgba = fitted.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(Value::from(Structure::from((
        width as i32,
        height as i32,
        (width * 4) as i32,
        true,
        8i32,
        4i32,
        rgba.into_raw(),
    ))))
}

struct WithdrawalLane {
    deadline: Arc<Mutex<Option<Instant>>>,
    wake: async_mpsc::Sender<crate::counted::Counted<()>>,
}

impl WithdrawalLane {
    fn new() -> (Self, async_mpsc::Receiver<crate::counted::Counted<()>>) {
        let (wake, changes) = async_mpsc::channel(1);
        (
            Self {
                deadline: Arc::default(),
                wake,
            },
            changes,
        )
    }

    fn schedule(&mut self, at: Instant) {
        let mut deadline = self.deadline.lock();
        if deadline.is_none_or(|previous| at < previous) {
            *deadline = Some(at);
            let _ = self.wake.try_send(crate::counted::Counted::new(()));
        }
    }
}

struct Withdrawals {
    lanes: [WithdrawalLane; 2],
    _shutdown: oneshot::Sender<()>,
}

impl Withdrawals {
    fn start(
        shared: Arc<Shared>,
        jobs: Arc<JobQueue>,
        connection: zbus::Connection,
    ) -> std::io::Result<Self> {
        let (desktop, desktop_changes) = WithdrawalLane::new();
        let (portal, portal_changes) = WithdrawalLane::new();
        let desktop_deadline = desktop.deadline.clone();
        let portal_deadline = portal.deadline.clone();
        let (shutdown, stopping) = oneshot::channel();
        crate::counted::thread_under(
            "ardia-notification-withdrawals",
            crate::counted::token(),
            move || {
                async_io::block_on(futures_lite::future::or(
                    async {
                        let _ = stopping.await;
                    },
                    async {
                        futures::future::join(
                            withdrawal_lane(
                                &shared,
                                &jobs,
                                &connection,
                                Backend::Desktop,
                                desktop_deadline,
                                desktop_changes,
                            ),
                            withdrawal_lane(
                                &shared,
                                &jobs,
                                &connection,
                                Backend::Portal,
                                portal_deadline,
                                portal_changes,
                            ),
                        )
                        .await;
                    },
                ))
            },
        )?;
        Ok(Self {
            lanes: [desktop, portal],
            _shutdown: shutdown,
        })
    }

    fn schedule(&mut self, backend: Backend, at: Instant) {
        self.lanes[backend.index()].schedule(at);
    }
}

async fn withdrawal_lane(
    shared: &Shared,
    jobs: &JobQueue,
    connection: &zbus::Connection,
    backend: Backend,
    deadline: Arc<Mutex<Option<Instant>>>,
    mut changes: async_mpsc::Receiver<crate::counted::Counted<()>>,
) {
    loop {
        let (at, due) = {
            let mut deadline = deadline.lock();
            if deadline.is_some_and(|at| at <= Instant::now()) {
                (deadline.take(), true)
            } else {
                (*deadline, false)
            }
        };
        if let Some(at) = at {
            if !due {
                let open =
                    futures_lite::future::or(async { changes.next().await.is_some() }, async {
                        async_io::Timer::at(at).await;
                        true
                    })
                    .await;
                if !open {
                    return;
                }
                continue;
            }
            let generation = jobs.withdrawal_started(backend);
            let state = shared.state(backend);
            let owner = state.service.lock().owner.clone();
            if let Some(owner) = owner {
                withdraw_batch(state, connection, backend, &owner, CLOSE_ATTEMPTS, || {
                    jobs.withdrawal_slot_freed();
                })
                .await;
                if !state.tracked.lock().closing_servers(None).is_empty() {
                    let mut deadline = deadline.lock();
                    deadline.get_or_insert_with(|| Instant::now() + shared.withdrawal_backoff);
                }
            }
            jobs.withdrawal_finished(backend, generation);
        } else if changes.next().await.is_none() {
            return;
        }
    }
}

async fn withdraw_batch(
    state: &BackendState,
    connection: &zbus::Connection,
    backend: Backend,
    owner: &str,
    attempts: usize,
    slot_freed: impl Fn(),
) {
    let claim = NEXT_WITHDRAWAL.fetch_add(1, Ordering::Relaxed);
    let servers = {
        let known = state.service.lock();
        if known.owner.as_deref() != Some(owner) {
            return;
        }
        let mut tracked = state.tracked.lock();
        let servers = tracked.closing_servers(None);
        for &server in &servers {
            tracked.closing_requests.insert(server, claim);
        }
        servers
    };
    let slot_freed = &slot_freed;
    futures::future::join_all(servers.into_iter().map(|server| async move {
        let mut closed = false;
        for attempt in 0..attempts {
            if state.tracked.lock().closing_requests.get(&server) != Some(&claim) {
                return;
            }
            match within_wait(CALL_WAIT, close(connection, backend, owner, server)).await {
                Some(Ok(())) => {
                    closed = true;
                    break;
                }
                None => break,
                Some(Err(_)) if attempt + 1 < attempts => {
                    async_io::Timer::after(Duration::from_millis(100)).await;
                }
                Some(Err(problem)) => {
                    log::debug!("[notifications] a withdrawal will be retried: {problem}");
                }
            }
        }
        {
            let mut tracked = state.tracked.lock();
            if tracked.closing_requests.get(&server) == Some(&claim) {
                tracked.closing_requests.remove(&server);
                if closed {
                    tracked.forget_server(server);
                }
            }
        }
        if closed {
            slot_freed();
        }
    }))
    .await;
}

enum Slot {
    Available,
    Evicted(Backend),
    Closing(Backend),
}

fn reserve_slot(
    shared: &Shared,
    connection: &zbus::Connection,
    id: &str,
    cancelled: &PostCancellation,
) -> zbus::Result<Slot> {
    if shared.active_count() < MAX_TRACKED
        || shared
            .states
            .iter()
            .any(|state| state.tracked.lock().server_of(id).is_some())
    {
        return Ok(Slot::Available);
    }
    if let Some(backend) = Backend::ALL.into_iter().find(|&backend| {
        shared
            .state(backend)
            .tracked
            .lock()
            .shown
            .iter()
            .any(|entry| entry.closing)
    }) {
        return Ok(Slot::Closing(backend));
    }
    let mut candidates = Vec::new();
    for backend in Backend::ALL {
        let state = shared.state(backend);
        let service = state.service.lock();
        let Some(owner) = &service.owner else {
            continue;
        };
        candidates.extend(
            state
                .tracked
                .lock()
                .shown
                .iter()
                .filter(|entry| entry.id != id && !entry.closing)
                .map(|entry| (entry.since, backend, owner.clone(), entry.server)),
        );
    }
    candidates.sort_by_key(|&(since, _, _, _)| since);
    let deadline = Instant::now() + CALL_WAIT;
    for (_, backend, owner, server) in candidates {
        if cancelled.cancelled() || shared.active_count() < MAX_TRACKED {
            return Ok(Slot::Available);
        }
        let tracker = &shared.state(backend).tracked;
        if tracker.lock().withdrawals.len() >= MAX_TRACKED - 1 {
            continue;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let result = async_io::block_on(within_wait(
            remaining.min(EVICTION_WAIT),
            close(connection, backend, &owner, server),
        ));
        let mut tracked = tracker.lock();
        match result {
            Some(Ok(())) => {
                tracked.forget_server(server);
                return Ok(Slot::Available);
            }
            Some(Err(zbus::Error::MethodError(..))) => tracked.demote_eviction_candidate(server),
            _ => {
                tracked.defer_withdrawal(server);
                return Ok(Slot::Evicted(backend));
            }
        }
    }
    if cancelled.cancelled() || shared.active_count() < MAX_TRACKED {
        return Ok(Slot::Available);
    }
    Err(zbus::Error::Failure(
        "no notification tracking slot is available".into(),
    ))
}

fn await_post<T>(
    tracked: &Mutex<Tracked>,
    work: impl std::future::Future<Output = zbus::Result<T>>,
    done: &mut Option<PostDone>,
) -> (Option<zbus::Result<T>>, bool) {
    let mut work = std::pin::pin!(work);
    if let Some(reply) = within_call_wait(work.as_mut()) {
        return (Some(reply), false);
    }
    tracked.lock().finish_post();
    if let Some(done) = done.take() {
        done(PostReport {
            failed: true,
            ..PostReport::default()
        });
    }
    (within_call_wait(work), true)
}

fn post_to(
    shared: &Shared,
    connection: &zbus::Connection,
    service: Service,
    note: &RichNotification,
    cancelled: &PostCancellation,
    done: &mut Option<PostDone>,
    withdrawals: &mut Withdrawals,
) -> zbus::Result<Option<Capacity>> {
    let owner = service
        .owner
        .as_deref()
        .ok_or_else(|| zbus::Error::Failure("notification service disappeared".into()))?;
    let state = shared.state(service.backend);
    let (_, path, iface) = service.backend.endpoint();
    let summary = dbus_text(&note.title, MAX_TITLE_BYTES);
    let body = shown_body(note).replace('\0', "");
    let icon = note.icon.as_deref().and_then(icon_bytes);
    let desktop = service.backend == Backend::Desktop;
    let previous_backend = service.backend.other();
    let previous = shared.state(previous_backend);
    if cancelled.cancelled() {
        return Ok(None);
    }
    if state.tracked.lock().withdrawals.len() >= MAX_TRACKED {
        return Ok(Some(Capacity::Withdrawals(service.backend)));
    }
    if previous
        .tracked
        .lock()
        .replacement_needs_withdrawal_slot(&note.id)
    {
        return Ok(Some(Capacity::Withdrawals(previous_backend)));
    }
    match reserve_slot(shared, connection, &note.id, cancelled)? {
        Slot::Available => {}
        Slot::Evicted(backend) => {
            withdrawals.schedule(backend, Instant::now() + shared.withdrawal_backoff)
        }
        Slot::Closing(backend) => return Ok(Some(Capacity::Shown(backend))),
    }
    if cancelled.cancelled() {
        return Ok(None);
    }
    let portal_server = (!desktop).then(|| NEXT_PORTAL_ID.fetch_add(1, Ordering::Relaxed));
    let action = if shared.responder.is_none() {
        String::new()
    } else if desktop {
        "default".to_owned()
    } else {
        format!("open-{}", NEXT_ACTION.fetch_add(1, Ordering::Relaxed))
    };
    state.tracked.lock().begin_post(portal_server, &action);
    let (posted, copied, late) = match service.backend {
        Backend::Desktop => {
            let body = if service.markup == Some(false) {
                body
            } else {
                escaped(&body)
            };
            let desktop = desktop_entry();
            let mut hints = HashMap::from([("desktop-entry", Value::from(desktop.as_str()))]);
            if note.silent {
                hints.insert("suppress-sound", Value::from(true));
            }
            let image = icon.as_deref().and_then(inline_icon);
            let copied = image.is_some();
            if let Some(image) = image {
                hints.insert("image-data", image);
            }
            let actions = if action.is_empty() {
                &[][..]
            } else {
                &[action.as_str(), "Open"][..]
            };
            let (posted, late) = await_post(
                &state.tracked,
                async {
                    if cancelled.cancelled() {
                        return Err(zbus::Error::Failure("notification post cancelled".into()));
                    }
                    let reply = connection
                        .call_method(
                            Some(owner),
                            path,
                            Some(iface),
                            "Notify",
                            &(
                                "Ardia",
                                0u32,
                                desktop.as_str(),
                                summary.as_str(),
                                body.as_str(),
                                actions,
                                hints,
                                -1i32,
                            ),
                        )
                        .await?;
                    reply.body().deserialize()
                },
                done,
            );
            (posted, copied, late)
        }
        Backend::Portal => {
            let server =
                portal_server.expect("the portal reserves its notification ID before posting");
            let id = portal_id(server);
            let mut hints = HashMap::from([
                ("title", Value::from(summary.as_str())),
                ("body", Value::from(body.as_str())),
            ]);
            if !action.is_empty() {
                hints.insert("default-action", Value::from(action.as_str()));
            }
            if note.silent {
                hints.insert("sound", Value::from("silent"));
            }
            let copied = icon.is_some();
            if let Some(icon) = icon {
                hints.insert(
                    "icon",
                    Value::from(Structure::from(("bytes", Value::from(icon)))),
                );
            }
            let (posted, late) = await_post(
                &state.tracked,
                async {
                    if cancelled.cancelled() {
                        return Err(zbus::Error::Failure("notification post cancelled".into()));
                    }
                    connection
                        .call_method(
                            Some(owner),
                            path,
                            Some(iface),
                            "AddNotification",
                            &(id, hints),
                        )
                        .await?;
                    Ok(server)
                },
                done,
            );
            let posted = posted.or(Some(Ok(server)));
            (posted, copied, late)
        }
    };
    let (answered, superseded, accepted) = {
        let known = state.service.lock();
        let mut tracked = state.tracked.lock();
        if known.owner.as_deref() != Some(owner) || known.backend != service.backend {
            tracked.finish_post();
            return Err(zbus::Error::Failure(
                "notification service changed while posting".into(),
            ));
        }
        let result = match posted {
            Some(result) if !late || result.is_ok() => result,
            _ => Err(zbus::Error::Failure(
                "the notification service didn't answer before cleanup ended".into(),
            )),
        };
        let added = result.map(|server| {
            let superseded = tracked
                .server_of(&note.id)
                .filter(|previous| *previous != server);
            let closing = late || !cancelled.commit();
            let answered = tracked.add_post(Shown {
                id: note.id.clone(),
                server,
                dismissible: note.dismissible,
                info: note.info.clone(),
                eligible: !closing,
                closing,
                clicked: false,
                action,
                activation: None,
                since: Instant::now(),
            });
            (
                answered,
                if closing { Some(server) } else { superseded },
                !closing,
            )
        });
        tracked.finish_post();
        added?
    };
    let icon = if copied {
        IconPosted::Copied
    } else if note.icon.is_some() {
        IconPosted::Rejected(None)
    } else {
        IconPosted::None
    };
    let cross_backend_predecessor = if accepted {
        let mut tracked = previous.tracked.lock();
        tracked
            .server_of(&note.id)
            .inspect(|server| tracked.defer_withdrawal(*server))
    } else {
        None
    };
    if !cancelled.explicitly_cancelled()
        && let Some(done) = done.take()
    {
        done(PostReport {
            icon,
            ..PostReport::default()
        });
    }
    if let Some(response) = answered {
        shared.answer(response);
    }
    if superseded.is_some() {
        withdrawals.schedule(service.backend, Instant::now());
    }
    if cross_backend_predecessor.is_some() {
        withdrawals.schedule(previous_backend, Instant::now());
    }
    Ok(None)
}

fn show(
    shared: &Shared,
    connection: &zbus::Connection,
    note: &RichNotification,
    cancelled: &PostCancellation,
    done: &mut Option<PostDone>,
    withdrawals: &mut Withdrawals,
) -> zbus::Result<Option<Capacity>> {
    let service = service_for_post(shared, connection, note.silent)?;
    let backend = service.backend;
    match post_to(
        shared,
        connection,
        service,
        note,
        cancelled,
        done,
        withdrawals,
    ) {
        Err(problem) if unavailable(&problem) => {
            let fallback = backend.other();
            let Some(owner) = run(find_owner(connection, fallback, true))? else {
                return Err(problem);
            };
            if note.silent && fallback == Backend::Portal {
                require_silent_portal(shared, connection, &owner)?;
            }
            let service = adopt_service(shared, connection, fallback, owner, true);
            post_to(
                shared,
                connection,
                service,
                note,
                cancelled,
                done,
                withdrawals,
            )
        }
        outcome => outcome,
    }
}

fn work(shared: Arc<Shared>, jobs: Arc<JobQueue>) {
    let mut connection: Option<zbus::Connection> = None;
    let mut listener = None;
    let mut withdrawals = None;
    let mut explicit_removals = [0; 2];
    while let Some(queued) = jobs.next(&shared) {
        queued.run(|QueuedJob { job, mut wait }| {
            if connection.as_ref().is_some_and(zbus::Connection::is_closed) {
                withdrawals = None;
                explicit_removals = [0; 2];
                connection = None;
                listener = None;
                for backend in Backend::ALL {
                    shared.adopt(backend, None);
                }
            }
            if connection.is_none() {
                connection = run(bus_of(shared.bus.as_deref()))
                    .inspect_err(|problem| {
                        log::warn!("[notifications] the session bus isn't reachable: {problem}")
                    })
                    .ok();
            }
            if let Some(connection) = &connection
                && listener
                    .as_ref()
                    .is_none_or(|listener: &Arc<AtomicBool>| !listener.load(Ordering::Acquire))
            {
                listener = listen(&shared, connection)
                    .inspect_err(|problem| {
                        log::warn!("[notifications] responses can't be heard: {problem}")
                    })
                    .ok();
            }
            if let Some(connection) = &connection
                && withdrawals.is_none()
            {
                withdrawals = Withdrawals::start(shared.clone(), jobs.clone(), connection.clone())
                    .inspect_err(|problem| {
                        log::warn!("[notifications] withdrawals can't be started: {problem}")
                    })
                    .ok();
            }
            match job {
                Job::Show(note, mut done, cancelled) => {
                    let shown = match (&connection, &mut withdrawals) {
                        (Some(connection), Some(withdrawals)) => {
                            match show(
                                &shared,
                                connection,
                                &note,
                                &cancelled,
                                &mut done,
                                withdrawals,
                            ) {
                                Ok(Some(capacity)) if !wait.waited[capacity.backend().index()] => {
                                    let backend = capacity.backend();
                                    wait.waited[backend.index()] = true;
                                    wait.pending =
                                        Some((capacity, jobs.next_withdrawal_generation(backend)));
                                    if !cancelled.explicitly_cancelled() {
                                        jobs.defer(Job::Show(note, done, cancelled), wait);
                                        withdrawals.schedule(backend, Instant::now());
                                    }
                                    return;
                                }
                                Ok(Some(_)) => Err(zbus::Error::Failure(
                                    "no notification withdrawal slot is available".into(),
                                )),
                                Ok(None) => Ok(()),
                                Err(problem) => Err(problem),
                            }
                        }
                        _ => Err(zbus::Error::Failure(
                            "no session bus or withdrawal worker".into(),
                        )),
                    };
                    if cancelled.explicitly_cancelled() {
                        return;
                    }
                    if let Err(problem) = &shown {
                        log::warn!("[notifications] a notification wasn't shown: {problem}");
                    }
                    if let Some(done) = done {
                        done(PostReport {
                            failed: shown.is_err(),
                            ..PostReport::default()
                        });
                    }
                }
                Job::Remove(ids) => {
                    if let Some(withdrawals) = &mut withdrawals {
                        for backend in Backend::ALL {
                            if !shared
                                .state(backend)
                                .tracked
                                .lock()
                                .closing_servers(Some(&ids))
                                .is_empty()
                            {
                                explicit_removals[backend.index()] =
                                    jobs.next_withdrawal_generation(backend);
                                withdrawals.schedule(backend, Instant::now());
                            }
                        }
                    }
                }
            }
        });
    }
    jobs.flush_withdrawals(explicit_removals);
    drop(withdrawals);
    if let Some(connection) = connection {
        let _ = run(connection.close());
    }
}

impl DesktopNotifications {
    pub(super) fn answering(responder: Option<Responder>, bus: Option<String>) -> Self {
        DesktopNotifications {
            shared: Arc::new(Shared {
                states: Default::default(),
                preferred: Mutex::default(),
                responder,
                bus,
                withdrawal_backoff: CALL_WAIT,
            }),
            jobs: Mutex::new(None),
        }
    }

    fn send(&self, job: Job) {
        let queue = {
            let mut jobs = self.jobs.lock();
            if let Some(queue) = jobs.as_ref() {
                queue.clone()
            } else {
                let queue = Arc::new(JobQueue::default());
                let worker_queue = queue.clone();
                let shared = self.shared.clone();
                let started = crate::counted::thread_under(
                    "ardia-notifications-worker",
                    crate::counted::token(),
                    move || work(shared, worker_queue),
                );
                if let Err(problem) = started {
                    log::warn!("[notifications] notifications can't be shown: {problem}");
                    drop(jobs);
                    job.rejected();
                    return;
                }
                *jobs = Some(queue.clone());
                queue
            }
        };
        queue.push(job);
    }
}

impl Notifier for DesktopNotifications {
    fn post(&self, id: &str, title: &str, body: &str) {
        self.post_rich(&RichNotification {
            id: id.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            ..RichNotification::default()
        });
    }

    fn post_rich(&self, note: &RichNotification) {
        self.send(Job::Show(note.clone(), None, Arc::default()));
    }

    fn post_rich_reporting(&self, note: &RichNotification, done: PostDone) {
        self.send(Job::Show(note.clone(), Some(done), Arc::default()));
    }

    fn cancel_queued_post(&self, id: &str, token: u64) -> bool {
        self.jobs
            .lock()
            .as_ref()
            .is_some_and(|queue| queue.cancel_queued_post(id, token))
    }

    fn remove(&self, ids: &[String]) {
        let queue = self.jobs.lock().clone();
        if let Some(queue) = queue {
            queue.remove(&self.shared, ids);
        }
    }

    fn app_active(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::Backend::{Desktop, Portal};
    use oo7::zbus::zvariant::OwnedValue;

    use super::*;
    use std::sync::mpsc;

    const TIMEOUT_WAIT: Duration = Duration::from_secs(7);
    const SHORT_WAIT: Duration = Duration::from_secs(2);
    const FAST_WAIT: Duration = Duration::from_secs(1);
    const ERR_NOTIFY: &str = "org.freedesktop.Notifications.Failed";
    const ERR_FAILED: &str = "org.freedesktop.DBus.Error.Failed";

    type NotifyCall = (
        String,
        u32,
        String,
        String,
        String,
        Vec<String>,
        HashMap<String, OwnedValue>,
        i32,
    );

    #[derive(Debug)]
    enum Heard {
        Notify {
            summary: String,
            body: String,
            replaces: u32,
            icon: String,
            image: Option<OwnedValue>,
            actions: Vec<String>,
        },
        Close(u32),
        Portal(String),
        RemovePortal(String),
    }

    struct PrivateBus {
        daemon: std::process::Child,
        address: String,
    }

    impl PrivateBus {
        fn start() -> Self {
            use std::io::BufRead;
            let mut daemon = std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("dbus-daemon starts a private bus for this test");
            let mut address = String::new();
            std::io::BufReader::new(daemon.stdout.take().unwrap())
                .read_line(&mut address)
                .expect("the private bus prints its address");
            Self {
                daemon,
                address: address.trim().to_owned(),
            }
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    struct Rx(mpsc::Receiver<Heard>);

    impl Rx {
        fn recv_in(&self, wait: Duration) -> Heard {
            self.0.recv_timeout(wait).unwrap()
        }

        fn recv(&self) -> Heard {
            self.recv_in(CALL_WAIT)
        }

        fn notify(&self) {
            assert!(matches!(self.recv(), Heard::Notify { .. }));
        }

        fn close_in(&self, wait: Duration, server: u32) {
            assert!(matches!(self.recv_in(wait), Heard::Close(id) if id == server));
        }

        fn close(&self, server: u32) {
            self.close_in(CALL_WAIT, server);
        }

        fn portal(&self) -> String {
            match self.recv() {
                Heard::Portal(id) => id,
                other => panic!("expected portal post, got {other:?}"),
            }
        }

        fn remove_portal_in(&self, wait: Duration, expected: &str) {
            assert!(matches!(self.recv_in(wait), Heard::RemovePortal(id) if id == expected));
        }

        fn remove_portal(&self, expected: &str) {
            self.remove_portal_in(CALL_WAIT, expected);
        }

        fn empty(&self) -> bool {
            self.0.try_recv().is_err()
        }
    }

    struct Env {
        bus: PrivateBus,
        notifier: DesktopNotifications,
        heard: Rx,
        clicks: mpsc::Receiver<NotificationResponse>,
    }

    impl Env {
        fn build(bus: PrivateBus, clicking: bool, hearing: mpsc::Receiver<Heard>) -> Self {
            let (tx, clicks) = mpsc::channel();
            let responder: Option<Responder> = if clicking {
                Some(Arc::new(move |response| {
                    let _ = tx.send(response);
                }))
            } else {
                None
            };
            let notifier = DesktopNotifications::answering(responder, Some(bus.address.clone()));
            Self {
                bus,
                notifier,
                heard: Rx(hearing),
                clicks,
            }
        }

        fn single(backend: Backend, clicking: bool) -> Self {
            let bus = PrivateBus::start();
            let (tx, rx) = mpsc::channel();
            start_backend(&bus, backend, tx);
            Self::build(bus, clicking, rx)
        }

        fn both_split() -> (Self, Rx) {
            let env = Self::single(Desktop, false);
            let portal = env.spawn(Portal);
            (env, portal)
        }

        fn both_adopted() -> Self {
            let bus = PrivateBus::start();
            let (tx, rx) = mpsc::channel();
            start_backend(&bus, Desktop, tx.clone());
            start_backend(&bus, Portal, tx);
            let env = Self::build(bus, false, rx);
            env.adopt_all();
            env
        }

        fn spawn(&self, backend: Backend) -> Rx {
            let (tx, rx) = mpsc::channel();
            start_backend(&self.bus, backend, tx);
            Rx(rx)
        }

        fn call(&self, backend: Backend, method: &str) {
            run(async {
                let conn = zbus::connection::Builder::address(self.bus.address.as_str())?
                    .build()
                    .await?;
                let (dest, path, iface) = backend.endpoint();
                conn.call_method(Some(dest), path, Some(iface), method, &())
                    .await?;
                zbus::Result::Ok(())
            })
            .expect("the fake service answers");
        }

        fn post(&self, note: &RichNotification) {
            self.notifier.post_rich(note);
        }

        fn post_desktop(&self, note: &RichNotification) {
            self.post(note);
            self.heard.notify();
        }

        fn post_portal(&self, note: &RichNotification) -> String {
            self.post(note);
            self.heard.portal()
        }

        fn report(&self, note: &RichNotification) -> mpsc::Receiver<PostReport> {
            let (posted, report) = mpsc::channel();
            self.notifier
                .post_rich_reporting(note, Box::new(move |r| posted.send(r).unwrap()));
            report
        }

        fn post_notify(&self, note: &RichNotification, expect_failed: bool) {
            let report = self.report(note);
            self.heard.notify();
            assert_eq!(recv(&report).failed, expect_failed);
        }

        fn remove(&self, ids: &[&str]) {
            let owned: Vec<String> = ids.iter().copied().map(str::to_owned).collect();
            self.notifier.remove(&owned);
        }

        fn tracked(&self, backend: Backend) -> parking_lot::MutexGuard<'_, Tracked> {
            self.notifier.shared.state(backend).tracked.lock()
        }

        fn prefer(&self, backend: Backend) {
            *self.notifier.shared.preferred.lock() = backend;
        }

        fn set_backoff(&mut self, ms: u64) {
            Arc::get_mut(&mut self.notifier.shared)
                .unwrap()
                .withdrawal_backoff = Duration::from_millis(ms);
        }

        fn conn(&self) -> zbus::Connection {
            run(bus_of(Some(&self.bus.address))).unwrap()
        }

        fn adopt(&self, conn: &zbus::Connection, backend: Backend) -> String {
            let owner = run(find_owner(conn, backend, false)).unwrap().unwrap();
            self.notifier.shared.adopt(backend, Some(owner.clone()));
            owner
        }

        fn adopt_all(&self) {
            let conn = self.conn();
            for backend in Backend::ALL {
                self.adopt(&conn, backend);
            }
        }

        fn fill(
            &self,
            backend: Backend,
            range: std::ops::Range<usize>,
            base: u32,
            interactive: bool,
            defer: bool,
        ) {
            let mut t = self.tracked(backend);
            for slot in range {
                let server = base + slot as u32;
                t.add(
                    &slot.to_string(),
                    server,
                    interactive,
                    Vec::new(),
                    interactive,
                );
                if defer {
                    t.defer_withdrawal(server);
                }
            }
        }

        fn adopt_and_fill(&self, backend: Backend, base: u32) -> (zbus::Connection, String) {
            let conn = self.conn();
            let owner = self.adopt(&conn, backend);
            self.fill(backend, 0..MAX_TRACKED, base, true, false);
            (conn, owner)
        }

        fn wait_withdrawals(&self, backend: Backend) {
            wait_until(SHORT_WAIT, || {
                self.tracked(backend).closing_servers(None).is_empty()
            });
        }

        fn wait_capacity(&self) {
            let jobs = self.notifier.jobs.lock().as_ref().unwrap().clone();
            wait_until(SHORT_WAIT, || {
                jobs.pending
                    .lock()
                    .posts
                    .iter()
                    .any(|j| j.get().wait.pending.is_some())
            });
        }

        fn stall_desktop(&self) {
            self.post_portal(&note("first-portal"));
            {
                let mut t = self.tracked(Desktop);
                t.add("stalled", 1200, false, Vec::new(), false);
                t.defer_withdrawal(1200);
            }
            self.call(Desktop, "HoldClose");
            self.remove(&["stalled"]);
            self.heard.close(1200);
        }
    }

    fn note(id: &str) -> RichNotification {
        RichNotification {
            id: id.to_owned(),
            title: "Standup".into(),
            body: "In 5 minutes".into(),
            subtitle: Some("Calendar".into()),
            dismissible: true,
            info: vec![("tabId".into(), "7".into())],
            ..RichNotification::default()
        }
    }

    fn titled(id: &str, title: &str) -> RichNotification {
        let mut n = note(id);
        n.title = title.into();
        n
    }

    fn tokenized(mut n: RichNotification, token: u64) -> RichNotification {
        n.info.push(("postToken".into(), token.to_string()));
        n
    }

    fn silent(mut n: RichNotification) -> RichNotification {
        n.silent = true;
        n
    }

    fn click() -> Signal {
        Signal::Action(String::new(), None)
    }

    fn recv_in<T>(rx: &mpsc::Receiver<T>, wait: Duration) -> T {
        rx.recv_timeout(wait).unwrap()
    }

    fn recv<T>(rx: &mpsc::Receiver<T>) -> T {
        recv_in(rx, CALL_WAIT)
    }

    fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + timeout;
        while !done() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    async fn reply_err(
        conn: &zbus::Connection,
        msg: &zbus::Message,
        err: &str,
        detail: &str,
    ) -> zbus::Result<()> {
        conn.reply_error(&msg.header(), err, &(detail,)).await
    }

    async fn emit_click(
        conn: &zbus::Connection,
        msg: &zbus::Message,
        (path, iface): (&str, &str),
        server: u32,
        action: &str,
    ) -> zbus::Result<()> {
        let sender = msg.header().sender().cloned();
        conn.emit_signal(sender, path, iface, "ActionInvoked", &(server, action))
            .await
    }

    async fn serve_fake_backend(
        backend: Backend,
        address: String,
        heard: mpsc::Sender<Heard>,
        ready: mpsc::Sender<()>,
    ) -> zbus::Result<()> {
        let (dest, path, iface) = backend.endpoint();
        let conn = zbus::connection::Builder::address(address.as_str())?
            .build()
            .await?;
        let mut stream = zbus::MessageStream::from(&conn);
        conn.request_name(dest).await?;
        let _ = ready.send(());
        let (mut next, mut portal_version) = (41u32, 2u32);
        let (mut failed_closes, mut cap_attempts, mut portal_posts) = (0usize, 0, 0);
        let (mut hold_next_close, mut hold_all_closes, mut slow_portal_remove) =
            (false, false, false);
        let (mut deferred, mut deferred_post, mut deferred_close) = (None, None, None);
        let mut held_closes = VecDeque::new();
        while let Some(message) = stream.next().await {
            let Ok(message) = message else { continue };
            let header = message.header();
            if header.message_type() != zbus::message::Type::MethodCall {
                continue;
            }
            let member = header.member().map(|m| m.as_str().to_owned());
            match member.as_deref() {
                Some("Notify") => {
                    let (_, replaces, icon, summary, body, actions, mut hints, _): NotifyCall =
                        message.body().deserialize()?;
                    let click = actions.first().cloned().unwrap_or_default();
                    let (hold_click, hold_post) =
                        (summary == "Wait for click", summary == "Wait for post");
                    let error = match summary.as_str() {
                        "Failed post" => Some(ERR_NOTIFY),
                        "Denied post" => Some("org.freedesktop.DBus.Error.AccessDenied"),
                        _ => None,
                    };
                    let _ = heard.send(Heard::Notify {
                        summary,
                        body,
                        replaces,
                        icon,
                        image: hints.remove("image-data"),
                        actions,
                    });
                    if let Some(error) = error {
                        reply_err(&conn, &message, error, "post failed").await?;
                        continue;
                    }
                    next += 1;
                    let server = if replaces == 0 { next } else { replaces };
                    if hold_post {
                        deferred_post = Some((message.clone(), server, click));
                        continue;
                    }
                    conn.reply(&header, &(server,)).await?;
                    if hold_click {
                        deferred = Some((message.clone(), server, click));
                        continue;
                    }
                    let action = if next == 42 { click.as_str() } else { "other" };
                    if next == 42 {
                        let sender = header.sender().cloned();
                        conn.emit_signal(
                            sender,
                            PATH,
                            INTERFACE,
                            "ActivationToken",
                            &(server, "wayland-token"),
                        )
                        .await?;
                    }
                    emit_click(&conn, &message, (PATH, INTERFACE), server, action).await?;
                }
                Some("CloseNotification") => {
                    let (server,): (u32,) = message.body().deserialize()?;
                    let _ = heard.send(Heard::Close(server));
                    if hold_all_closes {
                        held_closes.push_back(message.clone());
                    } else if std::mem::take(&mut hold_next_close) {
                        deferred_close = Some(message.clone());
                    } else if server == 1001 {
                        conn.reply_error(&header, ERR_FAILED, &()).await?;
                    } else if server == 1000 || failed_closes > 0 {
                        failed_closes = failed_closes.saturating_sub(1);
                        reply_err(&conn, &message, ERR_NOTIFY, "close failed").await?;
                    } else {
                        conn.reply(&header, &()).await?;
                    }
                }
                Some("GetCapabilities") => {
                    cap_attempts += 1;
                    if cap_attempts == 1 {
                        reply_err(&conn, &message, ERR_NOTIFY, "capabilities failed").await?;
                    } else {
                        conn.reply(&header, &(vec!["body-markup"],)).await?;
                    }
                }
                Some("Get") => {
                    let (iface_name, prop): (String, String) = message.body().deserialize()?;
                    assert_eq!(
                        (iface_name.as_str(), prop.as_str()),
                        (PORTAL_INTERFACE, "version")
                    );
                    conn.reply(&header, &Value::from(portal_version)).await?;
                }
                Some("AddNotification") => {
                    let (id, hints): (String, HashMap<String, OwnedValue>) =
                        message.body().deserialize()?;
                    let action = hints
                        .get("default-action")
                        .map(<&str>::try_from)
                        .transpose()?
                        .unwrap_or_default();
                    let _ = heard.send(Heard::Portal(id.clone()));
                    let err = match <&str>::try_from(&hints["title"])? {
                        "Hold portal reply" => continue,
                        "Rejected portal post" => Some((ERR_FAILED, "rejected")),
                        "Denied portal post" => {
                            Some(("org.freedesktop.DBus.Error.UnknownMethod", "unsupported"))
                        }
                        _ => None,
                    };
                    if let Some((name, detail)) = err {
                        reply_err(&conn, &message, name, detail).await?;
                        continue;
                    }
                    conn.reply(&header, &()).await?;
                    portal_posts += 1;
                    if portal_posts == 2 {
                        let sender = header.sender().cloned();
                        conn.emit_signal(
                            sender,
                            path,
                            iface,
                            "ActionInvoked",
                            &(
                                id,
                                action,
                                vec![Value::from(HashMap::from([(
                                    "activation-token",
                                    Value::from("portal-wayland-token"),
                                )]))],
                            ),
                        )
                        .await?;
                    }
                }
                Some("RemoveNotification") => {
                    let (id,): (String,) = message.body().deserialize()?;
                    let _ = heard.send(Heard::RemovePortal(id));
                    if hold_all_closes {
                        held_closes.push_back(message.clone());
                    } else if std::mem::take(&mut hold_next_close) {
                        deferred_close = Some(message.clone());
                    } else if failed_closes > 0 {
                        failed_closes -= 1;
                        reply_err(&conn, &message, ERR_FAILED, "close failed").await?;
                    } else {
                        if std::mem::take(&mut slow_portal_remove) {
                            async_io::Timer::after(Duration::from_millis(175)).await;
                        }
                        conn.reply(&header, &()).await?;
                    }
                }
                Some(control) => {
                    match control {
                        "FailNextClose" => failed_closes = 1,
                        "HoldClose" => hold_next_close = true,
                        "HoldAllCloses" => hold_all_closes = true,
                        "FailCloseBatch" => failed_closes = CLOSE_ATTEMPTS,
                        "PortalV1" => portal_version = 1,
                        "SlowNextPortalRemoval" => slow_portal_remove = true,
                        "FinishOneClose" => {
                            if let Some(msg) = held_closes.pop_front() {
                                conn.reply(&msg.header(), &()).await?;
                            }
                        }
                        "FinishHeldCloses" => {
                            while let Some(msg) = held_closes.pop_front() {
                                conn.reply(&msg.header(), &()).await?;
                            }
                        }
                        "FinishClose" | "FailHeldClose" => {
                            if let Some(msg) = deferred_close.take() {
                                if control == "FinishClose" {
                                    conn.reply(&msg.header(), &()).await?;
                                } else {
                                    reply_err(&conn, &msg, ERR_NOTIFY, "close failed").await?;
                                }
                            }
                        }
                        "FinishPost" => {
                            if let Some((msg, server, action)) = deferred_post.take() {
                                emit_click(&conn, &msg, (PATH, INTERFACE), server, &action).await?;
                                conn.reply(&msg.header(), &(server,)).await?;
                            }
                        }
                        "ClickDeferred" | "ReleaseAndClick" => {
                            let release = control == "ReleaseAndClick";
                            if release {
                                conn.release_name(dest).await?;
                            }
                            if let Some((msg, server, action)) = deferred.take() {
                                let ep = if release {
                                    (path, iface)
                                } else {
                                    (PATH, INTERFACE)
                                };
                                let sent = emit_click(&conn, &msg, ep, server, &action).await;
                                if release {
                                    sent?;
                                }
                            }
                        }
                        "Quit" => {
                            conn.release_name(dest).await?;
                            conn.reply(&header, &()).await?;
                            break;
                        }
                        _ => continue,
                    }
                    conn.reply(&header, &()).await?;
                }
                None => {}
            }
        }
        Ok(())
    }

    fn start_backend(
        bus: &PrivateBus,
        backend: Backend,
        heard: mpsc::Sender<Heard>,
    ) -> mpsc::Receiver<()> {
        let (ready, readied) = mpsc::channel();
        let (gone, went) = mpsc::channel();
        let address = bus.address.clone();
        std::thread::spawn(move || {
            async_io::block_on(serve_fake_backend(backend, address, heard, ready))
                .expect("the fake notification service runs");
            let _ = gone.send(());
        });
        recv(&readied);
        went
    }

    #[test]
    fn text_is_cut_escaped_and_bounded_cleanly() {
        assert_eq!(cut("héllo", 2), "h");
        assert_eq!(cut("abc", 10), "abc");
        assert_eq!(shown_body(&note("a")), "Calendar\nIn 5 minutes");
        let mut bare = note("b");
        bare.subtitle = None;
        assert_eq!(shown_body(&bare), "In 5 minutes");
        bare.body = "é".repeat(MAX_BODY_BYTES);
        assert!(shown_body(&bare).len() <= MAX_BODY_BYTES);
        assert_eq!(
            escaped("<b>hi</b> & 'x' \"y\""),
            "&lt;b&gt;hi&lt;/b&gt; &amp; &apos;x&apos; &quot;y&quot;"
        );
        assert_eq!(escaped("plain"), "plain");
        let budgeted = escaped(&"&".repeat(MAX_BODY_BYTES));
        assert!(budgeted.len() <= MAX_BODY_BYTES);
        assert_eq!(budgeted, "&amp;".repeat(MAX_BODY_BYTES / 5));
    }

    #[test]
    fn at_most_64_are_tracked_and_only_user_closes_of_dismissible_ones_answer() {
        let mut t = Tracked::default();
        let mut evicted = Vec::new();
        for n in 0..(MAX_TRACKED as u32 + 2) {
            if t.shown.len() == MAX_TRACKED {
                evicted.push(t.shown.pop_front().unwrap().server);
            }
            t.add(&format!("n{n}"), n + 1, n % 2 == 0, Vec::new(), true);
        }
        assert_eq!(evicted, [1, 2]);
        assert_eq!((t.server_of("n0"), t.server_of("n2")), (None, Some(3)));
        let r = t.response(3, click()).unwrap();
        assert_eq!((r.id.as_str(), r.action.as_str()), ("n2", "click"));
        let close = Signal::Closed(CLOSED_BY_USER);
        assert_eq!(t.response(3, click()), None);
        assert_eq!(t.response(5, Signal::Closed(1)), None);
        assert_eq!(t.response(6, close.clone()), None);
        assert_eq!(t.response(7, close).unwrap().action, "close");
        t.suppress(&["n8", "missing"].map(str::to_owned));
        assert_eq!(t.closing_servers(None), [9]);
        t.forget_server(9);
        assert_eq!(t.server_of("n8"), None);
        t.forget_all();
        assert_eq!(t.server_of("n2"), None);
        assert!(t.add("b", 77, true, Vec::new(), true).is_none());
    }

    #[test]
    fn a_replacement_click_waits_for_the_matching_post_and_keeps_the_native_id() {
        let mut t = Tracked::default();
        let make = |action: &str| Shown {
            id: "replace".into(),
            server: 51,
            dismissible: true,
            info: vec![("post".into(), action.into())],
            eligible: true,
            closing: false,
            clicked: false,
            action: action.into(),
            activation: None,
            since: Instant::now(),
        };
        let act = |a: &str, tok: Option<&str>| Signal::Action(a.into(), tok.map(str::to_owned));
        t.add_post(make("open-1"));
        t.begin_post(Some(51), "open-3");
        assert!(t.response(51, act("open-2", Some("old-token"))).is_none());
        assert!(t.early.is_empty());
        assert!(t.response(51, act("open-3", None)).is_none());
        let r = t.add_post(make("open-3")).unwrap();
        assert_eq!((r.info[0].1.as_str(), r.activation_token), ("open-3", None));
        assert!(t.response(51, act("open-3", None)).is_none());
        assert_eq!(t.server_of("replace"), Some(51));
        assert!(t.response(51, Signal::Closed(CLOSED_BY_USER)).is_none());
        assert_eq!(t.server_of("replace"), None);
    }

    #[test]
    fn early_signals_answer_clicks_apply_closes_and_preserve_token_age() {
        let mut t = Tracked::default();
        assert_eq!(t.response(899, click()), None);
        t.begin_post(None, "");
        assert!(t.add("old", 899, false, Vec::new(), true).is_none());
        assert_eq!(t.response(900, click()), None);
        for foreign in 0..(MAX_EARLY as u32 + 4) {
            assert_eq!(t.response(1000 + foreign, Signal::Closed(1)), None);
        }
        assert!(t.add("late", 900, false, Vec::new(), true).is_none());
        assert_eq!(t.response(901, click()), None);
        let r = t
            .add("early", 901, false, vec![("k".into(), "v".into())], true)
            .expect("the early click answers");
        assert_eq!((r.id.as_str(), r.action.as_str()), ("early", "click"));
        assert_eq!(t.server_of("early"), Some(901));

        let mut c = Tracked::default();
        c.begin_post(None, "");
        c.response(42, click());
        c.response(42, Signal::Closed(CLOSED_BY_USER));
        let r = c.add("closed", 42, true, Vec::new(), true).unwrap();
        assert_eq!((r.action.as_str(), c.server_of("closed")), ("click", None));

        for age in [Duration::ZERO, ACTIVATION_WAIT] {
            let mut a = Tracked::default();
            a.begin_post(None, "");
            let tok = Signal::Activation(Instant::now() - age, "valid-token".into());
            a.response(42, tok);
            a.response(42, click());
            let r = a.add("early", 42, true, Vec::new(), true).unwrap();
            let expected = age.is_zero().then_some("valid-token");
            assert_eq!(r.activation_token.as_deref(), expected);
        }
    }

    #[test]
    fn a_restarted_service_that_reuses_an_id_answers_the_new_notification() {
        let bus = PrivateBus::start();
        let (tx, rx) = mpsc::channel();
        let first = start_backend(&bus, Desktop, tx.clone());
        let env = Env::build(bus, true, rx);
        env.post_notify(&titled("before", "Wait for click"), false);
        assert_eq!(env.tracked(Desktop).server_of("before"), Some(42));
        env.call(Desktop, "Quit");
        recv(&first);
        let _second = start_backend(&env.bus, Desktop, tx);
        env.post(&note("after"));
        let ev = env.heard.recv();
        assert!(matches!(ev, Heard::Notify { replaces: 0, .. }));
        assert_eq!(recv(&env.clicks).id, "after");
        assert_eq!(env.tracked(Desktop).server_of("before"), None);
        assert!(env.clicks.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn queue_capacity_and_removal_priority() {
        let setup = || {
            let queue = Arc::new(JobQueue::default());
            let notifier = DesktopNotifications::default();
            *notifier.jobs.lock() = Some(queue.clone());
            (notifier, queue)
        };
        let fill = |n: &DesktopNotifications| {
            for id in 0..MAX_PENDING {
                n.post_rich(&note(&id.to_string()));
            }
        };
        let pop =
            |q: &JobQueue, n: &DesktopNotifications| q.next(&n.shared).unwrap().into_inner().job;
        let back_id = |q: &JobQueue| match &q.pending.lock().posts.back().unwrap().get().job {
            Job::Show(n, _, _) => n.id.clone(),
            Job::Remove(_) => panic!("expected queued show"),
        };

        let (n, q) = setup();
        fill(&n);
        let (tx, rx) = mpsc::channel();
        n.post_rich_reporting(&note("overflow"), Box::new(move |r| tx.send(r).unwrap()));
        assert!(rx.try_recv().unwrap().failed);
        assert!(matches!(pop(&q, &n), Job::Show(m, _, _) if m.id == "0"));
        n.post_rich(&note("accepted"));
        assert_eq!(back_id(&q), "accepted");

        let (n, q) = setup();
        let state = n.shared.state(Desktop);
        state
            .tracked
            .lock()
            .add("shown", 41, true, Vec::new(), true);
        n.post_rich(&note("posting"));
        assert!(matches!(pop(&q, &n), Job::Show(m, _, _) if m.id == "posting"));
        fill(&n);
        n.remove(&["shown", "posting", "0", "missing"].map(str::to_owned));
        n.post_rich(&note("shown"));
        assert!(matches!(
            pop(&q, &n),
            Job::Remove(ids) if ids == HashSet::from(["shown".into(), "posting".into()])
        ));
        assert!(matches!(pop(&q, &n), Job::Show(m, _, _) if m.id == "1"));
        assert_eq!(back_id(&q), "shown");
    }

    #[test]
    fn desktop_click_lifecycle_across_name_release_failed_posts_and_removals() {
        let env = Env::single(Desktop, true);
        env.post_notify(&titled("released-owner", "Wait for click"), false);
        env.call(Desktop, "ReleaseAndClick");
        assert!(env.clicks.recv_timeout(Duration::from_millis(250)).is_err());
        assert_eq!(env.tracked(Desktop).server_of("released-owner"), None);

        let env = Env::single(Desktop, true);
        env.post_notify(&titled("earlier", "Wait for click"), false);
        env.post_notify(&titled("later", "Failed post"), true);
        env.call(Desktop, "ClickDeferred");
        assert_eq!(recv(&env.clicks).id, "earlier");

        let env = Env::single(Desktop, true);
        env.call(Desktop, "FailNextClose");
        env.post_desktop(&titled("inflight", "Wait for post"));
        env.remove(&["inflight"]);
        env.call(Desktop, "FinishPost");
        env.heard.close(42);
        env.heard.close(42);
        assert!(env.clicks.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn notifications_reach_the_desktop_service_and_clicks_come_back() {
        let env = Env::single(Desktop, true);
        let icon_file = tempfile::NamedTempFile::new().unwrap();
        image::RgbaImage::new(4, 5)
            .save_with_format(icon_file.path(), image::ImageFormat::Png)
            .unwrap();
        let mut meeting = titled("meeting", "Stand\0up");
        meeting.body = "In 5\0 minutes".into();
        meeting.icon = Some(icon_file.path().to_owned());
        let posts = env.report(&meeting);
        let Heard::Notify {
            summary,
            body,
            replaces,
            icon,
            image,
            actions,
        } = env.heard.recv()
        else {
            panic!("expected a notification");
        };
        assert_eq!(actions, ["default", "Open"]);
        assert_eq!(
            (summary.as_str(), body.as_str(), replaces, icon),
            ("Standup", "Calendar\nIn 5 minutes", 0, desktop_entry())
        );
        let fields = <&Structure<'_>>::try_from(image.as_ref().unwrap())
            .unwrap()
            .fields();
        let dims = [0, 1, 2].map(|i| i32::try_from(&fields[i]).unwrap());
        assert_eq!(dims, [4, 5, 16]);
        let report = recv(&posts);
        assert!(!report.failed);
        assert_eq!(report.icon, IconPosted::Copied);
        let r = recv(&env.clicks);
        assert_eq!(
            (
                r.id.as_str(),
                r.action.as_str(),
                r.activation_token.as_deref()
            ),
            ("meeting", "click", Some("wayland-token"))
        );
        assert_eq!(r.info, [("tabId".to_owned(), "7".to_owned())]);
        env.post_desktop(&note("kept"));
        env.remove(&["kept"]);
        env.heard.close(43);
        assert!(env.clicks.try_recv().is_err());
    }

    #[test]
    fn failed_evictions_stay_actionable_and_do_not_block_other_closes() {
        let env = Env::single(Desktop, false);
        let (conn, owner) = env.adopt_and_fill(Desktop, 1000);
        let shared = &env.notifier.shared;
        reserve_slot(shared, &conn, "new", &PostCancellation::default()).unwrap();
        env.heard.close(1000);
        env.heard.close(1001);
        {
            let mut t = env.tracked(Desktop);
            assert!(t.response(1000, click()).is_some());
            t.suppress(&["0", "2"].map(str::to_owned));
        }
        let work = withdraw_batch(shared.state(Desktop), &conn, Desktop, &owner, 1, || {});
        async_io::block_on(work);
        let mut attempted: Vec<_> = (0..2)
            .map(|_| match env.heard.recv() {
                Heard::Close(id) => id,
                other => panic!("expected close, got {other:?}"),
            })
            .collect();
        attempted.sort_unstable();
        assert_eq!(attempted, [1000, 1002]);
        assert_eq!(env.tracked(Desktop).closing_servers(None), [1000]);
    }

    #[test]
    fn capacity_replacements_and_held_evictions_preserve_slots() {
        let env = Env::single(Desktop, false);
        let _adopted = env.adopt_and_fill(Desktop, 1000);
        env.post_notify(&titled("0", "Failed post"), true);
        let mut t = env.tracked(Desktop);
        assert_eq!(
            (t.server_of("0"), t.server_of("1")),
            (Some(1000), Some(1001))
        );
        assert!(t.response(1000, click()).is_some());
        assert_eq!(t.shown.len(), MAX_TRACKED);
        assert!(env.heard.empty());

        let env = Env::single(Desktop, false);
        let _adopted = env.adopt_and_fill(Desktop, 2000);
        env.call(Desktop, "HoldClose");
        let report = env.report(&tokenized(note("new"), 7));
        env.heard.close(2000);
        assert!(env.notifier.cancel_queued_post("new", 7));
        env.call(Desktop, "FailHeldClose");
        let err = report.recv_timeout(CALL_WAIT);
        assert!(matches!(err, Err(mpsc::RecvTimeoutError::Disconnected)));
        let t = env.tracked(Desktop);
        assert_eq!(t.shown.len(), MAX_TRACKED);
        assert_eq!(
            (t.server_of("0"), t.server_of("1")),
            (Some(2000), Some(2001))
        );
        assert!(env.heard.empty());

        let env = Env::single(Desktop, false);
        let _adopted = env.adopt_and_fill(Desktop, 2000);
        env.call(Desktop, "HoldClose");
        let report = env.report(&note("new"));
        env.heard.close(2000);
        env.heard.notify();
        assert!(!recv(&report).failed);
        env.call(Desktop, "FinishClose");
        let mut t = env.tracked(Desktop);
        assert_eq!(t.shown.len(), MAX_TRACKED);
        assert_eq!(
            (t.server_of("1"), t.server_of("new")),
            (Some(2001), Some(42))
        );
        assert_eq!(t.closing_servers(None), [2000]);
        assert!(t.response(2000, click()).is_none());
        t.response(2000, Signal::Closed(3));
        assert!(t.closing_servers(None).is_empty());
    }

    #[test]
    fn replacement_timing_cancellations_and_parallel_withdrawal_batches() {
        let env = Env::single(Desktop, false);
        env.post_desktop(&note("replace"));
        env.call(Desktop, "HoldClose");
        let report = env.report(&note("replace"));
        env.heard.notify();
        env.heard.close(42);
        assert!(!recv_in(&report, FAST_WAIT).failed);
        env.call(Desktop, "FinishClose");

        let env = Env::single(Desktop, false);
        env.post_desktop(&note("replace"));
        env.post_desktop(&titled("replace", "Wait for post"));
        env.tracked(Desktop).response(42, Signal::Closed(1));
        env.call(Desktop, "FinishPost");
        env.post_desktop(&note("after"));

        let env = Env::single(Desktop, false);
        env.post(&note("first"));
        env.post(&note("second"));
        env.heard.notify();
        env.heard.notify();
        env.call(Desktop, "HoldClose");
        env.remove(&["first", "second"]);
        env.heard.close(42);
        env.heard.close_in(SHORT_WAIT, 43);
        env.call(Desktop, "FinishClose");

        let env = Env::single(Desktop, false);
        let report = env.report(&tokenized(titled("same-tag", "Wait for post"), 1));
        env.heard.notify();
        env.post(&tokenized(note("same-tag"), 2));
        assert!(env.notifier.cancel_queued_post("same-tag", 2));
        assert!(!env.notifier.cancel_queued_post("same-tag", 3));
        env.call(Desktop, "FinishPost");
        assert!(!recv(&report).failed);
        env.remove(&["same-tag"]);
        env.heard.close(42);
        assert!(env.heard.empty());
    }

    #[test]
    fn failed_replacement_close_batches_retry_while_idle_or_under_new_posts() {
        for (backoff_ms, post_other) in [(100, false), (500, true)] {
            let mut env = Env::single(Desktop, false);
            env.set_backoff(backoff_ms);
            env.post_desktop(&note("replacement"));
            env.call(Desktop, "FailCloseBatch");
            let report = env.report(&note("replacement"));
            env.heard.notify();
            for _ in 0..CLOSE_ATTEMPTS {
                env.heard.close_in(SHORT_WAIT, 42);
            }
            assert!(!recv(&report).failed);
            if post_other {
                assert_eq!(env.tracked(Desktop).closing_servers(None), [42]);
                env.post_desktop(&note("other"));
                env.heard.close(42);
                env.wait_withdrawals(Desktop);
            } else {
                env.heard.close_in(SHORT_WAIT, 42);
            }
            env.remove(&["replacement"]);
            env.heard.close(43);
        }
    }

    #[test]
    fn a_late_notify_reply_is_withdrawn_after_reporting_the_timeout() {
        let env = Env::single(Desktop, true);
        let offered = titled("late", "Wait for post");
        let report = env.report(&offered);
        env.heard.notify();
        env.notifier.remove(&[offered.id]);
        assert!(recv_in(&report, TIMEOUT_WAIT).failed);
        env.call(Desktop, "FinishPost");
        env.heard.close(42);
        assert!(env.clicks.try_recv().is_err());
    }

    #[test]
    fn an_unanswered_fresh_portal_post_is_withdrawn_using_its_reserved_id() {
        let env = Env::single(Portal, false);
        let report = env.report(&titled("portal-timeout", "Hold portal reply"));
        let reserved = env.heard.portal();
        assert!(recv_in(&report, TIMEOUT_WAIT).failed);
        env.heard.remove_portal_in(TIMEOUT_WAIT, &reserved);
    }

    #[test]
    fn an_unanswered_portal_replacement_withdraws_only_its_own_native_id() {
        let env = Env::single(Portal, true);
        let id = "portal-replacement-timeout";
        let original = env.post_portal(&note(id));
        let report = env.report(&titled(id, "Hold portal reply"));
        let reserved = env.heard.portal();
        assert_ne!(reserved, original);
        assert!(recv_in(&report, TIMEOUT_WAIT).failed);
        env.heard.remove_portal_in(TIMEOUT_WAIT, &reserved);
        {
            let mut t = env.tracked(Portal);
            let server = t.server_of(id).expect("original still tracked");
            assert_eq!(portal_id(server), original);
            let entry = t.shown.iter().find(|e| e.server == server).unwrap();
            let act = entry.action.clone();
            assert!(t.response(server, Signal::Action(act, None)).is_some());
        }
        env.remove(&[id]);
        env.heard.remove_portal(&original);
    }

    #[test]
    fn version_one_portal_refuses_silent_posts_and_preserves_sessions() {
        let (env, portal) = Env::both_split();
        env.call(Portal, "PortalV1");
        env.post_desktop(&note("desktop-live"));
        env.post_notify(&silent(titled("new", "Denied post")), true);
        assert_eq!(env.tracked(Desktop).server_of("desktop-live"), Some(42));
        assert!(portal.empty());
        let conn = env.conn();
        env.adopt(&conn, Portal);
        let service = service_for_post(&env.notifier.shared, &conn, true).unwrap();
        assert_eq!(service.backend, Desktop);

        let env = Env::single(Portal, false);
        env.call(Portal, "PortalV1");
        assert!(recv(&env.report(&silent(note("silent")))).failed);
        assert!(env.heard.empty());
        let original = env.post_portal(&note("portal-live"));
        let desktop = env.spawn(Desktop);
        assert!(recv(&env.report(&silent(titled("silent", "Denied post")))).failed);
        desktop.notify();
        env.remove(&["portal-live"]);
        env.heard.remove_portal(&original);
    }

    #[test]
    fn cross_backend_fallbacks_preserve_existing_notifications() {
        let (env, portal) = Env::both_split();
        env.post(&note("desktop-live"));
        assert!(matches!(env.heard.recv(), Heard::Notify { actions, .. } if actions.is_empty()));
        env.post_desktop(&titled("portal-live", "Denied post"));
        let pid = portal.portal();
        env.remove(&["desktop-live", "portal-live"]);
        env.heard.close(42);
        portal.remove_portal(&pid);

        let env = Env::single(Portal, false);
        let original = env.post_portal(&note("portal-live"));
        let desktop = env.spawn(Desktop);
        let report = env.report(&titled("desktop-retry", "Denied portal post"));
        env.heard.portal();
        desktop.notify();
        assert!(!recv(&report).failed);
        env.remove(&["portal-live"]);
        env.heard.remove_portal(&original);
    }

    #[test]
    fn markup_lookup_retries_and_a_dead_listener_can_be_replaced() {
        let env = Env::single(Desktop, false);
        let shared = &env.notifier.shared;
        let conn = env.conn();
        let owner = run(find_owner(&conn, Desktop, false)).unwrap().unwrap();
        let first = adopt_service(shared, &conn, Desktop, owner.clone(), true);
        let second = adopt_service(shared, &conn, Desktop, owner, true);
        assert_eq!((first.markup, second.markup), (None, Some(true)));
        let listening = listen(shared, &conn).unwrap();
        run(conn.close()).unwrap();
        wait_until(CALL_WAIT, || !listening.load(Ordering::Acquire));
        let conn = env.conn();
        assert!(listen(shared, &conn).unwrap().load(Ordering::Acquire));
        run(conn.close()).unwrap();
    }

    #[test]
    fn portal_admission_at_global_capacity_evicts_the_oldest_desktop_post() {
        let (env, portal) = Env::both_split();
        env.adopt_all();
        env.fill(Desktop, 0..MAX_TRACKED, 2000, true, false);
        let report = env.report(&note("portal"));
        env.heard.close(2000);
        portal.portal();
        assert!(!recv(&report).failed);
        assert_eq!(env.notifier.shared.active_count(), MAX_TRACKED);
    }

    #[test]
    fn replacing_a_portal_post_at_capacity_only_retires_an_accepted_predecessor() {
        let env = Env::single(Portal, false);
        let _adopted = env.adopt_and_fill(Portal, 2000);
        for failed in [true, false] {
            let n = if failed {
                titled("1", "Rejected portal post")
            } else {
                note("1")
            };
            let report = env.report(&n);
            let new = env.heard.portal();
            assert_ne!(new, portal_id(2001));
            assert_eq!(recv(&report).failed, failed);
            if failed {
                assert!(env.heard.empty());
                let t = env.tracked(Portal);
                assert!(t.withdrawals.is_empty());
                let intact =
                    (0..MAX_TRACKED).all(|s| t.server_of(&s.to_string()) == Some(2000 + s as u32));
                assert!(intact);
            } else {
                env.heard.remove_portal(&portal_id(2001));
                let t = env.tracked(Portal);
                assert_eq!(t.server_of("0"), Some(2000));
                assert_eq!(
                    t.server_of("1").map(portal_id).as_deref(),
                    Some(new.as_str())
                );
                assert_eq!(t.shown.len(), MAX_TRACKED);
            }
        }
    }

    #[test]
    fn a_replacement_cancelled_during_cleanup_never_reaches_the_daemon() {
        let env = Env::both_adopted();
        env.prefer(Desktop);
        env.post_notify(&note("same-tag"), false);
        env.fill(Desktop, 0..MAX_TRACKED, 2000, false, true);
        env.call(Desktop, "HoldAllCloses");
        let report = env.report(&tokenized(note("same-tag"), 7));
        assert!(matches!(env.heard.recv(), Heard::Close(_)));
        env.prefer(Portal);
        assert!(!recv_in(&env.report(&note("unrelated")), FAST_WAIT).failed);
        assert!(env.notifier.cancel_queued_post("same-tag", 7));
        let err = report.recv_timeout(CALL_WAIT);
        assert!(matches!(err, Err(mpsc::RecvTimeoutError::Disconnected)));
        let no_notify = env
            .heard
            .0
            .try_iter()
            .all(|e| matches!(e, Heard::Close(_) | Heard::Portal(_)));
        assert!(no_notify);
        assert_eq!(env.tracked(Desktop).server_of("same-tag"), Some(42));
    }

    #[test]
    fn a_full_inactive_withdrawal_list_drains_before_replacing_its_notification() {
        for inactive in Backend::ALL {
            let env = Env::both_adopted();
            let active = inactive.other();
            env.prefer(active);
            env.tracked(inactive)
                .add("replace", 1200, false, Vec::new(), false);
            env.fill(inactive, 0..MAX_TRACKED, 2000, false, true);
            let needs = env
                .tracked(inactive)
                .replacement_needs_withdrawal_slot("replace");
            assert!(needs);
            env.call(inactive, "HoldAllCloses");
            let report = env.report(&note("replace"));
            for _ in 0..MAX_TRACKED {
                match (inactive, env.heard.recv()) {
                    (Desktop, Heard::Close(s)) if s >= 2000 => {}
                    (Portal, Heard::RemovePortal(id)) if id != portal_id(1200) => {}
                    other => panic!("unexpected withdrawal event: {other:?}"),
                }
            }
            assert_eq!(env.tracked(inactive).server_of("replace"), Some(1200));
            assert!(env.heard.empty());
            env.call(inactive, "FinishOneClose");
            assert!(!recv(&report).failed);
            let server = env.tracked(active).server_of("replace");
            match active {
                Desktop => {
                    env.heard.notify();
                    assert_eq!(server, Some(42));
                }
                Portal => assert_eq!(server.map(portal_id), Some(env.heard.portal())),
            }
            {
                let t = env.tracked(inactive);
                assert_eq!(t.server_of("replace"), None);
                assert_eq!(t.withdrawals.len(), MAX_TRACKED);
                assert_eq!(
                    t.withdrawals.get(&1200).map(String::as_str),
                    Some("replace")
                );
            }
            env.call(inactive, "FinishHeldCloses");
            match inactive {
                Desktop => env.heard.close(1200),
                Portal => env.heard.remove_portal(&portal_id(1200)),
            }
            assert_eq!(env.tracked(inactive).closing_servers(None), [1200]);
        }
    }

    #[test]
    fn a_capacity_wait_ignores_the_batch_that_started_before_the_post() {
        let env = Env::both_adopted();
        env.post_portal(&note("portal"));
        {
            let mut t = env.tracked(Portal);
            t.add("first-batch", 1200, false, Vec::new(), false);
            t.defer_withdrawal(1200);
        }
        env.call(Portal, "HoldClose");
        env.remove(&["first-batch"]);
        env.heard.remove_portal(&portal_id(1200));
        env.tracked(Portal)
            .add("replace", 1201, false, Vec::new(), false);
        env.fill(Portal, 0..MAX_TRACKED - 1, 2000, false, true);
        let report = env.report(&note("replace"));
        env.wait_capacity();
        env.call(Portal, "FailCloseBatch");
        env.call(Portal, "FailHeldClose");
        assert!(!recv(&report).failed);
        env.wait_withdrawals(Portal);
    }

    #[test]
    fn a_post_at_capacity_waits_for_a_closing_slot_without_evicting() {
        for closing in [1, MAX_TRACKED] {
            let env = Env::both_adopted();
            env.prefer(Desktop);
            env.post_notify(&note("first"), false);
            env.fill(Desktop, 1..MAX_TRACKED, 2000, false, false);
            let ids: Vec<_> = std::iter::once("first".into())
                .chain((1..closing).map(|s| s.to_string()))
                .collect();
            env.call(Desktop, "HoldAllCloses");
            env.notifier.remove(&ids);
            let withdrawn: HashSet<_> = (0..closing)
                .map(|_| match env.heard.recv() {
                    Heard::Close(s) => s,
                    e => panic!("expected a withdrawal, got {e:?}"),
                })
                .collect();
            let expected = std::iter::once(42)
                .chain((1..closing).map(|s| 2000 + s as u32))
                .collect();
            assert_eq!(withdrawn, expected);
            let report = env.report(&note("new"));
            env.wait_capacity();
            assert!(env.heard.empty());
            env.call(Desktop, "FinishOneClose");
            assert!(!recv_in(&report, SHORT_WAIT).failed);
            let t = env.tracked(Desktop);
            assert_eq!(t.shown.len(), MAX_TRACKED);
            assert!(t.server_of("new").is_some());
            let intact = (closing..MAX_TRACKED)
                .all(|s| t.server_of(&s.to_string()) == Some(2000 + s as u32));
            assert!(intact);
        }
    }

    #[test]
    fn shutdown_sends_an_explicit_removal_and_stops_a_hung_withdrawal() {
        let env = Env::both_adopted();
        let report = env.report(&note("remove-on-drop"));
        let server = env.heard.portal();
        assert!(!recv(&report).failed);
        env.call(Portal, "HoldClose");
        let shared = Arc::downgrade(&env.notifier.shared);
        env.remove(&["remove-on-drop"]);
        drop(env.notifier);
        env.heard.remove_portal_in(SHORT_WAIT, &server);
        wait_until(SHORT_WAIT, || shared.strong_count() == 0);
    }

    #[test]
    fn an_idle_worker_retries_a_timed_out_withdrawal_at_the_backoff_deadline() {
        let mut env = Env::both_adopted();
        env.set_backoff(500);
        env.stall_desktop();
        env.post_portal(&note("last-portal"));
        env.heard.close_in(TIMEOUT_WAIT, 1200);
        env.wait_withdrawals(Desktop);
        env.call(Desktop, "FinishClose");
    }

    #[test]
    fn an_unrelated_portal_post_does_not_wait_for_a_stalled_desktop_withdrawal() {
        let env = Env::both_adopted();
        env.stall_desktop();
        for id in ["healthy-portal", "another-portal"] {
            let report = env.report(&note(id));
            assert!(matches!(env.heard.recv_in(SHORT_WAIT), Heard::Portal(_)));
            assert!(!recv_in(&report, SHORT_WAIT).failed);
        }
        assert!(env.heard.empty());
        assert_eq!(env.tracked(Desktop).closing_servers(None), [1200]);
        env.call(Desktop, "FinishClose");
    }

    #[test]
    fn desktop_posts_and_portal_withdrawal_retries_do_not_block_each_other() {
        let setup = || {
            let mut env = Env::both_adopted();
            env.set_backoff(400);
            let predecessor = env.post_portal(&note("portal"));
            env.call(Portal, "FailCloseBatch");
            env.post_portal(&note("portal"));
            for _ in 0..CLOSE_ATTEMPTS {
                env.heard.remove_portal(&predecessor);
            }
            (env, predecessor)
        };

        let (env, predecessor) = setup();
        env.call(Portal, "HoldClose");
        env.heard.remove_portal(&predecessor);
        env.prefer(Desktop);
        let (posted, reports) = mpsc::channel();
        for i in 0..MAX_PENDING {
            let posted = posted.clone();
            env.notifier.post_rich_reporting(
                &note(&format!("desktop-{i}")),
                Box::new(move |r| posted.send(r).unwrap()),
            );
        }
        for _ in 0..MAX_PENDING {
            assert!(!recv_in(&reports, FAST_WAIT).failed);
            assert!(matches!(env.heard.recv_in(FAST_WAIT), Heard::Notify { .. }));
        }
        assert_eq!(env.tracked(Portal).withdrawals.len(), 1);
        env.call(Portal, "FinishClose");
        env.wait_withdrawals(Portal);

        let (env, predecessor) = setup();
        env.call(Portal, "SlowNextPortalRemoval");
        env.prefer(Desktop);
        let end = Instant::now() + SHORT_WAIT;
        let mut retried = false;
        for i in 0..MAX_TRACKED - 1 {
            assert!(!recv_in(&env.report(&note(&format!("desktop-{i}"))), FAST_WAIT).failed);
            for event in env.heard.0.try_iter() {
                if let Heard::RemovePortal(id) = event {
                    assert_eq!(id, predecessor);
                    retried = true;
                }
            }
            if retried && env.tracked(Portal).withdrawals.is_empty() {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(retried);
        assert!(env.tracked(Portal).withdrawals.is_empty());
    }

    #[test]
    fn a_portal_post_retries_a_desktop_withdrawal_after_the_daemon_recovers() {
        let (mut env, portal) = Env::both_split();
        env.set_backoff(500);
        env.post_notify(&note("desktop"), false);
        let conn = env.conn();
        env.adopt(&conn, Portal);
        env.call(Desktop, "FailCloseBatch");
        env.remove(&["desktop"]);
        for _ in 0..CLOSE_ATTEMPTS {
            env.heard.close(42);
        }
        env.post(&note("first-portal"));
        portal.portal();
        env.heard.close(42);
        assert!(!recv(&env.report(&note("second-portal"))).failed);
        env.wait_withdrawals(Desktop);
    }

    #[test]
    fn the_portal_delivers_removals_replacements_and_clicks_without_a_desktop_daemon() {
        let env = Env::single(Portal, true);
        let first = env.post_portal(&note("portal"));
        let replaced = env.post_portal(&note("portal"));
        assert_ne!(first, replaced);
        env.heard.remove_portal(&first);
        let r = recv(&env.clicks);
        assert_eq!(
            (r.id.as_str(), r.activation_token.as_deref()),
            ("portal", Some("portal-wayland-token"))
        );
        let closed = env.post_portal(&note("portal-close"));
        env.remove(&["portal-close"]);
        env.heard.remove_portal(&closed);
    }
}
