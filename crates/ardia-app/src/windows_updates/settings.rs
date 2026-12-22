use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, SyncSender};
use std::time::Duration;

use serde_json::Value;

pub const PREFS_FLUSH_AT_QUIT: Duration = Duration::from_secs(2);
const PREFS_FLUSH_WAIT: Duration = Duration::from_secs(5);
const PREFS_RETRY_AFTER: Duration = Duration::from_secs(1);
const MAX_PREFS_BYTES: u64 = 64 * 1024;

type SavedPrefs = serde_json::Map<String, Value>;

enum PrefWrite {
    Save(SavedPrefs),
    Flush(SyncSender<bool>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flushed {
    Saved,
    Refused,
    StillWriting,
}

pub struct Prefs {
    values: SavedPrefs,
    writer: Option<Sender<PrefWrite>>,
    unread: bool,
}

fn read_prefs(path: &Path) -> std::io::Result<SavedPrefs> {
    let read =
        ardia_fs::durable::read_recovering(path, MAX_PREFS_BYTES, crate::state_files::json_object)?;
    Ok(read
        .bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default())
}

struct PrefsFile {
    path: PathBuf,
    unread: bool,
    recovered: SavedPrefs,
}

impl PrefsFile {
    fn save(&mut self, changed: &SavedPrefs) -> std::io::Result<()> {
        if self.unread {
            self.recovered = read_prefs(&self.path)?;
            self.unread = false;
        }
        let mut values = self.recovered.clone();
        values.extend(changed.clone());
        ardia_fs::durable::replace(
            &self.path,
            Value::Object(values).to_string().as_bytes(),
            ardia_fs::durable::Options::PLAIN,
        )
    }
}

impl Prefs {
    pub fn open(path: Option<PathBuf>) -> Prefs {
        let read = path
            .as_deref()
            .map_or_else(|| Ok(SavedPrefs::new()), read_prefs);
        if let Err(problem) = &read {
            log::warn!("[updater] couldn't read the update settings: {problem}");
        }
        let unread = read.is_err();
        let writer = path.and_then(|path| {
            let mut file = PrefsFile {
                path,
                unread,
                recovered: SavedPrefs::new(),
            };
            spawn_writer(move |changed| file.save(changed), PREFS_RETRY_AFTER)
        });
        Prefs {
            values: read.unwrap_or_default(),
            writer,
            unread,
        }
    }

    pub fn string(&self, key: &str) -> Option<String> {
        match self.values.get(key)? {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    }

    pub fn is_unread(&self) -> bool {
        self.unread
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        self.values.get(key)?.as_bool()
    }

    pub fn set(&mut self, key: &str, value: Value) {
        if self.values.get(key) == Some(&value) {
            return;
        }
        self.values.insert(key.to_owned(), value);
        if let Some(writer) = &self.writer {
            writer.send(PrefWrite::Save(self.values.clone())).ok();
        }
    }

    pub fn flush(&self) -> Flushed {
        self.flush_within(PREFS_FLUSH_WAIT)
    }

    pub fn flush_within(&self, wait_at_most: Duration) -> Flushed {
        let Some(writer) = &self.writer else {
            return Flushed::Saved;
        };
        let (done, wait) = std::sync::mpsc::sync_channel(1);
        if writer.send(PrefWrite::Flush(done)).is_err() {
            return Flushed::Refused;
        }
        match wait.recv_timeout(wait_at_most) {
            Ok(true) => Flushed::Saved,
            Ok(false) | Err(RecvTimeoutError::Disconnected) => Flushed::Refused,
            Err(RecvTimeoutError::Timeout) => Flushed::StillWriting,
        }
    }
}

fn spawn_writer(
    mut save: impl FnMut(&SavedPrefs) -> std::io::Result<()> + Send + 'static,
    retry_after: Duration,
) -> Option<Sender<PrefWrite>> {
    let (writer, writes) = std::sync::mpsc::channel::<PrefWrite>();
    let started =
        crate::counted::utility_under("update-settings", crate::counted::token(), move || {
            let mut owed: Option<SavedPrefs> = None;
            let mut warned = false;
            let mut quitting = false;
            loop {
                let next = if owed.is_none() {
                    writes.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    writes.recv_timeout(retry_after)
                };
                if matches!(next, Err(RecvTimeoutError::Disconnected)) {
                    return;
                }
                let mut flushes = Vec::new();
                for write in next.into_iter().chain(writes.try_iter()) {
                    match write {
                        PrefWrite::Save(values) => owed = Some(values),
                        PrefWrite::Flush(done) => flushes.push(done),
                    }
                }
                if quitting {
                    owed = None;
                }
                let saved = match owed.as_ref().map(&mut save) {
                    Some(Err(problem)) => {
                        if !std::mem::replace(&mut warned, true) {
                            log::warn!("[updater] the update settings aren't saved yet: {problem}");
                        }
                        false
                    }
                    Some(Ok(())) | None => {
                        warned = false;
                        true
                    }
                };
                quitting |= !flushes.is_empty();
                if saved || quitting {
                    owed = None;
                }
                for done in flushes {
                    done.send(saved).ok();
                }
            }
        });
    match started {
        Ok(()) => Some(writer),
        Err(problem) => {
            log::warn!("[updater] the update settings can't be saved: {problem}");
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod unreadable {
    #[cfg(windows)]
    use std::fs::{File, OpenOptions};
    use std::path::Path;

    #[cfg(windows)]
    pub(crate) fn hold_unreadable(path: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_DELETE;
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_DELETE)
            .open(path)
            .unwrap()
    }

    #[cfg(windows)]
    pub(crate) fn let_read(held: File, _path: &Path) {
        drop(held);
    }

    #[cfg(unix)]
    pub(crate) fn hold_unreadable(path: &Path) -> std::fs::Permissions {
        use std::os::unix::fs::PermissionsExt;
        let readable = std::fs::metadata(path).unwrap().permissions();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        readable
    }

    #[cfg(unix)]
    pub(crate) fn let_read(readable: std::fs::Permissions, path: &Path) {
        std::fs::set_permissions(path, readable).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use parking_lot::Mutex;

    use super::super::PREFS_FILE;
    use super::unreadable::{hold_unreadable, let_read};
    use super::*;

    #[test]
    fn update_settings_are_written_off_the_caller_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        let mut prefs = Prefs::open(Some(path.clone()));
        assert_eq!(prefs.string("ACUpdateChannel"), None);
        for step in 0..50 {
            prefs.set("ACUpdateLastCheckMs", Value::from(step));
        }
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        prefs.set("SUEnableAutomaticChecks", Value::from(false));
        assert_eq!(
            prefs.flush(),
            Flushed::Saved,
            "every queued setting is saved before the flush returns"
        );
        let reopened = Prefs::open(Some(path.clone()));
        assert_eq!(
            reopened.string("ACUpdateChannel").as_deref(),
            Some("nightly")
        );
        assert_eq!(reopened.flag("SUEnableAutomaticChecks"), Some(false));
        assert_eq!(
            reopened.string("ACUpdateLastCheckMs").as_deref(),
            Some("49"),
            "the last write wins"
        );
        let left: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(
            left,
            vec![std::ffi::OsString::from(PREFS_FILE)],
            "no staging file is left behind"
        );
        std::fs::write(&path, b"[1, 2]").unwrap();
        assert_eq!(Prefs::open(Some(path)).string("ACUpdateChannel"), None);
    }

    #[test]
    fn a_backlog_of_update_settings_is_saved_once_as_its_newest_snapshot() {
        let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let saved = Arc::new(Mutex::new(Vec::<Value>::new()));
        let seen = saved.clone();
        let mut prefs = Prefs {
            values: serde_json::Map::new(),
            writer: spawn_writer(
                move |values| {
                    seen.lock().push(Value::Object(values.clone()));
                    entered_tx.send(()).ok();
                    release_rx.recv().ok();
                    Ok(())
                },
                PREFS_RETRY_AFTER,
            ),
            unread: false,
        };
        prefs.set("ACUpdateLastCheckMs", Value::from(0));
        entered_rx.recv().unwrap();
        for step in 1..50 {
            prefs.set("ACUpdateLastCheckMs", Value::from(step));
        }
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        assert_eq!(prefs.flush_within(Duration::from_secs(60)), Flushed::Saved);
        let saved = saved.lock();
        assert_eq!(
            saved.len(),
            2,
            "the writes queued behind a slow save collapse into one"
        );
        assert_eq!(
            saved[1],
            serde_json::json!({"ACUpdateLastCheckMs": 49, "ACUpdateChannel": "nightly"}),
            "only the newest snapshot is written"
        );
    }

    #[test]
    fn a_refused_save_is_tried_again_until_it_is_saved() {
        let (saved_tx, saved_rx) = std::sync::mpsc::channel();
        let mut refusals = 3;
        let mut prefs = Prefs {
            values: SavedPrefs::new(),
            writer: spawn_writer(
                move |values| {
                    if refusals > 0 {
                        refusals -= 1;
                        return Err(std::io::ErrorKind::PermissionDenied.into());
                    }
                    saved_tx.send(values.clone()).ok();
                    Ok(())
                },
                Duration::from_millis(1),
            ),
            unread: false,
        };
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        assert_eq!(
            saved_rx.recv_timeout(Duration::from_secs(60)).unwrap(),
            prefs.values
        );
    }

    #[test]
    fn a_save_never_writes_over_settings_it_cant_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        let before = br#"{"ACUpdateChannel":"nightly"}"#;
        std::fs::write(&path, before).unwrap();
        let held = hold_unreadable(&path);
        let mut file = PrefsFile {
            path: path.clone(),
            unread: true,
            recovered: SavedPrefs::new(),
        };
        let changed = SavedPrefs::from_iter([("flag".to_owned(), Value::from(true))]);
        assert!(file.save(&changed).is_err());
        let_read(held, &path);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        file.save(&changed).unwrap();
        let saved = Prefs::open(Some(path));
        assert_eq!(saved.string("ACUpdateChannel").as_deref(), Some("nightly"));
        assert_eq!(saved.flag("flag"), Some(true));
    }

    #[test]
    fn settings_that_couldnt_be_read_at_launch_are_never_replaced_by_the_next_change() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        std::fs::write(
            &path,
            br#"{"ACUpdateChannel": "nightly", "ACUpdateLastCheckMs": 1}"#,
        )
        .unwrap();
        let held = hold_unreadable(&path);
        let mut prefs = Prefs::open(Some(path.clone()));
        prefs.set("ACUpdateLastCheckMs", Value::from(2));
        let_read(held, &path);
        assert_eq!(prefs.flush(), Flushed::Saved);
        let reopened = Prefs::open(Some(path));
        assert_eq!(
            reopened.string("ACUpdateChannel").as_deref(),
            Some("nightly")
        );
        assert_eq!(reopened.string("ACUpdateLastCheckMs").as_deref(), Some("2"));
    }
}
