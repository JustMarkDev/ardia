use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{EventKind, RecursiveMode, Watcher};

use crate::platform::ast_guard::{self, Change, FileShape};
use crate::platform::freshness;
use crate::platform::patcher::{self, BuiltPatch, PatchError, Patcher};
use crate::platform::socket;
use crate::platform::tty::{self, RawTty};
use crate::platform::wire::{self, AppMessage};

pub(crate) const RESTART_EXIT: u8 = 75;
const DEBOUNCE: Duration = Duration::from_millis(25);
const ACK_TIMEOUT: Duration = Duration::from_secs(5);
const HOT_CRATES: [&str; 3] = ["ardia-ui", "ardia-theme", "ardia-app"];
const ASLR_PAGE: u64 = 0x4000;

pub(crate) struct WatchOptions {
    pub(crate) repo: PathBuf,
    pub(crate) binary: PathBuf,
    pub(crate) socket: PathBuf,
    pub(crate) tokens: PathBuf,
    pub(crate) invocations: PathBuf,
    pub(crate) incremental: PathBuf,
    pub(crate) work_root: PathBuf,
    pub(crate) tokens_only: bool,
}

enum Event {
    Key(u8),
    InputClosed,
    Files(Vec<PathBuf>),
    Connected(UnixStream),
    App(AppMessage),
    Disconnected,
}

enum Exit {
    Quit,
    Restart,
}

struct Connection {
    stream: UnixStream,
    pid: Option<u32>,
}

struct Session<'a> {
    options: &'a WatchOptions,
    patcher: Option<Patcher>,
    shapes: HashMap<PathBuf, FileShape>,
    structural: BTreeMap<PathBuf, String>,
    held: BTreeSet<&'static str>,
    connection: Option<Connection>,
    deferred: VecDeque<Event>,
    app_pid: Option<u32>,
    blocked: Option<String>,
}

pub(crate) fn run(options: &WatchOptions) -> ExitCode {
    let outcome = serve(options);
    match outcome {
        Ok(Exit::Quit) => ExitCode::SUCCESS,
        Ok(Exit::Restart) => ExitCode::from(RESTART_EXIT),
        Err(error) => {
            eprintln!("ardia-hotpatch: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn serve(options: &WatchOptions) -> Result<Exit> {
    tty::raise_open_file_limit();
    let (sender, events) = mpsc::channel();
    let _bound = listen(&options.socket, sender.clone())?;
    if !options.tokens_only {
        socket::patch_root(&options.work_root, &options.socket)?;
    }
    let mut watcher = watch_files(options, sender.clone())?;
    let mut session = Session::start(options)?;
    let _raw = RawTty::enable();
    tty::forward_keys(sender, Event::Key, Event::InputClosed);
    say("keys: r rebuild and restart, t show tokens, x reset tokens, q quit");
    let mut pending: BTreeSet<PathBuf> = BTreeSet::new();
    let mut deadline: Option<Instant> = None;
    loop {
        let event = if let Some(event) = session.deferred.pop_front() {
            Some(event)
        } else if let Some(at) = deadline {
            match events.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(Exit::Quit),
            }
        } else {
            match events.recv() {
                Ok(event) => Some(event),
                Err(_) => return Ok(Exit::Quit),
            }
        };
        match event {
            None => {
                deadline = None;
                let changed = std::mem::take(&mut pending);
                rewatch(&mut watcher, &changed);
                session.changed(changed, &events);
            }
            Some(Event::Files(paths)) => {
                pending.extend(paths);
                deadline = Some(Instant::now() + DEBOUNCE);
            }
            Some(Event::Key(b'q' | 3 | 4)) => return Ok(Exit::Quit),
            Some(Event::Key(b'r')) => return Ok(Exit::Restart),
            Some(Event::Key(b't')) => session.show_tokens(),
            Some(Event::Key(b'x')) => session.reset_tokens(),
            Some(Event::Key(_) | Event::InputClosed) => {}
            Some(Event::Connected(stream)) => {
                session.connection = Some(Connection { stream, pid: None })
            }
            Some(Event::App(message)) => session.on_app(message, &events),
            Some(Event::Disconnected) => {
                session.connection = None;
                say("[hot] Ardia disconnected; patches wait until it reconnects");
            }
        }
    }
}

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn listen(socket: &Path, sender: Sender<Event>) -> Result<socket::Bound> {
    let (listener, bound) = socket::bind(socket)?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if !socket::peer_is_this_user(&stream) {
                say("[hot] refused a connection from another account");
                continue;
            }
            let Ok(reader) = stream.try_clone() else {
                continue;
            };
            if sender.send(Event::Connected(stream)).is_err() {
                return;
            }
            let lines = sender.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(reader).lines() {
                    let Ok(line) = line else {
                        break;
                    };
                    match wire::parse_line(&line) {
                        Ok(message) => {
                            if lines.send(Event::App(message)).is_err() {
                                return;
                            }
                        }
                        Err(error) => say(&format!("[hot] {error}")),
                    }
                }
                let _ = lines.send(Event::Disconnected);
            });
        }
    });
    Ok(bound)
}

