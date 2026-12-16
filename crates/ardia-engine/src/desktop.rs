use crate::wire_engine::acknowledged;
use std::collections::{BTreeMap, HashMap};
use std::ffi::{CString, c_char, c_void};
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, MutexGuard, Weak};
use std::thread::ThreadId;

use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};

use crate::BrowserEngine;
use crate::abi::{
    self, AcEngineDispatch, AcEngineReply, AcEngineSetEventSink, ServiceRoute, c_string, text_of,
};
use crate::bridge_event::{
    APP_OWNED_EVENTS, DECIMAL_ID_FIELDS, MAC_ONLY_EVENTS, TAB_TOPIC_EVENTS, decode_bridge_value,
};
use crate::commands::*;
use crate::engine_api::host_reply_error;
use crate::error::{EngineError, EngineResult};
use crate::events::{EngineEvent, EventBus, PromptKey};
use crate::policy::{DefaultPolicy, HostPolicy};
use crate::reply::{Finally, Reply};
use crate::services::{SecretValue, ServiceArgs, ServiceName};
use crate::types::wire_u64;
use crate::types::*;

pub use crate::engine_api::{
    ARDIA_ENGINE_API_VERSION, ArdiaEngineApi, HostCallFn, SetSinkFn, TestGateFn,
};
use crate::engine_api::{
    ARDIA_ENGINE_ERROR_BAD_ARGUMENT, ARDIA_ENGINE_ERROR_STOPPING, ARDIA_ENGINE_ERROR_UNSUPPORTED,
    ARDIA_ENGINE_ERROR_WRONG_THREAD, ARDIA_ENGINE_OK, ARDIA_ENGINE_SURFACE_WIN32,
    ARDIA_ENGINE_SURFACE_X11, ArdiaEngineWindowSurface, resolve_wayland_shell,
};

#[cfg(windows)]
use crate::windows as hidden_windows;
mod extension_requests;
#[cfg(not(windows))]
mod hidden_windows;
mod host_info;
mod host_questions;
#[path = "desktop_ops.rs"]
mod ops;
mod page_chrome;
#[path = "desktop_peek.rs"]
mod peek;
#[path = "desktop_window_flags.rs"]
mod window_flags;

pub type Done = Box<dyn FnOnce(EngineResult<Value>) + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostPayload<'a> {
    Json(&'a str),
    TooLarge,
}

pub type Sink = Arc<dyn Fn(&str, HostPayload<'_>) + Send + Sync>;
pub type Questions = Arc<dyn Fn(&Value) -> Option<Value> + Send + Sync>;

pub const MAX_HOST_EVENT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_PROMPT_EVENT_BYTES: usize = 64 * 1024;
pub const MAX_OFFER_EVENT_BYTES: usize = 2 * 1024 * 1024 + 64 * 1024;

const PROMPT_EVENTS: &[&str] = &[
    "permissionRequest",
    "extensionInstallPrompt",
    "deviceChooser",
    "castDialog",
    "passwordPrompt",
    "autofillPrompt",
    "externalApp",
    "confirmCloseWithDownloads",
];

static REJECTION_COUNTER: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();
static UNSUPPORTED_OP_COUNTER: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

pub fn count_rejected_host_input_with(counter: fn()) {
    let _ = REJECTION_COUNTER.set(counter);
}

pub fn count_unsupported_ops_with(counter: fn()) {
    let _ = UNSUPPORTED_OP_COUNTER.set(counter);
}

fn length_within(text: *const c_char, limit: usize) -> Option<usize> {
    let bytes = text.cast::<u8>();
    (0..=limit).find(|&at| unsafe { *bytes.add(at) } == 0)
}

fn admits(topic: &str, json: &[u8]) -> bool {
    let limit = if topic == "tab.opened" {
        MAX_OFFER_EVENT_BYTES
    } else {
        MAX_HOST_EVENT_BYTES
    };
    json.len() <= limit
}

pub trait DesktopTransport: Send + Sync + 'static {
    fn backend(&self) -> EngineBackend;
    fn has_host_calls(&self) -> bool;
    fn host_call(&self, verb: &str, args: &Value, window: u64, done: Done);
    fn service_dispatch(&self) -> EngineResult<(u64, AcEngineDispatch)> {
        Err(EngineError::Unsupported("dispatch engine services"))
    }
    fn engine_call(&self, name: &ServiceName, profile: &str, args: ServiceArgs) -> Reply<Value> {
        match self.service_dispatch() {
            Ok((owner, dispatch)) => {
                abi::call_service_for(owner, ServiceRoute::Dispatch(dispatch), name, profile, args)
            }
            Err(error) => Reply::err(error),
        }
    }
    fn engine_call_secret(
        &self,
        name: &ServiceName,
        profile: &str,
        args: ServiceArgs,
    ) -> Reply<SecretValue> {
        match self.service_dispatch() {
            Ok((owner, dispatch)) => abi::call_service_secret_for(
                owner,
                ServiceRoute::Dispatch(dispatch),
                name,
                profile,
                args,
            ),
            Err(error) => Reply::err(error),
        }
    }
    fn install_sink(&self, sink: Sink) -> EngineResult<()>;
    fn remove_sink(&self) {}
    fn install_questions(&self, _questions: Questions) {}
    fn remove_questions(&self) {}
    fn abandon_host_calls(&self);
    fn cancel_service_calls(&self);
    fn attach_surface(&self, _window_handle: u64) -> EngineResult<()> {
        Ok(())
    }
    fn detach_surface(&self, _window_handle: u64) {}
    fn create_hidden_window(&self, _frame: Rect) -> EngineResult<u64> {
        Err(EngineError::Unsupported(NO_HIDDEN_WINDOWS))
    }
    fn destroy_hidden_window(&self, _window_handle: u64) -> EngineResult<()> {
        Ok(())
    }
    fn close_hidden_window_later(&self, _window_handle: u64) -> EngineResult<()> {
        Ok(())
    }
    fn speaks_v2(&self) -> bool {
        false
    }
    fn stop(&self) {}
}

const NO_HIDDEN_WINDOWS: &str = "create engine windows here: attach the app's window instead";

const FIRST_HIDDEN_PARENT: u64 = 1 << 62;
const HIDDEN_PARENT_END: u64 = 1 << 63;

fn hidden_parent_of(answer: &Value) -> EngineResult<u64> {
    answer
        .get("window")
        .and_then(wire_u64)
        .filter(|window| (FIRST_HIDDEN_PARENT..HIDDEN_PARENT_END).contains(window))
        .ok_or_else(|| {
            EngineError::BadReply(format!("window.hidden answered no hidden parent: {answer}"))
        })
}

pub fn surface_status(status: i32) -> EngineResult<()> {
    match status {
        ARDIA_ENGINE_OK => Ok(()),
        ARDIA_ENGINE_ERROR_UNSUPPORTED => Err(EngineError::Unsupported("attach this window")),
        ARDIA_ENGINE_ERROR_BAD_ARGUMENT => Err(EngineError::bad_argument(
            "the engine refused that window surface",
        )),
        ARDIA_ENGINE_ERROR_WRONG_THREAD => Err(EngineError::WrongThread),
        ARDIA_ENGINE_ERROR_STOPPING => Err(EngineError::NotStarted),
        other => Err(EngineError::failed(format!(
            "attaching the window failed with status {other}"
        ))),
    }
}

static ATTACHMENT: Mutex<Option<(u64, Sink)>> = Mutex::new(None);
static QUESTIONER: Mutex<Option<(u64, Questions)>> = Mutex::new(None);
static NEXT_ATTACHMENT: AtomicU64 = AtomicU64::new(1);
static NEXT_TAB_KEY: AtomicU64 = AtomicU64::new(1);
static NEXT_TRANSPORT: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static ANSWERING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn answering_a_question() -> bool {
    ANSWERING.with(|depth| depth.get() > 0)
}

pub fn wire_profile_name(folder: &str) -> &str {
    if folder == "Default" {
        ""
    } else {
        folder.strip_prefix("Profile ").unwrap_or(folder)
    }
}

fn service_profile(profile_dir: &str) -> &str {
    let folder = profile_dir
        .rsplit(['/', '\\'])
        .next()
        .filter(|folder| !folder.is_empty())
        .unwrap_or(profile_dir);
    if folder == "Default" || folder.starts_with("Profile ") {
        wire_profile_name(folder)
    } else {
        profile_dir
    }
}

pub fn profile_folder(name: &str) -> String {
    if name.is_empty() {
        "Default".to_owned()
    } else if name.contains('@') {
        name.to_owned()
    } else {
        format!("Profile {name}")
    }
}

fn fresh_tab_key() -> String {
    format!("t{}", NEXT_TAB_KEY.fetch_add(1, Ordering::Relaxed))
}

unsafe extern "C" fn desktop_event(
    context: *mut c_void,
    topic: *const c_char,
    json: *const c_char,
) {
    if topic.is_null() {
        return;
    }
    let attachment = context as usize as u64;
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let sink = ATTACHMENT
            .lock()
            .as_ref()
            .filter(|(current, _)| *current == attachment)
            .map(|(_, sink)| sink.clone());
        let (Some(sink), Some(topic)) = (sink, text_of(topic)) else {
            return;
        };
        if json.is_null() {
            return sink(&topic, HostPayload::Json("{}"));
        }
        let Some(length) = length_within(json, MAX_HOST_EVENT_BYTES) else {
            return sink(&topic, HostPayload::TooLarge);
        };
        let bytes = unsafe { std::slice::from_raw_parts(json.cast::<u8>(), length) };
        if !admits(&topic, bytes) {
            return sink(&topic, HostPayload::TooLarge);
        }
        sink(&topic, HostPayload::Json(&String::from_utf8_lossy(bytes)));
    }));
}

unsafe extern "C" fn desktop_ask(
    context: *mut c_void,
    question: *const c_char,
    answer: AcEngineReply,
    answer_context: *mut c_void,
) {
    if question.is_null() {
        return;
    }
    let installed = context as usize as u64;
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let questions = QUESTIONER
            .lock()
            .as_ref()
            .filter(|(current, _)| *current == installed)
            .map(|(_, questions)| questions.clone());
        let Some(questions) = questions else {
            return;
        };
        let Some(length) = length_within(question, MAX_HOST_EVENT_BYTES) else {
            return;
        };
        let bytes = unsafe { std::slice::from_raw_parts(question.cast::<u8>(), length) };
        let Ok(question) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        ANSWERING.with(|depth| depth.set(depth.get() + 1));
        let answered = Finally::new(|| ANSWERING.with(|depth| depth.set(depth.get() - 1)));
        let reply = questions(&question);
        drop(answered);
        let Some(reply) = reply.and_then(|reply| CString::new(reply.to_string()).ok()) else {
            return;
        };
        unsafe { answer(answer_context, reply.as_ptr()) };
    }));
}

struct NativeLink {
    owner: ThreadId,
    set_sink: SetSinkFn,
    attachment: AtomicU64,
}

impl NativeLink {
    fn here(set_sink: SetSinkFn) -> Self {
        Self {
            owner: std::thread::current().id(),
            set_sink,
            attachment: AtomicU64::new(0),
        }
    }

    fn check(&self) -> EngineResult<()> {
        if std::thread::current().id() == self.owner {
            Ok(())
        } else {
            Err(EngineError::WrongThread)
        }
    }

    fn attach(&self, sink: Sink) -> EngineResult<()> {
        self.check()?;
        let id = {
            let mut slot = ATTACHMENT.lock();
            if slot.is_some() {
                return Err(EngineError::AlreadyRunning);
            }
            let id = NEXT_ATTACHMENT.fetch_add(1, Ordering::Relaxed);
            *slot = Some((id, sink));
            id
        };
        self.attachment.store(id, Ordering::Release);
        unsafe { (self.set_sink)(Some(desktop_event), id as usize as *mut c_void) };
        Ok(())
    }

    fn detach(&self) {
        let id = self.attachment.swap(0, Ordering::AcqRel);
        if id == 0 {
            return;
        }
        if self.check().is_ok() && !answering_a_question() {
            unsafe { (self.set_sink)(None, std::ptr::null_mut()) };
        }
        let mut slot = ATTACHMENT.lock();
        if slot.as_ref().is_some_and(|(current, _)| *current == id) {
            *slot = None;
        }
    }
}

pub struct ApiTransport {
    api: ArdiaEngineApi,
    backend: EngineBackend,
    link: NativeLink,
    instance: u64,
    questioner: AtomicU64,
    stopped: std::sync::atomic::AtomicBool,
}

fn close_late_open(host_call: HostCallFn, owner: ThreadId, args: &Value, window: u64) -> Done {
    let key = args.get("key").and_then(Value::as_str).map(str::to_owned);
    let adopt = args.get("adopt").and_then(Value::as_str).map(str::to_owned);
    Box::new(move |answer| {
        if matches!(answer, Err(EngineError::Cancelled)) {
            return;
        }
        if std::thread::current().id() != owner {
            log::warn!("a tab opened after teardown answered off the main thread and stays open");
            return;
        }
        let mut calls = Vec::new();
        if let Some(key) = key {
            calls.push(("tab.close", json!({ "key": key }), window));
        }
        if answer.is_err()
            && let Some(adopt) = adopt
        {
            calls.push(("tab.discard", json!({ "adopt": adopt }), 0));
        }
        for (verb, args, window) in calls {
            let (Ok(verb), Ok(args)) = (
                c_string(verb, "the host verb"),
                c_string(&args.to_string(), "the host arguments"),
            ) else {
                continue;
            };
            unsafe {
                host_call(
                    verb.as_ptr(),
                    args.as_ptr(),
                    window,
                    abi::ignore_reply,
                    std::ptr::null_mut(),
                )
            };
        }
    })
}

