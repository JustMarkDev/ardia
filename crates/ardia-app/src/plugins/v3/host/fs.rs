use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use ardia_shell::{HostModule, Signature};
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{PluginCtx, STOPPED, number_arg, options_arg, text_arg};
use crate::folder_watch::FolderWatcher;

pub type Snapshot = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;

pub const MODULE: &str = "ardia/fs";
pub const MAX_READ_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_LISTED: usize = 10_000;
pub const MAX_WATCHES: usize = 32;
pub const MAX_WATCHED_ENTRIES: usize = 4096;

fn expand_path(ctx: &PluginCtx, raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.len() > 4096 || raw.contains('\0') {
        return Err("a path must be 1 to 4096 bytes".into());
    }
    if raw == "~" || raw.starts_with("~/") {
        let home = crate::plugins::folders::home_dir().ok_or("there's no home folder")?;
        Ok(home.join(raw.trim_start_matches('~').trim_start_matches('/')))
    } else {
        let given = PathBuf::from(raw);
        if given.is_absolute() {
            Ok(given)
        } else {
            Ok(ctx.storage_dir.join(given))
        }
    }
}

pub fn resolve(ctx: &PluginCtx, raw: &str) -> Result<PathBuf, String> {
    expand_path(ctx, raw)
}

fn io_error(path: &Path, error: std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

fn millis(time: std::io::Result<SystemTime>) -> Value {
    time.ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(Value::Null, |since| json!(since.as_millis() as u64))
}

pub fn stat(path: &Path) -> Result<Value, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|error| io_error(path, error))?;
    let kind = if meta.is_symlink() {
        "symlink"
    } else if meta.is_dir() {
        "directory"
    } else if meta.is_file() {
        "file"
    } else {
        "other"
    };
    Ok(json!({
        "kind": kind,
        "size": meta.len(),
        "modified": millis(meta.modified()),
        "created": millis(meta.created()),
        "readonly": meta.permissions().readonly(),
    }))
}

fn read_file(file: std::fs::File, path: &Path, encoding: &str, cap: u64) -> Result<Value, String> {
    use std::io::Read as _;
    let too_big = || {
        format!(
            "{} is over {} MB",
            path.display(),
            cap.div_ceil(1024 * 1024)
        )
    };
    let meta = file.metadata().map_err(|error| io_error(path, error))?;
    if !meta.is_file() {
        return Err(format!("{} isn't a regular file", path.display()));
    }
    if meta.len() > cap {
        return Err(too_big());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(path, error))?;
    if bytes.len() as u64 > cap {
        return Err(too_big());
    }
    match encoding {
        "base64" => Ok(Value::String(
            base64::engine::general_purpose::STANDARD.encode(bytes),
        )),
        _ => Ok(Value::String(String::from_utf8_lossy(&bytes).into_owned())),
    }
}

pub fn read(path: &Path, encoding: &str) -> Result<Value, String> {
    read_capped(path, encoding, MAX_READ_BYTES)
}

fn read_capped(path: &Path, encoding: &str, cap: u64) -> Result<Value, String> {
    use crate::fs_modes::OpenFlags as _;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .open_flags(crate::fs_modes::NO_WAIT)
        .open(path)
        .map_err(|error| io_error(path, error))?;
    read_file(file, path, encoding, cap)
}

fn decode_write_bytes(data: &str, encoding: &str) -> Result<Vec<u8>, String> {
    match encoding {
        "base64" => base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| "data isn't base64".to_owned()),
        _ => Ok(data.as_bytes().to_vec()),
    }
}

fn write_bytes(mut file: std::fs::File, path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    file.write_all(bytes).map_err(|error| io_error(path, error))
}

pub fn write(path: &Path, data: &str, encoding: &str, append: bool) -> Result<(), String> {
    let bytes = decode_write_bytes(data, encoding)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(path)
        .map_err(|error| io_error(path, error))?;
    write_bytes(file, path, &bytes)
}

fn remove_path(path: &Path, recursive: bool) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|error| io_error(path, error))?;
    if meta.is_dir() {
        if recursive {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_dir(path)
        }
    } else {
        std::fs::remove_file(path)
    }
    .map_err(|error| io_error(path, error))
}

pub fn list(path: &Path) -> Result<Value, String> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(path).map_err(|error| io_error(path, error))? {
        if out.len() >= MAX_LISTED {
            break;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let kind = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => "symlink",
            Ok(kind) if kind.is_dir() => "directory",
            Ok(kind) if kind.is_file() => "file",
            _ => "other",
        };
        out.push(json!({ "name": entry.file_name().to_string_lossy(), "kind": kind }));
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(Value::Array(out))
}

