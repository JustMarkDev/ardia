#[cfg(unix)]
#[path = "process_unix.rs"]
pub mod os;
#[cfg(windows)]
#[path = "process_windows.rs"]
pub mod os;
#[cfg(not(any(unix, windows)))]
pub mod os {
    use std::io::{Read, Write};
    use std::path::Path;

    pub struct Launch<'a> {
        pub program: &'a Path,
        pub args: &'a [String],
        pub cwd: Option<&'a Path>,
        pub env: &'a [(String, String)],
        pub pty: Option<(u16, u16)>,
    }

    pub struct Tree;

    impl Tree {
        pub fn terminate(&self) {}
        pub fn kill(&self) {}
        pub fn wait(&self) -> (Option<i32>, Option<i32>) {
            (None, None)
        }
        pub fn exited(&self) -> bool {
            true
        }
        pub fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
            Err("subprocesses aren't supported on this platform".into())
        }
    }

    #[derive(Clone, Default)]
    pub struct StdinWaker;

    impl StdinWaker {
        pub fn wake(&self) {}
    }

    pub struct Spawned {
        pub pid: u32,
        pub stdin: Option<Box<dyn Write + Send>>,
        pub stdin_closed: std::sync::Arc<std::sync::atomic::AtomicBool>,
        pub stdin_waker: StdinWaker,
        pub stdout: Box<dyn Read + Send>,
        pub stderr: Option<Box<dyn Read + Send>>,
        pub tree: Tree,
    }

    pub fn spawn(_launch: &Launch<'_>) -> Result<Spawned, String> {
        Err("subprocesses aren't supported on this platform".into())
    }

    pub fn login_path() -> Option<String> {
        std::env::var("PATH").ok()
    }

    pub fn is_executable(_path: &Path) -> bool {
        false
    }

    pub const PATH_SEPARATOR: char = ':';

    pub fn extensions(_command: &str) -> Vec<String> {
        vec![String::new()]
    }
}

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_shell::{HostModule, Signature};
use parking_lot::{Condvar, Mutex};
use serde_json::{Map, Value, json};

use super::{PluginCtx, STOPPED, number_arg, options_arg, text_arg};
use ardia_telemetry::plugins_v3::{Event, Failure};

pub const MODULE: &str = "ardia/process";
pub const MAX_PROCESSES: usize = 32;
pub const MAX_ARGS: usize = 1024;
pub const MAX_ARG_BYTES: usize = 128 * 1024;
pub const MAX_ENV: usize = 256;
pub const CHUNK_BYTES: usize = 64 * 1024;
pub const TERMINATE_GRACE: Duration = Duration::from_millis(1500);
pub const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(2);
pub const PTY_STDIN: &str =
    "closeStdin isn't supported on PTY processes; write \\u0004 or kill the process";

pub fn decode(carry: &mut Vec<u8>, chunk: &[u8]) -> String {
    carry.extend_from_slice(chunk);
    match std::str::from_utf8(carry) {
        Ok(text) => {
            let out = text.to_owned();
            carry.clear();
            out
        }
        Err(error) if error.error_len().is_none() => {
            let valid = error.valid_up_to();
            let out = String::from_utf8_lossy(&carry[..valid]).into_owned();
            carry.drain(..valid);
            out
        }
        Err(_) => {
            let out = String::from_utf8_lossy(carry).into_owned();
            carry.clear();
            out
        }
    }
}

pub fn search_path() -> String {
    os::login_path()
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default()
}

pub fn resolve_program(command: &str, path: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if command.is_empty() || command.contains('\0') {
        return None;
    }
    let explicit = command.contains('/') || (cfg!(windows) && command.contains('\\'));
    if explicit {
        let given = PathBuf::from(command);
        let full = match cwd {
            Some(cwd) if given.is_relative() => cwd.join(given),
            _ => given,
        };
        return os::extensions(command)
            .iter()
            .map(|extension| {
                let mut named = full.clone().into_os_string();
                named.push(extension);
                PathBuf::from(named)
            })
            .find(|candidate| os::is_executable(candidate));
    }
    let extensions = os::extensions(command);
    path.split(os::PATH_SEPARATOR)
        .filter(|dir| !dir.is_empty())
        .flat_map(|dir| {
            extensions
                .iter()
                .map(move |extension| Path::new(dir).join(format!("{command}{extension}")))
        })
        .find(|candidate| os::is_executable(candidate))
}

