use std::cell::RefCell;
use std::time::Duration;

use ardia_ui::host::{PendingUpdate, SwitchPhase, UpdateChannel, UpdaterReport, UpdaterState};

use crate::update_cadence::{
    self, Cadence, InstallStamp, LaunchCheck, Plan, Schedule, StagedVerdict,
};

pub const CHANNEL_DEFAULTS_KEY: &str = "ACUpdateChannel";
pub const INSTALLED_DEFAULTS_KEY: &str = "ACUpdateInstalledAt";
pub const LAST_ATTEMPT_DEFAULTS_KEY: &str = "ACUpdateLastScheduledCheck";
pub const FAILURES_DEFAULTS_KEY: &str = "ACUpdateScheduledCheckFailures";
pub const SPARKLE_INTERVAL_DEFAULTS_KEY: &str = "SUScheduledCheckInterval";
pub const TEST_PENDING_UPDATE_ENV: &str = "ARDIA_TEST_PENDING_UPDATE";
pub const SHOWN_DEFAULTS_KEY: &str = "ACUpdateButtonShownVersion";
pub const FIRST_TICK_AFTER: Duration = Duration::from_secs(10);
pub const SPARKLE_START_DELAY: Duration = Duration::from_secs(3);
pub const BUSY_RETRY_AFTER: Duration = Duration::from_secs(60);
pub const NOT_SET_UP_TITLE: &str = "Updates aren't set up for this build";
pub const SWITCH_RETRY_EVERY: Duration = Duration::from_secs(1);
pub const SWITCH_RETRY_LIMIT: u32 = 1800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchStep {
    Start,
    Waiting,
    Idle,
}

static RETRIES_STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn stop_retries() {
    RETRIES_STOPPED.store(true, std::sync::atomic::Ordering::Release);
    #[cfg(target_os = "macos")]
    crate::update_prewarm::stop();
}

pub fn retries_stopped() -> bool {
    RETRIES_STOPPED.load(std::sync::atomic::Ordering::Acquire)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchRetry {
    scheduled: bool,
    retries: u32,
}

impl SwitchRetry {
    pub fn next(&mut self, step: SwitchStep, stopped: bool) -> Option<Duration> {
        if step != SwitchStep::Waiting {
            self.retries = 0;
            return None;
        }
        if stopped || self.scheduled || self.retries >= SWITCH_RETRY_LIMIT {
            return None;
        }
        self.retries += 1;
        self.scheduled = true;
        Some(SWITCH_RETRY_EVERY)
    }

    pub fn fired(&mut self) {
        self.scheduled = false;
    }

    pub fn gave_up(&self) -> bool {
        self.retries >= SWITCH_RETRY_LIMIT
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchCheck {
    phase: Option<SwitchPhase>,
    channel: Option<UpdateChannel>,
    version: Option<String>,
    user_asked: bool,
    resume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchEvent {
    Switched(UpdateChannel),
    Started,
    Found(String),
    NotFound { newer_than_latest: bool },
    Finished { failed: bool },
    ManualCheck,
}

impl SwitchCheck {
    pub fn pending(&self) -> bool {
        matches!(
            self.phase,
            Some(SwitchPhase::Waiting | SwitchPhase::Checking)
        )
    }

    pub fn user_asked(&self) -> bool {
        self.user_asked
    }

    pub fn take_resume(&mut self) -> bool {
        std::mem::take(&mut self.resume) && self.phase == Some(SwitchPhase::Waiting)
    }

    pub fn waiting(&self) -> bool {
        self.phase == Some(SwitchPhase::Waiting)
    }

    pub fn starts_now(&mut self, sparkle_busy: bool) -> bool {
        let resumed = self.take_resume();
        (resumed || self.waiting()) && !sparkle_busy
    }

    pub fn step(&mut self, sparkle_busy: bool) -> SwitchStep {
        if self.starts_now(sparkle_busy) {
            SwitchStep::Start
        } else if self.waiting() {
            SwitchStep::Waiting
        } else {
            SwitchStep::Idle
        }
    }

    pub fn handle(&mut self, event: SwitchEvent) {
        match event {
            SwitchEvent::Switched(channel) => {
                *self = SwitchCheck {
                    phase: Some(SwitchPhase::Waiting),
                    channel: Some(channel),
                    ..SwitchCheck::default()
                };
            }
            SwitchEvent::Started => {
                if self.phase == Some(SwitchPhase::Waiting) {
                    self.phase = Some(SwitchPhase::Checking);
                }
            }
            SwitchEvent::Found(version) => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = Some(SwitchPhase::Found);
                    self.version = Some(version);
                }
            }
            SwitchEvent::NotFound { newer_than_latest } => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = Some(if newer_than_latest {
                        SwitchPhase::NewerThanLatest
                    } else {
                        SwitchPhase::UpToDate
                    });
                }
            }
            SwitchEvent::Finished { failed } => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = failed.then_some(SwitchPhase::Failed);
                } else if self.phase == Some(SwitchPhase::Waiting) {
                    self.resume = true;
                }
            }
            SwitchEvent::ManualCheck => {
                if self.pending() {
                    self.user_asked = true;
                } else {
                    *self = SwitchCheck::default();
                }
            }
        }
    }

    pub fn report(&self) -> Option<UpdaterReport> {
        Some(UpdaterReport {
            phase: self.phase?,
            channel: self.channel?,
            version: self.version.clone(),
        })
    }
}

pub fn display_version(version: &str) -> String {
    let Some(at) = version.rfind("-nightly.") else {
        return version.to_owned();
    };
    let number = &version[at + "-nightly.".len()..];
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return version.to_owned();
    }
    format!("{} Nightly {number}", &version[..at])
}

pub fn channel_of_version(version: &str) -> UpdateChannel {
    match version.rsplit_once("-nightly.") {
        Some((_, number)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
            UpdateChannel::Nightly
        }
        _ => UpdateChannel::Stable,
    }
}

pub fn chosen_channel(saved: Option<&str>, build: impl FnOnce() -> UpdateChannel) -> UpdateChannel {
    saved.and_then(channel_named).unwrap_or_else(build)
}

pub fn channel_named(name: &str) -> Option<UpdateChannel> {
    match name {
        "stable" => Some(UpdateChannel::Stable),
        "nightly" => Some(UpdateChannel::Nightly),
        _ => None,
    }
}

pub fn channel_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "stable",
        UpdateChannel::Nightly => "nightly",
    }
}

pub fn feed_configured(feed: &str, key: &str) -> bool {
    let feed = feed.trim();
    let scheme = feed
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("https" | "http")) && !key.trim().is_empty()
}

pub fn backend_available() -> bool {
    platform::Sparkle::available()
}

pub fn peek_state() -> Option<UpdaterState> {
    UPDATER.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|updater| updater.as_ref().map(Updater::state))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendStart {
    NotTried,
    Started,
    Failed,
}

impl BackendStart {
    pub fn name(self) -> &'static str {
        match self {
            BackendStart::NotTried => "notTried",
            BackendStart::Started => "started",
            BackendStart::Failed => "failed",
        }
    }
}

pub fn peek_backend_start() -> Option<BackendStart> {
    UPDATER.with(|cell| {
        cell.try_borrow().ok().and_then(|updater| {
            updater.as_ref().map(|updater| {
                if !updater.configured_by_bundle() {
                    BackendStart::NotTried
                } else if updater.sparkle.is_some() {
                    BackendStart::Started
                } else {
                    BackendStart::Failed
                }
            })
        })
    })
}

pub const STARTS_ON_LAUNCH: bool = cfg!(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
));

pub fn build_configured() -> bool {
    configured_from(platform::info_string)
}

pub fn build_configured_peek() -> bool {
    configured_from(platform::info_string_peek)
}

fn configured_from(info: impl Fn(&str) -> Option<String>) -> bool {
    let feed = Updater::feed_override()
        .or_else(|| info("SUFeedURL"))
        .unwrap_or_default();
    let key = info("SUPublicEDKey").unwrap_or_default();
    feed_configured(&feed, &key)
}

pub struct Updater {
    isolated: bool,
    background: bool,
    switch: SwitchCheck,
    retry: SwitchRetry,
    sparkle: Option<platform::Sparkle>,
    installed_at: Option<i64>,
    just_installed: bool,
    first_tick: bool,
    force_next: bool,
    scheduled_check: Option<Cadence>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub build: String,
    pub shown: String,
    pub channel: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagedAction {
    Drop,
    Install,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagedAnswer {
    Skip,
    Install,
    Keep,
    Ask,
}

pub fn on_channel(item_channel: Option<&str>, current: UpdateChannel) -> bool {
    item_channel.is_none_or(|name| allowed_channels(current).contains(&name))
}

pub fn staged_answer(
    action: Option<&(String, StagedAction)>,
    build: &str,
    allowed: bool,
    user_initiated: bool,
) -> StagedAnswer {
    match action {
        _ if !allowed => StagedAnswer::Skip,
        Some((asked, StagedAction::Drop)) if asked == build => StagedAnswer::Skip,
        Some((asked, StagedAction::Install)) if asked == build => StagedAnswer::Install,
        _ if user_initiated => StagedAnswer::Ask,
        _ => StagedAnswer::Keep,
    }
}

type PendingListener = Box<dyn Fn()>;

thread_local! {
    static UPDATER: RefCell<Option<Updater>> = const { RefCell::new(None) };
    static NOTED: RefCell<Vec<SwitchEvent>> = const { RefCell::new(Vec::new()) };
    static CHANNEL: std::cell::Cell<UpdateChannel> = const { std::cell::Cell::new(UpdateChannel::Stable) };
    static PENDING: RefCell<Option<PendingUpdate>> = const { RefCell::new(None) };
    static ON_PENDING: RefCell<Option<PendingListener>> = const { RefCell::new(None) };
    static TICK_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static START_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static STAGED: RefCell<Option<Staged>> = const { RefCell::new(None) };
    static STAGED_ACTION: RefCell<Option<(String, StagedAction)>> = const { RefCell::new(None) };
    static DROPPED_FOR: RefCell<Option<(String, String, i64)>> = const { RefCell::new(None) };
    static READING: RefCell<Option<(String, UpdateChannel, u64)>> = const { RefCell::new(None) };
    static READ_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static INSTALLING: RefCell<Option<String>> = const { RefCell::new(None) };
    static SHOWN_COUNTED: RefCell<Option<String>> = const { RefCell::new(None) };
    static FEED: RefCell<Option<String>> = const { RefCell::new(None) };
    static FOLLOW_UP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ANSWERING: RefCell<Option<(String, StagedAction)>> = const { RefCell::new(None) };
    static DROP_FAILURES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static HURRY_UNTIL: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    static SKIP_PROBE: RefCell<Option<SkipProbe>> = const { RefCell::new(None) };
}

pub const REJECTED_UPDATE_HOLD: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeStatus {
    Pending,
    Present,
    Absent,
    Unreadable,
}

struct ProbeState {
    status: ProbeStatus,
    running: bool,
}

struct SkipProbe {
    build: String,
    target: staged_copies::ProbeTarget,
    state: std::sync::Arc<(parking_lot::Mutex<ProbeState>, parking_lot::Condvar)>,
}

impl SkipProbe {
    fn new(build: String) -> Self {
        let probe = Self {
            build,
            target: staged_copies::capture_target(),
            state: std::sync::Arc::new((
                parking_lot::Mutex::new(ProbeState {
                    status: ProbeStatus::Pending,
                    running: false,
                }),
                parking_lot::Condvar::new(),
            )),
        };
        probe.start();
        probe
    }

    fn start(&self) {
        {
            let mut state = self.state.0.lock();
            if state.running {
                return;
            }
            state.running = true;
        }
        let target = self.target.clone();
        let build = self.build.clone();
        let shared = self.state.clone();
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-updater-skip-probe".into())
            .spawn(move || {
                let _counting = carried.enter();
                let outcome = staged_copies::probe(&target, &build);
                let mut state = shared.0.lock();
                state.status = outcome;
                state.running = false;
                shared.1.notify_all();
            });
        if spawned.is_err() {
            let mut state = self.state.0.lock();
            state.status = ProbeStatus::Present;
            state.running = false;
            self.state.1.notify_all();
        }
    }
}

fn mark_skip_sent(build: String) {
    SKIP_PROBE.with(|slot| *slot.borrow_mut() = Some(SkipProbe::new(build)));
}

fn clear_skip_sent(other_than: Option<&str>) {
    SKIP_PROBE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let clear = match (slot.as_ref(), other_than) {
            (Some(_), None) => true,
            (Some(probe), Some(build)) => probe.build != build,
            (None, _) => false,
        };
        if clear {
            *slot = None;
        }
    });
}

pub fn rejected_update_outstanding() -> bool {
    let dropping = STAGED_ACTION
        .with(|action| matches!(action.borrow().as_ref(), Some((_, StagedAction::Drop))));
    let checking = READING.with(|reading| reading.borrow().is_some())
        && STAGED.with(|staged| staged.borrow().is_some());
    dropping || checking || skip_unconfirmed()
}

fn hurrying_drop() -> bool {
    HURRY_UNTIL.with(|until| match until.get() {
        Some(deadline) if std::time::Instant::now() < deadline => true,
        Some(_) => {
            until.set(None);
            false
        }
        None => false,
    })
}

pub fn hurry_drop_for_quit() {
    let pending_drop = STAGED_ACTION
        .with(|action| matches!(action.borrow().as_ref(), Some((_, StagedAction::Drop))));
    if !pending_drop {
        return;
    }
    HURRY_UNTIL.with(|until| until.set(Some(std::time::Instant::now() + REJECTED_UPDATE_HOLD)));
    DROP_FAILURES.with(|failures| failures.set(0));
    answer_soon();
}