fn rewatch(watcher: &mut notify::RecommendedWatcher, paths: &BTreeSet<PathBuf>) {
    for path in paths.iter().filter(|path| path.is_file()) {
        let _ = watcher.unwatch(path);
        let _ = watcher.watch(path, RecursiveMode::NonRecursive);
    }
}

fn watch_files(
    options: &WatchOptions,
    sender: Sender<Event>,
) -> Result<notify::RecommendedWatcher> {
    let tokens = options.tokens.clone();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else {
            return;
        };
        if !matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
        ) {
            return;
        }
        let paths: Vec<PathBuf> = event
            .paths
            .into_iter()
            .filter(|path| path == &tokens || path.extension().is_some_and(|ext| ext == "rs"))
            .collect();
        if !paths.is_empty() {
            let _ = sender.send(Event::Files(paths));
        }
    })?;
    if let Some(parent) = options.tokens.parent() {
        watcher
            .watch(parent, RecursiveMode::NonRecursive)
            .with_context(|| format!("couldn't watch {}", parent.display()))?;
    }
    if !options.tokens_only {
        for name in HOT_CRATES {
            let src = options.repo.join("crates").join(name).join("src");
            watcher
                .watch(&src, RecursiveMode::Recursive)
                .with_context(|| format!("couldn't watch {}", src.display()))?;
        }
    }
    Ok(watcher)
}

fn hot_roots(repo: &Path) -> Vec<PathBuf> {
    HOT_CRATES
        .iter()
        .map(|name| repo.join("crates").join(name).join("src"))
        .collect()
}

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn count_overrides(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::Object(map) => map.values().map(count_overrides).sum(),
        serde_json::Value::Array(items) => items.iter().map(count_overrides).sum(),
        _ => 1,
    }
}

impl<'a> Session<'a> {
    fn start(options: &'a WatchOptions) -> Result<Self> {
        let mut session = Self {
            options,
            patcher: None,
            shapes: HashMap::new(),
            structural: BTreeMap::new(),
            held: BTreeSet::new(),
            connection: None,
            deferred: VecDeque::new(),
            app_pid: None,
            blocked: None,
        };
        say(&format!("[hot] listening on {}", options.socket.display()));
        if options.tokens_only {
            say("[hot] tokens only: dev-tokens.json edits apply live, Rust edits wait for r");
            return Ok(session);
        }
        let started = Instant::now();
        session.shapes = ast_guard::snapshot(&hot_roots(&options.repo));
        let snapshot_ms = ms(started);
        session.blocked =
            freshness::newer_than(&hot_roots(&options.repo), &options.binary).map(|path| {
                format!(
                    "{} changed after {} was built, so the running code may not match the source",
                    session.relative(&path),
                    options.binary.display()
                )
            });
        let started = Instant::now();
        let (patcher, baseline) = Patcher::new(
            &options.binary,
            &options.invocations,
            options.incremental.clone(),
        )?;
        say(&format!(
            "[hot] indexed {} base symbols, {} codegen units ({} hot boundaries) in {:.0}ms and {} source files in {snapshot_ms:.0}ms",
            baseline.symbols,
            baseline.cgus,
            baseline.boundaries,
            ms(started),
            session.shapes.len()
        ));
        session.patcher = Some(patcher);
        Ok(session)
    }