type StdinPipe = Option<Box<dyn Write + Send>>;

struct ProcessSlot(Arc<AtomicUsize>);

impl Drop for ProcessSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Proc {
    id: u64,
    pid: u32,
    command: String,
    tree: os::Tree,
    stdin: Mutex<StdinPipe>,
    stdin_closed: Arc<AtomicBool>,
    stdin_waker: os::StdinWaker,
    pty: bool,
    ended: Mutex<bool>,
    ending: Condvar,
    _slot: Option<ProcessSlot>,
}

impl Proc {
    fn write_stdin(&self, data: &str) -> Result<Value, String> {
        let mut stdin = self.stdin.lock();
        if self.stdin_closed.load(Ordering::SeqCst) {
            stdin.take();
            return Err("its stdin is closed".into());
        }
        let Some(pipe) = stdin.as_mut() else {
            return Err("its stdin is closed".into());
        };
        let written = pipe.write_all(data.as_bytes()).and_then(|()| pipe.flush());
        self.release_stdin(stdin);
        written
            .map(|()| Value::Null)
            .map_err(|error| format!("couldn't write to it: {error}"))
    }

    fn release_stdin(&self, mut stdin: parking_lot::MutexGuard<'_, StdinPipe>) {
        if self.stdin_closed.load(Ordering::SeqCst) {
            stdin.take();
        }
        drop(stdin);
        self.drop_stdin_if_closed();
    }

    fn drop_stdin_if_closed(&self) -> bool {
        std::sync::atomic::fence(Ordering::SeqCst);
        if !self.stdin_closed.load(Ordering::SeqCst) {
            return true;
        }
        match self.stdin.try_lock() {
            Some(mut stdin) => {
                stdin.take();
                true
            }
            None => false,
        }
    }

    fn close_stdin(&self) -> bool {
        let was_open = !self.stdin_closed.swap(true, Ordering::SeqCst);
        if !self.drop_stdin_if_closed() {
            self.stdin_waker.wake();
        }
        was_open
    }

    fn mark_ended(&self) {
        *self.ended.lock() = true;
        self.ending.notify_all();
    }

    fn wait_ended(&self, deadline: Instant) {
        let mut ended = self.ended.lock();
        while !*ended && !self.ending.wait_until(&mut ended, deadline).timed_out() {}
    }
}

#[derive(Default)]
pub struct Table {
    next: Arc<AtomicU64>,
    running: Arc<AtomicUsize>,
    live: Mutex<HashMap<u64, Arc<Proc>>>,
}

impl Table {
    fn new(next: Arc<AtomicU64>, running: Arc<AtomicUsize>) -> Self {
        Self {
            next,
            running,
            live: Mutex::new(HashMap::new()),
        }
    }

    fn claim_slot(&self) -> Option<ProcessSlot> {
        self.running
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < MAX_PROCESSES).then_some(current + 1)
            })
            .ok()
            .map(|_| ProcessSlot(Arc::clone(&self.running)))
    }

    pub fn stop_all(&self, grace: Duration) -> usize {
        let procs: Vec<Arc<Proc>> = self.live.lock().drain().map(|(_, proc)| proc).collect();
        if procs.is_empty() {
            return 0;
        }
        for proc in &procs {
            proc.tree.terminate();
            proc.close_stdin();
        }
        let deadline = Instant::now() + grace;
        for proc in &procs {
            proc.wait_ended(deadline);
        }
        for proc in &procs {
            proc.tree.kill();
        }
        ardia_telemetry::plugins_v3::note_many(Event::ProcessTreeKilled, procs.len() as u64);
        procs.len()
    }
}

struct Request {
    command: String,
    args: Vec<String>,
    cwd: Option<PathBuf>,
    env: Vec<(String, String)>,
    pty: Option<(u16, u16)>,
}

