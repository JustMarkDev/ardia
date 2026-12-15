use std::cell::RefCell;
use std::time::Duration;

use ardia_ui::host::{PendingUpdate, UpdateChannel, UpdateStage, UpdaterState};

use crate::update_cadence::{
    self, Cadence, InstallStamp, LaunchCheck, Plan, Schedule, StagedVerdict,
};
#[cfg(test)]
use crate::updater_progress::{DownloadThrottle, ExtractThrottle, PROGRESS_MIN_BYTES};
pub use crate::updater_progress::{
    SWITCH_RETRY_EVERY, SWITCH_RETRY_LIMIT, SwitchCheck, SwitchEvent, SwitchRetry, SwitchStep,
};
#[cfg(test)]
use ardia_ui::host::SwitchPhase;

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

static RETRIES_STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn stop_retries() {
    RETRIES_STOPPED.store(true, std::sync::atomic::Ordering::Release);
    #[cfg(target_os = "macos")]
    crate::update_prewarm::stop();
}

pub fn retries_stopped() -> bool {
    RETRIES_STOPPED.load(std::sync::atomic::Ordering::Acquire)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallRequest {
    None,
    Pending(Option<u64>),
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
    static INSTALL_WHEN_READY: std::cell::Cell<InstallRequest> =
        const { std::cell::Cell::new(InstallRequest::None) };
}

pub fn install_when_ready() -> bool {
    INSTALL_WHEN_READY.with(|flag| flag.get() != InstallRequest::None)
}

pub fn set_install_when_ready(on: bool) {
    if on {
        set_install_when_ready_for(None);
    } else {
        clear_install_when_ready();
    }
}

pub fn set_install_when_ready_for(session: Option<u64>) {
    INSTALL_WHEN_READY.with(|flag| flag.set(InstallRequest::Pending(session)));
}

pub fn install_when_ready_for(session: Option<u64>) -> bool {
    INSTALL_WHEN_READY.with(|flag| flag.get() == InstallRequest::Pending(session))
}

pub fn transfer_install_when_ready(from: Option<u64>, to: Option<u64>) -> bool {
    INSTALL_WHEN_READY.with(|flag| {
        if flag.get() == InstallRequest::Pending(from) {
            flag.set(InstallRequest::Pending(to));
            true
        } else {
            false
        }
    })
}

pub fn clear_install_when_ready() {
    INSTALL_WHEN_READY.with(|flag| flag.set(InstallRequest::None));
}

pub fn clear_install_when_ready_for(session: Option<u64>) {
    INSTALL_WHEN_READY.with(|flag| {
        if flag.get() == InstallRequest::Pending(session) {
            flag.set(InstallRequest::None);
        }
    });
}

pub fn take_install_when_ready() -> bool {
    take_install_when_ready_for(None)
}

pub fn take_install_when_ready_for(session: Option<u64>) -> bool {
    INSTALL_WHEN_READY.with(|flag| {
        if flag.get() == InstallRequest::Pending(session) {
            flag.set(InstallRequest::None);
            true
        } else {
            false
        }
    })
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
        StagedVerdict::Fresh | StagedVerdict::Unknown => {
            set_pending(Some(PendingUpdate::ready(staged.shown)))
        }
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
    set_install_when_ready(false);
    STAGED_ACTION
        .with(|action| *action.borrow_mut() = Some((staged.build.clone(), StagedAction::Drop)));
    set_pending(None);
    answer_soon();
}

pub fn record_staged_ready(build: &str, shown: &str, channel: Option<&str>) {
    clear_skip_sent(Some(build));
    DROP_FAILURES.with(|failures| failures.set(0));
    if !build.is_empty() {
        STAGED.with(|slot| {
            *slot.borrow_mut() = Some(Staged {
                build: build.to_owned(),
                shown: shown.to_owned(),
                channel: channel.map(str::to_owned),
            })
        });
    }
    set_pending(Some(PendingUpdate::ready(shown)));
}

#[cfg(target_os = "macos")]
fn clear_staged_for_skip(build: String) {
    set_install_when_ready(false);
    STAGED.with(|staged| *staged.borrow_mut() = None);
    STAGED_ACTION.with(|action| *action.borrow_mut() = None);
    if !build.is_empty() {
        mark_skip_sent(build);
    }
    set_pending(None);
}

#[cfg(target_os = "macos")]
pub(crate) fn note_installing_build(build: String) {
    INSTALLING.with(|installing| *installing.borrow_mut() = Some(build));
}

pub fn staged_skipped_by_user(build: Option<String>) {
    log::info!("[updater] the update was skipped in the updater's window");
    #[cfg(target_os = "macos")]
    crate::update_prewarm::reject();
    set_install_when_ready(false);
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
        set_pending(Some(PendingUpdate::ready(display_version(&version))));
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

pub fn notify_updates() {
    ON_PENDING.with(|slot| {
        if let Some(listener) = slot.borrow().as_ref() {
            listener();
        }
    });
}

fn same_stage_kind(a: &UpdateStage, b: &UpdateStage) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

pub fn set_pending(next: Option<PendingUpdate>) {
    let before = PENDING.with(|pending| pending.replace(next.clone()));
    if before == next {
        return;
    }
    count_shown(next.as_ref());
    let log_change = match (&before, &next) {
        (Some(prev), Some(curr)) => {
            prev.version != curr.version || !same_stage_kind(&prev.stage, &curr.stage)
        }
        _ => true,
    };
    if log_change {
        match &next {
            Some(update) => log::info!(
                "[updater] update {} is {}",
                update.version,
                match update.stage {
                    UpdateStage::Available => "available",
                    UpdateStage::Downloading { .. } => "downloading",
                    UpdateStage::Extracting { .. } => "extracting",
                    UpdateStage::Ready => "ready to install",
                }
            ),
            None => log::info!("[updater] no update is waiting"),
        }
    }
    notify_updates();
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

    fn cycle_finished(&mut self, failed: bool, session: Option<u64>) {
        clear_install_when_ready_for(session);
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
            if !self.can_offer_restart() {
                if pending_update().is_some_and(|pending| pending.downloaded) {
                    set_pending(None);
                }
                self.switch.handle(SwitchEvent::RetireReady);
            }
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
        if self
            .sparkle
            .as_ref()
            .is_some_and(platform::Sparkle::retry_termination)
        {
            ardia_telemetry::counts::count("update_button_clicks");
            return;
        }
        let Some(pending) = pending_update() else {
            return;
        };
        ardia_telemetry::counts::count("update_button_clicks");
        if pending.in_progress() {
            let session = self
                .sparkle
                .as_ref()
                .and_then(platform::Sparkle::current_session);
            set_install_when_ready_for(session);
            log::info!("[updater] will install {} once ready", pending.version);
            notify_updates();
            return;
        }
        if self.sparkle.is_none() {
            return log::info!(
                "[updater] install of {} asked, with no updater here",
                pending.version
            );
        }
        if pending.downloaded {
            clear_install_when_ready();
        } else {
            let session = self
                .sparkle
                .as_ref()
                .and_then(platform::Sparkle::current_session);
            set_install_when_ready_for(session);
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
                    if sparkle.can_check() {
                        self.switch
                            .handle(SwitchEvent::ManualStarted(self.channel()));
                        notify_updates();
                    }
                    sparkle.check();
                }
            }
        }
    }

    pub(crate) fn feed_override() -> Option<String> {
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

    fn can_offer_restart(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            staged().is_some()
                || self
                    .sparkle
                    .as_ref()
                    .is_some_and(platform::Sparkle::has_ready_reply)
        }
        #[cfg(not(target_os = "macos"))]
        {
            pending_update().is_some_and(|pending| pending.downloaded)
        }
    }

    pub fn state(&self) -> UpdaterState {
        let version = platform::short_version().unwrap_or_default();
        let sparkle = self.sparkle.as_ref();
        let ready_held = sparkle.is_some_and(platform::Sparkle::has_ready_reply);
        let switch_check = self.switch.report().filter(|report| {
            report.phase != ardia_ui::host::SwitchPhase::Ready || self.can_offer_restart()
        });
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
            can_check: sparkle.is_none_or(|sparkle| sparkle.can_check() || ready_held),
            session_in_progress: sparkle
                .is_some_and(|sparkle| sparkle.session_in_progress() && !ready_held),
            last_check_ms: sparkle.and_then(platform::Sparkle::last_check_ms),
            display_version: display_version(&version),
            version,
            channel: self.channel(),
            switch_check,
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
        set_install_when_ready(false);
        CHANNEL.with(|current| current.set(channel));
        platform::channel_switched(channel);
        if let Some(sparkle) = &self.sparkle {
            sparkle.dismiss_ready_for_channel_switch(channel);
        }
        if let Some(staged) = staged() {
            set_pending(None);
            read_feed_for(staged);
        }
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        self.switch.handle(SwitchEvent::Switched(channel));
        notify_updates();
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
            self.switch.handle(SwitchEvent::Finished {
                failed: true,
                session: None,
            });
        }
    }

    fn settle_noted(&mut self) {
        for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            if let SwitchEvent::Finished { failed, session } = event {
                let stale = session.is_some_and(|id| {
                    self.sparkle
                        .as_ref()
                        .and_then(platform::Sparkle::current_session)
                        .is_some_and(|current| current != id)
                });
                if stale {
                    continue;
                }
                self.cycle_finished(failed, session);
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
        if !pending_update().is_some_and(|update| update.in_progress()) {
            set_install_when_ready(false);
        }
        self.switch.handle(SwitchEvent::ManualCheck);
        if pending {
            notify_updates();
            return;
        }
        if let Some(sparkle) = &self.sparkle {
            if sparkle.has_ready_reply() {
                if let Some(update) = pending_update() {
                    self.switch.handle(SwitchEvent::Ready {
                        channel: self.channel(),
                        version: Some(update.version),
                    });
                }
                notify_updates();
                return;
            }
            if sparkle.can_check() {
                self.switch
                    .handle(SwitchEvent::ManualStarted(self.channel()));
                notify_updates();
            }
            sparkle.check();
        }
    }
}

