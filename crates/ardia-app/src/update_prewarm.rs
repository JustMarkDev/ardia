use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};

mod claim_guard;
mod pending;

use claim_guard::ClaimGuard;
pub(crate) use claim_guard::refresh_for_intent;
pub use claim_guard::{warm, warm_for_prompt};
#[cfg(test)]
pub use pending::hold_for_test;
use pending::{InstallCallback, PendingSlot};
pub use pending::{InstallHold, InstallOutcome, PendingInstall};

pub const TIMEOUT: Duration = Duration::from_secs(90);
pub const INSTALL_HOLD: Duration = Duration::from_secs(15);
const STALE_AFTER: Duration = Duration::from_secs(10 * 60);
pub const UNREGISTER_DEADLINE: Duration = Duration::from_secs(3);
pub const LAST_RUN_KEY: &str = "ACUpdatePrewarm";
pub const DISABLE_ENV: &str = "ARDIA_DISABLE_UPDATE_PREWARM";
pub const LAUNCH_SERVICES_TOOL: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

pub const STATUS_STARTED: i64 = -1;
pub const STATUS_SPAWN_FAILED: i64 = -2;
pub const STATUS_REJECTED: i64 = -3;
pub const STATUS_STOPPED: i64 = 9;
const STATUS_LEADER_EXITED: i64 = i64::MIN;

const SCAN_DEPTH: usize = 4;

pub use crate::telemetry_events::PrewarmRecord;

pub fn cache_name(bundle_id: &str) -> String {
    if bundle_id.ends_with(".app") || bundle_id.ends_with(".APP") {
        format!("{bundle_id}.sparkle")
    } else {
        bundle_id.to_owned()
    }
}

pub fn is_plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.file_type().is_dir() && !meta.file_type().is_symlink())
}

pub fn installation_root(bundle_id: &str, caches: &Path) -> Option<PathBuf> {
    if bundle_id.is_empty() || bundle_id.contains('/') || bundle_id == "." || bundle_id == ".." {
        return None;
    }
    let mut folder = std::fs::canonicalize(caches).ok()?;
    for component in [
        cache_name(bundle_id),
        "org.sparkle-project.Sparkle".to_owned(),
        "Installation".to_owned(),
    ] {
        folder.push(component);
        if !is_plain_dir(&folder) {
            return None;
        }
    }
    Some(folder)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedApp {
    pub bundle: PathBuf,
    pub executable: PathBuf,
    pub modified: SystemTime,
}

pub fn staged_app_in(version: &str, bundle_id: &str, caches: &Path) -> Option<StagedApp> {
    if version.is_empty() {
        return None;
    }
    let root = installation_root(bundle_id, caches)?;
    let mut found = Vec::new();
    collect_apps(&root, SCAN_DEPTH, bundle_id, version, &mut found);
    found.into_iter().max_by_key(|app| app.modified)
}

fn collect_apps(
    folder: &Path,
    depth: usize,
    bundle_id: &str,
    version: &str,
    out: &mut Vec<StagedApp>,
) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_str().is_some_and(|text| text.starts_with('.')) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() || kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "app") {
            if let Some(staged) = read_staged_app(&path, bundle_id, version) {
                out.push(staged);
            }
            continue;
        }
        if depth > 1 {
            collect_apps(&path, depth - 1, bundle_id, version, out);
        }
    }
}

fn read_staged_app(bundle: &Path, bundle_id: &str, version: &str) -> Option<StagedApp> {
    let info = platform::read_bundle_info(bundle)?;
    if info.bundle_id != bundle_id || info.version != version {
        return None;
    }
    if info.executable.is_empty()
        || info.executable.contains('/')
        || info.executable == "."
        || info.executable == ".."
    {
        return None;
    }
    let executable = bundle.join("Contents").join("MacOS").join(&info.executable);
    let modified = std::fs::symlink_metadata(bundle)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .unwrap_or(UNIX_EPOCH);
    let staged = StagedApp {
        bundle: bundle.to_path_buf(),
        executable,
        modified,
    };
    bundle_layout_is_plain(&staged).then_some(staged)
}

fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.file_type().is_file()
            && !meta.file_type().is_symlink()
            && meta.permissions().mode() & 0o111 != 0
    })
}

pub fn sanitized_env<I>(vars: I) -> Vec<(std::ffi::OsString, std::ffi::OsString)>
where
    I: IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
{
    let mut env: Vec<(std::ffi::OsString, std::ffi::OsString)> = vars
        .into_iter()
        .filter(|(key, _)| {
            !key.to_string_lossy().starts_with("DYLD_")
                && key.to_string_lossy() != crate::cli::PREWARM_ENV
        })
        .collect();
    env.push((crate::cli::PREWARM_ENV.into(), "1".into()));
    env
}

pub fn unregister_bundle(bundle: &Path, tool: &Path, deadline: Duration) -> bool {
    let mut child = match Command::new(tool)
        .arg("-u")
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(problem) => {
            log::warn!(
                "[updater] couldn't unregister {} from Launch Services: {problem}",
                bundle.display()
            );
            return false;
        }
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return true;
                }
                log::warn!(
                    "[updater] lsregister failed to unregister {} ({status})",
                    bundle.display()
                );
                return false;
            }
            Ok(None) => {
                if start.elapsed() >= deadline {
                    log::warn!(
                        "[updater] lsregister didn't unregister {} within {} s; stopping it",
                        bundle.display(),
                        deadline.as_secs()
                    );
                    terminate_child(&mut child);
                    return false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                terminate_child(&mut child);
                return false;
            }
        }
    }
}

fn terminate_child(child: &mut std::process::Child) {
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }
    let grace = Instant::now();
    while grace.elapsed() < UNREGISTER_TERM_GRACE {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct StagedCopy {
    version: String,
    bundle: PathBuf,
    executable: PathBuf,
    modified: SystemTime,
    executable_modified: SystemTime,
}

impl StagedCopy {
    fn of(version: &str, staged: &StagedApp) -> Self {
        let executable_modified = std::fs::symlink_metadata(&staged.executable)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or(UNIX_EPOCH);
        Self {
            version: version.to_owned(),
            bundle: staged.bundle.clone(),
            executable: staged.executable.clone(),
            modified: staged.modified,
            executable_modified,
        }
    }
}

#[cfg(not(test))]
fn schedule_later(
    token: crate::counted::Token,
    delay: Duration,
    job: impl FnOnce() + Send + 'static,
) {
    crate::counted::main_queue::later_under(token, delay, job);
}

#[cfg(test)]
fn schedule_later(
    token: crate::counted::Token,
    delay: Duration,
    job: impl FnOnce() + Send + 'static,
) {
    let _ = crate::counted::schedule_under("update-prewarm", delay, move || {
        ardia_telemetry::counts::counting_under(token, job);
    });
}

pub const GROUP_TEARDOWN: Duration = Duration::from_secs(2);
pub const GROUP_QUIET: Duration = Duration::from_millis(100);
pub const UNREGISTER_TERM_GRACE: Duration = Duration::from_secs(1);
pub const PROCEED_AFTER_TEARDOWN: Duration = Duration::from_secs(
    GROUP_TEARDOWN.as_secs() * 2
        + UNREGISTER_DEADLINE.as_secs()
        + UNREGISTER_TERM_GRACE.as_secs()
        + 4,
);
pub const STOP_TEARDOWN: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
pub struct Verifier {
    pub bundle: fn(&Path) -> Option<Vec<u8>>,
    pub running: fn(i32, &Path, &[u8]) -> bool,
}

impl Verifier {
    fn this_app() -> Self {
        Self {
            bundle: platform::signed_like_this_app,
            running: platform::runs_verified_code,
        }
    }
}

enum Spawned {
    Running,
    Stopped,
    Refused,
}

mod group {
    use std::ffi::{CString, OsString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    fn c_string(bytes: &[u8]) -> std::io::Result<CString> {
        CString::new(bytes).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    }

    fn checked(code: libc::c_int) -> std::io::Result<()> {
        if code == 0 {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(code))
        }
    }

    struct Attributes(libc::posix_spawnattr_t);

    impl Drop for Attributes {
        fn drop(&mut self) {
            unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
        }
    }

    struct FileActions(libc::posix_spawn_file_actions_t);

    impl Drop for FileActions {
        fn drop(&mut self) {
            unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
        }
    }

    const SPAWN_FLAGS: libc::c_short = (libc::POSIX_SPAWN_SETPGROUP
        | libc::POSIX_SPAWN_SETSIGMASK
        | libc::POSIX_SPAWN_SETSIGDEF
        | libc::POSIX_SPAWN_START_SUSPENDED
        | libc::POSIX_SPAWN_CLOEXEC_DEFAULT)
        as libc::c_short;

    pub fn spawn_held(executable: &Path, env: &[(OsString, OsString)]) -> std::io::Result<i32> {
        let program = c_string(executable.as_os_str().as_bytes())?;
        let entries: Vec<CString> = env
            .iter()
            .map(|(key, value)| {
                let mut entry = key.as_bytes().to_vec();
                entry.push(b'=');
                entry.extend_from_slice(value.as_bytes());
                c_string(&entry)
            })
            .collect::<std::io::Result<_>>()?;
        let mut envp: Vec<*mut libc::c_char> = entries
            .iter()
            .map(|entry| entry.as_ptr().cast_mut())
            .collect();
        envp.push(std::ptr::null_mut());
        let argv: [*mut libc::c_char; 2] = [program.as_ptr().cast_mut(), std::ptr::null_mut()];
        let null_device = c_string(b"/dev/null")?;
        unsafe {
            let mut attributes = Attributes(std::mem::zeroed());
            checked(libc::posix_spawnattr_init(&mut attributes.0))?;
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            let mut all: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all);
            checked(libc::posix_spawnattr_setsigmask(&mut attributes.0, &none))?;
            checked(libc::posix_spawnattr_setsigdefault(&mut attributes.0, &all))?;
            checked(libc::posix_spawnattr_setpgroup(&mut attributes.0, 0))?;
            checked(libc::posix_spawnattr_setflags(
                &mut attributes.0,
                SPAWN_FLAGS,
            ))?;
            let mut actions = FileActions(std::mem::zeroed());
            checked(libc::posix_spawn_file_actions_init(&mut actions.0))?;
            for (fd, mode) in [
                (libc::STDIN_FILENO, libc::O_RDONLY),
                (libc::STDOUT_FILENO, libc::O_WRONLY),
                (libc::STDERR_FILENO, libc::O_WRONLY),
            ] {
                checked(libc::posix_spawn_file_actions_addopen(
                    &mut actions.0,
                    fd,
                    null_device.as_ptr(),
                    mode,
                    0,
                ))?;
            }
            let mut pid: libc::pid_t = 0;
            checked(libc::posix_spawn(
                &mut pid,
                program.as_ptr(),
                &actions.0,
                &attributes.0,
                argv.as_ptr(),
                envp.as_ptr(),
            ))?;
            Ok(pid)
        }
    }

    pub fn resume(pid: i32) -> bool {
        unsafe { libc::kill(pid, libc::SIGCONT) == 0 }
    }

    pub fn kill(group: i32) {
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }

    pub fn others_alive(group: i32) -> bool {
        unsafe { libc::killpg(group, 0) == 0 }
    }

    pub fn exited(pid: i32) -> std::io::Result<bool> {
        loop {
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            let waited = unsafe {
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if waited == 0 {
                return Ok(info.si_signo == libc::SIGCHLD);
            }
            let problem = std::io::Error::last_os_error();
            if problem.kind() != std::io::ErrorKind::Interrupted {
                return Err(problem);
            }
        }
    }

    pub fn reap_within(pid: i32, deadline: std::time::Instant) -> Option<i64> {
        loop {
            match try_reap(pid) {
                Ok(Some(code)) => return Some(code),
                Err(_) => return Some(super::STATUS_SPAWN_FAILED),
                Ok(None) if std::time::Instant::now() >= deadline => return None,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(2)),
            }
        }
    }

    fn code_of(raw: libc::c_int) -> i64 {
        if libc::WIFEXITED(raw) {
            i64::from(libc::WEXITSTATUS(raw))
        } else if libc::WIFSIGNALED(raw) {
            i64::from(libc::WTERMSIG(raw))
        } else {
            super::STATUS_SPAWN_FAILED
        }
    }

    pub fn try_reap(pid: i32) -> std::io::Result<Option<i64>> {
        let mut raw: libc::c_int = 0;
        loop {
            let reaped = unsafe { libc::waitpid(pid, &mut raw, libc::WNOHANG) };
            if reaped == pid {
                return Ok(Some(code_of(raw)));
            }
            if reaped == 0 {
                return Ok(None);
            }
            let problem = std::io::Error::last_os_error();
            if problem.kind() != std::io::ErrorKind::Interrupted {
                return Err(problem);
            }
        }
    }

    pub fn reap(pid: i32) {
        let mut raw: libc::c_int = 0;
        while unsafe { libc::waitpid(pid, &mut raw, 0) } < 0
            && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
        {}
    }
}