fn dimension(options: &Map<String, Value>, key: &str, fallback: u16) -> Result<u16, String> {
    match options.get(key) {
        None => Ok(fallback),
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=1000).contains(n))
            .map(|n| n as u16)
            .ok_or_else(|| format!("{key} must be 1 to 1000")),
    }
}

fn request(ctx: &PluginCtx, args: &[Value]) -> Result<Request, String> {
    let command = text_arg(args, 0, "command")?;
    let list = match args.get(1) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) if items.len() <= MAX_ARGS => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .ok_or("args must be strings")?,
        Some(_) => return Err(format!("args must be a list of at most {MAX_ARGS} strings")),
    };
    if list.iter().map(String::len).sum::<usize>() > MAX_ARG_BYTES
        || list.iter().any(|arg| arg.contains('\0'))
    {
        return Err("args are too long or hold a NUL".into());
    }
    let options = options_arg(args, 2);
    let cwd = match options.get("cwd") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => Some(super::fs::resolve(ctx, raw)?),
        Some(_) => return Err("cwd must be a path".into()),
    };
    let env = match options.get("env") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) if map.len() <= MAX_ENV => map
            .iter()
            .map(|(key, value)| {
                let value = value.as_str().ok_or("env values must be strings")?;
                if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
                    return Err("env names can't be empty or hold = or NUL".to_owned());
                }
                Ok((key.clone(), value.to_owned()))
            })
            .collect::<Result<Vec<_>, String>>()?,
        Some(_) => {
            return Err(format!(
                "env must be an object of at most {MAX_ENV} strings"
            ));
        }
    };
    let pty = match options.get("pty") {
        Some(Value::Bool(true)) => Some((
            dimension(&options, "cols", 80)?,
            dimension(&options, "rows", 24)?,
        )),
        _ => None,
    };
    Ok(Request {
        command,
        args: list,
        cwd,
        env,
        pty,
    })
}