fn skip_unconfirmed() -> bool {
    enum Step {
        None,
        Clear,
        Hold,
    }
    let step = SKIP_PROBE.with(|slot| {
        let slot = slot.borrow();
        let Some(probe) = slot.as_ref() else {
            return Step::None;
        };
        let (status, running) = {
            let state = probe.state.0.lock();
            (state.status, state.running)
        };
        match status {
            ProbeStatus::Absent => Step::Clear,
            ProbeStatus::Unreadable | ProbeStatus::Pending => Step::Hold,
            ProbeStatus::Present => {
                if !running {
                    probe.start();
                }
                Step::Hold
            }
        }
    });
    match step {
        Step::None => false,
        Step::Clear => {
            clear_skip_sent(None);
            false
        }
        Step::Hold => true,
    }
}

#[cfg(test)]
pub fn wait_for_skip_probe_for_test() {
    let shared = SKIP_PROBE.with(|slot| slot.borrow().as_ref().map(|probe| probe.state.clone()));
    let Some(shared) = shared else {
        return;
    };
    let mut state = shared.0.lock();
    while state.running {
        shared.1.wait(&mut state);
    }
}

#[cfg(test)]
pub fn recheck_skip_probe_for_test() {
    wait_for_skip_probe_for_test();
    let shared = SKIP_PROBE.with(|slot| {
        let slot = slot.borrow();
        let probe = slot.as_ref()?;
        probe.start();
        Some(probe.state.clone())
    });
    let Some(shared) = shared else {
        return;
    };
    let mut state = shared.0.lock();
    while state.running {
        shared.1.wait(&mut state);
    }
}

pub(crate) mod staged_copies {
    use std::path::{Path, PathBuf};

    use super::ProbeStatus;

    const DEPTH: usize = 4;

    #[cfg(test)]
    thread_local! {
        static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    #[cfg(test)]
    pub fn under_for_test(root: PathBuf) {
        TEST_ROOT.with(|slot| *slot.borrow_mut() = Some(root));
    }

    #[derive(Clone)]
    pub(super) struct ProbeTarget {
        test_root: Option<PathBuf>,
        bundle: Option<String>,
        home: Option<std::ffi::OsString>,
    }

    pub(super) fn capture_target() -> ProbeTarget {
        #[cfg(test)]
        let test_root = TEST_ROOT.with(|slot| slot.borrow().clone());
        #[cfg(not(test))]
        let test_root = None;
        ProbeTarget {
            test_root,
            bundle: super::platform::info_string("CFBundleIdentifier"),
            home: std::env::var_os("HOME").filter(|home| !home.is_empty()),
        }
    }

    enum Root {
        NoUpdater,
        Unknown,
        At(PathBuf),
    }

    fn root(target: &ProbeTarget) -> Root {
        if let Some(root) = &target.test_root {
            return Root::At(root.clone());
        }
        let Some(bundle) = target.bundle.as_deref() else {
            return Root::NoUpdater;
        };
        if installs_as_another_user() {
            return Root::Unknown;
        }
        let Some(home) = &target.home else {
            return Root::Unknown;
        };
        Root::At(
            PathBuf::from(home)
                .join("Library/Caches")
                .join(cache_name(bundle))
                .join("org.sparkle-project.Sparkle/Installation"),
        )
    }

    fn cache_name(bundle: &str) -> String {
        if bundle.ends_with(".app") || bundle.ends_with(".APP") {
            format!("{bundle}.sparkle")
        } else {
            bundle.to_owned()
        }
    }

    fn installs_as_another_user() -> bool {
        let Ok(exe) = std::env::current_exe() else {
            return true;
        };
        let Some(app) = exe
            .ancestors()
            .find(|folder| folder.extension().is_some_and(|ext| ext == "app"))
        else {
            return false;
        };
        let Some(parent) = app.parent() else {
            return true;
        };
        !writable(parent) || !writable(app)
    }

    #[cfg(unix)]
    fn writable(folder: &Path) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
    }

    #[cfg(not(unix))]
    fn writable(_: &Path) -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    fn bundle_version(app: &Path) -> Option<String> {
        use objc2::rc::{Retained, autoreleasepool};
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;

        let plist = app.join("Contents/Info.plist");
        let text = plist.to_str()?;
        autoreleasepool(|_| {
            let path = NSString::from_str(text);
            let dict: Option<Retained<objc2::runtime::AnyObject>> =
                unsafe { msg_send![class!(NSDictionary), dictionaryWithContentsOfFile: &*path] };
            let dict = dict?;
            let key = NSString::from_str("CFBundleVersion");
            let value: Option<Retained<objc2::runtime::AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*key] };
            let version = value?.downcast::<NSString>().ok()?;
            Some(version.to_string())
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn bundle_version(app: &Path) -> Option<String> {
        let text = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
        let after_key = text.split_once("<key>CFBundleVersion</key>")?.1;
        let after_start = after_key.split_once("<string>")?.1;
        let version = after_start.split_once("</string>")?.0;
        (!version.is_empty()).then(|| version.to_owned())
    }

    pub(super) fn probe(target: &ProbeTarget, expected_build: &str) -> ProbeStatus {
        match root(target) {
            Root::NoUpdater => ProbeStatus::Absent,
            Root::Unknown => ProbeStatus::Unreadable,
            Root::At(root) => match present_under(&root, expected_build) {
                Some(false) => ProbeStatus::Absent,
                Some(true) | None => ProbeStatus::Present,
            },
        }
    }

    pub fn present_under(root: &Path, expected_build: &str) -> Option<bool> {
        match std::fs::symlink_metadata(root) {
            Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
            Ok(meta) if !meta.is_dir() => None,
            Ok(_) => app_inside(root, DEPTH, expected_build),
        }
    }

    fn app_inside(folder: &Path, depth: usize, expected_build: &str) -> Option<bool> {
        let entries = match std::fs::read_dir(folder) {
            Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Some(false),
            Err(_) => return None,
            Ok(entries) => entries,
        };
        let mut blind = false;
        for entry in entries {
            let Ok(entry) = entry else {
                blind = true;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                blind = true;
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "app") {
                match bundle_version(&path) {
                    Some(version) if version == expected_build => return Some(true),
                    Some(_) => continue,
                    None => {
                        blind = true;
                        continue;
                    }
                }
            }
            if depth > 1 {
                match app_inside(&path, depth - 1, expected_build) {
                    Some(true) => return Some(true),
                    None => blind = true,
                    Some(false) => {}
                }
            }
        }
        (!blind).then_some(false)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        #[test]
        fn a_staged_copy_is_found_until_sparkle_removes_it() {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("Installation");
            let has = |v| present_under(&root, v);
            assert_eq!(has("100"), Some(false));
            let copy = root.join("abc/1/Ardia.app");
            fs::create_dir_all(copy.join("Contents")).unwrap();
            let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                         <key>CFBundleVersion</key><string>100</string></dict></plist>";
            fs::write(copy.join("Contents/Info.plist"), plist).unwrap();
            assert_eq!((has("100"), has("200")), (Some(true), Some(false)));
            fs::remove_file(copy.join("Contents/Info.plist")).unwrap();
            assert_eq!(has("100"), None);
            fs::remove_dir_all(root.join("abc")).unwrap();
            assert_eq!(has("100"), Some(false));
            fs::write(root.join("note.app"), b"").unwrap();
            assert_eq!(has("100"), Some(false));
            fs::remove_dir_all(&root).unwrap();
            fs::write(&root, b"").unwrap();
            assert_eq!(has("100"), None);
        }
    }
}

#[cfg(test)]
pub fn reject_staged_for_test(build: &str) {
    clear_skip_sent(None);
    STAGED.with(|staged| {
        *staged.borrow_mut() = Some(Staged {
            build: build.to_owned(),
            shown: build.to_owned(),
            channel: None,
        })
    });
    STAGED_ACTION
        .with(|action| *action.borrow_mut() = Some((build.to_owned(), StagedAction::Drop)));
}

pub fn staged() -> Option<Staged> {
    STAGED.with(|staged| staged.borrow().clone())
}

fn staged_action_waiting() -> bool {
    STAGED_ACTION.with(|action| action.borrow().is_some())
}

fn dropping(build: &str) -> bool {
    STAGED_ACTION.with(|action| {
        matches!(action.borrow().as_ref(), Some((asked, StagedAction::Drop)) if asked == build)
    })
}

pub fn answer_for_staged(
    build: &str,
    shown: &str,
    channel: Option<&str>,
    user_initiated: bool,
) -> StagedAnswer {
    let allowed = on_channel(channel, current_channel());
    let answer = STAGED_ACTION.with(|action| {
        let mut action = action.borrow_mut();
        let answer = staged_answer(action.as_ref(), build, allowed, user_initiated);
        if matches!(answer, StagedAnswer::Skip | StagedAnswer::Install) {
            *action = None;
        }
        answer
    });
    match answer {
        StagedAnswer::Skip => {
            log::info!(
                "[updater] dropping the downloaded {shown}: {}",
                if allowed {
                    "a newer release is out"
                } else {
                    "it isn't on this copy's update channel"
                }
            );
            answered(build);
            DROP_FAILURES.with(|failures| failures.set(0));
            HURRY_UNTIL.with(|until| until.set(None));
            STAGED.with(|staged| *staged.borrow_mut() = None);
            mark_skip_sent(build.to_owned());
            set_pending(None);
            FOLLOW_UP.with(|follow| follow.set(true));
            if !allowed && user_initiated {
                note_later(SwitchEvent::Switched(current_channel()));
            }
        }
        StagedAnswer::Install => {
            answered(build);
            DROP_FAILURES.with(|failures| failures.set(0));
            HURRY_UNTIL.with(|until| until.set(None));
            clear_skip_sent(None);
            INSTALLING.with(|installing| *installing.borrow_mut() = Some(build.to_owned()));
            log::info!("[updater] installing {shown} and relaunching");
        }
        StagedAnswer::Keep => on_staged(build, shown, channel),
        StagedAnswer::Ask => {}
    }
    answer
}

fn answered(build: &str) {
    ANSWERING.with(|answering| {
        let mut answering = answering.borrow_mut();
        if answering.as_ref().is_some_and(|(asked, _)| asked == build) {
            *answering = None;
        }
    });
}

pub fn on_staged(build: &str, shown: &str, channel: Option<&str>) {
    clear_skip_sent(Some(build));
    DROP_FAILURES.with(|failures| failures.set(0));
    let staged = Staged {
        build: build.to_owned(),
        shown: shown.to_owned(),
        channel: channel.map(str::to_owned),
    };
    let known = STAGED.with(|slot| slot.replace(Some(staged.clone()))) == Some(staged.clone());
    if dropping(build) || (known && pending_update().is_some()) {
        return;
    }
    read_feed_for(staged);
}

fn effective_feed() -> Option<String> {
    Updater::feed_override()
        .or_else(|| FEED.with(|feed| feed.borrow().clone()))
        .or_else(|| platform::info_string("SUFeedURL"))
}

pub fn begin_read(build: &str, channel: UpdateChannel) -> Option<u64> {
    READING.with(|reading| {
        let mut reading = reading.borrow_mut();
        if reading
            .as_ref()
            .is_some_and(|(asked, read_for, _)| asked == build && *read_for == channel)
        {
            return None;
        }
        let generation = READ_GENERATION.with(|counter| {
            let next = counter.get().wrapping_add(1);
            counter.set(next);
            next
        });
        *reading = Some((build.to_owned(), channel, generation));
        Some(generation)
    })
}

fn read_feed_for(staged: Staged) {
    let channel = current_channel();
    let Some(generation) = begin_read(&staged.build, channel) else {
        return;
    };
    log::info!(
        "[updater] {} (build {}) is downloaded; checking it is still the newest",
        staged.shown,
        staged.build
    );
    let allowed: Vec<String> = allowed_channels(channel)
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    match effective_feed() {
        Some(feed) => platform::read_feed(staged.build, channel, generation, feed, allowed),
        None => staged_checked(staged.build, channel, generation, Ok(None)),
    }
}

pub fn staged_checked(
    build: String,
    read_for: UpdateChannel,
    generation: u64,
    outcome: Result<Option<String>, ()>,
) {
    let current_read = READING.with(|reading| {
        let mut reading = reading.borrow_mut();
        let current = reading.as_ref() == Some(&(build.clone(), read_for, generation));
        if current {
            *reading = None;
        }
        current
    });
    if !current_read {
        return;
    }
    if updater_running() {
        let failures = match &outcome {
            Ok(_) => 0,
            Err(()) => {
                ardia_telemetry::counts::count("update_checks_scheduled_failed");
                Updater::failures().saturating_add(1)
            }
        };
        platform::set_default_string(FAILURES_DEFAULTS_KEY, &failures.to_string());
    }
    let Some(staged) = staged().filter(|staged| staged.build == build) else {
        return;
    };
    if dropping(&build) {
        return;
    }
    if read_for != current_channel() {
        return read_feed_for(staged);
    }
    if !on_channel(staged.channel.as_deref(), read_for) {
        return drop_staged(&staged, None);
    }
    let latest = outcome.ok().flatten();
    let now = platform::now_secs();
    let dropped_for = DROPPED_FOR.with(|dropped| {
        dropped
            .borrow()
            .as_ref()
            .filter(|(old, _, at)| *old == build && update_cadence::drop_still_holds(*at, now))
            .map(|(_, latest, _)| latest.clone())
    });
    match update_cadence::staged_verdict(&build, latest.as_deref(), dropped_for.as_deref()) {
        StagedVerdict::Fresh | StagedVerdict::Unknown => set_pending(Some(PendingUpdate {
            version: staged.shown,
            downloaded: true,
        })),
        StagedVerdict::Stale { latest } => drop_staged(&staged, Some(latest)),
    }
}

fn drop_staged(staged: &Staged, latest: Option<String>) {
    match &latest {
        Some(latest) => {
            ardia_telemetry::counts::count("update_stale_downloads_replaced");
            log::info!(
                "[updater] the downloaded {} (build {}) is older than build {latest}; replacing it",
                staged.shown,
                staged.build
            );
            DROPPED_FOR.with(|dropped| {
                *dropped.borrow_mut() =
                    Some((staged.build.clone(), latest.clone(), platform::now_secs()))
            });
        }
        None => log::info!(
            "[updater] the downloaded {} isn't on the {} channel; dropping it",
            staged.shown,
            channel_name(current_channel())
        ),
    }
    #[cfg(target_os = "macos")]
    crate::update_prewarm::reject();
    STAGED_ACTION
        .with(|action| *action.borrow_mut() = Some((staged.build.clone(), StagedAction::Drop)));
    set_pending(None);
    answer_soon();
}

pub fn staged_skipped_by_user(build: Option<String>) {
    log::info!("[updater] the update was skipped in the updater's window");
    #[cfg(target_os = "macos")]
    crate::update_prewarm::reject();
    let staged_build = STAGED.with(|staged| staged.borrow_mut().take().map(|staged| staged.build));
    STAGED_ACTION.with(|action| *action.borrow_mut() = None);
    if let Some(build) = build.or(staged_build) {
        mark_skip_sent(build);
    }
    set_pending(None);
}

fn forget_staged(build: &str) {
    let was_it = STAGED.with(|staged| {
        let mut staged = staged.borrow_mut();
        let was_it = staged.as_ref().is_some_and(|staged| staged.build == build);
        if was_it {
            *staged = None;
        }
        was_it
    });
    if was_it {
        set_pending(None);
    }
}

fn updater_running() -> bool {
    UPDATER.with(|cell| cell.try_borrow().map_or(true, |cell| cell.is_some()))
}

fn answer_soon() {
    let answered = UPDATER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut cell) => cell.as_mut().is_some_and(Updater::answer_now),
        Err(_) => false,
    });
    if !answered {
        arm_tick(Duration::from_secs(1));
    }
}

