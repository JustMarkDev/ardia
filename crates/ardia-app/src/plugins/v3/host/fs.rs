mod scan;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use ardia_shell::{HostModule, Signature};
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::super::ui::{FileDialog, UiOp};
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
    let scan = scan::for_watcher(scan)?;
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

pub(super) fn regular_file(path: &Path) -> Result<(std::fs::File, u64), String> {
    use crate::fs_modes::OpenFlags as _;
    let file = std::fs::File::options()
        .read(true)
        .open_flags(crate::fs_modes::NO_WAIT)
        .open(path)
        .map_err(|e| io_error(path, e))?;
    let meta = file.metadata().map_err(|e| io_error(path, e))?;
    if !meta.is_file() {
        return Err("expected a regular file".into());
    }
    Ok((file, meta.len()))
}

fn interactive(ctx: &PluginCtx) -> bool {
    !cfg!(test) && !ctx.isolated && std::env::var_os("ARDIA_BACKGROUND").is_none()
}

fn dialog(ctx: &Arc<PluginCtx>, save: bool, args: &[Value], reply: ardia_shell::Responder) {
    if !ctx.alive() {
        return reply.reject(STOPPED);
    }
    ardia_telemetry::counts::count(if save {
        "plugin_v3_save_file"
    } else {
        "plugin_v3_pick_file"
    });
    let request = match FileDialog::parse(save, args) {
        Ok(request) => request,
        Err(error) => {
            ardia_telemetry::counts::count("plugin_v3_file_dialog_refused");
            return reply.reject(error);
        }
    };
    if !interactive(ctx) {
        return reply.resolve(request.cancel());
    }
    ctx.audit
        .record("fs", if save { "saveFile" } else { "pickFile" });
    ctx.ui
        .send(UiOp::FileDialog(request, Some(Arc::downgrade(ctx)), reply));
}

fn print_file(ctx: &PluginCtx, args: &[Value]) -> Result<Value, String> {
    let path = resolve(ctx, &text_arg(args, 0, "path")?)?;
    let (file, _) = regular_file(&path)?;
    if !interactive(ctx) || !ctx.alive() {
        return Ok(json!({"ok": false}));
    }
    ctx.audit.record("fs", &format!("print {}", path.display()));
    #[cfg(unix)]
    let ok = {
        use std::process::{Command, Stdio};
        let mut child = None;
        let mut last_error = None;
        for program in ["/usr/bin/lpr", "/usr/bin/lp", "lpr", "lp"] {
            let input = file.try_clone().map_err(|e| e.to_string())?;
            let mut command = Command::new(program);
            command
                .stdin(input)
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            match crate::spawn::spawn(&mut command) {
                Ok(spawned) => {
                    child = Some(spawned);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    last_error = Some(error);
                }
                Err(error) => return Err(error.to_string()),
            }
        }
        drop(file);
        let Some(mut child) = child else {
            return Err(last_error
                .map(|e| e.to_string())
                .unwrap_or_else(|| "no print command found".into()));
        };
        let until = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status.success();
            }
            if !ctx.alive() || std::time::Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    #[cfg(windows)]
    let ok = {
        use std::os::windows::ffi::OsStrExt as _;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        drop(file);
        let verb: Vec<u16> = "print".encode_utf16().chain([0]).collect();
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        result as isize > 32
    };
    Ok(json!({"ok":ok}))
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
    let print_ctx = Arc::clone(ctx);
    let pick_ctx = Arc::clone(ctx);
    let save_ctx = Arc::clone(ctx);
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
            "pickFile",
            Signature::new().opt_param("options", "{ title?: string; extensions?: string[]; multiple?: boolean }").returns("string[]"),
            move |args, reply| dialog(&pick_ctx, false, &args, reply),
        )
        .async_fn(
            "saveFile",
            Signature::new().opt_param("options", "{ title?: string; defaultName?: string; extensions?: string[] }").returns("string | null"),
            move |args, reply| dialog(&save_ctx, true, &args, reply),
        )
        .async_fn(
            "printFile",
            Signature::new().param("path", "string").returns("{ ok: boolean }"),
            move |args, reply| print_ctx.document_io("plugin_v3_print_file", reply, move |ctx| print_file(ctx, &args)),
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