struct AttemptInner {
    settled: bool,
    stop_requested: bool,
    leader: Option<i32>,
    group: Option<i32>,
    spawned: bool,
    ended: bool,
    leader_status: Option<i64>,
}

struct Attempt {
    version: String,
    began: Instant,
    inner: Mutex<AttemptInner>,
    wake: Condvar,
}

impl Attempt {
    #[cfg(test)]
    fn new(version: String) -> Arc<Self> {
        let attempt = Self::unstarted(version);
        attempt.note_started();
        attempt
    }

    fn note_started(&self) -> bool {
        let inner = self.inner.lock();
        if inner.settled {
            return false;
        }
        platform::save_last_run(&self.version, STATUS_STARTED, 0);
        true
    }

    fn unstarted(version: String) -> Arc<Self> {
        Arc::new(Self {
            version,
            began: Instant::now(),
            inner: Mutex::new(AttemptInner {
                settled: false,
                stop_requested: false,
                leader: None,
                group: None,
                spawned: false,
                ended: false,
                leader_status: None,
            }),
            wake: Condvar::new(),
        })
    }

    fn is_stopped(&self) -> bool {
        self.inner.lock().stop_requested
    }

    fn did_spawn(&self) -> bool {
        self.inner.lock().spawned
    }

    fn spawn(
        &self,
        executable: &Path,
        env: &[(std::ffi::OsString, std::ffi::OsString)],
        admit: impl FnOnce(i32) -> bool,
    ) -> std::io::Result<Spawned> {
        let pid = {
            let mut inner = self.inner.lock();
            if inner.stop_requested {
                return Ok(Spawned::Stopped);
            }
            let pid = group::spawn_held(executable, env)?;
            inner.leader = Some(pid);
            inner.group = Some(pid);
            inner.spawned = true;
            pid
        };
        let admitted = admit(pid);
        let inner = self.inner.lock();
        if inner.stop_requested {
            return Ok(Spawned::Stopped);
        }
        if !admitted || inner.leader != Some(pid) || !group::resume(pid) {
            return Ok(Spawned::Refused);
        }
        Ok(Spawned::Running)
    }

    fn request_stop(&self) {
        let mut inner = self.inner.lock();
        inner.stop_requested = true;
        if let (Some(_), Some(group)) = (inner.leader, inner.group) {
            group::kill(group);
        }
        self.settle_locked(&mut inner, STATUS_STOPPED);
        self.wake.notify_all();
    }

    fn end_group(&self, within: Duration) -> bool {
        let (leader, group) = {
            let mut inner = self.inner.lock();
            (inner.leader.take(), inner.group.take())
        };
        let deadline = Instant::now() + within;
        let mut gone = true;
        if let (Some(group), Some(leader)) = (group, leader) {
            group::kill(group);
            let mut quiet_since: Option<Instant> = None;
            loop {
                if group::others_alive(group) {
                    quiet_since = None;
                } else if quiet_since.get_or_insert_with(Instant::now).elapsed() >= GROUP_QUIET {
                    break;
                }
                if Instant::now() >= deadline {
                    log::warn!(
                        "[updater] the update prewarm's processes outlived {} ms of teardown",
                        within.as_millis()
                    );
                    gone = false;
                    break;
                }
                group::kill(group);
                std::thread::sleep(Duration::from_millis(5));
            }
            match group::reap_within(leader, deadline.max(Instant::now() + GROUP_TEARDOWN)) {
                Some(code) => self.inner.lock().leader_status = Some(code),
                None => {
                    gone = false;
                    let reaped = crate::counted::thread_under(
                        "update-prewarm-reaper",
                        crate::counted::token(),
                        move || group::reap(leader),
                    );
                    if let Err(problem) = reaped {
                        log::warn!(
                            "[updater] couldn't keep waiting for the prewarm to exit: {problem}"
                        );
                    }
                }
            }
        }
        let mut inner = self.inner.lock();
        inner.ended = true;
        self.wake.notify_all();
        gone
    }

    fn leader_status(&self) -> Option<i64> {
        self.inner.lock().leader_status
    }

    fn wait_ended(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        let mut inner = self.inner.lock();
        while inner.spawned && !inner.ended {
            if self.wake.wait_until(&mut inner, deadline).timed_out() {
                return inner.ended;
            }
        }
        true
    }

    fn record(&self, status: i64) {
        let mut inner = self.inner.lock();
        self.settle_locked(&mut inner, status);
    }

    fn settle_locked(&self, inner: &mut AttemptInner, status: i64) {
        if inner.settled {
            return;
        }
        inner.settled = true;
        let ms = self.began.elapsed().as_millis() as i64;
        platform::save_last_run(&self.version, status, ms);
        log::info!(
            "[updater] prewarmed update {} in {ms} ms (status {status})",
            self.version
        );
    }
}

fn wait_child(worker: &Attempt, timeout: Duration) -> i64 {
    let mut inner = worker.inner.lock();
    loop {
        if inner.stop_requested {
            return STATUS_STOPPED;
        }
        let Some(leader) = inner.leader else {
            return STATUS_STOPPED;
        };
        match group::exited(leader) {
            Ok(true) => return STATUS_LEADER_EXITED,
            Ok(false) => {
                let elapsed = worker.began.elapsed();
                if elapsed >= timeout {
                    log::warn!(
                        "[updater] update prewarm still running after {} s; stopping it",
                        timeout.as_secs()
                    );
                    return STATUS_STOPPED;
                }
                let step = (timeout - elapsed).min(Duration::from_millis(25));
                worker.wake.wait_for(&mut inner, step);
            }
            Err(_) => return STATUS_SPAWN_FAILED,
        }
    }
}

struct State {
    started: BTreeSet<StagedCopy>,
    running: Option<StagedCopy>,
    completed: Option<(StagedCopy, Instant)>,
    retry_refresh: Option<StagedCopy>,
    last_intent: Option<Instant>,
    generation: u64,
    epoch: u64,
    attempt: Option<Arc<Attempt>>,
    after_run: Vec<Arc<PendingSlot>>,
    detached: Vec<Arc<PendingSlot>>,
    scanning: Vec<Arc<PendingSlot>>,
    proceeding: Vec<(String, Arc<PendingSlot>)>,
    installing: Option<String>,
}

impl State {
    fn untrack(&mut self, slot: &Arc<PendingSlot>) {
        for list in [&mut self.scanning, &mut self.after_run, &mut self.detached] {
            list.retain(|waiting| !Arc::ptr_eq(waiting, slot));
        }
        self.proceeding
            .retain(|(_, waiting)| !Arc::ptr_eq(waiting, slot));
    }

    fn take_to_install(
        &mut self,
        version: &str,
        slot: &Arc<PendingSlot>,
    ) -> Option<InstallCallback> {
        self.untrack(slot);
        let proceed = slot.take_to_proceed();
        if proceed.is_some() {
            self.installing = Some(version.to_owned());
        }
        proceed
    }

    fn drain_waiting(&mut self) -> Vec<Arc<PendingSlot>> {
        let mut waiting = std::mem::take(&mut self.after_run);
        waiting.append(&mut self.detached);
        waiting.append(&mut self.scanning);
        waiting.extend(self.proceeding.drain(..).map(|(_, slot)| slot));
        waiting
    }

    fn install_queued_for(&self, version: &str) -> bool {
        self.installing.as_deref() == Some(version)
            || self
                .proceeding
                .iter()
                .any(|(queued, slot)| queued == version && slot.is_waiting())
            || self
                .after_run
                .iter()
                .chain(&self.detached)
                .any(|slot| slot.holds_install_of(version))
    }
}

#[derive(Clone, Debug, Default)]
pub struct PrewarmEnv {
    pub disabled: bool,
    pub caches: Option<PathBuf>,
    pub child_env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
}

pub struct Prewarmer {
    state: Mutex<State>,
    env: std::sync::OnceLock<PrewarmEnv>,
    group_teardown: Duration,
}

static PREWARMER: Prewarmer = Prewarmer::new();

pub fn configure(env: PrewarmEnv) {
    if PREWARMER.env.set(env).is_err() {
        log::debug!("[updater] the prewarm environment was already captured");
    }
}

pub fn start(version: &str) {
    PREWARMER.find_in_background(
        version,
        ClaimGuard {
            once_per_copy: true,
            ..Default::default()
        },
    );
}

pub fn before_install(
    version: &str,
    install: impl FnOnce(InstallOutcome) + Send + 'static,
) -> InstallHold {
    PREWARMER.install_after_warm(version, INSTALL_HOLD, PROCEED_AFTER_TEARDOWN, install)
}

pub fn reject() {
    PREWARMER.reject();
}

pub fn stop() {
    PREWARMER.stop();
}

struct Claimed {
    attempt: Arc<Attempt>,
    generation: u64,
    replaced: Option<Arc<Attempt>>,
    rejected: Vec<(Arc<PendingSlot>, InstallCallback)>,
}

struct PrewarmTarget {
    staged: StagedApp,
    copy: StagedCopy,
}

impl Prewarmer {
    const fn new() -> Self {
        Self::with_group_teardown(GROUP_TEARDOWN)
    }

    const fn with_group_teardown(group_teardown: Duration) -> Self {
        Self {
            state: parking_lot::const_mutex(State {
                started: BTreeSet::new(),
                running: None,
                completed: None,
                retry_refresh: None,
                last_intent: None,
                generation: 0,
                epoch: 0,
                attempt: None,
                after_run: Vec::new(),
                detached: Vec::new(),
                scanning: Vec::new(),
                proceeding: Vec::new(),
                installing: None,
            }),
            env: std::sync::OnceLock::new(),
            group_teardown,
        }
    }

    fn usable_env(&self) -> Option<&PrewarmEnv> {
        self.env.get().filter(|env| !env.disabled)
    }

    fn staged_copy(&self, version: &str) -> Option<StagedApp> {
        let caches = self.usable_env()?.caches.as_deref()?;
        platform::staged_app(version, caches)
    }

    fn epoch(&self) -> u64 {
        self.state.lock().epoch
    }

    fn find_in_background(&'static self, version: &str, mut guard: ClaimGuard<'static>) {
        if version.is_empty() || self.usable_env().is_none() {
            return;
        }
        let version = version.to_owned();
        guard.epoch.get_or_insert_with(|| self.epoch());
        let found = crate::counted::thread_under(
            "update-prewarm-find",
            crate::counted::token(),
            move || {
                self.warm_now(&version, guard);
            },
        );
        if let Err(problem) = found {
            log::warn!("[updater] couldn't look for the staged update: {problem}");
        }
    }

    fn warm_now(&'static self, version: &str, guard: ClaimGuard<'_>) {
        let Some(staged) = self.staged_copy(version) else {
            return;
        };
        let copy = StagedCopy::of(version, &staged);
        self.warm_claimed(
            staged,
            copy,
            Verifier::this_app(),
            TIMEOUT,
            Some(PathBuf::from(LAUNCH_SERVICES_TOOL)),
            guard,
        );
    }