fn apply_test_pending_update(isolated: bool) {
    if crate::cli::test_hooks_allowed(isolated)
        && let Some(version) = std::env::var(TEST_PENDING_UPDATE_ENV)
            .ok()
            .filter(|version| !version.is_empty())
    {
        set_pending(Some(PendingUpdate {
            version: display_version(&version),
            downloaded: true,
        }));
    }
}

fn bump_start_generation() -> u64 {
    START_GENERATION.with(|current| {
        let next = current.get().wrapping_add(1);
        current.set(next);
        next
    })
}

fn schedule_deferred_start(isolated: bool, background: bool) -> Option<u64> {
    if retries_stopped() || updater_running() {
        return None;
    }
    let generation = bump_start_generation();
    platform::later(SPARKLE_START_DELAY, move || {
        deferred_start_if(generation, isolated, background, retries_stopped());
    });
    Some(generation)
}

fn deferred_start_if(generation: u64, isolated: bool, background: bool, stopped: bool) -> bool {
    if stopped || START_GENERATION.with(|current| current.get()) != generation || updater_running()
    {
        return false;
    }
    with(isolated, background, |_| ());
    true
}

pub(crate) fn start_for(coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {
    platform::attach(coordinator);
    let told = std::sync::Arc::downgrade(coordinator);
    on_pending_change(move || {
        if let Some(coordinator) = told.upgrade() {
            coordinator
                .signal
                .emit(ardia_ui::host_data::HostTopics::UPDATES);
        }
    });
    let scratch = coordinator.config.scratch;
    let background = coordinator.config.background;
    coordinator.after_first_windows(move |coordinator| {
        platform::after_launch(coordinator);
        apply_test_pending_update(scratch);
        schedule_deferred_start(scratch, background);
    });
}

pub fn pending_update() -> Option<PendingUpdate> {
    PENDING.with(|pending| pending.borrow().clone())
}

pub fn on_pending_change(listener: impl Fn() + 'static) {
    ON_PENDING.with(|slot| *slot.borrow_mut() = Some(Box::new(listener)));
}

pub fn newly_shown(last_counted: Option<&str>, after: Option<&PendingUpdate>) -> bool {
    after.is_some_and(|after| last_counted != Some(after.version.as_str()))
}

fn count_shown(next: Option<&PendingUpdate>) {
    let counted = SHOWN_COUNTED.with(|slot| slot.borrow().clone());
    let Some(next) = next.filter(|next| newly_shown(counted.as_deref(), Some(next))) else {
        return;
    };
    ardia_telemetry::counts::count("update_button_shown");
    SHOWN_COUNTED.with(|slot| *slot.borrow_mut() = Some(next.version.clone()));
    if updater_running() {
        platform::set_default_string(SHOWN_DEFAULTS_KEY, &next.version);
    }
}

pub fn set_pending(next: Option<PendingUpdate>) {
    let before = PENDING.with(|pending| pending.replace(next.clone()));
    if before == next {
        return;
    }
    count_shown(next.as_ref());
    match &next {
        Some(update) => log::info!(
            "[updater] update {} is {}",
            update.version,
            if update.downloaded {
                "ready to install"
            } else {
                "available"
            }
        ),
        None => log::info!("[updater] no update is waiting"),
    }
    ON_PENDING.with(|slot| {
        if let Some(listener) = slot.borrow().as_ref() {
            listener();
        }
    });
}

fn arm_tick(after: Duration) {
    if retries_stopped() {
        return;
    }
    let generation = TICK_GENERATION.with(|current| {
        let next = current.get().wrapping_add(1);
        current.set(next);
        next
    });
    platform::later(after, move || scheduled_tick(generation));
}

pub fn scheduled_tick(generation: u64) {
    if retries_stopped() || TICK_GENERATION.with(|current| current.get()) != generation {
        return;
    }
    let ran = UPDATER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut cell) => {
            if let Some(updater) = cell.as_mut() {
                updater.tick();
            }
            true
        }
        Err(_) => false,
    });
    if !ran {
        arm_tick(SWITCH_RETRY_EVERY);
    }
}

pub fn with<T>(isolated: bool, background: bool, run: impl FnOnce(&mut Updater) -> T) -> T {
    UPDATER.with(|cell| {
        let mut cell = cell.borrow_mut();
        let updater = cell.get_or_insert_with(|| {
            bump_start_generation();
            Updater::new(isolated, background)
        });
        updater.settle_noted();
        CHANNEL.with(|current| current.set(updater.channel()));
        let result = run(updater);
        updater.settle_noted();
        CHANNEL.with(|current| current.set(updater.channel()));
        result
    })
}

pub fn settle_now() {
    UPDATER.with(|cell| {
        if let Ok(mut cell) = cell.try_borrow_mut()
            && let Some(updater) = cell.as_mut()
        {
            updater.settle_noted();
        }
    });
}

pub fn retry_switch() {
    let ran = UPDATER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut cell) => {
            if let Some(updater) = cell.as_mut() {
                updater.retry.fired();
                if !retries_stopped() {
                    updater.settle_noted();
                }
            }
            true
        }
        Err(_) => false,
    });
    if !ran && !retries_stopped() {
        platform::retry_after(SWITCH_RETRY_EVERY);
    }
}

pub fn note_later(event: SwitchEvent) {
    NOTED.with(|noted| noted.borrow_mut().push(event));
}

pub fn held_update_dropped() {
    platform::held_update_dropped();
}

pub fn remember_install_failure(build: u64) {
    platform::remember_install_failure(build);
}

pub fn flush_settings(wait_at_most: Duration) {
    platform::flush_settings(wait_at_most);
}

pub fn current_channel() -> UpdateChannel {
    CHANNEL.with(|current| current.get())
}

impl Updater {
    fn new(isolated: bool, background: bool) -> Self {
        let mut updater = Updater {
            isolated,
            background,
            switch: SwitchCheck::default(),
            retry: SwitchRetry::default(),
            sparkle: None,
            installed_at: None,
            just_installed: false,
            first_tick: true,
            force_next: false,
            scheduled_check: None,
        };
        if !isolated {
            SHOWN_COUNTED
                .with(|slot| *slot.borrow_mut() = platform::default_string(SHOWN_DEFAULTS_KEY));
            updater.remember_channel();
            let (installed_at, just_installed) = Self::remember_install(platform::now_secs());
            updater.installed_at = Some(installed_at);
            updater.just_installed = just_installed;
            platform::set_default_integer(
                SPARKLE_INTERVAL_DEFAULTS_KEY,
                update_cadence::SPARKLE_FALLBACK_EVERY,
            );
        }
        apply_test_pending_update(isolated);
        if updater.configured_by_bundle() {
            updater.sparkle = platform::Sparkle::start();
            if let Some(feed) = updater
                .sparkle
                .as_ref()
                .and_then(platform::Sparkle::feed_url)
            {
                FEED.with(|slot| *slot.borrow_mut() = Some(feed));
            }
            if updater.sparkle.is_some() {
                arm_tick(FIRST_TICK_AFTER);
            }
            match &updater.sparkle {
                Some(_) => log::info!(
                    "[updater] Sparkle started on the {} channel",
                    channel_name(updater.channel())
                ),
                None => log::warn!("[updater] Sparkle didn't start"),
            }
        }
        updater
    }

    fn remember_install(now: i64) -> (i64, bool) {
        let version = platform::short_version().unwrap_or_default();
        let stored = platform::default_string(INSTALLED_DEFAULTS_KEY)
            .as_deref()
            .and_then(update_cadence::parse_stamp);
        let (stamp, changed): (InstallStamp, bool) =
            update_cadence::install_stamp(stored, &version, now);
        if changed {
            platform::set_default_string(
                INSTALLED_DEFAULTS_KEY,
                &update_cadence::format_stamp(&stamp),
            );
        }
        (stamp.at, changed)
    }

    fn last_check(&self, now: i64) -> Option<i64> {
        let ours =
            platform::default_string(LAST_ATTEMPT_DEFAULTS_KEY).and_then(|at| at.parse().ok());
        let sparkle = self
            .sparkle
            .as_ref()
            .and_then(platform::Sparkle::last_check_ms)
            .filter(|ms| ms.is_finite())
            .map(|ms| (ms / 1000.0) as i64);
        update_cadence::latest_past_check(ours, sparkle, now)
    }

    fn failures() -> u32 {
        platform::default_string(FAILURES_DEFAULTS_KEY)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    }

    pub fn plan(&self, now: i64) -> Plan {
        update_cadence::plan(Schedule {
            channel: self.channel(),
            installed_at: self.installed_at,
            now,
            last_check: self.last_check(now),
            failures: Self::failures(),
        })
    }

    fn tick(&mut self) {
        if self.sparkle.is_none() {
            return;
        }
        if staged_action_waiting() {
            if !self.answer_now() {
                arm_tick(if hurrying_drop() {
                    Duration::from_secs(1)
                } else {
                    BUSY_RETRY_AFTER
                });
            }
            return;
        }
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        let now = platform::now_secs();
        let plan = self.plan(now);
        let launch = if self.first_tick {
            update_cadence::launch_check(self.just_installed, plan, now)
        } else {
            LaunchCheck::Wait
        };
        let wanted = self.force_next || self.just_installed || plan.due(now);
        if !wanted {
            self.first_tick = false;
            return arm_tick(Duration::from_secs(plan.wait_from(now) as u64));
        }
        if !sparkle.automatic_checks() && !self.force_next {
            return arm_tick(Duration::from_secs(update_cadence::RECHECK_AT_MOST as u64));
        }
        if let Some(feed) = sparkle.feed_url() {
            FEED.with(|slot| *slot.borrow_mut() = Some(feed));
        }
        if sparkle.session_in_progress() || self.switch.pending() || !sparkle.can_check() {
            return arm_tick(BUSY_RETRY_AFTER);
        }
        if let Some(field) = launch.count_field() {
            ardia_telemetry::counts::count(field);
        }
        self.first_tick = false;
        self.force_next = false;
        self.just_installed = false;
        let channel = self.channel();
        platform::set_default_string(LAST_ATTEMPT_DEFAULTS_KEY, &now.to_string());
        ardia_telemetry::counts::count(plan.cadence.count_field(channel));
        log::info!(
            "[updater] scheduled {} check ({:?}, {:?}, every {} min)",
            channel_name(channel),
            plan.cadence,
            launch,
            plan.every / 60
        );
        match staged() {
            Some(staged) => read_feed_for(staged),
            None => {
                self.scheduled_check = Some(plan.cadence);
                sparkle.check_in_background();
            }
        }
        let after = self.plan(now);
        arm_tick(Duration::from_secs(after.wait_from(now).max(1) as u64));
    }

    fn answer_now(&mut self) -> bool {
        let Some(sparkle) = &self.sparkle else {
            return false;
        };
        let Some(action) = STAGED_ACTION.with(|action| action.borrow().clone()) else {
            return false;
        };
        if ANSWERING.with(|answering| answering.borrow().is_some())
            || sparkle.session_in_progress()
            || !sparkle.can_check()
        {
            return false;
        }
        ANSWERING.with(|answering| *answering.borrow_mut() = Some(action));
        sparkle.check_in_background();
        true
    }

