use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, NewTab, WindowId};
use ardia_ui::report::identity::anonymous_identity;
use ardia_ui::report::state::{
    APP_INGEST_KEY, AttachmentKey, Created, FEEDBACK_URL, FailedStage, INGEST_KEY_HEADER,
    RECORD_FAILED, RECORDING_SAVE_FAILED, RETRY_DELAYS_MS, Recorded, RecordingState, ReportCommand,
    ReportView, Sent, SentReport, TraceState, UploadState, failure_class, failure_message,
    issue_number_of, report_path, restart_reason, upload_urls_from,
};
use ardia_ui::report::{
    PayloadContext, ReportFile, ReportKind, TRACE_MAX_SECONDS, build_payload, clamp_contact,
    clamp_description, clamp_title, draft_problems, watch_days, watch_end_date,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::live::now_ms;
use crate::net::{NetError, Reply, Transport};

pub const ENDPOINT_ENV: &str = "ARDIA_FEEDBACK_URL";

pub fn endpoint() -> String {
    std::env::var(ENDPOINT_ENV)
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| FEEDBACK_URL.to_owned())
}

struct JsonReply {
    status: u16,
    json: Value,
}

fn reply_of(result: Result<Reply, NetError>) -> JsonReply {
    match result {
        Ok(reply) => JsonReply {
            status: reply.status,
            json: reply.json().unwrap_or(Value::Null),
        },
        Err(_) => JsonReply {
            status: 0,
            json: Value::Null,
        },
    }
}

fn succeeded(status: u16) -> bool {
    (200..300).contains(&status)
}

pub struct Uploader<'a> {
    pub transport: &'a dyn Transport,
    pub endpoint: String,
    pub sleep: &'a dyn Fn(Duration),
    pub cancelled: &'a dyn Fn() -> bool,
    pub on_state: &'a dyn Fn(UploadState),
}

impl Uploader<'_> {
    fn post(&self, url: &str, body: &Value, headers: &[(&str, String)]) -> JsonReply {
        let mut all: Vec<(&str, String)> = vec![("Content-Type", "application/json".into())];
        all.extend(headers.iter().cloned());
        reply_of(
            self.transport
                .send("POST", url, &all, Some(body.to_string().into_bytes())),
        )
    }

    fn put(&self, url: &str, headers: &[(&str, String)], file: &ReportFile) -> JsonReply {
        let Ok(bytes) = std::fs::read(&file.path) else {
            return JsonReply {
                status: 0,
                json: Value::Null,
            };
        };
        let mut all: Vec<(&str, String)> = vec![("Content-Type", file.kind.clone())];
        all.extend(headers.iter().cloned());
        reply_of(self.transport.send("PUT", url, &all, Some(bytes)))
    }

    fn retrying(&self, retries: &mut u32, call: &dyn Fn() -> JsonReply) -> (JsonReply, u32) {
        let mut attempts = 1;
        loop {
            if (self.cancelled)() {
                return (
                    JsonReply {
                        status: 0,
                        json: Value::Null,
                    },
                    attempts,
                );
            }
            let reply = call();
            let delay = RETRY_DELAYS_MS.get(attempts as usize - 1).copied();
            if succeeded(reply.status)
                || delay.is_none()
                || (self.cancelled)()
                || !failure_class(reply.status, &reply.json).retryable()
            {
                return (reply, attempts);
            }
            *retries += 1;
            (self.sleep)(Duration::from_millis(delay.unwrap_or(0)));
            attempts += 1;
        }
    }

    fn failure(
        stage: FailedStage,
        reply: &JsonReply,
        attempts: u32,
        created: Option<Created>,
    ) -> UploadState {
        let class = failure_class(reply.status, &reply.json);
        UploadState::Failed {
            stage,
            message: failure_message(class, reply.status, &reply.json),
            created,
            class,
            status: reply.status,
            attempts,
        }
    }

    pub fn send(
        &self,
        payload: &Value,
        files: &[ReportFile],
        resume: Option<Created>,
    ) -> UploadState {
        let started = now_ms();
        let total: u64 = files.iter().map(|f| f.bytes).sum();
        let finish = |state: UploadState| {
            (self.on_state)(state.clone());
            state
        };
        if (self.cancelled)() {
            return finish(UploadState::Idle);
        }
        let mut retries = 0;
        let key = (INGEST_KEY_HEADER, APP_INGEST_KEY.to_owned());
        let mut created = match resume {
            Some(created) => created,
            None => {
                (self.on_state)(UploadState::Creating);
                let (reply, attempts) = self.retrying(&mut retries, &|| {
                    self.post(&self.endpoint, payload, std::slice::from_ref(&key))
                });
                if (self.cancelled)() {
                    return finish(UploadState::Idle);
                }
                let id = reply
                    .json
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let token = reply
                    .json
                    .get("upload_token")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let (Some(id), true) = (
                    id,
                    succeeded(reply.status) && (files.is_empty() || token.is_some()),
                ) else {
                    return finish(Self::failure(FailedStage::Create, &reply, attempts, None));
                };
                Created {
                    upload_urls: upload_urls_from(&reply.json, &self.endpoint, &id, files),
                    name: reply
                        .json
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    token: token.unwrap_or_default(),
                    uploaded: Vec::new(),
                    declared: files
                        .iter()
                        .map(|f| (f.name.clone(), f.bytes))
                        .collect::<BTreeMap<_, _>>(),
                    id,
                }
            }
        };
        let auth = [
            ("Authorization", format!("Bearer {}", created.token)),
            key.clone(),
        ];
        let mut done: u64 = files
            .iter()
            .filter(|f| created.uploaded.contains(&f.name))
            .map(|f| f.bytes)
            .sum();
        for file in files {
            if created.uploaded.contains(&file.name) {
                continue;
            }
            let url = created
                .upload_urls
                .get(&file.name)
                .cloned()
                .unwrap_or_else(|| {
                    report_path(&self.endpoint, &created.id, &format!("files/{}", file.name))
                });
            (self.on_state)(UploadState::Uploading {
                created: created.clone(),
                file: file.name.clone(),
                sent: done,
                total,
            });
            let (reply, attempts) = self.retrying(&mut retries, &|| self.put(&url, &auth, file));
            if (self.cancelled)() {
                return finish(UploadState::Idle);
            }
            if !succeeded(reply.status) {
                return finish(Self::failure(
                    FailedStage::Upload,
                    &reply,
                    attempts,
                    Some(created),
                ));
            }
            done += file.bytes;
            created.uploaded.push(file.name.clone());
        }
        (self.on_state)(UploadState::Completing {
            created: created.clone(),
        });
        let complete = report_path(&self.endpoint, &created.id, "complete");
        let (reply, attempts) =
            self.retrying(&mut retries, &|| self.post(&complete, &json!({}), &auth));
        if (self.cancelled)() {
            return finish(UploadState::Idle);
        }
        if !succeeded(reply.status) {
            return finish(Self::failure(
                FailedStage::Complete,
                &reply,
                attempts,
                Some(created),
            ));
        }
        let issue_url = reply
            .json
            .get("issue_url")
            .and_then(Value::as_str)
            .map(str::to_owned);
        finish(UploadState::Sent(Sent {
            id: reply
                .json
                .get("id")
                .and_then(Value::as_str)
                .map_or_else(|| created.id.clone(), str::to_owned),
            name: reply
                .json
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(created.name),
            issue_number: reply
                .json
                .get("issue_number")
                .and_then(Value::as_u64)
                .or_else(|| issue_number_of(issue_url.as_deref())),
            issue_url,
            upload_ms: now_ms() - started,
            bytes: total,
            retries,
        }))
    }
}

pub const RECORDING_FILE: &str = "recording.mp4";
pub const TRACE_FILE: &str = "trace.json.gz";
pub const DRAFTS_FOLDER: &str = "Report Drafts";

#[derive(Clone, Debug, PartialEq)]
pub struct RecordPlan {
    pub path: PathBuf,
    pub thumbnail: PathBuf,
    pub include_pages: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub path: String,
    pub seconds: f64,
    pub bytes: u64,
    pub thumbnail: Option<String>,
    pub picture_in_picture: bool,
    pub withheld_windows: u32,
}

pub type StopDone = Box<dyn FnOnce(Option<Finished>) + Send>;

pub trait RecorderBackend: Send + Sync {
    fn stop(&self, done: StopDone);
    fn cancel(&self);
}

pub type TraceBegun = Box<dyn FnOnce(bool) + Send>;
pub type TraceEnded = Box<dyn FnOnce(Option<String>) + Send>;

pub trait EngineTracer: Send + Sync {
    fn begin(&self, done: TraceBegun);
    fn end(&self, keep: bool, done: TraceEnded);
}

pub struct MainThreadTracer {
    pub coordinator: std::sync::Weak<crate::coordinator::AppCoordinator>,
}

impl EngineTracer for MainThreadTracer {
    fn begin(&self, done: TraceBegun) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return done(false);
        };
        coordinator.post(move |c| match c.engine() {
            None => done(false),
            Some(engine) => {
                let reply = engine.begin_tracing();
                c.spawn(async move { done(reply.await.unwrap_or(false)) });
            }
        });
    }

    fn end(&self, keep: bool, done: TraceEnded) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return done(None);
        };
        coordinator.post(move |c| match c.engine() {
            None => done(None),
            Some(engine) => {
                let reply = engine.end_tracing(keep);
                c.spawn(async move { done(reply.await.ok().flatten()) });
            }
        });
    }
}