pub fn check_for_updates_from_menu(coordinator: &crate::coordinator::AppCoordinator) {
    let (scratch, background) = (
        coordinator.config().scratch,
        coordinator.config().background,
    );
    let configured = with(scratch, background, |updater| {
        let configured = updater.configured();
        updater.check_now();
        configured
    });
    if configured && !background {
        coordinator.effect(crate::coordinator::ShellEffect::OpenSettings(Some(
            ardia_ui::settings::SettingsDestination::pane(ardia_ui::settings::rows::Pane::General),
        )));
    }
}

pub fn allowed_channels(channel: UpdateChannel) -> &'static [&'static str] {
    match channel {
        UpdateChannel::Nightly => &["nightly"],
        UpdateChannel::Stable => &[],
    }
}

#[cfg(target_os = "macos")]
#[path = "updater_mac.rs"]
pub(crate) mod platform;

#[cfg(target_os = "macos")]
#[path = "updater_mac_driver.rs"]
pub(crate) mod driver;

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[path = "updater_desktop.rs"]
pub(crate) mod platform;

#[cfg(target_os = "linux")]
pub(crate) use crate::linux_update_kind::{present_notice, relaunch_into_update};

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
        pub fn current_session(&self) -> Option<u64> {
            None
        }
        pub fn last_check_ms(&self) -> Option<f64> {
            None
        }
        pub fn check(&self) {}
        pub fn check_in_background(&self) {}
        pub fn feed_url(&self) -> Option<String> {
            None
        }
        pub fn has_ready_reply(&self) -> bool {
            false
        }
        pub fn retry_termination(&self) -> bool {
            false
        }
        pub fn dismiss_ready_for_channel_switch(&self, _channel: super::UpdateChannel) {}
        pub fn install(&self) -> bool {
            false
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
        set_install_when_ready(false);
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
        PendingUpdate::ready(ver)
    }

    #[test]
    fn switch_check_state_machine_resumes_and_retries() {
        let fin = |failed| E::Finished {
            failed,
            session: None,
        };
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
        let found = PendingUpdate::available("0.2.51");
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
        up.cycle_finished(false, None);
        assert_eq!(staged().map(|s| s.build), Some("143".into()));
        assert!(pending_update().is_some() && !staged_action_waiting() && up.force_next);

        fresh_142();
        let mut up = Updater::new(true, true);
        set_pending(Some(ready(N1)));
        INSTALLING.with(|s| *s.borrow_mut() = Some("142".into()));
        up.cycle_finished(true, None);
        assert!(staged().is_none() && pending_update().is_none());

        reset();
        let mut up = Updater::new(true, true);
        reject_staged_for_test("142");
        for i in 0..9 {
            drop_ans();
            up.cycle_finished(true, None);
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
        let session = backend.current_session();
        platform::deliver(&backend, NIGHTLY, session, Session::Found(offer), false);
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::available("0.2.51 Nightly 4"))
        );
        platform::deliver(
            &backend,
            NIGHTLY,
            session,
            Session::Ready(ready.clone()),
            false,
        );
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::ready("0.2.51 Nightly 4"))
        );
        platform::deliver(&backend, NIGHTLY, session, Session::UpToDate, false);
        assert_eq!(pending_update(), None);

        platform::deliver(
            &backend,
            NIGHTLY,
            session,
            Session::Ready(ready.clone()),
            false,
        );
        CHANNEL.with(|current| current.set(STABLE));
        platform::deliver(
            &backend,
            STABLE,
            session,
            Session::Failed(crate::windows_updates::Failure::Status(503)),
            false,
        );
        assert_eq!(
            pending_update(),
            None,
            "a nightly offered before the switch to Stable is gone even when Stable's check fails"
        );
        platform::deliver(&backend, NIGHTLY, session, Session::Ready(ready), false);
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
        platform::deliver(
            &backend,
            NIGHTLY,
            backend.current_session(),
            Session::Ready(newer),
            false,
        );
        let mut check = SwitchCheck::default();
        for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            check.handle(event);
        }
        assert_eq!(phase(&check), Some(P::Ready));
        platform::held_for_quit(&backend, NIGHTLY, 7400, Err(Failure::Checksum));
        for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            check.handle(event);
        }
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::ready("0.2.51 Nightly 5")),
            "a failed install of an older build keeps the newer offer another check made meanwhile"
        );
        assert_eq!(phase(&check), Some(P::Ready));
        platform::held_for_quit(&backend, NIGHTLY, 7500, Err(Failure::Checksum));
        for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            check.handle(event);
        }
        assert_eq!(pending_update(), None);
        assert_eq!(phase(&check), None);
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

    #[test]
    fn download_and_extract_throttles_emit_smoothly_without_frame_spam() {
        let start = std::time::Instant::now();
        let mut dl = DownloadThrottle::default();
        assert_eq!(
            dl.set_expected(Some(10_000_000), start),
            (0, Some(10_000_000))
        );
        assert_eq!(dl.add_bytes(10_000, start + Duration::from_millis(5)), None);
        assert_eq!(
            dl.add_bytes(90_000, start + Duration::from_millis(10)),
            Some((100_000, Some(10_000_000)))
        );
        assert_eq!(
            dl.add_bytes(10_000, start + Duration::from_millis(20)),
            None
        );
        assert_eq!(
            dl.add_bytes(10_000, start + Duration::from_millis(120)),
            Some((120_000, Some(10_000_000)))
        );
        assert_eq!(
            dl.add_bytes(9_880_000, start + Duration::from_millis(125)),
            Some((10_000_000, Some(10_000_000)))
        );

        let mut unknown = DownloadThrottle::default();
        assert_eq!(unknown.add_bytes(1_024, start), Some((1_024, None)));
        assert_eq!(
            unknown.add_bytes(1_024, start + Duration::from_millis(10)),
            None
        );
        assert_eq!(
            unknown.add_bytes(PROGRESS_MIN_BYTES, start + Duration::from_millis(15)),
            Some((2_048 + PROGRESS_MIN_BYTES, None))
        );

        let mut ex = ExtractThrottle::default();
        assert_eq!(ex.record(f64::NAN, start), None);
        assert_eq!(ex.record(0.0, start), Some(0.0));
        assert_eq!(ex.record(0.002, start + Duration::from_millis(5)), None);
        assert_eq!(
            ex.record(0.02, start + Duration::from_millis(10)),
            Some(0.02)
        );
        assert_eq!(ex.record(1.4, start + Duration::from_millis(15)), Some(1.0));
    }

    #[test]
    fn manual_check_tracks_full_lifecycle_in_switch_check() {
        let mut check = SwitchCheck::default();
        check.handle(E::ManualStarted(STABLE));
        assert_eq!(phase(&check), Some(P::Checking));
        assert!(check.user_asked());
        check.handle(E::Found("0.2.53".into()));
        assert_eq!(phase(&check), Some(P::Found));
        check.handle(E::Downloading {
            channel: STABLE,
            version: Some("0.2.53".into()),
        });
        assert_eq!(phase(&check), Some(P::Downloading));
        check.handle(E::Installing {
            channel: STABLE,
            version: Some("0.2.53".into()),
        });
        assert_eq!(phase(&check), Some(P::Installing));
        check.handle(E::Ready {
            channel: STABLE,
            version: Some("0.2.53".into()),
        });
        assert_eq!(phase(&check), Some(P::Ready));
        assert_eq!(check.report().unwrap().version.as_deref(), Some("0.2.53"));

        let mut failed = SwitchCheck::default();
        failed.handle(E::ManualStarted(STABLE));
        failed.handle(E::Downloading {
            channel: STABLE,
            version: Some("0.2.53".into()),
        });
        failed.handle(E::Finished {
            failed: true,
            session: None,
        });
        assert_eq!(phase(&failed), Some(P::Failed));

        let mut up_to_date = SwitchCheck::default();
        up_to_date.handle(E::ManualStarted(NIGHTLY));
        up_to_date.handle(E::NotFound {
            newer_than_latest: false,
        });
        assert_eq!(phase(&up_to_date), Some(P::UpToDate));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quiet_driver_streams_progress_and_installs_ready_reply_without_sparkle_modal() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, NSObject};
        use objc2::{AnyThread, DefinedClass, msg_send};

        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());
        CHANNEL.with(|channel| channel.set(STABLE));

        let dummy_standard: Retained<AnyObject> =
            unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
        let driver = driver::QuietDriver::new(dummy_standard);

        let cancel = block2::RcBlock::new(|| {});
        unsafe {
            let _: () = msg_send![&*driver, showUserInitiatedUpdateCheckWithCancellation: &*cancel];
        }
        assert!(NOTED.with(|noted| noted.borrow().contains(&E::ManualStarted(STABLE))));

        *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());
        *driver.ivars().shown_build.borrow_mut() = Some("9999".into());
        unsafe {
            let _: () = msg_send![&*driver, showDownloadInitiatedWithCancellation: &*cancel];
            let _: () =
                msg_send![&*driver, showDownloadDidReceiveExpectedContentLength: 10_000_000u64];
            let _: () = msg_send![&*driver, showDownloadDidReceiveDataOfLength: 4_200_000u64];
        }
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::downloading(
                "0.2.53",
                4_200_000,
                Some(10_000_000)
            ))
        );

        unsafe {
            let _: () = msg_send![&*driver, showDownloadDidStartExtractingUpdate];
        }
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::extracting("0.2.53", None))
        );
        unsafe {
            let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.65f64];
        }
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::extracting("0.2.53", Some(0.65)))
        );

        let choice = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
        let chosen = choice.clone();
        let reply = block2::RcBlock::new(move |answer: isize| {
            chosen.store(answer, std::sync::atomic::Ordering::SeqCst);
        });
        unsafe {
            let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply];
        }
        assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));
        assert!(driver.ivars().ready_reply.borrow().is_some());
        assert_eq!(choice.load(std::sync::atomic::Ordering::SeqCst), -1);

        let ready = driver
            .ivars()
            .ready_reply
            .borrow_mut()
            .take()
            .expect("ready reply held");
        ready.reply.call(platform::CHOICE_INSTALL);
        assert_eq!(
            choice.load(std::sync::atomic::Ordering::SeqCst),
            platform::CHOICE_INSTALL
        );

        set_pending(Some(PendingUpdate::downloading("0.2.53", 50, Some(100))));
        unsafe {
            let _: () = msg_send![&*driver, dismissUpdateInstallation];
        }
        assert_eq!(pending_update(), None);
        NOTED.with(|noted| noted.borrow_mut().clear());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn clicking_update_while_downloading_arms_auto_install_on_ready() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, NSObject};
        use objc2::{AnyThread, DefinedClass, msg_send};

        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());
        CHANNEL.with(|channel| channel.set(STABLE));

        let dummy_standard: Retained<AnyObject> =
            unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
        let driver = driver::QuietDriver::new(dummy_standard);

        *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());
        set_pending(Some(PendingUpdate::downloading("0.2.53", 42, Some(100))));
        let mut updater = Updater::new(true, false);
        updater.install_now();
        assert!(install_when_ready());

        let choice = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
        let chosen = choice.clone();
        let reply = block2::RcBlock::new(move |answer: isize| {
            chosen.store(answer, std::sync::atomic::Ordering::SeqCst);
        });
        unsafe {
            let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply];
        }
        assert!(!install_when_ready());
        assert!(driver.ivars().ready_reply.borrow().is_none());
        assert_eq!(
            choice.load(std::sync::atomic::Ordering::SeqCst),
            platform::CHOICE_INSTALL
        );
        assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));

        set_install_when_ready(true);
        unsafe {
            let _: () = msg_send![&*driver, dismissUpdateInstallation];
        }
        assert!(!install_when_ready());
        NOTED.with(|noted| noted.borrow_mut().clear());
    }

    #[test]
    fn retire_ready_clears_only_ready_phase_and_stale_desktop_sessions_are_rejected() {
        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());
        CHANNEL.with(|channel| channel.set(STABLE));

        let mut check = SwitchCheck::default();
        check.handle(E::Ready {
            channel: STABLE,
            version: Some("0.2.53".into()),
        });
        assert_eq!(phase(&check), Some(P::Ready));
        check.handle(E::RetireReady);
        assert_eq!(phase(&check), None);

        check.handle(E::ManualStarted(STABLE));
        check.handle(E::Found("0.2.53".into()));
        check.handle(E::RetireReady);
        assert_eq!(phase(&check), Some(P::Found));

        crate::updater_progress::deliver_desktop_progress(
            Some(1),
            1,
            STABLE,
            "0.2.53".into(),
            500,
            1000,
        );
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::downloading("0.2.53", 500, Some(1000)))
        );

        set_pending(None);
        crate::updater_progress::deliver_desktop_progress(
            None,
            1,
            STABLE,
            "0.2.53".into(),
            750,
            1000,
        );
        assert_eq!(pending_update(), None);

        crate::updater_progress::deliver_desktop_progress(
            Some(2),
            1,
            STABLE,
            "0.2.53".into(),
            900,
            1000,
        );
        assert_eq!(pending_update(), None);

        crate::updater_progress::deliver_desktop_progress(
            Some(2),
            2,
            STABLE,
            "0.2.54".into(),
            200,
            1000,
        );
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::downloading("0.2.54", 200, Some(1000)))
        );

        let worker = crate::desktop_update_worker::UpdateWorker::<u32>::default();
        assert_eq!(worker.active_session(), None);
        let (tx1, rx1) = std::sync::mpsc::channel();
        let (done1_tx, done1_rx) = std::sync::mpsc::channel();
        let (finish1_tx, finish1_rx) = std::sync::mpsc::channel();
        let probe1 = worker.clone();
        let started1 = worker
            .begin(
                "updater-session-test-1",
                "failed",
                move || {
                    let id = probe1.active_session();
                    tx1.send(id).unwrap();
                    done1_rx.recv().unwrap();
                    1u32
                },
                |_, _| {},
                move |session, _| {
                    finish1_tx.send(session).unwrap();
                },
            )
            .expect("session 1 started");
        let session1 = rx1.recv().unwrap().expect("session 1 active");
        assert_eq!(started1, session1);
        done1_tx.send(()).unwrap();
        assert_eq!(finish1_rx.recv().unwrap(), session1);
        assert_eq!(worker.active_session(), None);
        assert_eq!(worker.current_session(), session1);
        let (tx2, rx2) = std::sync::mpsc::channel();
        let (done2_tx, done2_rx) = std::sync::mpsc::channel();
        let (finish2_tx, finish2_rx) = std::sync::mpsc::channel();
        let probe2 = worker.clone();
        let started2 = worker
            .begin(
                "updater-session-test-2",
                "failed",
                move || {
                    let id = probe2.active_session();
                    tx2.send(id).unwrap();
                    done2_rx.recv().unwrap();
                    2u32
                },
                |_, _| {},
                move |session, _| {
                    finish2_tx.send(session).unwrap();
                },
            )
            .expect("session 2 started");
        let session2 = rx2.recv().unwrap().expect("session 2 active");
        assert_eq!(started2, session2);
        assert_ne!(session1, session2);
        assert_eq!(worker.current_session(), session2);
        done2_tx.send(()).unwrap();
        assert_eq!(finish2_rx.recv().unwrap(), session2);
        NOTED.with(|noted| noted.borrow_mut().clear());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn obsolete_channel_ready_reply_and_progress_are_rejected_while_compatible_stays() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, NSObject};
        use objc2::{AnyThread, DefinedClass, msg_send};

        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());

        let dummy_standard: Retained<AnyObject> =
            unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
        let driver = driver::QuietDriver::new(dummy_standard);

        CHANNEL.with(|channel| channel.set(NIGHTLY));
        *driver.ivars().shown_build.borrow_mut() = Some("9001".into());
        *driver.ivars().shown_version.borrow_mut() = Some("0.2.53 Nightly 1".into());
        *driver.ivars().shown_channel.borrow_mut() = Some("nightly".into());
        unsafe {
            let _: () = msg_send![&*driver, showDownloadDidStartExtractingUpdate];
            let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.4f64];
        }
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::extracting("0.2.53 Nightly 1", Some(0.4)))
        );

        CHANNEL.with(|channel| channel.set(STABLE));
        driver.dismiss_for_channel_switch(STABLE);
        assert_eq!(pending_update(), None);
        unsafe {
            let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.8f64];
        }
        assert_eq!(pending_update(), None);

        let choice = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
        let chosen = choice.clone();
        let reply = block2::RcBlock::new(move |answer: isize| {
            chosen.store(answer, std::sync::atomic::Ordering::SeqCst);
        });
        set_install_when_ready(true);
        unsafe {
            let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply];
        }
        assert_eq!(
            choice.load(std::sync::atomic::Ordering::SeqCst),
            platform::CHOICE_SKIP
        );
        assert!(!install_when_ready());
        assert!(driver.ivars().ready_reply.borrow().is_none());
        assert_eq!(pending_update(), None);

        driver.ivars().superseded.set(false);
        let choice_idle = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
        let chosen_idle = choice_idle.clone();
        let reply_idle = block2::RcBlock::new(move |answer: isize| {
            chosen_idle.store(answer, std::sync::atomic::Ordering::SeqCst);
        });
        unsafe {
            let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply_idle];
        }
        assert_eq!(
            choice_idle.load(std::sync::atomic::Ordering::SeqCst),
            platform::CHOICE_SKIP
        );
        assert!(driver.ivars().ready_reply.borrow().is_none());
        assert_eq!(pending_update(), None);

        unsafe {
            let _: () = msg_send![&*driver, dismissUpdateInstallation];
        }
        CHANNEL.with(|channel| channel.set(STABLE));
        *driver.ivars().shown_build.borrow_mut() = Some("9002".into());
        *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());
        *driver.ivars().shown_channel.borrow_mut() = None;
        unsafe {
            let _: () = msg_send![&*driver, showDownloadDidStartExtractingUpdate];
            let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.3f64];
        }
        CHANNEL.with(|channel| channel.set(NIGHTLY));
        driver.dismiss_for_channel_switch(NIGHTLY);
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::extracting("0.2.53", Some(0.3)))
        );
        unsafe {
            let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.7f64];
        }
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::extracting("0.2.53", Some(0.7)))
        );
        let choice2 = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
        let chosen2 = choice2.clone();
        let reply2 = block2::RcBlock::new(move |answer: isize| {
            chosen2.store(answer, std::sync::atomic::Ordering::SeqCst);
        });
        unsafe {
            let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply2];
        }
        assert!(driver.ivars().ready_reply.borrow().is_some());
        assert_eq!(choice2.load(std::sync::atomic::Ordering::SeqCst), -1);
        assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));
        NOTED.with(|noted| noted.borrow_mut().clear());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn termination_retry_is_retained_and_failed_install_clears_orphan_ready() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, Bool, NSObject};
        use objc2::{AnyThread, DefinedClass, msg_send};

        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());
        CHANNEL.with(|channel| channel.set(STABLE));

        let dummy_standard: Retained<AnyObject> =
            unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
        let driver = driver::QuietDriver::new(dummy_standard);
        *driver.ivars().shown_build.borrow_mut() = Some("9100".into());
        *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());

        let retried = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = retried.clone();
        let retry = block2::RcBlock::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        unsafe {
            let _: () = msg_send![
                &*driver,
                showInstallingUpdateWithApplicationTerminated: Bool::NO,
                retryTerminatingApplication: &*retry
            ];
        }
        assert!(driver.has_ready_or_retry());
        assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));
        assert!(driver.retry_termination());
        assert_eq!(retried.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(!driver.has_ready_or_retry());
        assert!(!driver.retry_termination());

        unsafe {
            let _: () = msg_send![
                &*driver,
                showInstallingUpdateWithApplicationTerminated: Bool::NO,
                retryTerminatingApplication: &*retry
            ];
            let _: () = msg_send![
                &*driver,
                showInstallingUpdateWithApplicationTerminated: Bool::YES,
                retryTerminatingApplication: &*retry
            ];
        }
        assert!(!driver.has_ready_or_retry());

        let mut up = Updater::new(true, true);
        set_pending(Some(PendingUpdate::ready("0.2.53")));
        up.switch.handle(E::Ready {
            channel: STABLE,
            version: Some("0.2.53".into()),
        });
        assert!(up.state().switch_check.is_none());
        INSTALLING.with(|slot| *slot.borrow_mut() = Some("9100".into()));
        up.cycle_finished(true, None);
        assert_eq!(pending_update(), None);
        assert_eq!(phase(&up.switch), None);

        stage("9200", "0.2.54", None);
        set_pending(Some(PendingUpdate::ready("0.2.54")));
        up.switch.handle(E::Ready {
            channel: STABLE,
            version: Some("0.2.54".into()),
        });
        assert_eq!(up.state().switch_check.map(|r| r.phase), Some(P::Ready));
        INSTALLING.with(|slot| *slot.borrow_mut() = Some("9100".into()));
        up.cycle_finished(true, None);
        assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.54")));
        assert_eq!(phase(&up.switch), Some(P::Ready));
        NOTED.with(|noted| noted.borrow_mut().clear());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cancelling_pending_install_answers_sparkle_reply_once_with_skip() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, NSObject};
        use objc2::{AnyThread, DefinedClass, msg_send};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());

        let dummy_standard: Retained<AnyObject> =
            unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
        let driver = driver::QuietDriver::new(dummy_standard);

        let make_reply = || {
            let choice = Arc::new(AtomicIsize::new(-1));
            let calls = Arc::new(AtomicUsize::new(0));
            let c = choice.clone();
            let n = calls.clone();
            let block = block2::RcBlock::new(move |answer: isize| {
                c.store(answer, Ordering::SeqCst);
                n.fetch_add(1, Ordering::SeqCst);
            });
            (choice, calls, block)
        };

        CHANNEL.with(|channel| channel.set(NIGHTLY));
        *driver.ivars().shown_build.borrow_mut() = Some("9501".into());
        *driver.ivars().shown_version.borrow_mut() = Some("0.2.54 Nightly 1".into());
        *driver.ivars().shown_channel.borrow_mut() = Some("nightly".into());
        set_pending(Some(PendingUpdate::ready("0.2.54 Nightly 1")));

        let (choice1, calls1, block1) = make_reply();
        let reply1 = driver::SendChoiceReply(block1);
        driver
            .ivars()
            .pending_install
            .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
                reply1.answer_install(outcome);
            })));
        CHANNEL.with(|channel| channel.set(STABLE));
        driver.dismiss_for_channel_switch(STABLE);
        assert_eq!(choice1.load(Ordering::SeqCst), platform::CHOICE_SKIP);
        assert_eq!(calls1.load(Ordering::SeqCst), 1);
        assert_eq!(pending_update(), None);

        let (choice2, calls2, block2) = make_reply();
        let reply2 = driver::SendChoiceReply(block2);
        driver
            .ivars()
            .pending_install
            .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
                reply2.answer_install(outcome);
            })));
        let (ready_choice, ready_calls, ready_block) = make_reply();
        *driver.ivars().ready_reply.borrow_mut() = Some(driver::ReadyReply {
            build: "9502".into(),
            channel: Some("nightly".into()),
            reply: driver::SendChoiceReply(ready_block),
        });
        driver.dismiss_for_channel_switch(STABLE);
        assert_eq!(choice2.load(Ordering::SeqCst), platform::CHOICE_SKIP);
        assert_eq!(calls2.load(Ordering::SeqCst), 1);
        assert_eq!(ready_choice.load(Ordering::SeqCst), platform::CHOICE_SKIP);
        assert_eq!(ready_calls.load(Ordering::SeqCst), 1);

        let (choice3, calls3, block3) = make_reply();
        let reply3 = driver::SendChoiceReply(block3);
        driver
            .ivars()
            .pending_install
            .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
                reply3.answer_install(outcome);
            })));
        let (incoming_choice, incoming_calls, incoming_block) = make_reply();
        unsafe {
            let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*incoming_block];
        }
        assert_eq!(choice3.load(Ordering::SeqCst), platform::CHOICE_SKIP);
        assert_eq!(calls3.load(Ordering::SeqCst), 1);
        assert_eq!(
            incoming_choice.load(Ordering::SeqCst),
            platform::CHOICE_SKIP
        );
        assert_eq!(incoming_calls.load(Ordering::SeqCst), 1);

        let (dismissed_choice, dismissed_calls, dismissed_block) = make_reply();
        let dismissed_reply = driver::SendChoiceReply(dismissed_block);
        driver
            .ivars()
            .pending_install
            .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
                dismissed_reply.answer_install(outcome);
            })));
        unsafe {
            let _: () = msg_send![&*driver, dismissUpdateInstallation];
        }
        assert_eq!(dismissed_choice.load(Ordering::SeqCst), -1);
        assert_eq!(dismissed_calls.load(Ordering::SeqCst), 0);
        NOTED.with(|noted| noted.borrow_mut().clear());
    }

    #[test]
    fn stale_session_completion_preserves_newer_sessions_install_request() {
        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());
        CHANNEL.with(|channel| channel.set(STABLE));

        set_install_when_ready_for(Some(2));
        clear_install_when_ready_for(Some(1));
        assert!(install_when_ready());
        clear_install_when_ready_for(None);
        assert!(install_when_ready());
        assert!(!take_install_when_ready_for(Some(1)));
        assert!(install_when_ready());

        let mut up = Updater::new(true, true);
        note_later(E::Finished {
            failed: false,
            session: Some(1),
        });
        note_later(E::Finished {
            failed: true,
            session: Some(1),
        });
        up.settle_noted();
        assert!(install_when_ready());

        assert!(take_install_when_ready_for(Some(2)));
        assert!(!install_when_ready());

        set_install_when_ready_for(Some(2));
        note_later(E::Finished {
            failed: false,
            session: Some(2),
        });
        up.settle_noted();
        assert!(!install_when_ready());
        NOTED.with(|noted| noted.borrow_mut().clear());
    }

    #[test]
    fn transfer_install_when_ready_moves_only_matching_session_request() {
        reset();
        let _clean = CleanState;

        assert!(!transfer_install_when_ready(Some(1), Some(2)));
        assert!(!install_when_ready());

        set_install_when_ready_for(Some(1));
        assert!(install_when_ready_for(Some(1)));
        assert!(!install_when_ready_for(Some(2)));
        assert!(!transfer_install_when_ready(Some(9), Some(2)));
        assert!(install_when_ready_for(Some(1)));

        assert!(transfer_install_when_ready(Some(1), Some(2)));
        assert!(!install_when_ready_for(Some(1)));
        assert!(install_when_ready_for(Some(2)));
        assert!(!take_install_when_ready_for(Some(1)));
        assert!(take_install_when_ready_for(Some(2)));
        assert!(!install_when_ready());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn incompatible_channel_switch_clears_termination_retry_and_blocks_focus_republish() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, Bool, NSObject};
        use objc2::{AnyThread, DefinedClass, msg_send};

        reset();
        let _clean = CleanState;
        NOTED.with(|noted| noted.borrow_mut().clear());
        CHANNEL.with(|channel| channel.set(NIGHTLY));

        let dummy_standard: Retained<AnyObject> =
            unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
        let driver = driver::QuietDriver::new(dummy_standard);
        *driver.ivars().shown_build.borrow_mut() = Some("9601".into());
        *driver.ivars().shown_version.borrow_mut() = Some("0.2.55 Nightly 1".into());
        *driver.ivars().shown_channel.borrow_mut() = Some("nightly".into());

        let retried = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = retried.clone();
        let retry = block2::RcBlock::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        unsafe {
            let _: () = msg_send![
                &*driver,
                showInstallingUpdateWithApplicationTerminated: Bool::NO,
                retryTerminatingApplication: &*retry
            ];
        }
        assert!(driver.has_ready_or_retry());
        assert_eq!(
            pending_update(),
            Some(PendingUpdate::ready("0.2.55 Nightly 1"))
        );

        CHANNEL.with(|channel| channel.set(STABLE));
        driver.dismiss_for_channel_switch(STABLE);
        assert!(!driver.has_ready_or_retry());
        assert_eq!(pending_update(), None);

        unsafe {
            let _: () = msg_send![&*driver, showUpdateInFocus];
        }
        assert_eq!(pending_update(), None);
        assert!(!driver.has_ready_or_retry());
        assert!(!driver.retry_termination());
        assert_eq!(retried.load(std::sync::atomic::Ordering::SeqCst), 0);

        *driver.ivars().shown_channel.borrow_mut() = None;
        *driver.ivars().shown_version.borrow_mut() = Some("0.2.55".into());
        driver.ivars().superseded.set(false);
        unsafe {
            let _: () = msg_send![
                &*driver,
                showInstallingUpdateWithApplicationTerminated: Bool::NO,
                retryTerminatingApplication: &*retry
            ];
        }
        CHANNEL.with(|channel| channel.set(NIGHTLY));
        driver.dismiss_for_channel_switch(NIGHTLY);
        assert!(driver.has_ready_or_retry());
        assert!(driver.retry_termination());
        assert_eq!(retried.load(std::sync::atomic::Ordering::SeqCst), 1);
        NOTED.with(|noted| noted.borrow_mut().clear());
    }
}