    fn install_after_warm(
        &'static self,
        version: &str,
        hold: Duration,
        teardown_grace: Duration,
        install: impl FnOnce(InstallOutcome) + Send + 'static,
    ) -> InstallHold {
        if version.is_empty() || self.usable_env().is_none() {
            install(InstallOutcome::Proceed);
            return InstallHold::default();
        }
        let slot = Arc::new(PendingSlot::new(Box::new(install)));
        let epoch = {
            let mut state = self.state.lock();
            state.scanning.push(Arc::clone(&slot));
            state.epoch
        };
        let timeout_slot = Arc::clone(&slot);
        let held_version = version.to_owned();
        schedule_later(crate::counted::token(), hold, move || {
            self.install_hold_ran_out(&held_version, timeout_slot, teardown_grace);
        });
        let found_slot = Arc::clone(&slot);
        let wanted = version.to_owned();
        let found = crate::counted::thread_under(
            "update-prewarm-find",
            crate::counted::token(),
            move || {
                self.warm_now(
                    &wanted,
                    ClaimGuard {
                        epoch: Some(epoch),
                        install: Some(&found_slot),
                        ..Default::default()
                    },
                );
                self.wait_for_run_or_proceed(&wanted, found_slot);
            },
        );
        let hold = InstallHold(Some(Arc::clone(&slot)));
        if let Err(problem) = found {
            log::warn!(
                "[updater] couldn't look for the staged update before installing: {problem}"
            );
            self.wait_for_run_or_proceed(version, slot);
        }
        hold
    }

    fn install_hold_ran_out(
        &'static self,
        version: &str,
        slot: Arc<PendingSlot>,
        teardown_grace: Duration,
    ) {
        let (stopping, proceed) = {
            let mut state = self.state.lock();
            if !slot.is_waiting() {
                state.untrack(&slot);
                return;
            }
            let stopping = state
                .running
                .as_ref()
                .is_some_and(|copy| copy.version == version)
                .then(|| state.attempt.clone())
                .flatten();
            match stopping {
                Some(attempt) => {
                    attempt.request_stop();
                    slot.mark_hold_ran_out(version);
                    state.untrack(&slot);
                    state.after_run.push(Arc::clone(&slot));
                    (true, None)
                }
                None => (false, state.take_to_install(version, &slot)),
            }
        };
        if stopping {
            log::warn!(
                "[updater] update prewarm didn't finish within the install hold; stopping it before installing"
            );
            let version = version.to_owned();
            schedule_later(crate::counted::token(), teardown_grace, move || {
                self.proceed_tracked(&version, &slot);
            });
            return;
        }
        if let Some(proceed) = proceed {
            proceed(InstallOutcome::Proceed);
        }
    }

    fn proceed_tracked(&self, version: &str, slot: &Arc<PendingSlot>) {
        let proceed = self.state.lock().take_to_install(version, slot);
        if let Some(proceed) = proceed {
            proceed(InstallOutcome::Proceed);
        }
    }

    fn wait_for_run_or_proceed(&'static self, version: &str, slot: Arc<PendingSlot>) {
        {
            let mut state = self.state.lock();
            let scanning = state
                .scanning
                .iter()
                .any(|waiting| Arc::ptr_eq(waiting, &slot));
            if !scanning {
                return;
            }
            state.untrack(&slot);
            if !slot.is_waiting() {
                return;
            }
            if state
                .running
                .as_ref()
                .is_some_and(|copy| copy.version == version)
            {
                state.after_run.push(slot);
                return;
            }
            state
                .proceeding
                .push((version.to_owned(), Arc::clone(&slot)));
        }
        let version = version.to_owned();
        schedule_later(crate::counted::token(), Duration::ZERO, move || {
            self.proceed_tracked(&version, &slot);
        });
    }

    #[cfg(test)]
    fn warm_staged(
        &'static self,
        staged: StagedApp,
        copy: StagedCopy,
        verifier: Verifier,
        timeout: Duration,
        unregister_with: Option<PathBuf>,
    ) -> bool {
        self.warm_claimed(
            staged,
            copy,
            verifier,
            timeout,
            unregister_with,
            ClaimGuard::default(),
        )
    }

    fn warm_claimed(
        &'static self,
        staged: StagedApp,
        copy: StagedCopy,
        verifier: Verifier,
        timeout: Duration,
        unregister_with: Option<PathBuf>,
        guard: ClaimGuard<'_>,
    ) -> bool {
        let attempt = Attempt::unstarted(copy.version.clone());
        let Some(claimed) = self.claim(&copy, Arc::clone(&attempt), guard) else {
            return false;
        };
        if claimed.replaced.is_some() {
            log::info!("[updater] a newer staged copy replaced the running update prewarm");
        }
        if !claimed.rejected.is_empty() {
            let rejected = claimed.rejected;
            schedule_later(crate::counted::token(), Duration::ZERO, move || {
                for (slot, job) in rejected {
                    if !slot.is_cancelled() {
                        job(InstallOutcome::Reject);
                    }
                }
            });
        }
        attempt.note_started();
        self.launch(
            PrewarmTarget { staged, copy },
            claimed.attempt,
            claimed.generation,
            verifier,
            timeout,
            unregister_with,
        );
        true
    }

    fn claim(
        &self,
        copy: &StagedCopy,
        attempt: Arc<Attempt>,
        guard: ClaimGuard<'_>,
    ) -> Option<Claimed> {
        let mut state = self.state.lock();
        if guard.blocks(&state, copy) {
            return None;
        }
        if guard.once_per_copy {
            state.started.insert(copy.clone());
        }
        let same_version = state
            .running
            .as_ref()
            .is_some_and(|running| running.version == copy.version);
        let rejected = if same_version {
            Vec::new()
        } else {
            std::mem::take(&mut state.after_run)
                .into_iter()
                .filter_map(|slot| slot.take_for_reject().map(|job| (slot, job)))
                .collect()
        };
        state.begin_attempt(copy);
        let replaced = state.attempt.replace(Arc::clone(&attempt));
        if let Some(replaced) = &replaced {
            replaced.request_stop();
        }
        Some(Claimed {
            attempt,
            generation: state.generation,
            replaced,
            rejected,
        })
    }

    #[cfg(test)]
    fn park_install(
        &'static self,
        version: &str,
        hold: Duration,
        install: impl FnOnce(InstallOutcome) + Send + 'static,
    ) -> InstallHold {
        self.park_install_with(version, hold, PROCEED_AFTER_TEARDOWN, install)
    }

    #[cfg(test)]
    fn park_install_with(
        &'static self,
        version: &str,
        hold: Duration,
        teardown_grace: Duration,
        install: impl FnOnce(InstallOutcome) + Send + 'static,
    ) -> InstallHold {
        let (slot, generation) = {
            let mut state = self.state.lock();
            if version.is_empty()
                || state
                    .running
                    .as_ref()
                    .is_none_or(|copy| copy.version != version)
            {
                drop(state);
                install(InstallOutcome::Proceed);
                return InstallHold::default();
            }
            let slot = Arc::new(PendingSlot::new(Box::new(install)));
            state.after_run.push(Arc::clone(&slot));
            (slot, state.generation)
        };
        let timeout_slot = Arc::clone(&slot);
        schedule_later(crate::counted::token(), hold, move || {
            if timeout_slot.is_waiting() && self.abandon(generation) {
                schedule_later(crate::counted::token(), teardown_grace, move || {
                    timeout_slot.fire(InstallOutcome::Proceed);
                });
                return;
            }
            timeout_slot.fire(InstallOutcome::Proceed);
        });
        InstallHold(Some(slot))
    }

    #[cfg(test)]
    fn abandon(&self, generation: u64) -> bool {
        let attempt = {
            let state = self.state.lock();
            if state.generation != generation || state.running.is_none() {
                return false;
            }
            state.attempt.clone()
        };
        let Some(attempt) = attempt else {
            return false;
        };
        log::warn!(
            "[updater] update prewarm didn't finish within the install hold; stopping it before installing"
        );
        attempt.request_stop();
        true
    }

    fn reject(&'static self) {
        let (attempt, rejected) = {
            let mut state = self.state.lock();
            state.invalidate_attempts();
            state.installing = None;
            let waiting = state.drain_waiting();
            let rejected: Vec<(Arc<PendingSlot>, InstallCallback)> = waiting
                .into_iter()
                .filter_map(|slot| slot.take_for_reject().map(|job| (slot, job)))
                .collect();
            (state.attempt.take(), rejected)
        };
        if let Some(attempt) = attempt {
            attempt.request_stop();
        }
        if !rejected.is_empty() {
            schedule_later(crate::counted::token(), Duration::ZERO, move || {
                for (slot, job) in rejected {
                    if !slot.is_cancelled() {
                        job(InstallOutcome::Reject);
                    }
                }
            });
        }
    }

    fn stop(&self) {
        let (attempt, waiting) = {
            let mut state = self.state.lock();
            state.invalidate_attempts();
            let waiting = state.drain_waiting();
            (state.attempt.take(), waiting)
        };
        for slot in waiting {
            slot.cancel();
        }
        if let Some(attempt) = attempt {
            attempt.request_stop();
            if !attempt.wait_ended(STOP_TEARDOWN) {
                log::warn!("[updater] the update prewarm was still tearing down at quit");
            }
        }
    }

    fn finish(&self, generation: u64, release_installs: bool) {
        let proceeds = {
            let mut state = self.state.lock();
            if state.generation != generation {
                return;
            }
            let finished = state.running.take();
            state.attempt = None;
            let waiting = std::mem::take(&mut state.after_run);
            if release_installs {
                let proceeds: Vec<InstallCallback> = waiting
                    .iter()
                    .filter_map(|slot| slot.take_to_proceed())
                    .collect();
                if !proceeds.is_empty() {
                    state.installing = finished.map(|copy| copy.version);
                }
                proceeds
            } else {
                state.detached.extend(waiting);
                Vec::new()
            }
        };
        for proceed in proceeds {
            proceed(InstallOutcome::Proceed);
        }
    }

    fn finish_on_main(&'static self, generation: u64, release_installs: bool) {
        schedule_later(crate::counted::token(), Duration::ZERO, move || {
            self.finish(generation, release_installs)
        });
    }

    fn launch(
        &'static self,
        target: PrewarmTarget,
        tried: Arc<Attempt>,
        generation: u64,
        verifier: Verifier,
        timeout: Duration,
        unregister_with: Option<PathBuf>,
    ) {
        let PrewarmTarget { staged, copy } = target;
        let env = self
            .env
            .get()
            .map(|env| env.child_env.clone())
            .unwrap_or_default();
        let token = crate::counted::token();
        let worker = Arc::clone(&tried);
        let spawned = crate::counted::thread_under("update-prewarm", token, move || {
            let waited = self.run_attempt(&worker, &staged, &env, verifier, timeout);
            let ended = worker.end_group(self.group_teardown);
            let status = if waited == STATUS_LEADER_EXITED {
                worker.leader_status().unwrap_or(STATUS_SPAWN_FAILED)
            } else {
                waited
            };
            worker.record(status);
            if status == 0 && ended {
                let mut state = self.state.lock();
                if state.generation == generation {
                    state.retry_refresh = None;
                    state.completed = Some((copy, Instant::now()));
                }
            }
            if let Some(tool) =
                unregister_with.filter(|_| worker.did_spawn() && status != STATUS_REJECTED)
            {
                unregister_bundle(&staged.bundle, &tool, UNREGISTER_DEADLINE);
            }
            self.finish_on_main(generation, ended);
        });
        if let Err(problem) = spawned {
            tried.record(STATUS_SPAWN_FAILED);
            log::warn!("[updater] couldn't start update prewarm thread: {problem}");
            self.finish_on_main(generation, true);
        }
    }

    fn run_attempt(
        &self,
        worker: &Attempt,
        staged: &StagedApp,
        env: &[(std::ffi::OsString, std::ffi::OsString)],
        verifier: Verifier,
        timeout: Duration,
    ) -> i64 {
        if worker.is_stopped() {
            return STATUS_STOPPED;
        }
        let verified = bundle_layout_is_plain(staged)
            .then(|| (verifier.bundle)(&staged.bundle))
            .flatten();
        let Some(verified) = verified else {
            log::warn!(
                "[updater] not prewarming {}: it isn't a plain bundle signed like this app",
                staged.bundle.display()
            );
            return STATUS_REJECTED;
        };
        let executable = staged.executable.clone();
        let spawned = worker.spawn(&staged.executable, env, |pid| {
            bundle_layout_is_plain(staged) && (verifier.running)(pid, &executable, &verified)
        });
        match spawned {
            Ok(Spawned::Running) => wait_child(worker, timeout),
            Ok(Spawned::Stopped) => STATUS_STOPPED,
            Ok(Spawned::Refused) => {
                log::warn!(
                    "[updater] not prewarming {}: the started copy isn't the one that was checked",
                    staged.bundle.display()
                );
                STATUS_REJECTED
            }
            Err(problem) => {
                log::warn!(
                    "[updater] couldn't prewarm update {}: {problem}",
                    worker.version
                );
                STATUS_SPAWN_FAILED
            }
        }
    }
}

