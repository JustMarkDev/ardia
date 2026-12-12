use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use sha2::{Digest, Sha256};

pub const WRITTEN_KEY: &str = "ACAppIconWritten";
pub const CUSTOM_ICON_FILE: &str = "Icon\r";
pub const WRITTEN_LIMIT: usize = 32;

const ICON_RESOURCE_TYPES: [[u8; 4]; 11] = [
    *b"icns", *b"ICN#", *b"icl8", *b"icl4", *b"il32", *b"ics#", *b"ics8", *b"ics4", *b"is32",
    *b"it32", *b"ih32",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconProbe {
    None,
    Valid(String),
    Damaged,
    Foreign,
    Unreadable,
    BareFlag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disk {
    None,
    Ours(String),
    Foreign,
    Damaged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Keep,
    Write,
    Clear,
}

pub fn step(shown: &str, disk: &Disk, chosen: bool) -> Step {
    match (shown, disk) {
        ("default", Disk::Ours(_) | Disk::Damaged) => Step::Clear,
        ("default", _) => Step::Keep,
        (_, Disk::Ours(id)) if id == shown => Step::Keep,
        (_, Disk::Ours(_) | Disk::None | Disk::Damaged) => Step::Write,
        (_, Disk::Foreign) if chosen => Step::Write,
        (_, Disk::Foreign) => Step::Keep,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Refresh {
    #[default]
    Unknown,
    Pending,
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    Registered,
    Refused,
    Skipped,
}

pub fn refresh_after(registration: Registration) -> Refresh {
    match registration {
        Registration::Registered => Refresh::Current,
        Registration::Refused | Registration::Skipped => Refresh::Pending,
    }
}

pub fn reregisters(
    step: Step,
    changed: bool,
    writable: bool,
    disk: &Disk,
    shown: &str,
    refresh: Refresh,
) -> bool {
    match (step, refresh) {
        (Step::Write | Step::Clear, _) if changed => true,
        (_, Refresh::Pending) => writable,
        (Step::Keep, Refresh::Unknown) => writable && matches!(disk, Disk::Ours(id) if id == shown),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleIdentity {
    device: u64,
    inode: u64,
}

#[cfg(unix)]
pub fn bundle_identity(path: &Path) -> Option<BundleIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.file_type().is_dir().then(|| BundleIdentity {
        device: meta.dev(),
        inode: meta.ino(),
    })
}

#[cfg(not(unix))]
pub fn bundle_identity(_path: &Path) -> Option<BundleIdentity> {
    None
}

pub fn still_names(path: &Path, expected: Option<BundleIdentity>) -> bool {
    expected.is_some() && bundle_identity(path) == expected
}

pub fn bundle_changes_allowed(scratch: bool) -> bool {
    !scratch
}

pub fn state(shown: &str, disk: &Disk) -> &'static str {
    match (shown, disk) {
        ("default", Disk::Ours(_) | Disk::Damaged) => "missing",
        (_, Disk::Foreign) => "other",
        ("default", _) => "default",
        (_, Disk::Ours(id)) if id == shown => "picked",
        _ => "missing",
    }
}

pub const ENGINE_HELPERS: &str =
    "Contents/Frameworks/Chromium Framework.framework/Versions/Current/Helpers";

pub fn alert_helpers(app: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(app.join(ENGINE_HELPERS)) else {
        return Vec::new();
    };
    let mut helpers: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with("Alerts).app"))
                && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        })
        .collect();
    helpers.sort();
    helpers
}

pub fn helper_written_key(helper: &Path) -> String {
    let name = helper
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("helper");
    let slug: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("{WRITTEN_KEY}.{slug}")
}

pub fn refresh_pending_key(written_key: &str) -> String {
    format!("{written_key}.RefreshPending")
}

pub fn custom_icon_path(bundle: &Path) -> PathBuf {
    bundle.join(CUSTOM_ICON_FILE)
}

pub fn has_custom_icon(bundle: &Path) -> bool {
    std::fs::symlink_metadata(custom_icon_path(bundle)).is_ok()
}

pub fn has_regular_custom_icon(bundle: &Path) -> bool {
    std::fs::symlink_metadata(custom_icon_path(bundle)).is_ok_and(|meta| meta.file_type().is_file())
}

pub const FINDER_INFO: &str = "com.apple.FinderInfo";
const HAS_CUSTOM_ICON_BYTE: usize = 8;
const HAS_CUSTOM_ICON_BIT: u8 = 0x04;

pub fn finder_info_has_custom_icon(finder_info: &[u8]) -> bool {
    finder_info
        .get(HAS_CUSTOM_ICON_BYTE)
        .is_some_and(|flags| flags & HAS_CUSTOM_ICON_BIT != 0)
}

#[cfg(target_os = "macos")]
pub fn has_custom_icon_flag(bundle: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(path), Ok(name)) = (
        std::ffi::CString::new(bundle.as_os_str().as_bytes()),
        std::ffi::CString::new(FINDER_INFO),
    ) else {
        return false;
    };
    let mut info = [0u8; 32];
    let read = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_mut_ptr().cast(),
            info.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    read > 0 && finder_info_has_custom_icon(&info[..read as usize])
}

#[cfg(not(target_os = "macos"))]
pub fn has_custom_icon_flag(_bundle: &Path) -> bool {
    false
}

#[cfg(target_os = "macos")]
pub fn clear_bare_custom_icon_flag(bundle: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(path), Ok(name)) = (
        std::ffi::CString::new(bundle.as_os_str().as_bytes()),
        std::ffi::CString::new(FINDER_INFO),
    ) else {
        return false;
    };
    let mut info = [0u8; 32];
    let read = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_mut_ptr().cast(),
            info.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    if read < 0 {
        let absent = std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOATTR);
        return absent && !has_custom_icon(bundle);
    }
    if !finder_info_has_custom_icon(&info[..read as usize]) {
        return !has_custom_icon(bundle);
    }
    if has_custom_icon(bundle) {
        return false;
    }
    info[HAS_CUSTOM_ICON_BYTE] &= !HAS_CUSTOM_ICON_BIT;
    unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_ptr().cast(),
            read as usize,
            0,
            libc::XATTR_REPLACE | libc::XATTR_NOFOLLOW,
        ) == 0
    }
}

#[cfg(all(test, target_os = "macos"))]
pub fn set_custom_icon_flag(bundle: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(bundle.as_os_str().as_bytes()).unwrap();
    let name = std::ffi::CString::new(FINDER_INFO).unwrap();
    let mut info = [0u8; 32];
    info[HAS_CUSTOM_ICON_BYTE] = HAS_CUSTOM_ICON_BIT;
    let set = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            info.as_ptr().cast(),
            info.len(),
            0,
            0,
        )
    };
    assert_eq!(set, 0);
}

