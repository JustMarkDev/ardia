//! The boundary between a document's actions and a host: what a script can ask for (a prompt, a
//! navigation, a URL, a beep, a print, a submit, a focus, an OCG change, a field error, a log, a
//! launch) without the core or the editor knowing a window, a file system or a browser exists.
//!
//! A host resolves prompts, emits effects and gives the clock and the random numbers, so one
//! script runs the same on the desktop, in the browser, on a phone and headless (where effects
//! are data and prompts get deterministic answers). Callback-free: a host that can't answer yet
//! returns `None` and the caller replays once it can.

use reader_core::action::OcgStateChange;

/// One effect as JSON, for a report: a script asked for this, and nothing here does it.
pub fn effect_json(effect: &ActionEffect) -> serde_json::Value {
    use serde_json::json;
    match effect {
        ActionEffect::GoTo { page, top } => json!({"type": "goto", "page": page + 1, "top": top}),
        ActionEffect::OpenUri { uri } => json!({"type": "open_uri", "uri": uri}),
        ActionEffect::Beep => json!({"type": "beep"}),
        ActionEffect::Print => json!({"type": "print"}),
        ActionEffect::ResetForm { fields, exclude } => json!({"type": "reset_form", "fields": fields, "exclude": exclude}),
        ActionEffect::SubmitForm { url, fields, flags } => json!({"type": "submit_form", "url": url, "fields": fields, "flags": flags}),
        ActionEffect::SetFocus { field } => json!({"type": "set_focus", "field": field}),
        ActionEffect::SetOcgState { changes, preserve_rb } => {
            let changes: Vec<serde_json::Value> = changes
                .iter()
                .map(|c| match c {
                    OcgStateChange::On(groups) => json!({"on": groups}),
                    OcgStateChange::Off(groups) => json!({"off": groups}),
                    OcgStateChange::Toggle(groups) => json!({"toggle": groups}),
                })
                .collect();
            json!({"type": "set_ocg_state", "changes": changes, "preserve_rb": preserve_rb})
        }
        ActionEffect::FieldError { field, message } => json!({"type": "field_error", "field": field, "message": message}),
        ActionEffect::ConsoleLog { message } => json!({"type": "console_log", "message": message}),
        ActionEffect::LaunchRequested { target } => json!({"type": "launch", "target": target}),
    }
}

/// One prompt as JSON: what a script asked, and the answer a headless host gave.
pub fn prompt_json(prompt: &HostPrompt) -> serde_json::Value {
    use serde_json::json;
    match prompt {
        HostPrompt::Alert { title, message, kind, buttons } => json!({"type": "alert", "title": title, "message": message, "kind": format!("{kind:?}").to_lowercase(), "buttons": buttons}),
        HostPrompt::Response { title, question, default, password } => json!({"type": "response", "title": title, "question": question, "default": default, "password": password}),
    }
}

/// One optional content group as a script sees it (`this.getOCGs()`): its identity, name and
/// visibility, the state the document's default configuration gives it, and whether an action
/// alone may toggle it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OcgViewState {
    /// The layer's id (`"12 0"`), which a `SetOCGState` change names.
    pub id: String,
    pub name: String,
    /// Whether the group is on now.
    pub state: bool,
    /// Whether the document's default configuration has it on.
    pub init_state: bool,
    pub locked: bool,
}

/// What a host shows: the page, its place in the document, the zoom and the document's name
/// (a sanitized basename, never a path).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocViewState {
    /// The current page, 0-based.
    pub page: usize,
    pub num_pages: usize,
    pub zoom: f64,
    /// The document's name for a prompt's provenance line; empty when the host has none.
    pub title: String,
    /// The document's optional content groups, when the host has a viewer's live layers.
    pub ocgs: Vec<OcgViewState>,
    /// The person has changes not saved: their own, never a script's (`JsOutcome::user`). What
    /// `this.dirty` reads.
    pub unsaved: bool,
}

/// The kind of an alert (its icon and default button in a UI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Error,
    Warning,
    Info,
    Status,
}

/// A question a script asks. A UI shows it non-blockingly; a headless host answers it at once.
#[derive(Clone, Debug, PartialEq)]
pub enum HostPrompt {
    /// `app.alert`. `buttons` is its `nType`: 0 one button (OK), 1 OK and Cancel, 2 Yes and No,
    /// 3 Yes, No and Cancel; a UI words them as its own.
    Alert { title: Option<String>, message: String, kind: AlertKind, buttons: u8 },
    /// `app.response`; when `password` is true the UI masks input under the document's provenance header.
    Response { title: Option<String>, question: String, default: String, password: bool },
}

/// What a person answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptAnswer {
    Ok,
    Cancel,
    /// `app.response`'s text, or a button's label.
    Text(String),
}

/// A non-blocking request a script made. None of these runs inside the editor: the host decides
/// (a URL goes through its scheme allowlist, a print asks, a submit asks, a launch shows what it
/// would run).
#[derive(Clone, Debug, PartialEq)]
pub enum ActionEffect {
    /// Go to a page (0-based), at `top` in page space when the destination names one.
    GoTo { page: usize, top: Option<f32> },
    OpenUri { uri: String },
    Beep,
    /// Open the print dialog (a script's `Print`, or a `/Named /Print` action).
    Print,
    ResetForm { fields: Vec<String>, exclude: bool },
    SubmitForm { url: String, fields: Vec<String>, flags: u32 },
    SetFocus { field: String },
    SetOcgState { changes: Vec<OcgStateChange>, preserve_rb: bool },
    /// An inline error under the field a validation rejected (`event.rc = false`).
    FieldError { field: String, message: String },
    ConsoleLog { message: String },
    /// A `/Launch` action: shown, never followed silently.
    LaunchRequested { target: String },
}

/// What running an action has done so far. `complete` is false when a prompt has no answer yet:
/// `pending` lists it with its id, and the caller replays with the answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionOutcome {
    pub complete: bool,
    pub pending: Vec<(u32, HostPrompt)>,
    pub effects: Vec<ActionEffect>,
}

/// What a document's actions can ask of their host. Every method has a headless default except
/// `resolve_prompt` and `emit`, so a CLI or a test implements only what it shows.
pub trait ActionHost {
    fn doc_view(&self) -> DocViewState;

    /// The answer to prompt `id`, when there is one already (a synchronous host, or a replay's
    /// memo); `None` pauses the action cleanly until the caller has it.
    fn resolve_prompt(&mut self, id: u32, prompt: &HostPrompt) -> Option<PromptAnswer>;

    fn emit(&mut self, effect: ActionEffect);

    /// Milliseconds since the Unix epoch, for `Date.now()`. The real clock by default; a replay
    /// host memoizes it and a CLI fixes it with `--script-date`. A browser build has no clock in
    /// the core, so its host supplies one.
    fn now_epoch_ms(&mut self) -> i64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
                .unwrap_or(0)
        }
        #[cfg(target_arch = "wasm32")]
        {
            0
        }
    }

    /// A random number in `[0, 1)`, for `Math.random()`. The system's randomness by default; a
    /// replay host memoizes it and a CLI fixes it with `--script-seed`. A failure gives 0.5, which
    /// no script depends on.
    fn random_f64(&mut self) -> f64 {
        let mut b = [0u8; 8];
        if getrandom::fill(&mut b).is_err() {
            return 0.5;
        }
        (u64::from_le_bytes(b) >> 11) as f64 / (1u64 << 53) as f64
    }
}