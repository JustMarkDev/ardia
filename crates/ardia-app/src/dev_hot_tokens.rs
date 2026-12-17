use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::App;
use parking_lot::Mutex;
use serde_json::{Value, json};

#[cfg(target_os = "macos")]
mod kqueue;

#[cfg(target_os = "macos")]
pub use kqueue::Watcher;

pub const SWITCH: &str = "ARDIA_HOT_RELOAD";
pub const FILE_SWITCH: &str = "ARDIA_HOT_TOKENS_FILE";
pub const FILE_NAME: &str = "dev-tokens.json";
pub const REFUSED: &str =
    "dev.tokens is only available in a debug build that starts with ARDIA_HOT_RELOAD=1";

pub type OnApplied = Arc<dyn Fn(Result<usize, String>) + Send + Sync>;

type AppJob = Box<dyn FnOnce(&mut App) + Send>;

static RELAY: Mutex<Option<UnboundedSender<AppJob>>> = Mutex::new(None);

#[cfg(target_os = "macos")]
static WATCHER: Mutex<Option<Watcher>> = Mutex::new(None);

pub fn allowed(debug_build: bool, switch: Option<&OsStr>) -> bool {
    debug_build && switch.is_some_and(|value| value == "1")
}

pub fn enabled() -> bool {
    allowed(cfg!(debug_assertions), std::env::var_os(SWITCH).as_deref())
}

pub fn tokens_file(given: Option<&OsStr>, data_dir: Option<&Path>) -> Option<PathBuf> {
    match given.filter(|value| !value.is_empty()) {
        Some(path) => Some(PathBuf::from(path)),
        None => data_dir.map(|dir| dir.join(FILE_NAME)),
    }
}

pub fn install(cx: &mut App, data_dir: Option<&Path>) {
    if !enabled() {
        return;
    }
    start_relay(cx);
    let Some(path) = tokens_file(std::env::var_os(FILE_SWITCH).as_deref(), data_dir) else {
        log::warn!("hot tokens: no data folder and no {FILE_SWITCH}, so no file is watched");
        return;
    };
    watch_file(&path);
}

pub fn start_relay(cx: &mut App) {
    let (sender, mut jobs) = unbounded::<AppJob>();
    *RELAY.lock() = Some(sender);
    cx.spawn(async move |cx| {
        while let Some(job) = jobs.next().await {
            cx.update(job);
        }
    })
    .detach();
}

pub fn on_app(job: impl FnOnce(&mut App) + Send + 'static) -> Result<(), String> {
    let relay = RELAY.lock();
    let Some(sender) = relay.as_ref() else {
        return Err("hot reload hasn't started in this Ardia".to_owned());
    };
    let carried = crate::counted::carried();
    sender
        .unbounded_send(Box::new(move |cx| {
            let _counting = carried.enter();
            job(cx);
        }))
        .map_err(|_| "hot reload stopped".to_owned())
}

pub fn reload_windows() -> Result<(), String> {
    on_app(|cx| {
        cx.hot_reload_windows();
    })
}

#[cfg(target_os = "macos")]
fn watch_file(path: &Path) {
    let on_applied: OnApplied = Arc::new(|outcome| match outcome {
        Ok(_) => {
            if let Err(problem) = reload_windows() {
                log::warn!("hot tokens: {problem}");
            }
        }
        Err(problem) => log::warn!("hot tokens: {problem}"),
    });
    match Watcher::start(path, on_applied) {
        Ok(watcher) => *WATCHER.lock() = Some(watcher),
        Err(problem) => log::warn!("hot tokens: can't watch {}: {problem}", path.display()),
    }
}

#[cfg(not(target_os = "macos"))]
fn watch_file(path: &Path) {
    log::info!(
        "hot tokens: watching {} needs macOS; use dev.tokens.set on the control socket",
        path.display()
    );
}

pub fn file_patch(text: &str) -> Result<Option<String>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut doc: Value =
        serde_json::from_str(text).map_err(|error| format!("isn't valid JSON ({error})"))?;
    let fields = doc
        .as_object_mut()
        .ok_or_else(|| "dev tokens must be a JSON object".to_owned())?;
    fields.entry("reset").or_insert(Value::Bool(true));
    Ok(Some(doc.to_string()))
}

pub fn apply_file_text(text: &str) -> Option<Result<usize, String>> {
    match file_patch(text) {
        Ok(Some(patch)) => Some(ardia_theme::dev_tokens::apply_json(&patch)),
        Ok(None) => None,
        Err(problem) => Some(Err(problem)),
    }
}

pub fn set_now(cx: &mut App, patch: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let applied = ardia_theme::dev_tokens::apply_json(&patch.to_string())?;
    let generation = cx.hot_reload_windows();
    Ok(json!({
        "applied": applied,
        "generation": generation,
        "apply_ms": started.elapsed().as_secs_f64() * 1000.0,
    }))
}

pub fn reset_now(cx: &mut App) -> Value {
    ardia_theme::dev_tokens::reset();
    json!({ "generation": cx.hot_reload_windows() })
}

pub fn snapshot() -> Value {
    serde_json::from_str(&ardia_theme::dev_tokens::snapshot_json()).unwrap_or_else(|_| json!({}))
}

#[cfg(test)]
#[path = "dev_hot_tokens_tests.rs"]
mod tests;