    fn on_app(&mut self, message: AppMessage, events: &Receiver<Event>) {
        match message {
            AppMessage::Hello {
                pid,
                anchor_addr,
                image_uuid,
            } => {
                if let Some(connection) = &mut self.connection {
                    connection.pid = Some(pid);
                }
                if self.app_pid.is_some_and(|first| first != pid) {
                    self.blocked = Some(format!(
                        "Ardia reconnected as pid {pid}, so the patches already applied are gone"
                    ));
                }
                self.app_pid.get_or_insert(pid);
                if let Some(reason) = self.patcher.as_ref().and_then(|patcher| {
                    freshness::identity_mismatch(
                        patcher.base_uuid(),
                        image_uuid.as_deref(),
                        &self.options.binary,
                    )
                }) {
                    self.blocked = Some(reason);
                }
                let note = match &self.patcher {
                    Some(patcher) => {
                        let slide = anchor_addr.wrapping_sub(patcher.base_anchor());
                        if slide % ASLR_PAGE == 0 {
                            format!("slide {slide:#x}")
                        } else {
                            format!(
                                "slide {slide:#x} isn't page aligned: the running app isn't the indexed binary; press r"
                            )
                        }
                    }
                    None => "tokens only".into(),
                };
                say(&format!("[hot] Ardia {pid} connected ({note})"));
                for crate_name in std::mem::take(&mut self.held) {
                    self.patch(crate_name, Instant::now(), events);
                }
            }
            AppMessage::Ack {
                ok,
                apply_ms,
                generation,
                error,
            } => {
                say(&format!(
                    "[hot] stray ack (ok {ok}, generation {generation}, {apply_ms:.1}ms) {}",
                    error.unwrap_or_default()
                ));
            }
        }
    }

    fn changed(&mut self, paths: BTreeSet<PathBuf>, events: &Receiver<Event>) {
        let started = Instant::now();
        let mut crates: BTreeMap<&'static str, Vec<(PathBuf, FileShape)>> = BTreeMap::new();
        for path in paths {
            if path == self.options.tokens {
                self.tokens_changed(started);
                continue;
            }
            let Some(crate_name) = patcher::crate_of(&self.options.repo, &path) else {
                continue;
            };
            if self.options.tokens_only {
                say(&format!(
                    "[tier2] {} changed; press r to rebuild (tokens only)",
                    self.relative(&path)
                ));
                continue;
            }
            let Ok(source) = fs::read_to_string(&path) else {
                continue;
            };
            let parsed = FileShape::parse(&source);
            let baseline = self.shapes.get(&path).cloned().unwrap_or_default();
            match parsed.map(|shape| (baseline.diff(&shape), shape)) {
                Err(error) => say(&format!(
                    "[tier2] {}: {error} (waiting for the next save)",
                    self.relative(&path)
                )),
                Ok((Change::Structural(reason), _)) => {
                    say(&format!(
                        "[tier2] structural change in {}: {reason}; press r to rebuild",
                        self.relative(&path)
                    ));
                    self.structural.insert(path, reason);
                }
                Ok((Change::BodyOnly, shape)) => {
                    self.structural.remove(&path);
                    crates.entry(crate_name).or_default().push((path, shape));
                }
            }
        }
        for (crate_name, files) in crates {
            if self.patch(crate_name, started, events) {
                self.shapes.extend(files);
            }
        }
    }