pub fn gzip_file(source: &std::path::Path, destination: &std::path::Path) -> std::io::Result<u64> {
    use std::io::Write;
    let raw = std::fs::read(source)?;
    let file = std::fs::File::create(destination)?;
    let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    encoder.write_all(&raw)?;
    encoder.finish()?.sync_all()?;
    Ok(std::fs::metadata(destination)?.len())
}

pub type StopSendingAnswer = Box<dyn FnOnce(bool) + Send>;
pub type StopSendingAsker = Arc<dyn Fn(Option<WindowId>, StopSendingAnswer) + Send + Sync>;

pub const STOP_SENDING_TITLE: &str = "Stop sending this report?";
pub const STOP_SENDING_MESSAGE: &str =
    "It hasn't finished sending. Your draft stays here if you stop.";
pub const STOP_SENDING_CONFIRM: &str = "Stop Sending";
pub const STOP_SENDING_CANCEL: &str = "Keep Sending";

pub struct ReportHub {
    view: Mutex<Arc<ReportView>>,
    stop_asker: Mutex<Option<StopSendingAsker>>,
    asking_to_stop: AtomicBool,
    tracer: Option<Arc<dyn EngineTracer>>,
    backend: Mutex<Option<Arc<dyn RecorderBackend>>>,
    draft_dir: Mutex<Option<PathBuf>>,
    trace_started: Mutex<Option<Instant>>,
    transport: Option<Arc<dyn Transport>>,
    store: Option<Arc<BrowserStore>>,
    notify: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
    send_cancelled: Mutex<Arc<AtomicBool>>,
    identity: Mutex<Option<String>>,
    local: Mutex<Option<crate::report_local::Exported>>,
    data_dir: Option<PathBuf>,
    draft_restored: AtomicBool,
    draft_saver: Mutex<DraftSaver>,
    workers: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

#[derive(Default)]
struct DraftSaver {
    last: Option<String>,
    queue: Option<std::sync::mpsc::Sender<DraftWrite>>,
}

enum DraftWrite {
    Save(Option<String>),
    #[cfg(test)]
    Flush(std::sync::mpsc::Sender<()>),
}

fn write_saved_draft(data: &ardia_state::persistence::DataDir, json: Option<String>) {
    let written = match json {
        Some(json) => data
            .write_atomic(crate::report_draft::SAVED_DRAFT_DOC, json.as_bytes())
            .map_err(|e| e.to_string()),
        None => data
            .path(crate::report_draft::SAVED_DRAFT_DOC)
            .map_err(|e| e.to_string())
            .and_then(|path| match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }),
    };
    if let Err(problem) = written {
        log::debug!("report draft couldn't be saved: {problem}");
    }
}

pub fn system_line() -> String {
    let arch = if cfg!(target_arch = "aarch64") {
        "Apple silicon"
    } else {
        "Intel"
    };
    format!(
        "Ardia {} · macOS · {arch}",
        crate::cli::current_app_version()
    )
}

impl ReportHub {
    pub fn new(
        transport: Option<Arc<dyn Transport>>,
        store: Option<Arc<BrowserStore>>,
        data_dir: Option<PathBuf>,
        tracer: Option<Arc<dyn EngineTracer>>,
    ) -> Arc<ReportHub> {
        Arc::new(ReportHub {
            view: Mutex::new(Arc::new(ReportView::default())),
            stop_asker: Mutex::new(None),
            asking_to_stop: AtomicBool::new(false),
            tracer,
            backend: Mutex::new(None),
            draft_dir: Mutex::new(None),
            trace_started: Mutex::new(None),
            transport,
            store,
            notify: Mutex::new(Vec::new()),
            send_cancelled: Mutex::new(Arc::new(AtomicBool::new(false))),
            identity: Mutex::new(None),
            local: Mutex::new(None),
            data_dir,
            draft_restored: AtomicBool::new(false),
            draft_saver: Mutex::new(DraftSaver::default()),
            workers: Mutex::new(Vec::new()),
        })
    }

    fn track_worker(&self, worker: std::thread::JoinHandle<()>) {
        let mut workers = self.workers.lock();
        workers.retain(|running| !running.is_finished());
        workers.push(worker);
    }

    #[cfg(test)]
    fn settle(&self) {
        loop {
            let running = std::mem::take(&mut *self.workers.lock());
            if running.is_empty() {
                break;
            }
            for worker in running {
                worker.join().expect("a report worker finished");
            }
        }
        let (done, flushed) = std::sync::mpsc::channel();
        let queued = self
            .draft_saver
            .lock()
            .queue
            .as_ref()
            .is_some_and(|queue| queue.send(DraftWrite::Flush(done)).is_ok());
        if queued {
            flushed.recv().expect("the draft saver wrote its queue");
        }
    }

    fn restore_draft_once(&self) -> Option<bool> {
        let dir = self.data_dir.as_ref()?;
        if self.draft_restored.load(Ordering::Acquire) {
            return None;
        }
        let bytes = ardia_state::persistence::DataDir::new(dir)
            .read(
                crate::report_draft::SAVED_DRAFT_DOC,
                crate::report_draft::SAVED_DRAFT_MAX_BYTES,
            )
            .ok()
            .flatten();
        self.draft_saver.lock().last = bytes
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(str::to_owned);
        let exists = |path: &str| std::path::Path::new(path).exists();
        let restored = crate::report_draft::restored_draft(bytes.as_deref(), &exists);
        if let Some(restored) = &restored {
            *self.identity.lock() = restored.identity.clone();
            *self.draft_dir.lock() = restored.draft_dir.clone();
            let mut view = self.view.lock();
            let view = Arc::make_mut(&mut view);
            view.draft = restored.draft.clone();
            view.recording = restored.recording.clone();
            view.trace = restored.trace.clone();
            view.upload = restored.upload.clone();
        }
        self.draft_restored.store(true, Ordering::Release);
        restored.map(|r| r.recording.recorded().is_some())
    }

    fn save_draft(&self) {
        let Some(dir) = self.data_dir.clone() else {
            return;
        };
        if !self.draft_restored.load(Ordering::Acquire) {
            return;
        }
        let mut saver = self.draft_saver.lock();
        let view = self.view();
        let identity_id = match &view.upload {
            UploadState::Failed {
                created: Some(_), ..
            } => self.identity.lock().clone(),
            _ => None,
        };
        let install = identity_id
            .as_deref()
            .is_some_and(|id| self.install_id().as_deref() == Some(id));
        let draft_dir = self.draft_dir.lock().clone();
        let json = crate::report_draft::saved_draft_json(
            &view,
            draft_dir.as_deref(),
            identity_id
                .as_deref()
                .map(|id| crate::report_draft::SavedIdentity { id, install }),
        );
        if saver.last == json {
            return;
        }
        if saver.queue.is_none() {
            let (queue, writes) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("ardia-report-draft".into())
                .spawn(move || {
                    let data = ardia_state::persistence::DataDir::new(dir);
                    while let Ok(first) = writes.recv() {
                        let mut latest = None;
                        for write in std::iter::once(first).chain(writes.try_iter()) {
                            match write {
                                DraftWrite::Save(json) => latest = Some(json),
                                #[cfg(test)]
                                DraftWrite::Flush(done) => {
                                    if let Some(json) = latest.take() {
                                        write_saved_draft(&data, json);
                                    }
                                    let _ = done.send(());
                                }
                            }
                        }
                        if let Some(json) = latest {
                            write_saved_draft(&data, json);
                        }
                    }
                });
            match spawned {
                Ok(_) => saver.queue = Some(queue),
                Err(problem) => {
                    log::debug!("report draft saver couldn't start: {problem}");
                    return;
                }
            }
        }
        if let Some(queue) = saver.queue.as_ref()
            && queue.send(DraftWrite::Save(json.clone())).is_ok()
        {
            saver.last = json;
        }
    }

    pub fn view(&self) -> Arc<ReportView> {
        Arc::clone(&self.view.lock())
    }

    pub fn ask_before_stopping_with(&self, asker: StopSendingAsker) {
        *self.stop_asker.lock() = Some(asker);
    }

    fn ask_to_stop_sending(self: &Arc<Self>) -> bool {
        if !self.view().upload.busy() {
            return false;
        }
        let Some(asker) = self.stop_asker.lock().clone() else {
            return false;
        };
        if self.asking_to_stop.swap(true, Ordering::AcqRel) {
            return true;
        }
        let consent = crate::counted::token();
        let me = Arc::downgrade(self);
        asker(
            self.view().window.clone(),
            Box::new(move |stop| {
                let Some(hub) = me.upgrade() else {
                    return;
                };
                hub.asking_to_stop.store(false, Ordering::Release);
                if stop {
                    ardia_telemetry::counts::add_for(consent.as_ref(), "report_sends_stopped", 1);
                    hub.close_now();
                }
            }),
        );
        true
    }

    fn close_now(self: &Arc<Self>) {
        let mut sent = false;
        self.set(|v| {
            if v.upload.busy() {
                self.cancel_send();
                v.upload = UploadState::Idle;
            }
            sent = v.sent.is_some();
            if !sent {
                v.window = None;
                v.attached_open = false;
                v.preview = false;
            }
        });
        if sent {
            self.reset();
        }
    }

    fn cancel_send(&self) {
        self.send_cancelled.lock().store(true, Ordering::Release);
    }

    pub fn subscribe(&self, notify: Arc<dyn Fn() + Send + Sync>) {
        self.notify.lock().push(notify);
    }