fn snapshot(path: &Path) -> Snapshot {
    let mut seen = Snapshot::new();
    let mut note = |path: PathBuf| {
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            seen.insert(path, (meta.len(), meta.modified().ok()));
        }
    };
    note(path.to_path_buf());
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten().take(MAX_WATCHED_ENTRIES) {
            note(entry.path());
        }
    }
    seen
}

pub fn changes(before: &Snapshot, after: &Snapshot) -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();
    for (path, stamp) in after {
        match before.get(path) {
            None => out.push((path.clone(), "created")),
            Some(old) if old != stamp => out.push((path.clone(), "modified")),
            Some(_) => {}
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            out.push((path.clone(), "removed"));
        }
    }
    out
}

#[cfg(not(target_os = "macos"))]
fn coalesced(scan: crate::folder_watch::OnChange) -> Result<crate::folder_watch::OnChange, String> {
    let (send, recv) =
        std::sync::mpsc::sync_channel::<std::sync::Weak<crate::folder_watch::OnChange>>(1);
    let scan = Arc::new(scan);
    crate::counted::thread_under("ardia-plugin-fs-scan", crate::counted::token(), move || {
        while let Ok(weak) = recv.recv() {
            let Some(scan) = weak.upgrade() else { break };
            scan(Vec::new());
        }
    })
    .map_err(|error| error.to_string())?;
    Ok(Box::new(move |_| {
        let _ = send.try_send(Arc::downgrade(&scan));
    }))
}

