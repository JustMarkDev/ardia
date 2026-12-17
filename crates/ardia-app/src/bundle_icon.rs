#[cfg(target_os = "macos")]
#[path = "bundle_icon/macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "bundle_icon/other.rs"]
mod platform;

#[cfg(unix)]
#[path = "bundle_icon/unix.rs"]
mod identity;
#[cfg(not(unix))]
#[path = "bundle_icon/non_unix.rs"]
mod identity;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use sha2::{Digest, Sha256};

pub use identity::{bundle_identity, icon_identity};
pub use platform::*;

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
mod tests;
