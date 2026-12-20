use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use ardia_state::persistence::DataDir;
use ardia_state::settled::Settled;

use super::VARIANTS;
use crate::control_scope::{ControlScope, PerScope};

#[cfg(any(windows, test))]
#[path = "taskbar.rs"]
mod taskbar;

#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(windows), path = "linux.rs")]
mod backend;

pub(super) mod api {
    #[cfg(test)]
    pub use super::loaded_by;
    pub use super::{apply_to_windows, current, load, note, saved_by};
}

pub fn current() -> &'static str {
    super::checked(saved().as_deref())
}

pub const CHOICE_FILE: &str = "app-icon.json";
const MAX_CHOICE_BYTES: usize = 1024;
const WINDOW_ICON_PIXELS: u32 = 128;
const REFUSED_NOTE: &str = "Ardia can't change its window icon on this desktop yet.";

#[derive(Default)]
struct Store {
    dir: Option<DataDir>,
    loaded: bool,
    id: Option<String>,
    writes: Arc<Writes>,
    applied: Option<&'static str>,
    refused: bool,
    loads: Arc<Loads>,
}

#[derive(Default)]
struct Loads {
    finished: Mutex<bool>,
    done: Condvar,
}

impl Loads {
    fn finish(&self) {
        *held(&self.finished) = true;
        self.done.notify_all();
    }
}

#[derive(Default)]
struct Writes {
    state: Mutex<WriteState>,
    settled: Condvar,
}

#[derive(Default)]
struct WriteState {
    wanted: u64,
    written: u64,
    writing: bool,
    failed: bool,
}

static STORE: PerScope<Store> = PerScope::new();

#[derive(Clone, Debug)]
pub struct PreparedIcon {
    pub image: Arc<image::RgbaImage>,
    pub taskbar: Option<PathBuf>,
    pub taskbar_failed: bool,
}

type Prepared = HashMap<&'static str, Option<PreparedIcon>>;

static PREPARED: Mutex<Option<Prepared>> = Mutex::new(None);

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read(dir: &DataDir) -> Option<String> {
    let bytes = dir.read(CHOICE_FILE, MAX_CHOICE_BYTES).ok()??;
    let saved: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    saved.get("icon")?.as_str().map(str::to_owned)
}

pub fn load(dir: Option<PathBuf>, loaded: impl FnOnce(bool) + Send + 'static) {
    let dir = dir.map(DataDir::new);
    let loads = STORE.with(|store| {
        store.dir.clone_from(&dir);
        store.loads = Arc::default();
        Arc::clone(&store.loads)
    });
    let finishes = Arc::clone(&loads);
    let scope = ControlScope::current();
    let started =
        crate::counted::utility_under("ardia-app-icon-load", crate::counted::token(), move || {
            scope.run(|| {
                let id = dir.as_ref().and_then(read);
                let changed = STORE.with(|store| {
                    if store.loaded {
                        return false;
                    }
                    store.loaded = true;
                    let before = super::checked(store.id.as_deref());
                    store.id = id;
                    super::checked(store.id.as_deref()) != before
                });
                loaded(changed);
            });
            finishes.finish();
        });
    if let Err(problem) = started {
        log::warn!("[app-icon] couldn't read the saved app icon: {problem}");
        loads.finish();
    }
}

#[cfg(test)]
pub fn loaded_by(deadline: std::time::Instant) -> bool {
    let loads = STORE.with(|store| Arc::clone(&store.loads));
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    let (finished, _) = loads
        .done
        .wait_timeout_while(held(&loads.finished), left, |finished| !*finished)
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *finished
}

pub fn saved() -> Option<String> {
    STORE.with(|store| store.id.clone())
}

pub fn save(id: &str) -> bool {
    let (dir, writes) = STORE.with(|store| {
        store.loaded = true;
        store.id = Some(id.to_owned());
        (store.dir.clone(), Arc::clone(&store.writes))
    });
    let Some(dir) = dir else {
        return true;
    };
    let starts_writer = {
        let mut state = held(&writes.state);
        state.wanted += 1;
        !std::mem::replace(&mut state.writing, true)
    };
    if starts_writer {
        start_writer(dir, writes);
    }
    true
}

fn start_writer(dir: DataDir, writes: Arc<Writes>) {
    let scope = ControlScope::current();
    let carried = crate::counted::carried();
    let writer = Arc::clone(&writes);
    let started = std::thread::Builder::new()
        .name("ardia-app-icon-save".into())
        .spawn(move || {
            let _counting = carried.enter();
            ardia_platform::scheduling::ThreadRole::Utility.apply();
            scope.run(|| write_until_settled(&dir, &writer));
        });
    if let Err(problem) = started {
        log::warn!("[app-icon] couldn't save the app icon: {problem}");
        ardia_telemetry::counts::count("app_icon_save_failures");
        let mut state = held(&writes.state);
        state.written = state.wanted;
        state.writing = false;
        state.failed = true;
        writes.settled.notify_all();
    }
}

fn write_until_settled(dir: &DataDir, writes: &Writes) {
    loop {
        let target = {
            let mut state = held(&writes.state);
            if state.written == state.wanted {
                state.writing = false;
                writes.settled.notify_all();
                return;
            }
            state.wanted
        };
        let written = saved().is_none_or(|id| {
            let bytes = serde_json::json!({ "icon": id }).to_string();
            dir.write_atomic(CHOICE_FILE, bytes.as_bytes())
                .inspect_err(|problem| {
                    log::warn!("[app-icon] couldn't save the app icon: {problem}");
                    ardia_telemetry::counts::count("app_icon_save_failures");
                })
                .is_ok()
        });
        let mut state = held(&writes.state);
        state.written = target;
        state.failed = !written;
        writes.settled.notify_all();
    }
}