    fn patch(
        &mut self,
        crate_name: &'static str,
        started: Instant,
        events: &Receiver<Event>,
    ) -> bool {
        if let Some(reason) = &self.blocked {
            say(&format!(
                "[tier2] {crate_name} not patched: {reason}; press r to rebuild"
            ));
            return false;
        }
        if let Some((path, reason)) = self
            .structural
            .iter()
            .find(|(path, _)| patcher::crate_of(&self.options.repo, path) == Some(crate_name))
        {
            say(&format!(
                "[tier2] {crate_name} still has a structural change in {} ({reason}); press r to rebuild",
                self.relative(path)
            ));
            return false;
        }
        let Some(pid) = self
            .connection
            .as_ref()
            .and_then(|connection| connection.pid)
        else {
            say(&format!(
                "[tier2] {crate_name} edit held until Ardia connects to {}",
                self.options.socket.display()
            ));
            self.held.insert(crate_name);
            return false;
        };
        let Some(patcher) = self.patcher.as_mut() else {
            return false;
        };
        let built = match patcher
            .use_work_dir(self.options.work_root.join(pid.to_string()))
            .map_err(PatchError::from)
            .and_then(|()| patcher.build(crate_name))
        {
            Ok(built) => built,
            Err(PatchError::NoChange) => {
                say(&format!("[tier2] {crate_name}: no machine code changed"));
                return true;
            }
            Err(error) => {
                say(&format!("[tier2] {crate_name} {error}"));
                return false;
            }
        };
        let source = self
            .options
            .repo
            .join("crates")
            .join(crate_name.replace('_', "-"))
            .join("src");
        if let Some((path, reason)) = freshness::drifted(&source, &self.shapes) {
            if let Some(patcher) = self.patcher.as_mut() {
                patcher.discard();
            }
            say(&format!(
                "[tier2] {crate_name} patch discarded: {} no longer matches the running build ({reason}); press r to rebuild",
                self.relative(&path)
            ));
            self.structural.insert(path, reason);
            return false;
        }
        let applied = self.send(&built, events);
        let Some(patcher) = self.patcher.as_mut() else {
            return false;
        };
        match applied {
            Ok(apply_ms) => {
                patcher.commit();
                say(&format!(
                    "[tier2] {crate_name} ({} changed fns, {} CGUs, {}KB) rustc {:.0}ms + ld {:.0}ms + apply {apply_ms:.1}ms = {:.0}ms{}",
                    built.changed,
                    built.cgus,
                    built.bytes / 1024,
                    built.rustc_ms,
                    built.link_ms,
                    ms(started),
                    if built.reached_boundary {
                        ""
                    } else {
                        " (no hot boundary reached: if nothing changes on screen, press r)"
                    }
                ));
                true
            }
            Err(error) => {
                patcher.discard();
                say(&format!("[tier2] {crate_name}: {error}"));
                false
            }
        }
    }