pub fn probe_icon(bundle: &Path, decodes: impl Fn(&[u8]) -> bool) -> IconProbe {
    let file = custom_icon_path(bundle);
    let meta = match std::fs::symlink_metadata(&file) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return if has_custom_icon_flag(bundle) {
                IconProbe::BareFlag
            } else {
                IconProbe::None
            };
        }
        Err(_) => return IconProbe::Unreadable,
    };
    if !meta.file_type().is_file() {
        return IconProbe::Foreign;
    }
    let mut fork = file.into_os_string();
    fork.push("/..namedfork/rsrc");
    let bytes = match std::fs::read(fork) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return IconProbe::Damaged,
        Err(_) => return IconProbe::Unreadable,
    };
    let holds_icon = bytes.windows(4).enumerate().any(|(at, tag)| {
        ICON_RESOURCE_TYPES.iter().any(|known| known == tag)
            && (tag != b"icns" || decodes(&bytes[at..]))
    });
    if !holds_icon {
        return IconProbe::Damaged;
    }
    let digest = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    IconProbe::Valid(digest)
}

pub fn disk_of_probe(probe: &IconProbe, written: &[(String, String)]) -> Disk {
    match probe {
        IconProbe::None => Disk::None,
        IconProbe::Damaged | IconProbe::BareFlag => Disk::Damaged,
        IconProbe::Foreign | IconProbe::Unreadable => Disk::Foreign,
        IconProbe::Valid(current) => disk_of(Some(current.as_str()), written),
    }
}

pub fn disk_of(fingerprint: Option<&str>, written: &[(String, String)]) -> Disk {
    let Some(current) = fingerprint else {
        return Disk::None;
    };
    match written.iter().rev().find(|(fp, _)| fp == current) {
        Some((_, id)) => Disk::Ours(id.clone()),
        None => Disk::Foreign,
    }
}

pub fn remembered(
    written: &[(String, String)],
    fingerprint: &str,
    id: &str,
) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = written
        .iter()
        .filter(|(fp, _)| fp != fingerprint)
        .cloned()
        .collect();
    kept.push((fingerprint.to_owned(), id.to_owned()));
    let extra = kept.len().saturating_sub(WRITTEN_LIMIT);
    kept.drain(..extra);
    kept
}

pub const UNREADABLE_ICON: &str = "unreadable";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub id: String,
    pub replaces: Option<String>,
}