fn pump(ctx: &PluginCtx, id: u64, stream: &'static str, mut reader: Box<dyn Read + Send>) {
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut carry = Vec::new();
    let output = |data: String| {
        ctx.processes.output(id, stream, &data);
        ctx.emit_waiting(
            MODULE,
            "output",
            &json!({ "id": id, "stream": stream, "data": data }),
            &|| true,
        )
    };
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let data = decode(&mut carry, &buffer[..read]);
                if !data.is_empty() && !output(data) {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    if !carry.is_empty() {
        output(String::from_utf8_lossy(&carry).into_owned());
    }
}

pub fn spawn(ctx: &Arc<PluginCtx>, table: &Arc<Table>, args: &[Value]) -> Result<Value, String> {
    if !ctx.alive() {
        return Err(STOPPED.into());
    }
    let Some(slot) = table.claim_slot() else {
        return Err(format!(
            "a plugin runs at most {MAX_PROCESSES} processes at once"
        ));
    };
    let request = request(ctx, args)?;
    let path = search_path();
    let program = resolve_program(&request.command, &path, request.cwd.as_deref())
        .ok_or_else(|| format!("{} wasn't found on PATH", request.command))?;
    let mut env = vec![("PATH".to_owned(), path)];
    env.extend(request.env);
    let spawned = os::spawn(&os::Launch {
        program: &program,
        args: &request.args,
        cwd: request.cwd.as_deref(),
        env: &env,
        pty: request.pty,
    })
    .inspect_err(|_| ardia_telemetry::plugins_v3::failed(Failure::Process))?;
    let id = table.next.fetch_add(1, Ordering::Relaxed) + 1;
    let pid = spawned.pid;
    let argv: Vec<String> = std::iter::once(request.command.clone())
        .chain(request.args.iter().cloned())
        .collect();
    ctx.audit
        .record("process", &format!("spawn {}", argv.join(" ")));
    let proc = Arc::new(Proc {
        id,
        pid,
        command: request.command,
        tree: spawned.tree,
        stdin: Mutex::new(spawned.stdin),
        stdin_closed: spawned.stdin_closed,
        stdin_waker: spawned.stdin_waker,
        pty: request.pty.is_some(),
        ended: Mutex::new(false),
        ending: Condvar::new(),
        _slot: Some(slot),
    });
    table.live.lock().insert(id, Arc::clone(&proc));
    let killer = Arc::downgrade(&proc);
    ctx.processes.started(
        id,
        pid,
        argv,
        Arc::new(move || {
            if let Some(proc) = killer.upgrade() {
                proc.tree.kill();
            }
        }),
    );
    if !ctx.alive() {
        table.live.lock().remove(&id);
        ctx.processes.ended(id);
        proc.tree.kill();
        proc.tree.wait();
        return Err(STOPPED.into());
    }
    ardia_telemetry::plugins_v3::note(Event::ProcessSpawned);
    let (drained, draining) = std::sync::mpsc::channel();
    let mut readers = 0;
    for (stream, reader) in [("stdout", Some(spawned.stdout)), ("stderr", spawned.stderr)] {
        let Some(reader) = reader else {
            continue;
        };
        let drained = drained.clone();
        let pumped = ctx.spawn_thread(stream, move |ctx| {
            pump(&ctx, id, stream, reader);
            let _ = drained.send(());
        });
        readers += usize::from(pumped);
    }
    drop(drained);
    let waiter_table = Arc::clone(table);
    let waited = Arc::clone(&proc);
    let started = ctx.spawn_thread("wait", move |ctx| {
        let (code, signal) = waited.tree.wait();
        waited.mark_ended();
        let deadline = Instant::now() + DRAIN_AFTER_EXIT;
        for _ in 0..readers {
            let left = deadline.saturating_duration_since(Instant::now());
            if draining.recv_timeout(left).is_err() {
                break;
            }
        }
        waited.tree.kill();
        waiter_table.live.lock().remove(&waited.id);
        ctx.processes.ended(waited.id);
        ctx.emit_waiting(
            MODULE,
            "exit",
            &json!({ "id": waited.id, "code": code, "signal": signal }),
            &|| true,
        );
    });
    if !started {
        proc.tree.kill();
        table.live.lock().remove(&id);
        ctx.processes.ended(id);
        return Err(STOPPED.into());
    }
    Ok(json!({ "id": id, "pid": pid }))
}

fn close_stdin_of(table: &Table, args: &[Value]) -> Result<Value, String> {
    let id = number_arg(args, 0, "id")?;
    let proc = table.live.lock().get(&id).cloned();
    match proc {
        Some(proc) if proc.pty => Err(PTY_STDIN.into()),
        Some(proc) => Ok(Value::Bool(proc.close_stdin())),
        None if id > 0 && id <= table.next.load(Ordering::Acquire) => Ok(Value::Bool(false)),
        None => Err(format!("there's no running process {id}")),
    }
}

fn find(table: &Table, args: &[Value]) -> Result<Arc<Proc>, String> {
    let id = number_arg(args, 0, "id")?;
    table
        .live
        .lock()
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("there's no running process {id}"))
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let table = Arc::new(Table::new(
        Arc::clone(&ctx.next_process_id),
        Arc::clone(&ctx.running_processes),
    ));
    {
        let table = Arc::clone(&table);
        ctx.teardown.on_close(Box::new(move || {
            table.stop_all(TERMINATE_GRACE);
        }));
    }
    let spawn_ctx = Arc::clone(ctx);
    let spawn_table = Arc::clone(&table);
    let write_table = Arc::clone(&table);
    let write_ctx = Arc::clone(ctx);
    let close_table = Arc::clone(&table);
    let kill_table = Arc::clone(&table);
    let kill_ctx = Arc::clone(ctx);
    let resize_table = Arc::clone(&table);
    let list_table = Arc::clone(&table);
    HostModule::new(MODULE)
        .doc("Starts local programs and streams their output. Every process tree ends when the plugin stops.")
        .async_fn(
            "spawn",
            Signature::new()
                .param("command", "string")
                .param("args", "string[]")
                .param(
                    "options",
                    "{ cwd?: string; env?: Record<string, string>; pty?: boolean; cols?: number; rows?: number }",
                )
                .returns("{ id: number; pid: number }"),
            move |args, responder| match spawn(&spawn_ctx, &spawn_table, &args) {
                Ok(value) => responder.resolve(value),
                Err(message) => responder.reject(message),
            },
        )
        .async_fn(
            "write",
            Signature::new()
                .param("id", "number")
                .param("data", "string")
                .returns("void"),
            move |args, responder| {
                let table = Arc::clone(&write_table);
                write_ctx.io(responder, move |_| {
                    let proc = find(&table, &args)?;
                    proc.write_stdin(&text_arg(&args, 1, "data")?)
                });
            },
        )
        .sync_fn(
            "closeStdin",
            Signature::new().param("id", "number").returns("boolean"),
            move |args| close_stdin_of(&close_table, &args),
        )
        .async_fn(
            "kill",
            Signature::new()
                .param("id", "number")
                .param("signal", "\"term\" | \"kill\"")
                .returns("void"),
            move |args, responder| {
                let table = Arc::clone(&kill_table);
                kill_ctx.io(responder, move |_| {
                    let proc = find(&table, &args)?;
                    match args.get(1).and_then(Value::as_str) {
                        Some("kill") => proc.tree.kill(),
                        _ => proc.tree.terminate(),
                    }
                    Ok(Value::Null)
                });
            },
        )
        .sync_fn(
            "resize",
            Signature::new()
                .param("id", "number")
                .param("cols", "number")
                .param("rows", "number")
                .returns("void"),
            move |args| {
                let proc = find(&resize_table, &args)?;
                let cols = number_arg(&args, 1, "cols")?.clamp(1, 1000) as u16;
                let rows = number_arg(&args, 2, "rows")?.clamp(1, 1000) as u16;
                proc.tree.resize(cols, rows).map(|()| Value::Null)
            },
        )
        .sync_fn(
            "list",
            Signature::new().returns("{ id: number; pid: number; command: string }[]"),
            move |_| {
                let mut listed: Vec<Value> = list_table
                    .live
                    .lock()
                    .values()
                    .map(|proc| json!({ "id": proc.id, "pid": proc.pid, "command": proc.command }))
                    .collect();
                listed.sort_by_key(|item| item["id"].as_u64());
                Ok(Value::Array(listed))
            },
        )
        .event(
            "output",
            "{ id: number; stream: \"stdout\" | \"stderr\"; data: string }",
        )
        .event(
            "exit",
            "{ id: number; code: number | null; signal: number | null }",
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_utf8_sequences_are_carried_to_the_next_chunk() {
        let mut carry = Vec::new();
        let text = "héllo ✓";
        let bytes = text.as_bytes();
        let cut = bytes.len() - 1;
        let first = decode(&mut carry, &bytes[..cut]);
        assert_eq!(first, "héllo ");
        assert!(!carry.is_empty());
        let second = decode(&mut carry, &bytes[cut..]);
        assert_eq!(format!("{first}{second}"), text);
        assert!(carry.is_empty());
        assert_eq!(decode(&mut carry, &[0xff, b'a']), "\u{fffd}a");
    }

    #[cfg(unix)]
    #[test]
    fn stopping_never_waits_on_a_writer_stuck_on_a_full_stdin_pipe() {
        let proc = adopt(sh("sleep 30", None));
        let table = Table::default();
        table.live.lock().insert(1, Arc::clone(&proc));
        let (writing, wrote) = std::sync::mpsc::channel();
        let writer = Arc::clone(&proc);
        let blocked = std::thread::spawn(move || {
            let mut stdin = writer.stdin.lock();
            let _ = writing.send(());
            let chunk = vec![b'x'; 1024 * 1024];
            let outcome = stdin.as_mut().map(|pipe| pipe.write_all(&chunk));
            matches!(outcome, Some(Err(_)))
        });
        wrote.recv().unwrap();
        let started = Instant::now();
        assert_eq!(table.stop_all(Duration::from_millis(200)), 1);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "stopping took {:?}",
            started.elapsed()
        );
        assert!(
            blocked.join().unwrap(),
            "the stuck write fails once the tree is gone"
        );
        proc.tree.wait();
    }

    #[cfg(unix)]
    #[test]
    fn close_stdin_never_waits_on_a_write_stuck_on_a_full_pipe() {
        let proc = adopt(sh("sleep 30", None));
        let writer = Arc::clone(&proc);
        let blocked = std::thread::spawn(move || writer.write_stdin(&"x".repeat(4 * 1024 * 1024)));
        let deadline = Instant::now() + Duration::from_secs(5);
        while proc.stdin.try_lock().is_some() {
            assert!(Instant::now() < deadline, "the write never started");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        assert!(proc.close_stdin());
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "closeStdin took {:?}",
            started.elapsed()
        );
        assert!(!proc.close_stdin(), "a second close finds it closed");
        let written = blocked.join().unwrap();
        assert!(written.is_err(), "{written:?}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the stuck write gave up after {:?}",
            started.elapsed()
        );
        assert!(proc.stdin.lock().is_none(), "the pipe is dropped");
        assert!(proc.write_stdin("late").is_err());
        proc.tree.kill();
        proc.tree.wait();
    }

    #[cfg(unix)]
    fn sh(script: &str, pty: Option<(u16, u16)>) -> os::Spawned {
        os::spawn(&os::Launch {
            program: Path::new("/bin/sh"),
            args: &["-c".to_owned(), script.to_owned()],
            cwd: None,
            env: &[],
            pty,
        })
        .expect("sh starts")
    }

    #[cfg(windows)]
    fn cmd(script: &str) -> os::Spawned {
        let comspec =
            std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".into());
        os::spawn(&os::Launch {
            program: Path::new(&comspec),
            args: &["/C".to_owned(), script.to_owned()],
            cwd: None,
            env: &[],
            pty: None,
        })
        .expect("cmd starts")
    }

    fn adopt(spawned: os::Spawned) -> Arc<Proc> {
        adopt_as(spawned, false)
    }

    fn adopt_as(spawned: os::Spawned, pty: bool) -> Arc<Proc> {
        Arc::new(Proc {
            id: 1,
            pid: spawned.pid,
            command: "test".into(),
            tree: spawned.tree,
            stdin: Mutex::new(spawned.stdin),
            stdin_closed: spawned.stdin_closed,
            stdin_waker: spawned.stdin_waker,
            pty,
            ended: Mutex::new(false),
            ending: Condvar::new(),
            _slot: None,
        })
    }

    #[cfg(unix)]
    fn exits_within(proc: &Arc<Proc>, limit: Duration) -> bool {
        let (exited, exit) = std::sync::mpsc::channel();
        let waiting = Arc::clone(proc);
        std::thread::spawn(move || {
            waiting.tree.wait();
            let _ = exited.send(());
        });
        let ended = exit.recv_timeout(limit).is_ok();
        if !ended {
            proc.tree.kill();
        }
        ended
    }

    #[cfg(unix)]
    #[test]
    fn close_stdin_racing_a_write_never_loses_the_eof() {
        let proc = adopt(sh("cat > /dev/null", None));
        let writing = proc.stdin.lock();
        assert!(proc.close_stdin());
        assert!(
            writing.is_some(),
            "a writer that holds the pipe keeps it until it lets go"
        );
        proc.release_stdin(writing);
        assert!(
            proc.stdin.lock().is_none(),
            "the writer drops the pipe for the close it lost the race to"
        );
        assert!(
            exits_within(&proc, Duration::from_secs(10)),
            "cat saw EOF and exited"
        );
    }

    #[cfg(unix)]
    #[test]
    fn close_stdin_during_a_burst_of_writes_always_delivers_eof() {
        for _ in 0..8 {
            let proc = adopt(sh("cat > /dev/null", None));
            let writer = Arc::clone(&proc);
            let writes = std::thread::spawn(move || while writer.write_stdin("chunk\n").is_ok() {});
            std::thread::sleep(Duration::from_millis(5));
            assert!(proc.close_stdin());
            writes.join().unwrap();
            assert!(proc.stdin.lock().is_none());
            assert!(exits_within(&proc, Duration::from_secs(10)), "EOF was lost");
        }
    }

    #[cfg(windows)]
    #[test]
    fn close_stdin_cancels_a_windows_write_stuck_on_a_full_pipe() {
        let proc = adopt(cmd("ping -n 30 127.0.0.1 > NUL"));
        let writer = Arc::clone(&proc);
        let blocked = std::thread::spawn(move || writer.write_stdin(&"x".repeat(4 * 1024 * 1024)));
        let deadline = Instant::now() + Duration::from_secs(5);
        while proc.stdin.try_lock().is_some() {
            assert!(Instant::now() < deadline, "the write never started");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        assert!(proc.close_stdin());
        let written = blocked.join().unwrap();
        assert!(written.is_err(), "{written:?}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the stuck write gave up after {:?}",
            started.elapsed()
        );
        assert!(proc.stdin.lock().is_none(), "the pipe is dropped");
        proc.tree.kill();
        proc.tree.wait();
    }

    #[cfg(unix)]
    #[test]
    fn close_stdin_on_a_pty_process_says_it_cannot_send_eof() {
        let proc = adopt_as(sh("sleep 30", Some((80, 24))), true);
        let table = Table::default();
        table.next.store(1, Ordering::Release);
        table.live.lock().insert(1, Arc::clone(&proc));
        let refused = close_stdin_of(&table, &[json!(1)]);
        assert_eq!(refused, Err(PTY_STDIN.to_owned()));
        assert!(
            !proc.stdin_closed.load(Ordering::SeqCst),
            "the PTY's input stays open for a \\u0004 write"
        );
        proc.tree.kill();
        proc.tree.wait();
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_write_that_starts_after_the_close_signal_still_gives_up() {
        let proc = adopt(cmd("ping -n 30 127.0.0.1 > NUL"));
        proc.stdin_waker.wake();
        let started = Instant::now();
        let written = {
            let mut stdin = proc.stdin.lock();
            let pipe = stdin.as_mut().expect("the pipe is still held");
            pipe.write_all(&vec![b'x'; 4 * 1024 * 1024])
        };
        assert!(written.is_err(), "{written:?}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "a write racing past the closed check gave up after {:?}",
            started.elapsed()
        );
        proc.tree.kill();
        proc.tree.wait();
    }

    #[test]
    fn close_stdin_on_a_process_that_already_exited_is_a_quiet_no_op() {
        let table = Table::default();
        table.next.store(3, Ordering::Release);
        assert_eq!(close_stdin_of(&table, &[json!(2)]), Ok(Value::Bool(false)));
        assert_eq!(close_stdin_of(&table, &[json!(3)]), Ok(Value::Bool(false)));
        assert!(close_stdin_of(&table, &[json!(0)]).is_err());
        assert!(close_stdin_of(&table, &[json!(4)]).is_err());
        assert!(close_stdin_of(&table, &[json!("x")]).is_err());
    }

    #[test]
    fn programs_resolve_on_the_search_path_only_when_executable() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "tool.exe" } else { "tool" };
        let tool = dir.path().join(name);
        std::fs::write(&tool, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                resolve_program("tool", &dir.path().to_string_lossy(), None),
                None
            );
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(
            resolve_program("tool", &dir.path().to_string_lossy(), None),
            Some(tool)
        );
        assert_eq!(resolve_program("missing-tool", "", None), None);
        assert_eq!(resolve_program("", "/bin", None), None);
    }

    #[test]
    fn process_limit_is_shared_across_plugin_and_worker_tables() {
        let next = Arc::new(AtomicU64::new(0));
        let running = Arc::new(AtomicUsize::new(0));
        let main_table = Table::new(Arc::clone(&next), Arc::clone(&running));
        let worker_table = Table::new(Arc::clone(&next), Arc::clone(&running));
        let mut held = Vec::new();
        for i in 0..MAX_PROCESSES {
            let slot = if i % 2 == 0 {
                main_table.claim_slot()
            } else {
                worker_table.claim_slot()
            };
            held.push(slot.expect("slot under shared cap"));
        }
        assert!(main_table.claim_slot().is_none());
        assert!(worker_table.claim_slot().is_none());
        held.pop();
        assert!(worker_table.claim_slot().is_some());
    }
}