    fn send(&mut self, built: &BuiltPatch, events: &Receiver<Event>) -> Result<f64, String> {
        let Some(connection) = self.connection.as_mut() else {
            return Err("Ardia disconnected before the patch was sent".into());
        };
        connection
            .stream
            .write_all(built.message.to_line().as_bytes())
            .map_err(|error| format!("couldn't send the patch: {error}"))?;
        let deadline = Instant::now() + ACK_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let received = if remaining.is_zero() {
                Err(RecvTimeoutError::Timeout)
            } else {
                events.recv_timeout(remaining)
            };
            match received {
                Ok(Event::App(AppMessage::Ack {
                    ok: true, apply_ms, ..
                })) => return Ok(apply_ms),
                Ok(Event::App(AppMessage::Ack {
                    ok: false, error, ..
                })) => {
                    return Err(format!(
                        "Ardia refused the patch: {}",
                        error.unwrap_or_else(|| "no reason given".into())
                    ));
                }
                Ok(Event::Disconnected) => {
                    self.connection = None;
                    self.blocked = Some("Ardia disconnected while applying a patch".into());
                    return Err("Ardia disconnected while applying the patch (it may have crashed); press r".into());
                }
                Ok(other) => self.deferred.push_back(other),
                Err(_) => {
                    self.blocked = Some(format!(
                        "Ardia didn't confirm a patch within {}s, so the running code is unknown",
                        ACK_TIMEOUT.as_secs()
                    ));
                    return Err(format!(
                        "no ack from Ardia within {}s; Rust patches stop until r restarts it",
                        ACK_TIMEOUT.as_secs()
                    ));
                }
            }
        }
    }

    fn tokens_changed(&self, started: Instant) {
        let parsed = fs::read_to_string(&self.options.tokens)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                serde_json::from_str::<serde_json::Value>(&text).map_err(|error| error.to_string())
            });
        match parsed {
            Ok(value) => say(&format!(
                "[tier1] dev-tokens.json: {} overrides checked in {:.2}ms; Ardia applies them through its kqueue watcher",
                count_overrides(&value),
                ms(started)
            )),
            Err(error) => say(&format!(
                "[tier1] dev-tokens.json isn't valid JSON yet: {error}"
            )),
        }
    }

    fn show_tokens(&self) {
        match fs::read_to_string(&self.options.tokens) {
            Ok(text) if !text.trim().is_empty() && text.trim() != "{}" => say(&format!(
                "[tier1] {}:\n{}",
                self.options.tokens.display(),
                text.trim_end()
            )),
            _ => say("[tier1] no token overrides"),
        }
    }

    fn reset_tokens(&self) {
        let started = Instant::now();
        let staged = self.options.tokens.with_extension("json.reset");
        let reset =
            fs::write(&staged, "{}\n").and_then(|()| fs::rename(&staged, &self.options.tokens));
        match reset {
            Ok(()) => say(&format!(
                "[tier1] token overrides reset in {:.2}ms",
                ms(started)
            )),
            Err(error) => say(&format!(
                "[tier1] couldn't reset {}: {error}",
                self.options.tokens.display()
            )),
        }
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.options.repo)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_editor_saves_keep_reporting_after_the_file_is_replaced() {
        let repo = std::env::temp_dir().join(format!("hr-wave5-watch-{}", std::process::id()));
        let src = repo.join("crates/ardia-ui/src");
        let tokens = repo.join("profile/dev-tokens.json");
        for dir in HOT_CRATES.map(|name| repo.join("crates").join(name).join("src")) {
            fs::create_dir_all(dir).expect("made");
        }
        fs::create_dir_all(tokens.parent().expect("parent")).expect("made");
        let file = src.join("row.rs");
        fs::write(&file, "fn a() {}").expect("written");
        let options = WatchOptions {
            repo: repo.clone(),
            binary: PathBuf::new(),
            socket: PathBuf::new(),
            tokens,
            invocations: PathBuf::new(),
            incremental: PathBuf::new(),
            work_root: PathBuf::new(),
            tokens_only: false,
        };
        let (sender, events) = mpsc::channel();
        let mut watcher = watch_files(&options, sender).expect("watching");
        let saw_row = |events: &Receiver<Event>| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while let Ok(event) =
                events.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                if let Event::Files(paths) = event
                    && paths.iter().any(|path| path.ends_with("row.rs"))
                {
                    return true;
                }
            }
            false
        };
        for body in ["fn a() { 1; }", "fn a() { 2; }"] {
            let staged = src.join(".row.rs.swap");
            fs::write(&staged, body).expect("staged");
            fs::rename(&staged, &file).expect("renamed");
            assert!(saw_row(&events), "no event after saving {body}");
            while events.try_recv().is_ok() {}
            rewatch(&mut watcher, &BTreeSet::from([file.clone()]));
        }
        drop(watcher);
        fs::remove_dir_all(&repo).expect("cleaned");
    }

    #[test]
    fn token_overrides_count_every_leaf() {
        let value = serde_json::json!({"space": {"m": 12, "l": 16}, "colors": {"accent": "#ff0000"}, "springs": [1, 2]});
        assert_eq!(count_overrides(&value), 5);
        assert_eq!(count_overrides(&serde_json::json!({})), 0);
    }

    #[test]
    fn the_app_handshake_and_ack_arrive_as_events() {
        use std::os::unix::fs::DirBuilderExt;
        let dir = std::env::temp_dir().join(format!("hr-wave5-listen-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("made");
        let socket = dir.join("hot.sock");
        let (sender, events) = mpsc::channel();
        let bound = listen(&socket, sender).expect("listens");
        let mut app = UnixStream::connect(&socket).expect("connects");
        app.write_all(b"{\"kind\":\"hello\",\"pid\":9,\"anchor_addr\":16384}\n{\"kind\":\"ack\",\"ok\":true,\"apply_ms\":1.2,\"generation\":1}\n")
            .expect("writes");
        let wait = Duration::from_secs(5);
        assert!(matches!(events.recv_timeout(wait), Ok(Event::Connected(_))));
        assert!(matches!(
            events.recv_timeout(wait),
            Ok(Event::App(AppMessage::Hello {
                pid: 9,
                anchor_addr: 16384,
                ..
            }))
        ));
        assert!(matches!(
            events.recv_timeout(wait),
            Ok(Event::App(AppMessage::Ack {
                ok: true,
                generation: 1,
                ..
            }))
        ));
        drop(app);
        assert!(matches!(events.recv_timeout(wait), Ok(Event::Disconnected)));
        drop(bound);
        assert!(!socket.exists());
        fs::remove_dir_all(&dir).expect("cleaned");
    }
}