fn no_symlink_on_path(path: &Path) -> bool {
    path.ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .all(|ancestor| {
            std::fs::symlink_metadata(ancestor).is_ok_and(|meta| !meta.file_type().is_symlink())
        })
}

fn bundle_layout_is_plain(staged: &StagedApp) -> bool {
    let macos = staged.bundle.join("Contents").join("MacOS");
    staged.executable.parent() == Some(macos.as_path())
        && is_plain_dir(&staged.bundle)
        && is_plain_dir(&staged.bundle.join("Contents"))
        && is_plain_dir(&macos)
        && is_executable_file(&staged.executable)
        && no_symlink_on_path(&staged.executable)
}

pub fn last_run_for_current_build() -> Option<PrewarmRecord> {
    platform::last_run_for_current_build()
}

pub struct BundleInfo {
    pub bundle_id: String,
    pub version: String,
    pub executable: String,
}

mod platform {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSNumber, NSString};

    use super::{BundleInfo, LAST_RUN_KEY, PrewarmRecord, StagedApp, staged_app_in};

    const K_SEC_CS_DEFAULT_FLAGS: u32 = 0;
    const K_SEC_CS_CHECK_ALL_ARCHITECTURES: u32 = 1 << 0;
    const K_SEC_CS_CHECK_NESTED_CODE: u32 = 1 << 3;
    const K_SEC_CS_STRICT_VALIDATE: u32 = 1 << 4;
    const K_SEC_CS_RESTRICT_SYMLINKS: u32 = 1 << 7;
    const K_SEC_CS_SIGNING_INFORMATION: u32 = 1 << 1;
    const K_SEC_CS_DYNAMIC_INFORMATION: u32 = 1 << 3;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;
    const ERR_SEC_SUCCESS: i32 = 0;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            buffer: *const u8,
            buf_len: isize,
            is_directory: u8,
        ) -> *const c_void;
        fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *mut c_void;
        fn CFNumberCreate(
            allocator: *const c_void,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> *mut c_void;
        fn CFDataGetLength(data: *const c_void) -> isize;
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFGetTypeID(object: *const c_void) -> usize;
        fn CFDataGetTypeID() -> usize;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecCodeCopySelf(flags: u32, self_code: *mut *const c_void) -> i32;
        fn SecCodeCopyStaticCode(
            code: *const c_void,
            flags: u32,
            static_code: *mut *const c_void,
        ) -> i32;
        fn SecCodeCopyDesignatedRequirement(
            code: *const c_void,
            flags: u32,
            requirement: *mut *const c_void,
        ) -> i32;
        fn SecStaticCodeCreateWithPath(
            path: *const c_void,
            flags: u32,
            static_code: *mut *const c_void,
        ) -> i32;
        fn SecStaticCodeCheckValidity(
            static_code: *const c_void,
            flags: u32,
            requirement: *const c_void,
        ) -> i32;
        fn SecCodeCopyGuestWithAttributes(
            host: *const c_void,
            attributes: *const c_void,
            flags: u32,
            guest: *mut *const c_void,
        ) -> i32;
        fn SecCodeCheckValidity(code: *const c_void, flags: u32, requirement: *const c_void)
        -> i32;
        fn SecCodeCopySigningInformation(
            code: *const c_void,
            flags: u32,
            information: *mut *const c_void,
        ) -> i32;
        static kSecCodeInfoUnique: *const c_void;
        static kSecGuestAttributePid: *const c_void;
    }

    struct CfRef(*const c_void);

    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn own_requirement() -> Option<CfRef> {
        let mut running: *const c_void = std::ptr::null();
        if unsafe { SecCodeCopySelf(K_SEC_CS_DEFAULT_FLAGS, &mut running) } != ERR_SEC_SUCCESS
            || running.is_null()
        {
            return None;
        }
        let running = CfRef(running);
        let mut static_code: *const c_void = std::ptr::null();
        if unsafe { SecCodeCopyStaticCode(running.0, K_SEC_CS_DEFAULT_FLAGS, &mut static_code) }
            != ERR_SEC_SUCCESS
            || static_code.is_null()
        {
            return None;
        }
        let static_code = CfRef(static_code);
        let mut requirement: *const c_void = std::ptr::null();
        if unsafe {
            SecCodeCopyDesignatedRequirement(
                static_code.0,
                K_SEC_CS_DEFAULT_FLAGS,
                &mut requirement,
            )
        } != ERR_SEC_SUCCESS
            || requirement.is_null()
        {
            return None;
        }
        Some(CfRef(requirement))
    }

    fn owned(status: i32, object: *const c_void) -> Option<CfRef> {
        (status == ERR_SEC_SUCCESS && !object.is_null()).then_some(CfRef(object))
    }

    fn cdhash_of(code: &CfRef, flags: u32) -> Option<Vec<u8>> {
        let mut information: *const c_void = std::ptr::null();
        let information = owned(
            unsafe { SecCodeCopySigningInformation(code.0, flags, &mut information) },
            information,
        )?;
        let unique = unsafe { CFDictionaryGetValue(information.0, kSecCodeInfoUnique) };
        if unique.is_null() || unsafe { CFGetTypeID(unique) != CFDataGetTypeID() } {
            return None;
        }
        let length = usize::try_from(unsafe { CFDataGetLength(unique) }).ok()?;
        let bytes = unsafe { CFDataGetBytePtr(unique) };
        if bytes.is_null() || length == 0 {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec())
    }

    pub fn signed_like_this_app(bundle: &Path) -> Option<Vec<u8>> {
        let requirement = own_requirement()?;
        let bytes = bundle.as_os_str().as_bytes();
        let url = unsafe {
            CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                1,
            )
        };
        let url = owned(ERR_SEC_SUCCESS, url)?;
        let mut code: *const c_void = std::ptr::null();
        let code = owned(
            unsafe { SecStaticCodeCreateWithPath(url.0, K_SEC_CS_DEFAULT_FLAGS, &mut code) },
            code,
        )?;
        let valid = unsafe {
            SecStaticCodeCheckValidity(
                code.0,
                K_SEC_CS_CHECK_NESTED_CODE
                    | K_SEC_CS_CHECK_ALL_ARCHITECTURES
                    | K_SEC_CS_STRICT_VALIDATE
                    | K_SEC_CS_RESTRICT_SYMLINKS,
                requirement.0,
            ) == ERR_SEC_SUCCESS
        };
        if !valid {
            return None;
        }
        cdhash_of(&code, K_SEC_CS_SIGNING_INFORMATION)
    }

    fn launched_path(pid: i32) -> Option<PathBuf> {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let written =
            unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        let written = usize::try_from(written).ok().filter(|n| *n > 0)?;
        buffer.truncate(written);
        std::fs::canonicalize(std::ffi::OsStr::from_bytes(&buffer)).ok()
    }

    pub fn runs_verified_code(pid: i32, executable: &Path, verified: &[u8]) -> bool {
        if verified.is_empty() {
            return false;
        }
        let Some(requirement) = own_requirement() else {
            return false;
        };
        let pid_number = unsafe {
            CFNumberCreate(
                std::ptr::null(),
                K_CF_NUMBER_SINT32_TYPE,
                (&raw const pid).cast(),
            )
        };
        let Some(pid_number) = owned(ERR_SEC_SUCCESS, pid_number.cast_const()) else {
            return false;
        };
        let keys = [unsafe { kSecGuestAttributePid }];
        let values = [pid_number.0];
        let attributes = unsafe {
            CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        let Some(attributes) = owned(ERR_SEC_SUCCESS, attributes.cast_const()) else {
            return false;
        };
        let mut guest: *const c_void = std::ptr::null();
        let Some(guest) = owned(
            unsafe {
                SecCodeCopyGuestWithAttributes(
                    std::ptr::null(),
                    attributes.0,
                    K_SEC_CS_DEFAULT_FLAGS,
                    &mut guest,
                )
            },
            guest,
        ) else {
            return false;
        };
        if unsafe { SecCodeCheckValidity(guest.0, K_SEC_CS_DEFAULT_FLAGS, requirement.0) }
            != ERR_SEC_SUCCESS
        {
            return false;
        }
        let running = cdhash_of(&guest, K_SEC_CS_DYNAMIC_INFORMATION);
        let expected = std::fs::canonicalize(executable).ok();
        running.as_deref() == Some(verified) && expected.is_some() && launched_path(pid) == expected
    }

    pub fn read_bundle_info(bundle: &Path) -> Option<BundleInfo> {
        let plist = bundle.join("Contents/Info.plist");
        let text = plist.to_str()?;
        autoreleasepool(|_| {
            let path = NSString::from_str(text);
            let dict: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSDictionary), dictionaryWithContentsOfFile: &*path] };
            let dict = dict?;
            let get = |key: &str| -> Option<String> {
                let key = NSString::from_str(key);
                let value: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*dict, objectForKey: &*key] };
                let text = value?.downcast::<NSString>().ok()?;
                Some(text.to_string())
            };
            Some(BundleInfo {
                bundle_id: get("CFBundleIdentifier")?,
                version: get("CFBundleVersion")?,
                executable: get("CFBundleExecutable")?,
            })
        })
    }

    fn main_bundle_string(key: &str) -> Option<String> {
        autoreleasepool(|_| {
            let bundle: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSBundle), mainBundle] };
            let bundle = bundle?;
            let key = NSString::from_str(key);
            let value: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
            let text = value?.downcast::<NSString>().ok()?;
            let text = text.to_string();
            (!text.is_empty()).then_some(text)
        })
    }

    pub fn staged_app(version: &str, caches: &Path) -> Option<StagedApp> {
        let bundle_id = main_bundle_string("CFBundleIdentifier")?;
        staged_app_in(version, &bundle_id, caches)
    }

    pub fn save_last_run(version: &str, status: i64, ms: i64) {
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
        autoreleasepool(|_| {
            let defaults: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
            let Some(defaults) = defaults else {
                return;
            };
            let dict: Retained<AnyObject> =
                unsafe { msg_send![class!(NSMutableDictionary), dictionaryWithCapacity: 4usize] };
            let build_key = NSString::from_str("build");
            let build_val = NSString::from_str(version);
            let at_key = NSString::from_str("at");
            let at_val = NSNumber::new_f64(at_ms);
            let ms_key = NSString::from_str("ms");
            let ms_val = NSNumber::new_i64(ms);
            let status_key = NSString::from_str("status");
            let status_val = NSNumber::new_i64(status);
            let pref_key = NSString::from_str(LAST_RUN_KEY);
            unsafe {
                let _: () = msg_send![&*dict, setObject: &*build_val, forKey: &*build_key];
                let _: () = msg_send![&*dict, setObject: &*at_val, forKey: &*at_key];
                let _: () = msg_send![&*dict, setObject: &*ms_val, forKey: &*ms_key];
                let _: () = msg_send![&*dict, setObject: &*status_val, forKey: &*status_key];
                let _: () = msg_send![&*defaults, setObject: &*dict, forKey: &*pref_key];
            }
        });
    }

    pub fn last_run_for_current_build() -> Option<PrewarmRecord> {
        let current = main_bundle_string("CFBundleVersion")?;
        autoreleasepool(|_| {
            let defaults: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
            let defaults = defaults?;
            let pref_key = NSString::from_str(LAST_RUN_KEY);
            let dict: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*defaults, dictionaryForKey: &*pref_key] };
            let dict = dict?;
            let build_key = NSString::from_str("build");
            let build_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*build_key] };
            let build = build_val?.downcast::<NSString>().ok()?.to_string();
            if build != current {
                return None;
            }
            let status_key = NSString::from_str("status");
            let status_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*status_key] };
            let status = status_val?.downcast::<NSNumber>().ok()?.as_i64();
            let at_key = NSString::from_str("at");
            let at_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*at_key] };
            let at_ms = at_val?.downcast::<NSNumber>().ok()?.as_f64() as i64;
            let ms_key = NSString::from_str("ms");
            let ms_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*ms_key] };
            let ms = ms_val
                .and_then(|val| val.downcast::<NSNumber>().ok())
                .map_or(0, |n| n.as_i64());
            Some(PrewarmRecord { status, at_ms, ms })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bundle(root: &Path, bundle_id: &str, version: &str, exec_name: &str) -> PathBuf {
        let contents = root.join("Contents");
        let macos = contents.join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(
            contents.join("Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
                 <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\
                 <plist version=\"1.0\"><dict>\
                 <key>CFBundleIdentifier</key><string>{bundle_id}</string>\
                 <key>CFBundleVersion</key><string>{version}</string>\
                 <key>CFBundleExecutable</key><string>{exec_name}</string>\
                 </dict></plist>"
            ),
        )
        .unwrap();
        let exe = macos.join(exec_name);
        write_script(&exe, "#!/bin/sh\nexit 0\n");
        exe
    }

    fn write_script(path: &Path, body: &str) {
        let status = Command::new("/bin/sh")
            .arg("-c")
            .arg("printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"")
            .arg("sh")
            .arg(body)
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn finds_matching_staged_bundle_and_ignores_symlinks_and_other_bundles() {
        let dir = tempfile::tempdir().unwrap();
        let caches = dir.path();
        let install = caches
            .join("dev.ardia.browser")
            .join("org.sparkle-project.Sparkle")
            .join("Installation");
        let app_dir = install.join("abc123").join("Ardia.app");
        let exe = make_bundle(&app_dir, "dev.ardia.browser", "146", "ardia");
        let other = install.join("def456").join("Other.app");
        make_bundle(&other, "com.example.other", "146", "other");
        let old = install.join("ghi789").join("Ardia.app");
        make_bundle(&old, "dev.ardia.browser", "145", "ardia");

        let found = staged_app_in("146", "dev.ardia.browser", caches).expect("staged app");
        assert_eq!(found.bundle, std::fs::canonicalize(&app_dir).unwrap());
        assert_eq!(found.executable, std::fs::canonicalize(&exe).unwrap());
        assert_eq!(staged_app_in("147", "dev.ardia.browser", caches), None);
    }

    #[test]
    fn installation_root_rejects_symlinks_in_path() {
        let dir = tempfile::tempdir().unwrap();
        let caches = dir.path().join("caches");
        let real = dir.path().join("real");
        std::fs::create_dir_all(real.join("Installation")).unwrap();
        std::fs::create_dir_all(caches.join("dev.ardia.browser")).unwrap();
        std::os::unix::fs::symlink(
            &real,
            caches
                .join("dev.ardia.browser")
                .join("org.sparkle-project.Sparkle"),
        )
        .unwrap();
        assert_eq!(installation_root("dev.ardia.browser", &caches), None);
    }

    #[test]
    fn sanitized_env_strips_dyld_and_sets_prewarm_flag() {
        let env = sanitized_env([
            ("PATH".into(), "/usr/bin".into()),
            ("DYLD_INSERT_LIBRARIES".into(), "/tmp/evil.dylib".into()),
            ("DYLD_LIBRARY_PATH".into(), "/tmp".into()),
            ("ARDIA_PREWARM".into(), "0".into()),
        ]);
        assert!(
            env.iter()
                .all(|(k, _)| !k.to_string_lossy().starts_with("DYLD_"))
        );
        assert!(env.iter().any(|(k, v)| k == "PATH" && v == "/usr/bin"));
        assert!(
            env.iter()
                .filter(|(k, _)| k == crate::cli::PREWARM_ENV)
                .count()
                == 1
        );
        assert!(
            env.iter()
                .any(|(k, v)| k == crate::cli::PREWARM_ENV && v == "1")
        );
    }

    #[test]
    fn prewarm_record_labels_zero_as_done_and_nonzero_as_failed() {
        assert_eq!(
            PrewarmRecord {
                status: 0,
                at_ms: 1000,
                ms: 500
            }
            .label(),
            "done"
        );
        assert_eq!(
            PrewarmRecord {
                status: STATUS_REJECTED,
                at_ms: 1000,
                ms: 10
            }
            .label(),
            "failed"
        );
    }

    #[test]
    fn unregister_bundle_enforces_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let slow = dir.path().join("slow-tool");
        write_script(&slow, "#!/bin/sh\nexec sleep 10\n");
        let started = Instant::now();
        let ok = unregister_bundle(dir.path(), &slow, Duration::from_millis(120));
        assert!(!ok);
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn unregister_bundle_returns_false_on_nonzero_exit() {
        let dir = tempfile::tempdir().unwrap();
        let fail = dir.path().join("fail-tool");
        write_script(&fail, "#!/bin/sh\nexit 1\n");
        let pass = dir.path().join("pass-tool");
        write_script(&pass, "#!/bin/sh\nexit 0\n");
        assert!(!unregister_bundle(
            dir.path(),
            &fail,
            Duration::from_secs(2)
        ));
        assert!(unregister_bundle(dir.path(), &pass, Duration::from_secs(2)));
    }

    fn guard(epoch: Option<u64>, install: Option<&Arc<PendingSlot>>) -> ClaimGuard<'_> {
        ClaimGuard {
            epoch,
            install,
            once_per_copy: false,
            ..Default::default()
        }
    }

    fn fresh_prewarmer() -> &'static Prewarmer {
        let prewarmer: &'static Prewarmer =
            Box::leak(Box::new(Prewarmer::with_group_teardown(EVENTUALLY)));
        prewarmer
            .env
            .set(PrewarmEnv {
                disabled: false,
                caches: None,
                child_env: sanitized_env(std::env::vars_os()),
            })
            .expect("fresh prewarmer");
        prewarmer
    }

    fn trusting() -> Verifier {
        Verifier {
            bundle: |_| Some(vec![1]),
            running: |_, _, _| true,
        }
    }

    fn test_env() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        sanitized_env(std::env::vars_os())
    }

    fn wait_until(cond: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + EVENTUALLY;
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        cond()
    }

    const EVENTUALLY: Duration = Duration::from_secs(30);

    const KINFO_PROC_SIZE: usize = 648;

    const KINFO_PROC_STAT_OFFSET: usize = 36;

    fn process_state(pid: libc::pid_t) -> Option<((i64, i64), bool)> {
        let mut buffer = [0u8; KINFO_PROC_SIZE];
        let mut length = buffer.len();
        let mut name = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
        let read = unsafe {
            libc::sysctl(
                name.as_mut_ptr(),
                name.len() as libc::c_uint,
                buffer.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        assert_eq!(
            read,
            0,
            "sysctl(KERN_PROC_PID) failed for {pid}: {}",
            std::io::Error::last_os_error()
        );
        if length == 0 {
            return None;
        }
        assert_eq!(length, KINFO_PROC_SIZE);
        let seconds = i64::from_ne_bytes(buffer[0..8].try_into().unwrap());
        let micros = i32::from_ne_bytes(buffer[8..12].try_into().unwrap());
        let zombie = u32::from(buffer[KINFO_PROC_STAT_OFFSET]) == libc::SZOMB;
        Some(((seconds, i64::from(micros)), zombie))
    }

    #[derive(Clone, Copy, Debug)]
    struct ProcessSeen {
        pid: libc::pid_t,
        started: (i64, i64),
    }

    impl ProcessSeen {
        fn of(pid: libc::pid_t) -> Option<Self> {
            let (started, zombie) = process_state(pid)?;
            (!zombie).then_some(Self { pid, started })
        }

        fn track(pid: libc::pid_t) -> Self {
            Self::of(pid).expect("the process is running when it is first seen")
        }

        fn alive(&self) -> bool {
            matches!(
                process_state(self.pid),
                Some((started, false)) if started == self.started
            )
        }
    }

    fn read_pid(path: &Path) -> Option<libc::pid_t> {
        std::fs::read_to_string(path).ok()?.trim().parse().ok()
    }

    fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        (dir, root)
    }

    fn staged_with_script(root: &Path, name: &str, body: &str) -> (StagedApp, StagedCopy) {
        let bundle = root.join(name);
        let exe = make_bundle(&bundle, "dev.ardia.browser", "146", "ardia");
        write_script(&exe, body);
        let staged = StagedApp {
            bundle: bundle.clone(),
            executable: exe,
            modified: std::fs::symlink_metadata(&bundle)
                .unwrap()
                .modified()
                .unwrap(),
        };
        let copy = StagedCopy::of("146", &staged);
        (staged, copy)
    }

    fn pid_recording_sleeper(pid_file: &Path) -> String {
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 10\n",
            pid_file.display()
        )
    }

    fn parked_copy() -> StagedCopy {
        StagedCopy {
            version: "146".into(),
            bundle: PathBuf::from("/tmp/Ardia.app"),
            executable: PathBuf::from("/tmp/Ardia.app/Contents/MacOS/ardia"),
            modified: UNIX_EPOCH,
            executable_modified: UNIX_EPOCH,
        }
    }

    #[test]
    fn reject_and_cancel_handle_parked_installs_without_spawning() {
        let prewarmer = fresh_prewarmer();
        prewarmer.state.lock().running = Some(parked_copy());
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_millis(600), move |outcome| {
            let _ = tx.send(outcome);
        });
        prewarmer.reject();
        assert_eq!(rx.recv_timeout(EVENTUALLY).unwrap(), InstallOutcome::Reject);
        assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());

        prewarmer.state.lock().running = Some(parked_copy());
        let (tx, rx) = std::sync::mpsc::channel();
        let hold = prewarmer.park_install("146", Duration::from_millis(600), move |outcome| {
            let _ = tx.send(outcome);
        });
        hold.cancel();
        prewarmer.reject();
        assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());
    }

    #[test]
    fn parking_an_empty_build_proceeds_at_once() {
        let prewarmer = fresh_prewarmer();
        prewarmer.state.lock().running = Some(StagedCopy {
            version: String::new(),
            ..parked_copy()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let hold = prewarmer.park_install("", Duration::from_secs(5), move |outcome| {
            let _ = tx.send(outcome);
        });
        assert_eq!(
            rx.recv_timeout(EVENTUALLY).unwrap(),
            InstallOutcome::Proceed
        );
        assert!(hold.0.is_none());
        assert!(prewarmer.state.lock().after_run.is_empty());
    }

    fn is_holding(pending: &PendingInstall) -> bool {
        pending
            .0
            .lock()
            .as_ref()
            .is_some_and(|hold| hold.0.is_some())
    }

    struct ClearsOnDrop(PendingInstall);

    impl Drop for ClearsOnDrop {
        fn drop(&mut self) {
            self.0.clear();
        }
    }

    #[test]
    fn replacing_a_pending_install_drops_the_old_callback_outside_its_locks() {
        let pending = PendingInstall::default();
        let reentrant = ClearsOnDrop(pending.clone());
        let slot = Arc::new(PendingSlot::new(Box::new(move |_| {
            let _keep = &reentrant;
        })));
        pending.replace(Some(InstallHold(Some(Arc::clone(&slot)))));
        assert!(is_holding(&pending));
        let (done, finished) = std::sync::mpsc::channel();
        let replacer = pending.clone();
        std::thread::spawn(move || {
            replacer.replace(Some(InstallHold::default()));
            let _ = done.send(());
        });
        assert!(
            finished.recv_timeout(EVENTUALLY).is_ok(),
            "replacing a hold whose callback re-enters the pending slot deadlocked"
        );
        assert!(slot.is_cancelled());
        assert!(!is_holding(&pending));
    }

    #[test]
    fn completed_prewarm_reuses_same_staged_copy_and_retries_after_failure_or_replacement() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let (staged, copy) = staged_with_script(&root, "Ardia.app", "#!/bin/sh\nexit 0\n");
        assert!(prewarmer.warm_staged(staged.clone(), copy.clone(), trusting(), EVENTUALLY, None));
        assert!(wait_until(|| {
            let s = prewarmer.state.lock();
            s.running.is_none() && s.completed.as_ref().map(|(done, _)| done) == Some(&copy)
        }));
        assert!(!prewarmer.warm_staged(staged, copy, trusting(), EVENTUALLY, None));

        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_secs(5), move |outcome| {
            let _ = tx.send(outcome);
        });
        assert_eq!(
            rx.recv_timeout(EVENTUALLY).unwrap(),
            InstallOutcome::Proceed
        );

        let (replaced, replaced_copy) =
            staged_with_script(&root, "Ardia-new.app", "#!/bin/sh\nexit 1\n");
        assert!(prewarmer.warm_staged(
            replaced.clone(),
            replaced_copy.clone(),
            trusting(),
            EVENTUALLY,
            None
        ));
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        assert_eq!(prewarmer.state.lock().completed, None);
        assert!(prewarmer.warm_staged(replaced, replaced_copy, trusting(), EVENTUALLY, None));
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        prewarmer.stop();
    }

    #[test]
    fn install_intent_only_refreshes_a_stale_completed_build_and_debounces_misses() {
        let prewarmer = Prewarmer::new();
        let mut state = prewarmer.state.lock();
        let done = Instant::now();
        let stale = done + STALE_AFTER;
        let copy = parked_copy();
        assert!(ClaimGuard::intent(&mut state, "146", stale).is_none());
        state.completed = Some((copy.clone(), done));
        assert!(ClaimGuard::intent(&mut state, "146", stale - Duration::from_nanos(1)).is_none());
        assert!(ClaimGuard::intent(&mut state, "147", stale).is_none());
        let guard = ClaimGuard::intent(&mut state, "146", stale).unwrap();
        assert!(!guard.blocks(&state, &copy));
        assert!(ClaimGuard::intent(&mut state, "146", stale + Duration::from_secs(1)).is_none());
        assert!(ClaimGuard::intent(&mut state, "146", stale + STALE_AFTER).is_some());
        state.completed = Some((copy.clone(), stale));
        assert!(guard.blocks(&state, &copy));
    }

    #[test]
    fn install_intent_yields_to_install_replacement_or_shutdown_during_discovery() {
        let prewarmer = Prewarmer::new();
        let mut state = prewarmer.state.lock();
        let done = Instant::now();
        let copy = parked_copy();
        state.completed = Some((copy.clone(), done));
        let stale = done + STALE_AFTER;
        let slot = Arc::new(PendingSlot::new(Box::new(|_| {})));
        state.scanning.push(slot.clone());
        assert!(ClaimGuard::intent(&mut state, "146", stale).is_none());
        state.scanning.clear();
        let guard = ClaimGuard::intent(&mut state, "146", stale).unwrap();
        state.scanning.push(slot);
        assert!(guard.blocks(&state, &copy));
        state.scanning.clear();
        state.installing = Some(copy.version.clone());
        assert!(guard.blocks(&state, &copy));
        state.installing = None;
        let mut replacement = copy.clone();
        replacement.executable_modified += Duration::from_secs(1);
        assert!(guard.blocks(&state, &replacement));
        state.running = Some(replacement);
        assert!(guard.blocks(&state, &copy));
        state.running = None;
        assert!(!guard.blocks(&state, &copy));
        state.epoch += 1;
        assert!(guard.blocks(&state, &copy));
    }

    #[test]
    fn failed_intent_refresh_keeps_only_the_same_copy_eligible_after_cooldown() {
        let prewarmer = Prewarmer::new();
        let copy = parked_copy();
        let done = Instant::now();
        let stale = done + STALE_AFTER;
        let intent = |at| ClaimGuard::intent(&mut prewarmer.state.lock(), &copy.version, at);
        prewarmer.state.lock().completed = Some((copy.clone(), done));
        let mut refresh = intent(stale).unwrap();
        let install = Arc::new(PendingSlot::new(Box::new(|_| {})));
        for attempt in 1..=2 {
            let claimed = prewarmer
                .claim(&copy, Attempt::unstarted(copy.version.clone()), refresh)
                .unwrap();
            let due = stale + STALE_AFTER * attempt;
            assert!(intent(due).is_none());
            prewarmer.finish(claimed.generation, true);
            assert!(prewarmer.state.lock().completed.is_none());
            assert!(!guard(None, Some(&install)).blocks(&prewarmer.state.lock(), &copy));
            assert!(intent(due - Duration::from_nanos(1)).is_none());
            refresh = intent(due).expect("failed refresh can retry after its cooldown");
            assert!(!refresh.blocks(&prewarmer.state.lock(), &copy));
        }
        let mut replacement = copy.clone();
        replacement.executable_modified += Duration::from_secs(1);
        assert!(refresh.blocks(&prewarmer.state.lock(), &replacement));
        let claimed = prewarmer
            .claim(
                &replacement,
                Attempt::unstarted(copy.version.clone()),
                ClaimGuard::default(),
            )
            .unwrap();
        prewarmer.finish(claimed.generation, true);
        assert!(refresh.blocks(&prewarmer.state.lock(), &copy));
        assert!(intent(stale + STALE_AFTER * 3).is_none());
    }

    #[test]
    fn failed_refresh_cannot_revive_after_shutdown_or_rejection() {
        for reject in [false, true] {
            let prewarmer = fresh_prewarmer();
            let copy = parked_copy();
            let done = Instant::now();
            prewarmer.state.lock().completed = Some((copy.clone(), done));
            let intent = |at| ClaimGuard::intent(&mut prewarmer.state.lock(), &copy.version, at);
            let refresh = intent(done + STALE_AFTER).unwrap();
            let claimed = prewarmer
                .claim(&copy, Attempt::unstarted(copy.version.clone()), refresh)
                .unwrap();
            prewarmer.finish(claimed.generation, true);
            if reject {
                prewarmer.reject();
            } else {
                prewarmer.stop();
            }
            assert!(intent(done + STALE_AFTER * 2).is_none());
            assert!(refresh.blocks(&prewarmer.state.lock(), &copy));
        }
    }

    #[test]
    fn a_prompt_reruns_a_completed_copy_only_once_it_is_stale() {
        let prewarmer = Prewarmer::new();
        let copy = parked_copy();
        let finished = Instant::now();
        prewarmer.state.lock().completed = Some((copy.clone(), finished));
        let claim = |guard| {
            prewarmer
                .claim(&copy, Attempt::unstarted("146".into()), guard)
                .is_some()
        };
        let stale = ClaimGuard::prompt(finished + STALE_AFTER);
        assert!(!claim(ClaimGuard::prompt(
            finished + STALE_AFTER - Duration::from_secs(1)
        )));
        assert!(!claim(ClaimGuard::default()));
        let install = Arc::new(PendingSlot::new(Box::new(|_| {})));
        assert!(!claim(guard(None, Some(&install))));
        assert!(claim(stale));
        assert!(!claim(stale));
    }

    #[test]
    fn reject_delivers_rejected_outcome_and_blocks_hold_timer() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let (staged, copy) = staged_with_script(&root, "Ardia.app", "#!/bin/sh\nexec sleep 10\n");
        assert!(prewarmer.warm_staged(staged, copy, trusting(), EVENTUALLY, None));
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_millis(600), move |outcome| {
            let _ = tx.send(outcome);
        });
        prewarmer.reject();
        assert_eq!(rx.recv_timeout(EVENTUALLY).unwrap(), InstallOutcome::Reject);
        assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());
        prewarmer.stop();
    }

    #[test]
    fn rejecting_pending_install_answers_once_even_after_a_deferred_reject_is_queued() {
        let pending = PendingInstall::default();
        let (tx, rx) = std::sync::mpsc::channel();
        pending.replace(Some(hold_for_test(move |outcome| {
            let _ = tx.send(outcome);
        })));
        pending.reject();
        assert_eq!(rx.try_recv().unwrap(), InstallOutcome::Reject);
        assert!(rx.try_recv().is_err());

        let prewarmer = fresh_prewarmer();
        let (slot, rx) = recording_slot();
        prewarmer.state.lock().after_run.push(Arc::clone(&slot));
        pending.replace(Some(InstallHold(Some(Arc::clone(&slot)))));
        prewarmer.reject();
        pending.reject();
        assert_eq!(rx.recv_timeout(EVENTUALLY).unwrap(), InstallOutcome::Reject);
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        prewarmer.stop();
    }

    #[test]
    fn cancel_handle_prevents_proceed_reject_and_timeout() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let (staged, copy) = staged_with_script(&root, "Ardia.app", "#!/bin/sh\nexec sleep 10\n");
        assert!(prewarmer.warm_staged(staged, copy, trusting(), EVENTUALLY, None));
        let (tx, rx) = std::sync::mpsc::channel();
        let hold = prewarmer.park_install("146", Duration::from_millis(600), move |outcome| {
            let _ = tx.send(outcome);
        });
        hold.cancel();
        prewarmer.reject();
        assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());
        prewarmer.stop();
    }

    #[test]
    fn install_waits_from_the_moment_it_is_chosen_and_proceeds_when_no_copy_is_found() {
        let prewarmer = fresh_prewarmer();
        let (tx, rx) = std::sync::mpsc::channel();
        let chosen_at = Instant::now();
        let hold = prewarmer.install_after_warm(
            "146",
            EVENTUALLY * 4,
            Duration::from_secs(5),
            move |outcome| {
                let _ = tx.send(outcome);
            },
        );
        assert!(
            chosen_at.elapsed() < Duration::from_secs(2),
            "choosing Install must not look for the staged copy on the calling thread"
        );
        assert!(hold.0.is_some());
        assert_eq!(
            rx.recv_timeout(EVENTUALLY).unwrap(),
            InstallOutcome::Proceed
        );
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn an_unconfigured_prewarmer_never_holds_an_install() {
        let prewarmer: &'static Prewarmer = Box::leak(Box::new(Prewarmer::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        let hold = prewarmer.install_after_warm(
            "146",
            Duration::from_secs(10),
            Duration::from_secs(5),
            move |outcome| {
                let _ = tx.send(outcome);
            },
        );
        assert!(hold.0.is_none());
        assert_eq!(rx.try_recv().unwrap(), InstallOutcome::Proceed);
    }

    #[test]
    fn an_incomplete_teardown_keeps_parked_installs_until_their_own_deadline() {
        let prewarmer = fresh_prewarmer();
        prewarmer.state.lock().running = Some(parked_copy());
        let generation = prewarmer.state.lock().generation;
        let (tx, rx) = std::sync::mpsc::channel();
        let parked_at = Instant::now();
        let _hold = prewarmer.park_install_with(
            "146",
            Duration::from_secs(3),
            Duration::from_secs(5),
            move |outcome| {
                let _ = tx.send(outcome);
            },
        );
        prewarmer.finish(generation, false);
        assert!(prewarmer.state.lock().running.is_none());
        assert!(
            rx.recv_timeout(Duration::from_millis(250)).is_err(),
            "an install was released before the prewarm's processes were confirmed gone"
        );
        assert_eq!(
            rx.recv_timeout(EVENTUALLY).unwrap(),
            InstallOutcome::Proceed
        );
        assert!(parked_at.elapsed() >= Duration::from_secs(3));
    }

    #[test]
    fn launch_services_unregistration_finishes_before_the_install_proceeds() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let marker = root.join("unregistered");
        let tool = root.join("slow-lsregister");
        write_script(
            &tool,
            &format!(
                "#!/bin/sh
sleep 0.3
touch '{}'
",
                marker.display()
            ),
        );
        let (staged, copy) = staged_with_script(
            &root,
            "Ardia.app",
            "#!/bin/sh
sleep 0.2
",
        );
        assert!(prewarmer.warm_staged(staged, copy, trusting(), EVENTUALLY, Some(tool)));
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_secs(20), move |outcome| {
            let _ = tx.send((outcome, marker.exists()));
        });
        let (outcome, unregistered) = rx.recv_timeout(EVENTUALLY).unwrap();
        assert_eq!(outcome, InstallOutcome::Proceed);
        assert!(
            unregistered,
            "the install went ahead before the staged copy was unregistered"
        );
    }

    #[test]
    fn only_one_discovery_claims_a_copy_and_a_cancelled_one_claims_nothing() {
        let prewarmer = fresh_prewarmer();
        let copy = parked_copy();
        let first = Attempt::unstarted("146".into());
        let claimed = prewarmer
            .claim(
                &copy,
                Arc::clone(&first),
                guard(Some(prewarmer.epoch()), None),
            )
            .expect("the first discovery claims the copy");
        assert!(claimed.replaced.is_none());
        assert!(
            prewarmer
                .claim(&copy, Attempt::unstarted("146".into()), guard(None, None))
                .is_none(),
            "a second discovery of the same copy must not launch it again"
        );

        let before_cancel = prewarmer.epoch();
        prewarmer.reject();
        assert!(first.is_stopped());
        assert!(
            prewarmer
                .claim(
                    &copy,
                    Attempt::unstarted("146".into()),
                    guard(Some(before_cancel), None)
                )
                .is_none(),
            "a discovery that started before a skip or quit must not launch afterwards"
        );
        assert!(prewarmer.state.lock().running.is_none());
        assert!(
            prewarmer
                .claim(
                    &copy,
                    Attempt::unstarted("146".into()),
                    guard(Some(prewarmer.epoch()), None)
                )
                .is_some(),
            "a discovery that starts after the skip still can"
        );
        prewarmer.stop();
    }

    #[test]
    fn a_scan_that_lost_its_epoch_never_marks_the_copy_as_started() {
        let prewarmer = fresh_prewarmer();
        let stale = prewarmer.epoch();
        prewarmer.reject();
        let once = ClaimGuard {
            epoch: Some(stale),
            install: None,
            once_per_copy: true,
            ..Default::default()
        };
        assert!(
            prewarmer
                .claim(&parked_copy(), Attempt::unstarted("146".into()), once)
                .is_none()
        );
        assert!(
            prewarmer.state.lock().started.is_empty(),
            "a cancelled start must not stop a later start of the same copy"
        );
        let fresh = ClaimGuard {
            epoch: Some(prewarmer.epoch()),
            ..once
        };
        assert!(
            prewarmer
                .claim(&parked_copy(), Attempt::unstarted("146".into()), fresh)
                .is_some()
        );
        assert!(prewarmer.state.lock().started.contains(&parked_copy()));
        assert!(
            prewarmer
                .claim(&parked_copy(), Attempt::unstarted("146".into()), fresh)
                .is_none()
        );
        prewarmer.stop();
    }

    #[test]
    fn a_replaced_attempt_is_stopped_before_the_claim_lets_go() {
        let prewarmer = fresh_prewarmer();
        let first = Attempt::unstarted("146".into());
        assert!(
            prewarmer
                .claim(&parked_copy(), Arc::clone(&first), guard(None, None))
                .is_some()
        );
        let newer = StagedCopy {
            bundle: PathBuf::from("/tmp/Ardia-new.app"),
            ..parked_copy()
        };
        assert!(
            prewarmer
                .claim(&newer, Attempt::unstarted("146".into()), guard(None, None))
                .is_some()
        );
        assert!(
            first.is_stopped(),
            "a quit right after the claim must not find an unstopped replaced attempt"
        );
        prewarmer.stop();
    }

    #[test]
    fn no_prewarm_starts_for_a_build_whose_install_went_ahead() {
        let prewarmer = fresh_prewarmer();
        let slot = Arc::new(PendingSlot::new(Box::new(|_| {})));
        prewarmer.state.lock().scanning.push(Arc::clone(&slot));
        prewarmer.wait_for_run_or_proceed("146", slot);
        assert!(
            prewarmer
                .claim(
                    &parked_copy(),
                    Attempt::unstarted("146".into()),
                    guard(None, None)
                )
                .is_none(),
            "a discovery that finds the build after its install proceeded must not launch it"
        );
        prewarmer.reject();
        assert!(
            prewarmer
                .claim(
                    &parked_copy(),
                    Attempt::unstarted("146".into()),
                    guard(None, None)
                )
                .is_some()
        );
        prewarmer.stop();
    }

    #[test]
    fn claiming_another_copy_hands_back_the_attempt_it_replaces() {
        let prewarmer = fresh_prewarmer();
        let first = Attempt::unstarted("146".into());
        assert!(
            prewarmer
                .claim(&parked_copy(), Arc::clone(&first), guard(None, None))
                .is_some()
        );
        let newer = StagedCopy {
            bundle: PathBuf::from("/tmp/Ardia-new.app"),
            ..parked_copy()
        };
        let claimed = prewarmer
            .claim(&newer, Attempt::unstarted("146".into()), guard(None, None))
            .expect("a different copy is claimed");
        assert!(
            claimed
                .replaced
                .is_some_and(|replaced| Arc::ptr_eq(&replaced, &first)),
            "the replaced attempt is handed back so it can be stopped"
        );
        prewarmer.stop();
    }

    #[test]
    fn installs_left_by_an_incomplete_teardown_survive_a_retry_but_not_a_rejection() {
        let prewarmer = fresh_prewarmer();
        let copy = parked_copy();
        let claimed = prewarmer
            .claim(&copy, Attempt::unstarted("146".into()), guard(None, None))
            .expect("claim");
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install_with(
            "146",
            Duration::from_secs(30),
            Duration::from_secs(30),
            move |outcome| {
                let _ = tx.send(outcome);
            },
        );
        prewarmer.finish(claimed.generation, false);
        assert_eq!(prewarmer.state.lock().detached.len(), 1);
        let retried = StagedCopy {
            executable_modified: SystemTime::now(),
            ..copy
        };
        assert!(
            prewarmer
                .claim(
                    &retried,
                    Attempt::unstarted("146".into()),
                    guard(None, None)
                )
                .is_some_and(|retry| retry.rejected.is_empty()),
            "retrying the same build must not reject the install that is still waiting"
        );
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        prewarmer.reject();
        assert_eq!(rx.recv_timeout(EVENTUALLY).unwrap(), InstallOutcome::Reject);
    }

    #[test]
    fn an_install_whose_hold_ran_out_during_the_scan_launches_nothing() {
        let prewarmer = fresh_prewarmer();
        let slot = Arc::new(PendingSlot::new(Box::new(|_| {})));
        prewarmer.state.lock().scanning.push(Arc::clone(&slot));
        prewarmer.install_hold_ran_out("146", Arc::clone(&slot), Duration::from_secs(5));
        assert!(!slot.is_waiting());
        assert!(prewarmer.state.lock().scanning.is_empty());
        assert!(
            prewarmer
                .claim(
                    &parked_copy(),
                    Attempt::unstarted("146".into()),
                    guard(Some(prewarmer.epoch()), Some(&slot))
                )
                .is_none(),
            "a scan that finishes after Sparkle was told to proceed must not launch a prewarm"
        );
        assert!(prewarmer.state.lock().running.is_none());
    }

    #[test]
    fn a_skip_or_quit_during_the_scan_reaches_the_waiting_install() {
        let prewarmer = fresh_prewarmer();
        let (tx, rx) = std::sync::mpsc::channel();
        let rejected = Arc::new(PendingSlot::new(Box::new(move |outcome| {
            let _ = tx.send(outcome);
        })));
        prewarmer.state.lock().scanning.push(Arc::clone(&rejected));
        prewarmer.reject();
        assert_eq!(rx.recv_timeout(EVENTUALLY).unwrap(), InstallOutcome::Reject);
        prewarmer.wait_for_run_or_proceed("146", Arc::clone(&rejected));
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());

        let (tx, rx) = std::sync::mpsc::channel();
        let quitting = Arc::new(PendingSlot::new(Box::new(move |outcome| {
            let _ = tx.send(outcome);
        })));
        prewarmer.state.lock().scanning.push(Arc::clone(&quitting));
        prewarmer.stop();
        assert!(quitting.is_cancelled());
        prewarmer.wait_for_run_or_proceed("146", quitting);
        assert!(
            rx.recv_timeout(Duration::from_millis(150)).is_err(),
            "a scan that finishes after quit must not tell Sparkle to proceed"
        );
    }

    #[test]
    fn a_stopped_attempt_never_records_itself_as_started_afterwards() {
        let attempt = Attempt::unstarted("146".into());
        attempt.request_stop();
        assert!(
            !attempt.note_started(),
            "a cancelled attempt must keep its stopped status"
        );
        assert!(Attempt::unstarted("146".into()).note_started());
    }

    #[test]
    fn the_install_fallback_outlasts_teardown_and_unregistration() {
        assert!(
            PROCEED_AFTER_TEARDOWN
                >= GROUP_TEARDOWN * 2
                    + UNREGISTER_DEADLINE
                    + UNREGISTER_TERM_GRACE
                    + Duration::from_secs(3)
        );
    }

    fn recording_slot() -> (Arc<PendingSlot>, std::sync::mpsc::Receiver<InstallOutcome>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let slot = Arc::new(PendingSlot::new(Box::new(move |outcome| {
            let _ = tx.send(outcome);
        })));
        (slot, rx)
    }

    #[test]
    fn a_skip_after_the_scan_decides_to_proceed_still_answers_the_install() {
        let prewarmer = fresh_prewarmer();
        let (slot, rx) = recording_slot();
        prewarmer
            .state
            .lock()
            .proceeding
            .push(("146".into(), Arc::clone(&slot)));
        assert!(
            prewarmer
                .claim(
                    &parked_copy(),
                    Attempt::unstarted("146".into()),
                    guard(None, None)
                )
                .is_none(),
            "no prewarm starts for a build whose install is queued to go ahead"
        );
        prewarmer.reject();
        assert_eq!(rx.recv_timeout(EVENTUALLY).unwrap(), InstallOutcome::Reject);
        prewarmer.proceed_tracked("146", &slot);
        assert!(
            rx.recv_timeout(Duration::from_millis(150)).is_err(),
            "the queued proceed must not answer an install the skip already answered"
        );
        assert_eq!(prewarmer.state.lock().installing, None);
    }

    #[test]
    fn a_hold_that_runs_out_before_the_scan_parks_keeps_the_install_reachable() {
        let prewarmer = fresh_prewarmer();
        let (slot, rx) = recording_slot();
        prewarmer.state.lock().scanning.push(Arc::clone(&slot));
        let running = Attempt::unstarted("146".into());
        assert!(
            prewarmer
                .claim(&parked_copy(), Arc::clone(&running), guard(None, None))
                .is_some()
        );
        prewarmer.install_hold_ran_out("146", Arc::clone(&slot), Duration::from_secs(30));
        assert!(running.is_stopped());
        assert!(
            prewarmer
                .state
                .lock()
                .after_run
                .iter()
                .any(|waiting| Arc::ptr_eq(waiting, &slot)),
            "the install waits on the stopping run instead of falling out of every list"
        );
        prewarmer.wait_for_run_or_proceed("146", Arc::clone(&slot));
        prewarmer.reject();
        assert_eq!(rx.recv_timeout(EVENTUALLY).unwrap(), InstallOutcome::Reject);
    }

    #[test]
    fn no_replacement_prewarm_starts_while_a_timed_out_install_waits_on_its_build() {
        let prewarmer = fresh_prewarmer();
        let (slot, _rx) = recording_slot();
        prewarmer.state.lock().scanning.push(Arc::clone(&slot));
        let running = Attempt::unstarted("146".into());
        assert!(
            prewarmer
                .claim(&parked_copy(), Arc::clone(&running), guard(None, None))
                .is_some()
        );
        prewarmer.install_hold_ran_out("146", Arc::clone(&slot), Duration::from_secs(30));
        assert!(running.is_stopped());
        let replacement = StagedCopy {
            bundle: PathBuf::from("/tmp/Ardia-replacement.app"),
            ..parked_copy()
        };
        assert!(
            prewarmer
                .claim(
                    &replacement,
                    Attempt::unstarted("146".into()),
                    guard(None, None)
                )
                .is_none(),
            "a replacement prewarm would still be running when the fallback tells Sparkle to proceed"
        );
        slot.cancel();
        assert!(
            prewarmer
                .claim(
                    &replacement,
                    Attempt::unstarted("146".into()),
                    guard(None, None)
                )
                .is_some(),
            "once the install is dismissed, the build can be prewarmed again"
        );
        prewarmer.stop();
    }

    #[test]
    fn a_cancelled_install_does_not_block_later_prewarms_of_its_build() {
        let prewarmer = fresh_prewarmer();
        let claimed = prewarmer
            .claim(
                &parked_copy(),
                Attempt::unstarted("146".into()),
                guard(None, None),
            )
            .expect("claim");
        let (slot, rx) = recording_slot();
        prewarmer.state.lock().after_run.push(Arc::clone(&slot));
        slot.cancel();
        prewarmer.finish(claimed.generation, true);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(prewarmer.state.lock().installing, None);
        let newer = StagedCopy {
            bundle: PathBuf::from("/tmp/Ardia-new.app"),
            ..parked_copy()
        };
        assert!(
            prewarmer
                .claim(&newer, Attempt::unstarted("146".into()), guard(None, None))
                .is_some(),
            "a dismissed install must not stop the next prewarm of the same build"
        );
        prewarmer.stop();
    }

    #[test]
    fn a_run_stopped_before_it_spawned_skips_launch_services_unregistration() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let marker = root.join("unregistered");
        let tool = root.join("lsregister-stand-in");
        write_script(&tool, &format!("#!/bin/sh\ntouch '{}'\n", marker.display()));
        let (staged, copy) = staged_with_script(&root, "Ardia.app", "#!/bin/sh\nexit 0\n");
        let slow_check = Verifier {
            bundle: |_| {
                std::thread::sleep(Duration::from_millis(300));
                Some(vec![1])
            },
            running: |_, _, _| true,
        };
        assert!(prewarmer.warm_staged(
            staged,
            copy,
            slow_check,
            Duration::from_secs(10),
            Some(tool)
        ));
        let attempt = prewarmer.state.lock().attempt.clone().expect("attempt");
        prewarmer.reject();
        assert!(wait_until(|| attempt.inner.lock().ended));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!attempt.did_spawn());
        assert!(
            !marker.exists(),
            "nothing was launched, so nothing should be unregistered"
        );
    }

    fn family_sleeper(leader_file: &Path, kid_file: &Path, leader_lingers: &str) -> String {
        format!(
            "#!/bin/sh\nsleep 10 &\necho $! > '{}'\necho $$ > '{}'\n{}\n",
            kid_file.display(),
            leader_file.display(),
            leader_lingers
        )
    }

    #[test]
    fn install_hold_timeout_proceeds_only_after_the_whole_group_is_gone() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let leader_file = root.join("leader.pid");
        let kid_file = root.join("kid.pid");
        let (staged, copy) = staged_with_script(
            &root,
            "Ardia.app",
            &family_sleeper(&leader_file, &kid_file, "exec sleep 10"),
        );
        assert!(prewarmer.warm_staged(staged, copy, trusting(), Duration::from_secs(30), None));
        assert!(wait_until(
            || read_pid(&leader_file).is_some() && read_pid(&kid_file).is_some()
        ));
        let leader = ProcessSeen::track(read_pid(&leader_file).unwrap());
        let kid = ProcessSeen::track(read_pid(&kid_file).unwrap());
        assert!(leader.alive() && kid.alive());
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install_with(
            "146",
            Duration::from_millis(100),
            EVENTUALLY * 2,
            move |outcome| {
                let _ = tx.send((outcome, leader.alive(), kid.alive()));
            },
        );
        let (outcome, leader_alive, kid_alive) = rx.recv_timeout(EVENTUALLY).unwrap();
        assert_eq!(outcome, InstallOutcome::Proceed);
        assert!(
            !leader_alive && !kid_alive,
            "the install went ahead while the prewarm's processes were still running"
        );
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        let state = prewarmer.state.lock();
        assert!(state.attempt.is_none());
        assert!(state.completed.is_none());
    }

    #[test]
    fn a_leader_that_exits_first_still_takes_its_descendants_down_before_proceed() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let leader_file = root.join("leader.pid");
        let kid_file = root.join("kid.pid");
        let (staged, copy) = staged_with_script(
            &root,
            "Ardia.app",
            &family_sleeper(&leader_file, &kid_file, "sleep 0.5\nexit 0"),
        );
        assert!(prewarmer.warm_staged(staged, copy, trusting(), Duration::from_secs(30), None));
        assert!(wait_until(|| read_pid(&kid_file).is_some()));
        let kid = ProcessSeen::track(read_pid(&kid_file).unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold =
            prewarmer.park_install_with("146", EVENTUALLY * 2, EVENTUALLY * 2, move |outcome| {
                let _ = tx.send((outcome, kid.alive()));
            });
        let (outcome, kid_alive) = rx.recv_timeout(EVENTUALLY).unwrap();
        assert_eq!(outcome, InstallOutcome::Proceed);
        assert!(
            !kid_alive,
            "a process the prewarm left behind was still running when the install went ahead"
        );
    }

    #[test]
    fn stop_kills_the_running_prewarm_group_before_returning() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let leader_file = root.join("leader.pid");
        let kid_file = root.join("kid.pid");
        let (staged, copy) = staged_with_script(
            &root,
            "Ardia.app",
            &family_sleeper(&leader_file, &kid_file, "exec sleep 10"),
        );
        assert!(prewarmer.warm_staged(staged, copy, trusting(), Duration::from_secs(30), None));
        assert!(wait_until(
            || read_pid(&leader_file).is_some() && read_pid(&kid_file).is_some()
        ));
        let leader = ProcessSeen::track(read_pid(&leader_file).unwrap());
        let kid = ProcessSeen::track(read_pid(&kid_file).unwrap());
        let attempt = prewarmer.state.lock().attempt.clone().expect("attempt");
        prewarmer.stop();
        assert!(attempt.inner.lock().ended);
        assert!(
            !leader.alive(),
            "stop() returned with the prewarm still running"
        );
        assert!(
            wait_until(|| !kid.alive()),
            "stop() left a process the prewarm started"
        );
    }

    #[test]
    fn request_stop_and_teardown_take_down_the_whole_group() {
        let (_dir, root) = canonical_tempdir();
        let leader_file = root.join("leader.pid");
        let kid_file = root.join("kid.pid");
        let script = root.join("slow-prewarm");
        write_script(&script, &family_sleeper(&leader_file, &kid_file, "wait"));
        let attempt = Attempt::new("146".into());
        assert!(matches!(
            attempt.spawn(&script, &test_env(), |_| true).unwrap(),
            Spawned::Running
        ));
        assert!(wait_until(|| read_pid(&kid_file).is_some()));
        let kid = ProcessSeen::track(read_pid(&kid_file).unwrap());
        let worker = Arc::clone(&attempt);
        let handle = std::thread::spawn(move || {
            let status = wait_child(&worker, Duration::from_secs(10));
            (status, worker.end_group(EVENTUALLY))
        });
        let stopped_at = Instant::now();
        attempt.request_stop();
        let (status, gone) = handle.join().unwrap();
        assert_eq!(status, STATUS_STOPPED);
        assert!(gone);
        assert!(stopped_at.elapsed() < Duration::from_secs(8));
        assert!(attempt.inner.lock().leader.is_none());
        assert!(
            !kid.alive(),
            "a process the prewarm child started outlived it"
        );
    }

    #[test]
    fn an_exited_leader_stays_pinned_until_teardown_has_signalled_the_group() {
        let (_dir, root) = canonical_tempdir();
        let leader_file = root.join("leader.pid");
        let script = root.join("quick-prewarm");
        write_script(
            &script,
            &format!("#!/bin/sh\necho $$ > '{}'\nexit 3\n", leader_file.display()),
        );
        let attempt = Attempt::new("146".into());
        assert!(matches!(
            attempt.spawn(&script, &test_env(), |_| true).unwrap(),
            Spawned::Running
        ));
        assert!(wait_until(|| read_pid(&leader_file).is_some()));
        let leader = read_pid(&leader_file).unwrap();
        assert_eq!(wait_child(&attempt, EVENTUALLY), STATUS_LEADER_EXITED);
        let (leader_started, leader_is_zombie) =
            process_state(leader).expect("the exited leader is still listed");
        assert!(
            leader_is_zombie,
            "the exited leader must stay unreaped so its process group id can't be reused"
        );
        assert_eq!(attempt.inner.lock().leader, Some(leader));
        assert!(attempt.end_group(EVENTUALLY));
        assert_eq!(attempt.leader_status(), Some(3));
        assert!(
            process_state(leader).is_none_or(|(started, _)| started != leader_started),
            "teardown reaps the leader last"
        );
    }

    #[test]
    fn prewarm_timeout_kills_the_child() {
        let (_dir, root) = canonical_tempdir();
        let pid_file = root.join("prewarm.pid");
        let script = root.join("slow-prewarm");
        write_script(&script, &pid_recording_sleeper(&pid_file));
        let attempt = Attempt::new("146".into());
        assert!(matches!(
            attempt.spawn(&script, &test_env(), |_| true).unwrap(),
            Spawned::Running
        ));
        assert!(wait_until(|| read_pid(&pid_file).is_some()));
        let pid = ProcessSeen::track(read_pid(&pid_file).unwrap());
        assert_eq!(
            wait_child(&attempt, Duration::from_millis(150)),
            STATUS_STOPPED
        );
        assert!(attempt.end_group(EVENTUALLY));
        assert!(!pid.alive());
    }

    #[test]
    fn spawning_after_stop_starts_nothing() {
        let attempt = Attempt::new("146".into());
        attempt.request_stop();
        assert!(matches!(
            attempt
                .spawn(Path::new("/bin/sh"), &test_env(), |_| true)
                .unwrap(),
            Spawned::Stopped
        ));
        assert!(attempt.inner.lock().leader.is_none());
        assert!(attempt.wait_ended(Duration::ZERO));
    }

    static REFUSED: Mutex<Option<ProcessSeen>> = parking_lot::const_mutex(None);

    #[test]
    fn a_started_copy_that_fails_its_live_check_is_killed_before_it_runs() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let marker = root.join("ran");
        let (staged, copy) = staged_with_script(
            &root,
            "Ardia.app",
            &format!("#!/bin/sh\ntouch '{}'\nexec sleep 10\n", marker.display()),
        );
        let refusing = Verifier {
            bundle: |_| Some(vec![1]),
            running: |pid, _, _| {
                *REFUSED.lock() = ProcessSeen::of(pid);
                false
            },
        };
        assert!(prewarmer.warm_staged(staged, copy, refusing, Duration::from_secs(30), None));
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        let refused = REFUSED.lock().expect("the refused copy was seen");
        assert!(!refused.alive(), "a refused copy was left running");
        assert!(prewarmer.state.lock().completed.is_none());
        assert!(
            !marker.exists(),
            "a refused copy ran code before its live signature was checked"
        );
    }

    #[test]
    fn bundles_with_symlinked_insides_are_not_launched() {
        let (_dir, root) = canonical_tempdir();
        let install = root
            .join("dev.ardia.browser")
            .join("org.sparkle-project.Sparkle")
            .join("Installation")
            .join("abc");
        let bundle = install.join("Ardia.app");
        let exe = make_bundle(&bundle, "dev.ardia.browser", "146", "ardia");
        let staged = StagedApp {
            bundle: bundle.clone(),
            executable: exe,
            modified: UNIX_EPOCH,
        };
        assert!(bundle_layout_is_plain(&staged));
        assert!(staged_app_in("146", "dev.ardia.browser", &root).is_some());

        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let macos = bundle.join("Contents").join("MacOS");
        std::fs::rename(&macos, elsewhere.join("MacOS")).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("MacOS"), &macos).unwrap();
        assert!(!bundle_layout_is_plain(&staged));
        assert_eq!(staged_app_in("146", "dev.ardia.browser", &root), None);

        let prewarmer = fresh_prewarmer();
        let copy = StagedCopy::of("146", &staged);
        assert!(prewarmer.warm_staged(staged, copy, trusting(), EVENTUALLY, None));
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        assert!(prewarmer.state.lock().completed.is_none());
    }
}