    fn set(&self, change: impl FnOnce(&mut ReportView)) {
        {
            let mut view = self.view.lock();
            change(Arc::make_mut(&mut view));
        }
        self.save_draft();
        let listeners = self.notify.lock().clone();
        for listener in listeners {
            listener();
        }
    }

    fn page_address(&self, window: &WindowId) -> Option<String> {
        let state = self.store.as_ref()?.snapshot();
        let tab = state.active_tab(window.as_str())?;
        (tab.url.starts_with("http://") || tab.url.starts_with("https://")).then(|| tab.url.clone())
    }

    fn files(&self) -> Vec<ReportFile> {
        self.files_of(&self.view())
    }

    fn files_of(&self, view: &ReportView) -> Vec<ReportFile> {
        let mut files = Vec::new();
        let measured = |path: &str, bytes: u64| {
            std::fs::metadata(path)
                .map(|m| m.len())
                .ok()
                .filter(|n| *n > 0)
                .unwrap_or(bytes)
        };
        if let Some(recorded) = view.recording.recorded() {
            files.push(ReportFile {
                name: RECORDING_FILE.into(),
                path: recorded.path.clone(),
                bytes: measured(&recorded.path, recorded.bytes),
                kind: "video/mp4".into(),
            });
        }
        if let (ReportKind::Slow, TraceState::Ready { path, bytes, .. }) =
            (view.draft.kind, &view.trace)
        {
            files.push(ReportFile {
                name: TRACE_FILE.into(),
                path: path.clone(),
                bytes: measured(path, *bytes),
                kind: "application/gzip".into(),
            });
        }
        if view.draft.attach.errors
            && let Some(local) = self.local.lock().clone().filter(|l| l.lines > 0)
        {
            files.push(ReportFile {
                name: "local-events.jsonl.gz".into(),
                path: local.path.to_string_lossy().into_owned(),
                bytes: std::fs::metadata(&local.path).map_or(local.bytes, |m| m.len()),
                kind: "application/gzip".into(),
            });
        }
        files
    }

    fn refresh_local_events(self: &Arc<Self>) {
        let Some(dir) = self.data_dir.clone() else {
            return;
        };
        let hub = Arc::clone(self);
        let since = now_ms() - ardia_ui::report::LOCAL_EVENTS_DAYS * 86_400_000;
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-report-local".into())
            .spawn(move || {
                let _counting = carried.enter();
                let exported = crate::report_local::export_for_report(&dir, since);
                let lines = exported.as_ref().map(|e| e.lines);
                *hub.local.lock() = exported;
                hub.set(|v| {
                    if v.window.is_some() {
                        v.local_events = lines;
                    }
                });
            })
            .map(|handle| self.track_worker(handle));
        if let Err(problem) = spawned {
            log::debug!("local events couldn't be read: {problem}");
        }
    }

    fn context(
        &self,
        view: &ReportView,
        install_id: &str,
        files: Vec<ReportFile>,
    ) -> PayloadContext {
        let mut diagnostics = Map::new();
        diagnostics.insert("kind".into(), Value::from(view.draft.kind.value()));
        PayloadContext {
            install_id: install_id.to_owned(),
            session_id: None,
            app_version: crate::cli::current_app_version(),
            app_build: crate::cli::current_app_version(),
            channel: None,
            os_version: "macOS".to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            page_address: view.page_address.clone(),
            sharing: view.sharing,
            diagnostics,
            files,
        }
    }

    fn install_id(&self) -> Option<String> {
        let bytes = std::fs::read(self.data_dir.as_ref()?.join("telemetry.json")).ok()?;
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        value.get("installId")?.as_str().map(str::to_owned)
    }

    pub fn preview_payload(&self) -> String {
        let view = self.view();
        let id = self
            .identity
            .lock()
            .clone()
            .unwrap_or_else(|| "<anonymous id, made when you send>".into());
        serde_json::to_string_pretty(&build_payload(
            &view.draft,
            &self.context(&view, &id, self.files()),
        ))
        .unwrap_or_default()
    }

    pub fn command(self: &Arc<Self>, command: ReportCommand) {
        match command {
            ReportCommand::Open { window, source } => {
                if matches!(self.view().recording, RecordingState::Recording { .. }) {
                    return;
                }
                let restored = self.restore_draft_once();
                if self.view().sent.is_some() {
                    self.reset();
                }
                let page = self.page_address(&window);
                let private_window = self.window_is_private(&window);
                let sharing = self
                    .data_dir
                    .as_deref()
                    .is_some_and(crate::ntp_extras::sharing);
                self.set(|v| {
                    v.sharing = sharing;
                    v.window = Some(window);
                    v.page_address = page;
                    v.system_line = system_line();
                    v.preview = false;
                    v.attached_open = false;
                    v.can_record = crate::recorder::can_record();
                    v.private_window = private_window;
                });
                ardia_telemetry::capture(
                    crate::report_telemetry::REPORT_SHEET_OPENED_EVENT,
                    crate::report_telemetry::sheet_opened_properties(
                        source,
                        restored.is_some(),
                        restored.unwrap_or(false),
                    ),
                );
                self.refresh_local_events();
            }
            ReportCommand::Close => {
                if !self.ask_to_stop_sending() {
                    self.close_now();
                }
            }
            ReportCommand::SetKind(kind) => self.set(|v| {
                v.draft.kind = kind;
                if kind != ardia_ui::report::ReportKind::Slow {
                    v.draft.trace = false;
                }
            }),
            ReportCommand::SetTitle(t) => self.set(|v| v.draft.title = clamp_title(&t)),
            ReportCommand::SetDescription(t) => {
                self.set(|v| v.draft.description = clamp_description(&t))
            }
            ReportCommand::SetContact(t) => self.set(|v| v.draft.contact = clamp_contact(&t)),
            ReportCommand::SetWatch(on) => self.set(|v| v.draft.watch = on),
            ReportCommand::SetAttach { key, on } => self.set(|v| match key {
                AttachmentKey::System => v.draft.attach.system = on,
                AttachmentKey::Errors => v.draft.attach.errors = on,
                AttachmentKey::Settings => v.draft.attach.settings = on,
                AttachmentKey::Page => v.draft.attach.page = on,
            }),
            ReportCommand::SetAttachedOpen(open) => self.set(|v| {
                v.attached_open = open;
                if open {
                    v.watching = false;
                }
            }),
            ReportCommand::StopRecording => self.stop_recording(),
            ReportCommand::DiscardRecording => self.discard_recording(),
            ReportCommand::SetIncludePages(on) => self.set(|v| {
                if v.recording.recorded().is_none() && !v.private_window {
                    v.draft.include_pages = on;
                }
            }),
            ReportCommand::SetTrace(on) => self.set(|v| {
                if v.recording.recorded().is_none() && v.draft.kind == ReportKind::Slow {
                    v.draft.trace = on;
                }
            }),
            ReportCommand::SetWatching(on) => self.set(|v| {
                v.watching = on && v.recording.recorded().is_some();
                if v.watching {
                    v.attached_open = false;
                }
            }),
            ReportCommand::SetPreview(preview) => {
                let text = preview.then(|| self.preview_payload());
                self.set(|v| {
                    v.preview = preview;
                    v.attached_open = false;
                    v.payload_preview = text;
                });
            }
            ReportCommand::Send => self.send(),
            ReportCommand::ViewIssue => {
                let view = self.view();
                if let (Some(url), Some(window), Some(store)) = (
                    view.sent.as_ref().and_then(|s| s.issue_url.clone()),
                    view.window.clone(),
                    &self.store,
                ) {
                    let _ = store.dispatch(Action::NewTab {
                        window,
                        tab: NewTab {
                            url: Some(url),
                            ..NewTab::default()
                        },
                    });
                }
            }
            ReportCommand::Finish => self.reset(),
        }
    }

    fn reset(self: &Arc<Self>) {
        self.cancel_send();
        *self.identity.lock() = None;
        if self.view().recording.hides_sheet()
            && let Some(backend) = self.backend.lock().take()
        {
            backend.cancel();
        }
        self.discard_trace();
        if let Some(dir) = self.draft_dir.lock().take() {
            let _ = std::fs::remove_dir_all(dir);
        }
        self.set(|v| *v = ReportView::default());
    }

    fn window_is_private(&self, window: &WindowId) -> bool {
        self.store.as_ref().is_some_and(|store| {
            store
                .snapshot()
                .window(window.as_str())
                .is_some_and(|w| w.kind == WindowKind::Incognito || w.profile_id.is_incognito())
        })
    }

    fn ensure_draft_dir(&self) -> PathBuf {
        let mut slot = self.draft_dir.lock();
        if let Some(dir) = slot.as_ref().filter(|d| d.is_dir()) {
            return dir.clone();
        }
        let base = self.data_dir.as_ref().map_or_else(
            || std::env::temp_dir().join("ArdiaReport"),
            |d| d.join(DRAFTS_FOLDER),
        );
        let dir = base.join(uuid::Uuid::new_v4().to_string());
        if let Err(problem) = std::fs::create_dir_all(&dir) {
            log::warn!("report draft folder couldn't be made: {problem}");
        }
        *slot = Some(dir.clone());
        dir
    }

    pub fn plan_recording(self: &Arc<Self>) -> Option<RecordPlan> {
        let view = self.view();
        if view.window.is_none() || view.recording.busy() {
            return None;
        }
        self.discard_recording();
        let include_pages = view.draft.include_pages && !view.private_window;
        self.set(|v| {
            v.recording = RecordingState::Starting;
            v.attached_open = false;
            v.preview = false;
            v.watching = false;
        });
        let dir = self.ensure_draft_dir();
        if view.draft.kind == ReportKind::Slow && view.draft.trace {
            self.start_trace();
        }
        Some(RecordPlan {
            path: dir.join(RECORDING_FILE),
            thumbnail: dir.join(format!("recording-{}.png", now_ms())),
            include_pages,
        })
    }