pub fn saved_by(deadline: std::time::Instant) -> Settled {
    let writes = STORE.with(|store| Arc::clone(&store.writes));
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    let (state, _) = writes
        .settled
        .wait_timeout_while(held(&writes.state), left, |state| {
            state.written != state.wanted
        })
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Settled::of(state.written == state.wanted, !state.failed)
}

#[cfg(test)]
pub fn forget() {
    STORE.with(|store| {
        store.loaded = false;
        store.id = None;
    });
}

pub fn window_icon(id: &str) -> Option<Arc<image::RgbaImage>> {
    let artwork = VARIANTS.iter().find(|variant| variant.id == id)?.artwork?;
    let decoded = image::load_from_memory_with_format(artwork, image::ImageFormat::Png).ok()?;
    Some(Arc::new(super::shrink_premultiplied(
        &decoded.to_rgba8(),
        WINDOW_ICON_PIXELS,
    )))
}

#[derive(Debug)]
pub enum Step {
    Nothing,
    Prepare(&'static str),
    Apply(Option<PreparedIcon>),
}

pub fn next_step(shown: &'static str) -> Step {
    let wanted = (shown != "default").then_some(shown);
    let (applied, refused) = STORE.with(|store| (store.applied, store.refused));
    if refused || applied == wanted {
        return Step::Nothing;
    }
    let Some(id) = wanted else {
        return Step::Apply(None);
    };
    let mut prepared = held(&PREPARED);
    match prepared.get_or_insert_with(HashMap::new).get(id) {
        Some(Some(icon)) if icon.taskbar_failed => {
            let icon = icon.clone();
            prepared.get_or_insert_with(HashMap::new).remove(id);
            Step::Apply(Some(icon))
        }
        Some(Some(icon)) => Step::Apply(Some(icon.clone())),
        Some(None) => Step::Nothing,
        None => Step::Prepare(id),
    }
}

pub fn prepare(id: &'static str, ready: impl FnOnce() + Send + 'static) {
    {
        let mut prepared = held(&PREPARED);
        let prepared = prepared.get_or_insert_with(HashMap::new);
        if prepared.contains_key(id) {
            return;
        }
        prepared.insert(id, None);
    }
    let scope = ControlScope::current();
    let dir = STORE.with(|store| store.dir.clone());
    let started = crate::counted::utility_under(
        "ardia-app-icon-prepare",
        crate::counted::token(),
        move || {
            let icon = window_icon(id).map(|image| backend::prepare(image, dir.as_ref(), id));
            {
                let mut prepared = held(&PREPARED);
                let prepared = prepared.get_or_insert_with(HashMap::new);
                match &icon {
                    Some(icon) => prepared.insert(id, Some(icon.clone())),
                    None => prepared.remove(id),
                };
            }
            match icon {
                Some(_) => scope.run(ready),
                None => log::warn!("[app-icon] couldn't prepare the {id} window icon"),
            }
        },
    );
    if let Err(problem) = started {
        log::warn!("[app-icon] couldn't prepare the {id} window icon: {problem}");
        held(&PREPARED).get_or_insert_with(HashMap::new).remove(id);
    }
}

pub fn record(shown: &'static str, taken: Option<bool>) -> bool {
    STORE.with(|store| {
        store.applied = (shown != "default").then_some(shown);
        let refused_now = taken == Some(false) && !store.refused;
        store.refused |= refused_now;
        refused_now
    })
}

pub fn apply_to_windows(cx: &mut gpui::App, again: impl FnOnce() + Send + 'static) {
    let shown = super::shown();
    match next_step(shown) {
        Step::Nothing => {}
        Step::Prepare(id) => prepare(id, again),
        Step::Apply(icon) => {
            backend::show_on_taskbar(icon.as_ref().and_then(|icon| icon.taskbar.clone()));
            if record(shown, cx.set_window_icon(icon.map(|icon| icon.image))) {
                ardia_telemetry::counts::count("app_icon_window_icon_refusals");
                cx.refresh_windows();
            }
        }
    }
}

#[cfg(test)]
pub fn hold_prepared(id: &'static str, icon: PreparedIcon) {
    held(&PREPARED)
        .get_or_insert_with(HashMap::new)
        .insert(id, Some(icon));
}

pub fn note() -> Option<&'static str> {
    STORE.with(|store| store.refused).then_some(REFUSED_NOTE)
}

pub fn apply(_id: &str, _picked: Option<&str>) {}

pub fn note_launch() {}

pub fn watch_icon_style() {}

pub fn announce(_id: &str) {}

pub fn icon_theme() -> Option<String> {
    None
}

pub fn bundle_icon_name() -> Option<String> {
    None
}

pub fn on_bundle(_shown: &str) -> Option<&'static str> {
    None
}

pub fn claim_dock_tile() -> bool {
    true
}

pub fn clear_engine_dock_tile_view() -> bool {
    false
}

pub fn show(_id: &str) {}

pub fn bundle_icon_png() -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
#[path = "desktop/tests.rs"]
mod tests;