    fn cycle_finished(&mut self, failed: bool) {
        if !failed {
            DROP_FAILURES.with(|failures| failures.set(0));
            HURRY_UNTIL.with(|until| until.set(None));
        }
        if let Some((build, action)) = ANSWERING.with(|answering| answering.borrow_mut().take())
            && STAGED_ACTION.with(|slot| slot.borrow().as_ref() == Some(&(build.clone(), action)))
        {
            if action == StagedAction::Drop && failed {
                let shift = DROP_FAILURES.with(|failures| {
                    let count = failures.get();
                    failures.set(count.saturating_add(1));
                    count.min(8)
                });
                let cap = if hurrying_drop() {
                    Duration::from_secs(2)
                } else {
                    Duration::from_secs(60)
                };
                let retry_after =
                    Duration::from_millis(250u64.saturating_mul(1u64 << shift)).min(cap);
                log::warn!(
                    "[updater] the cycle to drop build {build} failed before Sparkle asked; retrying in {} ms",
                    retry_after.as_millis()
                );
                arm_tick(retry_after);
            } else {
                DROP_FAILURES.with(|failures| failures.set(0));
                HURRY_UNTIL.with(|until| until.set(None));
                log::info!(
                    "[updater] the installer for build {build} was gone before it could be asked to {}",
                    if action == StagedAction::Drop {
                        "stop"
                    } else {
                        "install"
                    }
                );
                STAGED_ACTION.with(|slot| *slot.borrow_mut() = None);
                forget_staged(&build);
                if action == StagedAction::Drop {
                    mark_skip_sent(build);
                }
                self.force_next = true;
                arm_tick(Duration::from_secs(1));
            }
        }
        if let Some(build) = INSTALLING.with(|installing| installing.borrow_mut().take())
            && failed
        {
            log::warn!("[updater] installing build {build} failed");
            forget_staged(&build);
            self.force_next = true;
            arm_tick(Duration::from_secs(1));
        }
        if FOLLOW_UP.with(|follow| follow.replace(false)) {
            self.force_next = true;
            arm_tick(Duration::from_secs(1));
        }
        if self.scheduled_check.take().is_none() {
            return;
        }
        let failures = if failed {
            ardia_telemetry::counts::count("update_checks_scheduled_failed");
            Self::failures().saturating_add(1)
        } else {
            0
        };
        platform::set_default_string(FAILURES_DEFAULTS_KEY, &failures.to_string());
        arm_tick(Duration::from_secs(1));
    }

    pub fn install_now(&mut self) {
        let Some(pending) = pending_update() else {
            return;
        };
        ardia_telemetry::counts::count("update_button_clicks");
        if self.sparkle.is_none() {
            return log::info!(
                "[updater] install of {} asked, with no updater here",
                pending.version
            );
        }
        if self
            .sparkle
            .as_ref()
            .is_some_and(platform::Sparkle::install)
        {
            return;
        }
        match staged().filter(|_| pending.downloaded) {
            Some(staged) if dropping(&staged.build) => {}
            Some(staged) => {
                STAGED_ACTION.with(|action| {
                    *action.borrow_mut() = Some((staged.build, StagedAction::Install))
                });
                if !self.answer_now() {
                    arm_tick(Duration::from_secs(1));
                }
            }
            None => {
                if let Some(sparkle) = &self.sparkle {
                    sparkle.check();
                }
            }
        }
    }

    fn feed_override() -> Option<String> {
        std::env::var("ARDIA_UPDATE_FEED")
            .ok()
            .filter(|feed| !feed.is_empty())
    }

    fn configured_by_bundle(&self) -> bool {
        if self.isolated && Self::feed_override().is_none() {
            return false;
        }
        build_configured()
    }

    pub fn configured(&self) -> bool {
        self.sparkle.is_some() && self.configured_by_bundle()
    }

    pub fn build_channel() -> UpdateChannel {
        platform::build_channel()
    }

    pub fn channel(&self) -> UpdateChannel {
        chosen_channel(
            platform::default_string(CHANNEL_DEFAULTS_KEY).as_deref(),
            Self::build_channel,
        )
    }

    fn remember_channel(&self) {
        if platform::default_string(CHANNEL_DEFAULTS_KEY).is_none() {
            platform::set_default_string(CHANNEL_DEFAULTS_KEY, channel_name(Self::build_channel()));
        }
    }

    pub fn state(&self) -> UpdaterState {
        let version = platform::short_version().unwrap_or_default();
        let sparkle = self.sparkle.as_ref();
        UpdaterState {
            configured: self.configured(),
            automatic_checks: sparkle.map_or_else(
                || platform::default_bool("SUEnableAutomaticChecks"),
                platform::Sparkle::automatic_checks,
            ),
            automatic_downloads: sparkle.map_or_else(
                || platform::default_bool("SUAutomaticallyUpdate"),
                platform::Sparkle::automatic_downloads,
            ),
            can_check: sparkle.is_none_or(platform::Sparkle::can_check),
            session_in_progress: sparkle.is_some_and(platform::Sparkle::session_in_progress),
            last_check_ms: sparkle.and_then(platform::Sparkle::last_check_ms),
            display_version: display_version(&version),
            version,
            channel: self.channel(),
            switch_check: self.switch.report(),
        }
    }

    pub fn set_automatic(&mut self, on: bool) {
        match &self.sparkle {
            Some(sparkle) => {
                sparkle.set_automatic(on);
                arm_tick(FIRST_TICK_AFTER);
            }
            None => {
                platform::set_default_bool("SUEnableAutomaticChecks", on);
                platform::set_default_bool("SUAutomaticallyUpdate", on);
            }
        }
    }

    pub fn set_channel(&mut self, channel: UpdateChannel) {
        let switched = channel != self.channel();
        platform::set_default_string(CHANNEL_DEFAULTS_KEY, channel_name(channel));
        if !switched {
            return;
        }
        CHANNEL.with(|current| current.set(channel));
        platform::channel_switched(channel);
        if let Some(staged) = staged() {
            set_pending(None);
            read_feed_for(staged);
        }
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        self.switch.handle(SwitchEvent::Switched(channel));
        if sparkle.session_in_progress() {
            return;
        }
        self.start_switched_check();
    }

    fn start_switched_check(&mut self) {
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        self.switch.handle(SwitchEvent::Started);
        if sparkle.can_check() {
            sparkle.check();
        } else {
            log::info!(
                "Sparkle can't check the {} channel after the switch yet",
                channel_name(self.channel())
            );
            self.switch.handle(SwitchEvent::Finished { failed: true });
        }
    }

    fn settle_noted(&mut self) {
        for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            if let SwitchEvent::Finished { failed } = event {
                self.cycle_finished(failed);
            }
            self.switch.handle(event);
        }
        let busy = self
            .sparkle
            .as_ref()
            .is_some_and(platform::Sparkle::session_in_progress);
        let step = self.switch.step(busy);
        if step == SwitchStep::Start {
            self.start_switched_check();
        }
        if let Some(after) = self.retry.next(step, retries_stopped()) {
            if self.retry.gave_up() {
                log::warn!(
                    "[updater] the switch to the {} channel waited {} s for Sparkle; it checks on the next update action",
                    channel_name(self.channel()),
                    SWITCH_RETRY_LIMIT
                );
            }
            platform::retry_after(after);
        }
    }

    pub fn check_now(&mut self) {
        if !self.configured() {
            if self.background {
                log::info!("update checks are off in this instance");
            } else {
                platform::show_not_set_up();
            }
            return;
        }
        let pending = self.switch.pending();
        self.switch.handle(SwitchEvent::ManualCheck);
        if pending {
            return;
        }
        if let Some(sparkle) = &self.sparkle {
            sparkle.check();
        }
    }
}