    pub fn recording_started(&self, include_pages: bool, backend: Arc<dyn RecorderBackend>) {
        if !matches!(self.view().recording, RecordingState::Starting) {
            backend.cancel();
            return;
        }
        *self.backend.lock() = Some(backend);
        self.set(|v| {
            v.recording = RecordingState::Recording {
                seconds: 0.0,
                include_pages,
            }
        });
    }

    pub fn recording_start_failed(self: &Arc<Self>) {
        self.finish_trace();
        self.set(|v| {
            v.recording = RecordingState::Failed {
                message: RECORD_FAILED.into(),
            }
        });
    }

    pub fn recording_tick(self: &Arc<Self>, seconds: f64) {
        let view = self.view();
        if let RecordingState::Recording {
            seconds: shown,
            include_pages,
        } = view.recording
            && seconds.floor() != shown.floor()
        {
            self.set(|v| {
                v.recording = RecordingState::Recording {
                    seconds,
                    include_pages,
                }
            });
        }
        if view.trace == TraceState::Tracing && seconds >= f64::from(TRACE_MAX_SECONDS) {
            self.finish_trace();
        }
    }

    fn stop_recording(self: &Arc<Self>) {
        let RecordingState::Recording { include_pages, .. } = self.view().recording else {
            return;
        };
        self.set(|v| v.recording = RecordingState::Saving { include_pages });
        let Some(backend) = self.backend.lock().take() else {
            self.recording_stopped(None);
            return;
        };
        let hub = Arc::clone(self);
        backend.stop(Box::new(move |result| hub.recording_stopped(result)));
    }

    pub fn recording_stopped(self: &Arc<Self>, result: Option<Finished>) {
        self.finish_trace();
        let RecordingState::Saving { include_pages } = self.view().recording else {
            if let Some(done) = result {
                remove_quietly(&done.path);
                if let Some(thumbnail) = done.thumbnail {
                    remove_quietly(&thumbnail);
                }
            }
            return;
        };
        self.set(|v| {
            v.recording = match result {
                Some(done) => RecordingState::Ready(Recorded {
                    path: done.path,
                    thumbnail: done.thumbnail,
                    seconds: done.seconds,
                    bytes: done.bytes,
                    include_pages,
                    picture_in_picture: done.picture_in_picture,
                    withheld_windows: done.withheld_windows,
                }),
                None => RecordingState::Failed {
                    message: RECORDING_SAVE_FAILED.into(),
                },
            }
        });
    }

    fn discard_recording(&self) {
        let view = self.view();
        match &view.recording {
            RecordingState::Ready(recorded) => {
                remove_quietly(&recorded.path);
                if let Some(thumbnail) = &recorded.thumbnail {
                    remove_quietly(thumbnail);
                }
            }
            RecordingState::Starting | RecordingState::Recording { .. } => {
                if let Some(backend) = self.backend.lock().take() {
                    backend.cancel();
                }
            }
            _ => {}
        }
        self.set(|v| {
            v.recording = RecordingState::None;
            v.watching = false;
        });
    }

    fn start_trace(self: &Arc<Self>) {
        self.discard_trace();
        let Some(tracer) = self.tracer.clone() else {
            self.set(|v| v.trace = TraceState::Failed);
            return;
        };
        self.set(|v| v.trace = TraceState::Tracing);
        *self.trace_started.lock() = Some(Instant::now());
        let hub = Arc::clone(self);
        tracer.begin(Box::new(move |started| {
            if started {
                return;
            }
            *hub.trace_started.lock() = None;
            hub.set(|v| {
                if v.trace == TraceState::Tracing {
                    v.trace = TraceState::Failed;
                }
            });
        }));
    }

    fn finish_trace(self: &Arc<Self>) {
        if self.view().trace != TraceState::Tracing {
            return;
        }
        let Some(started) = self.trace_started.lock().take() else {
            return;
        };
        let seconds = started
            .elapsed()
            .as_secs_f64()
            .min(f64::from(TRACE_MAX_SECONDS));
        let Some(tracer) = self.tracer.clone() else {
            self.set(|v| v.trace = TraceState::Failed);
            return;
        };
        self.set(|v| v.trace = TraceState::Saving);
        let dir = self.ensure_draft_dir();
        let hub = Arc::clone(self);
        tracer.end(
            true,
            Box::new(move |raw| {
                let worker = Arc::clone(&hub);
                let spawned = std::thread::Builder::new()
                    .name("ardia-report-trace".into())
                    .spawn(move || worker.save_trace(raw, &dir, seconds))
                    .map(|handle| hub.track_worker(handle));
                if spawned.is_err() {
                    hub.set(|v| v.trace = TraceState::Failed);
                }
            }),
        );
    }

    fn save_trace(&self, raw: Option<String>, dir: &std::path::Path, seconds: f64) {
        let saved = raw.and_then(|raw| {
            let path = dir.join(TRACE_FILE);
            let bytes = gzip_file(std::path::Path::new(&raw), &path);
            remove_quietly(&raw);
            bytes.ok().map(|bytes| (path, bytes))
        });
        let mut kept = false;
        self.set(|v| {
            if v.trace != TraceState::Saving {
                return;
            }
            v.trace = match &saved {
                Some((path, bytes)) => {
                    kept = true;
                    TraceState::Ready {
                        path: path.to_string_lossy().into_owned(),
                        bytes: *bytes,
                        seconds,
                    }
                }
                None => TraceState::Failed,
            };
        });
        if let (Some((path, _)), false) = (saved, kept) {
            remove_quietly(&path.to_string_lossy());
        }
    }

    fn discard_trace(&self) {
        let view = self.view();
        match &view.trace {
            TraceState::Ready { path, .. } => remove_quietly(path),
            TraceState::Tracing => {
                *self.trace_started.lock() = None;
                if let Some(tracer) = &self.tracer {
                    tracer.end(false, Box::new(|_| {}));
                }
            }
            _ => {}
        }
        self.set(|v| v.trace = TraceState::None);
    }

    fn send(self: &Arc<Self>) {
        let view = self.view();
        if !view.may_start_sending() {
            return;
        }
        let problems = draft_problems(&view.draft);
        if let Some(first) = problems.first() {
            let mut props = serde_json::Map::new();
            props.insert(
                "reason".into(),
                serde_json::json!(match first {
                    ardia_ui::report::DraftProblem::Title => "title",
                    ardia_ui::report::DraftProblem::Description => "description",
                    ardia_ui::report::DraftProblem::TitleTooLong => "titleTooLong",
                    ardia_ui::report::DraftProblem::DescriptionTooLong => "descriptionTooLong",
                    ardia_ui::report::DraftProblem::ContactTooLong => "contactTooLong",
                }),
            );
            props.insert("problems".into(), serde_json::json!(problems.len()));
            props.insert("kind".into(), serde_json::json!(view.draft.kind.value()));
            ardia_telemetry::capture("report_send_blocked", props);
            self.set(|v| v.show_problems = true);
            return;
        }
        let Some(transport) = self.transport.clone() else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut claimed = None;
        self.set(|v| {
            if let Some(failed) = v.claim_send() {
                *self.send_cancelled.lock() = Arc::clone(&cancelled);
                claimed = Some((failed, v.clone()));
            }
        });
        let Some((failed, view)) = claimed else {
            return;
        };
        let before_send = failed.clone();
        let consent = crate::counted::token();
        let hub = Arc::clone(self);
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-report".into())
            .spawn(move || {
                let _counting = carried.enter();
                let is_cancelled = || cancelled.load(Ordering::Acquire);
                let files = hub.files_of(&view);
                let restart = restart_reason(&failed, &files);
                let resume = match (&failed, restart) {
                    (UploadState::Failed { created, .. }, None) => created.clone(),
                    _ => None,
                };
                let install = (view.sharing || view.draft.watch)
                    .then(|| hub.install_id())
                    .flatten();
                let id = {
                    let mut identity = hub.identity.lock();
                    if is_cancelled() {
                        return;
                    }
                    if resume.is_none() || identity.is_none() {
                        *identity =
                            Some(install.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()));
                    }
                    identity.clone().unwrap_or_default()
                };
                let payload = build_payload(&view.draft, &hub.context(&view, &id, files.clone()));
                let uploader = Uploader {
                    transport: transport.as_ref(),
                    endpoint: endpoint(),
                    sleep: &|d| std::thread::sleep(d),
                    cancelled: &is_cancelled,
                    on_state: &|state| {
                        if !matches!(state, UploadState::Sent(_)) {
                            hub.set(|v| {
                                if !is_cancelled() {
                                    v.upload = state;
                                }
                            });
                        }
                    },
                };
                let resumed = resume.is_some();
                let result = uploader.send(&payload, &files, resume);
                let days = watch_days(&view.draft, view.sharing);
                let mut committed = false;
                if let UploadState::Sent(sent) = &result {
                    let shown = anonymous_identity(&id);
                    let report = SentReport {
                        id: sent.id.clone(),
                        issue_url: sent.issue_url.clone(),
                        issue_number: sent.issue_number,
                        name: sent.name.clone().unwrap_or(shown.name),
                        colors: shown.colors,
                        angle: shown.angle,
                        watch_until: (days > 0).then(|| watch_end_date(now_ms())),
                        watch_turns_off: !view.sharing,
                    };
                    hub.set(|v| {
                        if !is_cancelled() {
                            v.upload = result.clone();
                            v.sent = Some(report);
                            committed = true;
                        }
                    });
                }
                if let UploadState::Sent(sent) = &result
                    && committed
                    && days > 0
                    && let Some(client) = ardia_telemetry::client()
                {
                    client.start_watch(&sent.id, days);
                }
                if let UploadState::Sent(sent) = &result
                    && committed
                {
                    let mut props = serde_json::Map::new();
                    props.insert("kind".into(), serde_json::json!(view.draft.kind.value()));
                    props.insert(
                        "has_recording".into(),
                        serde_json::json!(files.iter().any(|f| f.name == "recording.mp4")),
                    );
                    props.insert(
                        "has_trace".into(),
                        serde_json::json!(files.iter().any(|f| f.name == "trace.json.gz")),
                    );
                    props.insert("attachments".into(), serde_json::json!(files.len()));
                    props.insert(
                        "watch".into(),
                        serde_json::json!(watch_days(&view.draft, view.sharing) > 0),
                    );
                    props.insert("upload_ms".into(), serde_json::json!(sent.upload_ms));
                    props.insert("bytes".into(), serde_json::json!(sent.bytes));
                    props.insert("retries".into(), serde_json::json!(sent.retries));
                    props.insert("resumed".into(), serde_json::json!(resumed));
                    props.insert("restarted".into(), serde_json::json!(restart.is_some()));
                    props.insert(
                        "restart_reason".into(),
                        serde_json::json!(crate::report_telemetry::restart_reason_name(restart)),
                    );
                    crate::report_telemetry::recording_properties(&view.recording, &mut props);
                    props.insert(
                        "sends_files".into(),
                        serde_json::json!(crate::report_telemetry::SENDS_REPORT_FILES),
                    );
                    ardia_telemetry::capture_for("report_sent", props, consent.as_ref());
                }
                if let UploadState::Failed {
                    stage,
                    class,
                    status,
                    attempts,
                    ..
                } = &result
                    && !is_cancelled()
                {
                    let failure = crate::report_telemetry::Failure {
                        stage: *stage,
                        class: *class,
                        status: *status,
                        attempts: *attempts,
                    };
                    ardia_telemetry::capture_for(
                        crate::report_telemetry::REPORT_FAILED_EVENT,
                        crate::report_telemetry::failed_properties(
                            &failure,
                            view.draft.kind.value(),
                            resumed,
                            restart,
                            files.len(),
                        ),
                        consent.as_ref(),
                    );
                }
            })
            .map(|handle| self.track_worker(handle));
        if let Err(problem) = spawned {
            log::warn!("report couldn't send: {problem}");
            self.set(|v| v.upload = before_send);
        }
    }
}