impl ApiTransport {
    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn new(api: *const ArdiaEngineApi, backend: EngineBackend) -> EngineResult<Self> {
        let api = unsafe { ArdiaEngineApi::read(api) }?;
        let (Some(set_sink), Some(_), Some(_)) =
            (api.set_event_sink, api.host_call, api.engine_call)
        else {
            return Err(EngineError::NotLoaded(
                "the engine API table is missing calls".into(),
            ));
        };
        Ok(Self {
            api,
            backend,
            link: NativeLink::here(set_sink),
            instance: NEXT_TRANSPORT.fetch_add(1, Ordering::Relaxed),
            questioner: AtomicU64::new(0),
            stopped: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn usable(&self) -> EngineResult<()> {
        self.link.check()?;
        if answering_a_question() {
            Err(EngineError::failed(
                "the app called the engine while answering one of its questions",
            ))
        } else if self.stopped.load(Ordering::Acquire) {
            Err(EngineError::NotStarted)
        } else {
            Ok(())
        }
    }

    fn call_now(&self, verb: &str, args: &Value, window: u64) -> EngineResult<Value> {
        let slot: Arc<Mutex<Option<EngineResult<Value>>>> = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        self.host_call(
            verb,
            args,
            window,
            Box::new(move |answer| *filled.lock() = Some(answer)),
        );
        let answer = slot.lock().take();
        answer.unwrap_or_else(|| {
            Err(EngineError::failed(format!(
                "the host answers {verb} later; it must answer at once"
            )))
        })
    }

    fn make_hidden_parent(&self) -> EngineResult<u64> {
        match self.call_now("window.hidden", &json!({}), 0) {
            Ok(answer) => hidden_parent_of(&answer),
            Err(EngineError::Unsupported(_)) => Err(EngineError::Unsupported(NO_HIDDEN_WINDOWS)),
            Err(error) => Err(error),
        }
    }

    fn release_hidden_parent(&self, window_handle: u64) -> EngineResult<()> {
        if self.usable().is_err() {
            return Ok(());
        }
        self.call_now("window.op", &json!({ "op": "close" }), window_handle)
            .map(|_| ())
    }

    pub fn test_gate_refusal(&self) -> Option<String> {
        self.usable().ok()?;
        let gate = self.api.test_gate_refusal?;
        text_of(unsafe { gate() }).filter(|text| !text.is_empty())
    }
}

impl Drop for ApiTransport {
    fn drop(&mut self) {
        self.remove_questions();
        self.link.detach();
        abi::abandon_host_calls(self.instance);
        abi::cancel_service_calls(self.instance);
    }
}

impl DesktopTransport for ApiTransport {
    fn backend(&self) -> EngineBackend {
        self.backend
    }

    fn has_host_calls(&self) -> bool {
        true
    }

    fn host_call(&self, verb: &str, args: &Value, window: u64, done: Done) {
        if let Err(error) = self.usable() {
            return done(Err(error));
        }
        let host_call = self
            .api
            .host_call
            .expect("checked when the table was accepted");
        let (verb_c, args_c) = match (
            c_string(verb, "the host verb"),
            c_string(&args.to_string(), "the host arguments"),
        ) {
            (Ok(verb), Ok(args)) => (verb, args),
            (Err(error), _) | (_, Err(error)) => return done(Err(error)),
        };
        let if_abandoned = (verb == "tab.create")
            .then(|| close_late_open(host_call, self.link.owner, args, window));
        abi::call_owned(
            self.instance,
            verb,
            move |answer| done(answer.map_err(host_reply_error)),
            if_abandoned,
            |reply, context| unsafe {
                host_call(verb_c.as_ptr(), args_c.as_ptr(), window, reply, context)
            },
        );
    }

    fn service_dispatch(&self) -> EngineResult<(u64, AcEngineDispatch)> {
        self.usable()?;
        Ok((
            self.instance,
            self.api
                .engine_call
                .expect("checked when the table was accepted"),
        ))
    }

    fn install_sink(&self, sink: Sink) -> EngineResult<()> {
        self.link.attach(sink)
    }

    fn remove_sink(&self) {
        self.link.detach();
    }

    fn install_questions(&self, questions: Questions) {
        let Some(set_handler) = self.api.set_question_handler else {
            return;
        };
        if self.usable().is_err() {
            return;
        }
        let installed = NEXT_ATTACHMENT.fetch_add(1, Ordering::Relaxed);
        {
            let mut slot = QUESTIONER.lock();
            if slot.is_some() {
                return;
            }
            *slot = Some((installed, questions));
        }
        self.questioner.store(installed, Ordering::Release);
        unsafe { set_handler(Some(desktop_ask), installed as usize as *mut c_void) };
    }

    fn remove_questions(&self) {
        let installed = self.questioner.swap(0, Ordering::AcqRel);
        if installed == 0 {
            return;
        }
        if self.link.check().is_ok()
            && !answering_a_question()
            && let Some(set_handler) = self.api.set_question_handler
        {
            unsafe { set_handler(None, std::ptr::null_mut()) };
        }
        let mut slot = QUESTIONER.lock();
        if slot
            .as_ref()
            .is_some_and(|(current, _)| *current == installed)
        {
            *slot = None;
        }
    }

    fn abandon_host_calls(&self) {
        abi::abandon_host_calls(self.instance);
    }

    fn cancel_service_calls(&self) {
        abi::cancel_service_calls(self.instance);
    }

    fn speaks_v2(&self) -> bool {
        self.api.speaks_v2()
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    fn attach_surface(&self, window_handle: u64) -> EngineResult<()> {
        self.usable()?;
        let (Some(attach), Some(_)) = (self.api.attach_window, self.api.detach_window) else {
            return Ok(());
        };
        let surface = match (self.backend, self.api.wayland_display()) {
            (EngineBackend::Linux, Some(display)) => {
                let shell = resolve_wayland_shell(window_handle).ok_or_else(|| {
                    EngineError::bad_argument("the Wayland window has no xdg_surface to host pages")
                })?;
                ArdiaEngineWindowSurface::wayland(display, shell)
            }
            (EngineBackend::Linux, None) => {
                ArdiaEngineWindowSurface::new(ARDIA_ENGINE_SURFACE_X11, window_handle)
            }
            _ => ArdiaEngineWindowSurface::new(ARDIA_ENGINE_SURFACE_WIN32, window_handle),
        };
        let status = catch_unwind(AssertUnwindSafe(|| unsafe { attach(&surface) }))
            .map_err(|_| EngineError::failed("the engine failed while attaching the window"))?;
        surface_status(status)
    }

    fn detach_surface(&self, window_handle: u64) {
        if self.usable().is_err() || self.api.attach_window.is_none() {
            return;
        }
        if let Some(detach) = self.api.detach_window {
            let _ = catch_unwind(AssertUnwindSafe(|| unsafe { detach(window_handle) }));
        }
    }

    fn create_hidden_window(&self, frame: Rect) -> EngineResult<u64> {
        self.usable()?;
        match self.backend {
            EngineBackend::Windows => hidden_windows::create_hidden_window(frame),
            EngineBackend::Linux => self.make_hidden_parent(),
            _ => Err(EngineError::Unsupported(NO_HIDDEN_WINDOWS)),
        }
    }

    fn destroy_hidden_window(&self, window_handle: u64) -> EngineResult<()> {
        match self.backend {
            EngineBackend::Windows => hidden_windows::destroy_hidden_window(window_handle),
            EngineBackend::Linux => self.release_hidden_parent(window_handle),
            _ => Ok(()),
        }
    }

    fn close_hidden_window_later(&self, window_handle: u64) -> EngineResult<()> {
        match self.backend {
            EngineBackend::Windows => hidden_windows::close_hidden_window_later(window_handle),
            _ => Ok(()),
        }
    }
}

pub struct ServiceTransport {
    dispatch: AcEngineDispatch,
    backend: EngineBackend,
    link: NativeLink,
    instance: u64,
}

impl ServiceTransport {
    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn new(
        dispatch: AcEngineDispatch,
        set_sink: AcEngineSetEventSink,
        backend: EngineBackend,
    ) -> Self {
        Self {
            dispatch,
            backend,
            link: NativeLink::here(set_sink),
            instance: NEXT_TRANSPORT.fetch_add(1, Ordering::Relaxed),
        }
    }
}

impl Drop for ServiceTransport {
    fn drop(&mut self) {
        self.link.detach();
        abi::cancel_service_calls(self.instance);
    }
}

impl DesktopTransport for ServiceTransport {
    fn backend(&self) -> EngineBackend {
        self.backend
    }

    fn has_host_calls(&self) -> bool {
        false
    }

    fn host_call(&self, _verb: &str, _args: &Value, _window: u64, done: Done) {
        done(Err(EngineError::Unsupported(
            "drive windows and tabs: this engine exposes services only",
        )))
    }

    fn service_dispatch(&self) -> EngineResult<(u64, AcEngineDispatch)> {
        self.link.check()?;
        Ok((self.instance, self.dispatch))
    }

    fn install_sink(&self, sink: Sink) -> EngineResult<()> {
        self.link.attach(sink)
    }

    fn remove_sink(&self) {
        self.link.detach();
    }

    fn abandon_host_calls(&self) {}

    fn cancel_service_calls(&self) {
        abi::cancel_service_calls(self.instance);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Live,
    Opening {
        close: bool,
        show: bool,
    },
}

#[derive(Clone, Debug, Default)]
struct DesktopTab {
    key: String,
    window: Option<EngineWindowId>,
    info: TabInfo,
    discarded: bool,
    phase: Phase,
    frame: Option<Rect>,
    frame_request: u64,
    pending_frame: Option<Rect>,
    slot_frame: Option<Rect>,
    slot_holes: Vec<PageHole>,
    slot_radius: f64,
    slot_top_radius: f64,
    app_places: bool,
    slot_shown: bool,
    slot_generation: u64,
    opener: Option<EngineTabId>,
    disposition: String,
    host_documents: u64,
    visibility: u64,
    show_request: VisibilityRequest,
    moving_to: Option<EngineWindowId>,
    password_prompt: Option<PasswordPrompt>,
    password_prompts_seen: u64,
    autofill_prompt: Option<AutofillPrompt>,
}

impl DesktopTab {
    pub(super) fn invalidate_slot_shown(&mut self) {
        self.slot_shown = false;
        self.slot_generation = self.slot_generation.wrapping_add(1);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct VisibilityRequest {
    tab: u64,
    window: u64,
}

#[derive(Clone, Debug)]
struct DesktopWindow {
    native: u64,
    active_profile: Option<EngineProfileId>,
    tabs: Vec<EngineTabId>,
    shown: Option<EngineTabId>,
    shows: u64,
    content: Option<Rect>,
    attached: bool,
    hidden: bool,
    flags: window_flags::WindowFlags,
}

#[derive(Default)]
struct DesktopState {
    next: u64,
    started: bool,
    profiles: BTreeMap<EngineProfileId, String>,
    windows: BTreeMap<EngineWindowId, DesktopWindow>,
    tabs: BTreeMap<EngineTabId, DesktopTab>,
    keys: HashMap<String, EngineTabId>,
    undestroyed: Vec<u64>,
}

impl DesktopState {
    fn mint(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn profile_named(&mut self, name: &str) -> EngineProfileId {
        if let Some((id, _)) = self.profiles.iter().find(|(_, n)| n.as_str() == name) {
            return *id;
        }
        let id = EngineProfileId::from_raw(self.mint()).expect("ids start at one");
        self.profiles.insert(id, name.to_owned());
        id
    }

    fn window_with_handle(&self, handle: &Value) -> Option<EngineWindowId> {
        let native = handle.as_str()?.parse::<u64>().ok().filter(|id| *id != 0)?;
        self.windows
            .iter()
            .find(|(_, entry)| entry.native == native)
            .map(|(window, _)| *window)
    }

    fn profile_id(&self, name: &str) -> Option<EngineProfileId> {
        self.profiles
            .iter()
            .find(|(_, known)| known.as_str() == name)
            .map(|(id, _)| *id)
    }

    fn profile(&self, id: EngineProfileId) -> EngineResult<&str> {
        self.profiles
            .get(&id)
            .map(String::as_str)
            .ok_or(EngineError::UnknownProfile(id))
    }

    fn window(&self, id: EngineWindowId) -> EngineResult<&DesktopWindow> {
        self.windows.get(&id).ok_or(EngineError::UnknownWindow(id))
    }

    fn tab(&self, id: EngineTabId) -> EngineResult<&DesktopTab> {
        self.tabs.get(&id).ok_or(EngineError::UnknownTab(id))
    }

    fn request_visibility(&mut self, id: EngineTabId, show: bool) -> Option<VisibilityRequest> {
        let entry = self.tabs.get_mut(&id)?;
        entry.visibility += 1;
        let window = match entry.window.and_then(|w| self.windows.get_mut(&w)) {
            Some(window) if show => {
                window.shows += 1;
                window.shows
            }
            _ => 0,
        };
        let request = VisibilityRequest {
            tab: entry.visibility,
            window,
        };
        if show {
            entry.show_request = request;
        }
        Some(request)
    }

    fn is_current(&self, id: EngineTabId, request: VisibilityRequest, show: bool) -> bool {
        let Some(entry) = self.tabs.get(&id) else {
            return false;
        };
        entry.phase == Phase::Live
            && entry.visibility == request.tab
            && (!show
                || entry
                    .window
                    .and_then(|w| self.windows.get(&w))
                    .is_some_and(|window| window.shows == request.window))
    }

    fn live_tab(&self, id: EngineTabId) -> EngineResult<&DesktopTab> {
        let tab = self.tab(id)?;
        match tab.phase {
            Phase::Live => Ok(tab),
            Phase::Opening { .. } => Err(EngineError::failed("that tab is still opening")),
        }
    }

    fn open(
        &mut self,
        window: EngineWindowId,
        profile: EngineProfileId,
        foreground: bool,
    ) -> (EngineTabId, String) {
        let tab = EngineTabId::from_raw(self.mint()).expect("ids start at one");
        let key = fresh_tab_key();
        self.keys.insert(key.clone(), tab);
        self.tabs.insert(
            tab,
            DesktopTab {
                key: key.clone(),
                window: Some(window),
                info: TabInfo {
                    profile: Some(profile),
                    zoom_factor: 1.0,
                    pinch_scale: 1.0,
                    fullscreen: Some(false),
                    ..TabInfo::default()
                },
                phase: Phase::Opening {
                    close: false,
                    show: false,
                },
                disposition: if foreground {
                    "foreground".into()
                } else {
                    "background".into()
                },
                ..DesktopTab::default()
            },
        );
        (tab, key)
    }

    fn forget_tab(&mut self, id: EngineTabId, out: &mut Vec<EngineEvent>) {
        let Some(tab) = self.tabs.remove(&id) else {
            return;
        };
        self.keys.remove(&tab.key);
        out.push(EngineEvent::TabWillClose { tab: id });
        if tab.phase != Phase::Live {
            return;
        }
        if let Some(window) = tab.window
            && let Some(entry) = self.windows.get_mut(&window)
        {
            entry.tabs.retain(|t| *t != id);
            if entry.shown == Some(id) {
                entry.shown = None;
            }
            out.push(EngineEvent::TabRemoved { window, tab: id });
        }
    }
}

struct DeferredShow {
    key: String,
    native: u64,
    frame: Rect,
    request: VisibilityRequest,
}

enum Settled {
    Inserted { show: Option<DeferredShow> },
    Release,
    Failed,
    Gone,
}

fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme_ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    (!host.is_empty()).then(|| {
        format!(
            "{}://{}",
            scheme.to_ascii_lowercase(),
            host.to_ascii_lowercase()
        )
    })
}

struct DesktopShared {
    bus: EventBus,
    policy: RwLock<Arc<dyn HostPolicy>>,
    state: Mutex<DesktopState>,
    rejected: AtomicU64,
    unsupported_ops: AtomicU64,
}

fn chromium_tab_id(answer: &Value) -> Option<i32> {
    answer
        .get("tab")
        .and_then(Value::as_i64)
        .and_then(|tab| i32::try_from(tab).ok())
}

fn is_missing_profile_error(error: &EngineError) -> bool {
    match error {
        EngineError::UnknownProfile(_) => true,
        EngineError::Failed(message) | EngineError::Service { message, .. } => {
            let lower = message.to_ascii_lowercase();
            lower.contains("profile")
                && (lower.contains("not load")
                    || lower.contains("didn't load")
                    || lower.contains("unknown")
                    || lower.contains("missing")
                    || lower.contains("destroyed")
                    || lower.contains("released")
                    || lower.contains("closed"))
        }
        _ => false,
    }
}

fn evaluated(answer: &Value) -> EngineResult<Option<Value>> {
    let text = match (answer.get("json"), answer.get("result")) {
        (Some(json), _) => json,
        (None, Some(result)) => result,
        (None, None) => {
            return Err(EngineError::BadReply(format!(
                "evaluate answered {answer} without json or result"
            )));
        }
    };
    match text {
        Value::Null => Ok(None),
        Value::String(json) => serde_json::from_str(json)
            .map(Some)
            .map_err(|e| EngineError::BadReply(format!("evaluate sent text that isn't JSON: {e}"))),
        other => Err(EngineError::BadReply(format!(
            "evaluate answered {other} instead of JSON text"
        ))),
    }
}

fn rect_of(value: Option<&Value>) -> Option<Rect> {
    let value = value?;
    let number = |field: &str| value.get(field).and_then(Value::as_f64);
    let rect = Rect::new(
        number("x")?,
        number("y")?,
        number("width")?,
        number("height")?,
    );
    rect.is_valid().then_some(rect)
}

impl DesktopShared {
    fn publish(&self, events: Vec<EngineEvent>) {
        for event in events {
            self.bus.publish(event);
        }
    }

    fn reject(&self, why: &str) {
        self.rejected.fetch_add(1, Ordering::Relaxed);
        if let Some(counter) = REJECTION_COUNTER.get() {
            counter();
        }
        log::debug!("dropped a message from the desktop host: {why}");
    }

    pub(super) fn note_unsupported_op(&self) {
        self.unsupported_ops.fetch_add(1, Ordering::Relaxed);
        if let Some(counter) = UNSUPPORTED_OP_COUNTER.get() {
            counter();
        }
    }

    fn deliver(&self, topic: &str, payload: HostPayload<'_>) {
        let json = match payload {
            HostPayload::Json(json) if admits(topic, json.as_bytes()) => json,
            _ => return self.reject("an event over its wire size limit"),
        };
        match topic {
            "tab" => self.deliver_tab(json),
            "tab.opened" => self.deliver_offer(json),
            "extensionMoveTabs"
            | "extensionCreateWindow"
            | "extensionUpdateWindow"
            | "extensionRemoveWindow" => self.deliver_extension_request(topic, json),
            "bridge" => self.deliver_bridge(json),
            "relaunch" => self.deliver_relaunch(json),
            "engine" => {
                let payload: Value = serde_json::from_str(json).unwrap_or(Value::Null);
                let inner = payload
                    .get("topic")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !inner.is_empty() {
                    let body = payload.get("payload").cloned().unwrap_or_else(|| json!({}));
                    self.bus
                        .publish(abi::decode_service_event(inner, &body.to_string()));
                }
            }
            _ => self.bus.publish(abi::decode_service_event(topic, json)),
        }
    }

    fn deliver_relaunch(&self, json: &str) {
        let payload = serde_json::from_str::<Value>(json).ok();
        let urls = payload
            .as_ref()
            .and_then(|payload| payload.get("urls").cloned())
            .filter(Value::is_array);
        let Some(urls) = urls else {
            return self.reject("a relaunch without a list of urls");
        };
        let asked = |field: &str| {
            payload
                .as_ref()
                .and_then(|payload| payload.get(field))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let private = asked("private");
        let event = if private || asked("newWindow") || urls.as_array().is_some_and(Vec::is_empty) {
            json!({ "event": "openWindow", "private": private, "urls": urls })
        } else {
            json!({ "event": "openUrls", "urls": urls })
        };
        self.deliver_bridge(&event.to_string());
    }

    fn deliver_bridge(&self, json: &str) {
        let Ok(Value::Object(mut event)) = serde_json::from_str::<Value>(json) else {
            return self.reject("a bridge event that isn't a JSON object");
        };
        let Some(name) = event.get("event").and_then(Value::as_str) else {
            return self.reject("a bridge event without a name");
        };
        if TAB_TOPIC_EVENTS.contains(&name)
            || MAC_ONLY_EVENTS.contains(&name)
            || APP_OWNED_EVENTS.contains(&name)
        {
            return self.reject("an event the bridge topic doesn't carry on desktop");
        }
        if name == "menuCommand" {
            let terminate = matches!(
                event.get("command").and_then(Value::as_str),
                Some("terminateRequested" | "terminateUnanswered")
            );
            let arg_ok = match event.get("arg") {
                None | Some(Value::Null) => true,
                Some(Value::String(arg)) if terminate => {
                    wire_u64(&json!(arg)).is_some_and(|attempt| attempt.to_string() == *arg)
                }
                Some(Value::String(_)) => true,
                Some(_) => false,
            };
            if !arg_ok {
                return self.reject(
                    "a menu command whose arg isn't text, or a quit attempt that isn't decimal",
                );
            }
        }
        if PROMPT_EVENTS.contains(&name) && json.len() > MAX_PROMPT_EVENT_BYTES {
            return self.reject("a prompt over the prompt size limit");
        }
        if name == "autofillPrompt"
            && let Some(Value::Object(prompt)) = event.get("prompt")
            && prompt.get("id").is_none_or(Value::is_null)
        {
            return self.reject("an autofill prompt without its id");
        }
        event.remove("tab");
        event.remove("window");
        for field in DECIMAL_ID_FIELDS {
            if let Some(value @ (Value::String(_) | Value::Number(_))) = event.get(*field) {
                let Some(number) = wire_u64(value) else {
                    return self.reject("a 64-bit id that isn't a decimal u64");
                };
                event.insert((*field).into(), json!(number));
            }
        }
        let mismatch = {
            let state = self.state.lock();
            let mut named_tab = None;
            if let Some(key) = event.remove("key") {
                let Some(&tab) = key.as_str().and_then(|key| state.keys.get(key)) else {
                    return;
                };
                event.insert("tab".into(), json!(tab.get()));
                named_tab = state.tabs.get(&tab);
            }
            let mut named_window = None;
            if let Some(handle) = event.remove("windowHandle") {
                let native = handle.as_str().and_then(|text| text.parse::<u64>().ok());
                let Some(window) = native.and_then(|native| {
                    state
                        .windows
                        .iter()
                        .find(|(_, window)| window.native == native)
                        .map(|(id, _)| *id)
                }) else {
                    return;
                };
                event.insert("window".into(), json!(window.get()));
                named_window = Some(window);
            } else if event.get("event").and_then(Value::as_str) == Some("devToolsChanged")
                && let Some(window) = named_tab.and_then(|tab| tab.window)
            {
                event.insert("window".into(), json!(window.get()));
            }
            let mut named_profile = None;
            if let Some(profile) = event.remove("profile") {
                let Some(id) = profile.as_str().and_then(|name| {
                    state
                        .profiles
                        .iter()
                        .find(|(_, known)| known.as_str() == name)
                        .map(|(id, _)| *id)
                }) else {
                    return;
                };
                event.insert("profile".into(), json!(id.get()));
                named_profile = Some(id);
            }
            named_tab.is_some_and(|tab| {
                named_window.is_some_and(|window| {
                    tab.window != Some(window) && tab.moving_to != Some(window)
                }) || named_profile.is_some_and(|profile| tab.info.profile != Some(profile))
            })
        };
        if mismatch {
            return self.reject("a bridge event naming a tab with another window or profile");
        }
        match decode_bridge_value(&Value::Object(event)) {
            Some(mut decoded) => {
                self.remember(&mut decoded);
                self.bus.publish(decoded);
            }
            None => self.reject("a bridge event its decoder refused"),
        }
    }

    fn remember(&self, event: &mut EngineEvent) {
        let mut state = self.state.lock();
        match event {
            EngineEvent::PasswordPrompt { tab, prompt, .. } => {
                if let Some(entry) = state.tabs.get_mut(tab) {
                    entry.password_prompts_seen += 1;
                    prompt.extra.insert(
                        crate::PASSWORD_PROMPT_GENERATION.into(),
                        json!(entry.password_prompts_seen),
                    );
                    entry.password_prompt =
                        matches!(prompt.state.as_str(), "save" | "update").then(|| prompt.clone());
                }
            }
            EngineEvent::DevToolsChanged { tab, open, .. } => state.note_dev_tools(*tab, *open),
            EngineEvent::AutofillPrompt { tab, prompt, .. } => {
                if let Some(entry) = state.tabs.get_mut(tab) {
                    if !prompt.closed {
                        entry.autofill_prompt = Some(prompt.clone());
                    } else if entry
                        .autofill_prompt
                        .as_ref()
                        .is_some_and(|open| open.id == prompt.id)
                    {
                        entry.autofill_prompt = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn deliver_offer(&self, json: &str) {
        let Ok(payload) = serde_json::from_str::<Value>(json) else {
            return self.reject("a tab offer that isn't JSON");
        };
        let text = |field: &str| {
            payload
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let flag = |field: &str| payload.get(field).and_then(Value::as_bool).unwrap_or(false);
        let id = text("adopt");
        if id.is_empty() {
            return self.reject("a tab offer without an id");
        }
        let profile = match payload.get("profile") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(profile)) => profile.clone(),
            Some(_) => return self.reject("a tab offer whose profile isn't a name"),
        };
        let (opener, window, profile_id, target_window, before) = {
            let mut state = self.state.lock();
            let Some(profile_id) = state.profile_id(&profile) else {
                drop(state);
                return self.reject("a tab offer in a profile the app never loaded");
            };
            let opener = state.keys.get(&text("opener")).copied();
            if opener
                .and_then(|tab| state.tabs.get(&tab))
                .is_some_and(|tab| tab.info.profile != Some(profile_id))
            {
                drop(state);
                return self.reject("a tab offer whose opener is in another profile");
            }
            let target_window = opener
                .and_then(|tab| state.tabs.get(&tab))
                .and_then(|tab| tab.window)
                .or_else(|| {
                    let parent = text("parent").parse::<u64>().ok().filter(|id| *id != 0)?;
                    state
                        .windows
                        .iter()
                        .find(|(_, entry)| entry.native == parent)
                        .map(|(window, _)| *window)
                });
            let asked_window = payload
                .get("targetWindow")
                .and_then(|handle| state.window_with_handle(handle));
            if flag("foreground")
                && let Some(window) = asked_window.or(target_window)
            {
                for tab in state
                    .tabs
                    .values_mut()
                    .filter(|tab| tab.window == Some(window))
                {
                    tab.invalidate_slot_shown();
                }
            }
            let before = asked_window.and_then(|_| {
                payload
                    .get("before")
                    .and_then(Value::as_str)
                    .and_then(|key| state.keys.get(key).copied())
            });
            (opener, target_window, profile_id, asked_window, before)
        };
        let offer = TabOffer {
            id,
            url: text("url"),
            foreground: flag("foreground"),
            profile,
            profile_id: Some(profile_id),
            opener,
            window,
            wants_window: flag("window"),
            popup: rect_of(payload.get("popup")),
            from_click: flag("fromClick"),
            target_window,
            before,
        };
        self.bus.publish(EngineEvent::TabOffered { offer });
    }

    fn deliver_tab(&self, json: &str) {
        let Ok(payload) = serde_json::from_str::<Value>(json) else {
            return self.reject("a tab event that isn't JSON");
        };
        let key = payload
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let name = payload
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let data = payload.get("data").cloned().unwrap_or_else(|| json!({}));
        let text = |field: &str| {
            data.get(field)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let flag = |field: &str| data.get(field).and_then(Value::as_bool).unwrap_or(false);
        let number = |field: &str| data.get(field).and_then(Value::as_f64).unwrap_or(0.0);
        let mut events = Vec::new();
        {
            let mut state = self.state.lock();
            let Some(&tab) = state.keys.get(key) else {
                return;
            };
            if name == "windowClose" {
                state.forget_tab(tab, &mut events);
                drop(state);
                return self.publish(events);
            }
            let entry = state
                .tabs
                .get_mut(&tab)
                .expect("keys and tabs stay in step");
            let window = entry.window;
            let quiet = entry.phase != Phase::Live;
            match name {
                "navigation" => {
                    let url = text("url");
                    let title = text("title");
                    let loading = flag("isLoading");
                    let (back, forward) = (flag("canGoBack"), flag("canGoForward"));
                    let theme = data
                        .get("themeColor")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    if loading && !entry.info.loading {
                        events.push(EngineEvent::LoadingChanged { tab, loading: true });
                    }
                    if url != entry.info.url {
                        entry.info.url = url.clone();
                        events.push(EngineEvent::UrlChanged { tab, url });
                    }
                    let committed = text("committedUrl");
                    if !committed.is_empty() {
                        entry.info.committed_url = committed.clone();
                    }
                    let origin = match data.get("committedOrigin") {
                        None => origin_of(&committed),
                        Some(Value::String(origin)) if !origin.is_empty() && origin != "null" => {
                            Some(origin.clone())
                        }
                        Some(_) => None,
                    };
                    let documents = data.get("documentCount").and_then(Value::as_u64);
                    let new_document = match documents {
                        Some(count) => count != entry.host_documents,
                        None => origin.is_some() && origin != entry.info.committed_origin,
                    };
                    if documents.is_some() || !committed.is_empty() {
                        if origin != entry.info.committed_origin {
                            entry.info.favicon_url = None;
                        }
                        entry.info.committed_origin = origin.clone();
                        entry.info.document_origin = origin;
                    }
                    if new_document {
                        entry.info.committed_document_count = match documents {
                            Some(count) => {
                                entry.host_documents = count;
                                count.min(i32::MAX as u64) as i32
                            }
                            None => entry.info.committed_document_count.saturating_add(1),
                        };
                        events.push(EngineEvent::DocumentCommitted { tab });
                    }
                    if title != entry.info.title {
                        entry.info.title = title.clone();
                        events.push(EngineEvent::TitleChanged { tab, title });
                    }
                    if (back, forward) != (entry.info.can_go_back, entry.info.can_go_forward) {
                        entry.info.can_go_back = back;
                        entry.info.can_go_forward = forward;
                        events.push(EngineEvent::NavigationStateChanged {
                            tab,
                            can_go_back: back,
                            can_go_forward: forward,
                        });
                    }
                    if theme != entry.info.theme_color {
                        entry.info.theme_color = theme.clone();
                        events.push(EngineEvent::ThemeColorChanged { tab, color: theme });
                    }
                    if let Some(status) = data.get("httpStatus").and_then(Value::as_i64) {
                        entry.info.committed_http_status = status.clamp(0, i32::MAX.into()) as i32;
                    }
                    if !loading && entry.info.loading {
                        events.push(EngineEvent::LoadingChanged {
                            tab,
                            loading: false,
                        });
                    }
                    entry.info.loading = loading;
                }
                "progress" => {
                    entry.info.progress = number("progress").clamp(0.0, 1.0);
                    events.push(EngineEvent::ProgressChanged {
                        tab,
                        progress: entry.info.progress,
                    });
                }
                "favicon" => events.push(entry.favicon_changed(tab, text("url"))),
                "status" => events.push(EngineEvent::StatusText {
                    tab,
                    text: text("text"),
                }),
                "zoom" => {
                    entry.info.zoom_factor = number("zoom");
                    entry.info.pinch_scale = data
                        .get("pinchScale")
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0);
                    events.push(EngineEvent::ZoomChanged {
                        tab,
                        zoom: entry.info.zoom_factor,
                    });
                }
                "find" => events.push(EngineEvent::FindMatches {
                    tab,
                    matches: FindMatches {
                        count: number("count") as i32,
                        active: number("active") as i32,
                        final_update: flag("final"),
                    },
                }),
                "crashed" => events.push(EngineEvent::RendererGone {
                    tab,
                    status: data["status"]
                        .as_str()
                        .or_else(|| data["reason"].as_str())
                        .unwrap_or("unknown")
                        .to_owned(),
                    code: number("code") as i32,
                }),
                "loadError" => events.push(EngineEvent::LoadFailed {
                    tab,
                    url: text("url"),
                    code: number("code") as i32,
                    description: text("text"),
                }),
                "fullscreen" => {
                    let fullscreen = flag("fullscreen");
                    entry.info.fullscreen = Some(fullscreen);
                    if let Some(window) = window {
                        events.push(EngineEvent::FullscreenChanged {
                            window,
                            tab,
                            fullscreen,
                        });
                    }
                }
                "discarded" => {
                    entry.discarded = true;
                    entry.info.discarded = true;
                    events.push(EngineEvent::DiscardedChanged {
                        tab,
                        discarded: true,
                        reason: Some(text("reason")).filter(|r| !r.is_empty()),
                    });
                }
                "ready" => {
                    if std::mem::take(&mut entry.discarded) {
                        entry.info.discarded = false;
                        events.push(EngineEvent::DiscardedChanged {
                            tab,
                            discarded: false,
                            reason: None,
                        });
                    }
                }
                "downloadNavigation" => events.push(EngineEvent::NavigationBecameDownload {
                    tab,
                    url: text("url"),
                }),
                "popupBlocked" => events.push(EngineEvent::PopupBlocked {
                    tab,
                    popup: BlockedPopup {
                        id: text("id"),
                        url: text("url"),
                        origin: text("origin"),
                    },
                }),
                "security" => events.push(EngineEvent::SecurityChanged { tab }),
                "media" => {
                    let audible = flag("audible");
                    let muted = data
                        .get("muted")
                        .and_then(Value::as_bool)
                        .unwrap_or(entry.info.muted);
                    entry.info.audible = audible;
                    entry.info.muted = muted;
                    events.push(EngineEvent::AudioChanged {
                        tab,
                        audible,
                        muted,
                    });
                }
                "unresponsive" => events.push(EngineEvent::Unresponsive { tab }),
                "responsive" => events.push(EngineEvent::Responsive { tab }),
                "focus" => events.push(EngineEvent::FocusGained { tab }),
                other => events.push(EngineEvent::Service(ServiceEvent {
                    topic: format!("tab.{other}"),
                    profile: None,
                    off_the_record: false,
                    payload: json!({ "tab": tab.get(), "data": data }),
                })),
            }
            if quiet {
                events.clear();
            }
        }
        self.publish(events);
    }

    fn settle(&self, tab: EngineTabId, answer: EngineResult<Value>) -> Settled {
        let mut events = Vec::new();
        let mut guard = self.state.lock();
        let state = &mut *guard;
        let Some(entry) = state.tabs.get_mut(&tab) else {
            return Settled::Release;
        };
        let Phase::Opening { close, show } = entry.phase else {
            return Settled::Gone;
        };
        let window_live = entry
            .window
            .is_some_and(|window| state.windows.contains_key(&window));
        let settled = match answer {
            Err(error) => {
                log::warn!("the desktop host couldn't open {tab}: {error}");
                if !close
                    && window_live
                    && let Some(profile) = entry.info.profile
                    && is_missing_profile_error(&error)
                {
                    state.profiles.remove(&profile);
                }
                state.forget_tab(tab, &mut events);
                Settled::Release
            }
            Ok(answer) if close => {
                state.forget_tab(tab, &mut events);
                if chromium_tab_id(&answer).is_some() {
                    Settled::Release
                } else {
                    Settled::Failed
                }
            }
            Ok(answer) if chromium_tab_id(&answer).is_none() => {
                log::warn!("the desktop host opened {tab} without a tab id: {answer}");
                state.forget_tab(tab, &mut events);
                Settled::Failed
            }
            Ok(answer) => {
                entry.phase = Phase::Live;
                entry.info.tab_id = chromium_tab_id(&answer).expect("checked above");
                let window = entry.window.expect("opening tabs have a window");
                let key = entry.key.clone();
                let frame = entry.pending_frame.take();
                let request = entry.show_request;
                let opener = entry.opener;
                let disposition = entry.disposition.clone();
                let native = state.windows.get_mut(&window).map_or(0, |w| {
                    if !w.tabs.contains(&tab) {
                        w.tabs.push(tab);
                    }
                    w.native
                });
                events.push(EngineEvent::TabInserted {
                    window,
                    tab,
                    opener,
                    disposition,
                });
                if entry.info.loading {
                    events.push(EngineEvent::LoadingChanged { tab, loading: true });
                    events.push(EngineEvent::ProgressChanged {
                        tab,
                        progress: entry.info.progress,
                    });
                }
                Settled::Inserted {
                    show: frame.filter(|_| show).map(|frame| DeferredShow {
                        key,
                        native,
                        frame,
                        request,
                    }),
                }
            }
        };
        drop(guard);
        self.publish(events);
        settled
    }

    fn remember_frame(&self, tab: EngineTabId, request: VisibilityRequest, frame: Rect) {
        if let Some(entry) = self.state.lock().tabs.get_mut(&tab)
            && request.tab > entry.frame_request
        {
            entry.frame = Some(frame);
            entry.frame_request = request.tab;
        }
    }

    fn still_wanted(&self, tab: EngineTabId, request: VisibilityRequest) -> bool {
        self.state.lock().is_current(tab, request, true)
    }

    fn note_shown(&self, tab: EngineTabId, request: VisibilityRequest, visible: bool) {
        let activated = {
            let mut state = self.state.lock();
            if !state.is_current(tab, request, visible) {
                return;
            }
            if !visible && let Some(entry) = state.tabs.get_mut(&tab) {
                entry.invalidate_slot_shown();
            }
            let Some(window) = state.tabs.get(&tab).and_then(|entry| entry.window) else {
                return;
            };
            let Some(entry) = state.windows.get_mut(&window) else {
                return;
            };
            match (visible, entry.shown == Some(tab)) {
                (true, false) => {
                    entry.shown = Some(tab);
                    Some(EngineEvent::TabActivated { window, tab })
                }
                (false, true) => {
                    entry.shown = None;
                    None
                }
                _ => None,
            }
        };
        if let Some(event) = activated {
            self.bus.publish(event);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Teardown {
    Retryable,
    Final,
}

pub struct DesktopEngine<T: DesktopTransport> {
    shared: Arc<DesktopShared>,
    transport: Arc<T>,
    tab_containers: host_info::CapabilityCache,
    extension_windows: host_info::CapabilityCache,
    owner: ThreadId,
    _stays_on_its_thread: PhantomData<MutexGuard<'static, ()>>,
}

impl<T: DesktopTransport> Drop for DesktopEngine<T> {
    fn drop(&mut self) {
        let _closed = Finally::new(|| self.shared.bus.close());
        let _cancelled = Finally::new(|| self.transport.cancel_service_calls());
        let _abandoned = Finally::new(|| self.transport.abandon_host_calls());
        if self.on_owner().is_ok() {
            let _detached = Finally::new(|| self.transport.remove_sink());
            let _unasked = Finally::new(|| self.transport.remove_questions());
            self.release_windows(Teardown::Final);
            let open: Vec<(String, u64)> = {
                let mut state = self.shared.state.lock();
                state.keys.clear();
                let tabs = std::mem::take(&mut state.tabs);
                tabs.into_values()
                    .map(|tab| {
                        let native = tab
                            .window
                            .and_then(|w| state.windows.get(&w))
                            .map_or(0, |w| w.native);
                        (tab.key, native)
                    })
                    .collect()
            };
            for (key, native) in open {
                self.transport.host_call(
                    "tab.close",
                    &json!({ "key": key }),
                    native,
                    Box::new(quietly("tab.close")),
                );
            }
        }
    }
}

fn show_args(key: &str, frame: Option<Rect>) -> Value {
    let mut args = json!({ "key": key, "visible": frame.is_some() });
    if let Some(frame) = frame {
        args["x"] = json!(frame.x);
        args["y"] = json!(frame.y);
        args["width"] = json!(frame.width);
        args["height"] = json!(frame.height);
    }
    args
}

fn slot_args(
    key: &str,
    frame: Option<Rect>,
    holes: &[PageHole],
    radius: f64,
    top_radius: f64,
) -> Value {
    let mut args = show_args(key, frame);
    if frame.is_some() {
        args["unit"] = json!("px");
        let clean = |value: f64| {
            if value.is_finite() && value > 0.0 {
                value
            } else {
                0.0
            }
        };
        let radius = clean(radius);
        let top_radius = clean(top_radius);
        if radius > 0.0 {
            args["radius"] = json!(radius);
        }
        if top_radius != radius {
            args["topRadius"] = json!(top_radius);
        }
        let cut: Vec<Value> = holes
            .iter()
            .filter(|hole| hole.is_valid())
            .map(|hole| {
                json!([
                    hole.frame.x,
                    hole.frame.y,
                    hole.frame.width,
                    hole.frame.height,
                    hole.radius
                ])
            })
            .collect();
        if !cut.is_empty() {
            args["holes"] = Value::Array(cut);
        }
    }
    args
}

impl<T: DesktopTransport> DesktopEngine<T> {
    pub fn new(transport: T) -> EngineResult<Self> {
        Self::with_bus(transport, EventBus::new())
    }

    pub fn with_bus(transport: T, bus: EventBus) -> EngineResult<Self> {
        let shared = Arc::new(DesktopShared {
            bus,
            policy: RwLock::new(Arc::new(DefaultPolicy::new())),
            state: Mutex::new(DesktopState::default()),
            rejected: AtomicU64::new(0),
            unsupported_ops: AtomicU64::new(0),
        });
        let weak: Weak<DesktopShared> = Arc::downgrade(&shared);
        transport.install_sink(Arc::new(move |topic, payload| {
            if let Some(shared) = weak.upgrade() {
                shared.deliver(topic, payload);
            }
        }))?;
        let weak: Weak<DesktopShared> = Arc::downgrade(&shared);
        let owner = std::thread::current().id();
        transport.install_questions(Arc::new(move |question| {
            if std::thread::current().id() != owner {
                return None;
            }
            weak.upgrade()?.answer(question)
        }));
        Ok(Self {
            shared,
            transport: Arc::new(transport),
            tab_containers: host_info::CapabilityCache::new(),
            extension_windows: host_info::CapabilityCache::new(),
            owner: std::thread::current().id(),
            _stays_on_its_thread: PhantomData,
        })
    }

    fn on_owner(&self) -> EngineResult<()> {
        if std::thread::current().id() == self.owner {
            Ok(())
        } else {
            Err(EngineError::WrongThread)
        }
    }

    pub fn deliver(&self, topic: &str, json: &str) {
        self.shared.deliver(topic, HostPayload::Json(json));
    }

    pub fn rejected_host_input(&self) -> u64 {
        self.shared.rejected.load(Ordering::Relaxed)
    }

    pub fn unsupported_ops(&self) -> u64 {
        self.shared.unsupported_ops.load(Ordering::Relaxed)
    }

    pub fn host_launch_args(&self) -> Option<Vec<String>> {
        let info = self.host_info().ok()?;
        let args: Vec<String> = info
            .get("launchArgs")?
            .as_array()?
            .iter()
            .map(|arg| arg.as_str().map(str::to_owned))
            .collect::<Option<_>>()?;
        (!args.is_empty()).then_some(args)
    }

    pub fn host_user_data_dir(&self) -> Option<String> {
        let info = self.host_info().ok()?;
        info.get("userDataDir")
            .and_then(Value::as_str)
            .filter(|dir| !dir.is_empty())
            .map(str::to_owned)
    }

    pub fn host_keeps_crashes_in_profile(&self) -> bool {
        self.host_info()
            .is_ok_and(|info| info.get("crashesStayInProfile") == Some(&Value::Bool(true)))
    }

    pub fn stop(&self) {
        if self.on_owner().is_err() {
            return;
        }
        self.transport.remove_questions();
        self.transport.remove_sink();
        self.release_windows(Teardown::Retryable);
        {
            let mut state = self.shared.state.lock();
            state.keys.clear();
            state.tabs.clear();
            for window in state.windows.values_mut() {
                window.tabs.clear();
                window.shown = None;
            }
        }
        self.transport.abandon_host_calls();
        self.tab_containers.set(None);
        self.extension_windows.set(None);
        self.transport.stop();
        self.shared.bus.close();
    }

    fn release_windows(&self, teardown: Teardown) {
        let (closing, hidden, attached) = {
            let mut state = self.shared.state.lock();
            let hidden_ids: Vec<EngineWindowId> = state
                .windows
                .iter()
                .filter(|(_, window)| window.hidden)
                .map(|(id, _)| *id)
                .collect();
            let in_hidden: Vec<EngineTabId> = state
                .tabs
                .iter()
                .filter(|(_, tab)| tab.window.is_some_and(|w| hidden_ids.contains(&w)))
                .map(|(id, _)| *id)
                .collect();
            let mut closing = Vec::new();
            for tab in in_hidden {
                if let Some(entry) = state.tabs.remove(&tab) {
                    state.keys.remove(&entry.key);
                    let native = entry
                        .window
                        .and_then(|w| state.windows.get(&w))
                        .map_or(0, |w| w.native);
                    closing.push((entry.key, native));
                }
            }
            let mut hidden = std::mem::take(&mut state.undestroyed);
            for id in hidden_ids {
                if let Some(window) = state.windows.remove(&id) {
                    hidden.push(window.native);
                }
            }
            let attached: Vec<u64> = state
                .windows
                .values_mut()
                .filter_map(|window| std::mem::take(&mut window.attached).then_some(window.native))
                .collect();
            (closing, hidden, attached)
        };
        for (key, native) in closing {
            self.transport.host_call(
                "tab.close",
                &json!({ "key": key }),
                native,
                Box::new(quietly("tab.close")),
            );
        }
        for native in hidden {
            let Err(error) = self.destroy_hidden(native) else {
                continue;
            };
            if teardown == Teardown::Retryable {
                log::warn!("a hidden page window stays until the engine is dropped: {error}");
                continue;
            }
            match self.transport.close_hidden_window_later(native) {
                Ok(()) => {
                    self.shared
                        .state
                        .lock()
                        .undestroyed
                        .retain(|kept| *kept != native);
                    log::warn!(
                        "a hidden page window wouldn't be destroyed ({error}); it was asked to close itself"
                    )
                }
                Err(late) => log::error!(
                    "a hidden page window outlives the engine: destroying failed ({error}) and so did asking it to close ({late})"
                ),
            }
        }
        for native in attached {
            self.transport.detach_surface(native);
        }
    }

    fn destroy_hidden(&self, native: u64) -> EngineResult<()> {
        let destroyed = self.transport.destroy_hidden_window(native);
        if destroyed.is_err() {
            let mut state = self.shared.state.lock();
            if !state.undestroyed.contains(&native) {
                state.undestroyed.push(native);
            }
        }
        destroyed
    }

    pub fn attach_window(&self, native: NativeWindowHandle) -> EngineResult<EngineWindowId> {
        self.on_owner()?;
        if native.is_null() {
            return Err(EngineError::bad_argument("attach a real host window"));
        }
        let mut state = self.shared.state.lock();
        let native = native.as_ptr() as usize as u64;
        if let Some((id, _)) = state.windows.iter().find(|(_, w)| w.native == native) {
            return Ok(*id);
        }
        let id = EngineWindowId::from_raw(state.mint()).expect("ids start at one");
        state.windows.insert(
            id,
            DesktopWindow {
                native,
                active_profile: None,
                tabs: Vec::new(),
                shown: None,
                shows: 0,
                content: None,
                attached: false,
                hidden: false,
                flags: window_flags::WindowFlags::default(),
            },
        );
        Ok(id)
    }

    pub fn show_tab(&self, tab: EngineTabId, frame: Option<Rect>) -> EngineResult<()> {
        self.on_owner()?;
        if frame.is_some_and(|frame| !frame.is_valid()) {
            return Err(EngineError::bad_argument(
                "the page frame must be finite and not negative",
            ));
        }
        let (key, native, request) = {
            let mut state = self.shared.state.lock();
            let native = {
                let entry = state.tab(tab)?;
                let window = entry.window.ok_or(EngineError::UnknownTab(tab))?;
                state.window(window)?.native
            };
            let request = state
                .request_visibility(tab, frame.is_some())
                .expect("checked above");
            let entry = state.tabs.get_mut(&tab).expect("checked above");
            if frame.is_none() {
                entry.invalidate_slot_shown();
            }
            if let Phase::Opening { close, .. } = entry.phase {
                if frame.is_some() {
                    entry.pending_frame = frame;
                }
                entry.phase = Phase::Opening {
                    close,
                    show: frame.is_some(),
                };
                return Ok(());
            }
            (entry.key.clone(), native, request)
        };
        let shown = self.sync("tab.show", show_args(&key, frame), native)?;
        acknowledged("tab.show", &shown)?;
        if let Some(frame) = frame {
            self.shared.remember_frame(tab, request, frame);
        }
        self.shared.note_shown(tab, request, frame.is_some());
        Ok(())
    }

    fn take_offer(&self, offer: &str) -> EngineResult<TabOffer> {
        match self
            .shared
            .bus
            .settle_prompt(&PromptKey::TabOffer(offer.to_owned()))
        {
            Some(EngineEvent::TabOffered { offer }) => Ok(offer),
            _ => Err(EngineError::bad_argument("that tab offer is gone")),
        }
    }

    fn create(&self, tab: EngineTabId, args: Value, native: u64) {
        let key = args["key"].as_str().unwrap_or_default().to_owned();
        let offer = args.get("adopt").and_then(Value::as_str).map(str::to_owned);
        let weak = Arc::downgrade(&self.shared);
        let transport = self.transport.clone();
        self.transport.host_call(
            "tab.create",
            &args,
            native,
            Box::new(move |answer| {
                if matches!(answer, Err(EngineError::Cancelled)) {
                    return;
                }
                let failed = answer.is_err();
                let shared = weak.upgrade();
                let settled = match &shared {
                    Some(shared) => shared.settle(tab, answer),
                    None => Settled::Release,
                };
                match (settled, shared) {
                    (Settled::Inserted { show: Some(show) }, Some(shared)) => {
                        if !shared.still_wanted(tab, show.request) {
                            return;
                        }
                        let shown = Arc::downgrade(&shared);
                        transport.host_call(
                            "tab.show",
                            &show_args(&show.key, Some(show.frame)),
                            show.native,
                            Box::new(move |result| {
                                match result.and_then(|answer| acknowledged("tab.show", &answer)) {
                                    Ok(()) => {
                                        if let Some(shared) = shown.upgrade() {
                                            shared.remember_frame(tab, show.request, show.frame);
                                            shared.note_shown(tab, show.request, true);
                                        }
                                    }
                                    Err(error) => {
                                        log::warn!("desktop host tab.show failed: {error}");
                                    }
                                }
                            }),
                        );
                    }
                    (Settled::Failed, _) => {
                        release(&*transport, &key, native, offer.as_deref(), true);
                    }
                    (Settled::Release, _) => {
                        release(&*transport, &key, native, offer.as_deref(), failed);
                    }
                    _ => {}
                }
            }),
        );
    }

    fn fire(&self, verb: &str, args: Value, window: u64) -> EngineResult<()> {
        self.on_owner()?;
        let shared = Arc::downgrade(&self.shared);
        let verb_name = verb.to_owned();
        self.transport.host_call(
            verb,
            &args,
            window,
            Box::new(move |result| {
                if matches!(&result, Err(EngineError::Unsupported(_)))
                    && let Some(shared) = shared.upgrade()
                {
                    shared.note_unsupported_op();
                }
                if let Err(error) = result {
                    log::warn!("desktop host {verb_name} failed: {error}");
                }
            }),
        );
        Ok(())
    }

    fn sync(&self, verb: &str, args: Value, window: u64) -> EngineResult<Value> {
        self.on_owner()?;
        let slot: Arc<Mutex<Option<EngineResult<Value>>>> = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        self.transport.host_call(
            verb,
            &args,
            window,
            Box::new(move |result| *filled.lock() = Some(result)),
        );
        let answer = slot.lock().take();
        let result = answer.unwrap_or_else(|| {
            Err(EngineError::failed(format!(
                "the host answers {verb} later; use the async call"
            )))
        });
        if matches!(&result, Err(EngineError::Unsupported(_))) {
            self.shared.note_unsupported_op();
        }
        result
    }

    fn tab_call(
        &self,
        tab: EngineTabId,
        method: &str,
        mut args: Value,
    ) -> EngineResult<(Value, u64)> {
        let state = self.shared.state.lock();
        let entry = state.live_tab(tab)?;
        let native = entry
            .window
            .and_then(|w| state.windows.get(&w))
            .map_or(0, |w| w.native);
        args["key"] = json!(entry.key);
        args["method"] = json!(method);
        Ok((args, native))
    }

    fn answer_open_quit(&self, quit: bool, answered: Option<String>) -> EngineResult<()> {
        self.on_owner()?;
        self.require_host("answer a quit")?;
        let Some(answered) = answered else {
            self.shared.reject("a quit answer that names no attempt");
            return Err(EngineError::bad_argument(
                "a desktop quit answer names the attempt it answers",
            ));
        };
        let Some((attempt, request)) = self.shared.bus.open_quit() else {
            self.shared
                .reject("an answer to a quit that the engine already ended");
            return Err(EngineError::failed(
                "the engine had already ended that quit",
            ));
        };
        if attempt.as_deref() != Some(answered.as_str()) {
            self.shared
                .reject("an answer to a quit attempt that isn't the open one");
            return Err(EngineError::failed(
                "the engine was waiting on another quit",
            ));
        }
        let mut args = json!({ "op": "answerTerminate", "quit": quit });
        if let Some(attempt) = attempt
            .as_deref()
            .filter(|attempt| !attempt.starts_with(crate::events::UNNUMBERED_QUIT_PREFIX))
        {
            args["attempt"] = json!(attempt);
        }
        let answer = self.sync("engine.op", args, 0)?;
        acknowledged("answerTerminate", &answer)?;
        match answer.get("current") {
            None | Some(Value::Bool(true)) => {}
            Some(Value::Bool(false)) => {
                self.shared
                    .reject("an answer the engine said was for a quit it no longer waited on");
                return Err(EngineError::failed(
                    "the engine was no longer waiting on that quit",
                ));
            }
            Some(other) => {
                return Err(EngineError::BadReply(format!(
                    "answerTerminate's current is {other}, not a flag"
                )));
            }
        }
        self.shared.bus.settle_quit(request);
        Ok(())
    }

    fn answer_tab_prompt(
        &self,
        tab: EngineTabId,
        command: &TabCommand,
        shown: Option<&PasswordPrompt>,
    ) -> EngineResult<()> {
        let mut args =
            serde_json::to_value(command).map_err(|e| EngineError::bad_argument(e.to_string()))?;
        let (native, prompts_seen) = {
            let mut guard = self.shared.state.lock();
            let state = &mut *guard;
            let native = state
                .tabs
                .get(&tab)
                .and_then(|entry| entry.window)
                .and_then(|w| state.windows.get(&w))
                .map_or(0, |w| w.native);
            let entry = state
                .tabs
                .get_mut(&tab)
                .filter(|entry| entry.phase == Phase::Live)
                .ok_or(EngineError::UnknownTab(tab))?;
            if let Some(shown) = shown
                && entry.password_prompt.as_ref() != Some(shown)
            {
                return Err(EngineError::failed(
                    "the page replaced that password prompt",
                ));
            }
            args["key"] = json!(entry.key);
            if let TabCommand::ResolveAutofillPrompt { prompt_id, .. } = command {
                args["promptId"] = json!(prompt_id.to_string());
            }
            (native, entry.password_prompts_seen)
        };
        let answer = self.sync("tab.op", args, native)?;
        acknowledged("a prompt answer", &answer)?;
        if let Some(entry) = self.shared.state.lock().tabs.get_mut(&tab) {
            match command {
                TabCommand::ResolveAutofillPrompt { prompt_id, .. } => {
                    if entry
                        .autofill_prompt
                        .as_ref()
                        .is_some_and(|open| open.id == *prompt_id)
                    {
                        entry.autofill_prompt = None;
                    }
                }
                _ => {
                    if entry.password_prompts_seen == prompts_seen {
                        entry.password_prompt = None;
                    }
                }
            }
        }
        Ok(())
    }

    fn show_again_after_rollback(
        &self,
        tab: EngineTabId,
        home: Option<EngineWindowId>,
        key: &str,
        native: u64,
    ) {
        let Some(home) = home else {
            return;
        };
        let args = {
            let state = self.shared.state.lock();
            if state.windows.get(&home).map(|window| window.shown) != Some(Some(tab)) {
                return;
            }
            state.tabs.get(&tab).and_then(|entry| {
                entry
                    .slot_frame
                    .map(|frame| {
                        slot_args(
                            key,
                            Some(frame),
                            &entry.slot_holes,
                            entry.slot_radius,
                            entry.slot_top_radius,
                        )
                    })
                    .or_else(|| entry.frame.map(|frame| show_args(key, Some(frame))))
            })
        };
        let shown_again = args.is_some_and(|args| {
            self.sync("tab.show", args, native)
                .and_then(|reply| acknowledged("tab.show", &reply))
                .is_ok()
        });
        if shown_again {
            return;
        }
        log::warn!("{tab} couldn't be shown again after its failed move");
        if let Some(window) = self.shared.state.lock().windows.get_mut(&home)
            && window.shown == Some(tab)
        {
            window.shown = None;
        }
    }

    fn resolve_open_confirmation(&self, request: u64, close_anyway: bool) -> EngineResult<()> {
        self.on_owner()?;
        self.require_host("answer download confirmations")?;
        let prompt = PromptKey::CloseWithDownloads(request);
        if !self.shared.bus.has_open_prompt(&prompt) {
            self.shared
                .reject("an answer to a download confirmation that isn't open");
            return Ok(());
        }
        let answer = self.sync(
            "engine.op",
            json!({
                "op": "resolveCloseWithDownloads",
                "request": request.to_string(),
                "closeAnyway": close_anyway,
            }),
            0,
        )?;
        acknowledged("resolveCloseWithDownloads", &answer)?;
        match answer.get("pending") {
            None | Some(Value::Bool(true)) => {}
            Some(Value::Bool(false)) => self
                .shared
                .reject("an answer to a download confirmation the engine had already ended"),
            Some(other) => {
                return Err(EngineError::BadReply(format!(
                    "resolveCloseWithDownloads' pending is {other}, not a flag"
                )));
            }
        }
        self.shared.bus.settle_prompt(&prompt);
        Ok(())
    }

    fn require_host(&self, what: &'static str) -> EngineResult<()> {
        if self.transport.has_host_calls() {
            Ok(())
        } else {
            self.shared.note_unsupported_op();
            Err(EngineError::Unsupported(what))
        }
    }
}

fn release<T: DesktopTransport>(
    transport: &T,
    key: &str,
    native: u64,
    offer: Option<&str>,
    failed: bool,
) {
    transport.host_call(
        "tab.close",
        &json!({ "key": key }),
        native,
        Box::new(quietly("tab.close")),
    );
    if failed && let Some(offer) = offer {
        transport.host_call(
            "tab.discard",
            &json!({ "adopt": offer }),
            0,
            Box::new(quietly("tab.discard")),
        );
    }
}

fn unsupported_or<R>(answer: EngineResult<R>, fallback: R) -> EngineResult<R> {
    match answer {
        Err(EngineError::Unsupported(_)) => Ok(fallback),
        other => other,
    }
}

fn quietly(verb: &str) -> impl FnOnce(EngineResult<Value>) + Send + 'static {
    let verb = verb.to_owned();
    move |result| {
        if let Err(error) = result {
            log::debug!("desktop host {verb} cleanup: {error}");
        }
    }
}

fn media_command_args(json: &str) -> Option<Value> {
    let payload: Value = serde_json::from_str(json).ok()?;
    let action = payload.get("action")?.as_str()?;
    if action.is_empty() {
        return None;
    }
    let mut args = serde_json::Map::new();
    args.insert("action".into(), json!(action));
    if let Some(seconds) = payload
        .get("seconds")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
    {
        args.insert("seconds".into(), json!(seconds));
    }
    Some(Value::Object(args))
}
fn tab_method(command: &TabCommand) -> Option<(&'static str, Value)> {
    Some(match command {
        TabCommand::LoadUrl {
            url,
            user_initiated,
        } => (
            "loadUrl",
            json!({ "url": url, "userInitiated": user_initiated }),
        ),
        TabCommand::GoBack => ("goBack", json!({})),
        TabCommand::GoForward => ("goForward", json!({})),
        TabCommand::GoToOffset { offset } => ("goToOffset", json!({ "offset": offset })),
        TabCommand::Reload => ("reload", json!({})),
        TabCommand::ReloadIgnoringCache => ("forceReload", json!({})),
        TabCommand::Stop => ("stopLoading", json!({})),
        TabCommand::SetMuted { muted } => ("setMuted", json!({ "muted": muted })),
        TabCommand::Focus => ("focus", json!({})),
        TabCommand::Find { text, forward } => ("find", json!({ "text": text, "forward": forward })),
        TabCommand::StopFinding => ("stopFinding", json!({})),
        TabCommand::ZoomStep { direction } => ("zoomStep", json!({ "direction": direction })),
        TabCommand::ExecuteJavaScript { code, frame: None } => {
            ("executeJavaScript", json!({ "code": code }))
        }
        TabCommand::CallPage { kind, json } | TabCommand::CallFrame { kind, json, .. }
            if kind == "media" =>
        {
            ("mediaCommand", media_command_args(json)?)
        }
        TabCommand::ShowDevTools => ("showDevTools", json!({})),
        TabCommand::ShowDevToolsPanel { panel } => ("showDevTools", json!({ "panel": panel })),
        TabCommand::OpenBlockedPopup { popup_id, always } => (
            "openBlockedPopup",
            json!({ "id": popup_id, "always": always }),
        ),
        TabCommand::ResolveUnresponsive { terminate } => {
            ("resolveUnresponsive", json!({ "terminate": terminate }))
        }
        _ => return None,
    })
}

pub fn adopted_disposition(offer: &TabOffer) -> &'static str {
    match (offer.foreground, offer.opener.is_some()) {
        (false, _) => "background_tab",
        (true, true) => "foreground_tab",
        (true, false) => "adopted",
    }
}

impl<T: DesktopTransport> BrowserEngine for DesktopEngine<T> {
    crate::wire_engine::delegate_wire_engine_methods!();

    fn window_info(&self, window: EngineWindowId) -> EngineResult<WindowInfo> {
        let state = self.shared.state.lock();
        let entry = state.window(window)?;
        Ok(WindowInfo {
            active_profile: entry.active_profile,
            visible: !entry.hidden,
            internal: entry.flags.internal(),
            automation: entry.flags.automation(),
            window_number: entry.native as i64,
            ..WindowInfo::default()
        })
    }

    fn off_the_record_profile(&self, profile: EngineProfileId) -> Reply<EngineProfileId> {
        self.off_the_record_op(profile)
    }

    fn open_extension_view(
        &self,
        window: EngineWindowId,
        source: EngineTabId,
        url: &str,
        profile: EngineProfileId,
        kind: ExtensionViewKind,
    ) -> EngineResult<Option<EngineTabId>> {
        self.open_extension_view_op(window, source, url, profile, kind)
    }

    fn restore_tab(
        &self,
        window: EngineWindowId,
        state: Option<&str>,
        profile: EngineProfileId,
        foreground: bool,
        container: Option<&str>,
    ) -> EngineResult<Option<EngineTabId>> {
        self.require_tab_containers(container)?;
        self.restore_tab_op(window, state, profile, foreground, container)
    }

    fn duplicate_tab(
        &self,
        window: EngineWindowId,
        source: EngineTabId,
        profile: EngineProfileId,
        foreground: bool,
        container: Option<&str>,
    ) -> EngineResult<Option<EngineTabId>> {
        self.require_tab_containers(container)?;
        self.duplicate_tab_op(window, source, profile, foreground, container)
    }

    fn adopt_tab(&self, window: EngineWindowId, tab: EngineTabId) -> EngineResult<Adoption> {
        self.on_owner()?;
        self.require_host("move tabs")?;
        let (key, from, native) = {
            let state = self.shared.state.lock();
            let native = state.window(window)?.native;
            let entry = state.live_tab(tab)?;
            (entry.key.clone(), entry.window, native)
        };
        if from == Some(window) {
            return Ok(Adoption::Adopted);
        }
        if let Some(entry) = self.shared.state.lock().tabs.get_mut(&tab) {
            entry.moving_to = Some(window);
            entry.app_places = false;
            entry.invalidate_slot_shown();
        }
        let moved = self.sync("tab.create", json!({ "key": key }), native);
        if let Some(entry) = self.shared.state.lock().tabs.get_mut(&tab) {
            entry.moving_to = None;
        }
        let answer = match moved {
            Ok(answer) => answer,
            Err(EngineError::BadReply(problem)) => Value::String(problem),
            Err(error) => return Err(error),
        };
        if chromium_tab_id(&answer).is_none() {
            let home = from
                .and_then(|from| {
                    self.shared
                        .state
                        .lock()
                        .windows
                        .get(&from)
                        .map(|w| w.native)
                })
                .unwrap_or(0);
            let restored = self
                .sync("tab.create", json!({ "key": key }), home)
                .is_ok_and(|reply| chromium_tab_id(&reply).is_some());
            if !restored {
                self.shared
                    .reject("a tab whose failed move couldn't be put back");
                return Err(EngineError::failed(format!(
                    "moving {tab} failed and putting it back failed too; its next show places it in the window the app has it in",
                )));
            }
            self.show_again_after_rollback(tab, from, &key, home);
            return Err(EngineError::BadReply(format!(
                "moving {tab} answered without a tab id: {answer}"
            )));
        }
        let mut events = Vec::new();
        {
            let mut state = self.shared.state.lock();
            if let Some(from) = from
                && let Some(old) = state.windows.get_mut(&from)
            {
                old.tabs.retain(|t| *t != tab);
                if old.shown == Some(tab) {
                    old.shown = None;
                }
                events.push(EngineEvent::TabRemoved { window: from, tab });
            }
            if let Some(entry) = state.tabs.get_mut(&tab) {
                entry.window = Some(window);
                entry.slot_frame = None;
                entry.slot_holes.clear();
                entry.slot_radius = 0.0;
                entry.slot_top_radius = 0.0;
                entry.app_places = false;
                entry.invalidate_slot_shown();
            }
            state.request_visibility(tab, false);
            if let Some(entry) = state.windows.get_mut(&window) {
                entry.tabs.push(tab);
            }
            events.push(EngineEvent::TabInserted {
                window,
                tab,
                opener: None,
                disposition: "adopted".into(),
            });
        }
        self.shared.publish(events);
        Ok(Adoption::Adopted)
    }

    fn can_adopt_tab(&self, window: EngineWindowId, tab: EngineTabId) -> EngineResult<Adoption> {
        let state = self.shared.state.lock();
        state.window(window)?;
        let entry = state.tab(tab)?;
        Ok(if !self.transport.has_host_calls() {
            Adoption::Refused
        } else if entry.phase != Phase::Live {
            Adoption::Busy
        } else {
            Adoption::Adopted
        })
    }

    fn tabs_for_profile(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
    ) -> EngineResult<Vec<EngineTabId>> {
        let state = self.shared.state.lock();
        Ok(state
            .window(window)?
            .tabs
            .iter()
            .copied()
            .filter(|tab| {
                state
                    .tabs
                    .get(tab)
                    .is_some_and(|entry| entry.info.profile == Some(profile))
            })
            .collect())
    }

    fn tab_info(&self, tab: EngineTabId) -> EngineResult<TabInfo> {
        Ok(self.shared.state.lock().tab(tab)?.info.clone())
    }

    fn adopt_offer(&self, window: EngineWindowId, offer: &str) -> EngineResult<EngineTabId> {
        self.on_owner()?;
        self.require_host("adopt engine tabs")?;
        let native = self.shared.state.lock().window(window)?.native;
        let offered = self.take_offer(offer)?;
        let opened = {
            let mut state = self.shared.state.lock();
            state.profile_id(&offered.profile).map(|profile| {
                let (tab, key) = state.open(window, profile, offered.foreground);
                let entry = state.tabs.get_mut(&tab).expect("just opened");
                entry.opener = offered.opener;
                entry.disposition = adopted_disposition(&offered).into();
                entry.info.url = offered.url.clone();
                (tab, key)
            })
        };
        let Some((tab, key)) = opened else {
            self.fire("tab.discard", json!({ "adopt": offer }), 0)?;
            return Err(EngineError::bad_argument(
                "that tab offer's profile isn't loaded",
            ));
        };
        self.create(tab, json!({ "key": key, "adopt": offer }), native);
        Ok(tab)
    }

    fn refuse_offer(&self, offer: &str) -> EngineResult<()> {
        self.on_owner()?;
        self.require_host("refuse engine tabs")?;
        self.take_offer(offer)?;
        self.fire("tab.discard", json!({ "adopt": offer }), 0)
    }

    fn backend(&self) -> EngineBackend {
        self.transport.backend()
    }

    fn events(&self) -> &EventBus {
        &self.shared.bus
    }

    fn set_policy(&self, policy: Arc<dyn HostPolicy>) {
        *self.shared.policy.write() = policy;
    }

    fn run_with_args(&self, _args: &[String]) -> EngineResult<i32> {
        self.on_owner()?;
        {
            let mut state = self.shared.state.lock();
            if state.started {
                return Err(EngineError::AlreadyRunning);
            }
            state.started = true;
            state.profile_named("");
        }
        self.shared.bus.publish(EngineEvent::Started);
        Ok(0)
    }

    fn is_started(&self) -> bool {
        self.shared.state.lock().started
    }

    fn quit(&self) -> EngineResult<()> {
        self.require_host("quit through the host")?;
        self.on_owner()?;
        let bus = self.shared.bus.clone();
        self.transport.host_call(
            "app.quit",
            &json!({}),
            0,
            Box::new(move |result| {
                if let Err(error) = result {
                    log::warn!("desktop host app.quit failed, so Ardia stays open: {error}");
                    bus.publish(EngineEvent::QuitCancelled);
                }
            }),
        );
        Ok(())
    }

    fn query(&self, query: EngineQuery) -> EngineResult<Value> {
        match query {
            EngineQuery::ChromiumVersion | EngineQuery::KeepAliveState => {
                self.require_host("describe the engine")?;
                let info = self.host_info()?;
                let fields: &[&str] = if query == EngineQuery::ChromiumVersion {
                    &["chromiumVersion", "chromium"]
                } else {
                    &["keepAlive"]
                };
                Ok(fields
                    .iter()
                    .find_map(|field| info.get(*field).cloned())
                    .unwrap_or(Value::String(String::new())))
            }
            query => self.query_op(query),
        }
    }

    fn set_pages_peeking_other_sites(&self, pages: &[EngineTabId]) -> EngineResult<()> {
        self.send_pages_peeking_other_sites(pages)
    }

    fn set_link_keys(&self, peek: &str, split: &str) -> EngineResult<()> {
        self.send_link_keys(peek, split)
    }

    fn global(&self, command: GlobalCommand) -> EngineResult<()> {
        command.validate()?;
        match command {
            GlobalCommand::AnswerTerminate { quit, attempt } => {
                self.answer_open_quit(quit, attempt)
            }
            GlobalCommand::ResolveCloseWithDownloads {
                request,
                close_anyway,
            } => self.resolve_open_confirmation(request, close_anyway),
            GlobalCommand::AskBeforeTerminating => {
                self.shared.note_unsupported_op();
                Err(EngineError::Unsupported(
                    "resolve engine prompts outside the desktop host",
                ))
            }
            command => self.global_op(command),
        }
    }

    fn read_clipboard_text(&self) -> Reply<String> {
        if self.backend() != EngineBackend::Linux {
            self.shared.note_unsupported_op();
            return Reply::err(EngineError::Unsupported("read the clipboard"));
        }
        if let Err(error) = self
            .on_owner()
            .and_then(|_| self.require_host("read the clipboard"))
        {
            return Reply::err(error);
        }
        let (responder, reply) = Reply::channel();
        let shared = Arc::downgrade(&self.shared);
        self.transport.host_call(
            "engine.op",
            &json!({ "op": "readClipboardText" }),
            0,
            Box::new(move |result| {
                if matches!(&result, Err(EngineError::Unsupported(_)))
                    && let Some(shared) = shared.upgrade()
                {
                    shared.note_unsupported_op();
                }
                responder.send(result.and_then(|answer| {
                    answer
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            EngineError::BadReply(format!(
                                "readClipboardText answered {answer} without text"
                            ))
                        })
                }))
            }),
        );
        reply
    }

    fn hold_tabs_for_cli(&self, holds: &[CliHold]) -> EngineResult<CliHoldsKept> {
        self.hold_tabs_for_cli_op(holds)
    }

    fn default_profile(&self) -> EngineResult<EngineProfileId> {
        let mut state = self.shared.state.lock();
        if !state.started {
            return Err(EngineError::NotStarted);
        }
        Ok(state.profile_named(""))
    }

    fn load_profile(&self, directory_name: &str) -> Reply<EngineProfileId> {
        self.load_profile_op(directory_name)
    }

    fn profile_info(&self, profile: EngineProfileId) -> EngineResult<ProfileInfo> {
        self.profile_info_op(profile)
    }

    fn profile_command(
        &self,
        profile: EngineProfileId,
        command: ProfileCommand,
    ) -> EngineResult<()> {
        let name = self.shared.state.lock().profile(profile)?.to_owned();
        match command {
            ProfileCommand::Release => {
                self.require_host("release profiles")?;
                match self
                    .sync("profile.release", json!({ "profile": name }), 0)
                    .and_then(|answer| acknowledged("profile.release", &answer))
                {
                    Ok(()) => {
                        self.shared.state.lock().profiles.remove(&profile);
                        Ok(())
                    }
                    Err(error) if is_missing_profile_error(&error) => {
                        self.shared.state.lock().profiles.remove(&profile);
                        Err(EngineError::UnknownProfile(profile))
                    }
                    Err(error) => Err(error),
                }
            }
            command => self.profile_command_op(profile, command),
        }
    }

    fn load_component_extension(
        &self,
        profile: EngineProfileId,
        path: &str,
    ) -> Reply<Option<String>> {
        self.load_component_extension_op(profile, path)
    }

    fn sleep_idle_profile(
        &self,
        profile: EngineProfileId,
        hosted_tabs: &[EngineTabId],
    ) -> EngineResult<Option<String>> {
        self.sleep_idle_profile_op(profile, hosted_tabs)
    }

    fn fetch_icon(
        &self,
        profile: EngineProfileId,
        url: &str,
        max_bytes: usize,
    ) -> Reply<Option<Vec<u8>>> {
        self.fetch_icon_op(profile, url, max_bytes)
    }

    fn create_window(&self, frame: Rect) -> EngineResult<EngineWindowId> {
        self.on_owner()?;
        self.require_host("create hidden engine windows")?;
        if !frame.is_valid() {
            return Err(EngineError::bad_argument(
                "the window frame must be finite and not negative",
            ));
        }
        let native = self.transport.create_hidden_window(frame)?;
        let window = match self.attach_window(NativeWindowHandle(native as usize as *mut c_void)) {
            Ok(window) => window,
            Err(error) => {
                let _ = self.destroy_hidden(native);
                return Err(error);
            }
        };
        if let Some(entry) = self.shared.state.lock().windows.get_mut(&window) {
            entry.hidden = true;
        }
        Ok(window)
    }

    fn native_window_handle(&self, window: EngineWindowId) -> EngineResult<NativeWindow> {
        let native = self.shared.state.lock().window(window)?.native;
        Ok(NativeWindow::borrowed(NativeWindowHandle(
            native as usize as *mut c_void,
        )))
    }

    fn window_host_view(&self, window: EngineWindowId) -> EngineResult<NativeView> {
        let native = self.shared.state.lock().window(window)?.native;
        Ok(NativeView::borrowed(NativeViewHandle(
            native as usize as *mut c_void,
        )))
    }

    fn window_command(&self, window: EngineWindowId, command: WindowCommand) -> EngineResult<()> {
        self.on_owner()?;
        match command {
            WindowCommand::SetActiveProfile { profile } => {
                let mut state = self.shared.state.lock();
                if let Some(profile) = profile {
                    state.profile(profile)?;
                }
                state
                    .windows
                    .get_mut(&window)
                    .ok_or(EngineError::UnknownWindow(window))?
                    .active_profile = profile;
                Ok(())
            }
            WindowCommand::ActivateTab { tab } => {
                self.require_host("show tabs")?;
                let (key, native, frame, request) = {
                    let mut state = self.shared.state.lock();
                    let (native, content) = {
                        let entry = state.window(window)?;
                        (entry.native, entry.content)
                    };
                    let entry = state.live_tab(tab)?;
                    if entry.window != Some(window) {
                        return Err(EngineError::UnknownTab(tab));
                    }
                    let frame = if entry.slot_frame.is_some() {
                        None
                    } else {
                        Some(entry.frame.or(content).ok_or_else(|| {
                            EngineError::bad_argument(
                                "show the tab with a frame before activating it",
                            )
                        })?)
                    };
                    let key = entry.key.clone();
                    let request = state.request_visibility(tab, true).expect("checked above");
                    (key, native, frame, request)
                };
                if let Some(frame) = frame {
                    let shown = self.sync("tab.show", show_args(&key, Some(frame)), native)?;
                    acknowledged("tab.show", &shown)?;
                }
                self.shared.note_shown(tab, request, true);
                Ok(())
            }
            WindowCommand::PlaceTab { tab, .. } => {
                let state = self.shared.state.lock();
                state.window(window)?;
                if state.tab(tab)?.window == Some(window) {
                    Ok(())
                } else {
                    Err(EngineError::UnknownTab(tab))
                }
            }
            command @ (WindowCommand::ExtensionWindow { .. }
            | WindowCommand::ExtensionWindowClosing
            | WindowCommand::ExtensionRequestFailed { .. }) => {
                self.extension_window_command(window, command)
            }
            WindowCommand::Close => {
                let tabs = self.shared.state.lock().window(window)?.tabs.clone();
                let opening: Vec<EngineTabId> = {
                    let state = self.shared.state.lock();
                    state
                        .tabs
                        .iter()
                        .filter(|(_, t)| t.window == Some(window) && t.phase != Phase::Live)
                        .map(|(id, _)| *id)
                        .collect()
                };
                let mut failed = None;
                for tab in tabs.into_iter().chain(opening) {
                    match self.tab_command(tab, TabCommand::Close) {
                        Ok(()) | Err(EngineError::UnknownTab(_)) => {}
                        Err(error) => {
                            failed.get_or_insert(error);
                        }
                    }
                }
                self.detach_app_window(window);
                let removed = self.shared.state.lock().windows.remove(&window);
                if let Some(entry) = removed.filter(|entry| entry.hidden)
                    && let Err(error) = self.destroy_hidden(entry.native)
                {
                    failed.get_or_insert(error);
                }
                self.shared
                    .bus
                    .publish(EngineEvent::WindowClosed { window });
                failed.map_or(Ok(()), Err)
            }
            WindowCommand::PrepareProfile { profile } => {
                self.shared.state.lock().profile(profile).map(|_| ())
            }
            command @ (WindowCommand::SetInternal { .. } | WindowCommand::SetAutomation { .. }) => {
                self.set_window_flag(window, command)
            }
            command @ (WindowCommand::ShowInactive | WindowCommand::SetActedFullScreen { .. }) => {
                self.window_op_command(window, command)
            }
        }
    }

    fn open_tab(&self, window: EngineWindowId, request: OpenTab) -> EngineResult<EngineTabId> {
        self.on_owner()?;
        self.require_host("open tabs")?;
        self.require_tab_containers(request.container.as_deref())?;
        let (tab, key, native, profile) = {
            let mut state = self.shared.state.lock();
            let native = state.window(window)?.native;
            let profile = state.profile(request.profile)?.to_owned();
            let (tab, key) = state.open(window, request.profile, request.foreground);
            (tab, key, native, profile)
        };
        self.create(tab, json!({ "key": key, "url": request.url, "profile": profile, "container": request.container, "background": !request.foreground }), native);
        Ok(tab)
    }

    fn native_view_handle(&self, tab: EngineTabId) -> EngineResult<NativeView> {
        self.shared.state.lock().tab(tab)?;
        let view = self
            .native_view_op(tab, 0)?
            .ok_or_else(|| EngineError::failed("the tab has no page view yet"))?;
        if self.transport.backend() == EngineBackend::Linux
            && let Some(entry) = self.shared.state.lock().tabs.get_mut(&tab)
        {
            entry.app_places = true;
        }
        Ok(view)
    }

    fn devtools_view_handle(&self, tab: EngineTabId) -> EngineResult<Option<NativeView>> {
        self.shared.state.lock().tab(tab)?;
        unsupported_or(self.native_view_op(tab, 1), None)
    }

    fn navigation_entries(&self, tab: EngineTabId) -> EngineResult<Vec<NavigationEntry>> {
        self.require_host("list navigation entries")?;
        let (args, native) = self.tab_call(tab, "navigationEntries", json!({}))?;
        let answer = self.sync("tab.call", args, native)?;
        Ok(answer
            .get("entries")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|e| serde_json::from_value(e.clone()).ok())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn security_info(&self, tab: EngineTabId) -> EngineResult<SecurityInfo> {
        self.require_host("read page security")?;
        let (args, native) = self.tab_call(tab, "getSecurityInfo", json!({}))?;
        serde_json::from_value(self.sync("tab.call", args, native)?)
            .map_err(|e| EngineError::BadReply(e.to_string()))
    }

    fn password_prompt(&self, tab: EngineTabId) -> EngineResult<Option<PasswordPrompt>> {
        let seen = {
            let state = self.shared.state.lock();
            let entry = state.tab(tab)?;
            if entry.password_prompt.is_some() {
                return Ok(entry.password_prompt.clone());
            }
            entry.password_prompts_seen
        };
        let fetched: Option<PasswordPrompt> = self.prompt_op(tab, "passwordPrompt")?;
        let mut state = self.shared.state.lock();
        let entry = state
            .tabs
            .get_mut(&tab)
            .filter(|entry| entry.phase == Phase::Live)
            .ok_or(EngineError::UnknownTab(tab))?;
        if entry.password_prompts_seen == seen
            && let Some(mut prompt) = fetched
            && matches!(prompt.state.as_str(), "save" | "update")
        {
            entry.password_prompts_seen += 1;
            prompt.extra.insert(
                crate::PASSWORD_PROMPT_GENERATION.into(),
                json!(entry.password_prompts_seen),
            );
            entry.password_prompt = Some(prompt);
        }
        Ok(entry.password_prompt.clone())
    }

    fn autofill_prompt(&self, tab: EngineTabId) -> EngineResult<Option<AutofillPrompt>> {
        let cached = self.shared.state.lock().tab(tab)?.autofill_prompt.clone();
        if cached.is_some() {
            Ok(cached)
        } else {
            self.prompt_op(tab, "autofillPrompt")
        }
    }

    fn resolve_shown_password_prompt(
        &self,
        tab: EngineTabId,
        shown: &PasswordPrompt,
        action: PasswordPromptAction,
        username: Option<&str>,
        password: Option<&str>,
    ) -> EngineResult<()> {
        if password.is_some() {
            self.shared.note_unsupported_op();
            return Err(EngineError::Unsupported(
                "save an edited password on this platform",
            ));
        }
        let command = TabCommand::ResolvePasswordPrompt {
            action,
            username: username.map(str::to_owned),
        };
        command.validate()?;
        self.on_owner()?;
        self.require_host("drive tabs")?;
        self.answer_tab_prompt(tab, &command, Some(shown))
    }

    fn tab_command(&self, tab: EngineTabId, command: TabCommand) -> EngineResult<()> {
        command.validate()?;
        self.on_owner()?;
        self.require_host("drive tabs")?;
        match command {
            TabCommand::Close | TabCommand::CloseNow => {
                let (key, native) = {
                    let mut guard = self.shared.state.lock();
                    let state = &mut *guard;
                    let entry = state
                        .tabs
                        .get_mut(&tab)
                        .ok_or(EngineError::UnknownTab(tab))?;
                    if let Phase::Opening { show, .. } = entry.phase {
                        entry.phase = Phase::Opening { close: true, show };
                        return Ok(());
                    }
                    let key = entry.key.clone();
                    let native = entry
                        .window
                        .and_then(|w| state.windows.get(&w))
                        .map_or(0, |w| w.native);
                    (key, native)
                };
                self.fire("tab.close", json!({ "key": key }), native)?;
                let mut events = Vec::new();
                self.shared.state.lock().forget_tab(tab, &mut events);
                self.shared.publish(events);
                Ok(())
            }
            TabCommand::NoteShown { shown } => {
                if !shown {
                    let (key, native, request) = {
                        let mut state = self.shared.state.lock();
                        let request = state
                            .request_visibility(tab, false)
                            .ok_or(EngineError::UnknownTab(tab))?;
                        let native = {
                            let entry = state.tab(tab)?;
                            entry
                                .window
                                .and_then(|w| state.windows.get(&w))
                                .map_or(0, |w| w.native)
                        };
                        let entry = state.tabs.get_mut(&tab).expect("checked above");
                        entry.invalidate_slot_shown();
                        if let Phase::Opening { close, .. } = entry.phase {
                            entry.phase = Phase::Opening { close, show: false };
                            return Ok(());
                        }
                        (entry.key.clone(), native, request)
                    };
                    let hidden = self.sync("tab.show", show_args(&key, None), native)?;
                    acknowledged("tab.show", &hidden)?;
                    self.shared.note_shown(tab, request, false);
                }
                Ok(())
            }
            TabCommand::ResolvePasswordPrompt { .. } | TabCommand::ResolveAutofillPrompt { .. } => {
                self.answer_tab_prompt(tab, &command, None)
            }
            other => match tab_method(&other) {
                Some((method, args)) => {
                    let (args, native) = self.tab_call(tab, method, args)?;
                    self.fire("tab.call", args, native)
                }
                None => self.tab_op_command(tab, other),
            },
        }
    }

    fn tab_action(&self, tab: EngineTabId, action: TabAction) -> EngineResult<bool> {
        self.require_host("run tab actions")?;
        let unload = match action {
            TabAction::Discard => false,
            TabAction::UnloadKeepingHistory => true,
            action => return self.tab_action_op(tab, action),
        };
        let (args, native) = self.tab_call(tab, "discard", json!({ "unload": unload }))?;
        let answer = self.sync("tab.call", args, native)?;
        let outcome = answer.get("outcome").and_then(Value::as_str);
        if outcome == Some("unsupported") {
            self.shared.note_unsupported_op();
        }
        Ok(outcome == Some("discarded"))
    }

    fn sleep_if_hidden(&self, tab: EngineTabId, seconds: f64) -> EngineResult<Vec<i32>> {
        if !(seconds.is_finite() && seconds >= 0.0) {
            return Err(EngineError::bad_argument(
                "sleep time must be a non-negative number",
            ));
        }
        self.require_host("put tabs to sleep")?;
        let (args, native) = self.tab_call(tab, "sleepIfHidden", json!({ "seconds": seconds }))?;
        let answer = self.sync("tab.call", args, native)?;
        let kept_by = answer
            .get("keptBy")
            .and_then(Value::as_array)
            .ok_or_else(|| EngineError::BadReply("sleepIfHidden sent no keptBy".into()))?;
        Ok(kept_by
            .iter()
            .filter_map(Value::as_i64)
            .map(|code| code.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
            .collect())
    }

    fn sleep_if_unused(&self, tab: EngineTabId, seconds: f64) -> EngineResult<Vec<i32>> {
        self.sleep_if_unused_op(tab, seconds)
    }

    fn wake_if_sleeping(&self, tab: EngineTabId) -> EngineResult<bool> {
        unsupported_or(
            self.tab_query(tab, json!({ "op": "wakeIfSleeping" })),
            false,
        )
    }

    fn execute_extension_action(
        &self,
        tab: EngineTabId,
        extension_id: &str,
    ) -> EngineResult<String> {
        self.extension_tab_query(
            tab,
            "executeExtensionAction",
            json!({ "extensionId": extension_id }),
        )
    }

    fn extension_action_states(
        &self,
        tab: EngineTabId,
        extension_ids: &[String],
    ) -> EngineResult<ExtensionActionStates> {
        self.extension_tab_query(tab, "actionStates", json!({ "ids": extension_ids }))
    }

    fn side_panel_url(&self, tab: EngineTabId, extension_id: &str) -> EngineResult<Option<String>> {
        self.extension_tab_query(tab, "sidePanelUrl", json!({ "extensionId": extension_id }))
    }

    fn resolve_password_prompt(
        &self,
        tab: EngineTabId,
        action: PasswordPromptAction,
        username: Option<&str>,
        password: Option<&str>,
    ) -> EngineResult<()> {
        self.resolve_password_op(tab, action, username, password)
    }

    fn app_owns_windows(&self) -> bool {
        self.transport.has_host_calls()
    }

    fn presents_extension_windows(&self) -> bool {
        self.host_presents_extension_windows()
    }

    fn set_tab_slot(
        &self,
        window: EngineWindowId,
        tab: EngineTabId,
        frame: Option<Rect>,
        holes: &[PageHole],
    ) -> EngineResult<()> {
        self.set_tab_slot_rounded(window, tab, frame, holes, 0.0, 0.0)
    }

    fn set_tab_slot_rounded(
        &self,
        window: EngineWindowId,
        tab: EngineTabId,
        frame: Option<Rect>,
        holes: &[PageHole],
        radius: f64,
        top_radius: f64,
    ) -> EngineResult<()> {
        self.on_owner()?;
        if frame.is_some_and(|frame| !frame.is_valid() || frame.width <= 0.0 || frame.height <= 0.0)
        {
            return Err(EngineError::bad_argument(
                "the page slot must be finite and nonempty",
            ));
        }
        let clean = |value: f64| {
            if value.is_finite() && value > 0.0 {
                value
            } else {
                0.0
            }
        };
        let radius = clean(radius);
        let top_radius = clean(top_radius);
        let (key, native, generation) = {
            let mut state = self.shared.state.lock();
            let entry = state.live_tab(tab)?;
            if entry.window != Some(window) {
                return Err(EngineError::UnknownTab(tab));
            }
            let only_moved = frame.is_some()
                && entry.app_places
                && entry.slot_shown
                && entry.slot_frame.is_some()
                && holes.is_empty()
                && entry.slot_holes.is_empty()
                && entry.slot_radius == radius
                && entry.slot_top_radius == top_radius;
            let key = entry.key.clone();
            let generation = entry.slot_generation;
            let native = state.window(window)?.native;
            if only_moved {
                if let Some(entry) = state.tabs.get_mut(&tab) {
                    entry.slot_frame = frame;
                }
                return Ok(());
            }
            (key, native, generation)
        };
        let answer = self.sync(
            "tab.show",
            slot_args(&key, frame, holes, radius, top_radius),
            native,
        )?;
        acknowledged("tab.show", &answer)?;
        let mut state = self.shared.state.lock();
        if let Some(entry) = state
            .tabs
            .get_mut(&tab)
            .filter(|entry| entry.window == Some(window))
        {
            entry.slot_frame = frame;
            if frame.is_some() {
                if entry.slot_generation == generation {
                    entry.slot_shown = true;
                }
                entry.slot_holes = holes.to_vec();
                entry.slot_radius = radius;
                entry.slot_top_radius = top_radius;
            } else {
                entry.invalidate_slot_shown();
                entry.slot_holes = Vec::new();
                entry.slot_radius = 0.0;
                entry.slot_top_radius = 0.0;
            }
        }
        if frame.is_none()
            && let Some(window) = state.windows.get_mut(&window)
            && window.shown == Some(tab)
        {
            window.shown = None;
        }
        Ok(())
    }

    fn attach_app_window(
        &self,
        native: NativeWindowHandle,
        content: Option<Rect>,
    ) -> EngineResult<EngineWindowId> {
        self.attach_app_window_now(native, content)
    }

    fn detach_app_window(&self, window: EngineWindowId) {
        self.detach_app_window_now(window)
    }

    fn app_window_closed(&self, native: u64) {
        self.app_window_closed_now(native)
    }

    fn evaluate_js(&self, tab: EngineTabId, code: &str) -> Reply<Option<Value>> {
        let prepared = self
            .on_owner()
            .and_then(|_| self.require_host("evaluate scripts"))
            .and_then(|_| self.tab_call(tab, "evaluate", json!({ "code": code })));
        let (args, native) = match prepared {
            Ok(target) => target,
            Err(error) => return Reply::err(error),
        };
        let (responder, reply) = Reply::channel();
        let shared = Arc::downgrade(&self.shared);
        self.transport.host_call(
            "tab.call",
            &args,
            native,
            Box::new(move |result| {
                if matches!(&result, Err(EngineError::Unsupported(_)))
                    && let Some(shared) = shared.upgrade()
                {
                    shared.note_unsupported_op();
                }
                responder.send(result.and_then(|answer| evaluated(&answer)))
            }),
        );
        reply
    }

    fn ask_before_leaving(&self, tab: EngineTabId) -> Reply<bool> {
        self.ask_before_leaving_op(tab)
    }

    fn call_service(&self, name: &str, profile_dir: &str, args_json: &str) -> Reply<Value> {
        let prepared = self
            .on_owner()
            .and_then(|_| Ok((ServiceName::new(name)?, ServiceArgs::json(args_json)?)));
        match prepared {
            Ok((name, args)) => {
                self.transport
                    .engine_call(&name, service_profile(profile_dir), args)
            }
            Err(error) => Reply::err(error),
        }
    }

    fn call_service_raw(&self, name: &str, profile_dir: &str, args_json: &str) -> Reply<Vec<u8>> {
        let prepared = (|| {
            self.on_owner()?;
            let name = ServiceName::new(name)?;
            let args = ServiceArgs::json(args_json)?;
            Ok::<_, EngineError>((self.transport.service_dispatch()?, name, args))
        })();
        match prepared {
            Ok(((owner, dispatch), name, args)) => abi::call_service_for(
                owner,
                ServiceRoute::Dispatch(dispatch),
                &name,
                service_profile(profile_dir),
                args,
            ),
            Err(error) => Reply::err(error),
        }
    }

    fn call_service_secret(
        &self,
        name: &str,
        profile_dir: &str,
        args_json: zeroize::Zeroizing<String>,
    ) -> Reply<SecretValue> {
        let prepared = self
            .on_owner()
            .and_then(|_| Ok((ServiceName::new(name)?, ServiceArgs::secret(args_json)?)));
        match prepared {
            Ok((name, args)) => {
                self.transport
                    .engine_call_secret(&name, service_profile(profile_dir), args)
            }
            Err(error) => Reply::err(error),
        }
    }

    fn page_view(&self, _: &NativeView, _: PageViewQuery) -> EngineResult<bool> {
        self.shared.note_unsupported_op();
        Err(EngineError::Unsupported(
            "inspect page views on this platform",
        ))
    }

    fn set_scroll_observer(&self, _: bool) -> EngineResult<()> {
        self.shared.note_unsupported_op();
        Err(EngineError::Unsupported(
            "observe page scrolling on this platform",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{AcEngineEvent, AcEngineReply};
    use futures::executor::block_on;
    use std::ffi::CString;
    use std::sync::LazyLock;
    use std::time::Duration;

    #[derive(Default)]
    struct FakeHost {
        calls: Mutex<Vec<(String, Value, u64)>>,
        sink: Mutex<Option<Sink>>,
        refuse: Mutex<Vec<String>>,
        defer: Mutex<bool>,
        deferred: Mutex<Vec<Done>>,
        defer_show: Mutex<bool>,
        shows: Mutex<Vec<Done>>,
        finish_on_close: Mutex<bool>,
        services: Mutex<Vec<(String, String, String)>>,
        replies: Mutex<HashMap<String, Value>>,
        bad_replies: Mutex<Vec<String>>,
        replies_once: Mutex<Vec<(String, Value)>>,
        during: Mutex<Option<(String, Value)>>,
        during_topic: Mutex<Option<(String, String, Value)>>,
        linux: Mutex<bool>,
        v2: Mutex<bool>,
        makes_hidden: Mutex<bool>,
        made_hidden: Mutex<Vec<u64>>,
        unmade_hidden: Mutex<Vec<u64>>,
        keeps_hidden: Mutex<bool>,
        detached: Mutex<Vec<u64>>,
        closed_later: Mutex<Vec<u64>>,
        refuses_close_later: Mutex<bool>,
        trace: Mutex<Vec<String>>,
    }

    struct FakeTransport(Arc<FakeHost>);

    impl DesktopTransport for FakeTransport {
        fn backend(&self) -> EngineBackend {
            if *self.0.linux.lock() {
                EngineBackend::Linux
            } else {
                EngineBackend::Windows
            }
        }

        fn speaks_v2(&self) -> bool {
            *self.0.v2.lock()
        }

        fn has_host_calls(&self) -> bool {
            true
        }

        fn host_call(&self, verb: &str, args: &Value, window: u64, done: Done) {
            self.0
                .calls
                .lock()
                .push((verb.to_owned(), args.clone(), window));
            if verb == "tab.close" {
                self.0.trace.lock().push(format!(
                    "tab.close {} in {window:#x}",
                    args["key"].as_str().unwrap_or_default()
                ));
            }
            if self.0.refuse.lock().iter().any(|v| v == verb) {
                return done(Err(EngineError::Service {
                    service: verb.into(),
                    message: "no such tab".into(),
                }));
            }
            if verb == "tab.create" && *self.0.defer.lock() {
                self.0.deferred.lock().push(done);
                return;
            }
            if verb == "tab.show" && *self.0.defer_show.lock() {
                self.0.shows.lock().push(done);
                return;
            }
            if verb == "tab.close" && *self.0.finish_on_close.lock() {
                let pending: Vec<Done> = std::mem::take(&mut *self.0.deferred.lock());
                for finish in pending {
                    finish(Ok(json!({ "tab": 41 })));
                }
            }
            let method = args
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let scripted_key = format!("{verb}:{method}");
            let once = {
                let mut once = self.0.replies_once.lock();
                once.iter()
                    .position(|(key, _)| *key == scripted_key)
                    .map(|at| once.remove(at).1)
            };
            let scripted = once.or_else(|| self.0.replies.lock().get(&scripted_key).cloned());
            let during = {
                let mut during = self.0.during.lock();
                during
                    .as_ref()
                    .is_some_and(|(on, _)| on == verb)
                    .then(|| during.take())
                    .flatten()
            };
            if let Some((_, event)) = during {
                let sink = self.0.sink.lock().clone().unwrap();
                sink("bridge", HostPayload::Json(&event.to_string()));
            }
            let during_topic = {
                let mut during = self.0.during_topic.lock();
                during
                    .as_ref()
                    .is_some_and(|(on, _, _)| on == verb)
                    .then(|| during.take())
                    .flatten()
            };
            if let Some((_, topic, event)) = during_topic {
                let sink = self.0.sink.lock().clone().unwrap();
                sink(&topic, HostPayload::Json(&event.to_string()));
            }
            let bad = {
                let mut bad = self.0.bad_replies.lock();
                bad.iter().position(|v| v == verb).map(|at| bad.remove(at))
            };
            if bad.is_some() {
                return done(Err(EngineError::BadReply("not JSON".into())));
            }
            if let Some(reply) = scripted {
                return done(Ok(reply));
            }
            done(Ok(match (verb, method) {
                ("tab.create", _) => json!({ "tab": 77 }),
                ("tab.call", "navigationEntries") => {
                    json!({ "entries": [{ "url": "https://a.test/", "title": "A", "committed": true, "current": true }] })
                }
                ("tab.call", "getSecurityInfo") => {
                    json!({ "level": "secure", "url": "https://a.test/" })
                }
                ("tab.call", "discard") => json!({ "outcome": "discarded" }),
                ("tab.call", "evaluate") => json!({ "result": "{\"n\":2}" }),
                ("tab.call", "sleepIfHidden") => json!({ "keptBy": [3, 4] }),
                ("host.info", _) => json!({ "chromiumVersion": "149.0.1.2" }),
                _ => json!({ "ok": true }),
            }))
        }

        fn engine_call(
            &self,
            name: &ServiceName,
            profile: &str,
            args: ServiceArgs,
        ) -> Reply<Value> {
            self.0.services.lock().push((
                name.as_str().into(),
                profile.into(),
                args.as_str().into(),
            ));
            Reply::ok(json!({ "ok": true }))
        }

        fn engine_call_secret(
            &self,
            name: &ServiceName,
            profile: &str,
            _args: ServiceArgs,
        ) -> Reply<SecretValue> {
            self.0
                .services
                .lock()
                .push((name.as_str().into(), profile.into(), "<secret>".into()));
            Reply::ok(SecretValue::new(json!({ "ok": true })))
        }

        fn install_sink(&self, sink: Sink) -> EngineResult<()> {
            *self.0.sink.lock() = Some(sink);
            Ok(())
        }

        fn abandon_host_calls(&self) {}

        fn cancel_service_calls(&self) {}

        fn create_hidden_window(&self, frame: Rect) -> EngineResult<u64> {
            if !*self.0.makes_hidden.lock() {
                return Err(EngineError::Unsupported(NO_HIDDEN_WINDOWS));
            }
            assert!(frame.width > 0.0 && frame.height > 0.0);
            let mut made = self.0.made_hidden.lock();
            let handle = 0x9000 + made.len() as u64;
            made.push(handle);
            Ok(handle)
        }

        fn destroy_hidden_window(&self, window_handle: u64) -> EngineResult<()> {
            if *self.0.keeps_hidden.lock() {
                return Err(EngineError::failed("DestroyWindow failed"));
            }
            self.0.unmade_hidden.lock().push(window_handle);
            self.0
                .trace
                .lock()
                .push(format!("destroy {window_handle:#x}"));
            Ok(())
        }

        fn close_hidden_window_later(&self, window_handle: u64) -> EngineResult<()> {
            self.0.closed_later.lock().push(window_handle);
            if *self.0.refuses_close_later.lock() {
                return Err(EngineError::failed("PostMessageW and SendMessageW failed"));
            }
            Ok(())
        }

        fn detach_surface(&self, window_handle: u64) {
            self.0.detached.lock().push(window_handle);
        }
    }

    fn desktop() -> (
        DesktopEngine<FakeTransport>,
        Arc<FakeHost>,
        EngineWindowId,
        EngineProfileId,
    ) {
        let host = Arc::new(FakeHost::default());
        let engine = DesktopEngine::new(FakeTransport(host.clone())).unwrap();
        engine.run_with_args(&[]).unwrap();
        let window = engine
            .attach_window(NativeWindowHandle(0x5000 as *mut c_void))
            .unwrap();
        let profile = engine.default_profile().unwrap();
        (engine, host, window, profile)
    }

    struct FrontWindow(Option<u64>);

    impl HostPolicy for FrontWindow {
        fn dialog_parent(&self) -> Option<u64> {
            self.0
        }
    }

    #[test]
    fn an_engine_dialog_belongs_to_the_front_window_and_opens_alone_when_none_is_known() {
        let (engine, _host, _window, _profile) = desktop();
        let ask = |question: Value| engine.shared.answer(&question);
        let front = || ask(json!({ "question": "dialogParent" }));
        assert_eq!(front(), None);
        engine.set_policy(Arc::new(FrontWindow(None)));
        assert_eq!(front(), None);
        engine.set_policy(Arc::new(FrontWindow(Some(0x7000))));
        assert_eq!(
            front(),
            Some(json!({ "window": "28672", "toplevel": null }))
        );
        assert_eq!(
            ask(json!({ "question": "dialogParent", "window": "42" })),
            Some(json!({ "window": "42", "toplevel": null })),
            "asking again after a wrong password keeps the window that asked first"
        );
        for broken in [json!("x"), json!(42), Value::Null] {
            assert_eq!(
                ask(json!({ "question": "dialogParent", "window": broken })),
                None
            );
        }
    }

    #[test]
    fn the_engine_hears_that_a_window_without_pages_closed_and_a_page_window_detaches_once() {
        let (engine, host, _window, _profile) = desktop();
        engine.app_window_closed(0x7000);
        assert!(
            host.detached.lock().is_empty(),
            "only Linux asks from app windows"
        );
        *host.linux.lock() = true;
        let pages = engine
            .attach_app_window(NativeWindowHandle(0x6000 as *mut c_void), None)
            .unwrap();
        engine.app_window_closed(0x6000);
        assert!(host.detached.lock().is_empty());
        engine.detach_app_window(pages);
        engine.app_window_closed(0x7000);
        assert_eq!(*host.detached.lock(), vec![0x6000, 0x7000]);
    }

    fn send(host: &FakeHost, topic: &str, payload: Value) {
        let sink = host.sink.lock().clone().unwrap();
        sink(topic, HostPayload::Json(&payload.to_string()));
    }

    fn open(
        engine: &DesktopEngine<FakeTransport>,
        window: EngineWindowId,
        profile: EngineProfileId,
        foreground: bool,
    ) -> EngineTabId {
        engine
            .open_tab(
                window,
                OpenTab {
                    url: "https://a.test/".into(),
                    profile,
                    foreground,
                    container: None,
                },
            )
            .unwrap()
    }

    fn key_of(engine: &DesktopEngine<FakeTransport>, tab: EngineTabId) -> String {
        engine.shared.state.lock().tab(tab).unwrap().key.clone()
    }

    fn navigate(host: &FakeHost, key: &str, data: Value) {
        send(
            host,
            "tab",
            json!({ "key": key, "name": "navigation", "data": data }),
        );
    }

    #[test]
    fn the_windows_host_takes_the_link_peek_keys_and_other_hosts_refuse_them() {
        let (engine, host, _, _) = desktop();
        engine.set_link_keys("alt", "altShift").unwrap();
        let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "peek.config");
        assert_eq!(args, json!({ "peek": "alt", "split": "altShift" }));
        assert_eq!(native, 0);
        *host.linux.lock() = true;
        let before = host.calls.lock().len();
        assert!(matches!(
            engine.set_link_keys("shift", "altShift"),
            Err(EngineError::Unsupported(_))
        ));
        assert_eq!(
            host.calls.lock().len(),
            before,
            "Linux takes no peek.config"
        );
    }

    #[test]
    fn the_windows_host_learns_which_pages_peek_other_sites_by_their_keys() {
        let (engine, host, window, profile) = desktop();
        let pinned = open(&engine, window, profile, true);
        let key = key_of(&engine, pinned);
        let gone = EngineTabId::from_raw(9_999).expect("an id no tab has");
        engine
            .set_pages_peeking_other_sites(&[pinned, gone])
            .unwrap();
        let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "peek.config");
        assert_eq!(args, json!({ "otherSitePages": [key] }));
        assert_eq!(native, 0);
        engine.set_pages_peeking_other_sites(&[]).unwrap();
        let (_, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(args, json!({ "otherSitePages": [] }));
        *host.linux.lock() = true;
        let before = host.calls.lock().len();
        assert!(matches!(
            engine.set_pages_peeking_other_sites(&[pinned]),
            Err(EngineError::Unsupported(_))
        ));
        assert_eq!(host.calls.lock().len(), before);
    }

    #[test]
    fn a_link_the_host_opens_reaches_the_app_as_a_tab_open_window_event() {
        let (engine, host, window, profile) = desktop();
        let events = engine.subscribe();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let data = json!({
            "url": "https://b.test/next",
            "disposition": "peek",
            "userGesture": true,
            "site": false,
            "point": { "x": 4.0, "y": 5.0 }
        });
        send(
            &host,
            "tab",
            json!({ "key": key, "name": "openWindow", "data": data }),
        );
        let drained = events.drain();
        assert!(drained.contains(&EngineEvent::Service(ServiceEvent {
            topic: "tab.openWindow".into(),
            profile: None,
            off_the_record: false,
            payload: json!({ "tab": tab.get(), "data": data }),
        })));
    }

    #[test]
    fn crash_status_accepts_named_and_legacy_desktop_events() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let events = engine.subscribe();
        for (data, status, code) in [
            (
                json!({"status":"launchFailed", "code":-9}),
                "launchFailed",
                -9,
            ),
            (
                json!({"status":139, "reason":"oom", "code":139}),
                "oom",
                139,
            ),
            (json!({"status":3}), "unknown", 0),
        ] {
            send(
                &host,
                "tab",
                json!({"key":key,"name":"crashed","data":data}),
            );
            assert_eq!(
                events.drain(),
                [EngineEvent::RendererGone {
                    tab,
                    status: status.into(),
                    code
                }]
            );
        }
    }

    #[test]
    fn tabs_open_with_keys_and_follow_host_events() {
        let (engine, host, window, profile) = desktop();
        let events = engine.subscribe();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let (verb, args, native) = host.calls.lock()[0].clone();
        assert_eq!(verb, "tab.create");
        assert_eq!(
            args,
            json!({ "key": key, "url": "https://a.test/", "profile": "", "container": null, "background": false })
        );
        assert_eq!(native, 0x5000);
        assert_eq!(engine.tab_info(tab).unwrap().tab_id, 77);
        navigate(
            &host,
            &key,
            json!({ "url": "https://a.test/", "title": "A", "canGoBack": false, "canGoForward": false, "isLoading": true, "committedUrl": "https://a.test/" }),
        );
        navigate(
            &host,
            &key,
            json!({ "url": "https://a.test/", "title": "A", "canGoBack": true, "canGoForward": false, "isLoading": false, "committedUrl": "https://a.test/" }),
        );
        send(
            &host,
            "tab",
            json!({ "key": "unknown", "name": "progress", "data": { "progress": 0.5 } }),
        );
        send(
            &host,
            "tab",
            json!({ "key": key, "name": "zoom", "data": { "zoom": 1.25 } }),
        );
        let drained = events.drain();
        assert_eq!(
            drained[0],
            EngineEvent::TabInserted {
                window,
                tab,
                opener: None,
                disposition: "foreground".into()
            }
        );
        assert!(
            !drained
                .iter()
                .any(|e| matches!(e, EngineEvent::TabActivated { .. })),
            "a tab that was never shown isn't active"
        );
        assert!(drained.contains(&EngineEvent::LoadingChanged { tab, loading: true }));
        assert_eq!(
            drained
                .iter()
                .filter(|e| matches!(e, EngineEvent::DocumentCommitted { .. }))
                .count(),
            1
        );
        assert_eq!(
            engine.tab_info(tab).unwrap().committed_origin.as_deref(),
            Some("https://a.test")
        );
        assert!(drained.contains(&EngineEvent::NavigationStateChanged {
            tab,
            can_go_back: true,
            can_go_forward: false
        }));
        assert!(drained.contains(&EngineEvent::LoadingChanged {
            tab,
            loading: false
        }));
        assert_eq!(
            drained
                .iter()
                .filter(|e| matches!(e, EngineEvent::UrlChanged { .. }))
                .count(),
            1
        );
        assert_eq!(
            drained.last(),
            Some(&EngineEvent::ZoomChanged { tab, zoom: 1.25 })
        );
    }

    fn container_tab(
        engine: &DesktopEngine<FakeTransport>,
        window: EngineWindowId,
        profile: EngineProfileId,
    ) -> EngineResult<EngineTabId> {
        engine.open_tab(
            window,
            OpenTab {
                url: "https://isolated.test/".into(),
                profile,
                foreground: true,
                container: Some("ctr-test".into()),
            },
        )
    }

    #[test]
    fn a_host_with_tab_containers_gets_the_container_id_without_a_profile_change() {
        let (engine, host, window, profile) = desktop();
        host.replies
            .lock()
            .insert("host.info:".into(), json!({ "tabContainers": true }));
        container_tab(&engine, window, profile).unwrap();
        let (verb, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "tab.create");
        assert_eq!(args["container"], "ctr-test");
        assert_eq!(args["profile"], "");
    }

    #[test]
    fn container_support_is_retried_after_failure_and_reused_until_stop() {
        let (engine, host, window, profile) = desktop();
        host.bad_replies.lock().push("host.info".into());
        assert!(matches!(
            container_tab(&engine, window, profile),
            Err(EngineError::BadReply(_))
        ));
        host.replies
            .lock()
            .insert("host.info:".into(), json!({ "tabContainers": true }));
        container_tab(&engine, window, profile).unwrap();
        container_tab(&engine, window, profile).unwrap();
        assert_eq!(
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "host.info")
                .count(),
            2
        );
        engine.stop();
        host.replies.lock().remove("host.info:");
        assert!(matches!(
            engine.require_tab_containers(Some("ctr-test")),
            Err(EngineError::Unsupported(_))
        ));
        assert_eq!(
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "host.info")
                .count(),
            3
        );
    }

    #[test]
    fn a_host_without_tab_containers_refuses_them_instead_of_using_default_storage() {
        let (engine, host, window, profile) = desktop();
        assert_eq!(engine.unsupported_ops(), 0);
        assert!(matches!(
            container_tab(&engine, window, profile),
            Err(EngineError::Unsupported(_))
        ));
        assert_eq!(engine.unsupported_ops(), 1);
        assert!(
            host.calls
                .lock()
                .iter()
                .all(|(verb, _, _)| verb != "tab.create"),
            "no page opens in the profile's default storage"
        );
        assert!(matches!(
            futures::executor::block_on(engine.delete_container(profile, "ctr-test")),
            Err(EngineError::Unsupported(_))
        ));
        assert_eq!(engine.unsupported_ops(), 2);
    }

    fn window_ops(host: &FakeHost) -> Vec<(Value, u64)> {
        host.calls
            .lock()
            .iter()
            .filter(|(verb, _, _)| verb == "window.op")
            .map(|(_, args, native)| (args.clone(), *native))
            .collect()
    }

    #[test]
    fn extension_windows_reach_a_host_that_lists_them_as_tab_keys_in_order() {
        let (engine, host, window, profile) = desktop();
        *host.v2.lock() = true;
        host.replies.lock().insert(
            "host.info:".into(),
            json!({ "capabilities": ["ArdiaShell.windowState", "ArdiaShell.extensionWindows"] }),
        );
        let first = open(&engine, window, profile, true);
        let second = open(&engine, window, profile, false);
        assert!(engine.presents_extension_windows());
        engine
            .window_command(
                window,
                WindowCommand::ExtensionWindow {
                    tabs: vec![second, first],
                    focused: true,
                    state: crate::commands::ExtensionWindowState::Maximized,
                    done: Vec::new(),
                    active: Some(second),
                    pinned: 1,
                },
            )
            .unwrap();
        engine
            .window_command(
                window,
                WindowCommand::ExtensionWindow {
                    tabs: vec![first],
                    focused: false,
                    state: crate::commands::ExtensionWindowState::Normal,
                    done: vec!["r1".into(), "r2".into()],
                    active: None,
                    pinned: 0,
                },
            )
            .unwrap();
        engine
            .window_command(window, WindowCommand::ExtensionWindowClosing)
            .unwrap();
        engine
            .window_command(
                window,
                WindowCommand::ExtensionRequestFailed {
                    request: "r3".into(),
                    error: "no such tab".into(),
                },
            )
            .unwrap();
        assert_eq!(
            window_ops(&host),
            vec![
                (
                    json!({ "op": "extensionWindow", "tabs": [key_of(&engine, second), key_of(&engine, first)], "focused": true, "state": "maximized", "active": key_of(&engine, second), "pinned": 1 }),
                    0x5000
                ),
                (
                    json!({ "op": "extensionWindow", "tabs": [key_of(&engine, first)], "focused": false, "state": "normal", "active": null, "done": ["r1", "r2"] }),
                    0x5000
                ),
                (json!({ "op": "extensionWindowClosing" }), 0x5000),
                (
                    json!({ "op": "extensionRequestFailed", "request": "r3", "error": "no such tab" }),
                    0x5000
                ),
            ]
        );
    }

    fn extension_requests(
        engine: &DesktopEngine<FakeTransport>,
    ) -> crate::events::EventSubscription {
        engine.subscribe()
    }

    fn requested(events: &crate::events::EventSubscription) -> Vec<ExtensionWindowRequest> {
        events
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::ExtensionWindowRequest(request) => Some(request),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn extension_window_requests_arrive_with_engine_ids_or_as_unresolvable() {
        let (engine, host, window, profile) = desktop();
        let first = open(&engine, window, profile, true);
        let second = open(&engine, window, profile, false);
        let events = extension_requests(&engine);
        let handle = (0x5000_u64).to_string();
        send(
            &host,
            "extensionMoveTabs",
            json!({ "request": "m1", "tabs": [key_of(&engine, second)], "window": handle, "before": key_of(&engine, first) }),
        );
        send(
            &host,
            "extensionMoveTabs",
            json!({ "request": "m2", "tabs": ["nobody"], "window": handle, "before": null }),
        );
        send(
            &host,
            "extensionCreateWindow",
            json!({ "request": "c1", "tabs": [], "urls": ["https://x.test/"], "focused": false, "state": "maximized", "type": "popup", "profile": "", "incognito": false }),
        );
        send(
            &host,
            "extensionCreateWindow",
            json!({ "request": "c2", "tabs": [], "urls": [], "focused": true, "profile": "@", "incognito": true }),
        );
        send(
            &host,
            "extensionCreateWindow",
            json!({ "request": "c3", "tabs": [], "urls": [], "focused": true, "profile": "@Nobody", "incognito": true }),
        );
        send(
            &host,
            "extensionUpdateWindow",
            json!({ "request": "u1", "window": handle, "state": "fullscreen" }),
        );
        send(
            &host,
            "extensionUpdateWindow",
            json!({ "request": "u2", "window": handle, "state": "sideways" }),
        );
        send(
            &host,
            "extensionRemoveWindow",
            json!({ "request": "r1", "window": "999" }),
        );
        send(
            &host,
            "extensionRemoveWindow",
            json!({ "request": "r2", "window": handle, "profile": "@" }),
        );
        send(&host, "extensionRemoveWindow", json!({ "window": handle }));
        assert_eq!(
            requested(&events),
            vec![
                ExtensionWindowRequest::MoveTabs {
                    request: "m1".into(),
                    tabs: vec![second],
                    window,
                    before: Some(first),
                },
                ExtensionWindowRequest::Unresolvable {
                    request: "m2".into(),
                    error: "no such tab".into(),
                },
                ExtensionWindowRequest::CreateWindow {
                    request: "c1".into(),
                    tabs: Vec::new(),
                    urls: vec!["https://x.test/".into()],
                    focused: false,
                    state: crate::commands::ExtensionWindowState::Maximized,
                    popup: true,
                    profile: Some(profile),
                    incognito: false,
                },
                ExtensionWindowRequest::CreateWindow {
                    request: "c2".into(),
                    tabs: Vec::new(),
                    urls: Vec::new(),
                    focused: true,
                    state: crate::commands::ExtensionWindowState::Normal,
                    popup: false,
                    profile: Some(profile),
                    incognito: true,
                },
                ExtensionWindowRequest::Unresolvable {
                    request: "c3".into(),
                    error: "no such profile".into(),
                },
                ExtensionWindowRequest::UpdateWindow {
                    request: "u1".into(),
                    window,
                    focused: None,
                    state: Some(crate::commands::ExtensionWindowState::Fullscreen),
                },
                ExtensionWindowRequest::Unresolvable {
                    request: "u2".into(),
                    error: "that window state isn't one Ardia knows".into(),
                },
                ExtensionWindowRequest::Unresolvable {
                    request: "r1".into(),
                    error: "no such window".into(),
                },
                ExtensionWindowRequest::Unresolvable {
                    request: "r2".into(),
                    error: "no such profile".into(),
                },
            ],
            "a request without an id is dropped"
        );
    }

    #[test]
    fn an_offer_names_the_window_and_the_tab_an_extension_asked_for() {
        let (engine, host, window, profile) = desktop();
        let anchor = open(&engine, window, profile, true);
        let events = engine.subscribe();
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:90", "url": "https://x.test/", "profile": "", "targetWindow": (0x5000_u64).to_string(), "before": key_of(&engine, anchor) }),
        );
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:91", "url": "https://y.test/", "profile": "", "targetWindow": "12345", "before": key_of(&engine, anchor) }),
        );
        let offers: Vec<(Option<EngineWindowId>, Option<EngineTabId>)> = events
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::TabOffered { offer } => Some((offer.target_window, offer.before)),
                _ => None,
            })
            .collect();
        assert_eq!(offers, vec![(Some(window), Some(anchor)), (None, None)]);
    }

    #[test]
    fn a_host_without_extension_windows_is_sent_none_and_the_commands_still_succeed() {
        let (engine, host, window, profile) = desktop();
        *host.v2.lock() = true;
        host.replies.lock().insert(
            "host.info:".into(),
            json!({ "capabilities": ["ArdiaShell.windowState"] }),
        );
        let tab = open(&engine, window, profile, true);
        assert!(!engine.presents_extension_windows());
        engine
            .window_command(
                window,
                WindowCommand::ExtensionWindow {
                    tabs: vec![tab],
                    focused: false,
                    state: crate::commands::ExtensionWindowState::Normal,
                    done: Vec::new(),
                    active: Some(tab),
                    pinned: 0,
                },
            )
            .unwrap();
        engine
            .window_command(window, WindowCommand::ExtensionWindowClosing)
            .unwrap();
        assert!(window_ops(&host).is_empty());
    }

    #[test]
    fn documents_follow_the_host_counter_or_the_origin() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let events = engine.subscribe();
        let committed = |events: &crate::events::EventSubscription| {
            events
                .drain()
                .into_iter()
                .filter(|e| matches!(e, EngineEvent::DocumentCommitted { .. }))
                .count()
        };
        navigate(
            &host,
            &key,
            json!({ "url": "https://a.test/one", "committedUrl": "https://user@A.test/one?q#x" }),
        );
        assert_eq!(committed(&events), 1);
        navigate(
            &host,
            &key,
            json!({ "url": "https://a.test/two", "committedUrl": "https://a.test/two" }),
        );
        assert_eq!(
            committed(&events),
            0,
            "a same-origin URL change proves nothing"
        );
        navigate(
            &host,
            &key,
            json!({ "url": "about:blank", "committedUrl": "about:blank" }),
        );
        assert_eq!(committed(&events), 0, "opaque origins aren't guessed");
        assert_eq!(
            engine.tab_info(tab).unwrap().committed_origin,
            None,
            "an opaque commit doesn't keep the last site's origin"
        );
        navigate(
            &host,
            &key,
            json!({ "url": "https://b.test/", "committedUrl": "https://b.test/", "documentCount": 4 }),
        );
        assert_eq!(committed(&events), 1);
        navigate(
            &host,
            &key,
            json!({ "url": "https://b.test/#top", "committedUrl": "https://b.test/#top", "documentCount": 4 }),
        );
        assert_eq!(committed(&events), 0);
        navigate(
            &host,
            &key,
            json!({ "url": "https://b.test/", "committedUrl": "https://b.test/", "documentCount": 5, "committedOrigin": "https://b.test" }),
        );
        assert_eq!(committed(&events), 1, "a reload is a new document");
        let info = engine.tab_info(tab).unwrap();
        assert_eq!(info.committed_document_count, 5);
        assert_eq!(info.committed_origin.as_deref(), Some("https://b.test"));
        navigate(
            &host,
            &key,
            json!({ "url": "https://c.test/", "committedUrl": "https://c.test/", "documentCount": 6, "committedOrigin": null }),
        );
        assert_eq!(committed(&events), 1);
        assert_eq!(
            engine.tab_info(tab).unwrap().committed_origin,
            None,
            "a sandboxed document keeps its opaque origin"
        );
        assert_eq!(
            origin_of("HTTPS://X.Test:8443/p"),
            Some("https://x.test:8443".into())
        );
        assert_eq!(origin_of("file:///etc/hosts"), None);
        assert_eq!(origin_of("1http://x/"), None);
        assert_eq!(origin_of("blob:https://x.test/1"), None);
    }

    #[test]
    fn desktop_page_slots_send_physical_frames_without_activating_each_pane() {
        let (engine, host, window, profile) = desktop();
        let left = open(&engine, window, profile, true);
        let right = open(&engine, window, profile, false);
        let frames = [
            (left, Rect::new(189.0, 62.0, 400.0, 601.0)),
            (right, Rect::new(597.0, 62.0, 401.0, 601.0)),
        ];
        let events = engine.subscribe();
        for (tab, frame) in frames {
            engine.set_tab_slot(window, tab, Some(frame), &[]).unwrap();
        }
        assert!(
            !events
                .drain()
                .iter()
                .any(|event| matches!(event, EngineEvent::TabActivated { .. }))
        );
        let shows = || {
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "tab.show")
                .map(|(_, args, _)| args.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shows(),
            frames.map(|(tab, frame)| slot_args(&key_of(&engine, tab), Some(frame), &[], 0.0, 0.0))
        );
        assert_eq!(shows()[0]["unit"], json!("px"));
        assert!(shows()[0].get("holes").is_none());
        engine.activate_tab(window, right).unwrap();
        assert_eq!(shows().len(), 2);
        engine.set_tab_slot(window, left, None, &[]).unwrap();
        assert_eq!(
            shows().last(),
            Some(&json!({"key": key_of(&engine, left), "visible": false}))
        );
    }

    #[test]
    fn desktop_page_slots_carry_the_rounded_corner_radius() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let frame = Rect::new(9.0, 9.0, 700.0, 500.0);
        let last_show = || {
            host.calls
                .lock()
                .iter()
                .rev()
                .find(|(verb, _, _)| verb == "tab.show")
                .map(|(_, args, _)| args.clone())
                .unwrap()
        };
        engine
            .set_tab_slot_rounded(window, tab, Some(frame), &[], 18.0, 0.0)
            .unwrap();
        let args = last_show();
        assert_eq!(args["unit"], json!("px"));
        assert_eq!(args["radius"], json!(18.0));
        assert_eq!(args["topRadius"], json!(0.0));
        engine
            .set_tab_slot_rounded(window, tab, Some(frame), &[], 18.0, 18.0)
            .unwrap();
        assert_eq!(last_show()["radius"], json!(18.0));
        assert!(
            last_show().get("topRadius").is_none(),
            "matching top corners reuse the bottom radius"
        );
        engine.set_tab_slot(window, tab, Some(frame), &[]).unwrap();
        assert!(
            last_show().get("radius").is_none() && last_show().get("topRadius").is_none(),
            "square pages omit the radii"
        );
        engine
            .set_tab_slot_rounded(window, tab, Some(frame), &[], f64::NAN, f64::NAN)
            .unwrap();
        assert!(
            last_show().get("radius").is_none() && last_show().get("topRadius").is_none(),
            "non-finite radii are treated as square"
        );

        let (engine, host, window, profile) = desktop();
        *host.linux.lock() = true;
        *host.v2.lock() = true;
        host.replies
            .lock()
            .insert("tab.op:".into(), json!({ "handle": "4660" }));
        let tab = open(&engine, window, profile, true);
        let shows = || {
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "tab.show")
                .map(|(_, args, _)| args.clone())
                .collect::<Vec<_>>()
        };
        engine
            .set_tab_slot_rounded(window, tab, Some(frame), &[], 18.0, 0.0)
            .unwrap();
        engine.native_view_handle(tab).unwrap();
        let before = shows().len();
        engine
            .set_tab_slot_rounded(window, tab, Some(frame), &[], 18.0, 0.0)
            .unwrap();
        engine
            .set_tab_slot_rounded(
                window,
                tab,
                Some(Rect::new(12.0, 9.0, 690.0, 500.0)),
                &[],
                18.0,
                0.0,
            )
            .unwrap();
        assert_eq!(
            shows().len(),
            before,
            "an unchanged radius and frame move locally"
        );
        engine
            .set_tab_slot_rounded(
                window,
                tab,
                Some(Rect::new(12.0, 9.0, 690.0, 500.0)),
                &[],
                20.0,
                0.0,
            )
            .unwrap();
        let sent = shows();
        assert_eq!(sent.len(), before + 1, "a changed radius asks the engine");
        assert_eq!(sent.last().unwrap()["radius"], json!(20.0));
        engine
            .set_tab_slot_rounded(
                window,
                tab,
                Some(Rect::new(12.0, 9.0, 690.0, 500.0)),
                &[],
                20.0,
                20.0,
            )
            .unwrap();
        let sent = shows();
        assert_eq!(
            sent.len(),
            before + 2,
            "a changed top radius asks the engine"
        );
        assert!(sent.last().unwrap().get("topRadius").is_none());
        engine
            .set_tab_slot_rounded(
                window,
                tab,
                Some(Rect::new(16.0, 9.0, 680.0, 500.0)),
                &[],
                20.0,
                20.0,
            )
            .unwrap();
        assert_eq!(
            shows().len(),
            before + 2,
            "moving a rounded page is still local"
        );
    }

    #[test]
    fn a_linux_page_the_app_places_moves_without_a_tab_show_per_frame() {
        for linux in [true, false] {
            let (engine, host, window, profile) = desktop();
            *host.linux.lock() = linux;
            *host.v2.lock() = true;
            host.replies
                .lock()
                .insert("tab.op:".into(), json!({ "handle": "4660" }));
            let tab = open(&engine, window, profile, true);
            let shows = || {
                host.calls
                    .lock()
                    .iter()
                    .filter(|(verb, _, _)| verb == "tab.show")
                    .count()
            };
            engine
                .set_tab_slot(window, tab, Some(Rect::new(0.0, 0.0, 400.0, 600.0)), &[])
                .unwrap();
            engine.native_view_handle(tab).unwrap();
            let before = shows();
            for step in 1..=30 {
                let x = f64::from(step) * 4.0;
                engine
                    .set_tab_slot(window, tab, Some(Rect::new(x, 0.0, 400.0 - x, 600.0)), &[])
                    .unwrap();
            }
            let moved = shows() - before;
            if linux {
                assert_eq!(
                    moved, 0,
                    "the app moves the page itself, so the engine isn't asked each frame"
                );
            } else {
                assert_eq!(
                    moved, 30,
                    "Windows places pages from the slot, so every frame is sent"
                );
            }
            BrowserEngine::note_shown(&engine, tab, false).unwrap();
            let hidden = shows();
            engine
                .set_tab_slot(window, tab, Some(Rect::new(8.0, 0.0, 392.0, 600.0)), &[])
                .unwrap();
            assert_eq!(
                shows(),
                hidden + 1,
                "after the page was hidden, the next slot shows it again"
            );
            let before_offer = shows();
            send(
                &host,
                "tab.opened",
                json!({ "adopt": "offered:77", "url": "https://linked.test/", "foreground": true, "opener": key_of(&engine, tab) }),
            );
            engine
                .set_tab_slot(window, tab, Some(Rect::new(12.0, 0.0, 388.0, 600.0)), &[])
                .unwrap();
            assert_eq!(
                shows(),
                before_offer + 1,
                "a foreground tab opened natively can take the browser, so the next slot shows this one again"
            );
            engine.set_tab_slot(window, tab, None, &[]).unwrap();
            let hidden = shows();
            engine
                .set_tab_slot(window, tab, Some(Rect::new(0.0, 0.0, 400.0, 600.0)), &[])
                .unwrap();
            assert_eq!(
                shows(),
                hidden + 1,
                "showing it again after a hide always asks the engine"
            );
        }
    }

    #[test]
    fn a_page_the_app_places_with_a_hole_resends_the_hole_when_it_moves() {
        let (engine, host, window, profile) = desktop();
        *host.linux.lock() = true;
        *host.v2.lock() = true;
        host.replies
            .lock()
            .insert("tab.op:".into(), json!({ "handle": "4660" }));
        let tab = open(&engine, window, profile, true);
        let shows = || {
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "tab.show")
                .map(|(_, args, _)| args.clone())
                .collect::<Vec<_>>()
        };
        let menu = PageHole::new(Rect::new(300.0, 120.0, 200.0, 160.0), 8.0);
        engine
            .set_tab_slot(
                window,
                tab,
                Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
                &[menu],
            )
            .unwrap();
        engine.native_view_handle(tab).unwrap();
        let before = shows().len();
        engine
            .set_tab_slot(
                window,
                tab,
                Some(Rect::new(240.0, 0.0, 560.0, 600.0)),
                &[menu],
            )
            .unwrap();
        let sent = shows();
        assert_eq!(
            sent.len(),
            before + 1,
            "the hole is cut relative to the page, so a moved page needs it again"
        );
        assert_eq!(sent.last().unwrap()["x"], json!(240.0));
        assert_eq!(
            sent.last().unwrap()["holes"],
            json!([[300.0, 120.0, 200.0, 160.0, 8.0]])
        );
        engine
            .set_tab_slot(window, tab, Some(Rect::new(240.0, 0.0, 560.0, 600.0)), &[])
            .unwrap();
        let cleared = shows();
        assert_eq!(
            cleared.len(),
            before + 2,
            "closing the menu clears the hole"
        );
        assert!(cleared.last().unwrap().get("holes").is_none());
        engine
            .set_tab_slot(window, tab, Some(Rect::new(250.0, 0.0, 550.0, 600.0)), &[])
            .unwrap();
        assert_eq!(
            shows().len(),
            before + 2,
            "without holes the app moves the page itself again"
        );
    }

    #[test]
    fn desktop_page_slots_cut_holes_for_ui_drawn_over_the_page() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let frame = Rect::new(189.0, 62.0, 800.0, 601.0);
        let menu = PageHole::new(Rect::new(170.0, 300.0, 240.0, 320.0), 12.0);
        let bar = PageHole::new(Rect::new(300.0, 120.0, 600.0, 48.0), 0.0);
        let empty = PageHole::new(Rect::new(10.0, 10.0, 0.0, 40.0), 0.0);
        let broken = PageHole::new(Rect::new(f64::NAN, 10.0, 20.0, 40.0), 0.0);
        engine
            .set_tab_slot(window, tab, Some(frame), &[menu, empty, broken, bar])
            .unwrap();
        let last_show = || {
            host.calls
                .lock()
                .iter()
                .rev()
                .find(|(verb, _, _)| verb == "tab.show")
                .map(|(_, args, _)| args.clone())
                .unwrap()
        };
        let shown = last_show();
        assert_eq!(shown["unit"], json!("px"));
        assert_eq!(
            shown["holes"],
            json!([
                [170.0, 300.0, 240.0, 320.0, 12.0],
                [300.0, 120.0, 600.0, 48.0, 0.0]
            ])
        );
        engine.set_tab_slot(window, tab, None, &[menu]).unwrap();
        assert_eq!(
            last_show(),
            json!({"key": key_of(&engine, tab), "visible": false})
        );
    }

    #[test]
    fn commands_map_onto_host_verbs() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        engine.load_url(tab, "https://b.test/", true).unwrap();
        engine.reload_ignoring_cache(tab).unwrap();
        engine.find(tab, "rust", false).unwrap();
        engine.show_devtools_panel(tab, "console").unwrap();
        assert!(matches!(
            engine.set_zoom(tab, 1.5),
            Err(EngineError::Unsupported(_))
        ));
        let calls = host.calls.lock().clone();
        let methods: Vec<_> = calls
            .iter()
            .skip(1)
            .map(|(_, args, _)| args["method"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(methods, ["loadUrl", "forceReload", "find", "showDevTools"]);
        assert_eq!(calls[1].1["userInitiated"], json!(true));
        assert_eq!(calls[4].1["panel"], json!("console"));
        assert_eq!(engine.navigation_entries(tab).unwrap()[0].title, "A");
        assert_eq!(
            engine.security_info(tab).unwrap().level,
            SecurityLevel::Secure
        );
        assert_eq!(engine.discard(tab), Ok(true));
        assert_eq!(engine.sleep_if_hidden(tab, 5.0), Ok(vec![3, 4]));
        assert_eq!(
            block_on(engine.evaluate_js(tab, "1+1")),
            Ok(Some(json!({ "n": 2 })))
        );
        assert!(matches!(
            block_on(engine.devtools_call(tab, "Page.reload", None, Duration::from_secs(1))),
            Err(EngineError::Unsupported(_))
        ));
        assert_eq!(engine.chromium_version().unwrap(), "149.0.1.2");
    }

    #[test]
    fn a_windows_host_runs_an_extensions_toolbar_click_over_tab_calls() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let id = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        let popup = format!("chrome-extension://{id}/popup.html");
        script(
            &host,
            "tab.call",
            "executeExtensionAction",
            json!({ "result": "popup" }),
        );
        script(
            &host,
            "tab.call",
            "actionStates",
            json!({ "result": { id: {
                "enabled": true, "title": "uBlock Origin", "badgeText": "3",
                "badgeColor": "#666666", "badgeTextColor": null, "icon": "", "popup": popup
            } } }),
        );
        script(&host, "tab.call", "sidePanelUrl", json!({ "result": null }));
        let before = host.calls.lock().len();
        assert_eq!(
            engine.execute_extension_action(tab, id),
            Ok("popup".to_owned()),
            "a click on Windows runs the action instead of failing as a v2-only operation"
        );
        let states = engine
            .extension_action_states(tab, &[id.to_owned()])
            .unwrap();
        assert_eq!(states[id].title, "uBlock Origin");
        assert_eq!(states[id].popup, Some(json!(popup)));
        assert_eq!(engine.side_panel_url(tab, id), Ok(None));
        let sent: Vec<_> = host.calls.lock()[before..]
            .iter()
            .map(|(verb, args, native)| (verb.clone(), args.clone(), *native))
            .collect();
        assert_eq!(
            sent,
            vec![
                (
                    "tab.call".to_owned(),
                    json!({ "key": key, "method": "executeExtensionAction", "extensionId": id }),
                    0x5000
                ),
                (
                    "tab.call".to_owned(),
                    json!({ "key": key, "method": "actionStates", "ids": [id] }),
                    0x5000
                ),
                (
                    "tab.call".to_owned(),
                    json!({ "key": key, "method": "sidePanelUrl", "extensionId": id }),
                    0x5000
                ),
            ]
        );

        *host.v2.lock() = true;
        let before = host.calls.lock().len();
        let _ = engine.execute_extension_action(tab, id);
        let last = host.calls.lock()[before..].to_vec();
        assert_eq!(
            last.iter()
                .map(|(verb, args, _)| (verb.as_str(), args["op"].clone()))
                .collect::<Vec<_>>(),
            vec![("tab.op", json!("executeExtensionAction"))],
            "a v2 host keeps its tab.op operation"
        );
    }

    #[test]
    fn activation_reuses_the_last_page_frame() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        assert!(matches!(
            engine.activate_tab(window, tab),
            Err(EngineError::BadArgument(_))
        ));
        let events = engine.subscribe();
        let frame = Rect::new(10.0, 20.0, 800.0, 600.0);
        engine.show_tab(tab, Some(frame)).unwrap();
        assert_eq!(
            events.drain(),
            vec![EngineEvent::TabActivated { window, tab }]
        );
        engine.show_tab(tab, Some(frame)).unwrap();
        engine.activate_tab(window, tab).unwrap();
        assert!(
            events.drain().is_empty(),
            "showing the shown tab again changes nothing"
        );
        let last = host.calls.lock().last().cloned().unwrap();
        assert_eq!(last.0, "tab.show");
        assert_eq!(
            last.1,
            json!({ "key": key, "visible": true, "x": 10.0, "y": 20.0, "width": 800.0, "height": 600.0 })
        );
        engine.note_shown(tab, false).unwrap();
        engine.activate_tab(window, tab).unwrap();
        assert_eq!(
            events.drain(),
            vec![EngineEvent::TabActivated { window, tab }]
        );
        engine.note_shown(tab, false).unwrap();
        host.refuse.lock().push("tab.show".into());
        assert!(engine.activate_tab(window, tab).is_err());
        assert!(engine.show_tab(tab, Some(frame)).is_err());
        assert!(events.drain().is_empty());
    }

    #[test]
    fn closing_while_opening_closes_once_the_host_answers() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let events = engine.subscribe();
        let tab = open(&engine, window, profile, true);
        assert!(events.drain().is_empty());
        assert!(engine.load_url(tab, "https://b.test/", true).is_err());
        engine
            .show_tab(tab, Some(Rect::new(0.0, 0.0, 100.0, 100.0)))
            .unwrap();
        engine.close(tab).unwrap();
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 9 })));
        assert_eq!(events.drain(), vec![EngineEvent::TabWillClose { tab }]);
        assert_eq!(host.calls.lock().last().unwrap().0, "tab.close");
        assert_eq!(engine.tab_info(tab), Err(EngineError::UnknownTab(tab)));
    }

    #[test]
    fn a_load_that_starts_while_opening_reports_loading_once_live() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let events = engine.subscribe();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        navigate(
            &host,
            &key,
            json!({ "url": "https://a.test/", "title": "a.test/", "canGoBack": false, "canGoForward": false, "isLoading": true }),
        );
        send(
            &host,
            "tab",
            json!({ "key": key, "name": "progress", "data": { "progress": 0.3 } }),
        );
        assert!(events.drain().is_empty());
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 9 })));
        assert_eq!(
            events.drain(),
            vec![
                EngineEvent::TabInserted {
                    window,
                    tab,
                    opener: None,
                    disposition: "foreground".into()
                },
                EngineEvent::LoadingChanged { tab, loading: true },
                EngineEvent::ProgressChanged { tab, progress: 0.3 },
            ]
        );
        navigate(
            &host,
            &key,
            json!({ "url": "https://a.test/", "title": "A", "canGoBack": false, "canGoForward": false, "isLoading": false }),
        );
        assert!(events.drain().contains(&EngineEvent::LoadingChanged {
            tab,
            loading: false
        }));
    }

    #[test]
    fn a_load_that_ends_while_opening_reports_no_loading_once_live() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let events = engine.subscribe();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        for loading in [true, false] {
            navigate(
                &host,
                &key,
                json!({ "url": "https://a.test/", "title": "A", "canGoBack": false, "canGoForward": false, "isLoading": loading }),
            );
        }
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 9 })));
        assert_eq!(
            events.drain(),
            vec![EngineEvent::TabInserted {
                window,
                tab,
                opener: None,
                disposition: "foreground".into()
            }]
        );
    }

    #[test]
    fn a_deferred_open_shows_its_frame_once_live() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = open(&engine, window, profile, false);
        engine
            .show_tab(tab, Some(Rect::new(1.0, 2.0, 3.0, 4.0)))
            .unwrap();
        let events = engine.subscribe();
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 5 })));
        assert_eq!(
            events.drain(),
            vec![
                EngineEvent::TabInserted {
                    window,
                    tab,
                    opener: None,
                    disposition: "background".into()
                },
                EngineEvent::TabActivated { window, tab }
            ]
        );
        let last = host.calls.lock().last().cloned().unwrap();
        assert_eq!(last.0, "tab.show");
        assert_eq!(last.1["width"], json!(3.0));
        let hidden = open(&engine, window, profile, true);
        host.refuse.lock().push("tab.show".into());
        engine
            .show_tab(hidden, Some(Rect::new(1.0, 2.0, 3.0, 4.0)))
            .unwrap();
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 6 })));
        assert_eq!(
            events.drain(),
            vec![EngineEvent::TabInserted {
                window,
                tab: hidden,
                opener: None,
                disposition: "foreground".into()
            }],
            "a refused show never announces activation"
        );
    }

    #[test]
    fn a_refused_tab_is_taken_back() {
        let (engine, host, window, profile) = desktop();
        host.refuse.lock().push("tab.create".into());
        let events = engine.subscribe();
        let tab = open(&engine, window, profile, false);
        let key = key_of_closed(&host);
        assert_eq!(events.drain(), vec![EngineEvent::TabWillClose { tab }]);
        assert_eq!(engine.tab_info(tab), Err(EngineError::UnknownTab(tab)));
        let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "tab.close", "the host lets go of anything it bound");
        assert_eq!(args, json!({ "key": key }));
        assert_eq!(native, 0x5000);
    }

    fn key_of_closed(host: &FakeHost) -> String {
        host.calls
            .lock()
            .iter()
            .rev()
            .find(|(verb, _, _)| verb == "tab.create")
            .and_then(|(_, args, _)| args["key"].as_str().map(str::to_owned))
            .unwrap()
    }

    #[test]
    fn keys_never_repeat_across_engines() {
        let (first, first_host, window, profile) = desktop();
        let one = open(&first, window, profile, true);
        let first_key = key_of(&first, one);
        let events = first.subscribe();
        drop(first);
        assert!(events.is_finished(), "dropping the engine ends its stream");
        let (second, _, window, profile) = desktop();
        let two = open(&second, window, profile, true);
        assert_eq!(one.get(), two.get());
        assert_ne!(first_key, key_of(&second, two));
        let calls = first_host.calls.lock().clone();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].0, "tab.close");
        assert_eq!(calls[1].1, json!({ "key": first_key }));
    }

    #[test]
    fn teardown_closes_live_and_late_tabs() {
        let (engine, host, window, profile) = desktop();
        let live = open(&engine, window, profile, true);
        let live_key = key_of(&engine, live);
        *host.defer.lock() = true;
        let late = open(&engine, window, profile, true);
        let late_key = key_of(&engine, late);
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:20", "url": "x", "profile": "" }),
        );
        let adopted = engine.adopt_offer(window, "offered:20").unwrap();
        let adopted_key = key_of(&engine, adopted);
        drop(engine);
        let closed = |host: &FakeHost| {
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "tab.close")
                .map(|(_, args, _)| args["key"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let mut first = closed(&host);
        first.sort();
        let mut expected = vec![live_key, late_key.clone(), adopted_key.clone()];
        expected.sort();
        assert_eq!(first, expected);
        let mut deferred = std::mem::take(&mut *host.deferred.lock());
        let adopt_done = deferred.pop().unwrap();
        let late_done = deferred.pop().unwrap();
        late_done(Ok(json!({ "tab": 3 })));
        assert_eq!(
            closed(&host).last(),
            Some(&late_key),
            "a tab the host finished opening after teardown is closed again"
        );
        adopt_done(Err(EngineError::failed("the tab could not move")));
        let calls = host.calls.lock().clone();
        assert_eq!(calls[calls.len() - 2].1, json!({ "key": adopted_key }));
        assert_eq!(calls[calls.len() - 1].0, "tab.discard");
    }

    #[test]
    fn an_open_landing_during_teardown_is_closed_again() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let opening = open(&engine, window, profile, true);
        let key = key_of(&engine, opening);
        *host.finish_on_close.lock() = true;
        drop(engine);
        let closes = host
            .calls
            .lock()
            .iter()
            .filter(|(verb, args, _)| verb == "tab.close" && args["key"] == json!(key))
            .count();
        assert_eq!(
            closes, 2,
            "once by teardown, once when the late open answered"
        );
    }

    #[test]
    fn an_opening_tab_cannot_take_the_window_back() {
        let (engine, host, window, profile) = desktop();
        let frame = Rect::new(0.0, 0.0, 10.0, 10.0);
        let picked = open(&engine, window, profile, true);
        engine.show_tab(picked, Some(frame)).unwrap();
        *host.defer.lock() = true;
        let late = open(&engine, window, profile, true);
        let late_key = key_of(&engine, late);
        engine.show_tab(late, Some(frame)).unwrap();
        engine.activate_tab(window, picked).unwrap();
        let events = engine.subscribe();
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 5 })));
        assert_eq!(
            events.drain(),
            vec![EngineEvent::TabInserted {
                window,
                tab: late,
                opener: None,
                disposition: "foreground".into()
            }]
        );
        assert!(
            !host
                .calls
                .lock()
                .iter()
                .any(|(verb, args, _)| verb == "tab.show" && args["key"] == json!(late_key)),
            "the user picked another tab after this one asked to be shown"
        );
        assert_eq!(
            engine.shared.state.lock().windows[&window].shown,
            Some(picked)
        );
        let hidden = open(&engine, window, profile, true);
        let hidden_key = key_of(&engine, hidden);
        engine.show_tab(hidden, Some(frame)).unwrap();
        engine.note_shown(hidden, false).unwrap();
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 6 })));
        assert!(
            !host
                .calls
                .lock()
                .iter()
                .any(|(verb, args, _)| verb == "tab.show" && args["key"] == json!(hidden_key)),
            "hiding an opening tab cancels its queued show"
        );
    }

    #[test]
    fn a_newer_visibility_request_wins_over_a_late_show() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = open(&engine, window, profile, true);
        engine
            .show_tab(tab, Some(Rect::new(0.0, 0.0, 10.0, 10.0)))
            .unwrap();
        let events = engine.subscribe();
        *host.defer_show.lock() = true;
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 8 })));
        let late_show = host.shows.lock().pop().expect("the deferred show went out");
        *host.defer_show.lock() = false;
        engine.note_shown(tab, false).unwrap();
        late_show(Ok(json!({ "ok": true })));
        assert_eq!(
            events.drain(),
            vec![EngineEvent::TabInserted {
                window,
                tab,
                opener: None,
                disposition: "foreground".into()
            }],
            "the hide came after the show was sent, so the late reply announces nothing"
        );
        let shared = engine.shared.clone();
        *host.defer.lock() = true;
        let other = open(&engine, window, profile, true);
        engine
            .show_tab(other, Some(Rect::new(0.0, 0.0, 10.0, 10.0)))
            .unwrap();
        let done = host.deferred.lock().pop().unwrap();
        let before = host.calls.lock().len();
        let Settled::Inserted { show: Some(show) } = shared.settle(other, Ok(json!({ "tab": 9 })))
        else {
            panic!("the open settles with its pending show");
        };
        drop(done);
        engine.note_shown(other, false).unwrap();
        assert!(!shared.still_wanted(other, show.request));
        assert_eq!(host.calls.lock().len(), before + 1);
    }

    #[test]
    fn closing_forgets_the_tab_and_tells_the_host() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let events = engine.subscribe();
        engine.close(tab).unwrap();
        assert_eq!(
            events.drain(),
            vec![
                EngineEvent::TabWillClose { tab },
                EngineEvent::TabRemoved { window, tab }
            ]
        );
        assert_eq!(host.calls.lock().last().unwrap().0, "tab.close");
        assert_eq!(engine.go_back(tab), Err(EngineError::UnknownTab(tab)));
        send(
            &host,
            "tab",
            json!({ "key": key, "name": "progress", "data": { "progress": 1 } }),
        );
        assert!(events.drain().is_empty());
        engine.close_window(window).unwrap();
        assert_eq!(
            engine.window_info(window),
            Err(EngineError::UnknownWindow(window))
        );
    }

    #[test]
    fn a_relaunch_with_links_opens_them_like_open_urls() {
        let (engine, host, _window, _profile) = desktop();
        let events = engine.subscribe();
        send(
            &host,
            "relaunch",
            json!({ "urls": ["https://ardia.dev/", "file:///C:/Users/a/page.html"] }),
        );
        send(&host, "relaunch", json!({ "urls": "https://ardia.dev/" }));
        send(&host, "relaunch", json!({}));
        assert_eq!(
            events.drain(),
            [EngineEvent::OpenUrls {
                activation: Default::default(),
                urls: vec![
                    "https://ardia.dev/".to_owned(),
                    "file:///C:/Users/a/page.html".to_owned()
                ],
                sender: None,
            }]
        );
    }

    #[test]
    fn a_relaunch_without_links_asks_for_a_window() {
        let (engine, host, _window, _profile) = desktop();
        let events = engine.subscribe();
        send(&host, "relaunch", json!({ "urls": [] }));
        send(&host, "relaunch", json!({ "urls": ["https://ardia.dev/"] }));
        assert_eq!(
            events.drain(),
            [
                EngineEvent::WindowRequested {
                    private: false,
                    urls: Vec::new(),
                    activation: Default::default(),
                },
                EngineEvent::OpenUrls {
                    activation: Default::default(),
                    urls: vec!["https://ardia.dev/".to_owned()],
                    sender: None,
                },
            ]
        );
    }

    #[test]
    fn a_private_or_new_window_relaunch_asks_for_that_window_with_its_links() {
        let (engine, host, _window, _profile) = desktop();
        let events = engine.subscribe();
        send(&host, "relaunch", json!({ "urls": [], "private": true }));
        send(
            &host,
            "relaunch",
            json!({ "urls": ["https://ardia.dev/"], "private": true, "newWindow": true }),
        );
        send(
            &host,
            "relaunch",
            json!({ "urls": ["https://a.test/", "https://b.test/"], "newWindow": true }),
        );
        send(
            &host,
            "relaunch",
            json!({ "urls": ["https://c.test/"], "private": "yes" }),
        );
        assert_eq!(
            events.drain(),
            [
                EngineEvent::WindowRequested {
                    private: true,
                    urls: Vec::new(),
                    activation: Default::default(),
                },
                EngineEvent::WindowRequested {
                    private: true,
                    urls: vec!["https://ardia.dev/".to_owned()],
                    activation: Default::default(),
                },
                EngineEvent::WindowRequested {
                    private: false,
                    urls: vec!["https://a.test/".to_owned(), "https://b.test/".to_owned()],
                    activation: Default::default(),
                },
                EngineEvent::OpenUrls {
                    activation: Default::default(),
                    urls: vec!["https://c.test/".to_owned()],
                    sender: None,
                },
            ]
        );
    }

    #[test]
    fn bridge_events_decode_the_mac_names_with_desktop_ids() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let events = engine.subscribe();
        send(
            &host,
            "bridge",
            json!({ "event": "permissionRequest", "key": key_of(&engine, tab), "request": {} }),
        );
        send(
            &host,
            "bridge",
            json!({ "event": "closeCancelled", "windowHandle": (0x5000_u64).to_string() }),
        );
        send(
            &host,
            "bridge",
            json!({ "event": "permissionDismissed", "requestId": "r1" }),
        );
        send(
            &host,
            "bridge",
            json!({ "event": "extensionInstallPrompt", "profile": "", "prompt": { "requestId": "install1" } }),
        );
        assert_eq!(engine.events().open_prompts().len(), 1);
        send(
            &host,
            "bridge",
            json!({ "event": "extensionInstallDismissed", "requestId": "install1" }),
        );
        assert!(engine.events().open_prompts().is_empty());
        let drained = events.drain();
        assert!(
            matches!(&drained[0], EngineEvent::PermissionRequested { tab: Some(t), .. } if *t == tab)
        );
        assert_eq!(
            drained[1..3],
            [
                EngineEvent::WindowCloseCancelled { window },
                EngineEvent::PermissionDismissed {
                    request_id: "r1".into()
                },
            ]
        );
        assert!(matches!(
            &drained[3],
            EngineEvent::ExtensionInstallPrompt {
                profile: Some(p),
                tab: None,
                prompt
            } if *p == profile && prompt.request_id == "install1"
        ));
        assert_eq!(
            drained[4],
            EngineEvent::ExtensionInstallDismissed {
                request_id: "install1".into()
            }
        );
        for dropped in [
            json!({ "event": "permissionRequest", "key": "t-gone", "request": {} }),
            json!({ "event": "closeCancelled", "windowHandle": "77" }),
            json!({ "event": "closeCancelled", "windowHandle": 20480 }),
            json!({ "event": "title", "key": key_of(&engine, tab), "title": "x" }),
            json!({ "name": "closeCancelled" }),
            json!({ "event": "closeCancelled", "window": window.get() }),
        ] {
            send(&host, "bridge", dropped.clone());
            assert!(events.drain().is_empty(), "{dropped} is dropped");
        }
        send(
            &host,
            "bridge",
            json!({ "event": "permissionRequest", "tab": tab.get(), "request": {} }),
        );
        assert!(
            matches!(
                events.drain().as_slice(),
                [EngineEvent::PermissionRequested { tab: None, .. }]
            ),
            "an engine's own numeric tab id never names an app tab"
        );
        send(
            &host,
            "bridge",
            json!({ "event": "confirmCloseWithDownloads", "windowHandle": "20480", "count": 1, "request": "4294967296" }),
        );
        send(
            &host,
            "bridge",
            json!({ "event": "shownTitle", "key": key_of(&engine, tab), "title": "Shown" }),
        );
        let drained = events.drain();
        assert_eq!(
            drained[0],
            EngineEvent::ConfirmCloseWithDownloads {
                window,
                count: 1,
                request: 4_294_967_296
            }
        );
        assert!(matches!(&drained[1], EngineEvent::ShownTitleChanged { tab: t, .. } if *t == tab));
        let profiles = engine.shared.state.lock().profiles.len();
        for dropped in [
            json!({ "event": "windowCreatedByEngine", "windowHandle": "20480", "profile": "" }),
            json!({ "event": "windowClosed", "windowHandle": "20480" }),
            json!({ "event": "confirmCloseWithDownloads", "windowHandle": "20480", "request": "x" }),
            json!({ "event": "extensionInstallPrompt", "profile": "ghost" }),
        ] {
            send(&host, "bridge", dropped.clone());
            assert!(events.drain().is_empty(), "{dropped} is dropped");
        }
        assert_eq!(
            engine.shared.state.lock().profiles.len(),
            profiles,
            "an engine event never mints a profile"
        );
        send(&host, "bridge", Value::String("not an object".into()));
        assert!(events.drain().is_empty());
    }

    #[test]
    fn native_closes_and_offers_reach_the_app() {
        let (engine, host, window, profile) = desktop();
        let opener = open(&engine, window, profile, true);
        let events = engine.subscribe();
        send(
            &host,
            "tab",
            json!({ "key": key_of(&engine, opener), "name": "windowClose", "data": {} }),
        );
        assert_eq!(
            events.drain(),
            vec![
                EngineEvent::TabWillClose { tab: opener },
                EngineEvent::TabRemoved {
                    window,
                    tab: opener
                }
            ]
        );
        let source = open(&engine, window, profile, true);
        events.drain();
        send(
            &host,
            "tab.opened",
            json!({
                "adopt": "offered:12", "url": "https://popup.test/", "foreground": false, "window": true,
                "profile": "", "opener": key_of(&engine, source), "popup": { "x": 5, "y": 6, "width": 400, "height": 300 },
                "parent": "0", "fromClick": false
            }),
        );
        let offer = match events.drain().pop() {
            Some(EngineEvent::TabOffered { offer }) => offer,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(offer.opener, Some(source));
        assert_eq!(offer.popup, Some(Rect::new(5.0, 6.0, 400.0, 300.0)));
        assert_eq!(
            engine.open_prompts(),
            vec![EngineEvent::TabOffered {
                offer: offer.clone()
            }]
        );
        let adopted = engine.adopt_offer(window, &offer.id).unwrap();
        let (verb, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "tab.create");
        assert_eq!(
            args,
            json!({ "key": key_of(&engine, adopted), "adopt": "offered:12" })
        );
        let drained = events.drain();
        assert_eq!(
            drained,
            vec![EngineEvent::TabInserted {
                window,
                tab: adopted,
                opener: Some(source),
                disposition: "background_tab".into()
            }],
            "adopting a background offer doesn't activate it"
        );
        assert!(engine.open_prompts().is_empty());
        assert!(engine.adopt_offer(window, &offer.id).is_err());
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:13", "url": "x", "profile": "" }),
        );
        engine.refuse_offer("offered:13").unwrap();
        assert_eq!(host.calls.lock().last().unwrap().0, "tab.discard");
        assert!(engine.refuse_offer("offered:13").is_err());
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:14", "url": "x", "profile": "" }),
        );
        host.refuse.lock().push("tab.create".into());
        let failed = engine.adopt_offer(window, "offered:14").unwrap();
        assert_eq!(
            engine.tab_info(failed),
            Err(EngineError::UnknownTab(failed))
        );
        let calls = host.calls.lock().clone();
        let (verb, args, _) = calls[calls.len() - 2].clone();
        assert_eq!(
            verb, "tab.close",
            "a failed adoption releases the native tab"
        );
        assert_eq!(args["key"], json!(key_of_closed(&host)));
        let (verb, args, _) = calls[calls.len() - 1].clone();
        assert_eq!(verb, "tab.discard", "and lets go of the offer");
        assert_eq!(args, json!({ "adopt": "offered:14" }));
    }

    #[test]
    fn an_adopted_offer_keeps_the_disposition_of_the_link_that_opened_it() {
        let offer = |foreground: bool, opener: Option<EngineTabId>| TabOffer {
            foreground,
            opener,
            ..TabOffer::default()
        };
        let page = EngineTabId::from_raw(7);
        assert_eq!(adopted_disposition(&offer(true, page)), "foreground_tab");
        assert_eq!(adopted_disposition(&offer(false, page)), "background_tab");
        assert_eq!(adopted_disposition(&offer(false, None)), "background_tab");
        assert_eq!(adopted_disposition(&offer(true, None)), "adopted");
    }

    #[test]
    fn engine_topics_unwrap_into_service_events() {
        let (engine, host, _, _) = desktop();
        let events = engine.subscribe();
        send(
            &host,
            "engine",
            json!({ "topic": "bookmarks.changed", "payload": { "profile": "Work" } }),
        );
        send(
            &host,
            "engine",
            json!({ "topic": "downloads.changed", "payload": { "download": { "id": "d1", "state": "complete" } } }),
        );
        send(&host, "engine", json!({ "nothing": true }));
        send(&host, "tabs.strips", json!({ "strips": [] }));
        let drained = events.drain();
        assert_eq!(drained.len(), 3);
        assert!(
            matches!(&drained[0], EngineEvent::Service(e) if e.topic == "bookmarks.changed" && e.profile.as_deref() == Some("Work"))
        );
        assert!(
            matches!(&drained[1], EngineEvent::Download(DownloadEvent::Changed { item, .. }) if item.id == "d1")
        );
        assert!(matches!(&drained[2], EngineEvent::Service(e) if e.topic == "tabs.strips"));
    }

    #[test]
    fn calls_from_another_thread_fail_cleanly() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let before = host.calls.lock().len();
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    assert_eq!(
                        engine.load_url(tab, "https://b.test/", true),
                        Err(EngineError::WrongThread)
                    );
                    assert_eq!(engine.close(tab), Err(EngineError::WrongThread));
                    assert_eq!(engine.close_window(window), Err(EngineError::WrongThread));
                    assert_eq!(
                        engine.open_tab(
                            window,
                            OpenTab {
                                url: "https://c.test/".into(),
                                profile,
                                foreground: false,
                                container: None,
                            }
                        ),
                        Err(EngineError::WrongThread)
                    );
                    assert_eq!(
                        block_on(engine.call_service("ac_tasks_list", "", "{}")),
                        Err(EngineError::WrongThread)
                    );
                    assert_eq!(
                        block_on(engine.evaluate_js(tab, "1")),
                        Err(EngineError::WrongThread)
                    );
                })
                .join()
                .unwrap();
        });
        assert_eq!(host.calls.lock().len(), before);
        assert!(engine.tab_info(tab).is_ok());
        assert!(engine.window_info(window).is_ok());
    }

    #[test]
    fn services_validate_before_the_transport() {
        let (engine, host, _, _) = desktop();
        assert_eq!(
            block_on(engine.call_service("ac_bookmarks_tree", "Work", "{}")),
            Ok(json!({ "ok": true }))
        );
        assert!(block_on(engine.call_service("../ac", "Work", "{}")).is_err());
        assert!(block_on(engine.call_service("ac_engine_set_event_sink", "Work", "{}")).is_err());
        assert!(block_on(engine.call_service("ac_x", "Work", "nope")).is_err());
        assert_eq!(host.services.lock().len(), 1);
        assert!(matches!(
            engine.create_window(Rect::default()),
            Err(EngineError::Unsupported(_))
        ));
        assert!(engine.attach_window(NativeWindowHandle::NULL).is_err());
        assert_eq!(
            engine
                .attach_window(NativeWindowHandle(0x5000 as *mut c_void))
                .unwrap()
                .get(),
            2
        );
    }

    #[test]
    fn the_content_blockers_page_opens_in_a_hidden_window_on_a_v1_windows_engine() {
        let (engine, host, app_window, profile) = desktop();
        *host.makes_hidden.lock() = true;
        let hidden = engine
            .create_window(Rect::new(0.0, 0.0, 400.0, 300.0))
            .expect("the content blocker gets a hidden window to host uBlock Origin's page");
        assert_eq!(*host.made_hidden.lock(), vec![0x9000]);
        assert!(!engine.window_info(hidden).unwrap().visible);
        assert!(engine.window_info(app_window).unwrap().visible);
        let before = host.calls.lock().len();
        assert_eq!(
            engine.window_command(hidden, WindowCommand::SetInternal { on: true }),
            Ok(()),
            "a v1 engine has no window.op, and the hidden window is internal already"
        );
        assert_eq!(host.calls.lock().len(), before, "nothing went to the host");
        let page = engine
            .open_tab(
                hidden,
                OpenTab {
                    url: "chrome-extension://blockjmkbacgjkknlgpkjjiijinjdanf/blank.html".into(),
                    profile,
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "tab.create");
        assert_eq!(native, 0x9000, "the page's host window is the hidden one");
        assert_eq!(
            args["url"],
            json!("chrome-extension://blockjmkbacgjkknlgpkjjiijinjdanf/blank.html")
        );
        assert!(
            !host
                .calls
                .lock()
                .iter()
                .any(|(verb, _, _)| verb == "tab.show"),
            "the hidden page is never shown"
        );
        assert_eq!(engine.tabs_for_profile(hidden, profile), Ok(vec![page]));
        assert_eq!(
            block_on(engine.evaluate_js(page, "1")),
            Ok(Some(json!({ "n": 2 })))
        );
        let (verb, _, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!((verb.as_str(), native), ("tab.call", 0x9000));
        let events = engine.subscribe();
        engine.window_command(hidden, WindowCommand::Close).unwrap();
        assert_eq!(*host.unmade_hidden.lock(), vec![0x9000]);
        assert!(
            events
                .drain()
                .contains(&EngineEvent::WindowClosed { window: hidden })
        );
        assert!(engine.window_info(hidden).is_err());
        engine
            .window_command(app_window, WindowCommand::Close)
            .unwrap();
        assert_eq!(
            *host.unmade_hidden.lock(),
            vec![0x9000],
            "closing an app window never destroys its native window"
        );
    }

    fn with_hidden_page() -> (
        DesktopEngine<FakeTransport>,
        Arc<FakeHost>,
        EngineWindowId,
        String,
    ) {
        let (engine, host, _, profile) = desktop();
        *host.makes_hidden.lock() = true;
        engine
            .attach_app_window(NativeWindowHandle(0x6000 as *mut c_void), None)
            .unwrap();
        let hidden = engine
            .create_window(Rect::new(0.0, 0.0, 400.0, 300.0))
            .unwrap();
        let page = open(&engine, hidden, profile, true);
        let key = key_of(&engine, page);
        host.calls.lock().clear();
        (engine, host, hidden, key)
    }

    fn closed_before_destroying(host: &FakeHost, key: &str) {
        assert_closed_before_destroying(&host.trace.lock(), key);
    }

    fn assert_closed_before_destroying(trace: &[String], key: &str) {
        let closed = trace
            .iter()
            .position(|event| *event == format!("tab.close {key} in 0x9000"));
        let destroyed = trace.iter().position(|event| event == "destroy 0x9000");
        match (closed, destroyed) {
            (Some(closed), Some(destroyed)) => assert!(
                closed < destroyed,
                "the hidden page closes before its window is destroyed: {trace:?}"
            ),
            _ => panic!("the page closed and its window was destroyed: {trace:?}"),
        }
    }

    #[test]
    fn a_hidden_window_that_refuses_every_close_stays_recorded_after_the_final_teardown() {
        let (engine, host, _, _) = with_hidden_page();
        *host.keeps_hidden.lock() = true;
        *host.refuses_close_later.lock() = true;
        let shared = engine.shared.clone();
        drop(engine);
        assert!(host.unmade_hidden.lock().is_empty());
        assert_eq!(*host.closed_later.lock(), vec![0x9000]);
        assert_eq!(
            shared.state.lock().undestroyed,
            vec![0x9000],
            "a window nothing could close is never forgotten quietly"
        );
    }

    #[test]
    #[should_panic(expected = "closes before its window is destroyed")]
    fn the_teardown_order_check_refuses_a_window_destroyed_before_its_page() {
        assert_closed_before_destroying(
            &["destroy 0x9000".into(), "tab.close page in 0x9000".into()],
            "page",
        );
    }

    #[test]
    fn a_hidden_window_that_wont_be_destroyed_at_final_teardown_is_asked_to_close_itself() {
        let (engine, host, _, key) = with_hidden_page();
        *host.keeps_hidden.lock() = true;
        engine.stop();
        assert!(
            host.closed_later.lock().is_empty(),
            "stop() keeps it for Drop to retry"
        );
        assert_eq!(engine.shared.state.lock().undestroyed, vec![0x9000]);
        let shared = engine.shared.clone();
        drop(engine);
        assert!(
            host.trace
                .lock()
                .iter()
                .any(|event| *event == format!("tab.close {key} in 0x9000"))
        );
        assert!(host.unmade_hidden.lock().is_empty());
        assert_eq!(
            *host.closed_later.lock(),
            vec![0x9000],
            "the final teardown hands the window a close it runs on its own thread"
        );
        assert!(shared.state.lock().undestroyed.is_empty());
    }

    #[test]
    fn stopping_the_engine_destroys_its_hidden_windows_and_never_an_app_window() {
        let (engine, host, _, key) = with_hidden_page();
        engine.stop();
        closed_before_destroying(&host, &key);
        assert_eq!(*host.unmade_hidden.lock(), vec![0x9000]);
        assert_eq!(*host.detached.lock(), vec![0x6000]);
        drop(engine);
        assert_eq!(
            *host.unmade_hidden.lock(),
            vec![0x9000],
            "dropping a stopped engine destroys nothing twice"
        );
        assert_eq!(*host.detached.lock(), vec![0x6000]);
    }

    #[test]
    fn dropping_the_engine_destroys_its_hidden_windows_and_never_an_app_window() {
        let (engine, host, _, key) = with_hidden_page();
        drop(engine);
        closed_before_destroying(&host, &key);
        assert_eq!(*host.unmade_hidden.lock(), vec![0x9000]);
        assert_eq!(*host.detached.lock(), vec![0x6000]);
    }

    #[test]
    fn a_hidden_window_windows_refuse_to_destroy_is_reported_and_retried_at_teardown() {
        let (engine, host, hidden, _) = with_hidden_page();
        *host.keeps_hidden.lock() = true;
        assert!(matches!(
            engine.window_command(hidden, WindowCommand::Close),
            Err(EngineError::Failed(_))
        ));
        assert!(engine.window_info(hidden).is_err());
        assert!(host.unmade_hidden.lock().is_empty());
        *host.keeps_hidden.lock() = false;
        engine.stop();
        assert_eq!(*host.unmade_hidden.lock(), vec![0x9000]);
    }

    #[test]
    fn a_hidden_window_on_a_v1_engine_keeps_its_internal_flag_without_the_host() {
        let (engine, host, hidden, _) = with_hidden_page();
        assert!(!engine.window_info(hidden).unwrap().internal);
        for on in [true, false, true] {
            engine
                .window_command(hidden, WindowCommand::SetInternal { on })
                .unwrap();
            assert_eq!(engine.window_info(hidden).unwrap().internal, on);
        }
        assert!(host.calls.lock().is_empty(), "a v1 host has no window.op");
    }

    #[test]
    fn a_v2_engine_hears_set_internal_and_a_refusal_keeps_the_last_value() {
        let (engine, host, hidden, _) = with_hidden_page();
        *host.v2.lock() = true;
        for on in [true, false] {
            engine
                .window_command(hidden, WindowCommand::SetInternal { on })
                .unwrap();
            let (verb, _, native) = host.calls.lock().last().cloned().unwrap();
            assert_eq!((verb.as_str(), native), ("window.op", 0x9000));
            assert_eq!(engine.window_info(hidden).unwrap().internal, on);
        }
        host.refuse.lock().push("window.op".into());
        assert!(
            engine
                .window_command(hidden, WindowCommand::SetInternal { on: true })
                .is_err()
        );
        assert!(!engine.window_info(hidden).unwrap().internal);
    }

    #[test]
    fn an_app_window_on_a_v1_engine_still_refuses_set_internal() {
        let (engine, host, app_window, _) = desktop();
        assert!(matches!(
            engine.window_command(app_window, WindowCommand::SetInternal { on: true }),
            Err(EngineError::Unsupported(_))
        ));
        assert!(!engine.window_info(app_window).unwrap().internal);
        assert!(host.calls.lock().is_empty());
    }

    #[test]
    fn a_hidden_window_on_a_v1_engine_keeps_its_automation_flag_without_the_host() {
        let (engine, host, hidden, _) = with_hidden_page();
        assert!(!engine.window_info(hidden).unwrap().automation);
        for on in [true, false, true] {
            engine
                .window_command(hidden, WindowCommand::SetAutomation { on })
                .unwrap();
            assert_eq!(engine.window_info(hidden).unwrap().automation, on);
        }
        assert!(host.calls.lock().is_empty(), "a v1 host has no window.op");
    }

    #[test]
    fn a_v2_engine_hears_set_automation_and_a_refusal_keeps_the_last_value() {
        let (engine, host, hidden, _) = with_hidden_page();
        *host.v2.lock() = true;
        for on in [true, false] {
            engine
                .window_command(hidden, WindowCommand::SetAutomation { on })
                .unwrap();
            let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
            assert_eq!((verb.as_str(), native), ("window.op", 0x9000));
            assert_eq!(args, json!({ "op": "setAutomation", "on": on }));
            assert_eq!(engine.window_info(hidden).unwrap().automation, on);
        }
        host.refuse.lock().push("window.op".into());
        assert!(
            engine
                .window_command(hidden, WindowCommand::SetAutomation { on: true })
                .is_err()
        );
        assert!(!engine.window_info(hidden).unwrap().automation);
    }

    #[test]
    fn an_app_window_on_a_v1_engine_still_refuses_set_automation() {
        let (engine, host, app_window, _) = desktop();
        assert!(matches!(
            engine.window_command(app_window, WindowCommand::SetAutomation { on: true }),
            Err(EngineError::Unsupported(_))
        ));
        assert!(!engine.window_info(app_window).unwrap().automation);
        assert!(host.calls.lock().is_empty());
    }

    #[test]
    fn a_hidden_window_needs_a_usable_frame() {
        let (engine, host, _, _) = desktop();
        *host.makes_hidden.lock() = true;
        assert!(matches!(
            engine.create_window(Rect::new(0.0, 0.0, f64::NAN, 300.0)),
            Err(EngineError::BadArgument(_))
        ));
        assert!(host.made_hidden.lock().is_empty());
    }

    fn script(host: &FakeHost, verb: &str, method: &str, reply: Value) {
        host.replies
            .lock()
            .insert(format!("{verb}:{method}"), reply);
    }

    #[test]
    fn opens_answered_without_a_tab_id_are_released_and_never_go_live() {
        for reply in [
            json!({}),
            json!({ "tab": null }),
            json!({ "tab": "7" }),
            json!({ "tab": 1u64 << 40 }),
        ] {
            let (engine, host, window, profile) = desktop();
            script(&host, "tab.create", "", reply.clone());
            let events = engine.subscribe();
            let tab = open(&engine, window, profile, true);
            assert_eq!(
                engine.tab_info(tab),
                Err(EngineError::UnknownTab(tab)),
                "{reply} doesn't open a tab"
            );
            assert!(
                !events
                    .drain()
                    .iter()
                    .any(|e| matches!(e, EngineEvent::TabInserted { .. })),
                "{reply} inserts nothing"
            );
            assert_eq!(host.calls.lock().last().unwrap().0, "tab.close");
        }
    }

    #[test]
    fn adopted_offers_answered_without_a_tab_id_let_go_of_the_offer() {
        let (engine, host, window, _) = desktop();
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:20", "url": "x", "profile": "" }),
        );
        script(&host, "tab.create", "", json!({ "tab": null }));
        let tab = engine.adopt_offer(window, "offered:20").unwrap();
        assert_eq!(engine.tab_info(tab), Err(EngineError::UnknownTab(tab)));
        let calls = host.calls.lock().clone();
        assert_eq!(calls[calls.len() - 1].0, "tab.discard");
        assert_eq!(calls[calls.len() - 1].1, json!({ "adopt": "offered:20" }));
    }

    #[test]
    fn moves_answered_without_a_tab_id_leave_the_tab_where_it_was() {
        let (engine, host, window, profile) = desktop();
        let other = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        let tab = open(&engine, window, profile, true);
        let events = engine.subscribe();
        for reply in [json!({}), json!({ "tab": null })] {
            host.replies_once
                .lock()
                .push(("tab.create:".into(), reply.clone()));
            assert!(
                matches!(engine.adopt_tab(other, tab), Err(EngineError::BadReply(_))),
                "{reply} is not a move"
            );
            assert_eq!(engine.tabs_for_profile(window, profile).unwrap(), vec![tab]);
            assert!(engine.tabs_for_profile(other, profile).unwrap().is_empty());
            assert!(events.drain().is_empty(), "{reply} changes nothing");
            let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
            assert_eq!(
                (verb.as_str(), native),
                ("tab.create", 0x5000),
                "the host is asked to put the tab back where the app still has it"
            );
            assert_eq!(args, json!({ "key": key_of(&engine, tab) }));
        }
    }

    #[test]
    fn a_show_the_host_did_not_acknowledge_is_not_noted() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let events = engine.subscribe();
        script(&host, "tab.show", "", json!({}));
        assert!(matches!(
            engine.show_tab(tab, Some(Rect::new(0.0, 0.0, 10.0, 10.0))),
            Err(EngineError::BadReply(_))
        ));
        assert!(
            events.drain().is_empty(),
            "an unacknowledged show activates nothing"
        );
    }

    #[test]
    fn evaluate_reads_its_json_text_once_in_both_reply_forms() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let cases = [
            (json!({ "result": "42" }), Ok(Some(json!(42)))),
            (
                json!({ "result": "\"{\\\"n\\\":2}\"" }),
                Ok(Some(json!("{\"n\":2}"))),
            ),
            (json!({ "result": null }), Ok(None)),
            (json!({ "json": "[1,2]" }), Ok(Some(json!([1, 2])))),
            (json!({ "json": null }), Ok(None)),
        ];
        for (reply, expected) in cases {
            script(&host, "tab.call", "evaluate", reply.clone());
            assert_eq!(block_on(engine.evaluate_js(tab, "x")), expected, "{reply}");
        }
        for reply in [
            json!({}),
            json!({ "result": 42 }),
            json!({ "result": "not json" }),
            json!({ "json": true }),
        ] {
            script(&host, "tab.call", "evaluate", reply.clone());
            assert!(
                matches!(
                    block_on(engine.evaluate_js(tab, "x")),
                    Err(EngineError::BadReply(_))
                ),
                "{reply} is refused"
            );
        }
    }

    #[test]
    fn tab_info_keeps_the_icon_devtools_and_full_screen_the_host_last_reported() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let report = |name: &str, data: Value| {
            send(
                &host,
                "tab",
                json!({ "key": key, "name": name, "data": data }),
            );
        };
        let devtools = |open: bool| {
            send(
                &host,
                "bridge",
                json!({ "event": "devToolsChanged", "key": key, "open": open }),
            );
        };
        let shown = || {
            let info = engine.tab_info(tab).unwrap();
            (info.favicon_url, info.has_dev_tools, info.fullscreen)
        };
        assert_eq!(shown(), (None, false, Some(false)));
        let icon = "https://a.example/icon.svg".to_owned();
        let page = |site: &str, count: u32| {
            json!({ "url": format!("https://{site}/"), "committedUrl": format!("https://{site}/"),
                    "committedOrigin": format!("https://{site}"), "documentCount": count })
        };
        report("navigation", page("a.example", 1));
        report("favicon", json!({ "url": icon }));
        report("fullscreen", json!({ "fullscreen": true }));
        devtools(true);
        assert_eq!(shown(), (Some(icon.clone()), true, Some(true)));
        report("navigation", page("a.example", 2));
        assert_eq!(shown().0, Some(icon), "a page of the same site keeps it");
        report("fullscreen", json!({ "fullscreen": false }));
        devtools(false);
        report("navigation", page("b.example", 3));
        assert_eq!(shown(), (None, false, Some(false)));
    }

    #[test]
    fn bridge_events_naming_a_tab_with_another_window_or_profile_are_dropped() {
        let (engine, host, window, profile) = desktop();
        let other = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        let work = block_on(engine.load_profile("Work")).unwrap();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let events = engine.subscribe();
        let before = engine.rejected_host_input();
        for mismatched in [
            json!({ "event": "devToolsChanged", "key": key, "windowHandle": "24576", "open": true }),
            json!({ "event": "passwordPrompt", "key": key, "windowHandle": "24576", "prompt": {} }),
            json!({ "event": "autofillPrompt", "key": key, "windowHandle": "24576", "prompt": {} }),
            json!({ "event": "extensionInstallPrompt", "key": key, "profile": "Work", "prompt": {} }),
        ] {
            send(&host, "bridge", mismatched.clone());
            assert!(events.drain().is_empty(), "{mismatched} is dropped");
        }
        assert_eq!(engine.rejected_host_input() - before, 4);
        send(
            &host,
            "bridge",
            json!({ "event": "devToolsChanged", "key": key, "windowHandle": "20480", "open": true }),
        );
        send(
            &host,
            "bridge",
            json!({ "event": "extensionInstallPrompt", "key": key, "profile": "", "prompt": {} }),
        );
        let drained = events.drain();
        assert_eq!(
            drained[0],
            EngineEvent::DevToolsChanged {
                window,
                tab,
                open: true
            }
        );
        assert!(matches!(
            &drained[1],
            EngineEvent::ExtensionInstallPrompt { profile: Some(p), tab: Some(t), .. } if *p == profile && *t == tab
        ));
        let _ = (other, work);
    }

    #[test]
    fn offers_in_an_unloaded_profile_or_from_another_profiles_opener_are_dropped() {
        let (engine, host, window, profile) = desktop();
        let opener = open(&engine, window, profile, true);
        block_on(engine.load_profile("Work")).unwrap();
        let events = engine.subscribe();
        let profiles = engine.shared.state.lock().profiles.len();
        for offer in [
            json!({ "adopt": "offered:29", "url": "x", "profile": 0 }),
            json!({ "adopt": "offered:30", "url": "x", "profile": "Ghost" }),
            json!({ "adopt": "offered:31", "url": "x", "profile": "Work", "opener": key_of(&engine, opener) }),
        ] {
            send(&host, "tab.opened", offer.clone());
            assert!(events.drain().is_empty(), "{offer} is dropped");
        }
        assert_eq!(engine.rejected_host_input(), 3);
        assert_eq!(engine.shared.state.lock().profiles.len(), profiles);
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:32", "url": "x", "profile": "Work" }),
        );
        assert!(matches!(
            events.drain().as_slice(),
            [EngineEvent::TabOffered { offer }] if offer.profile == "Work"
        ));
    }

    #[test]
    fn linux_reads_clipboard_text_through_the_engine() {
        let (engine, host, _, _) = desktop();
        let before = host.calls.lock().len();
        assert!(matches!(
            engine.read_clipboard_text().block(),
            Err(EngineError::Unsupported(_))
        ));
        assert_eq!(host.calls.lock().len(), before);
        *host.linux.lock() = true;
        script(
            &host,
            "engine.op",
            "",
            json!({ "text": "https://ardia.dev/" }),
        );
        assert_eq!(
            engine.read_clipboard_text().block().unwrap(),
            "https://ardia.dev/"
        );
        let (verb, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "engine.op");
        assert_eq!(args, json!({ "op": "readClipboardText" }));
        script(&host, "engine.op", "", json!({}));
        assert!(matches!(
            engine.read_clipboard_text().block(),
            Err(EngineError::BadReply(_))
        ));
    }

    #[test]
    fn a_download_confirmation_is_answered_once_and_never_after_its_window_closes() {
        let (engine, host, window, _) = desktop();
        let second = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        let events = engine.subscribe();
        let confirm = |handle: &str, request: u64| {
            send(
                &host,
                "bridge",
                json!({ "event": "confirmCloseWithDownloads", "windowHandle": handle, "count": 1, "request": request.to_string() }),
            );
        };
        confirm("20480", 1 << 40);
        confirm("24576", 7);
        assert_eq!(
            events.drain(),
            vec![
                EngineEvent::ConfirmCloseWithDownloads {
                    window,
                    count: 1,
                    request: 1 << 40
                },
                EngineEvent::ConfirmCloseWithDownloads {
                    window: second,
                    count: 1,
                    request: 7
                },
            ]
        );
        engine.resolve_close_with_downloads(1 << 40, true).unwrap();
        let (verb, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "engine.op");
        assert_eq!(
            args,
            json!({ "op": "resolveCloseWithDownloads", "request": "1099511627776", "closeAnyway": true })
        );
        engine.window_command(second, WindowCommand::Close).unwrap();
        let calls = host.calls.lock().len();
        engine.resolve_close_with_downloads(1 << 40, false).unwrap();
        engine.resolve_close_with_downloads(7, true).unwrap();
        assert_eq!(
            host.calls.lock().len(),
            calls,
            "neither an answered confirmation nor one for a closed window is answered"
        );
        assert_eq!(engine.rejected_host_input(), 2);
    }

    #[test]
    fn answers_the_host_refuses_leave_their_prompt_open() {
        let (engine, host, _, _) = desktop();
        send(
            &host,
            "bridge",
            json!({ "event": "menuCommand", "command": "terminateRequested", "arg": "3" }),
        );
        send(
            &host,
            "bridge",
            json!({ "event": "confirmCloseWithDownloads", "windowHandle": "20480", "count": 1, "request": "5" }),
        );
        for refusal in [
            json!({ "error": "busy" }),
            json!({}),
            json!({ "ok": true, "current": "false", "pending": "no" }),
        ] {
            script(&host, "engine.op", "", refusal.clone());
            assert!(
                engine.answer_terminate_attempt(true, Some("3")).is_err(),
                "{refusal}"
            );
            assert!(
                engine.resolve_close_with_downloads(5, true).is_err(),
                "{refusal}"
            );
            assert_eq!(
                engine.open_prompts().len(),
                2,
                "{refusal} keeps both prompts open"
            );
        }
        host.replies.lock().clear();
        engine.answer_terminate_attempt(true, Some("3")).unwrap();
        engine.resolve_close_with_downloads(5, true).unwrap();
        assert!(engine.open_prompts().is_empty());
    }

    #[test]
    fn a_quit_the_host_fails_to_take_ends_as_a_cancelled_quit() {
        let (engine, host, _, _) = desktop();
        let events = engine.subscribe();
        engine.quit().unwrap();
        assert!(!events.drain().contains(&EngineEvent::QuitCancelled));
        assert_eq!(engine.events().quit_cancellations(), 0);
        host.refuse.lock().push("app.quit".into());
        engine.quit().unwrap();
        assert!(events.drain().contains(&EngineEvent::QuitCancelled));
        assert_eq!(engine.events().quit_cancellations(), 1);
    }

    #[test]
    fn a_reply_never_settles_a_newer_quit_the_host_asked_meanwhile() {
        let (engine, host, _, _) = desktop();
        send(
            &host,
            "bridge",
            json!({ "event": "menuCommand", "command": "terminateRequested", "arg": "3" }),
        );
        *host.during.lock() = Some((
            "engine.op".into(),
            json!({ "event": "menuCommand", "command": "terminateRequested", "arg": "4" }),
        ));
        engine.answer_terminate_attempt(false, Some("3")).unwrap();
        assert_eq!(
            engine.events().open_quit_attempt(),
            Some(Some("4".into())),
            "the quit asked during the reply stays open"
        );
        script(
            &host,
            "engine.op",
            "",
            json!({ "ok": true, "current": false }),
        );
        let rejected = engine.rejected_host_input();
        assert!(engine.answer_terminate_attempt(true, Some("4")).is_err());
        assert_eq!(
            engine.rejected_host_input(),
            rejected + 1,
            "an answer the engine said was stale is counted"
        );
        assert_eq!(
            engine.events().open_quit_attempt(),
            Some(Some("4".into())),
            "an answer the engine didn't take keeps the quit open"
        );
    }

    #[test]
    fn only_a_frame_the_host_accepted_is_reused() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = open(&engine, window, profile, true);
        engine
            .show_tab(tab, Some(Rect::new(1.0, 2.0, 3.0, 4.0)))
            .unwrap();
        let opened = host.deferred.lock().pop().unwrap();
        *host.defer.lock() = false;
        *host.defer_show.lock() = true;
        opened(Ok(json!({ "tab": 6 })));
        *host.defer_show.lock() = false;
        host.refuse.lock().push("tab.show".into());
        assert!(
            engine
                .show_tab(tab, Some(Rect::new(7.0, 7.0, 7.0, 7.0)))
                .is_err()
        );
        let deferred = host.shows.lock().remove(0);
        deferred(Err(EngineError::Service {
            service: "tab.show".into(),
            message: "no page window for the tab".into(),
        }));
        host.refuse.lock().clear();
        assert!(
            matches!(
                engine.activate_tab(window, tab),
                Err(EngineError::BadArgument(_))
            ),
            "two refused shows leave nothing to reuse"
        );
        let accepted = open(&engine, window, profile, true);
        *host.defer.lock() = true;
        let later = open(&engine, window, profile, true);
        let frame = Rect::new(2.0, 2.0, 2.0, 2.0);
        engine.show_tab(later, Some(frame)).unwrap();
        let landed = host.deferred.lock().pop().unwrap();
        *host.defer.lock() = false;
        landed(Ok(json!({ "tab": 8 })));
        engine
            .show_tab(accepted, Some(Rect::new(9.0, 9.0, 9.0, 9.0)))
            .unwrap();
        engine.activate_tab(window, later).unwrap();
        let (_, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(
            args,
            show_args(&key_of(&engine, later), Some(frame)),
            "an accepted deferred frame is reused"
        );
    }

    #[test]
    fn a_refused_deferred_show_forgets_its_frame_even_after_the_tab_hid() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = open(&engine, window, profile, true);
        engine
            .show_tab(tab, Some(Rect::new(1.0, 2.0, 3.0, 4.0)))
            .unwrap();
        let opened = host.deferred.lock().pop().unwrap();
        *host.defer.lock() = false;
        *host.defer_show.lock() = true;
        opened(Ok(json!({ "tab": 6 })));
        *host.defer_show.lock() = false;
        engine.note_shown(tab, false).unwrap();
        let refused = host.shows.lock().remove(0);
        refused(Err(EngineError::Service {
            service: "tab.show".into(),
            message: "no page window for the tab".into(),
        }));
        assert!(matches!(
            engine.activate_tab(window, tab),
            Err(EngineError::BadArgument(_))
        ));
    }

    #[test]
    fn a_refused_deferred_show_forgets_its_frame_even_after_another_tab_shows() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = open(&engine, window, profile, true);
        engine
            .show_tab(tab, Some(Rect::new(1.0, 2.0, 3.0, 4.0)))
            .unwrap();
        let opened = host.deferred.lock().pop().unwrap();
        *host.defer.lock() = false;
        let other = open(&engine, window, profile, true);
        *host.defer_show.lock() = true;
        opened(Ok(json!({ "tab": 6 })));
        let _ = engine.show_tab(other, Some(Rect::new(5.0, 5.0, 5.0, 5.0)));
        *host.defer_show.lock() = false;
        let refused = host.shows.lock().remove(0);
        refused(Err(EngineError::Service {
            service: "tab.show".into(),
            message: "no page window for the tab".into(),
        }));
        assert!(
            matches!(
                engine.activate_tab(window, tab),
                Err(EngineError::BadArgument(_))
            ),
            "another tab's show doesn't keep the refused frame alive"
        );
    }

    #[test]
    fn a_reply_never_settles_a_newer_unnumbered_quit() {
        let (engine, host, _, _) = desktop();
        let asked = json!({ "event": "menuCommand", "command": "terminateRequested" });
        send(&host, "bridge", asked.clone());
        *host.during.lock() = Some(("engine.op".into(), asked));
        engine.answer_terminate_attempt(false, Some("~1")).unwrap();
        assert_eq!(
            host.calls.lock().last().unwrap().1,
            json!({ "op": "answerTerminate", "quit": false }),
            "an unnumbered quit's token never reaches the engine"
        );
        assert_eq!(
            engine.events().open_quit_attempt(),
            Some(Some("~2".into())),
            "the unnumbered quit asked during the reply stays open"
        );
    }

    #[test]
    fn the_engine_side_remembers_each_tabs_open_prompts() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let prompt = |body: Value, event: &str| {
            send(
                &host,
                "bridge",
                json!({ "event": event, "key": key, "windowHandle": "20480", "prompt": body }),
            );
        };
        prompt(
            json!({ "state": "save", "origin": "https://a.test" }),
            "passwordPrompt",
        );
        prompt(json!({ "id": 4, "title": "Save card?" }), "autofillPrompt");
        assert_eq!(
            engine.password_prompt(tab).unwrap().map(|p| p.origin),
            Some("https://a.test".into())
        );
        assert_eq!(engine.autofill_prompt(tab).unwrap().map(|p| p.id), Some(4));
        prompt(json!({ "id": 9, "closed": true }), "autofillPrompt");
        assert_eq!(
            engine.autofill_prompt(tab).unwrap().map(|p| p.id),
            Some(4),
            "another prompt's close leaves this one open"
        );
        prompt(json!({ "id": 4, "closed": true }), "autofillPrompt");
        prompt(json!({ "state": "" }), "passwordPrompt");
        assert_eq!(engine.autofill_prompt(tab).unwrap(), None);
        assert_eq!(engine.password_prompt(tab).unwrap(), None);
    }

    #[test]
    fn answering_a_prompt_tells_the_host_and_forgets_it() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        for (event, body) in [
            ("passwordPrompt", json!({ "state": "save" })),
            ("autofillPrompt", json!({ "id": 4294967297_i64 })),
        ] {
            send(
                &host,
                "bridge",
                json!({ "event": event, "key": key, "windowHandle": "20480", "prompt": body }),
            );
        }
        engine
            .tab_command(
                tab,
                TabCommand::ResolveAutofillPrompt {
                    prompt_id: 4_294_967_297,
                    action: AutofillPromptAction::Decline,
                },
            )
            .unwrap();
        let (verb, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "tab.op");
        assert_eq!(
            args,
            json!({ "op": "resolveAutofillPrompt", "key": key, "promptId": "4294967297", "action": "decline" })
        );
        engine
            .tab_command(
                tab,
                TabCommand::ResolvePasswordPrompt {
                    action: PasswordPromptAction::Never,
                    username: None,
                },
            )
            .unwrap();
        assert_eq!(
            host.calls.lock().last().unwrap().1["op"],
            json!("resolvePasswordPrompt")
        );
        assert_eq!(engine.autofill_prompt(tab).unwrap(), None);
        assert_eq!(
            engine.password_prompt(tab).unwrap(),
            None,
            "a resync never shows an answered prompt again"
        );
    }

    #[test]
    fn a_closed_adoption_answered_without_a_tab_id_lets_go_of_the_offer() {
        let (engine, host, window, _) = desktop();
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:50", "url": "x", "profile": "" }),
        );
        *host.defer.lock() = true;
        let tab = engine.adopt_offer(window, "offered:50").unwrap();
        engine.close(tab).unwrap();
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": null })));
        let calls = host.calls.lock().clone();
        assert_eq!(calls[calls.len() - 1].0, "tab.discard");
        assert_eq!(calls[calls.len() - 1].1, json!({ "adopt": "offered:50" }));
    }

    #[test]
    fn an_accepted_frame_survives_a_newer_show_the_host_refused() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = open(&engine, window, profile, true);
        let accepted = Rect::new(1.0, 2.0, 3.0, 4.0);
        engine.show_tab(tab, Some(accepted)).unwrap();
        let opened = host.deferred.lock().pop().unwrap();
        *host.defer.lock() = false;
        *host.defer_show.lock() = true;
        opened(Ok(json!({ "tab": 6 })));
        *host.defer_show.lock() = false;
        host.refuse.lock().push("tab.show".into());
        assert!(
            engine
                .show_tab(tab, Some(Rect::new(9.0, 9.0, 9.0, 9.0)))
                .is_err()
        );
        host.refuse.lock().clear();
        let deferred = host.shows.lock().remove(0);
        deferred(Ok(json!({ "ok": true })));
        engine.note_shown(tab, false).unwrap();
        engine.activate_tab(window, tab).unwrap();
        assert_eq!(
            host.calls.lock().last().unwrap().1,
            show_args(&key_of(&engine, tab), Some(accepted)),
            "the frame the host accepted is reused even though a newer show failed"
        );
    }

    #[test]
    fn an_accepted_password_answer_keeps_a_prompt_that_replaced_it() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let prompt = |origin: &str| json!({ "event": "passwordPrompt", "key": key, "windowHandle": "20480", "prompt": { "state": "save", "origin": origin } });
        send(&host, "bridge", prompt("https://a.test"));
        *host.during.lock() = Some(("tab.op".into(), prompt("https://b.test")));
        engine
            .tab_command(
                tab,
                TabCommand::ResolvePasswordPrompt {
                    action: PasswordPromptAction::Save,
                    username: None,
                },
            )
            .unwrap();
        assert_eq!(
            engine.password_prompt(tab).unwrap().map(|p| p.origin),
            Some("https://b.test".into()),
            "the prompt the host showed while answering stays recorded"
        );
    }

    #[test]
    fn an_accepted_password_answer_keeps_an_identical_prompt_that_replaced_it() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let prompt = json!({ "event": "passwordPrompt", "key": key, "windowHandle": "20480", "prompt": { "state": "save", "origin": "https://a.test" } });
        send(&host, "bridge", prompt.clone());
        *host.during.lock() = Some(("tab.op".into(), prompt));
        engine
            .tab_command(
                tab,
                TabCommand::ResolvePasswordPrompt {
                    action: PasswordPromptAction::Save,
                    username: None,
                },
            )
            .unwrap();
        assert_eq!(
            engine.password_prompt(tab).unwrap().map(|p| p.origin),
            Some("https://a.test".into()),
            "a new prompt that looks like the answered one is still a new prompt"
        );
    }

    #[test]
    fn a_password_answer_never_reaches_a_prompt_the_app_has_not_shown() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let prompt = |origin: &str| json!({ "event": "passwordPrompt", "key": key, "windowHandle": "20480", "prompt": { "state": "save", "origin": origin } });
        send(&host, "bridge", prompt("https://a.test"));
        let shown = engine.password_prompt(tab).unwrap().unwrap();
        send(&host, "bridge", prompt("https://b.test"));
        let calls = host.calls.lock().len();
        assert!(
            engine
                .resolve_shown_password_prompt(tab, &shown, PasswordPromptAction::Save, None, None)
                .is_err(),
            "an answer for a prompt the page replaced is refused"
        );
        assert_eq!(host.calls.lock().len(), calls, "nothing reaches the host");
        let replacement = engine.password_prompt(tab).unwrap().unwrap();
        assert_eq!(replacement.origin, "https://b.test");
        engine
            .resolve_shown_password_prompt(
                tab,
                &replacement,
                PasswordPromptAction::Save,
                None,
                None,
            )
            .unwrap();
        assert_eq!(
            host.calls.lock().last().unwrap().1["op"],
            json!("resolvePasswordPrompt")
        );
        assert_eq!(engine.password_prompt(tab).unwrap(), None);
    }

    #[test]
    fn a_password_answer_never_reaches_an_identical_prompt_the_app_has_not_shown() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let prompt = json!({ "event": "passwordPrompt", "key": key, "windowHandle": "20480", "prompt": { "state": "save", "origin": "https://a.test", "username": "me" } });
        send(&host, "bridge", prompt.clone());
        let shown = engine.password_prompt(tab).unwrap().unwrap();
        send(&host, "bridge", prompt);
        let calls = host.calls.lock().len();
        assert!(
            engine
                .resolve_shown_password_prompt(tab, &shown, PasswordPromptAction::Save, None, None)
                .is_err(),
            "a replacement that looks the same is still a prompt the user hasn't seen"
        );
        assert_eq!(host.calls.lock().len(), calls, "nothing reaches the host");
        let replacement = engine.password_prompt(tab).unwrap().unwrap();
        engine
            .resolve_shown_password_prompt(
                tab,
                &replacement,
                PasswordPromptAction::Save,
                None,
                None,
            )
            .unwrap();
        assert_eq!(engine.password_prompt(tab).unwrap(), None);
    }

    #[test]
    fn an_autofill_prompt_without_its_id_is_dropped() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        send(
            &host,
            "bridge",
            json!({ "event": "autofillPrompt", "key": key, "windowHandle": "20480", "prompt": { "id": 4 } }),
        );
        let events = engine.subscribe();
        for prompt in [json!({ "title": "Save card?" }), json!({ "id": null })] {
            send(
                &host,
                "bridge",
                json!({ "event": "autofillPrompt", "key": key, "windowHandle": "20480", "prompt": prompt }),
            );
        }
        assert!(events.drain().is_empty());
        assert_eq!(engine.rejected_host_input(), 2);
        assert_eq!(
            engine.autofill_prompt(tab).unwrap().map(|open| open.id),
            Some(4),
            "an id-less prompt never replaces the open one as prompt 0"
        );
    }

    #[test]
    fn a_refused_prompt_answer_keeps_the_prompt_for_resync() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        send(
            &host,
            "bridge",
            json!({ "event": "autofillPrompt", "key": key, "windowHandle": "20480", "prompt": { "id": 4 } }),
        );
        script(&host, "tab.op", "", json!({ "error": "busy" }));
        assert!(
            engine
                .tab_command(
                    tab,
                    TabCommand::ResolveAutofillPrompt {
                        prompt_id: 4,
                        action: AutofillPromptAction::Accept,
                    },
                )
                .is_err()
        );
        assert_eq!(
            engine.autofill_prompt(tab).unwrap().map(|p| p.id),
            Some(4),
            "the host still has it open, so a resync shows it"
        );
    }

    #[test]
    fn a_numbered_answer_never_resolves_an_unnumbered_quit() {
        let (engine, host, _, _) = desktop();
        send(
            &host,
            "bridge",
            json!({ "event": "menuCommand", "command": "terminateRequested" }),
        );
        let calls = host.calls.lock().len();
        assert!(engine.answer_terminate_attempt(true, Some("7")).is_err());
        assert_eq!(
            host.calls.lock().len(),
            calls,
            "a stale numbered yes isn't sent"
        );
        assert_eq!(engine.rejected_host_input(), 1);
        assert_eq!(engine.events().open_quit_attempt(), Some(Some("~1".into())));
    }

    #[test]
    fn offers_over_the_offer_size_limit_are_dropped() {
        let (engine, host, _, _) = desktop();
        let events = engine.subscribe();
        send(
            &host,
            "tab.opened",
            json!({ "adopt": "offered:40", "url": "x".repeat(MAX_OFFER_EVENT_BYTES), "profile": "" }),
        );
        assert!(events.drain().is_empty());
        assert_eq!(engine.rejected_host_input(), 1);
    }

    #[test]
    fn a_failed_move_leaves_the_next_slot_to_show_the_page_again() {
        let (engine, host, window, profile) = desktop();
        *host.linux.lock() = true;
        *host.v2.lock() = true;
        host.replies
            .lock()
            .insert("tab.op:".into(), json!({ "handle": "4660" }));
        let other = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        let tab = open(&engine, window, profile, true);
        engine
            .set_tab_slot(window, tab, Some(Rect::new(0.0, 0.0, 400.0, 600.0)), &[])
            .unwrap();
        engine.native_view_handle(tab).unwrap();
        host.bad_replies.lock().push("tab.create".into());
        assert!(engine.adopt_tab(other, tab).is_err());
        host.bad_replies.lock().clear();
        let shows = || {
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "tab.show")
                .count()
        };
        let before = shows();
        engine
            .set_tab_slot(window, tab, Some(Rect::new(4.0, 0.0, 396.0, 600.0)), &[])
            .unwrap();
        assert_eq!(
            shows(),
            before + 1,
            "after a move that was put back, the next slot asks the engine to show the page"
        );
    }

    #[test]
    fn a_foreground_offer_during_tab_show_keeps_the_next_slot_from_skipping() {
        let (engine, host, window, profile) = desktop();
        *host.linux.lock() = true;
        *host.v2.lock() = true;
        host.replies
            .lock()
            .insert("tab.op:".into(), json!({ "handle": "4660" }));
        let tab = open(&engine, window, profile, true);
        engine.native_view_handle(tab).unwrap();
        *host.during_topic.lock() = Some((
            "tab.show".into(),
            "tab.opened".into(),
            json!({
                "adopt": "offered:88",
                "url": "https://linked.test/",
                "foreground": true,
                "opener": key_of(&engine, tab),
            }),
        ));
        engine
            .set_tab_slot(window, tab, Some(Rect::new(0.0, 0.0, 400.0, 600.0)), &[])
            .unwrap();
        let shows = || {
            host.calls
                .lock()
                .iter()
                .filter(|(verb, _, _)| verb == "tab.show")
                .count()
        };
        let after_first = shows();
        engine
            .set_tab_slot(window, tab, Some(Rect::new(10.0, 0.0, 390.0, 600.0)), &[])
            .unwrap();
        assert_eq!(
            shows(),
            after_first + 1,
            "an offer that arrived during tab.show must not be overwritten by its acknowledgement"
        );
        let after_recovery = shows();
        engine
            .set_tab_slot(window, tab, Some(Rect::new(20.0, 0.0, 380.0, 600.0)), &[])
            .unwrap();
        assert_eq!(
            shows(),
            after_recovery,
            "once a clean tab.show completes, frame-only moves skip again"
        );
        send(
            &host,
            "tab.opened",
            json!({
                "adopt": "offered:89",
                "url": "https://parent-only.test/",
                "foreground": true,
                "parent": "20480",
            }),
        );
        engine
            .set_tab_slot(window, tab, Some(Rect::new(24.0, 0.0, 376.0, 600.0)), &[])
            .unwrap();
        assert_eq!(
            shows(),
            after_recovery + 1,
            "a foreground offer matched by parent window also ends the frame-only skip"
        );
    }

    #[test]
    fn a_move_whose_reply_does_not_decode_is_put_back() {
        let (engine, host, window, profile) = desktop();
        let other = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        let tab = open(&engine, window, profile, true);
        host.bad_replies.lock().push("tab.create".into());
        assert!(matches!(
            engine.adopt_tab(other, tab),
            Err(EngineError::BadReply(_))
        ));
        host.bad_replies.lock().clear();
        let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!((verb.as_str(), native), ("tab.create", 0x5000));
        assert_eq!(args, json!({ "key": key_of(&engine, tab) }));
        assert_eq!(engine.tabs_for_profile(window, profile).unwrap(), vec![tab]);
        assert_eq!(engine.rejected_host_input(), 0);
        host.bad_replies
            .lock()
            .extend(["tab.create".to_owned(), "tab.create".to_owned()]);
        assert!(
            matches!(engine.adopt_tab(other, tab), Err(EngineError::Failed(_))),
            "a refused rollback is reported, not passed off as a plain bad reply"
        );
        assert_eq!(engine.rejected_host_input(), 1);
        assert_eq!(engine.tabs_for_profile(window, profile).unwrap(), vec![tab]);
        engine
            .show_tab(tab, Some(Rect::new(0.0, 0.0, 10.0, 10.0)))
            .unwrap();
        let (verb, _, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(
            (verb.as_str(), native),
            ("tab.show", 0x5000),
            "the next show places the page in the window the app has it in"
        );
    }

    #[test]
    fn a_shown_tab_put_back_after_a_failed_move_is_shown_again() {
        let (engine, host, window, profile) = desktop();
        let other = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        let tab = open(&engine, window, profile, true);
        let frame = Rect::new(1.0, 2.0, 30.0, 40.0);
        engine.show_tab(tab, Some(frame)).unwrap();
        host.bad_replies.lock().push("tab.create".into());
        assert!(engine.adopt_tab(other, tab).is_err());
        let (verb, args, native) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(
            (verb.as_str(), native, args),
            (
                "tab.show",
                0x5000,
                show_args(&key_of(&engine, tab), Some(frame))
            ),
            "the page the move hid is shown again where it was"
        );
        let events = engine.subscribe();
        host.bad_replies.lock().push("tab.create".into());
        host.refuse.lock().push("tab.show".into());
        assert!(engine.adopt_tab(other, tab).is_err());
        host.refuse.lock().clear();
        engine.show_tab(tab, Some(frame)).unwrap();
        assert!(
            events
                .drain()
                .contains(&EngineEvent::TabActivated { window, tab }),
            "a tab that couldn't be shown again isn't left marked as shown"
        );
    }

    #[test]
    fn events_for_the_destination_during_a_move_arrive() {
        let (engine, host, window, profile) = desktop();
        let other = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        let tab = open(&engine, window, profile, true);
        let events = engine.subscribe();
        *host.during.lock() = Some((
            "tab.create".into(),
            json!({ "event": "devToolsChanged", "key": key_of(&engine, tab), "windowHandle": "24576", "open": true }),
        ));
        engine.adopt_tab(other, tab).unwrap();
        assert_eq!(
            events.drain()[0],
            EngineEvent::DevToolsChanged {
                window: other,
                tab,
                open: true
            }
        );
        assert_eq!(engine.rejected_host_input(), 0);
        send(
            &host,
            "bridge",
            json!({ "event": "devToolsChanged", "key": key_of(&engine, tab), "windowHandle": "20480", "open": true }),
        );
        assert!(
            events.drain().is_empty(),
            "after the move the old window no longer owns it"
        );
    }

    #[test]
    fn a_refused_deferred_show_forgets_its_frame() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = open(&engine, window, profile, true);
        engine
            .show_tab(tab, Some(Rect::new(1.0, 2.0, 3.0, 4.0)))
            .unwrap();
        host.refuse.lock().push("tab.show".into());
        let done = host.deferred.lock().pop().unwrap();
        done(Ok(json!({ "tab": 6 })));
        host.refuse.lock().clear();
        assert!(
            matches!(
                engine.activate_tab(window, tab),
                Err(EngineError::BadArgument(_))
            ),
            "a frame the host refused isn't reused"
        );
    }

    #[test]
    fn menu_commands_with_a_malformed_arg_are_dropped() {
        let (engine, host, _, _) = desktop();
        let events = engine.subscribe();
        send(
            &host,
            "bridge",
            json!({ "event": "menuCommand", "command": "terminateRequested", "arg": "9" }),
        );
        events.drain();
        for arg in [
            json!(9),
            json!(""),
            json!("nine"),
            json!("009"),
            json!({ "attempt": "9" }),
        ] {
            send(
                &host,
                "bridge",
                json!({ "event": "menuCommand", "command": "terminateUnanswered", "arg": arg }),
            );
            assert!(events.drain().is_empty(), "{arg} is dropped");
        }
        assert_eq!(
            engine.open_prompts().len(),
            1,
            "a malformed notice never ends the open quit"
        );
        assert_eq!(engine.rejected_host_input(), 5);
        send(
            &host,
            "bridge",
            json!({ "event": "menuCommand", "command": "newTab", "arg": "anything" }),
        );
        assert_eq!(events.drain().len(), 1);
    }

    #[test]
    fn prompts_over_the_prompt_size_limit_are_dropped() {
        let (engine, host, _, _) = desktop();
        let events = engine.subscribe();
        send(
            &host,
            "bridge",
            json!({ "event": "permissionRequest", "request": { "id": "p", "note": "x".repeat(MAX_PROMPT_EVENT_BYTES) } }),
        );
        assert!(events.drain().is_empty());
        assert!(engine.open_prompts().is_empty());
        assert_eq!(engine.rejected_host_input(), 1);
    }

    #[test]
    fn a_rejected_show_keeps_the_last_acknowledged_frame() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let placed = Rect::new(1.0, 2.0, 300.0, 200.0);
        engine.show_tab(tab, Some(placed)).unwrap();
        script(&host, "tab.show", "", json!({}));
        assert!(
            engine
                .show_tab(tab, Some(Rect::new(9.0, 9.0, 50.0, 50.0)))
                .is_err()
        );
        host.replies.lock().clear();
        engine.note_shown(tab, false).unwrap();
        engine.activate_tab(window, tab).unwrap();
        let (_, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(
            args,
            show_args(&key_of(&engine, tab), Some(placed)),
            "activating reuses the frame the host accepted"
        );
    }

    #[test]
    fn events_over_the_wire_limit_are_rejected_without_being_parsed() {
        let (engine, host, _, _) = desktop();
        let events = engine.subscribe();
        let sink = host.sink.lock().clone().unwrap();
        sink("bridge", HostPayload::TooLarge);
        let huge = format!(
            "{{\"event\":\"menuCommand\",\"command\":\"{}\"}}",
            "x".repeat(MAX_HOST_EVENT_BYTES)
        );
        engine.deliver("bridge", &huge);
        assert!(events.drain().is_empty());
        assert_eq!(engine.rejected_host_input(), 2);
        let mut bounded = vec![b'y'; 16];
        bounded.push(0);
        assert_eq!(length_within(bounded.as_ptr().cast(), 16), Some(16));
        assert_eq!(length_within(bounded.as_ptr().cast(), 15), None);
    }

    #[test]
    fn oversized_prompts_and_offers_from_the_engine_are_dropped() {
        let prompt = format!(
            "{{\"request\":{{\"note\":\"{}\"}},\"event\":\"permissionRequest\"}}",
            "x".repeat(MAX_PROMPT_EVENT_BYTES)
        );
        let _attached = ATTACHING.lock();
        let good = table(
            ARDIA_ENGINE_API_VERSION,
            std::mem::size_of::<ArdiaEngineApi>() as u32,
            Some(table_host),
        );
        let transport = unsafe { ApiTransport::new(good, EngineBackend::Linux) }.unwrap();
        let engine = DesktopEngine::new(transport).unwrap();
        let events = engine.subscribe();
        table_emit("bridge", &prompt, None);
        table_emit(
            "tab.opened",
            &format!("{{\"adopt\":\"{}\"}}", "x".repeat(MAX_OFFER_EVENT_BYTES)),
            None,
        );
        assert!(events.drain().is_empty());
        assert_eq!(engine.rejected_host_input(), 2);
    }

    #[test]
    fn nested_64_bit_prompt_ids_read_as_numbers_or_decimal_strings() {
        let (engine, host, window, profile) = desktop();
        let tab = open(&engine, window, profile, true);
        let key = key_of(&engine, tab);
        let events = engine.subscribe();
        for id in [json!("4294967297"), json!(4_294_967_297_i64)] {
            send(
                &host,
                "bridge",
                json!({ "event": "autofillPrompt", "key": key, "windowHandle": "20480", "prompt": { "id": id, "title": "Save card?" } }),
            );
            match events.drain().as_slice() {
                [EngineEvent::AutofillPrompt { prompt, .. }] => {
                    assert_eq!(prompt.id, 4_294_967_297, "{id}");
                    assert_eq!(prompt.title, "Save card?");
                }
                other => panic!("{id}: {other:?}"),
            }
        }
        let before = engine.rejected_host_input();
        for malformed in [
            json!({ "id": "4294967297x" }),
            json!({ "id": "" }),
            json!({ "id": 1.5 }),
            json!({ "title": 7 }),
            json!("not a prompt"),
        ] {
            send(
                &host,
                "bridge",
                json!({ "event": "autofillPrompt", "key": key, "windowHandle": "20480", "prompt": malformed }),
            );
            assert!(
                events.drain().is_empty(),
                "{malformed} is dropped, not defaulted"
            );
        }
        assert_eq!(engine.rejected_host_input() - before, 5);
    }

    #[test]
    fn started_comes_only_from_the_app_on_desktop() {
        let (engine, host, _, _) = desktop();
        let events = engine.subscribe();
        send(&host, "bridge", json!({ "event": "started" }));
        assert!(events.drain().is_empty());
        assert_eq!(engine.rejected_host_input(), 1);
    }

    #[test]
    fn a_quit_answer_names_its_attempt_and_one_for_an_ended_quit_goes_nowhere() {
        let (engine, host, _, _) = desktop();
        let asked = |attempt: &str| {
            send(
                &host,
                "bridge",
                json!({ "event": "menuCommand", "command": "terminateRequested", "arg": attempt }),
            );
        };
        asked("7");
        engine.answer_terminate_attempt(false, Some("7")).unwrap();
        let (verb, args, _) = host.calls.lock().last().cloned().unwrap();
        assert_eq!(verb, "engine.op");
        assert_eq!(
            args,
            json!({ "op": "answerTerminate", "quit": false, "attempt": "7" })
        );
        assert!(engine.open_prompts().is_empty());
        let calls = host.calls.lock().len();
        assert!(
            engine.answer_terminate_attempt(true, Some("7")).is_err(),
            "a late answer fails, so the app runs its refusal path"
        );
        assert_eq!(host.calls.lock().len(), calls, "a late answer isn't sent");
        asked("8");
        assert!(
            engine.answer_terminate_attempt(true, Some("7")).is_err(),
            "an answer for a replaced quit fails rather than reporting it delivered"
        );
        assert!(
            engine.answer_terminate(true).is_err(),
            "an answer that names no attempt is refused out loud"
        );
        assert_eq!(
            host.calls.lock().len(),
            calls,
            "an answer to an older attempt, or to no attempt, never answers the newer quit"
        );
        assert_eq!(engine.open_prompts().len(), 1, "the newer quit stays open");
        assert_eq!(engine.rejected_host_input(), 3);
        send(
            &host,
            "bridge",
            json!({ "event": "menuCommand", "command": "terminateUnanswered", "arg": "8" }),
        );
        assert!(
            engine.open_prompts().is_empty(),
            "an unanswered quit is over"
        );
        assert!(engine.answer_terminate_attempt(true, Some("8")).is_err());
        assert_eq!(host.calls.lock().len(), calls);
        send(
            &host,
            "bridge",
            json!({ "event": "menuCommand", "command": "terminateRequested" }),
        );
        engine.answer_terminate_attempt(true, Some("~3")).unwrap();
        assert_eq!(
            host.calls.lock().last().unwrap().1,
            json!({ "op": "answerTerminate", "quit": true }),
            "an engine that names no attempt takes an answer without one"
        );
    }

    static HELD_SERVICES: LazyLock<Mutex<Vec<(usize, AcEngineReply)>>> =
        LazyLock::new(|| Mutex::new(Vec::new()));

    unsafe extern "C" fn held_engine(
        _: *const c_char,
        _: *const c_char,
        _: *const c_char,
        reply: AcEngineReply,
        context: *mut c_void,
    ) {
        HELD_SERVICES.lock().push((context as usize, reply));
    }

    fn late_reply((context, reply): (usize, AcEngineReply)) {
        let answer = CString::new("{\"late\":true}").unwrap();
        unsafe { reply(context as *mut c_void, answer.as_ptr()) };
    }

    #[test]
    fn teardown_cancels_the_transports_service_waiters_and_ignores_late_replies() {
        let _attached = ATTACHING.lock();
        let table = Box::leak(Box::new(ArdiaEngineApi {
            version: ARDIA_ENGINE_API_VERSION,
            size: std::mem::size_of::<ArdiaEngineApi>() as u32,
            set_event_sink: Some(held_sink),
            host_call: Some(held_host),
            engine_call: Some(held_engine),
            ..ArdiaEngineApi::EMPTY
        }));
        let transport = unsafe { ApiTransport::new(table, EngineBackend::Linux) }.unwrap();
        let engine = DesktopEngine::new(transport).unwrap();
        let owner = engine.transport.instance;
        let mut plain = engine.call_service("ac_slow", "", "{}");
        let mut secret = engine.call_service_secret(
            "ac_passwords_reveal",
            "",
            zeroize::Zeroizing::new("{}".into()),
        );
        let held: Vec<_> = HELD_SERVICES.lock().drain(..).collect();
        assert_eq!(held.len(), 2);
        assert_eq!(abi::pending_service_calls(owner), 2);
        drop(engine);
        assert_eq!(abi::pending_service_calls(owner), 0);
        assert_eq!(plain.try_take(), Some(Err(EngineError::Cancelled)));
        assert!(matches!(
            secret.try_take(),
            Some(Err(EngineError::Cancelled))
        ));
        for reply in held {
            late_reply(reply);
        }
        assert_eq!(
            abi::pending_service_calls(owner),
            0,
            "a late reply completes nothing"
        );
    }

    #[test]
    fn a_services_only_transport_cancels_its_waiters_when_dropped() {
        let _attached = ATTACHING.lock();
        let transport =
            unsafe { ServiceTransport::new(held_engine, held_sink, EngineBackend::Linux) };
        let owner = transport.instance;
        let engine = DesktopEngine::new(transport).unwrap();
        let mut reply = engine.call_service("ac_slow", "", "{}");
        let held = HELD_SERVICES.lock().pop().unwrap();
        assert_eq!(abi::pending_service_calls(owner), 1);
        drop(engine);
        assert_eq!(reply.try_take(), Some(Err(EngineError::Cancelled)));
        late_reply(held);
        assert_eq!(abi::pending_service_calls(owner), 0);
    }

    static TABLE_CALLS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));
    static ATTACHING: Mutex<()> = Mutex::new(());
    static HELD_CALLS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));
    static HELD_OPENS: LazyLock<Mutex<Vec<(usize, AcEngineReply)>>> =
        LazyLock::new(|| Mutex::new(Vec::new()));

    unsafe extern "C" fn held_sink(_: Option<AcEngineEvent>, _: *mut c_void) {}

    unsafe extern "C" fn held_host(
        verb: *const c_char,
        args: *const c_char,
        window: u64,
        reply: AcEngineReply,
        context: *mut c_void,
    ) {
        let verb = text_of(verb).unwrap();
        HELD_CALLS
            .lock()
            .push(format!("{verb} {} {window}", text_of(args).unwrap()));
        if verb == "tab.create" {
            HELD_OPENS.lock().push((context as usize, reply));
            return;
        }
        let answer = CString::new("{\"ok\":true}").unwrap();
        unsafe { reply(context, answer.as_ptr()) };
    }

    #[test]
    fn teardown_drains_unanswered_host_calls_and_closes_late_opens() {
        let _attached = ATTACHING.lock();
        let table = Box::leak(Box::new(ArdiaEngineApi {
            version: ARDIA_ENGINE_API_VERSION,
            size: std::mem::size_of::<ArdiaEngineApi>() as u32,
            set_event_sink: Some(held_sink),
            host_call: Some(held_host),
            engine_call: Some(table_engine),
            test_gate_refusal: None,
            ..ArdiaEngineApi::EMPTY
        }));
        let transport = unsafe { ApiTransport::new(table, EngineBackend::Linux) }.unwrap();
        let engine = DesktopEngine::new(transport).unwrap();
        let owner = engine.transport.instance;
        engine.run_with_args(&[]).unwrap();
        let window = engine
            .attach_window(NativeWindowHandle(0x91 as *mut c_void))
            .unwrap();
        let profile = engine.default_profile().unwrap();
        let tab = engine
            .open_tab(
                window,
                OpenTab {
                    url: "https://late.test/".into(),
                    profile,
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        let key = engine.shared.state.lock().tab(tab).unwrap().key.clone();
        assert_eq!(abi::HOST_REPLIES.count(owner, false), 1);
        let transport = Arc::downgrade(&engine.transport);
        drop(engine);
        assert_eq!(abi::HOST_REPLIES.count(owner, false), 0);
        assert_eq!(abi::HOST_REPLIES.count(owner, true), 1);
        assert!(
            transport.upgrade().is_none(),
            "an unanswered open no longer keeps the transport alive"
        );
        let close = format!("tab.close {} 145", json!({ "key": key }));
        let closes = |calls: &[String]| calls.iter().filter(|c| **c == close).count();
        assert_eq!(
            closes(&HELD_CALLS.lock()),
            1,
            "teardown closes the key once"
        );
        let (context, reply) = HELD_OPENS.lock().pop().unwrap();
        let answer = CString::new("{\"tab\":9}").unwrap();
        unsafe { reply(context as *mut c_void, answer.as_ptr()) };
        assert_eq!(
            closes(&HELD_CALLS.lock()),
            2,
            "the open that landed after teardown is closed natively"
        );
        assert_eq!(abi::HOST_REPLIES.count(owner, true), 0);
        unsafe { reply(context as *mut c_void, answer.as_ptr()) };
        assert_eq!(closes(&HELD_CALLS.lock()), 2);
    }
    static HIDDEN_CALLS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));
    static HIDDEN_PARENT_ANSWER: Mutex<&str> = Mutex::new("{\"window\":\"4611686018427387904\"}");
    static SET_AUTOMATION_ANSWER: Mutex<&str> = Mutex::new("{\"ok\":true}");

    unsafe extern "C" fn linux_host(
        verb: *const c_char,
        args: *const c_char,
        window: u64,
        reply: AcEngineReply,
        context: *mut c_void,
    ) {
        let verb = text_of(verb).unwrap();
        let args = text_of(args).unwrap();
        HIDDEN_CALLS.lock().push(format!("{verb} {args} {window}"));
        let answer = match verb.as_str() {
            "window.hidden" => *HIDDEN_PARENT_ANSWER.lock(),
            "window.op" if args.contains("\"setAutomation\"") => *SET_AUTOMATION_ANSWER.lock(),
            "tab.create" => "{\"tab\":7}",
            "tab.call" => "{\"result\":\"{\\\"n\\\":2}\"}",
            _ => "{\"ok\":true}",
        };
        let answer = CString::new(answer).unwrap();
        unsafe { reply(context, answer.as_ptr()) };
    }

    fn linux_engine(hidden_parent_answer: &'static str) -> DesktopEngine<ApiTransport> {
        *HIDDEN_PARENT_ANSWER.lock() = hidden_parent_answer;
        *SET_AUTOMATION_ANSWER.lock() = "{\"ok\":true}";
        HIDDEN_CALLS.lock().clear();
        let table = Box::leak(Box::new(ArdiaEngineApi {
            version: ARDIA_ENGINE_API_VERSION,
            size: std::mem::size_of::<ArdiaEngineApi>() as u32,
            set_event_sink: Some(held_sink),
            host_call: Some(linux_host),
            engine_call: Some(table_engine),
            test_gate_refusal: None,
            ..ArdiaEngineApi::EMPTY
        }));
        let transport = unsafe { ApiTransport::new(table, EngineBackend::Linux) }.unwrap();
        let engine = DesktopEngine::new(transport).unwrap();
        engine.run_with_args(&[]).unwrap();
        engine
    }

    #[test]
    fn the_content_blockers_page_opens_in_a_host_hidden_parent_on_a_linux_engine() {
        let _attached = ATTACHING.lock();
        let engine = linux_engine("{\"window\":\"4611686018427387904\"}");
        let app_window = engine
            .attach_window(NativeWindowHandle(0x0420_0001 as *mut c_void))
            .unwrap();
        let profile = engine.default_profile().unwrap();
        let hidden = engine
            .create_window(Rect::new(0.0, 0.0, 400.0, 300.0))
            .expect("the content blocker gets a hidden parent to host uBlock Origin's page");
        let parent = FIRST_HIDDEN_PARENT;
        assert!(
            HIDDEN_CALLS
                .lock()
                .contains(&"window.hidden {} 0".to_owned())
        );
        let info = engine.window_info(hidden).unwrap();
        assert!(!info.visible);
        assert_eq!(info.window_number, parent as i64);
        assert!(info.window_number > 0);
        assert!(engine.window_info(app_window).unwrap().visible);
        assert_eq!(
            engine.window_command(hidden, WindowCommand::SetInternal { on: true }),
            Ok(()),
            "the Linux host marks its hidden parent internal"
        );
        assert_eq!(
            HIDDEN_CALLS.lock().last().unwrap(),
            &format!(
                "window.op {} {parent}",
                json!({ "op": "setInternal", "on": true })
            )
        );
        let page = engine
            .open_tab(
                hidden,
                OpenTab {
                    url: "chrome-extension://blockjmkbacgjkknlgpkjjiijinjdanf/blank.html".into(),
                    profile,
                    container: None,
                    foreground: true,
                },
            )
            .unwrap();
        let opened = HIDDEN_CALLS.lock().last().cloned().unwrap();
        assert!(
            opened.starts_with("tab.create {") && opened.ends_with(&format!(" {parent}")),
            "the page's host parent is the hidden one: {opened}"
        );
        assert!(opened.contains("blank.html"));
        assert!(
            !HIDDEN_CALLS
                .lock()
                .iter()
                .any(|call| call.starts_with("tab.show ")),
            "the hidden page is never shown"
        );
        assert_eq!(
            block_on(engine.evaluate_js(page, "1")),
            Ok(Some(json!({ "n": 2 })))
        );
        let evaluated = HIDDEN_CALLS.lock().last().cloned().unwrap();
        assert!(evaluated.starts_with("tab.call {") && evaluated.ends_with(&format!(" {parent}")));
        let key = key_of_api(&engine, page);
        engine.window_command(hidden, WindowCommand::Close).unwrap();
        let calls = HIDDEN_CALLS.lock().clone();
        let closed = calls
            .iter()
            .position(|call| *call == format!("tab.close {} {parent}", json!({ "key": key })));
        let released = calls
            .iter()
            .position(|call| *call == format!("window.op {} {parent}", json!({ "op": "close" })));
        assert!(
            matches!((closed, released), (Some(closed), Some(released)) if closed < released),
            "the hidden page closes before the host drops its parent: {calls:?}"
        );
        assert!(engine.window_info(hidden).is_err());
        let before = HIDDEN_CALLS.lock().len();
        engine
            .window_command(app_window, WindowCommand::Close)
            .unwrap();
        assert!(
            !HIDDEN_CALLS.lock()[before..]
                .iter()
                .any(|call| call.starts_with("window.op ")),
            "closing an app window never sends the hidden parent's release"
        );
    }

    fn key_of_api(engine: &DesktopEngine<ApiTransport>, tab: EngineTabId) -> String {
        engine.shared.state.lock().tab(tab).unwrap().key.clone()
    }

    #[test]
    fn stopping_a_linux_engine_releases_its_hidden_parents() {
        let _attached = ATTACHING.lock();
        let engine = linux_engine("{\"window\":\"4611686018427387905\"}");
        let profile = engine.default_profile().unwrap();
        let hidden = engine
            .create_window(Rect::new(0.0, 0.0, 400.0, 300.0))
            .unwrap();
        let page = engine
            .open_tab(
                hidden,
                OpenTab {
                    url: "about:blank".into(),
                    profile,
                    container: None,
                    foreground: true,
                },
            )
            .unwrap();
        let key = key_of_api(&engine, page);
        engine.stop();
        let parent = FIRST_HIDDEN_PARENT + 1;
        let calls = HIDDEN_CALLS.lock().clone();
        let closed = calls
            .iter()
            .position(|call| *call == format!("tab.close {} {parent}", json!({ "key": key })));
        let released = calls
            .iter()
            .position(|call| *call == format!("window.op {} {parent}", json!({ "op": "close" })));
        assert!(
            matches!((closed, released), (Some(closed), Some(released)) if closed < released),
            "stopping closes the page, then releases its parent: {calls:?}"
        );
    }

    #[test]
    fn a_linux_hidden_parent_handles_set_automation_on_current_and_older_hosts() {
        let _attached = ATTACHING.lock();
        let engine = linux_engine("{\"window\":\"4611686018427387904\"}");
        let app_window = engine
            .attach_window(NativeWindowHandle(0x0420_0001 as *mut c_void))
            .unwrap();
        let hidden = engine
            .create_window(Rect::new(0.0, 0.0, 400.0, 300.0))
            .unwrap();
        let parent = FIRST_HIDDEN_PARENT;
        assert_eq!(
            engine.window_command(hidden, WindowCommand::SetAutomation { on: true }),
            Ok(())
        );
        assert!(engine.window_info(hidden).unwrap().automation);
        assert_eq!(
            HIDDEN_CALLS.lock().last().unwrap(),
            &format!(
                "window.op {} {parent}",
                json!({ "op": "setAutomation", "on": true })
            )
        );
        *SET_AUTOMATION_ANSWER.lock() = "{\"error\":\"unsupported\"}";
        assert_eq!(
            engine.window_command(hidden, WindowCommand::SetAutomation { on: false }),
            Ok(()),
            "an older Linux engine that answers unsupported to setAutomation still lets hidden off-screen windows configure"
        );
        assert!(!engine.window_info(hidden).unwrap().automation);
        assert!(
            matches!(
                engine.window_command(app_window, WindowCommand::SetAutomation { on: true }),
                Err(EngineError::Unsupported(_))
            ),
            "a regular app window still reports unsupported when the host refuses setAutomation"
        );
        *SET_AUTOMATION_ANSWER.lock() = "{\"error\":\"denied\"}";
        assert!(
            matches!(
                engine.window_command(hidden, WindowCommand::SetAutomation { on: true }),
                Err(EngineError::Service { .. })
            ),
            "a real failure from the host still fails and keeps the last value"
        );
        assert!(!engine.window_info(hidden).unwrap().automation);
    }

    #[test]
    fn a_linux_engine_without_hidden_parents_still_refuses_hidden_windows() {
        let _attached = ATTACHING.lock();
        let engine = linux_engine("{\"error\":\"unsupported\"}");
        assert_eq!(
            engine.create_window(Rect::new(0.0, 0.0, 400.0, 300.0)),
            Err(EngineError::Unsupported(NO_HIDDEN_WINDOWS))
        );
    }

    #[test]
    fn a_hidden_parent_outside_the_reserved_range_is_refused() {
        let _attached = ATTACHING.lock();
        let engine = linux_engine("{\"window\":\"16384\"}");
        let app_window = engine
            .attach_window(NativeWindowHandle(0x4000 as *mut c_void))
            .unwrap();
        assert!(matches!(
            engine.create_window(Rect::new(0.0, 0.0, 400.0, 300.0)),
            Err(EngineError::BadReply(_))
        ));
        assert!(
            engine.window_info(app_window).unwrap().visible,
            "a host that names an app window never turns it into a hidden one"
        );
        for answer in [
            json!({ "window": "9223372036854775808" }),
            json!({ "window": 4611686018427387903u64 }),
            json!({ "window": "-1" }),
            json!({}),
        ] {
            assert!(hidden_parent_of(&answer).is_err(), "{answer}");
        }
        assert_eq!(
            hidden_parent_of(&json!({ "window": 9223372036854775807u64 })),
            Ok(HIDDEN_PARENT_END - 1)
        );
    }

    static TABLE_SINK: LazyLock<Mutex<Option<(AcEngineEvent, usize)>>> =
        LazyLock::new(|| Mutex::new(None));

    unsafe extern "C" fn table_sink(sink: Option<AcEngineEvent>, context: *mut c_void) {
        TABLE_CALLS.lock().push(format!("sink {}", sink.is_some()));
        *TABLE_SINK.lock() = sink.map(|sink| (sink, context as usize));
    }

    fn table_emit(topic: &str, json: &str, context: Option<usize>) {
        let (sink, installed) = TABLE_SINK.lock().unwrap();
        let topic = CString::new(topic).unwrap();
        let json = CString::new(json).unwrap();
        unsafe {
            sink(
                context.unwrap_or(installed) as *mut c_void,
                topic.as_ptr(),
                json.as_ptr(),
            )
        };
    }

    unsafe extern "C" fn table_host(
        verb: *const c_char,
        args: *const c_char,
        window: u64,
        reply: AcEngineReply,
        context: *mut c_void,
    ) {
        TABLE_CALLS.lock().push(format!(
            "host {} {} {window}",
            text_of(verb).unwrap(),
            text_of(args).unwrap()
        ));
        let answer = CString::new("{\"tab\":5}").unwrap();
        unsafe { reply(context, answer.as_ptr()) };
    }

    unsafe extern "C" fn table_engine(
        name: *const c_char,
        profile: *const c_char,
        _: *const c_char,
        reply: AcEngineReply,
        context: *mut c_void,
    ) {
        TABLE_CALLS.lock().push(format!(
            "engine {} {}",
            text_of(name).unwrap(),
            text_of(profile).unwrap()
        ));
        let answer = CString::new("{\"error\":\"unknown call\"}").unwrap();
        unsafe { reply(context, answer.as_ptr()) };
    }

    fn table(version: u32, size: u32, host_call: Option<HostCallFn>) -> &'static ArdiaEngineApi {
        Box::leak(Box::new(ArdiaEngineApi {
            version,
            size,
            set_event_sink: Some(table_sink),
            host_call,
            engine_call: Some(table_engine),
            test_gate_refusal: None,
            ..ArdiaEngineApi::EMPTY
        }))
    }

    #[test]
    fn api_tables_are_checked_attached_once_and_driven() {
        let _attached = ATTACHING.lock();
        let size = std::mem::size_of::<ArdiaEngineApi>() as u32;
        assert!(
            unsafe { ApiTransport::new(table(0, size, Some(table_host)), EngineBackend::Windows) }
                .is_err()
        );
        assert!(
            unsafe { ApiTransport::new(table(9, size, Some(table_host)), EngineBackend::Windows) }
                .is_ok(),
            "a newer engine whose table starts with every field this app reads is accepted"
        );
        assert!(
            unsafe { ApiTransport::new(table(1, 8, Some(table_host)), EngineBackend::Windows) }
                .is_err()
        );
        assert!(
            unsafe { ApiTransport::new(table(1, size, None), EngineBackend::Windows) }.is_err()
        );
        assert!(unsafe { ApiTransport::new(std::ptr::null(), EngineBackend::Windows) }.is_err());
        #[repr(C, align(8))]
        struct ShortTable {
            version: u32,
            size: u32,
        }
        let short = Box::leak(Box::new(ShortTable {
            version: ARDIA_ENGINE_API_VERSION,
            size: 8,
        }));
        assert!(
            unsafe {
                ApiTransport::new(
                    (short as *const ShortTable).cast::<ArdiaEngineApi>(),
                    EngineBackend::Windows,
                )
            }
            .is_err(),
            "an older, shorter table is refused from its prefix alone"
        );
        let good = table(ARDIA_ENGINE_API_VERSION, size, Some(table_host));
        let transport = unsafe { ApiTransport::new(good, EngineBackend::Windows) }.unwrap();
        assert!(transport.speaks_v2());
        assert_eq!(transport.test_gate_refusal(), None);
        let engine = DesktopEngine::new(transport).unwrap();
        let second = unsafe { ApiTransport::new(good, EngineBackend::Windows) }.unwrap();
        assert!(matches!(
            DesktopEngine::new(second),
            Err(EngineError::AlreadyRunning)
        ));
        let events = engine.subscribe();
        engine.run_with_args(&[]).unwrap();
        let window = engine
            .attach_window(NativeWindowHandle(0x77 as *mut c_void))
            .unwrap();
        let profile = engine.default_profile().unwrap();
        let tab = engine
            .open_tab(
                window,
                OpenTab {
                    url: "https://t.test/".into(),
                    profile,
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        assert_eq!(engine.tab_info(tab).unwrap().tab_id, 5);
        assert_eq!(
            block_on(engine.call_service("ac_tasks_list", "", "{}")),
            Err(EngineError::MissingService("ac_tasks_list".into()))
        );
        events.drain();
        table_emit(
            "engine",
            "{\"topic\":\"history.changed\",\"payload\":{}}",
            None,
        );
        table_emit(
            "engine",
            "{\"topic\":\"history.changed\",\"payload\":{}}",
            Some(0),
        );
        table_emit(
            "engine",
            "{\"topic\":\"history.changed\",\"payload\":{}}",
            Some(0x1234),
        );
        let drained = events.drain();
        assert_eq!(drained.len(), 1);
        assert!(matches!(&drained[0], EngineEvent::Service(s) if s.topic == "history.changed"));
        let calls = TABLE_CALLS.lock().clone();
        assert_eq!(calls[0], "sink true");
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("host tab.create {") && c.ends_with(" 119"))
        );
        assert!(calls.contains(&"engine ac_tasks_list ".to_string()));
        let (stale_sink, stale_context) = TABLE_SINK.lock().unwrap();
        drop(engine);
        assert!(
            TABLE_SINK.lock().is_none(),
            "detaching clears the native sink"
        );
        assert_eq!(TABLE_CALLS.lock().last().unwrap(), "sink false");
        let third = unsafe { ApiTransport::new(good, EngineBackend::Windows) }.unwrap();
        let third = DesktopEngine::new(third).unwrap();
        let fresh = third.subscribe();
        let topic = CString::new("engine").unwrap();
        let json = CString::new("{\"topic\":\"history.changed\",\"payload\":{}}").unwrap();
        unsafe { stale_sink(stale_context as *mut c_void, topic.as_ptr(), json.as_ptr()) };
        assert!(
            fresh.drain().is_empty(),
            "a late event from the old attachment is dropped"
        );
        table_emit(
            "engine",
            "{\"topic\":\"history.changed\",\"payload\":{}}",
            None,
        );
        assert_eq!(fresh.drain().len(), 1);
    }

    #[test]
    fn missing_profile_service_error_evicts_profile_and_release_checks_host_reply() {
        let (engine, host, window, profile) = desktop();
        *host.defer.lock() = true;
        let tab = engine
            .open_tab(
                window,
                OpenTab {
                    profile,
                    url: "https://missing.example/".into(),
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        let finish = host.deferred.lock().remove(0);
        finish(Err(EngineError::Service {
            service: "tab.create".into(),
            message: "the profile did not load".into(),
        }));
        assert!(matches!(
            engine.profile_info(profile),
            Err(EngineError::UnknownProfile(id)) if id == profile
        ));
        assert!(engine.tab_info(tab).is_err());

        let second = block_on(engine.load_profile("Profile work")).unwrap();
        host.refuse.lock().push("profile.release".into());
        assert!(engine.release_profile(second).is_err());
        assert!(
            engine.profile_info(second).is_ok(),
            "a rejected profile.release must keep the cached profile handle"
        );

        host.refuse.lock().clear();
        engine.release_profile(second).unwrap();
        assert!(matches!(
            engine.profile_info(second),
            Err(EngineError::UnknownProfile(id)) if id == second
        ));
    }

    #[test]
    fn closing_a_window_during_tab_create_keeps_shared_profile_alive() {
        let (engine, host, first_window, profile) = desktop();
        let second_window = engine
            .attach_window(NativeWindowHandle(0x6000 as *mut c_void))
            .unwrap();
        *host.defer.lock() = true;
        let first_tab = engine
            .open_tab(
                first_window,
                OpenTab {
                    profile,
                    url: "https://first.example/".into(),
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        let second_tab = engine
            .open_tab(
                second_window,
                OpenTab {
                    profile,
                    url: "https://second.example/".into(),
                    foreground: true,
                    container: None,
                },
            )
            .unwrap();
        engine
            .window_command(first_window, WindowCommand::Close)
            .unwrap();

        let finish_first = host.deferred.lock().remove(0);
        let finish_second = host.deferred.lock().remove(0);
        finish_second(Ok(json!({ "tab": 11 })));
        finish_first(Err(EngineError::Service {
            service: "tab.create".into(),
            message: "the profile did not load".into(),
        }));

        assert!(
            engine.profile_info(profile).is_ok(),
            "a failed tab.create for a closed parent window must not evict the shared profile"
        );
        assert!(engine.tab_info(first_tab).is_err());
        assert!(engine.tab_info(second_tab).is_ok());

        let third_tab = engine
            .open_tab(
                second_window,
                OpenTab {
                    profile,
                    url: "https://third.example/".into(),
                    foreground: false,
                    container: None,
                },
            )
            .unwrap();
        let finish_third = host.deferred.lock().remove(0);
        finish_third(Err(EngineError::Service {
            service: "tab.create".into(),
            message: "the window closed".into(),
        }));
        assert!(
            engine.profile_info(profile).is_ok(),
            "a closed-window host error must not evict the shared profile"
        );
        assert!(engine.tab_info(third_tab).is_err());
    }

    #[test]
    fn load_profile_rejects_invalid_folder_names() {
        let (engine, _host, _window, _profile) = desktop();
        for invalid in ["", ".", "..", "Profile team/a", r"Profile team\a", "a\0b"] {
            assert!(
                matches!(
                    block_on(engine.load_profile(invalid)),
                    Err(EngineError::BadArgument(_))
                ),
                "expected BadArgument for {invalid:?}"
            );
        }
    }

    #[test]
    fn media_page_calls_route_to_desktop_media_command() {
        assert_eq!(
            tab_method(&TabCommand::CallPage {
                kind: "media".into(),
                json: r#"{"action":"rate","seconds":1.5}"#.into(),
            }),
            Some(("mediaCommand", json!({ "action": "rate", "seconds": 1.5 })))
        );
        assert_eq!(
            tab_method(&TabCommand::CallFrame {
                frame: "1:2".into(),
                kind: "media".into(),
                json: r#"{"action":"rate","seconds":2}"#.into(),
            }),
            Some(("mediaCommand", json!({ "action": "rate", "seconds": 2.0 })))
        );
        assert_eq!(
            tab_method(&TabCommand::CallPage {
                kind: "media".into(),
                json: r#"{"action":"rate","seconds":null}"#.into(),
            }),
            Some(("mediaCommand", json!({ "action": "rate" })))
        );
        assert_eq!(
            tab_method(&TabCommand::CallPage {
                kind: "theme".into(),
                json: "{}".into(),
            }),
            None
        );
    }
}