pub fn allowed_channels(channel: UpdateChannel) -> &'static [&'static str] {
    match channel {
        UpdateChannel::Nightly => &["nightly"],
        UpdateChannel::Stable => &[],
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject, Sel};
    use objc2::{AnyThread, DefinedClass, class, define_class, msg_send};
    use objc2_foundation::{NSError, NSSet, NSString};

    use super::{
        PendingUpdate, StagedAnswer, SwitchEvent, allowed_channels, answer_for_staged,
        current_channel, display_version, note_later, pending_update, set_pending,
    };

    pub const STAGE_INSTALLING: isize = 2;
    pub const CHOICE_SKIP: isize = 0;
    pub const CHOICE_INSTALL: isize = 1;
    pub const CHOICE_DISMISS: isize = 2;

    pub fn attach(_coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {}
    pub fn held_update_dropped() {}
    pub fn remember_install_failure(_build: u64) {}
    pub fn after_launch(_coordinator: &crate::coordinator::AppCoordinator) {}
    pub fn flush_settings(_wait_at_most: std::time::Duration) {}
    pub fn channel_switched(_channel: super::UpdateChannel) {}

    pub fn retry_after(after: std::time::Duration) {
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            after,
            super::retry_switch,
        );
    }

    pub fn later(after: std::time::Duration, job: impl FnOnce() + Send + 'static) {
        crate::counted::main_queue::later_under(crate::counted::token(), after, job);
    }

    pub fn now_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64)
    }

    pub fn read_feed(
        build: String,
        channel: super::UpdateChannel,
        generation: u64,
        feed: String,
        allowed: Vec<String>,
    ) {
        let os = crate::telemetry::os_version().unwrap_or_default();
        let current = info_string("CFBundleVersion").unwrap_or_default();
        let failed = build.clone();
        let started =
            crate::counted::thread_under("update-feed", crate::counted::token(), move || {
                let names: Vec<&str> = allowed.iter().map(String::as_str).collect();
                let outcome = crate::net::shared()
                    .and_then(|transport| transport.send("GET", &feed, &[], None).ok())
                    .filter(|reply| reply.ok())
                    .ok_or(())
                    .and_then(|reply| {
                        crate::update_cadence::feed_read(&reply.text(), &names, &os, &current)
                            .map_err(drop)
                    });
                later(std::time::Duration::ZERO, move || {
                    super::staged_checked(build, channel, generation, outcome)
                });
            });
        if let Err(problem) = started {
            log::warn!("[updater] couldn't read the update feed: {problem}");
            super::staged_checked(failed, channel, generation, Err(()));
        }
    }

    pub const SKIP_KEYS: [&str; 3] = [
        "SUSkippedVersion",
        "SUSkippedMajorVersion",
        "SUSkippedMajorSubreleaseVersion",
    ];

    fn default_object(key: &str) -> Option<Retained<AnyObject>> {
        let defaults = defaults()?;
        let key = NSString::from_str(key);
        unsafe { msg_send![&*defaults, objectForKey: &*key] }
    }

    fn set_default_object(key: &str, value: Option<&AnyObject>) {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        match value {
            Some(value) => {
                let _: () = unsafe { msg_send![&*defaults, setObject: value, forKey: &*key] };
            }
            None => {
                let _: () = unsafe { msg_send![&*defaults, removeObjectForKey: &*key] };
            }
        }
    }

    fn skip_keeping_skips(reply: &block2::Block<dyn Fn(isize)>) {
        let saved: Vec<Option<Retained<AnyObject>>> =
            SKIP_KEYS.iter().map(|key| default_object(key)).collect();
        reply.call((CHOICE_SKIP,));
        let restore = RestoreSkips(saved);
        later(std::time::Duration::ZERO, move || restore.apply());
    }

    struct RestoreSkips(Vec<Option<Retained<AnyObject>>>);

    unsafe impl Send for RestoreSkips {}

    impl RestoreSkips {
        fn apply(self) {
            for (key, value) in SKIP_KEYS.iter().zip(self.0) {
                set_default_object(key, value.as_deref());
            }
        }
    }

    fn item_channel(item: &AnyObject) -> Option<String> {
        let channel: Option<Retained<NSString>> = unsafe { msg_send![item, channel] };
        channel
            .map(|channel| channel.to_string())
            .filter(|channel| !channel.is_empty())
    }

    fn item_build(item: &AnyObject) -> String {
        let build: Option<Retained<NSString>> = unsafe { msg_send![item, versionString] };
        build.map(|build| build.to_string()).unwrap_or_default()
    }

    fn item_version(item: &AnyObject) -> String {
        let shown: Option<Retained<NSString>> = unsafe { msg_send![item, displayVersionString] };
        shown
            .map(|version| display_version(&version.to_string()))
            .unwrap_or_default()
    }

    pub fn set_default_integer(key: &str, value: i64) {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        let _: () = unsafe { msg_send![&*defaults, setInteger: value as isize, forKey: &*key] };
    }

    fn defaults() -> Option<Retained<AnyObject>> {
        unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] }
    }

    pub fn short_version() -> Option<String> {
        info_string("CFBundleShortVersionString")
    }

    pub fn build_channel() -> super::UpdateChannel {
        match info_string(super::CHANNEL_DEFAULTS_KEY).as_deref() {
            Some("nightly") => super::UpdateChannel::Nightly,
            _ => super::UpdateChannel::Stable,
        }
    }

    pub fn info_string_peek(key: &str) -> Option<String> {
        info_string(key)
    }

    pub fn info_string(key: &str) -> Option<String> {
        let bundle: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSBundle), mainBundle] };
        let bundle = bundle?;
        let key = NSString::from_str(key);
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
        let value = value?;
        let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
        if !is_string {
            return None;
        }
        let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
        Some(text.to_string()).filter(|text| !text.is_empty())
    }

    pub fn default_string(key: &str) -> Option<String> {
        let defaults = defaults()?;
        let key = NSString::from_str(key);
        let value: Option<Retained<NSString>> =
            unsafe { msg_send![&*defaults, stringForKey: &*key] };
        value.map(|value| value.to_string())
    }

    pub fn set_default_string(key: &str, value: &str) {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        let value = NSString::from_str(value);
        let _: () = unsafe { msg_send![&*defaults, setObject: &*value, forKey: &*key] };
    }

    pub fn default_bool(key: &str) -> bool {
        let Some(defaults) = defaults() else {
            return false;
        };
        let key = NSString::from_str(key);
        let on: Bool = unsafe { msg_send![&*defaults, boolForKey: &*key] };
        on.as_bool()
    }

    pub fn set_default_bool(key: &str, on: bool) {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        let _: () = unsafe { msg_send![&*defaults, setBool: Bool::new(on), forKey: &*key] };
    }

    pub fn show_not_set_up() {
        let alert: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSAlert), new] };
        let Some(alert) = alert else {
            return;
        };
        let name: Retained<NSString> = unsafe {
            let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            msg_send![&*info, processName]
        };
        let title = NSString::from_str(super::NOT_SET_UP_TITLE);
        let detail = NSString::from_str(&format!(
            "This copy of {name} doesn't have an update feed, so it can't check for new versions. Get newer versions from wherever you got this one."
        ));
        let ok = NSString::from_str("OK");
        unsafe {
            let _: () = msg_send![&*alert, setMessageText: &*title];
            let _: () = msg_send![&*alert, setInformativeText: &*detail];
            let _: Option<Retained<AnyObject>> = msg_send![&*alert, addButtonWithTitle: &*ok];
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let key: Option<Retained<AnyObject>> = msg_send![&*app, keyWindow];
            let sheet: Option<Retained<AnyObject>> = match &key {
                Some(window) => msg_send![&**window, attachedSheet],
                None => None,
            };
            match (key, sheet) {
                (Some(window), None) => {
                    let _: () = msg_send![&*alert, beginSheetModalForWindow: &*window, completionHandler: std::ptr::null::<AnyObject>()];
                }
                _ => {
                    let _: isize = msg_send![&*alert, runModal];
                }
            }
        }
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaGpuiUpdaterDelegate"]
        struct UpdaterDelegate;

        impl UpdaterDelegate {
            #[unsafe(method_id(allowedChannelsForUpdater:))]
            fn allowed(&self, _updater: &AnyObject) -> Retained<NSSet<NSString>> {
                let channel = current_channel();
                let names: Vec<Retained<NSString>> = allowed_channels(channel)
                    .iter()
                    .map(|name| NSString::from_str(name))
                    .collect();
                NSSet::from_retained_slice(&names)
            }

            #[unsafe(method_id(feedURLStringForUpdater:))]
            fn feed_override(&self, _updater: &AnyObject) -> Option<Retained<NSString>> {
                super::Updater::feed_override().map(|feed| NSString::from_str(&feed))
            }

            #[unsafe(method(updater:didFindValidUpdate:))]
            fn found(&self, _updater: &AnyObject, item: &AnyObject) {
                if !super::on_channel(item_channel(item).as_deref(), current_channel()) {
                    return;
                }
                let shown: Option<Retained<NSString>> = unsafe { msg_send![item, displayVersionString] };
                let version = shown.map(|v| display_version(&v.to_string())).unwrap_or_default();
                note_later(SwitchEvent::Found(version));
            }

            #[unsafe(method(updaterDidNotFindUpdate:error:))]
            fn not_found(&self, _updater: &AnyObject, error: &NSError) {
                if pending_update().is_some_and(|pending| !pending.downloaded) {
                    set_pending(None);
                }
                let reason_key = NSString::from_str("SPUNoUpdateFoundReason");
                let info = error.userInfo();
                let reason: Option<Retained<AnyObject>> = info.objectForKey(&reason_key);
                let code: i32 = reason
                    .map(|number| unsafe { msg_send![&*number, intValue] })
                    .unwrap_or(0);
                note_later(SwitchEvent::NotFound { newer_than_latest: code == 2 });
            }

            #[unsafe(method(updater:willInstallUpdateOnQuit:immediateInstallationBlock:))]
            fn install_on_quit(
                &self,
                _updater: &AnyObject,
                item: &AnyObject,
                _install: &block2::Block<dyn Fn()>,
            ) -> Bool {
                let build = item_build(item);
                crate::update_prewarm::start(&build);
                super::on_staged(&build, &item_version(item), item_channel(item).as_deref());
                Bool::NO
            }

            #[unsafe(method(updater:didFinishUpdateCycleForUpdateCheck:error:))]
            fn finished(&self, _updater: &AnyObject, _check: isize, error: Option<&NSError>) {
                let failed = error.is_some_and(|error| {
                    !(error.domain().to_string() == "SUSparkleErrorDomain" && error.code() == 1001)
                });
                note_later(SwitchEvent::Finished { failed });
                super::settle_now();
            }
        }
    );

    struct SendChoiceReply(block2::RcBlock<dyn Fn(isize)>);

    unsafe impl Send for SendChoiceReply {}

    impl SendChoiceReply {
        fn call(&self, choice: isize) {
            self.0.call((choice,));
        }

        fn skip_keeping_skips(&self) {
            skip_keeping_skips(&self.0);
        }

        fn answer_install(&self, outcome: crate::update_prewarm::InstallOutcome) {
            match outcome {
                crate::update_prewarm::InstallOutcome::Proceed => self.call(CHOICE_INSTALL),
                crate::update_prewarm::InstallOutcome::Reject => self.skip_keeping_skips(),
            }
        }
    }

    pub struct DriverIvars {
        standard: Retained<AnyObject>,
        shown_build: std::cell::RefCell<Option<String>>,
        pending_install: crate::update_prewarm::PendingInstall,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaGpuiUserDriver"]
        #[ivars = DriverIvars]
        struct QuietDriver;

        impl QuietDriver {
            #[unsafe(method(respondsToSelector:))]
            fn responds(&self, selector: Sel) -> Bool {
                let own: Bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
                let standard: Bool =
                    unsafe { msg_send![&*self.ivars().standard, respondsToSelector: selector] };
                Bool::new(own.as_bool() || standard.as_bool())
            }

            #[unsafe(method_id(forwardingTargetForSelector:))]
            fn forward(&self, selector: Sel) -> Option<Retained<AnyObject>> {
                let standard: Bool =
                    unsafe { msg_send![&*self.ivars().standard, respondsToSelector: selector] };
                standard.as_bool().then(|| self.ivars().standard.clone())
            }

            #[unsafe(method(showUpdateFoundWithAppcastItem:state:reply:))]
            fn found(&self, item: &AnyObject, state: &AnyObject, reply: &block2::Block<dyn Fn(isize)>) {
                let stage: isize = unsafe { msg_send![state, stage] };
                let user: Bool = unsafe { msg_send![state, userInitiated] };
                let channel = item_channel(item);
                let build = item_build(item);
                *self.ivars().shown_build.borrow_mut() = (!build.is_empty()).then(|| build.clone());
                if stage != STAGE_INSTALLING
                    && !super::on_channel(channel.as_deref(), current_channel())
                {
                    if user.as_bool() {
                        note_later(SwitchEvent::Switched(current_channel()));
                    }
                    self.ivars().pending_install.clear();
                    crate::update_prewarm::reject();
                    return skip_keeping_skips(reply);
                }
                if stage == STAGE_INSTALLING {
                    match answer_for_staged(&build, &item_version(item), channel.as_deref(), user.as_bool()) {
                        StagedAnswer::Skip => {
                            self.ivars().pending_install.clear();
                            crate::update_prewarm::reject();
                            return skip_keeping_skips(reply);
                        }
                        StagedAnswer::Install => {
                            let reply = SendChoiceReply(reply.copy());
                            let hold =
                                crate::update_prewarm::before_install(&build, move |outcome| {
                                    reply.answer_install(outcome);
                                });
                            self.ivars().pending_install.replace(Some(hold));
                            return;
                        }
                        StagedAnswer::Keep => {
                            crate::update_prewarm::warm(&build);
                            return reply.call((CHOICE_DISMISS,));
                        }
                        StagedAnswer::Ask => {
                            crate::update_prewarm::warm_for_prompt(&build);
                        }
                    }
                } else if !user.as_bool() {
                    if pending_update().is_none_or(|pending| !pending.downloaded) {
                        set_pending(Some(PendingUpdate {
                            version: item_version(item),
                            downloaded: false,
                        }));
                    }
                    return reply.call((CHOICE_DISMISS,));
                }
                let installing_build = (stage == STAGE_INSTALLING).then_some(build);
                let pending_install = self.ivars().pending_install.clone();
                let reply = reply.copy();
                let carried = crate::counted::carried();
                let watched = block2::RcBlock::new(move |choice: isize| {
                    let _counting = carried.enter();
                    if choice == CHOICE_SKIP {
                        pending_install.clear();
                        crate::update_prewarm::reject();
                        let build = installing_build.clone();
                        later(std::time::Duration::ZERO, move || {
                            super::staged_skipped_by_user(build)
                        });
                        reply.call((choice,));
                        return;
                    }
                    if choice == CHOICE_INSTALL
                        && let Some(build) = installing_build.as_deref()
                    {
                        let reply = SendChoiceReply(reply.clone());
                        let hold = crate::update_prewarm::before_install(build, move |outcome| {
                            reply.answer_install(outcome);
                        });
                        pending_install.replace(Some(hold));
                        return;
                    }
                    reply.call((choice,));
                });
                let _: () = unsafe {
                    msg_send![&*self.ivars().standard, showUpdateFoundWithAppcastItem: item, state: state, reply: &*watched]
                };
            }

            #[unsafe(method(showReadyToInstallAndRelaunch:))]
            fn ready_to_install(&self, reply: &block2::Block<dyn Fn(isize)>) {
                let build = self
                    .ivars()
                    .shown_build
                    .borrow()
                    .clone()
                    .or_else(|| super::staged().map(|staged| staged.build))
                    .filter(|build| !build.is_empty());
                if let Some(build) = build.as_deref() {
                    crate::update_prewarm::warm_for_prompt(build);
                }
                let pending_install = self.ivars().pending_install.clone();
                let reply = reply.copy();
                let carried = crate::counted::carried();
                let watched = block2::RcBlock::new(move |choice: isize| {
                    let _counting = carried.enter();
                    if choice == CHOICE_INSTALL
                        && let Some(build) = build.as_deref()
                    {
                        let reply = SendChoiceReply(reply.clone());
                        let hold = crate::update_prewarm::before_install(build, move |outcome| {
                            reply.answer_install(outcome);
                        });
                        pending_install.replace(Some(hold));
                        return;
                    }
                    if choice == CHOICE_SKIP {
                        pending_install.clear();
                        crate::update_prewarm::reject();
                    }
                    reply.call((choice,));
                });
                let _: () = unsafe {
                    msg_send![&*self.ivars().standard, showReadyToInstallAndRelaunch: &*watched]
                };
            }

            #[unsafe(method(dismissUpdateInstallation))]
            fn dismiss_installation(&self) {
                self.ivars().pending_install.clear();
                *self.ivars().shown_build.borrow_mut() = None;
                let _: () = unsafe { msg_send![&*self.ivars().standard, dismissUpdateInstallation] };
            }
        }
    );

    impl QuietDriver {
        fn new(standard: Retained<AnyObject>) -> Retained<QuietDriver> {
            let this = QuietDriver::alloc().set_ivars(DriverIvars {
                standard,
                shown_build: std::cell::RefCell::new(None),
                pending_install: crate::update_prewarm::PendingInstall::default(),
            });
            unsafe { msg_send![super(this), init] }
        }
    }

    pub struct Sparkle {
        updater: Retained<AnyObject>,
        _standard: Retained<AnyObject>,
        _driver: Retained<QuietDriver>,
        _delegate: Retained<UpdaterDelegate>,
    }

    impl Sparkle {
        fn framework_classes() -> Option<(Retained<AnyObject>, &'static AnyClass, &'static AnyClass)>
        {
            let bundle: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSBundle), mainBundle] };
            let bundle = bundle?;
            let frameworks: Option<Retained<NSString>> =
                unsafe { msg_send![&*bundle, privateFrameworksPath] };
            let path = NSString::from_str(&format!("{}/Sparkle.framework", frameworks?));
            let sparkle: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSBundle), bundleWithPath: &*path] };
            let sparkle = sparkle?;
            let loaded: Bool = unsafe { msg_send![&*sparkle, load] };
            if !loaded.as_bool() {
                return None;
            }
            let standard_class = AnyClass::get(c"SPUStandardUserDriver")?;
            let updater_class = AnyClass::get(c"SPUUpdater")?;
            Some((bundle, standard_class, updater_class))
        }

        pub fn available() -> bool {
            Self::framework_classes().is_some()
        }

        pub fn start() -> Option<Sparkle> {
            let (bundle, standard_class, updater_class) = Self::framework_classes()?;
            let delegate: Retained<UpdaterDelegate> =
                unsafe { msg_send![UpdaterDelegate::alloc(), init] };
            let standard: Option<Retained<AnyObject>> = unsafe {
                let made: *mut AnyObject = msg_send![standard_class, alloc];
                Retained::from_raw(
                    msg_send![made, initWithHostBundle: &*bundle, delegate: &*delegate],
                )
            };
            let standard = standard?;
            let driver = QuietDriver::new(standard.clone());
            if let Some(protocol) = objc2::runtime::AnyProtocol::get(c"SPUUserDriver") {
                let class: *const AnyClass = <QuietDriver as objc2::ClassType>::class();
                unsafe { objc2::ffi::class_addProtocol(class.cast_mut(), protocol) };
            }
            let updater: Option<Retained<AnyObject>> = unsafe {
                let made: *mut AnyObject = msg_send![updater_class, alloc];
                Retained::from_raw(msg_send![
                    made,
                    initWithHostBundle: &*bundle,
                    applicationBundle: &*bundle,
                    userDriver: &*driver,
                    delegate: &*delegate
                ])
            };
            let updater = updater?;
            let mut error: *mut NSError = std::ptr::null_mut();
            let started: Bool = unsafe { msg_send![&*updater, startUpdater: &mut error] };
            if !started.as_bool() {
                let reason = unsafe { error.as_ref() }
                    .map(|error| error.localizedDescription().to_string())
                    .unwrap_or_default();
                log::warn!("[updater] Sparkle didn't start: {reason}");
                return None;
            }
            Some(Sparkle {
                updater,
                _standard: standard,
                _driver: driver,
                _delegate: delegate,
            })
        }

        pub fn automatic_checks(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, automaticallyChecksForUpdates] };
            on.as_bool()
        }

        pub fn automatic_downloads(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, automaticallyDownloadsUpdates] };
            on.as_bool()
        }

        pub fn set_automatic(&self, on: bool) {
            unsafe {
                let _: () =
                    msg_send![&*self.updater, setAutomaticallyChecksForUpdates: Bool::new(on)];
                let _: () =
                    msg_send![&*self.updater, setAutomaticallyDownloadsUpdates: Bool::new(on)];
            }
        }

        pub fn can_check(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, canCheckForUpdates] };
            on.as_bool()
        }

        pub fn session_in_progress(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, sessionInProgress] };
            on.as_bool()
        }

        pub fn last_check_ms(&self) -> Option<f64> {
            let date: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*self.updater, lastUpdateCheckDate] };
            let seconds: f64 = unsafe { msg_send![&*date?, timeIntervalSince1970] };
            Some(seconds * 1000.0)
        }

        pub fn check(&self) {
            let _: () = unsafe { msg_send![&*self.updater, checkForUpdates] };
        }

        pub fn check_in_background(&self) {
            let _: () = unsafe { msg_send![&*self.updater, checkForUpdatesInBackground] };
        }

        pub fn feed_url(&self) -> Option<String> {
            let url: Option<Retained<AnyObject>> = unsafe { msg_send![&*self.updater, feedURL] };
            let text: Option<Retained<NSString>> = unsafe { msg_send![&*url?, absoluteString] };
            text.map(|text| text.to_string())
        }

        pub fn install(&self) -> bool {
            false
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "updater_linux.rs"]
mod platform;