fn watch_path(
    path: PathBuf,
    emit: impl Fn(PathBuf, &'static str) + Send + Sync + 'static,
) -> Result<FolderWatcher, String> {
    let root = path
        .to_str()
        .ok_or("the watch path must be UTF-8")?
        .to_owned();
    let baseline = Arc::new(Mutex::new(Snapshot::new()));
    let previous = Arc::clone(&baseline);
    let mut initial = baseline.lock();
    let watched = path.clone();
    let scan: crate::folder_watch::OnChange = Box::new(move |_| {
        let changed = {
            let mut before = previous.lock();
            let after = snapshot(&watched);
            let changed = changes(&before, &after);
            *before = after;
            changed
        };
        for (path, kind) in changed {
            emit(path, kind);
        }
    });
    #[cfg(not(target_os = "macos"))]
    let scan = coalesced(scan)?;
    let watcher = FolderWatcher::with_latency(Duration::from_millis(100), scan);
    watcher.watch(vec![root]);
    *initial = snapshot(&path);
    drop(initial);
    if !watcher.watching() {
        return Err("couldn't watch the path for changes".into());
    }
    Ok(watcher)
}

#[derive(Default)]
struct Watches {
    next: AtomicU64,
    live: Mutex<BTreeMap<u64, FolderWatcher>>,
}

fn watch(ctx: &Arc<PluginCtx>, watches: &Arc<Watches>, path: PathBuf) -> Result<Value, String> {
    let mut live = watches.live.lock();
    if !ctx.alive() {
        return Err(STOPPED.into());
    }
    if live.len() >= MAX_WATCHES {
        return Err(format!("a plugin watches at most {MAX_WATCHES} paths"));
    }
    let id = watches.next.fetch_add(1, Ordering::Relaxed) + 1;
    let ctx = Arc::downgrade(ctx);
    let watcher = watch_path(path, move |changed, kind| {
        if let Some(ctx) = ctx.upgrade() {
            ctx.emit(
                MODULE,
                "changed",
                &json!({ "id": id, "path": changed.to_string_lossy(), "kind": kind }),
            );
        }
    })?;
    live.insert(id, watcher);
    Ok(json!(id))
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let watches = Arc::new(Watches::default());
    {
        let watches = Arc::clone(&watches);
        ctx.teardown.on_close(Box::new(move || {
            let live = std::mem::take(&mut *watches.live.lock());
            for watcher in live.into_values() {
                watcher.stop();
            }
        }));
    }
    let path_call =
        |ctx: &Arc<PluginCtx>, run: fn(&PluginCtx, PathBuf, &[Value]) -> Result<Value, String>| {
            let ctx = Arc::clone(ctx);
            move |args: Vec<Value>, responder: ardia_shell::Responder| {
                ctx.io(responder, move |ctx| {
                    let path = resolve(ctx, &text_arg(&args, 0, "path")?)?;
                    run(ctx, path, &args)
                });
            }
        };
    let watch_ctx = Arc::clone(ctx);
    let paths_ctx = Arc::clone(ctx);
    let watch_set = Arc::clone(&watches);
    let unwatch_set = Arc::clone(&watches);
    HostModule::new(MODULE)
        .doc("Reads and writes files with your account's access.")
        .sync_fn(
            "paths",
            Signature::new().returns(
                "{ storageDir: string; pluginDir: string; homeDir: string | null; dataDir: string | null; configDir: string | null }",
            ),
            move |_| {
                let data_dir = paths_ctx
                    .storage_dir
                    .parent()
                    .and_then(Path::parent)
                    .map(|path| path.to_string_lossy().into_owned());
                let config_dir = Some(paths_ctx.config_dir.to_string_lossy().into_owned());
                let home_dir = crate::plugins::folders::home_dir()
                    .map(|path| path.to_string_lossy().into_owned());
                paths_ctx.audit.record("fs", "paths");
                Ok(json!({
                    "storageDir": paths_ctx.storage_dir.to_string_lossy(),
                    "pluginDir": paths_ctx.dir.to_string_lossy(),
                    "homeDir": home_dir,
                    "dataDir": data_dir,
                    "configDir": config_dir,
                }))
            },
        )
        .async_fn(
            "readText",
            Signature::new().param("path", "string").returns("string"),
            path_call(ctx, |ctx, path, _| {
                ctx.audit.record("fs", &format!("read {}", path.display()));
                read(&path, "utf8")
            }),
        )
        .async_fn(
            "readBase64",
            Signature::new().param("path", "string").returns("string"),
            path_call(ctx, |ctx, path, _| {
                ctx.audit.record("fs", &format!("readBase64 {}", path.display()));
                read(&path, "base64")
            }),
        )
        .async_fn(
            "writeText",
            Signature::new()
                .param("path", "string")
                .param("text", "string")
                .param("options", "{ append?: boolean }")
                .returns("void"),
            path_call(ctx, |ctx, path, args| {
                ctx.audit.record("fs", &format!("write {}", path.display()));
                let append = options_arg(args, 2)
                    .get("append")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let text = text_arg(args, 1, "text")?;
                write(&path, &text, "utf8", append).map(|()| Value::Null)
            }),
        )
        .async_fn(
            "writeBase64",
            Signature::new()
                .param("path", "string")
                .param("data", "string")
                .returns("void"),
            path_call(ctx, |_ctx, path, args| {
                let data = text_arg(args, 1, "data")?;
                write(&path, &data, "base64", false).map(|()| Value::Null)
            }),
        )
        .async_fn(
            "stat",
            Signature::new().param("path", "string").returns(
                "{ kind: string; size: number; modified: number | null; created: number | null; readonly: boolean }",
            ),
            path_call(ctx, |_ctx, path, _| stat(&path)),
        )
        .async_fn(
            "exists",
            Signature::new().param("path", "string").returns("boolean"),
            path_call(ctx, |_ctx, path, _| {
                Ok(Value::Bool(std::fs::symlink_metadata(&path).is_ok()))
            }),
        )
        .async_fn(
            "readDir",
            Signature::new()
                .param("path", "string")
                .returns("{ name: string; kind: string }[]"),
            path_call(ctx, |_ctx, path, _| list(&path)),
        )
        .async_fn(
            "mkdir",
            Signature::new()
                .param("path", "string")
                .param("options", "{ recursive?: boolean }")
                .returns("void"),
            path_call(ctx, |_ctx, path, args| {
                let recursive = options_arg(args, 1)
                    .get("recursive")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let result = if recursive {
                    std::fs::create_dir_all(&path)
                } else {
                    std::fs::create_dir(&path)
                };
                result.map_err(|error| io_error(&path, error)).map(|()| Value::Null)
            }),
        )
        .async_fn(
            "remove",
            Signature::new()
                .param("path", "string")
                .param("options", "{ recursive?: boolean }")
                .returns("void"),
            path_call(ctx, |_ctx, path, args| {
                let recursive = options_arg(args, 1)
                    .get("recursive")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                remove_path(&path, recursive).map(|()| Value::Null)
            }),
        )
        .async_fn(
            "rename",
            Signature::new()
                .param("from", "string")
                .param("to", "string")
                .returns("void"),
            path_call(ctx, |ctx, from, args| {
                let to = resolve(ctx, &text_arg(args, 1, "to")?)?;
                std::fs::rename(&from, &to)
                    .map_err(|error| io_error(&from, error))
                    .map(|()| Value::Null)
            }),
        )
        .async_fn(
            "watch",
            Signature::new().param("path", "string").returns("number"),
            move |args, responder| {
                let watches = Arc::clone(&watch_set);
                watch_ctx.io(responder, move |ctx| {
                    let path = resolve(ctx, &text_arg(&args, 0, "path")?)?;
                    watch(ctx, &watches, path)
                });
            },
        )
        .sync_fn(
            "unwatch",
            Signature::new().param("id", "number").returns("boolean"),
            move |args| {
                let id = number_arg(&args, 0, "id")?;
                let watcher = unwatch_set.live.lock().remove(&id);
                if let Some(watcher) = &watcher {
                    watcher.stop();
                }
                Ok(Value::Bool(watcher.is_some()))
            },
        )
        .event(
            "changed",
            "{ id: number; path: string; kind: \"created\" | \"modified\" | \"removed\" }",
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_writes_and_listings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        write(&file, "hello", "utf8", false).unwrap();
        write(&file, " world", "utf8", true).unwrap();
        assert_eq!(read(&file, "utf8").unwrap(), json!("hello world"));
        assert_eq!(read(&file, "base64").unwrap(), json!("aGVsbG8gd29ybGQ="));
        write(&dir.path().join("b.bin"), "AAEC", "base64", false).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("b.bin")).unwrap(),
            vec![0, 1, 2]
        );
        let bin = dir.path().join("guarded.bin");
        write(&bin, "AAEC", "base64", false).unwrap();
        assert!(write(&bin, "not base64!!!", "base64", false).is_err());
        assert_eq!(
            std::fs::read(&bin).unwrap(),
            vec![0, 1, 2],
            "invalid base64 must not truncate an existing file"
        );
        assert!(
            write(
                &dir.path().join("never.bin"),
                "not base64!!!",
                "base64",
                false
            )
            .is_err()
        );
        assert!(
            !dir.path().join("never.bin").exists(),
            "invalid base64 must not create a new file"
        );
        let listed = list(dir.path()).unwrap();
        assert_eq!(listed[0]["name"], "a.txt");
        assert_eq!(stat(&file).unwrap()["kind"], "file");
        assert!(stat(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn reads_stop_at_the_cap_and_refuse_anything_but_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("big.txt");
        std::fs::write(&file, vec![b'a'; 64]).unwrap();
        assert_eq!(
            read_capped(&file, "utf8", 64).unwrap(),
            json!("a".repeat(64))
        );
        let refused = read_capped(&file, "utf8", 63).unwrap_err();
        assert!(refused.contains("is over"), "{refused}");
        assert!(read(dir.path(), "utf8").is_err());
        #[cfg(unix)]
        {
            let folder = read(dir.path(), "utf8").unwrap_err();
            assert!(folder.contains("isn't a regular file"), "{folder}");
            let endless = read(Path::new("/dev/zero"), "utf8").unwrap_err();
            assert!(endless.contains("isn't a regular file"), "{endless}");
            let fifo = dir.path().join("pipe");
            let name = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            let piped = read(&fifo, "utf8").unwrap_err();
            assert!(piped.contains("isn't a regular file"), "{piped}");
        }
    }

    #[test]
    fn snapshots_report_created_modified_and_removed_entries() {
        let dir = tempfile::tempdir().unwrap();
        let before = snapshot(dir.path());
        std::fs::write(dir.path().join("x"), "1").unwrap();
        let after = snapshot(dir.path());
        let found = changes(&before, &after);
        assert!(
            found
                .iter()
                .any(|(path, kind)| path.ends_with("x") && *kind == "created")
        );
        std::fs::remove_file(dir.path().join("x")).unwrap();
        let gone = snapshot(dir.path());
        assert!(
            changes(&after, &gone)
                .iter()
                .any(|(path, kind)| path.ends_with("x") && *kind == "removed")
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn changes_during_a_scan_queue_one_trailing_scan() {
        let (started, scans) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let resume = Mutex::new(resume);
        let wait = Duration::from_secs(5);
        let changed = coalesced(Box::new(move |_| {
            started.send(()).unwrap();
            resume.lock().recv_timeout(wait).unwrap();
        }))
        .unwrap();
        changed(Vec::new());
        scans.recv_timeout(wait).unwrap();
        for _ in 0..1000 {
            changed(Vec::new());
        }
        release.send(()).unwrap();
        scans.recv_timeout(wait).unwrap();
        drop(changed);
        release.send(()).unwrap();
        assert_eq!(
            scans.recv_timeout(wait),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn native_watch_reports_file_and_directory_changes_and_stops() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("watched");
        std::fs::write(&file, "before").unwrap();
        for path in [dir.path(), file.as_path()] {
            let (send, recv) = std::sync::mpsc::channel();
            let watcher = watch_path(path.to_owned(), move |changed, kind| {
                let _ = send.send((changed, kind));
            })
            .unwrap();
            let next = if path == file { "after again" } else { "after" };
            std::fs::write(&file, next).unwrap();
            let until = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let (changed, kind) = recv
                    .recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
                    .unwrap();
                if changed == file {
                    assert_eq!(kind, "modified");
                    break;
                }
            }
            watcher.stop();
            assert!(!watcher.watching());
        }
    }
}