fn remove_quietly(path: &str) {
    if let Err(problem) = std::fs::remove_file(path)
        && problem.kind() != std::io::ErrorKind::NotFound
    {
        log::debug!("report file couldn't be removed: {problem}");
    }
}

static HUB: OnceLock<Arc<ReportHub>> = OnceLock::new();

pub fn hub() -> Option<&'static Arc<ReportHub>> {
    HUB.get()
}

impl crate::coordinator::AppCoordinator {
    pub fn start_report(&self) -> &'static Arc<ReportHub> {
        HUB.get_or_init(|| {
            let hub = ReportHub::new(
                crate::net::shared_when_first_used(),
                Some(Arc::clone(&self.store)),
                self.data_dir(),
                Some(Arc::new(MainThreadTracer {
                    coordinator: self.weak(),
                })),
            );
            let asking = self.weak();
            hub.ask_before_stopping_with(Arc::new(move |window, answer| {
                let Some(coordinator) = asking.upgrade() else {
                    return answer(false);
                };
                coordinator.post(move |c| {
                    let Some(window) = window else {
                        return answer(false);
                    };
                    let reply = c.ask_in_window_titled(
                        &window,
                        ardia_ui::Confirmation {
                            title: STOP_SENDING_TITLE.into(),
                            message: STOP_SENDING_MESSAGE.into(),
                            confirm: STOP_SENDING_CONFIRM.into(),
                            destructive: false,
                        },
                        STOP_SENDING_CANCEL,
                    );
                    c.spawn(async move { answer(reply.await.unwrap_or(false)) });
                });
            }));
            let weak = self.weak();
            hub.subscribe(Arc::new(move || {
                if let Some(coordinator) = weak.upgrade() {
                    coordinator
                        .signal
                        .emit(ardia_ui::host_data::HostTopics::PEOPLE);
                }
            }));
            hub
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::stub::{StubTransport, json as reply};
    use ardia_engine::BrowserEngine;
    use ardia_ui::report::state::ReportSource;
    use std::cell::RefCell;

    fn send_with(stub: &StubTransport, files: &[ReportFile]) -> (UploadState, Vec<UploadState>) {
        let states = RefCell::new(Vec::new());
        let uploader = Uploader {
            transport: stub,
            endpoint: "http://stub/api/feedback".into(),
            sleep: &|_| {},
            cancelled: &|| false,
            on_state: &|s| states.borrow_mut().push(s),
        };
        let result = uploader.send(&json!({"title": "t"}), files, None);
        (result, states.into_inner())
    }

    #[test]
    fn creates_uploads_and_completes_against_a_stub() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("recording.mp4");
        std::fs::write(&path, b"abc").expect("write");
        let files = vec![ReportFile {
            name: "recording.mp4".into(),
            path: path.to_string_lossy().into_owned(),
            bytes: 3,
            kind: "video/mp4".into(),
        }];
        let stub = StubTransport::new(Box::new(|method, url, _| match (method, url) {
            ("POST", "http://stub/api/feedback") => reply(
                201,
                json!({"id": "r1", "upload_token": "tok", "name": "Brave Otter"}),
            ),
            ("PUT", _) => reply(200, json!({})),
            _ => reply(
                200,
                json!({"id": "r1", "issue_url": "https://github.com/a/b/issues/9"}),
            ),
        }));
        let (result, states) = send_with(&stub, &files);
        let UploadState::Sent(sent) = result else {
            panic!("not sent");
        };
        assert_eq!(sent.issue_number, Some(9));
        assert_eq!(sent.name.as_deref(), Some("Brave Otter"));
        assert!(matches!(states[0], UploadState::Creating));
        let calls = stub.calls.lock();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            calls[1].1,
            "http://stub/api/feedback/r1/files/recording.mp4"
        );
        assert!(
            calls[0]
                .2
                .iter()
                .any(|(k, v)| k == INGEST_KEY_HEADER && v == APP_INGEST_KEY)
        );
        assert!(
            calls[2]
                .2
                .iter()
                .any(|(k, v)| k == "Authorization" && v == "Bearer tok")
        );
        assert_eq!(calls[2].1, "http://stub/api/feedback/r1/complete");
    }

    #[test]
    fn server_errors_retry_then_fail_with_the_old_copy() {
        let stub = StubTransport::new(Box::new(|_, _, _| reply(500, json!({}))));
        let (result, _) = send_with(&stub, &[]);
        assert!(matches!(
            &result,
            UploadState::Failed {
                stage: FailedStage::Create,
                attempts: 3,
                ..
            }
        ));
        assert_eq!(stub.calls.lock().len(), 3);
        let rejected = StubTransport::new(Box::new(|_, _, _| {
            reply(422, json!({"message": "Bad title"}))
        }));
        let (result, _) = send_with(&rejected, &[]);
        let UploadState::Failed {
            message, attempts, ..
        } = result
        else {
            panic!("not failed");
        };
        assert_eq!(attempts, 1);
        assert!(message.contains("Bad title"));
    }

    struct MockBackend {
        stops: Mutex<Vec<StopDone>>,
        cancels: std::sync::atomic::AtomicUsize,
    }

    impl MockBackend {
        fn new() -> Arc<MockBackend> {
            Arc::new(MockBackend {
                stops: Mutex::new(Vec::new()),
                cancels: std::sync::atomic::AtomicUsize::new(0),
            })
        }
    }

    impl RecorderBackend for MockBackend {
        fn stop(&self, done: StopDone) {
            self.stops.lock().push(done);
        }

