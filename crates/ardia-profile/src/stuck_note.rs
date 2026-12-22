#[cfg(test)]
mod tests;

use std::fs::{File, OpenOptions, remove_file};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use ardia_fs::fs_modes::UnixMode as _;
use ardia_fs::opened_file::{Links, read_regular};
use serde_json::{Map, Value, json};

use crate::freeze::fnv1a;
use crate::{record, report};

const FILE: &str = "freeze-note";
const MAX_BYTES: usize = 4_096;
const VERSION: &str = "$app_version";
const QUIT_WAIT: Duration = Duration::from_millis(500);

type Context = fn(&mut Map<String, Value>);

static DETAILS: OnceLock<(String, Context)> = OnceLock::new();
static KEEPER: Mutex<Keeper> = Mutex::new(Keeper::EMPTY);
static ON_DISK: Mutex<bool> = Mutex::new(false);
static GONE: Condvar = Condvar::new();

struct Keeper {
    path: Option<PathBuf>,
    noted: Option<(u64, File)>,
    left: Option<Note>,
}

#[derive(Debug, PartialEq)]
struct Note {
    epoch: String,
    fields: Map<String, Value>,
}

impl Keeper {
    const EMPTY: Self = Self {
        path: None,
        noted: None,
        left: None,
    };

    fn discard(&mut self) {
        let Some((_, file)) = self.noted.take() else {
            return;
        };
        let _ = file.set_len(0);
        drop(file);
        if let Some(path) = &self.path {
            let _ = remove_file(path);
        }
        set_on_disk(false);
    }
}

fn keeper() -> MutexGuard<'static, Keeper> {
    KEEPER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn set_on_disk(on: bool) {
    *ON_DISK.lock().unwrap_or_else(PoisonError::into_inner) = on;
    GONE.notify_all();
}

pub fn set_freeze_details(app_version: String, context: Context) {
    let _ = DETAILS.set((app_version, context));
    crate::wake_reporter();
}

pub(crate) fn launched(data_dir: &Path) {
    *keeper() = Keeper {
        path: Some(data_dir.join(FILE)),
        ..Keeper::EMPTY
    };
}

pub(crate) fn collect() {
    let mut keeper = keeper();
    let Some(path) = &keeper.path else {
        return;
    };
    let left = read(path);
    let removed = remove_file(path).is_ok();
    keeper.left = left.filter(|_| removed);
}

pub(crate) fn take_left(epoch: &str) -> Option<Map<String, Value>> {
    DETAILS.get()?;
    let left = keeper().left.take()?;
    (left.epoch == epoch).then_some(left.fields)
}

pub(crate) fn settle(sharing: Option<(&str, Duration)>) {
    let mut keeper = keeper();
    let Some(path) = keeper.path.clone() else {
        return;
    };
    let Some(((epoch, uptime), hang)) = sharing.zip(record::stuck()) else {
        keeper.discard();
        return;
    };
    if matches!(keeper.noted, Some((at_ns, _)) if at_ns == hang.at_ns) {
        return;
    }
    keeper.discard();
    let Some((version, context)) = DETAILS.get() else {
        return;
    };
    let mut fields = report::freeze_event(&hang, uptime);
    context(&mut fields);
    fields.insert(VERSION.into(), version.as_str().into());
    let Some(text) = encode(epoch, &fields) else {
        return;
    };
    set_on_disk(true);
    if crate::STOPPING.load(Ordering::SeqCst) {
        set_on_disk(false);
        return;
    }
    match write(&path, &text) {
        Ok(file) => keeper.noted = Some((hang.at_ns, file)),
        Err(problem) => {
            log::debug!("the freeze note wasn't written: {problem}");
            set_on_disk(false);
        }
    }
}

pub(crate) fn close() {
    keeper().discard();
}

pub(crate) fn wait_until_gone() {
    let on_disk = ON_DISK.lock().unwrap_or_else(PoisonError::into_inner);
    drop(GONE.wait_timeout_while(on_disk, QUIT_WAIT, |on_disk| *on_disk));
}

fn write(path: &Path, text: &str) -> std::io::Result<File> {
    let _ = remove_file(path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .unix_mode(0o600)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    Ok(file)
}

fn read(path: &Path) -> Option<Note> {
    let bytes = read_regular(path, MAX_BYTES as u64, Links::Refuse)?;
    decode(std::str::from_utf8(&bytes).ok()?)
}

fn encode(epoch: &str, fields: &Map<String, Value>) -> Option<String> {
    let body = json!({ "epoch": epoch, "fields": fields }).to_string();
    let text = format!("{:08x}\n{body}", fnv1a(&body));
    (text.len() <= MAX_BYTES).then_some(text)
}

fn decode(text: &str) -> Option<Note> {
    let (sum, body) = text.split_once('\n')?;
    if sum != format!("{:08x}", fnv1a(body)) {
        return None;
    }
    let mut note: Map<String, Value> = serde_json::from_str(body).ok()?;
    match (note.remove("epoch")?, note.remove("fields")?) {
        (Value::String(epoch), Value::Object(fields)) if fields.contains_key(VERSION) => {
            Some(Note { epoch, fields })
        }
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    *keeper() = Keeper::EMPTY;
    set_on_disk(false);
}

#[cfg(test)]
pub(crate) fn details_for_tests() {
    set_freeze_details("0.9.0".to_owned(), |fields| {
        fields.insert("layout".into(), "top".into());
    });
}

#[cfg(test)]
pub(crate) fn on_disk() -> Option<(String, Map<String, Value>)> {
    let note = read(keeper().path.as_deref()?)?;
    Some((note.epoch, note.fields))
}