pub fn pick_key(bundle: &Path) -> String {
    format!("ACAppIconChosen:{}", bundle.display())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconIdentity {
    Absent,
    Known(String),
    Unknown,
}

#[cfg(unix)]
pub fn icon_identity(bundle: &Path) -> IconIdentity {
    use std::os::unix::fs::MetadataExt;
    let file = custom_icon_path(bundle);
    let meta = match std::fs::symlink_metadata(&file) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return IconIdentity::Absent,
        Err(_) => return IconIdentity::Unknown,
    };
    if !meta.file_type().is_file() {
        return IconIdentity::Unknown;
    }
    let mut fork = file.into_os_string();
    fork.push("/..namedfork/rsrc");
    let fork_len = match std::fs::metadata(fork) {
        Ok(fork) => fork.len(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(_) => return IconIdentity::Unknown,
    };
    IconIdentity::Known(format!(
        "{}:{}:{}.{}:{}.{}:{}",
        meta.dev(),
        meta.ino(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
        fork_len
    ))
}

#[cfg(not(unix))]
pub fn icon_identity(_bundle: &Path) -> IconIdentity {
    IconIdentity::Unknown
}

pub fn replaces_of(identity: IconIdentity) -> Option<String> {
    match identity {
        IconIdentity::Absent => None,
        IconIdentity::Known(identity) => Some(identity),
        IconIdentity::Unknown => Some(UNREADABLE_ICON.to_owned()),
    }
}

pub fn foreign_seen(probe: &IconProbe, disk: &Disk, identity: IconIdentity) -> Option<String> {
    (*disk == Disk::Foreign).then(|| match (probe, identity) {
        (IconProbe::Unreadable, _) => UNREADABLE_ICON.to_owned(),
        (_, IconIdentity::Known(identity)) => identity,
        (_, IconIdentity::Absent | IconIdentity::Unknown) => UNREADABLE_ICON.to_owned(),
    })
}

pub fn pick_landed(step: Step, ok: bool, shown: &str, seen: Option<&str>) -> bool {
    match seen {
        _ if !ok => false,
        None => true,
        Some(UNREADABLE_ICON) => false,
        Some(_) => step != Step::Keep || shown == "default",
    }
}

fn identified(seen: Option<&str>) -> Option<&str> {
    seen.filter(|seen| *seen != UNREADABLE_ICON)
}

pub fn pick_allows(pick: &Pick, shown: &str, seen: Option<&str>) -> bool {
    pick.id == shown && identified(seen).is_some_and(|seen| pick.replaces.as_deref() == Some(seen))
}

pub fn pick_outlived(pick: &Pick, seen: Option<&str>) -> bool {
    identified(seen).is_some_and(|seen| pick.replaces.as_deref() != Some(seen))
}

pub fn pick_after(
    pick: Option<Pick>,
    shown: &str,
    seen: Option<&str>,
    landed: bool,
) -> Option<Pick> {
    pick.filter(|pick| !pick_outlived(pick, seen) && !(pick.id == shown && landed))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub probe: IconProbe,
    pub identity: IconIdentity,
}

pub struct Turn<'a> {
    _held: MutexGuard<'a, ()>,
}

impl<'a> Turn<'a> {
    pub fn of(lock: &'a Mutex<()>) -> Self {
        Turn {
            _held: lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        }
    }
}

pub trait IconDisk: Send + Sync {
    fn written(&self) -> Vec<(String, String)>;
    fn remember(&self, written: Vec<(String, String)>);
    fn probe(&self) -> IconProbe;
    fn writable(&self) -> bool;
    fn identity(&self) -> IconIdentity;
    fn exclusive(&self) -> Turn<'_>;
    fn set_icon(&self, turn: &Turn<'_>, id: Option<&str>, planned: &Planned) -> bool;
    fn reregister(&self) -> Registration {
        Registration::Registered
    }
    fn refresh_pending(&self) -> bool {
        false
    }
    fn set_refresh_pending(&self, _pending: bool) {}
    fn pick(&self) -> Option<Pick> {
        None
    }
    fn set_pick(&self, _pick: Option<&Pick>) {}
}

pub struct BundleIconWriter {
    disk: Arc<dyn IconDisk>,
    latest: Mutex<u64>,
    work: Mutex<()>,
    refresh: Mutex<Refresh>,
    pick: Mutex<Option<Pick>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Synced {
    pub step: Step,
    pub ok: bool,
}

impl BundleIconWriter {
    pub fn new(disk: Arc<dyn IconDisk>) -> Arc<Self> {
        let pick = disk.pick();
        Arc::new(BundleIconWriter {
            disk,
            latest: Mutex::new(0),
            work: Mutex::new(()),
            refresh: Mutex::new(Refresh::Unknown),
            pick: Mutex::new(pick),
        })
    }

    pub fn waiting_pick(&self) -> Option<Pick> {
        self.pick.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn disk_now(&self) -> Disk {
        disk_of_probe(&self.disk.probe(), &self.disk.written())
    }

    pub fn state_now(&self, shown: &str) -> &'static str {
        let _turn = self.work.lock().unwrap_or_else(|p| p.into_inner());
        state(shown, &self.disk_now())
    }

    fn ticket(&self, picked: Option<&str>) -> u64 {
        if let Some(id) = picked {
            let pick = Pick {
                id: id.to_owned(),
                replaces: replaces_of(self.disk.identity()),
            };
            let mut waiting = self.pick.lock().unwrap_or_else(|p| p.into_inner());
            self.disk.set_pick(Some(&pick));
            *waiting = Some(pick);
            return self.next_ticket();
        }
        let _waiting = self.pick.lock().unwrap_or_else(|p| p.into_inner());
        self.next_ticket()
    }

    fn next_ticket(&self) -> u64 {
        let mut latest = self.latest.lock().unwrap_or_else(|p| p.into_inner());
        *latest += 1;
        *latest
    }

    fn claim(&self, ticket: u64) -> bool {
        *self.latest.lock().unwrap_or_else(|p| p.into_inner()) == ticket
    }

    pub fn sync_now(&self, ticket: u64, shown: &str) -> Option<Synced> {
        let _turn = self.work.lock().unwrap_or_else(|p| p.into_inner());
        if !self.claim(ticket) {
            return None;
        }
        let exclusive = self.disk.exclusive();
        if !self.claim(ticket) {
            return None;
        }
        let probe = self.disk.probe();
        let disk = disk_of_probe(&probe, &self.disk.written());
        let planned = Planned {
            probe,
            identity: self.disk.identity(),
        };
        let probe = &planned.probe;
        let seen = foreign_seen(probe, &disk, planned.identity.clone());
        let pick = self.waiting_pick();
        let chosen = pick
            .as_ref()
            .is_some_and(|pick| pick_allows(pick, shown, seen.as_deref()));
        let step = step(shown, &disk, chosen);
        let can_write = step == Step::Keep || self.disk.writable();
        let ok = match step {
            Step::Keep => true,
            Step::Write => {
                let ok = can_write && self.disk.set_icon(&exclusive, Some(shown), &planned);
                if ok && let IconProbe::Valid(written) = self.disk.probe() {
                    self.disk
                        .remember(remembered(&self.disk.written(), &written, shown));
                }
                ok
            }
            Step::Clear => can_write && self.disk.set_icon(&exclusive, None, &planned),
        };
        let moved = !ok
            && can_write
            && (self.disk.probe() != *probe || self.disk.identity() != planned.identity);
        drop(exclusive);
        let mut waiting = self.pick.lock().unwrap_or_else(|p| p.into_inner());
        if self.claim(ticket) && *waiting == pick && !moved {
            let landed = pick_landed(step, ok, shown, seen.as_deref());
            let next = pick_after(pick, shown, seen.as_deref(), landed);
            if next != *waiting {
                self.disk.set_pick(next.as_ref());
                *waiting = next;
            }
        }
        drop(waiting);
        let writable = if step == Step::Keep {
            self.disk.writable()
        } else {
            can_write
        };
        let changed = step != Step::Keep && ok;
        let mut refresh = self.refresh.lock().unwrap_or_else(|p| p.into_inner());
        if *refresh == Refresh::Unknown && self.disk.refresh_pending() {
            *refresh = Refresh::Pending;
        }
        if changed {
            *refresh = Refresh::Pending;
            self.disk.set_refresh_pending(true);
        }
        if reregisters(step, changed, writable, &disk, shown, *refresh) {
            let before = *refresh;
            *refresh = refresh_after(self.disk.reregister());
            if *refresh != before {
                self.disk.set_refresh_pending(*refresh == Refresh::Pending);
            }
        }
        if !ok && can_write && !moved {
            log::warn!(
                "couldn't {} the {shown} app icon on the bundle; Finder keeps the one it shows",
                if step == Step::Clear { "remove" } else { "set" }
            );
        }
        Some(Synced { step, ok })
    }

    pub fn sync(self: &Arc<Self>, shown: &str, picked: Option<&str>) -> Option<JoinHandle<()>> {
        let ticket = self.ticket(picked);
        let me = Arc::clone(self);
        let shown = shown.to_owned();
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-bundle-icon".into())
            .spawn(move || {
                let _counting = carried.enter();
                me.sync_now(ticket, &shown);
            });
        spawned
            .inspect_err(|problem| log::warn!("the bundle icon sync didn't start: {problem}"))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn steps_and_states_match_the_old_writer() {
        let ours = |id: &str| Disk::Ours(id.into());
        assert_eq!(step("default", &ours("plum"), false), Step::Clear);
        assert_eq!(step("default", &Disk::None, true), Step::Keep);
        assert_eq!(step("default", &Disk::Foreign, true), Step::Keep);
        assert_eq!(step("plum", &ours("plum"), false), Step::Keep);
        assert_eq!(step("plum", &ours("noir"), false), Step::Write);
        assert_eq!(step("plum", &Disk::None, false), Step::Write);
        assert_eq!(step("plum", &Disk::Foreign, false), Step::Keep);
        assert_eq!(step("plum", &Disk::Foreign, true), Step::Write);
        assert_eq!(state("default", &ours("plum")), "missing");
        assert_eq!(state("default", &Disk::Foreign), "other");
        assert_eq!(state("plum", &Disk::Foreign), "other");
        assert_eq!(state("default", &Disk::None), "default");
        assert_eq!(state("plum", &ours("plum")), "picked");
        assert_eq!(state("plum", &ours("noir")), "missing");
        assert_eq!(state("plum", &Disk::None), "missing");
    }

    #[test]
    fn the_engines_alert_helpers_are_found_and_keep_their_own_records() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Ardia.app");
        let helpers = app.join(ENGINE_HELPERS);
        for name in [
            "Chromium Helper.app",
            "Chromium Helper (Alerts).app",
            "Chromium Helper (Aperitif Alerts).app",
            "Chromium Helper (GPU).app",
        ] {
            std::fs::create_dir_all(helpers.join(name)).unwrap();
        }
        std::fs::write(helpers.join("Fake (Alerts).app"), b"").unwrap();
        let found = alert_helpers(&app);
        assert_eq!(
            found,
            vec![
                helpers.join("Chromium Helper (Alerts).app"),
                helpers.join("Chromium Helper (Aperitif Alerts).app"),
            ]
        );
        assert_eq!(
            helper_written_key(&found[0]),
            "ACAppIconWritten.ChromiumHelperAlerts"
        );
        assert_ne!(helper_written_key(&found[0]), helper_written_key(&found[1]));
        assert!(alert_helpers(&dir.path().join("Missing.app")).is_empty());
    }

    #[test]
    fn remembered_fingerprints_keep_the_newest_32() {
        let mut written = Vec::new();
        for n in 0..40 {
            written = remembered(&written, &format!("fp{n}"), "plum");
        }
        assert_eq!(written.len(), WRITTEN_LIMIT);
        assert_eq!(written[0].0, "fp8");
        let again = remembered(&written, "fp8", "noir");
        assert_eq!(again.last(), Some(&("fp8".to_owned(), "noir".to_owned())));
        assert_eq!(again.len(), WRITTEN_LIMIT);
        assert_eq!(disk_of(Some("fp8"), &again), Disk::Ours("noir".into()));
        assert_eq!(disk_of(Some("zz"), &again), Disk::Foreign);
        assert_eq!(disk_of(None, &again), Disk::None);
    }

    struct FakeDisk {
        icon: Mutex<Option<String>>,
        written: Mutex<Vec<(String, String)>>,
        writable: bool,
        reregistered: std::sync::atomic::AtomicUsize,
        refuses_registration: std::sync::atomic::AtomicBool,
        skips_registration: std::sync::atomic::AtomicBool,
        registrations: std::sync::atomic::AtomicUsize,
        refusals: std::sync::atomic::AtomicUsize,
        pending: Mutex<bool>,
        damaged: std::sync::atomic::AtomicBool,
        fails_writes: std::sync::atomic::AtomicBool,
        pick: Mutex<Option<Pick>>,
        unreadable: std::sync::atomic::AtomicBool,
        finder_races: Mutex<Option<String>>,
        fork_unreadable: std::sync::atomic::AtomicBool,
        on_identity: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        finder_touches: Mutex<Option<String>>,
        touched: Mutex<Option<String>>,
        turn: Mutex<()>,
        queued: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    }

    impl IconDisk for FakeDisk {
        fn written(&self) -> Vec<(String, String)> {
            self.written.lock().unwrap().clone()
        }
        fn remember(&self, written: Vec<(String, String)>) {
            *self.written.lock().unwrap() = written;
        }
        fn probe(&self) -> IconProbe {
            if self.damaged.load(Ordering::SeqCst) {
                return IconProbe::Damaged;
            }
            match self.icon.lock().unwrap().as_ref() {
                Some(_) if self.fork_unreadable.load(Ordering::SeqCst) => IconProbe::Unreadable,
                Some(id) => IconProbe::Valid(format!("fp-{id}")),
                None => IconProbe::None,
            }
        }
        fn writable(&self) -> bool {
            self.writable
        }
        fn identity(&self) -> IconIdentity {
            let touched = self.touched.lock().unwrap().clone();
            let identity = if let Some(touched) = touched {
                IconIdentity::Known(touched)
            } else if self.unreadable.load(Ordering::SeqCst) {
                IconIdentity::Unknown
            } else {
                match self.icon.lock().unwrap().as_ref() {
                    Some(id) => IconIdentity::Known(format!("id-{id}")),
                    None => IconIdentity::Absent,
                }
            };
            let hook = self.on_identity.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
            identity
        }
        fn exclusive(&self) -> Turn<'_> {
            if let Some(queued) = self.queued.lock().unwrap().take() {
                queued.send(()).unwrap();
            }
            Turn::of(&self.turn)
        }
        fn set_icon(&self, _turn: &Turn<'_>, id: Option<&str>, planned: &Planned) -> bool {
            if let Some(users) = self.finder_races.lock().unwrap().take() {
                self.damaged.store(false, Ordering::SeqCst);
                *self.icon.lock().unwrap() = Some(users);
            }
            if let Some(touched) = self.finder_touches.lock().unwrap().take() {
                *self.touched.lock().unwrap() = Some(touched);
            }
            if self.fails_writes.load(Ordering::SeqCst)
                || self.probe() != planned.probe
                || self.identity() != planned.identity
            {
                return false;
            }
            *self.touched.lock().unwrap() = None;
            self.damaged.store(false, Ordering::SeqCst);
            *self.icon.lock().unwrap() = id.map(str::to_owned);
            true
        }
        fn reregister(&self) -> Registration {
            self.reregistered.fetch_add(1, Ordering::SeqCst);
            if self.skips_registration.load(Ordering::SeqCst) {
                Registration::Skipped
            } else if self.refuses_registration.load(Ordering::SeqCst) {
                self.refusals.fetch_add(1, Ordering::SeqCst);
                Registration::Refused
            } else {
                self.registrations.fetch_add(1, Ordering::SeqCst);
                Registration::Registered
            }
        }
        fn refresh_pending(&self) -> bool {
            *self.pending.lock().unwrap()
        }
        fn set_refresh_pending(&self, pending: bool) {
            *self.pending.lock().unwrap() = pending;
        }
        fn pick(&self) -> Option<Pick> {
            self.pick.lock().unwrap().clone()
        }
        fn set_pick(&self, pick: Option<&Pick>) {
            *self.pick.lock().unwrap() = pick.cloned();
        }
    }

    fn fake(icon: Option<&str>, writable: bool) -> Arc<FakeDisk> {
        Arc::new(FakeDisk {
            icon: Mutex::new(icon.map(str::to_owned)),
            written: Mutex::new(Vec::new()),
            writable,
            reregistered: std::sync::atomic::AtomicUsize::new(0),
            refuses_registration: std::sync::atomic::AtomicBool::new(false),
            skips_registration: std::sync::atomic::AtomicBool::new(false),
            registrations: std::sync::atomic::AtomicUsize::new(0),
            refusals: std::sync::atomic::AtomicUsize::new(0),
            pending: Mutex::new(false),
            damaged: std::sync::atomic::AtomicBool::new(false),
            fails_writes: std::sync::atomic::AtomicBool::new(false),
            pick: Mutex::new(None),
            unreadable: std::sync::atomic::AtomicBool::new(false),
            finder_races: Mutex::new(None),
            fork_unreadable: std::sync::atomic::AtomicBool::new(false),
            on_identity: Mutex::new(None),
            finder_touches: Mutex::new(None),
            touched: Mutex::new(None),
            turn: Mutex::new(()),
            queued: Mutex::new(None),
        })
    }

    fn sync(writer: &BundleIconWriter, shown: &str, chosen: bool) -> Option<Step> {
        let t = writer.ticket(chosen.then_some(shown));
        writer.sync_now(t, shown).map(|s| s.step)
    }

    #[test]
    fn a_sync_queued_behind_another_icon_write_plans_after_that_write_lands() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let held = disk.exclusive();
        let (queued, waiting) = std::sync::mpsc::channel();
        *disk.queued.lock().unwrap() = Some(queued);
        let ticket = writer.ticket(Some("noir"));
        let synced = std::thread::scope(|scope| {
            let worker = scope.spawn(|| writer.sync_now(ticket, "noir"));
            waiting.recv().unwrap();
            *disk.icon.lock().unwrap() = Some("plum".into());
            disk.remember(remembered(&[], "fp-plum", "plum"));
            drop(held);
            worker.join().unwrap()
        });
        assert_eq!(
            synced,
            Some(Synced {
                step: Step::Write,
                ok: true
            })
        );
        assert_eq!(*disk.icon.lock().unwrap(), Some("noir".into()));
        assert_eq!(writer.state_now("noir"), "picked");
        assert_eq!(writer.waiting_pick(), None);
    }

    #[test]
    fn a_superseded_sync_never_waits_for_or_writes_after_the_icon_lock() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let (queued, untouched) = std::sync::mpsc::channel();
        *disk.queued.lock().unwrap() = Some(queued);
        let stale = writer.ticket(Some("plum"));
        writer.ticket(Some("noir"));
        assert_eq!(writer.sync_now(stale, "plum"), None);
        assert!(untouched.try_recv().is_err());
        assert!(disk.queued.lock().unwrap().take().is_some());

        let held = disk.exclusive();
        let (queued, waiting) = std::sync::mpsc::channel();
        *disk.queued.lock().unwrap() = Some(queued);
        let ticket = writer.ticket(Some("plum"));
        let synced = std::thread::scope(|scope| {
            let worker = scope.spawn(|| writer.sync_now(ticket, "plum"));
            waiting.recv().unwrap();
            writer.ticket(Some("noir"));
            drop(held);
            worker.join().unwrap()
        });
        assert_eq!(synced, None);
        assert_eq!(*disk.icon.lock().unwrap(), None);
        assert_eq!(
            writer.waiting_pick().map(|pick| pick.id),
            Some("noir".into())
        );
    }

    #[test]
    fn a_refused_clear_is_retried_on_the_next_launch_and_only_once() {
        let disk = fake(None, true);
        let first = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&first, "flat", true), Some(Step::Write));
        assert!(!*disk.pending.lock().unwrap());

        disk.refuses_registration.store(true, Ordering::SeqCst);
        assert_eq!(sync(&first, "default", true), Some(Step::Clear));
        assert_eq!(*disk.icon.lock().unwrap(), None);
        assert!(*disk.pending.lock().unwrap());
        assert_eq!(reregistered(&disk), 2);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let second = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&second, "default", false), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);
        assert!(!*disk.pending.lock().unwrap());

        let third = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&third, "default", false), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_pick_before_registration_is_enabled_registers_once_it_is() {
        let disk = fake(None, true);
        disk.skips_registration.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&writer, "flat", true), Some(Step::Write));
        assert_eq!(disk.registrations.load(Ordering::SeqCst), 0);
        assert!(*disk.pending.lock().unwrap());

        disk.skips_registration.store(false, Ordering::SeqCst);
        assert_eq!(sync(&writer, "flat", false), Some(Step::Keep));
        assert_eq!(disk.registrations.load(Ordering::SeqCst), 1);
        assert_eq!(disk.refusals.load(Ordering::SeqCst), 0);
        assert!(!*disk.pending.lock().unwrap());

        assert_eq!(sync(&writer, "flat", false), Some(Step::Keep));
        assert_eq!(disk.registrations.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn each_bundle_keeps_its_own_pending_refresh_marker() {
        assert_eq!(
            refresh_pending_key(WRITTEN_KEY),
            "ACAppIconWritten.RefreshPending"
        );
        let helper = helper_written_key(Path::new("Chromium Helper (Alerts).app"));
        assert_eq!(
            refresh_pending_key(&helper),
            "ACAppIconWritten.ChromiumHelperAlerts.RefreshPending"
        );
        assert_ne!(refresh_pending_key(WRITTEN_KEY), helper);
    }

    #[test]
    fn registration_answers_map_to_refresh_states() {
        assert_eq!(refresh_after(Registration::Registered), Refresh::Current);
        assert_eq!(refresh_after(Registration::Refused), Refresh::Pending);
        assert_eq!(refresh_after(Registration::Skipped), Refresh::Pending);
    }

    fn reregistered(disk: &FakeDisk) -> usize {
        disk.reregistered.load(Ordering::SeqCst)
    }

    #[test]
    fn a_written_or_cleared_icon_is_registered_again_so_notifications_draw_it() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("flat"));
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);
        let t = writer.ticket(Some("noir"));
        assert_eq!(
            writer.sync_now(t, "noir").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 2);
        let t = writer.ticket(Some("default"));
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Clear)
        );
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_launch_that_finds_the_pick_on_disk_registers_it_once() {
        let disk = fake(None, true);
        let picked = BundleIconWriter::new(disk.clone());
        let t = picked.ticket(Some("flat"));
        assert_eq!(
            picked.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        disk.reregistered.store(0, Ordering::SeqCst);

        let relaunched = BundleIconWriter::new(disk.clone());
        let t = relaunched.ticket(None);
        assert_eq!(
            relaunched.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 1);
        let t = relaunched.ticket(None);
        assert_eq!(
            relaunched.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 1);
    }

    #[test]
    fn nothing_is_registered_when_the_icon_on_disk_is_not_ours_or_unchanged() {
        let users = fake(Some("mine"), true);
        let writer = BundleIconWriter::new(users.clone());
        let t = writer.ticket(None);
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&users), 0);

        let plain = fake(None, true);
        let writer = BundleIconWriter::new(plain.clone());
        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&plain), 0);

        let read_only = fake(None, false);
        let writer = BundleIconWriter::new(read_only.clone());
        let t = writer.ticket(Some("flat"));
        assert_eq!(
            writer.sync_now(t, "flat"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(reregistered(&read_only), 0);
    }

    #[test]
    fn reregisters_follows_changes_pending_refreshes_and_a_first_kept_pick() {
        use Refresh::{Current, Pending, Unknown};
        let ours = |id: &str| Disk::Ours(id.into());
        let none = Disk::None;
        assert!(reregisters(Step::Write, true, true, &none, "flat", Current));
        assert!(!reregisters(
            Step::Write,
            false,
            true,
            &none,
            "flat",
            Unknown
        ));
        assert!(reregisters(
            Step::Write,
            false,
            true,
            &none,
            "flat",
            Pending
        ));
        assert!(reregisters(
            Step::Clear,
            true,
            true,
            &ours("flat"),
            "default",
            Current
        ));
        assert!(!reregisters(
            Step::Clear,
            false,
            true,
            &ours("flat"),
            "default",
            Unknown
        ));
        assert!(reregisters(
            Step::Keep,
            true,
            true,
            &ours("flat"),
            "flat",
            Unknown
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            true,
            &ours("flat"),
            "flat",
            Current
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            false,
            &ours("flat"),
            "flat",
            Unknown
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            false,
            &none,
            "default",
            Pending
        ));
        assert!(reregisters(
            Step::Keep,
            true,
            true,
            &none,
            "default",
            Pending
        ));
        assert!(reregisters(
            Step::Keep,
            true,
            true,
            &ours("noir"),
            "flat",
            Pending
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            true,
            &Disk::Foreign,
            "flat",
            Unknown
        ));
        assert!(!reregisters(
            Step::Keep,
            true,
            true,
            &none,
            "default",
            Unknown
        ));
    }

    #[test]
    fn a_refused_refresh_of_a_second_pick_is_retried_after_the_first_succeeded() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("flat"));
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);

        disk.refuses_registration.store(true, Ordering::SeqCst);
        let t = writer.ticket(Some("noir"));
        assert_eq!(
            writer.sync_now(t, "noir").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 2);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let t = writer.ticket(None);
        assert_eq!(writer.sync_now(t, "noir").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);

        let t = writer.ticket(None);
        assert_eq!(writer.sync_now(t, "noir").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_refused_refresh_after_clearing_to_default_is_retried() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("flat"));
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);

        disk.refuses_registration.store(true, Ordering::SeqCst);
        let t = writer.ticket(Some("default"));
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Clear)
        );
        assert_eq!(*disk.icon.lock().unwrap(), None);
        assert_eq!(reregistered(&disk), 2);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 3);

        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(reregistered(&disk), 3);
    }

    #[test]
    fn a_fresh_launch_on_the_default_icon_never_registers() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        for _ in 0..3 {
            let t = writer.ticket(None);
            assert_eq!(
                writer.sync_now(t, "default").map(|s| s.step),
                Some(Step::Keep)
            );
        }
        assert_eq!(reregistered(&disk), 0);
    }

    #[test]
    fn a_read_only_bundle_carrying_the_pick_is_not_registered_at_launch() {
        let disk = fake(Some("flat"), false);
        *disk.written.lock().unwrap() = vec![("fp-flat".to_owned(), "flat".to_owned())];
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(None);
        assert_eq!(writer.state_now("flat"), "picked");
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 0);
    }

    #[test]
    fn a_refused_registration_is_tried_again_on_the_next_sync() {
        let disk = fake(None, true);
        disk.refuses_registration.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("flat"));
        assert_eq!(
            writer.sync_now(t, "flat").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(reregistered(&disk), 1);

        disk.refuses_registration.store(false, Ordering::SeqCst);
        let t = writer.ticket(Some("flat"));
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 2);

        let t = writer.ticket(None);
        assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
        assert_eq!(reregistered(&disk), 2);
    }

    #[cfg(unix)]
    #[test]
    fn registration_only_follows_the_bundle_it_was_made_for() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Ardia.app");
        std::fs::create_dir(&app).unwrap();
        let identity = bundle_identity(&app);
        assert!(identity.is_some());
        assert!(still_names(&app, identity));
        assert!(!still_names(&app, None));

        let moved = dir.path().join("Old.app");
        std::fs::rename(&app, &moved).unwrap();
        std::fs::create_dir(&app).unwrap();
        assert!(
            !still_names(&app, identity),
            "a new folder at the same path"
        );

        std::fs::remove_dir(&app).unwrap();
        std::os::unix::fs::symlink(&moved, &app).unwrap();
        assert!(!still_names(&app, identity), "a symlink to the original");
        assert_eq!(bundle_identity(&app), None);

        std::fs::remove_file(&app).unwrap();
        std::fs::write(&app, b"").unwrap();
        assert_eq!(bundle_identity(&app), None);
        assert_eq!(bundle_identity(&dir.path().join("Missing.app")), None);
    }

    #[test]
    fn scratch_instances_never_change_or_register_the_installed_bundle() {
        assert!(bundle_changes_allowed(false));
        assert!(!bundle_changes_allowed(true));
    }

    #[test]
    fn a_pick_writes_owns_and_clears_only_its_own_icon() {
        let disk = fake(None, true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("plum"));
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: true
            })
        );
        assert_eq!(writer.state_now("plum"), "picked");
        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Clear)
        );
        assert_eq!(*disk.icon.lock().unwrap(), None);
        assert_eq!(writer.state_now("default"), "default");
    }

    #[test]
    fn a_users_finder_icon_is_replaced_only_by_a_pick() {
        let disk = fake(Some("mine"), true);
        let writer = BundleIconWriter::new(disk);
        let t = writer.ticket(None);
        assert_eq!(writer.sync_now(t, "plum").map(|s| s.step), Some(Step::Keep));
        assert_eq!(writer.state_now("plum"), "other");
        let picked = writer.ticket(Some("plum"));
        let launch = writer.ticket(None);
        assert_eq!(writer.sync_now(picked, "plum"), None, "a later sync wins");
        assert_eq!(
            writer.sync_now(launch, "plum").map(|s| s.step),
            Some(Step::Write),
            "the later sync keeps the pick's right to replace"
        );
    }

    #[test]
    fn a_read_only_install_is_left_alone() {
        let disk = fake(None, false);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("plum"));
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(*disk.icon.lock().unwrap(), None);
    }

    #[test]
    fn a_damaged_icon_is_replaced_by_a_pick_or_cleared_for_default() {
        assert_eq!(state("default", &Disk::Damaged), "missing");
        assert_eq!(state("plum", &Disk::Damaged), "missing");
        for (shown, chosen, expected, left, settled) in [
            ("default", false, Step::Clear, None, "default"),
            ("default", true, Step::Clear, None, "default"),
            ("plum", false, Step::Write, Some("plum"), "picked"),
            ("plum", true, Step::Write, Some("plum"), "picked"),
        ] {
            let disk = fake(None, true);
            disk.damaged.store(true, Ordering::SeqCst);
            let writer = BundleIconWriter::new(disk.clone());
            let t = writer.ticket(chosen.then_some(shown));
            assert_eq!(
                writer.sync_now(t, shown),
                Some(Synced {
                    step: expected,
                    ok: true
                }),
                "{shown} chosen={chosen}"
            );
            assert_eq!(disk.icon.lock().unwrap().as_deref(), left);
            assert_eq!(reregistered(&disk), 1);
            assert_eq!(writer.state_now(shown), settled);
        }
    }

    fn picked_under_tinted(disk: &Arc<FakeDisk>) -> Arc<BundleIconWriter> {
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("plum"));
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        writer
    }

    #[test]
    fn a_pick_made_under_tinted_replaces_the_users_icon_once_the_style_returns() {
        let disk = fake(Some("mine"), true);
        let writer = picked_under_tinted(&disk);
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
        assert_eq!(
            writer.waiting_pick().map(|pick| pick.id),
            Some("plum".into())
        );
        assert_eq!(sync(&writer, "plum", false), Some(Step::Write));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
        assert_eq!(writer.waiting_pick(), None);
        assert_eq!(*disk.pick.lock().unwrap(), None);
    }

    #[test]
    fn a_pick_waiting_under_tinted_survives_a_relaunch() {
        let disk = fake(Some("mine"), true);
        drop(picked_under_tinted(&disk));
        assert_eq!(
            *disk.pick.lock().unwrap(),
            Some(Pick {
                id: "plum".into(),
                replaces: Some("id-mine".into())
            })
        );
        let relaunched = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&relaunched, "plum", false), Some(Step::Write));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
        assert_eq!(*disk.pick.lock().unwrap(), None);
    }

    #[test]
    fn a_pick_that_couldnt_be_written_still_replaces_the_users_icon_once_it_can_be() {
        let disk = fake(Some("mine"), true);
        disk.fails_writes.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("plum"));
        assert_eq!(
            writer.sync_now(t, "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert!(disk.pick.lock().unwrap().is_some());

        disk.fails_writes.store(false, Ordering::SeqCst);
        let relaunched = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&relaunched, "plum", false), Some(Step::Write));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
        assert_eq!(*disk.pick.lock().unwrap(), None);
    }

    #[test]
    fn a_finder_icon_set_while_a_pick_waits_stays_the_users() {
        let disk = fake(Some("mine"), true);
        let writer = picked_under_tinted(&disk);
        *disk.icon.lock().unwrap() = Some("newer".into());
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("newer"));
        assert_eq!(writer.waiting_pick(), None);

        *disk.icon.lock().unwrap() = Some("mine".into());
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    }

    #[test]
    fn a_finder_icon_set_on_a_plain_bundle_while_a_pick_waits_stays_the_users() {
        let disk = fake(None, true);
        let writer = picked_under_tinted(&disk);
        assert_eq!(
            writer.waiting_pick(),
            Some(Pick {
                id: "plum".into(),
                replaces: None
            })
        );
        *disk.icon.lock().unwrap() = Some("mine".into());
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
        assert_eq!(writer.waiting_pick(), None);
    }

    #[test]
    fn a_newer_pick_takes_over_the_waiting_one() {
        let disk = fake(Some("mine"), true);
        let writer = picked_under_tinted(&disk);
        let t = writer.ticket(Some("ocean"));
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(
            writer.waiting_pick().map(|pick| pick.id),
            Some("ocean".into())
        );
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(sync(&writer, "ocean", false), Some(Step::Write));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("ocean"));
    }

    #[test]
    fn a_pick_is_stored_the_moment_it_is_made() {
        let disk = fake(Some("mine"), true);
        let writer = BundleIconWriter::new(disk.clone());
        writer.ticket(Some("plum"));
        assert_eq!(
            *disk.pick.lock().unwrap(),
            Some(Pick {
                id: "plum".into(),
                replaces: Some("id-mine".into())
            })
        );
        drop(writer);
        let relaunched = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&relaunched, "plum", false), Some(Step::Write));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
    }

    #[test]
    fn a_finder_icon_set_between_the_click_and_the_worker_stays_the_users() {
        let disk = fake(Some("mine"), true);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(Some("plum"));
        *disk.icon.lock().unwrap() = Some("newer".into());
        assert_eq!(writer.sync_now(t, "plum").map(|s| s.step), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("newer"));
        assert_eq!(writer.waiting_pick(), None);
    }

    #[test]
    fn an_unreadable_icon_never_authorizes_a_pick() {
        let disk = fake(Some("mine"), true);
        disk.unreadable.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&writer, "plum", true), Some(Step::Keep));
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    }

    #[test]
    fn a_pick_waits_out_an_icon_it_cant_read_for_a_moment() {
        let disk = fake(Some("mine"), true);
        let writer = picked_under_tinted(&disk);
        disk.unreadable.store(true, Ordering::SeqCst);
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
        assert!(writer.waiting_pick().is_some());
        disk.unreadable.store(false, Ordering::SeqCst);
        assert_eq!(sync(&writer, "plum", false), Some(Step::Write));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
    }

    #[test]
    fn a_repair_or_pick_never_writes_over_an_icon_finder_set_after_the_probe() {
        let damaged = fake(None, true);
        damaged.damaged.store(true, Ordering::SeqCst);
        *damaged.finder_races.lock().unwrap() = Some("mine".into());
        let writer = BundleIconWriter::new(damaged.clone());
        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "default"),
            Some(Synced {
                step: Step::Clear,
                ok: false
            })
        );
        assert_eq!(damaged.icon.lock().unwrap().as_deref(), Some("mine"));

        let users = fake(Some("mine"), true);
        let writer = picked_under_tinted(&users);
        *users.finder_races.lock().unwrap() = Some("newer".into());
        assert_eq!(
            writer.sync_now(writer.ticket(None), "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(users.icon.lock().unwrap().as_deref(), Some("newer"));
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(users.icon.lock().unwrap().as_deref(), Some("newer"));
        assert_eq!(writer.waiting_pick(), None);
    }

    #[test]
    fn an_icon_whose_fork_cant_be_read_never_authorizes_or_retires_a_pick() {
        let disk = fake(Some("mine"), true);
        disk.fork_unreadable.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        assert_eq!(sync(&writer, "plum", true), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
        assert_eq!(
            writer.waiting_pick().map(|pick| pick.id),
            Some("plum".into())
        );
        assert_eq!(sync(&writer, "default", true), Some(Step::Keep));
        assert_eq!(
            writer.waiting_pick().map(|pick| pick.id),
            Some("default".into()),
            "a Default pick waits too while the icon can't be read"
        );
        assert_eq!(sync(&writer, "plum", true), Some(Step::Keep));
        disk.fork_unreadable.store(false, Ordering::SeqCst);
        assert_eq!(sync(&writer, "plum", false), Some(Step::Write));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
        assert_eq!(writer.waiting_pick(), None);
    }

    #[test]
    fn an_older_worker_never_retires_a_pick_made_while_it_ran() {
        let disk = fake(Some("mine"), true);
        let writer = BundleIconWriter::new(disk.clone());
        let older = writer.ticket(None);
        let newer = Arc::new(Mutex::new(None));
        let finder = Arc::clone(&disk);
        let clicked = Arc::clone(&writer);
        let made = Arc::clone(&newer);
        *disk.on_identity.lock().unwrap() = Some(Box::new(move || {
            *finder.icon.lock().unwrap() = Some("newer".into());
            *made.lock().unwrap() = Some(clicked.ticket(Some("plum")));
        }));
        assert_eq!(
            writer.sync_now(older, "plum").map(|s| s.step),
            Some(Step::Keep)
        );
        assert_eq!(
            writer.waiting_pick(),
            Some(Pick {
                id: "plum".into(),
                replaces: Some("id-newer".into())
            })
        );
        let newer = newer.lock().unwrap().take().expect("the pick was made");
        assert_eq!(
            writer.sync_now(newer, "plum").map(|s| s.step),
            Some(Step::Write)
        );
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_bare_flag_repair_clears_only_the_flag_and_never_while_an_icon_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Bare.app");
        std::fs::create_dir_all(&bundle).unwrap();
        set_custom_icon_flag(&bundle);
        std::fs::write(custom_icon_path(&bundle), []).unwrap();
        assert!(!clear_bare_custom_icon_flag(&bundle));
        assert!(has_custom_icon_flag(&bundle));
        assert!(has_custom_icon(&bundle));
        std::fs::remove_file(custom_icon_path(&bundle)).unwrap();
        assert!(clear_bare_custom_icon_flag(&bundle));
        assert!(!has_custom_icon_flag(&bundle));
        assert!(clear_bare_custom_icon_flag(&bundle));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_bare_flag_that_cant_be_read_is_never_reported_cleared() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sealed = dir.path().join("Sealed");
        let bundle = sealed.join("Bare.app");
        std::fs::create_dir_all(&bundle).unwrap();
        set_custom_icon_flag(&bundle);
        std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o000)).unwrap();
        let cleared = clear_bare_custom_icon_flag(&bundle);
        std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!cleared);
        assert!(has_custom_icon_flag(&bundle));
    }

    #[test]
    fn a_write_skips_an_icon_finder_touched_after_the_probe() {
        let disk = fake(Some("mine"), true);
        let writer = picked_under_tinted(&disk);
        *disk.finder_touches.lock().unwrap() = Some("touched".into());
        assert_eq!(
            writer.sync_now(writer.ticket(None), "plum"),
            Some(Synced {
                step: Step::Write,
                ok: false
            })
        );
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
        assert!(writer.waiting_pick().is_some());
        assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
        assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
        assert_eq!(writer.waiting_pick(), None);
    }

    #[test]
    fn picks_follow_the_icon_they_were_made_over() {
        let plum = |replaces: Option<&str>| Pick {
            id: "plum".into(),
            replaces: replaces.map(str::to_owned),
        };
        assert!(pick_allows(&plum(Some("a")), "plum", Some("a")));
        assert!(!pick_allows(&plum(Some("a")), "plum", Some("b")));
        assert!(!pick_allows(&plum(Some("a")), "default", Some("a")));
        assert!(!pick_allows(&plum(None), "plum", Some("a")));
        assert!(pick_outlived(&plum(None), Some("a")));
        assert!(pick_outlived(&plum(Some("a")), Some("b")));
        assert!(!pick_outlived(&plum(Some("a")), Some("a")));
        assert!(!pick_outlived(&plum(Some("a")), None));
        assert_eq!(pick_after(Some(plum(None)), "plum", None, true), None);
        assert_eq!(
            pick_after(Some(plum(None)), "plum", None, false),
            Some(plum(None))
        );
        assert_eq!(
            pick_after(Some(plum(None)), "default", None, true),
            Some(plum(None))
        );
        let unreadable = Some(UNREADABLE_ICON);
        assert!(!pick_allows(&plum(unreadable), "plum", unreadable));
        assert!(!pick_outlived(&plum(Some("a")), unreadable));
        assert!(pick_outlived(&plum(unreadable), Some("a")));
        let readable = IconProbe::Valid("fp".into());
        assert_eq!(
            foreign_seen(&readable, &Disk::Foreign, IconIdentity::Known("a".into())),
            Some("a".into())
        );
        assert_eq!(
            foreign_seen(&readable, &Disk::Foreign, IconIdentity::Unknown),
            Some(UNREADABLE_ICON.into())
        );
        assert_eq!(
            foreign_seen(
                &IconProbe::Unreadable,
                &Disk::Foreign,
                IconIdentity::Known("a".into())
            ),
            Some(UNREADABLE_ICON.into())
        );
        assert_eq!(
            foreign_seen(
                &readable,
                &Disk::Ours("plum".into()),
                IconIdentity::Known("a".into())
            ),
            None
        );
        assert!(!pick_landed(Step::Keep, true, "default", unreadable));
        assert!(!pick_landed(Step::Keep, true, "plum", Some("a")));
        assert!(pick_landed(Step::Keep, true, "default", Some("a")));
        assert!(pick_landed(Step::Write, true, "plum", Some("a")));
        assert!(pick_landed(Step::Keep, true, "plum", None));
        assert!(!pick_landed(Step::Write, false, "plum", None));
        assert_eq!(replaces_of(IconIdentity::Absent), None);
        assert_eq!(
            replaces_of(IconIdentity::Unknown),
            Some(UNREADABLE_ICON.into())
        );
        assert_ne!(
            pick_key(Path::new("/Applications/Ardia.app")),
            pick_key(Path::new("/Applications/Ardia copy.app"))
        );
    }

    #[test]
    fn the_custom_icon_bit_is_read_from_finder_info() {
        let mut info = [0u8; 32];
        assert!(!finder_info_has_custom_icon(&info));
        info[8] = 0x04;
        assert!(finder_info_has_custom_icon(&info));
        info[8] = 0x40;
        assert!(!finder_info_has_custom_icon(&info));
        assert!(!finder_info_has_custom_icon(&info[..8]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_custom_icon_flag_without_its_icon_file_is_damaged() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Flagged.app");
        std::fs::create_dir_all(&bundle).unwrap();
        let decodes = |_: &[u8]| true;
        assert_eq!(probe_icon(&bundle, decodes), IconProbe::None);
        assert!(!has_custom_icon_flag(&bundle));
        set_custom_icon_flag(&bundle);
        assert!(has_custom_icon_flag(&bundle));
        assert_eq!(probe_icon(&bundle, decodes), IconProbe::BareFlag);
        assert_eq!(disk_of_probe(&IconProbe::BareFlag, &[]), Disk::Damaged);
        std::fs::write(custom_icon_path(&bundle), []).unwrap();
        assert_eq!(probe_icon(&bundle, decodes), IconProbe::Damaged);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_icon_fork_that_cant_be_read_is_someone_elses() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Locked.app");
        std::fs::create_dir_all(&bundle).unwrap();
        let icon = custom_icon_path(&bundle);
        std::fs::write(&icon, []).unwrap();
        let mut fork = icon.clone().into_os_string();
        fork.push("/..namedfork/rsrc");
        std::fs::write(fork, b"....icnsGOOD....").unwrap();
        std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o000)).unwrap();
        let probed = probe_icon(&bundle, |_| true);
        let identity = icon_identity(&bundle);
        std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(probed, IconProbe::Unreadable);
        assert!(matches!(identity, IconIdentity::Known(_)));
        assert_eq!(
            foreign_seen(&probed, &disk_of_probe(&probed, &[]), identity),
            Some(UNREADABLE_ICON.into())
        );
        assert_eq!(
            step("plum", &disk_of_probe(&probed, &[]), false),
            Step::Keep
        );
        assert_eq!(
            step("default", &disk_of_probe(&probed, &[]), false),
            Step::Keep
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_probe_tells_damaged_forks_from_icons() {
        let dir = tempfile::tempdir().unwrap();
        let decodes = |icns: &[u8]| icns.starts_with(b"icnsGOOD");
        let with_fork = |name: &str, fork: Option<&[u8]>| {
            let bundle = dir.path().join(name);
            std::fs::create_dir_all(&bundle).unwrap();
            let icon = custom_icon_path(&bundle);
            std::fs::write(&icon, []).unwrap();
            if let Some(fork) = fork {
                let mut path = icon.into_os_string();
                path.push("/..namedfork/rsrc");
                std::fs::write(path, fork).unwrap();
            }
            probe_icon(&bundle, decodes)
        };
        let mut empty_map = vec![0u8; 286];
        empty_map[0..4].copy_from_slice(&256u32.to_be_bytes());
        empty_map[4..8].copy_from_slice(&256u32.to_be_bytes());
        empty_map[12..16].copy_from_slice(&30u32.to_be_bytes());
        assert_eq!(with_fork("NoFork.app", None), IconProbe::Damaged);
        assert_eq!(
            with_fork("EmptyMap.app", Some(&empty_map)),
            IconProbe::Damaged
        );
        assert_eq!(
            with_fork("BadIcns.app", Some(b"....icnsBAD.....icns")),
            IconProbe::Damaged
        );
        assert!(matches!(
            with_fork("Icns.app", Some(b"....icnsGOOD....icns")),
            IconProbe::Valid(_)
        ));
        assert!(matches!(
            with_fork("Legacy.app", Some(b"....ICN#........")),
            IconProbe::Valid(_)
        ));

        let plain = dir.path().join("Plain.app");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(probe_icon(&plain, decodes), IconProbe::None);

        let target = dir.path().join("outside");
        std::fs::write(&target, b"not-an-icon").unwrap();
        let linked = dir.path().join("Linked.app");
        std::fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(&target, custom_icon_path(&linked)).unwrap();
        assert!(has_custom_icon(&linked));
        assert!(!has_regular_custom_icon(&linked));
        assert_eq!(probe_icon(&linked, decodes), IconProbe::Foreign);
    }
}