        fn cancel(&self) {
            self.cancels.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct DirectTracer(Arc<ardia_engine::MockBrowserEngine>);

    impl EngineTracer for DirectTracer {
        fn begin(&self, done: TraceBegun) {
            done(futures::executor::block_on(self.0.begin_tracing()).unwrap_or(false));
        }

        fn end(&self, keep: bool, done: TraceEnded) {
            done(
                futures::executor::block_on(self.0.end_tracing(keep))
                    .ok()
                    .flatten(),
            );
        }
    }

    fn opened(dir: &std::path::Path, tracer: Option<Arc<dyn EngineTracer>>) -> Arc<ReportHub> {
        let hub = ReportHub::new(None, None, Some(dir.to_path_buf()), tracer);
        hub.command(ReportCommand::Open {
            window: WindowId::new("w"),
            source: ReportSource::Menu,
        });
        hub
    }

    #[test]
    fn recording_walks_the_old_state_machine() {
        let dir = tempfile::tempdir().expect("dir");
        let hub = opened(dir.path(), None);
        let plan = hub.plan_recording().expect("plan");
        assert!(plan.path.ends_with(RECORDING_FILE));
        assert!(plan.path.starts_with(dir.path().join(DRAFTS_FOLDER)));
        assert!(!plan.include_pages);
        assert_eq!(hub.view().recording, RecordingState::Starting);
        assert!(hub.view().recording.hides_sheet());
        assert!(hub.plan_recording().is_none());
        let backend = MockBackend::new();
        hub.recording_started(false, backend.clone());
        hub.recording_tick(1.2);
        hub.recording_tick(1.6);
        assert_eq!(
            hub.view().recording,
            RecordingState::Recording {
                seconds: 1.2,
                include_pages: false
            }
        );
        hub.command(ReportCommand::StopRecording);
        assert_eq!(
            hub.view().recording,
            RecordingState::Saving {
                include_pages: false
            }
        );
        std::fs::write(&plan.path, b"mp4").expect("write");
        let done = backend.stops.lock().pop().expect("stop asked");
        done(Some(Finished {
            path: plan.path.to_string_lossy().into_owned(),
            seconds: 2.0,
            bytes: 3,
            thumbnail: None,
            picture_in_picture: false,
            withheld_windows: 0,
        }));
        let view = hub.view();
        let recorded = view.recording.recorded().expect("ready");
        assert_eq!(recorded.bytes, 3);
        assert!(!view.recording.hides_sheet());
        let files = hub.files();
        assert_eq!(files[0].name, RECORDING_FILE);
        assert_eq!(files[0].kind, "video/mp4");
        hub.command(ReportCommand::SetIncludePages(true));
        assert!(!hub.view().draft.include_pages);
        hub.command(ReportCommand::SetWatching(true));
        assert!(hub.view().watching);
        hub.command(ReportCommand::SetAttachedOpen(true));
        assert!(!hub.view().watching);
        hub.command(ReportCommand::DiscardRecording);
        assert_eq!(hub.view().recording, RecordingState::None);
        assert!(!plan.path.exists());
        assert!(hub.files().is_empty());
    }

    #[test]
    fn recording_failures_use_the_old_copy() {
        let dir = tempfile::tempdir().expect("dir");
        let hub = opened(dir.path(), None);
        hub.plan_recording().expect("plan");
        hub.recording_start_failed();
        assert_eq!(
            hub.view().recording,
            RecordingState::Failed {
                message: RECORD_FAILED.into()
            }
        );
        hub.plan_recording().expect("plan again");
        let backend = MockBackend::new();
        hub.recording_started(true, backend.clone());
        hub.command(ReportCommand::StopRecording);
        let done = backend.stops.lock().pop().expect("stop asked");
        done(None);
        assert_eq!(
            hub.view().recording,
            RecordingState::Failed {
                message: RECORDING_SAVE_FAILED.into()
            }
        );
        hub.plan_recording().expect("plan third");
        hub.recording_started(false, backend.clone());
        hub.command(ReportCommand::DiscardRecording);
        assert_eq!(backend.cancels.load(Ordering::SeqCst), 1);
        assert_eq!(hub.view().recording, RecordingState::None);
        let late = MockBackend::new();
        hub.recording_started(false, late.clone());
        assert_eq!(late.cancels.load(Ordering::SeqCst), 1);
        assert_eq!(hub.view().recording, RecordingState::None);
    }

    #[test]
    fn private_windows_keep_pages_hidden() {
        let dir = tempfile::tempdir().expect("dir");
        let hub = opened(dir.path(), None);
        hub.command(ReportCommand::SetIncludePages(true));
        assert!(hub.plan_recording().expect("plan").include_pages);
        hub.command(ReportCommand::DiscardRecording);
        hub.set(|v| v.private_window = true);
        assert!(!hub.plan_recording().expect("plan").include_pages);
        hub.command(ReportCommand::DiscardRecording);
        hub.command(ReportCommand::SetIncludePages(false));
        assert!(hub.view().draft.include_pages);
    }

    #[test]
    fn slow_reports_trace_the_engine_while_recording() {
        let dir = tempfile::tempdir().expect("dir");
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let hub = opened(
            dir.path(),
            Some(Arc::new(DirectTracer(Arc::clone(&engine)))),
        );
        hub.command(ReportCommand::SetTrace(true));
        assert!(!hub.view().draft.trace);
        hub.command(ReportCommand::SetKind(ReportKind::Slow));
        hub.command(ReportCommand::SetTrace(true));
        assert!(hub.view().draft.trace);
        hub.plan_recording().expect("plan");
        assert_eq!(hub.view().trace, TraceState::Tracing);
        assert!(engine.is_tracing(), "tracing began");
        let backend = MockBackend::new();
        hub.recording_started(false, backend);
        hub.recording_tick(5.0);
        assert_eq!(hub.view().trace, TraceState::Tracing);
        hub.recording_tick(f64::from(TRACE_MAX_SECONDS));
        hub.settle();
        assert_eq!(hub.view().trace, TraceState::Failed);
        assert!(!engine.is_tracing());
        hub.command(ReportCommand::DiscardRecording);
        let _ = futures::executor::block_on(engine.begin_tracing());
        hub.plan_recording().expect("plan while busy");
        assert_eq!(
            hub.view().trace,
            TraceState::Failed,
            "a busy engine fails the trace"
        );
        hub.command(ReportCommand::DiscardRecording);
        assert!(engine.is_tracing(), "the other trace keeps running");
    }

    #[test]
    fn traces_attach_gzipped_only_for_slow_reports() {
        let dir = tempfile::tempdir().expect("dir");
        let raw = dir.path().join("raw.json");
        std::fs::write(&raw, br#"{"traceEvents":[]}"#).expect("raw");
        let gz = dir.path().join(TRACE_FILE);
        let bytes = gzip_file(&raw, &gz).expect("gzip");
        let mut text = String::new();
        std::io::Read::read_to_string(
            &mut flate2::read::GzDecoder::new(std::fs::File::open(&gz).expect("open")),
            &mut text,
        )
        .expect("gunzip");
        assert_eq!(text, r#"{"traceEvents":[]}"#);
        let hub = opened(dir.path(), None);
        hub.set(|v| {
            v.trace = TraceState::Ready {
                path: gz.to_string_lossy().into_owned(),
                bytes,
                seconds: 4.0,
            }
        });
        assert!(hub.files().is_empty());
        hub.command(ReportCommand::SetKind(ReportKind::Slow));
        let files = hub.files();
        assert_eq!(files[0].name, TRACE_FILE);
        assert_eq!(files[0].kind, "application/gzip");
        assert_eq!(
            hub.view().trace.status_text(),
            format!(
                "Trace attached · 4 s · {}",
                ardia_ui::report::format_bytes(bytes)
            )
        );
        hub.command(ReportCommand::Finish);
        assert!(!gz.exists());
    }

    #[test]
    fn sending_a_report_that_asks_for_the_watch_starts_it() {
        let started = crate::telemetry::test_client::start_shared(false);
        let stub = StubTransport::new(Box::new(|method, url, _| {
            if method == "POST" && url.ends_with("/feedback") {
                reply(201, json!({"id": "FB-31", "upload_token": "tok"}))
            } else {
                reply(200, json!({"id": "FB-31"}))
            }
        }));
        let hub = ReportHub::new(
            Some(stub as Arc<dyn Transport>),
            None,
            Some(started.client.data_dir().to_path_buf()),
            None,
        );
        hub.command(ReportCommand::Open {
            window: WindowId::new("w"),
            source: ReportSource::Menu,
        });
        hub.command(ReportCommand::SetTitle("Tabs vanish".into()));
        hub.command(ReportCommand::SetDescription(
            "They vanish after a restart.".into(),
        ));
        hub.command(ReportCommand::SetWatch(true));
        hub.command(ReportCommand::Send);
        hub.settle();
        let sent = hub.view().sent.clone().expect("sent");
        assert!(sent.watch_until.is_some());
        let (report, _, turned_on) = started.client.watch_status().expect("the watch started");
        assert_eq!(report, "FB-31");
        assert!(turned_on);
        assert!(started.client.is_sharing());
        started.client.stop_watch();
    }

    const SEND_WAIT: Duration = Duration::from_secs(10);

    #[derive(Default)]
    struct Gate {
        state: std::sync::Mutex<(bool, bool)>,
        bell: std::sync::Condvar,
    }

    impl Gate {
        fn pass(&self) {
            let mut state = self.state.lock().expect("gate");
            state.0 = true;
            self.bell.notify_all();
            let (state, _) = self
                .bell
                .wait_timeout_while(state, SEND_WAIT, |(_, open)| !*open)
                .expect("gate");
            assert!(state.1, "the gate opened");
        }

        fn open(&self) {
            self.state.lock().expect("gate").1 = true;
            self.bell.notify_all();
        }

        fn reached(&self) {
            let state = self.state.lock().expect("gate");
            let (state, _) = self
                .bell
                .wait_timeout_while(state, SEND_WAIT, |(arrived, _)| !*arrived)
                .expect("gate");
            assert!(state.0, "the create call arrived");
        }
    }

    struct Sending {
        hub: Arc<ReportHub>,
        stub: Arc<StubTransport>,
        gates: Arc<Vec<Gate>>,
        torn: Arc<AtomicBool>,
    }

    impl Sending {
        fn new(failed_completes: usize) -> Sending {
            let gates: Arc<Vec<Gate>> = Arc::new((0..4).map(|_| Gate::default()).collect());
            let held = Arc::clone(&gates);
            let arrivals = std::sync::atomic::AtomicUsize::new(0);
            let completes = std::sync::atomic::AtomicUsize::new(0);
            let stub = StubTransport::new(Box::new(move |method, url, _| {
                if method == "POST" && url.ends_with("/feedback") {
                    let n = arrivals.fetch_add(1, Ordering::SeqCst);
                    if let Some(gate) = held.get(n) {
                        gate.pass();
                    }
                    reply(
                        201,
                        json!({"id": format!("FB-{}", n + 1), "upload_token": "tok"}),
                    )
                } else if url.ends_with("/complete")
                    && completes.fetch_add(1, Ordering::SeqCst) < failed_completes
                {
                    reply(422, json!({"error": "invalid", "message": "Try once more"}))
                } else {
                    reply(200, json!({}))
                }
            }));
            let hub = ReportHub::new(Some(stub.clone() as Arc<dyn Transport>), None, None, None);
            let torn = Arc::new(AtomicBool::new(false));
            let seen = Arc::clone(&torn);
            let watched = Arc::downgrade(&hub);
            hub.subscribe(Arc::new(move || {
                if let Some(hub) = watched.upgrade() {
                    let view = hub.view();
                    if matches!(view.upload, UploadState::Sent(_)) != view.sent.is_some() {
                        seen.store(true, Ordering::SeqCst);
                    }
                }
            }));
            Sending {
                hub,
                stub,
                gates,
                torn,
            }
        }

        fn open_all(&self) {
            self.gates.iter().for_each(Gate::open);
        }

        fn draft(&self, title: &str) {
            self.hub.command(ReportCommand::Open {
                window: WindowId::new("w"),
                source: ReportSource::Menu,
            });
            self.hub.command(ReportCommand::SetTitle(title.into()));
            self.hub.command(ReportCommand::SetDescription(
                "They vanish after a restart.".into(),
            ));
        }

        fn listen(&self) -> std::sync::mpsc::Receiver<()> {
            let (tx, rx) = std::sync::mpsc::channel();
            self.hub.subscribe(Arc::new(move || {
                let _ = tx.send(());
            }));
            rx
        }

        fn wait_for(&self, done: impl Fn(&ReportView) -> bool) -> Arc<ReportView> {
            let changed = self.listen();
            let deadline = Instant::now() + SEND_WAIT;
            loop {
                let view = self.hub.view();
                assert!(
                    !self.torn.load(Ordering::SeqCst),
                    "Sent and its confirmation arrive in one update"
                );
                if done(&view) {
                    return view;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(!left.is_zero(), "timed out at {:?}", view.upload);
                let _ = changed.recv_timeout(left);
            }
        }

        fn created_bodies(&self) -> Vec<String> {
            self.stub
                .calls
                .lock()
                .iter()
                .filter(|(method, url, _, _)| method == "POST" && url.ends_with("/feedback"))
                .map(|(_, _, _, body)| {
                    String::from_utf8_lossy(body.as_deref().unwrap_or_default()).into_owned()
                })
                .collect()
        }

        fn posts(&self, suffix: &str) -> usize {
            self.stub
                .calls
                .lock()
                .iter()
                .filter(|(method, url, _, _)| method == "POST" && url.ends_with(suffix))
                .count()
        }

        fn sent_id(view: &ReportView) -> Option<String> {
            view.sent.as_ref().map(|sent| sent.id.clone())
        }
    }

    #[test]
    fn rapid_sends_create_one_report() {
        let sending = Sending::new(0);
        sending.draft("Tabs vanish");
        sending.hub.command(ReportCommand::Send);
        assert!(
            sending.hub.view().upload.busy(),
            "the sheet shows Sending the moment Send is pressed"
        );
        assert!(!sending.hub.view().may_start_sending());
        sending.hub.command(ReportCommand::Send);
        sending.hub.command(ReportCommand::Send);
        sending.open_all();
        let view = sending.wait_for(|v| matches!(v.upload, UploadState::Sent(_)));
        assert!(
            view.sent.is_some(),
            "the upload and the confirmation arrive together"
        );
        sending.hub.command(ReportCommand::Send);
        assert!(
            matches!(sending.hub.view().upload, UploadState::Sent(_)),
            "a Send after Sent claims nothing"
        );
        assert_eq!(sending.posts("/feedback"), 1);
        assert_eq!(sending.posts("/complete"), 1);
    }

    #[test]
    fn try_again_after_a_failed_upload_sends_it() {
        let sending = Sending::new(1);
        sending.open_all();
        sending.draft("Tabs vanish");
        sending.hub.command(ReportCommand::Send);
        let failed = sending.wait_for(|v| matches!(v.upload, UploadState::Failed { .. }));
        assert!(failed.sent.is_none());
        assert!(failed.may_start_sending(), "Try Again is enabled");
        sending.hub.command(ReportCommand::Send);
        let view = sending.wait_for(|v| v.sent.is_some());
        assert_eq!(Sending::sent_id(&view).as_deref(), Some("FB-2"));
        assert_eq!(sending.posts("/complete"), 2);
    }

    #[test]
    fn a_new_report_sends_after_a_sent_one() {
        let sending = Sending::new(0);
        sending.open_all();
        sending.draft("Tabs vanish");
        sending.hub.command(ReportCommand::Send);
        let first = sending.wait_for(|v| v.sent.is_some());
        assert_eq!(Sending::sent_id(&first).as_deref(), Some("FB-1"));
        sending.hub.command(ReportCommand::Close);
        sending.draft("Downloads stall");
        let fresh = sending.hub.view();
        assert!(fresh.sent.is_none() && fresh.may_start_sending());
        assert_eq!(fresh.draft.title, "Downloads stall");
        sending.hub.command(ReportCommand::Send);
        let second = sending.wait_for(|v| v.sent.is_some());
        assert_eq!(Sending::sent_id(&second).as_deref(), Some("FB-2"));
        assert_eq!(sending.posts("/feedback"), 2);
    }

    #[test]
    fn a_stopped_send_never_finishes_beside_the_next_one() {
        let sending = Sending::new(0);
        sending.draft("Tabs vanish");
        sending.hub.command(ReportCommand::Send);
        sending.gates[0].reached();
        sending.hub.command(ReportCommand::Close);
        assert_eq!(sending.hub.view().upload, UploadState::Idle);
        assert_eq!(sending.hub.view().window, None);
        sending.draft("Tabs vanish");
        sending.hub.command(ReportCommand::Send);
        sending.gates[1].reached();
        let changed = sending.listen();
        sending.gates[0].open();
        changed
            .recv_timeout(SEND_WAIT)
            .expect("the stopped send ran to its next step");
        assert_eq!(
            sending.hub.view().upload,
            UploadState::Creating,
            "the stopped send left the new one alone"
        );
        assert_eq!(sending.posts("/complete"), 0);
        sending.gates[1].open();
        let view = sending.wait_for(|v| v.sent.is_some());
        assert_eq!(Sending::sent_id(&view).as_deref(), Some("FB-2"));
        assert_eq!(sending.posts("/feedback"), 2);
        assert_eq!(sending.posts("/complete"), 1, "only the new send uploads");
    }

    #[test]
    fn a_delayed_stopped_send_never_posts_the_reopened_draft() {
        let sending = Sending::new(0);
        sending.open_all();
        sending.draft("First report");
        let parked = sending.hub.identity.lock();
        sending.hub.command(ReportCommand::Send);
        sending.hub.command(ReportCommand::Close);
        sending.draft("Second report");
        sending.hub.command(ReportCommand::Send);
        drop(parked);
        let view = sending.wait_for(|v| matches!(v.upload, UploadState::Sent(_)));
        assert!(view.sent.is_some());
        let bodies = sending.created_bodies();
        assert_eq!(bodies.len(), 1, "the stopped send never posted");
        assert!(bodies[0].contains("Second report"));
        let posted: Value = serde_json::from_str(&bodies[0]).expect("a JSON report");
        assert_eq!(
            sending.hub.identity.lock().as_deref(),
            posted.get("install_id").and_then(Value::as_str),
            "the retry identity belongs to the send that posted"
        );
    }

    #[test]
    fn a_cancelled_upload_makes_no_request() {
        let stub = StubTransport::new(Box::new(|_, _, _| reply(200, json!({}))));
        let uploader = Uploader {
            transport: stub.as_ref(),
            endpoint: "http://stub/api/feedback".into(),
            sleep: &|_| {},
            cancelled: &|| true,
            on_state: &|_| {},
        };
        let resumed = Created {
            id: "FB-1".into(),
            token: "tok".into(),
            ..Created::default()
        };
        assert_eq!(uploader.send(&json!({}), &[], None), UploadState::Idle);
        assert_eq!(
            uploader.send(&json!({}), &[], Some(resumed)),
            UploadState::Idle
        );
        assert!(stub.calls.lock().is_empty());
    }

    #[test]
    fn stopping_while_a_state_is_published_makes_no_request() {
        let created = Created {
            id: "FB-1".into(),
            token: "tok".into(),
            ..Created::default()
        };
        let file = ReportFile {
            name: "a".into(),
            path: "/nonexistent/a".into(),
            bytes: 3,
            kind: "application/gzip".into(),
        };
        let cases: [(Option<Created>, Vec<ReportFile>); 3] = [
            (None, Vec::new()),
            (Some(created.clone()), vec![file]),
            (Some(created), Vec::new()),
        ];
        for (resume, files) in cases {
            let stub = StubTransport::new(Box::new(|_, _, _| reply(200, json!({}))));
            let stopped = std::cell::Cell::new(false);
            let uploader = Uploader {
                transport: stub.as_ref(),
                endpoint: "http://stub/api/feedback".into(),
                sleep: &|_| {},
                cancelled: &|| stopped.get(),
                on_state: &|state| {
                    if state.busy() {
                        stopped.set(true);
                    }
                },
            };
            assert_eq!(uploader.send(&json!({}), &files, resume), UploadState::Idle);
            assert!(
                stub.calls.lock().is_empty(),
                "Stop Sending during a published state sends nothing"
            );
        }
    }

    type Asked = Arc<Mutex<Vec<(Option<WindowId>, StopSendingAnswer)>>>;

    fn asking_hub() -> (Arc<ReportHub>, Asked) {
        let hub = ReportHub::new(None, None, None, None);
        let asked: Asked = Arc::default();
        let log = Arc::clone(&asked);
        hub.ask_before_stopping_with(Arc::new(move |window, answer| {
            log.lock().push((window, answer));
        }));
        hub.command(ReportCommand::Open {
            window: WindowId::new("w"),
            source: ReportSource::Menu,
        });
        hub.set(|v| v.upload = UploadState::Creating);
        (hub, asked)
    }

    #[test]
    fn closing_mid_upload_asks_and_keep_sending_keeps_it_going() {
        let (hub, asked) = asking_hub();
        hub.command(ReportCommand::Close);
        hub.command(ReportCommand::Close);
        let mut asks = std::mem::take(&mut *asked.lock());
        assert_eq!(asks.len(), 1, "a second close waits for the first question");
        let (window, answer) = asks.remove(0);
        assert_eq!(window, Some(WindowId::new("w")));
        assert_eq!(hub.view().window, Some(WindowId::new("w")));
        answer(false);
        assert!(hub.view().upload.busy());
        assert_eq!(hub.view().window, Some(WindowId::new("w")));
        assert!(!hub.send_cancelled.lock().load(Ordering::Acquire));
        hub.command(ReportCommand::Close);
        assert_eq!(asked.lock().len(), 1, "it asks again after Keep Sending");
    }

    #[test]
    fn stop_sending_cancels_the_upload_and_keeps_the_draft() {
        let (hub, asked) = asking_hub();
        hub.command(ReportCommand::SetTitle("Tabs vanish".into()));
        hub.command(ReportCommand::Close);
        let (_, answer) = asked.lock().remove(0);
        answer(true);
        assert!(hub.send_cancelled.lock().load(Ordering::Acquire));
        assert_eq!(hub.view().upload, UploadState::Idle);
        assert_eq!(hub.view().window, None);
        assert_eq!(hub.view().draft.title, "Tabs vanish");
    }

    #[test]
    fn closing_while_idle_never_asks() {
        let (hub, asked) = asking_hub();
        hub.set(|v| v.upload = UploadState::Idle);
        hub.command(ReportCommand::Close);
        assert!(asked.lock().is_empty());
        assert_eq!(hub.view().window, None);
    }

    #[test]
    fn stop_sending_words_match_the_old_sheet() {
        assert_eq!(
            (
                STOP_SENDING_TITLE,
                STOP_SENDING_MESSAGE,
                STOP_SENDING_CONFIRM,
                STOP_SENDING_CANCEL
            ),
            (
                "Stop sending this report?",
                "It hasn't finished sending. Your draft stays here if you stop.",
                "Stop Sending",
                "Keep Sending"
            )
        );
    }

    fn opened_events(dir: &std::path::Path) -> Vec<Value> {
        let local = dir.join("Telemetry").join("local");
        let mut lines = Vec::new();
        for entry in std::fs::read_dir(local).into_iter().flatten().flatten() {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            lines.extend(
                text.lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .filter(|line| line["event"] == "report_sheet_opened")
                    .map(|line| line["properties"].clone()),
            );
        }
        lines
    }

    #[test]
    fn a_typed_draft_comes_back_after_a_restart_and_says_so_once() {
        let started = crate::telemetry::test_client::start_isolated(true);
        let dir = started.client.data_dir().to_path_buf();
        let saved = dir.join(crate::report_draft::SAVED_DRAFT_DOC);
        let first = ReportHub::new(None, None, Some(dir.clone()), None);
        first.command(ReportCommand::Open {
            window: WindowId::new("w"),
            source: ReportSource::Menu,
        });
        first.command(ReportCommand::SetKind(ReportKind::Idea));
        first.command(ReportCommand::SetTitle("Tabs vanish".into()));
        first.command(ReportCommand::SetDescription("After a restart.".into()));
        first.settle();
        assert!(
            std::fs::read_to_string(&saved).is_ok_and(|t| t.contains("After a restart.")),
            "the typed draft is saved"
        );
        drop(first);

        let second = ReportHub::new(None, None, Some(dir.clone()), None);
        second.command(ReportCommand::Open {
            window: WindowId::new("w"),
            source: ReportSource::CheckIn,
        });
        let view = second.view();
        assert_eq!(view.draft.title, "Tabs vanish");
        assert_eq!(view.draft.description, "After a restart.");
        assert_eq!(view.draft.kind, ReportKind::Idea);
        second.command(ReportCommand::Close);
        second.command(ReportCommand::Open {
            window: WindowId::new("w"),
            source: ReportSource::Menu,
        });
        assert!(
            started.client.persist_now(SEND_WAIT),
            "the sheet opens reached the local copy"
        );
        let opened = opened_events(&dir);
        assert_eq!(opened.len(), 3, "three sheet opens in the local copy");
        let shape = |e: &Value| {
            (
                e["source"].as_str().unwrap_or_default().to_owned(),
                e["restored_draft"].as_bool(),
                e["restored_recording"].as_bool(),
            )
        };
        assert_eq!(shape(&opened[0]), ("menu".into(), Some(false), Some(false)));
        assert_eq!(
            shape(&opened[1]),
            ("check_in".into(), Some(true), Some(false)),
            "the check-in opened it and the draft came back"
        );
        assert_eq!(
            shape(&opened[2]),
            ("menu".into(), Some(false), Some(false)),
            "a draft is restored once per launch"
        );

        second.command(ReportCommand::Finish);
        second.settle();
        assert!(!saved.exists(), "the finished draft is forgotten");
    }

    #[test]
    fn a_background_update_racing_finish_never_brings_the_draft_back() {
        let dir = tempfile::tempdir().expect("dir");
        let saved = dir.path().join(crate::report_draft::SAVED_DRAFT_DOC);
        let hub = opened(dir.path(), None);
        for round in 0..40 {
            hub.command(ReportCommand::SetTitle(format!("Tabs vanish {round}")));
            hub.settle();
            assert!(saved.exists(), "round {round} saved the draft");
            let start = Arc::new(std::sync::Barrier::new(5));
            let racers: Vec<_> = (0..4)
                .map(|n| {
                    let hub = Arc::clone(&hub);
                    let start = Arc::clone(&start);
                    std::thread::spawn(move || {
                        start.wait();
                        for _ in 0..3 {
                            hub.set(|v| v.local_events = Some(n));
                        }
                    })
                })
                .collect();
            start.wait();
            hub.command(ReportCommand::Finish);
            for racer in racers {
                racer.join().expect("racer");
            }
            hub.settle();
            assert!(!saved.exists(), "round {round} forgot the finished draft");
            hub.command(ReportCommand::Open {
                window: WindowId::new("w"),
                source: ReportSource::Menu,
            });
        }
    }

    #[test]
    fn a_restored_recording_is_reported_and_a_missing_one_is_dropped() {
        let dir = tempfile::tempdir().expect("dir");
        let video = dir.path().join("recording.mp4");
        std::fs::write(&video, b"mp4").expect("video");
        let doc = json!({
            "version": 1,
            "draft": {"kind": "bug", "title": "", "description": "", "contact": ""},
            "draftDir": dir.path(),
            "recording": {"phase": "ready", "path": video, "thumbnail": null, "seconds": 4, "bytes": 3, "includePages": false},
            "trace": null, "pending": null, "identity": null,
        });
        std::fs::write(
            dir.path().join(crate::report_draft::SAVED_DRAFT_DOC),
            doc.to_string(),
        )
        .expect("doc");
        let hub = ReportHub::new(None, None, Some(dir.path().to_path_buf()), None);
        assert_eq!(hub.restore_draft_once(), Some(true));
        assert!(hub.view().recording.recorded().is_some());
        std::fs::remove_file(&video).expect("gone");
        let later = ReportHub::new(None, None, Some(dir.path().to_path_buf()), None);
        assert_eq!(
            later.restore_draft_once(),
            Some(false),
            "the draft still comes back, as in the old app, without its missing recording"
        );
        assert!(later.view().recording.recorded().is_none());
    }

    #[test]
    fn hub_validates_before_sending() {
        let hub = ReportHub::new(None, None, None, None);
        hub.command(ReportCommand::Open {
            window: WindowId::new("w"),
            source: ReportSource::Menu,
        });
        hub.command(ReportCommand::Send);
        assert!(hub.view().show_problems);
        hub.command(ReportCommand::SetTitle("a\nb".into()));
        hub.command(ReportCommand::SetKind(ardia_ui::report::ReportKind::Idea));
        assert_eq!(hub.view().draft.kind, ardia_ui::report::ReportKind::Idea);
        hub.command(ReportCommand::SetPreview(true));
        assert!(
            hub.view()
                .payload_preview
                .as_deref()
                .is_some_and(|p| p.contains("\"kind\": \"idea\""))
        );
        hub.command(ReportCommand::Close);
        assert!(hub.view().window.is_none());
        let _: ardia_ui::report::ReportDraft = hub.view().draft.clone();
    }
}