#[cfg(target_os = "linux")]
pub(crate) use platform::{present_notice, relaunch_into_update};

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod platform {
    pub fn attach(_coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {}
    pub fn held_update_dropped() {}
    pub fn remember_install_failure(_build: u64) {}
    pub fn after_launch(_coordinator: &crate::coordinator::AppCoordinator) {}
    pub fn flush_settings(_wait_at_most: std::time::Duration) {}
    pub fn channel_switched(_channel: super::UpdateChannel) {}
    pub fn short_version() -> Option<String> {
        Some(crate::cli::current_app_version())
    }
    pub fn build_channel() -> super::UpdateChannel {
        super::channel_of_version(&crate::cli::current_app_version())
    }
    pub fn info_string(_key: &str) -> Option<String> {
        None
    }
    pub fn info_string_peek(key: &str) -> Option<String> {
        info_string(key)
    }
    pub fn default_string(_key: &str) -> Option<String> {
        None
    }
    pub fn set_default_string(_key: &str, _value: &str) {}
    pub fn default_bool(_key: &str) -> bool {
        false
    }
    pub fn set_default_bool(_key: &str, _on: bool) {}
    pub fn show_not_set_up() {}
    pub fn retry_after(_after: std::time::Duration) {}
    pub fn later(_after: std::time::Duration, _job: impl FnOnce() + Send + 'static) {}
    pub fn now_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64)
    }
    pub fn read_feed(
        build: String,
        channel: super::UpdateChannel,
        generation: u64,
        _feed: String,
        _allowed: Vec<String>,
    ) {
        super::staged_checked(build, channel, generation, Ok(None))
    }
    pub fn set_default_integer(_key: &str, _value: i64) {}

    pub struct Sparkle;

    impl Sparkle {
        pub fn available() -> bool {
            false
        }
        pub fn start() -> Option<Sparkle> {
            None
        }
        pub fn automatic_checks(&self) -> bool {
            false
        }
        pub fn automatic_downloads(&self) -> bool {
            false
        }
        pub fn set_automatic(&self, _on: bool) {}
        pub fn can_check(&self) -> bool {
            true
        }
        pub fn session_in_progress(&self) -> bool {
            false
        }
        pub fn last_check_ms(&self) -> Option<f64> {
            None
        }
        pub fn check(&self) {}
        pub fn check_in_background(&self) {}
        pub fn feed_url(&self) -> Option<String> {
            None
        }
        pub fn install(&self) -> bool {
            false
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::sync::{Arc, Weak};
    use std::time::Duration;

    use base64::Engine as _;
    use serde_json::Value;

    use super::{
        PendingUpdate, SwitchEvent, current_channel, display_version, note_later, set_pending,
        settle_now,
    };
    use crate::coordinator::AppCoordinator;
    use crate::windows_updates::{self as updates, Backend, Install, Prefs, Ready, Session};

    const AUTOMATIC_CHECKS_KEY: &str = "SUEnableAutomaticChecks";
    const AUTOMATIC_DOWNLOADS_KEY: &str = "SUAutomaticallyUpdate";
    const LAST_CHECK_MS_KEY: &str = "ACUpdateLastCheckMs";
    pub const INSTALL_FAILED_KEY: &str = "ACUpdateInstallFailedBuild";
    const INSTALL_RETRY_AFTER: Duration = Duration::from_secs(60);

    struct Attached {
        coordinator: Weak<AppCoordinator>,
        data_dir: Option<PathBuf>,
    }

    thread_local! {
        static ATTACHED: RefCell<Option<Attached>> = const { RefCell::new(None) };
        static PREFS: RefCell<Option<Prefs>> = const { RefCell::new(None) };
        static INSTALL: RefCell<Option<Option<Install>>> = const { RefCell::new(None) };
        static OFFERED: Cell<Option<(super::UpdateChannel, u64)>> = const { Cell::new(None) };
        static INSTALLING: Cell<bool> = const { Cell::new(false) };
    }

    pub fn attach(coordinator: &Arc<AppCoordinator>) {
        let data_dir = coordinator.config().data_dir.clone();
        PREFS.with(|prefs| {
            *prefs.borrow_mut() = Some(Prefs::open(
                data_dir.as_ref().map(|dir| dir.join(updates::PREFS_FILE)),
            ))
        });
        ATTACHED.with(|attached| {
            *attached.borrow_mut() = Some(Attached {
                coordinator: coordinator.weak(),
                data_dir,
            })
        });
    }

    fn attached_coordinator() -> Weak<AppCoordinator> {
        ATTACHED.with(|attached| {
            attached
                .borrow()
                .as_ref()
                .map(|attached| attached.coordinator.clone())
                .unwrap_or_default()
        })
    }

    fn data_dir() -> Option<PathBuf> {
        ATTACHED.with(|attached| attached.borrow().as_ref()?.data_dir.clone())
    }

    fn install() -> Option<Install> {
        INSTALL.with(|install| {
            install
                .borrow_mut()
                .get_or_insert_with(read_install)
                .clone()
        })
    }

    fn read_install() -> Option<Install> {
        let exe = std::env::current_exe().ok()?;
        match updates::read_install(exe.parent()?, updates::this_cpu()) {
            Ok(install) => Some(install),
            Err(reason) => {
                log::info!("[updater] this Windows build doesn't update itself ({reason:?})");
                None
            }
        }
    }

    #[cfg(test)]
    pub fn attach_for_test(data_dir: Option<PathBuf>, install: Option<Install>) {
        PREFS.with(|prefs| {
            *prefs.borrow_mut() = data_dir
                .as_ref()
                .map(|dir| Prefs::open(Some(dir.join(updates::PREFS_FILE))))
        });
        ATTACHED.with(|attached| {
            *attached.borrow_mut() = data_dir.map(|data_dir| Attached {
                coordinator: Weak::new(),
                data_dir: Some(data_dir),
            })
        });
        INSTALL.with(|slot| *slot.borrow_mut() = Some(install));
    }

    fn feed() -> updates::Feed {
        updates::Feed::release(super::Updater::feed_override())
    }

    fn with_prefs<T>(run: impl FnOnce(&mut Prefs) -> T) -> Option<T> {
        PREFS.with(|prefs| prefs.borrow_mut().as_mut().map(run))
    }

    fn automatic() -> bool {
        with_prefs(|prefs| prefs.flag(AUTOMATIC_CHECKS_KEY))
            .flatten()
            .unwrap_or(true)
    }

    pub fn short_version() -> Option<String> {
        Some(crate::cli::current_app_version())
    }
    pub fn build_channel() -> super::UpdateChannel {
        super::channel_of_version(&crate::cli::current_app_version())
    }
    pub fn info_string(key: &str) -> Option<String> {
        info_string_with(key, install)
    }
    pub fn info_string_peek(key: &str) -> Option<String> {
        info_string_with(key, peek_install)
    }
    fn peek_install() -> Option<Install> {
        INSTALL
            .with(|install| install.borrow().clone())
            .unwrap_or_else(read_install)
    }
    fn info_string_with(key: &str, install: impl FnOnce() -> Option<Install>) -> Option<String> {
        let refused_override = super::Updater::feed_override()
            .is_some_and(|feed| !ardia_update_core::is_valid_windows_published_under(&feed));
        if refused_override || data_dir().is_none() || install().is_none() {
            return None;
        }
        match key {
            "SUFeedURL" => Some(feed().base),
            "SUPublicEDKey" => Some(base64::engine::general_purpose::STANDARD.encode(feed().key)),
            _ => None,
        }
    }
    pub fn default_string(key: &str) -> Option<String> {
        with_prefs(|prefs| prefs.string(key)).flatten()
    }
    pub fn set_default_string(key: &str, value: &str) {
        with_prefs(|prefs| prefs.set(key, Value::from(value)));
    }
    pub fn default_bool(key: &str) -> bool {
        with_prefs(|prefs| prefs.flag(key))
            .flatten()
            .unwrap_or(false)
    }
    pub fn set_default_bool(key: &str, on: bool) {
        with_prefs(|prefs| prefs.set(key, Value::from(on)));
    }
    pub fn set_default_integer(key: &str, value: i64) {
        with_prefs(|prefs| prefs.set(key, Value::from(value)));
    }
    pub fn show_not_set_up() {}
    pub fn retry_after(after: Duration) {
        later(after, super::retry_switch);
    }
    pub fn later(after: Duration, job: impl FnOnce() + Send + 'static) {
        later_on(&attached_coordinator(), after, job);
    }

    fn later_on(
        coordinator: &Weak<AppCoordinator>,
        after: Duration,
        job: impl FnOnce() + Send + 'static,
    ) {
        match coordinator.upgrade() {
            Some(coordinator) => {
                coordinator.later_under("updater", crate::counted::token(), after, move |_| job());
            }
            None => log::debug!("[updater] no app to run an update step on"),
        }
    }
    pub fn now_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64)
    }
    pub fn read_feed(
        build: String,
        channel: super::UpdateChannel,
        generation: u64,
        _feed: String,
        _allowed: Vec<String>,
    ) {
        super::staged_checked(build, channel, generation, Ok(None))
    }

    fn offer(channel: super::UpdateChannel, build: u64, update: PendingUpdate) {
        OFFERED.with(|offered| offered.set(Some((channel, build))));
        set_pending(Some(update));
    }

    fn drop_offer() {
        OFFERED.with(|offered| offered.set(None));
        set_pending(None);
    }

    fn drop_offer_if(drops: impl FnOnce(super::UpdateChannel, u64) -> bool) {
        if OFFERED
            .with(Cell::get)
            .is_some_and(|(channel, build)| drops(channel, build))
        {
            drop_offer();
        }
    }

    fn drop_offer_from_another_channel(current: super::UpdateChannel) {
        drop_offer_if(|channel, _| channel != current);
    }

    pub fn held_update_dropped() {
        INSTALLING.with(|installing| installing.set(false));
    }

    pub fn remember_install_failure(build: u64) {
        set_default_integer(INSTALL_FAILED_KEY, build as i64);
    }

    pub fn after_launch(coordinator: &AppCoordinator) {
        let Some(build) = default_string(INSTALL_FAILED_KEY) else {
            return;
        };
        with_prefs(|prefs| prefs.set(INSTALL_FAILED_KEY, Value::Null));
        log::info!("[updater] the installer for build {build} didn't start when Ardia last quit");
        if !coordinator.show_update_notice(updates::install_failure_notice()) {
            log::info!("[updater] no window to tell about the failed update");
        }
    }

    pub fn flush_settings(wait_at_most: Duration) {
        PREFS.with(|prefs| {
            if let Some(prefs) = prefs.borrow().as_ref()
                && !prefs.flush_within(wait_at_most)
            {
                log::warn!("[updater] the update settings weren't all saved before quitting");
            }
        });
    }

    pub fn channel_switched(channel: super::UpdateChannel) {
        drop_offer_from_another_channel(channel);
        if let Some(coordinator) = attached_coordinator().upgrade() {
            coordinator.drop_held_update_off_channel(channel);
        }
    }

    pub fn deliver(
        backend: &Backend,
        channel: super::UpdateChannel,
        session: Session,
        install_after: bool,
    ) {
        let current = current_channel();
        drop_offer_from_another_channel(current);
        if channel != current {
            log::info!(
                "[updater] dropped a {} check's result after the switch to {}",
                super::channel_name(channel),
                super::channel_name(current)
            );
            note_later(SwitchEvent::Finished { failed: false });
            return settle_now();
        }
        match session {
            Session::UpToDate => {
                drop_offer();
                note_later(SwitchEvent::NotFound {
                    newer_than_latest: false,
                });
                note_later(SwitchEvent::Finished { failed: false });
            }
            Session::Found(offer_found) => {
                let shown = display_version(&offer_found.version);
                offer(
                    channel,
                    offer_found.build,
                    PendingUpdate {
                        version: shown.clone(),
                        downloaded: backend
                            .ready(channel)
                            .is_some_and(|ready| ready.offer.build == offer_found.build),
                    },
                );
                note_later(SwitchEvent::Found(shown));
                note_later(SwitchEvent::Finished { failed: false });
            }
            Session::Ready(ready) => {
                ardia_telemetry::counts::count("windows_update_downloads");
                let shown = display_version(&ready.offer.version);
                offer(
                    channel,
                    ready.offer.build,
                    PendingUpdate {
                        version: shown.clone(),
                        downloaded: true,
                    },
                );
                note_later(SwitchEvent::Found(shown));
                note_later(SwitchEvent::Finished { failed: false });
                if install_after {
                    install_ready(backend, ready, channel);
                }
            }
            Session::Failed(failure) => {
                ardia_telemetry::counts::count(if failure.downloading() {
                    "windows_update_download_failures"
                } else {
                    "windows_update_check_failures"
                });
                log::warn!(
                    "[updater] the Windows update check failed: {}",
                    failure.describe()
                );
                note_later(SwitchEvent::Finished { failed: true });
            }
        }
        settle_now();
    }

    fn install_ready(backend: &Backend, ready: Ready, channel: super::UpdateChannel) {
        if INSTALLING.with(|installing| installing.replace(true)) {
            return;
        }
        let backend = backend.clone();
        let coordinator = attached_coordinator();
        let started = crate::counted::thread_under(
            "windows-update-install",
            crate::counted::token(),
            move || {
                let build = ready.offer.build;
                let held = updates::hold(&ready, channel);
                later_on(&coordinator, Duration::ZERO, move || {
                    held_for_quit(&backend, channel, build, held)
                });
            },
        );
        if let Err(problem) = started {
            INSTALLING.with(|installing| installing.set(false));
            log::warn!("[updater] couldn't check the Windows update before installing: {problem}");
        }
    }

    pub fn held_for_quit(
        backend: &Backend,
        channel: super::UpdateChannel,
        build: u64,
        held: Result<updates::Held, updates::Failure>,
    ) {
        match held {
            Err(failure) if channel != current_channel() => {
                INSTALLING.with(|installing| installing.set(false));
                backend.forget_ready_of(channel, build);
                log::info!(
                    "[updater] a {} update that no longer applies failed its check: {}",
                    super::channel_name(channel),
                    failure.describe()
                );
            }
            Ok(held) => {
                log::info!(
                    "[updater] build {} is verified and held; it installs once Ardia has quit",
                    held.ready().offer.build
                );
                let kept = attached_coordinator().upgrade().is_some_and(|coordinator| {
                    coordinator.hold_update_for_quit(held, current_channel())
                });
                if kept {
                    later(INSTALL_RETRY_AFTER, || {
                        INSTALLING.with(|installing| installing.set(false))
                    });
                } else {
                    INSTALLING.with(|installing| installing.set(false));
                }
            }
            Err(failure) => {
                INSTALLING.with(|installing| installing.set(false));
                ardia_telemetry::counts::count("windows_update_install_failures");
                log::warn!(
                    "[updater] the Windows update didn't install: {}",
                    failure.describe()
                );
                backend.forget_ready_of(channel, build);
                drop_offer_if(|offered_on, offered| offered_on == channel && offered == build);
            }
        }
    }

    pub struct Sparkle {
        backend: Backend,
    }

    impl Sparkle {
        pub fn available() -> bool {
            data_dir().is_some() && peek_install().is_some()
        }
        pub fn start() -> Option<Sparkle> {
            let downloads = data_dir()?.join(updates::DOWNLOADS_FOLDER);
            let transport = crate::net::shared_when_first_used()?;
            Some(Sparkle {
                backend: Backend::new(install()?, feed(), downloads, transport),
            })
        }
        pub fn automatic_checks(&self) -> bool {
            automatic()
        }
        pub fn automatic_downloads(&self) -> bool {
            automatic()
        }
        pub fn set_automatic(&self, on: bool) {
            set_default_bool(AUTOMATIC_CHECKS_KEY, on);
            set_default_bool(AUTOMATIC_DOWNLOADS_KEY, on);
        }
        pub fn can_check(&self) -> bool {
            !self.backend.busy()
        }
        pub fn session_in_progress(&self) -> bool {
            self.backend.busy()
        }
        pub fn last_check_ms(&self) -> Option<f64> {
            default_string(LAST_CHECK_MS_KEY).and_then(|ms| ms.parse().ok())
        }
        pub fn check(&self) {
            drop_offer_from_another_channel(current_channel());
            note_later(SwitchEvent::Switched(current_channel()));
            note_later(SwitchEvent::Started);
            self.begin(true, false);
        }
        pub fn check_in_background(&self) {
            self.begin(automatic(), false);
        }
        pub fn feed_url(&self) -> Option<String> {
            Some(self.backend.feed_url(current_channel()))
        }
        pub fn install(&self) -> bool {
            let channel = current_channel();
            drop_offer_from_another_channel(channel);
            match self.backend.ready(channel) {
                Some(ready) => install_ready(&self.backend, ready, channel),
                None => self.begin(true, true),
            }
            true
        }

        fn begin(&self, fetch_installer: bool, install_after: bool) {
            let backend = self.backend.clone();
            let coordinator = attached_coordinator();
            let channel = current_channel();
            let started = self
                .backend
                .begin(channel, fetch_installer, move |session| {
                    later_on(&coordinator, Duration::ZERO, move || {
                        set_default_integer(LAST_CHECK_MS_KEY, now_secs().saturating_mul(1000));
                        deliver(&backend, channel, session, install_after);
                    });
                });
            if started {
                ardia_telemetry::counts::count("windows_update_checks");
            } else if self.backend.busy() {
                log::info!("[updater] a Windows update check is already running");
            } else {
                note_later(SwitchEvent::Finished { failed: true });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StagedAction as Act;
    use StagedAnswer as Ans;
    use SwitchEvent as E;
    use SwitchPhase as P;

    const NIGHTLY: UpdateChannel = UpdateChannel::Nightly;
    const STABLE: UpdateChannel = UpdateChannel::Stable;
    const N1: &str = "0.2.50 Nightly 1";
    const N2: &str = "0.2.50 Nightly 2";

    struct CleanState;

    impl Drop for CleanState {
        fn drop(&mut self) {
            reset();
        }
    }

    fn reset() {
        STAGED.with(|s| *s.borrow_mut() = None);
        STAGED_ACTION.with(|s| *s.borrow_mut() = None);
        DROPPED_FOR.with(|s| *s.borrow_mut() = None);
        READING.with(|s| *s.borrow_mut() = None);
        INSTALLING.with(|s| *s.borrow_mut() = None);
        FOLLOW_UP.with(|s| s.set(false));
        ANSWERING.with(|s| *s.borrow_mut() = None);
        DROP_FAILURES.with(|f| f.set(0));
        HURRY_UNTIL.with(|u| u.set(None));
        clear_skip_sent(None);
        CHANNEL.with(|s| s.set(NIGHTLY));
        set_pending(None);
    }

    fn phase(c: &SwitchCheck) -> Option<SwitchPhase> {
        c.report().map(|r| r.phase)
    }

    fn step(s: &mut SwitchCheck, r: &mut SwitchRetry, busy: bool) -> (bool, Option<Duration>) {
        let st = s.step(busy);
        (st == SwitchStep::Start, r.next(st, false))
    }

    fn sw(events: impl IntoIterator<Item = SwitchEvent>) -> SwitchCheck {
        let mut c = SwitchCheck::default();
        events.into_iter().for_each(|e| c.handle(e));
        c
    }

    fn pair(events: impl IntoIterator<Item = SwitchEvent>) -> (SwitchCheck, SwitchRetry) {
        (sw(events), SwitchRetry::default())
    }

    fn stage(build: &str, shown: &str, ch: Option<&str>) {
        let entry = Staged {
            build: build.into(),
            shown: shown.into(),
            channel: ch.map(str::to_owned),
        };
        STAGED.with(|s| *s.borrow_mut() = Some(entry));
    }

    fn ok(build: &str) -> Result<Option<String>, ()> {
        Ok(Some(build.into()))
    }

    fn read(build: &str, ch: UpdateChannel, outcome: Result<Option<String>, ()>) {
        let seq = begin_read(build, ch).expect("no read in flight");
        staged_checked(build.into(), ch, seq, outcome);
    }

    fn ready(ver: &str) -> PendingUpdate {
        PendingUpdate {
            version: ver.into(),
            downloaded: true,
        }
    }

    #[test]
    fn switch_check_state_machine_resumes_and_retries() {
        let fin = |failed| E::Finished { failed };
        let nf = |newer_than_latest| E::NotFound { newer_than_latest };

        let mut c = sw([E::Switched(NIGHTLY)]);
        assert!(!c.starts_now(true) && c.waiting() && c.starts_now(false));
        c.handle(E::Started);
        assert!(!c.starts_now(false));

        let mut c = sw([E::Switched(NIGHTLY)]);
        assert!(c.pending() && !c.take_resume());
        c.handle(E::ManualCheck);
        assert!(c.user_asked());
        c.handle(fin(false));
        assert!(c.take_resume() && !c.take_resume());
        for e in [E::Started, nf(false), fin(false)] {
            c.handle(e);
        }
        assert!(!c.pending() && phase(&c) == Some(P::UpToDate));
        c.handle(E::ManualCheck);
        assert!(!c.pending());

        let mut c = SwitchCheck::default();
        assert_eq!(c.report(), None);
        for (ev, exp) in [
            (E::Started, None),
            (E::Switched(NIGHTLY), Some(P::Waiting)),
            (E::Found("1".into()), Some(P::Waiting)),
            (E::Started, Some(P::Checking)),
            (E::ManualCheck, Some(P::Checking)),
            (E::Found("0.3 Nightly 2".into()), Some(P::Found)),
            (fin(true), Some(P::Found)),
        ] {
            c.handle(ev);
            assert_eq!(phase(&c), exp);
        }
        let r = c.report().unwrap();
        let ver = r.version.as_deref();
        assert!(c.user_asked() && r.channel == NIGHTLY && ver == Some("0.3 Nightly 2"));
        c.handle(E::ManualCheck);
        assert_eq!(c.report(), None);

        assert!(!sw([fin(false)]).take_resume());
        for (ev, exp) in [
            (nf(true), Some(P::NewerThanLatest)),
            (fin(true), Some(P::Failed)),
            (fin(false), None),
        ] {
            let mut c = sw([E::Switched(STABLE), E::Started, ev]);
            assert!(!c.take_resume() && phase(&c) == exp);
        }

        let (mut s, mut r) = pair([E::Switched(NIGHTLY), fin(false)]);
        assert_eq!(
            step(&mut s, &mut r, true),
            (false, Some(SWITCH_RETRY_EVERY))
        );
        assert_eq!(step(&mut s, &mut r, true), (false, None));
        for i in 1..=3 {
            r.fired();
            let (go, retry) = step(&mut s, &mut r, i < 3);
            assert!(go == (i == 3) && retry.is_some() == (i < 3));
        }
        s.handle(E::Started);
        r.fired();
        assert_eq!(step(&mut s, &mut r, false), (false, None));

        let (mut s, mut r) = pair([E::Switched(NIGHTLY)]);
        assert!(step(&mut s, &mut r, true).1.is_some());
        s.handle(E::ManualCheck);
        s.handle(E::Switched(STABLE));
        assert_eq!(step(&mut s, &mut r, true), (false, None));
        r.fired();
        assert!(step(&mut s, &mut r, true).1.is_some());

        let (mut s, mut r) = pair([E::Switched(NIGHTLY)]);
        assert_eq!(r.next(s.step(true), true), None);

        let (mut s, mut r) = pair([E::Switched(STABLE)]);
        let mut scheduled = 0u32;
        for _ in 0..SWITCH_RETRY_LIMIT + 50 {
            scheduled += u32::from(step(&mut s, &mut r, true).1.is_some());
            r.fired();
        }
        assert!(scheduled == SWITCH_RETRY_LIMIT && r.gave_up() && s.waiting());
        assert_eq!(s.step(false), SwitchStep::Start);
    }

    #[test]
    fn pure_update_policy_helpers() {
        let (drop_a, inst_a) = (("142".into(), Act::Drop), ("142".into(), Act::Install));
        for (act, b, ok_ch, man, exp) in [
            (Some(&drop_a), "142", true, false, Ans::Skip),
            (Some(&inst_a), "142", true, false, Ans::Install),
            (Some(&drop_a), "143", true, false, Ans::Keep),
            (None, "142", true, false, Ans::Keep),
            (None, "142", true, true, Ans::Ask),
            (Some(&inst_a), "142", false, true, Ans::Skip),
        ] {
            assert_eq!(staged_answer(act, b, ok_ch, man), exp);
        }
        for (tag, ch, exp) in [
            (None, STABLE, true),
            (Some("nightly"), NIGHTLY, true),
            (Some("nightly"), STABLE, false),
        ] {
            assert_eq!(on_channel(tag, ch), exp);
        }
        let mut found = ready("0.2.51");
        found.downloaded = false;
        for (prev, next, exp) in [
            (None, Some(found.clone()), true),
            (Some("0.2.51"), Some(ready("0.2.51")), false),
            (Some("0.2.51"), Some(found), false),
            (Some("0.2.51"), Some(ready("0.2.52")), true),
            (Some("0.2.51"), None, false),
            (None, None, false),
        ] {
            assert_eq!(newly_shown(prev, next.as_ref()), exp);
        }
        for (raw, shown) in [
            ("0.2.49-nightly.1", "0.2.49 Nightly 1"),
            ("0.2.49", "0.2.49"),
            ("0.2.49-nightly.", "0.2.49-nightly."),
            ("0.2.49-nightly.x", "0.2.49-nightly.x"),
        ] {
            assert_eq!(display_version(raw), shown);
        }
        for (url, key, valid) in [
            ("https://ardia.dev/appcast.xml", "key", true),
            (" http://x/appcast.xml ", "key", true),
            ("https://ardia.dev/appcast.xml", " ", false),
            ("file:///appcast.xml", "key", false),
            ("", "key", false),
        ] {
            assert_eq!(feed_configured(url, key), valid);
        }
        assert!(allowed_channels(NIGHTLY) == ["nightly"] && allowed_channels(STABLE).is_empty());
        assert!(channel_named("nightly") == Some(NIGHTLY) && channel_name(STABLE) == "stable");
    }

    #[test]
    fn staged_reads_drops_channel_switches_and_cycle_recovery() {
        reset();
        let _g = CleanState;
        let fresh_142 = || {
            reset();
            stage("142", N1, Some("nightly"));
        };
        let ans = |s| answer_for_staged("142", s, Some("nightly"), false);
        let drop_ans = || ANSWERING.with(|s| *s.borrow_mut() = Some(("142".into(), Act::Drop)));

        fresh_142();
        read("142", NIGHTLY, ok("143"));
        assert!(pending_update().is_none() && staged_action_waiting() && ans(N1) == Ans::Skip);
        let fu = FOLLOW_UP.with(|f| f.replace(false));
        assert!(staged().is_none() && fu && !staged_action_waiting());
        stage("143", N2, Some("nightly"));
        read("143", NIGHTLY, ok("143"));
        assert_eq!(pending_update(), Some(ready(N2)));

        fresh_142();
        read("142", NIGHTLY, ok("143"));
        read("142", NIGHTLY, ok("143"));
        assert!(pending_update().is_none() && staged_action_waiting());
        on_staged("142", N1, Some("nightly"));
        assert!(pending_update().is_none() && READING.with(|r| r.borrow().is_none()));

        fresh_142();
        let first = begin_read("142", NIGHTLY).expect("first");
        assert_eq!(begin_read("142", NIGHTLY), None);
        READING.with(|s| *s.borrow_mut() = None);
        let second = begin_read("142", NIGHTLY).expect("second");
        staged_checked("142".into(), NIGHTLY, first, ok("143"));
        assert!(!staged_action_waiting());
        staged_checked("142".into(), NIGHTLY, second, ok("142"));
        assert!(pending_update().is_some());

        fresh_142();
        read("142", NIGHTLY, ok("143"));
        assert_eq!(ans("x"), Ans::Skip);
        stage("142", N1, Some("nightly"));
        read("142", NIGHTLY, ok("143"));
        assert!(!staged_action_waiting() && pending_update().is_some());

        fresh_142();
        CHANNEL.with(|s| s.set(STABLE));
        read("142", STABLE, ok("140"));
        assert!(pending_update().is_none() && staged_action_waiting());

        fresh_142();
        CHANNEL.with(|s| s.set(STABLE));
        read("142", NIGHTLY, ok("142"));
        assert_eq!(pending_update(), None);

        reset();
        stage("150", "0.2.52", None);
        read("150", NIGHTLY, Err(()));
        assert_eq!(pending_update().map(|p| p.version), Some("0.2.52".into()));
        read("999", NIGHTLY, ok("1000"));
        assert!(!staged_action_waiting());

        reset();
        let mut up = Updater::new(true, true);
        STAGED_ACTION.with(|s| *s.borrow_mut() = Some(("142".into(), Act::Drop)));
        drop_ans();
        stage("143", N2, Some("nightly"));
        set_pending(Some(ready(N2)));
        up.cycle_finished(false);
        assert_eq!(staged().map(|s| s.build), Some("143".into()));
        assert!(pending_update().is_some() && !staged_action_waiting() && up.force_next);

        fresh_142();
        let mut up = Updater::new(true, true);
        set_pending(Some(ready(N1)));
        INSTALLING.with(|s| *s.borrow_mut() = Some("142".into()));
        up.cycle_finished(true);
        assert!(staged().is_none() && pending_update().is_none());

        reset();
        let mut up = Updater::new(true, true);
        reject_staged_for_test("142");
        for i in 0..9 {
            drop_ans();
            up.cycle_finished(true);
            if i == 0 {
                assert!(rejected_update_outstanding() && staged_action_waiting());
            }
        }
        let gen0 = TICK_GENERATION.with(|g| g.get());
        assert!(DROP_FAILURES.with(|f| f.get()) >= 8);
        hurry_drop_for_quit();
        assert!(DROP_FAILURES.with(|f| f.get()) == 0 && TICK_GENERATION.with(|g| g.get()) > gen0);

        reset();
        let caches = tempfile::tempdir().unwrap();
        let copy = caches.path().join("abc/Ardia.app");
        std::fs::create_dir_all(copy.join("Contents")).unwrap();
        let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                     <key>CFBundleVersion</key><string>142</string></dict></plist>";
        std::fs::write(copy.join("Contents/Info.plist"), plist).unwrap();
        staged_copies::under_for_test(caches.path().to_path_buf());
        staged_skipped_by_user(Some("142".into()));
        wait_for_skip_probe_for_test();
        assert!(rejected_update_outstanding());
        std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
        recheck_skip_probe_for_test();
        assert!(!rejected_update_outstanding());
    }

    #[test]
    fn deferred_start_waits_for_its_turn_respects_stop_and_yields_to_eager_user_action() {
        reset();
        UPDATER.with(|slot| *slot.borrow_mut() = None);
        let first_gen = schedule_deferred_start(true, true).expect("deferred start scheduled");
        assert!(
            UPDATER.with(|slot| slot.borrow().is_none()),
            "scheduling deferred start does not eagerly initialize Sparkle on the first frame"
        );
        assert!(
            !deferred_start_if(first_gen, true, true, true),
            "quitting before the deferred timer cancels startup"
        );
        assert!(UPDATER.with(|slot| slot.borrow().is_none()));
        let second_gen = schedule_deferred_start(true, true).expect("rescheduled");
        assert!(
            !deferred_start_if(first_gen, true, true, false),
            "stale deferred-start generation is ignored"
        );
        assert!(UPDATER.with(|slot| slot.borrow().is_none()));
        assert!(deferred_start_if(second_gen, true, true, false));
        assert!(UPDATER.with(|slot| slot.borrow().is_some()));
        assert!(
            !deferred_start_if(second_gen, true, true, false),
            "already-started updater is never initialized twice"
        );
        assert_eq!(schedule_deferred_start(true, true), None);

        UPDATER.with(|slot| *slot.borrow_mut() = None);
        let eager_gen = schedule_deferred_start(true, true).expect("scheduled");
        let _state = with(true, true, |updater| updater.state());
        assert!(UPDATER.with(|slot| slot.borrow().is_some()));
        assert!(
            !deferred_start_if(eager_gen, true, true, false),
            "user opening Settings or clicking Check for Updates starts immediately and supersedes the timer"
        );
        UPDATER.with(|slot| *slot.borrow_mut() = None);
        reset();
    }

    #[test]
    fn a_nightly_version_belongs_to_the_nightly_channel() {
        for (version, channel) in [
            ("0.2.51-nightly.2", NIGHTLY),
            ("0.2.51", STABLE),
            ("0.2.51-nightly.", STABLE),
            ("0.2.51-nightly.x", STABLE),
            ("", STABLE),
        ] {
            assert_eq!(channel_of_version(version), channel, "{version}");
        }
    }

    #[test]
    fn a_saved_channel_wins_over_the_build_channel() {
        let unused = || -> UpdateChannel { panic!("a saved channel skips the build channel") };
        assert_eq!(chosen_channel(Some("stable"), unused), STABLE);
        assert_eq!(chosen_channel(Some("nightly"), unused), NIGHTLY);
        assert_eq!(chosen_channel(None, || NIGHTLY), NIGHTLY);
        assert_eq!(chosen_channel(Some("beta"), || NIGHTLY), NIGHTLY);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn an_installed_windows_build_sets_up_updates_and_lights_the_button_for_a_verified_download() {
        use crate::windows_updates::{Backend, Feed, Install, Offer, Ready, Session};
        let _clean = CleanState;
        let data = tempfile::tempdir().unwrap();
        let install = Install {
            folder: data.path().to_path_buf(),
            version: "0.2.51-nightly.3".to_owned(),
            build: 7300,
            cpu: crate::windows_updates::this_cpu(),
        };
        platform::attach_for_test(None, None);
        assert!(!Updater::new(false, false).state().configured);
        platform::attach_for_test(Some(data.path().to_path_buf()), Some(install.clone()));
        let updater = Updater::new(false, false);
        let state = updater.state();
        assert!(
            state.configured,
            "an installed Windows build has updates set up"
        );
        assert!(state.automatic_checks && state.automatic_downloads);
        assert!(state.can_check);
        updater.sparkle.as_ref().unwrap().set_automatic(false);
        assert!(!updater.state().automatic_checks);
        assert_eq!(
            Updater::new(false, false)
                .sparkle
                .map(|sparkle| sparkle.automatic_checks()),
            Some(false),
            "the automatic setting is saved"
        );

        let backend = Backend::new(
            install,
            Feed::release(None),
            data.path().join("Updates"),
            crate::net::shared_when_first_used().unwrap(),
        );
        let offer = Offer {
            version: "0.2.51-nightly.4".to_owned(),
            build: 7400,
            url: String::new(),
            sha256: [0; 32],
            bytes: 1,
        };
        CHANNEL.with(|current| current.set(NIGHTLY));
        let ready = Ready {
            offer: offer.clone(),
            path: data.path().join("Updates").join("Ardia-Setup-7400.exe"),
        };
        platform::deliver(&backend, NIGHTLY, Session::Found(offer), false);
        assert_eq!(
            pending_update(),
            Some(PendingUpdate {
                version: "0.2.51 Nightly 4".to_owned(),
                downloaded: false,
            })
        );
        platform::deliver(&backend, NIGHTLY, Session::Ready(ready.clone()), false);
        assert_eq!(
            pending_update(),
            Some(PendingUpdate {
                version: "0.2.51 Nightly 4".to_owned(),
                downloaded: true,
            })
        );
        platform::deliver(&backend, NIGHTLY, Session::UpToDate, false);
        assert_eq!(pending_update(), None);

        platform::deliver(&backend, NIGHTLY, Session::Ready(ready.clone()), false);
        CHANNEL.with(|current| current.set(STABLE));
        platform::deliver(
            &backend,
            STABLE,
            Session::Failed(crate::windows_updates::Failure::Status(503)),
            false,
        );
        assert_eq!(
            pending_update(),
            None,
            "a nightly offered before the switch to Stable is gone even when Stable's check fails"
        );
        platform::deliver(&backend, NIGHTLY, Session::Ready(ready), false);
        assert_eq!(
            pending_update(),
            None,
            "a nightly check that finishes after the switch to Stable offers nothing"
        );
        NOTED.with(|noted| noted.borrow_mut().clear());
        platform::attach_for_test(None, None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_failed_install_drops_only_its_own_build_and_keeps_a_newer_offer() {
        use crate::windows_updates::{Backend, Failure, Feed, Install, Offer, Ready, Session};
        let _clean = CleanState;
        let data = tempfile::tempdir().unwrap();
        let install = Install {
            folder: data.path().to_path_buf(),
            version: "0.2.51-nightly.3".to_owned(),
            build: 7300,
            cpu: crate::windows_updates::this_cpu(),
        };
        platform::attach_for_test(Some(data.path().to_path_buf()), Some(install.clone()));
        let backend = Backend::new(
            install,
            Feed::release(None),
            data.path().join("Updates"),
            crate::net::shared_when_first_used().unwrap(),
        );
        let newer = Ready {
            offer: Offer {
                version: "0.2.51-nightly.5".to_owned(),
                build: 7500,
                url: String::new(),
                sha256: [0; 32],
                bytes: 1,
            },
            path: data.path().join("Updates").join("Ardia-Setup-7500.exe"),
        };
        CHANNEL.with(|current| current.set(NIGHTLY));
        platform::deliver(&backend, NIGHTLY, Session::Ready(newer), false);
        platform::held_for_quit(&backend, NIGHTLY, 7400, Err(Failure::Checksum));
        assert_eq!(
            pending_update(),
            Some(PendingUpdate {
                version: "0.2.51 Nightly 5".to_owned(),
                downloaded: true,
            }),
            "a failed install of an older build keeps the newer offer another check made meanwhile"
        );
        platform::held_for_quit(&backend, NIGHTLY, 7500, Err(Failure::Checksum));
        assert_eq!(pending_update(), None);
        NOTED.with(|noted| noted.borrow_mut().clear());
        platform::attach_for_test(None, None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn an_installer_that_wouldnt_start_is_told_once_on_the_next_launch() {
        let data = tempfile::tempdir().unwrap();
        platform::attach_for_test(Some(data.path().to_path_buf()), None);
        remember_install_failure(7400);
        assert_eq!(
            platform::default_string(platform::INSTALL_FAILED_KEY).as_deref(),
            Some("7400")
        );
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("install-failed"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = crate::coordinator::AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig::default(),
        );
        app.set_waker(|| {});
        app.start();
        for _ in 0..12 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        let shown = |app: &crate::coordinator::AppCoordinator| {
            let state = app.store().snapshot();
            state
                .window_order
                .iter()
                .filter_map(|id| state.window(id.as_str()))
                .flat_map(|window| window.chrome.toasts.iter())
                .filter(|toast| toast.message == crate::windows_updates::install_failure_notice())
                .count()
        };
        platform::after_launch(&app);
        assert_eq!(shown(&app), 1);
        assert_eq!(platform::default_string(platform::INSTALL_FAILED_KEY), None);
        platform::after_launch(&app);
        assert_eq!(shown(&app), 1, "it is told once");
        platform::attach_for_test(None, None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_build_without_a_bundle_reports_the_ardia_version_and_its_channel() {
        let version = crate::cli::current_app_version();
        let state = Updater::new(true, false).state();
        assert!(!version.is_empty());
        assert_eq!(state.version, version);
        assert_eq!(state.display_version, display_version(&version));
        assert_eq!(state.channel, channel_of_version(&version));
        assert_eq!(Updater::build_channel(), channel_of_version(&version));
        assert!(!state.configured);
    }
}
