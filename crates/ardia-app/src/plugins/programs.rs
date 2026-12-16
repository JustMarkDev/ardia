use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use super::folders::PinEntry;
use super::folders::is_name;
use super::legacy_install::{self, Adoption, LegacyInstall};
use super::official::{Pinned, PinnedHasher, discard, instance_value};
use super::os_fs::{EntryKind, FileLock, is_real_folder, modified_secs, pointer, unique_tag};
use super::records::approval_hash;
use super::v3::manifest::MANIFEST_FILE;
use crate::fs_modes::{NO_FOLLOW, NO_WAIT, OpenFlags, UnixMode, mode_of, set_file_mode, set_mode};

pub const CURRENT: &str = "current";
pub const PREVIOUS: &str = "previous";
pub const LEASES: &str = ".leases";
pub const BIN_KEY: &str = "cliBinDir";
pub const SCRATCH_NEEDS_BIN: &str =
    "a test instance puts programs on PATH only with ARDIA_INSTANCE cliBinDir set";
pub const SCRATCH_OUTSIDE: &str =
    "a test instance puts programs on PATH only in a folder inside its ARDIA_DATA_DIR";
const RESERVED: [&str; 3] = [LEASES, ".after-update", ".after-update-claim"];
const CACHES: &str = "__pycache__";
const STALE_SECONDS: u64 = 3600;
const MANIFEST_LIMIT: u64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    pub store: PathBuf,
    pub bin_dir: PathBuf,
    pub shadowable: Vec<PathBuf>,
    pub confined: Option<PathBuf>,
    pub handoff: Option<PathBuf>,
}

impl Places {
    pub fn new(store: PathBuf, bin_dir: PathBuf) -> Self {
        Places {
            store,
            bin_dir,
            shadowable: os::system_dirs(),
            confined: None,
            handoff: None,
        }
    }

    pub fn plugin_store(&self, plugin: &str) -> PathBuf {
        self.store.join(plugin)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Name,
    BinFolder,
    BinShared,
    Shadowed,
    Taken,
    OtherPlugin,
    Busy,
    Io,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub reason: String,
    pub cause: Cause,
}

fn refusal(reason: impl Into<String>, cause: Cause) -> Refusal {
    Refusal {
        reason: reason.into(),
        cause,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    pub version: String,
    pub linked: Vec<String>,
    pub refused: BTreeMap<String, Refusal>,
    pub kept: Option<String>,
    pub adoption: Adoption,
}

#[derive(Clone, Copy, Debug)]
pub struct Adoptable<'a> {
    pub launcher: &'a Path,
    pub only_dead: bool,
}

pub fn places_for(
    data_dir: &Path,
    isolated: bool,
    home: Option<&Path>,
    instance: Option<&str>,
) -> Result<Places, String> {
    if isolated {
        let bin = instance
            .and_then(|text| instance_value(text, BIN_KEY))
            .ok_or(SCRATCH_NEEDS_BIN)?;
        let bin = PathBuf::from(bin);
        let data = std::fs::canonicalize(data_dir).map_err(|_| SCRATCH_OUTSIDE.to_owned())?;
        if !bin.is_absolute() || !resolved(&bin).is_some_and(|b| inside(&b, &data)) {
            return Err(SCRATCH_OUTSIDE.into());
        }
        let mut places = Places::new(data.join("Programs"), bin);
        places.confined = Some(data);
        return Ok(places);
    }
    let home = home.ok_or("Ardia couldn't find your home folder")?;
    #[cfg(target_os = "macos")]
    let (store, bin_dir) = (
        home.join("Library/Application Support/Ardia/Programs"),
        home.join(".local/bin"),
    );
    #[cfg(target_os = "linux")]
    let (store, bin_dir) = (data_dir.join("Programs"), home.join(".local/bin"));
    #[cfg(windows)]
    let (store, bin_dir) = {
        let _ = home;
        (data_dir.join("Programs"), data_dir.join("bin"))
    };
    Ok(Places::new(store, bin_dir))
}

pub fn resolved(path: &Path) -> Option<PathBuf> {
    let mut existing = path.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    while std::fs::symlink_metadata(&existing).is_err() {
        rest.push(existing.file_name()?.to_os_string());
        existing = existing.parent()?.to_path_buf();
    }
    let canonical = std::fs::canonicalize(&existing).ok()?;
    let mut out = PathBuf::new();
    for component in canonical.components() {
        out.push(component.as_os_str());
    }
    for part in rest.into_iter().rev() {
        match part.to_str() {
            Some("..") => {
                if !out.pop() {
                    return None;
                }
            }
            Some(".") => {}
            _ => out.push(part),
        }
    }
    Some(out)
}

pub fn inside(path: &Path, folder: &Path) -> bool {
    path.starts_with(folder) && path != folder
}

pub fn registry_claims(pin: &[PinEntry]) -> BTreeMap<String, String> {
    pin.iter()
        .flat_map(|entry| {
            entry
                .reserved_programs
                .iter()
                .map(|program| (program.clone(), entry.name.clone()))
        })
        .collect()
}

pub fn registry_refusal(
    claims: &BTreeMap<String, String>,
    program: &str,
    plugin: &str,
    built_in: bool,
) -> Option<String> {
    let owner = claims.get(program)?;
    (!(built_in && owner == plugin))
        .then(|| format!("{program} belongs to Ardia's official {owner} plugin"))
}

pub fn version_folder_name(version: Option<&str>, approved: &str) -> String {
    let kept: String = version
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .take(48)
        .collect();
    let trimmed = kept.trim_start_matches(['.', '-']);
    let base = if trimmed.is_empty() { "0.0.0" } else { trimmed };
    format!("{base}-{}", &approved[..approved.len().min(12)])
}

fn private_folder(path: &Path) -> bool {
    os::private_folder(path)
}

fn real_folder(path: &Path) -> Option<PathBuf> {
    if !is_real_folder(path) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .unix_mode(0o700)
            .create(path)
            .ok()?;
    }
    private_folder(path).then(|| path.to_path_buf())
}

fn lock_file(places: &Places, name: &str) -> Option<FileLock> {
    real_folder(&places.store)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .unix_mode(0o600)
        .open_flags(NO_FOLLOW)
        .open(places.store.join(name))
        .ok()?;
    FileLock::acquire(file)
}

fn is_plugin_id(store: &Path, text: &str) -> bool {
    is_name(text)
        || (store.file_name().and_then(|name| name.to_str())
            == Some(crate::plugins::v3::programs::STORE)
            && crate::plugins::v3::manifest::valid_id(text))
}

fn plugin_lock(places: &Places, plugin: &str) -> Option<FileLock> {
    if !is_plugin_id(&places.store, plugin) {
        return None;
    }
    lock_file(places, &format!(".{plugin}.lock"))
}

pub(crate) fn with_plugin_lock<T>(
    places: &Places,
    plugin: &str,
    run: impl FnOnce() -> T,
) -> Option<T> {
    let _held = plugin_lock(places, plugin)?;
    Some(run())
}

pub(crate) fn while_current<T>(
    plugin: &str,
    version: &str,
    places: &Places,
    run: impl FnOnce(&Path) -> T,
) -> Option<T> {
    let _held = plugin_lock(places, plugin)?;
    let store = places.plugin_store(plugin);
    (pointer::read(&store, CURRENT).as_deref() == Some(version)).then(|| run(&store.join(version)))
}

pub(crate) fn runnable(version_folder: &Path, relative: &str) -> bool {
    local_program(version_folder, relative)
}

pub(crate) fn still_pinned(version_folder: &Path, pinned: &Pinned) -> bool {
    is_real_folder(version_folder) && matches_pinned(version_folder, pinned)
}

pub(crate) fn bin_lock_path(places: &Places) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(os::path_bytes(&places.bin_dir));
    let short: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Some(places.store.parent()?.join(format!(".bin-{short}.lock")))
}

pub(crate) fn bin_lock(places: &Places) -> Option<FileLock> {
    real_folder(&places.store)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .unix_mode(0o600)
        .open_flags(NO_FOLLOW)
        .open(bin_lock_path(places)?)
        .ok()?;
    FileLock::acquire(file)
}

pub fn link_target(path: &Path) -> Option<String> {
    pointer::read(path.parent()?, path.file_name()?.to_str()?)
}

fn swap_link(folder: &Path, name: &str, target: &str) -> bool {
    pointer::swap(folder, name, target)
}

pub fn launcher_owner(target: &[u8], store: &Path) -> Option<String> {
    let mut base = os::path_bytes(store);
    if base.last() != Some(&b'/') {
        base.push(b'/');
    }
    if !target.starts_with(&base) || target.contains(&0) || std::str::from_utf8(target).is_err() {
        return None;
    }
    let parts: Vec<&[u8]> = target[base.len()..].split(|b| *b == b'/').collect();
    if cfg!(target_os = "linux") && parts == [b"cli".as_slice(), launcher::BROWSER.as_bytes()] {
        return Some("cli".to_owned());
    }
    if parts.len() < 3
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == b"." || *p == b"..")
        || parts[1] != CURRENT.as_bytes()
    {
        return None;
    }
    let owner = std::str::from_utf8(parts[0]).ok()?;
    is_plugin_id(store, owner).then(|| owner.to_owned())
}

fn is_launcher_path(target: &[u8], store: &Path, plugin: Option<&str>) -> bool {
    launcher_owner(target, store).is_some_and(|owner| plugin.is_none_or(|p| p == owner))
}

pub struct Bin {
    path: PathBuf,
    store: PathBuf,
}

impl Bin {
    pub fn open(places: &Places, creating: bool) -> Result<Bin, Refusal> {
        let given = places.bin_dir.as_path();
        let shown = given.display().to_string();
        let not_owned = || refusal(format!("{shown} isn't a folder you own"), Cause::BinFolder);
        let outside = || refusal(SCRATCH_OUTSIDE, Cause::BinFolder);
        if !given.is_absolute() {
            return Err(not_owned());
        }
        if let Some(confined) = &places.confined
            && !resolved(given).is_some_and(|b| inside(&b, confined))
        {
            return Err(outside());
        }
        if creating && std::fs::symlink_metadata(given).is_err() {
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .unix_mode(0o755)
                .create(given);
        }
        if !os::without_links(given) {
            return Err(refusal(
                format!(
                    "{shown} goes through a link, so its launchers couldn't find their programs"
                ),
                Cause::BinFolder,
            ));
        }
        let real = std::fs::canonicalize(given).map_err(|_| not_owned())?;
        if let Some(confined) = &places.confined
            && !inside(&real, confined)
        {
            return Err(outside());
        }
        let meta = std::fs::metadata(&real).map_err(|_| not_owned())?;
        if !meta.is_dir() || !os::owned_folder(&real) {
            return Err(not_owned());
        }
        let shared = || {
            refusal(
                format!("{shown} is inside a folder other users can change"),
                Cause::BinShared,
            )
        };
        if os::others_can_write(&real) {
            return Err(shared());
        }
        for ancestor in real.ancestors().skip(1) {
            std::fs::metadata(ancestor).map_err(|_| not_owned())?;
            if !os::trusted_ancestor(ancestor) {
                return Err(shared());
            }
        }
        Ok(Bin {
            path: real,
            store: places.store.clone(),
        })
    }

    fn entry(&self, name: &str) -> PathBuf {
        self.path.join(os::launcher_file(name))
    }

    fn exists(&self, name: &str) -> Option<bool> {
        match std::fs::symlink_metadata(self.entry(name)) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }

    fn target_bytes(&self, name: &str) -> Option<Vec<u8>> {
        os::read_launcher(&self.entry(name), &self.store)
    }

    fn leads_nowhere(&self, name: &str) -> bool {
        self.target_bytes(name)
            .is_some_and(|target| !os::launcher_runs(&self.entry(name), &target, &self.store))
    }

    fn is_same_file(&self, name: &str, other: &Path) -> bool {
        os::same_file(&self.entry(name), other)
    }

    fn names(&self) -> Vec<String> {
        std::fs::read_dir(&self.path)
            .map(|dir| {
                dir.filter_map(|e| os::program_of(&e.ok()?.file_name().into_string().ok()?))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn create(&self, name: &str, target: &[u8]) -> bool {
        os::write_launcher(&self.entry(name), target, &self.store)
    }

    fn swap(&self, name: &str, existing: &[u8], target: &[u8]) -> Swapped {
        self.swap_after(name, existing, target, || {})
    }

    fn swap_after(
        &self,
        name: &str,
        existing: &[u8],
        target: &[u8],
        before_claim: impl FnOnce(),
    ) -> Swapped {
        self.swap_from(
            name,
            existing,
            &self.store,
            target,
            &self.store,
            before_claim,
        )
    }

    fn handed_off(&self, name: &str, plugin: &str, earlier: &Path) -> Option<Vec<u8>> {
        let old = os::read_launcher(&self.entry(name), earlier)?;
        is_launcher_path(&old, earlier, Some(plugin)).then_some(old)
    }

    fn swap_from(
        &self,
        name: &str,
        existing: &[u8],
        existing_store: &Path,
        target: &[u8],
        target_store: &Path,
        before_claim: impl FnOnce(),
    ) -> Swapped {
        let entry = self.entry(name);
        let hidden = format!(".{}.{}", os::launcher_file(name), unique_tag());
        let staged = self.path.join(&hidden);
        let claimed = self.path.join(format!("{hidden}.old"));
        if !os::write_launcher(&staged, target, target_store) {
            return Swapped::Failed;
        }
        let unstaged = |outcome| {
            let _ = std::fs::remove_file(&staged);
            outcome
        };
        before_claim();
        if std::fs::rename(&entry, &claimed).is_err() {
            return unstaged(match self.exists(name) {
                Some(false) => Swapped::Changed,
                _ => Swapped::Failed,
            });
        }
        if os::read_launcher(&claimed, existing_store).as_deref() != Some(existing) {
            if !moved_without_replacing(&claimed, &entry) {
                log::warn!(
                    "a launcher that changed while Ardia replaced it was kept as {}",
                    claimed.display()
                );
            }
            return unstaged(Swapped::Changed);
        }
        if moved_without_replacing(&staged, &entry) {
            let _ = std::fs::remove_file(&claimed);
            return Swapped::Done;
        }
        let taken = self.exists(name) == Some(true);
        if !moved_without_replacing(&claimed, &entry) {
            log::warn!(
                "couldn't put {} back after a launcher swap failed; kept as {}",
                entry.display(),
                claimed.display()
            );
        }
        unstaged(if taken {
            Swapped::Changed
        } else {
            Swapped::Failed
        })
    }

    fn remove_holding(&self, name: &str, expected: &[u8]) -> bool {
        let entry = self.entry(name);
        let claimed = self
            .path
            .join(format!(".{}.{}.old", os::launcher_file(name), unique_tag()));
        if !moved_without_replacing(&entry, &claimed) {
            return false;
        }
        if os::read_launcher(&claimed, &self.store).as_deref() == Some(expected) {
            return std::fs::remove_file(&claimed).is_ok();
        }
        if !moved_without_replacing(&claimed, &entry) {
            log::warn!(
                "a launcher that changed while Ardia removed it was kept as {}",
                claimed.display()
            );
        }
        false
    }

    fn links_into_store(&self, places: &Places) -> Vec<(String, Vec<u8>)> {
        self.names()
            .into_iter()
            .filter(|name| is_name(name))
            .filter_map(|name| {
                let target = self.target_bytes(&name)?;
                is_launcher_path(&target, &places.store, None).then_some((name, target))
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seen {
    Absent,
    Present(Vec<u8>),
    HandOff(Vec<u8>, PathBuf),
}

fn check_link(
    program: &Program,
    plugin: &str,
    places: &Places,
    bin: &Result<Bin, Refusal>,
    adoptable: Option<Adoptable<'_>>,
) -> Result<Seen, Refusal> {
    if !is_name(&program.name) {
        return Err(refusal(
            format!("{} isn't a program name", program.name),
            Cause::Name,
        ));
    }
    let bin = match bin {
        Ok(bin) => bin,
        Err(refused) => return Err(refused.clone()),
    };
    if let Some(hidden) = places
        .shadowable
        .iter()
        .filter_map(|dir| os::shadowed(dir, &program.name))
        .find(|hidden| !os::is_ardia_launcher(hidden))
    {
        return Err(refusal(
            format!(
                "{} would hide {}, so it isn't put on PATH",
                program.name,
                hidden.display()
            ),
            Cause::Shadowed,
        ));
    }
    if let Some(beside) = os::bin_shadow(&bin.path, &program.name) {
        return Err(refusal(
            format!(
                "{} is someone else's; remove it to use this one",
                beside.display()
            ),
            Cause::Taken,
        ));
    }
    let path = places.bin_dir.join(&program.name);
    let target = launcher::target(program, plugin, places);
    let Some(present) = bin.exists(&program.name) else {
        return Err(refusal(
            format!("{} couldn't be checked", path.display()),
            Cause::Io,
        ));
    };
    if !present {
        return Ok(Seen::Absent);
    }
    let taken = refusal(
        format!(
            "{} is someone else's; remove it to use this one",
            path.display()
        ),
        Cause::Taken,
    );
    if let Some(earlier) = places.handoff.as_deref()
        && let Some(old) = bin.handed_off(&program.name, plugin, earlier)
    {
        return Ok(Seen::HandOff(old, earlier.to_path_buf()));
    }
    let Some(existing) = bin.target_bytes(&program.name) else {
        return Err(taken);
    };
    let ours = existing == os::path_bytes(&target)
        || is_launcher_path(&existing, &places.store, Some(plugin))
        || adoptable.is_some_and(|a| {
            existing == os::path_bytes(a.launcher)
                && (!a.only_dead || bin.leads_nowhere(&program.name))
        })
        || (bin.leads_nowhere(&program.name) && is_launcher_path(&existing, &places.store, None))
        || bin.is_same_file(&program.name, &target);
    if ours {
        return Ok(Seen::Present(existing));
    }
    if let Some(other) = launcher_owner(&existing, &places.store) {
        return Err(refusal(
            format!(
                "{} comes from the {other} plugin; turn that one off to use this one",
                program.name
            ),
            Cause::OtherPlugin,
        ));
    }
    Err(taken)
}

fn link_one(
    program: &Program,
    plugin: &str,
    places: &Places,
    bin: &Result<Bin, Refusal>,
    adoptable: Option<Adoptable<'_>>,
) -> Result<LinkedOne, Refusal> {
    let seen = check_link(program, plugin, places, bin, adoptable)?;
    let Ok(bin) = bin else {
        return Ok(LinkedOne::Kept);
    };
    launcher::commit(bin, program, plugin, places, &seen)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LinkedOne {
    Kept,
    Written(Vec<u8>),
}

fn commit_link(
    bin: &Bin,
    name: &str,
    shown_in: &Path,
    target: &[u8],
    seen: &Seen,
) -> Result<LinkedOne, Refusal> {
    let shown = shown_in.join(name).display().to_string();
    let failed = refusal(format!("{shown} couldn't be linked"), Cause::Io);
    let changed = refusal(
        format!("{shown} changed while it was being linked; remove it to use this one"),
        Cause::Taken,
    );
    let now = bin.target_bytes(name);
    let written = || LinkedOne::Written(target.to_vec());
    match seen {
        Seen::Absent => {
            if bin.create(name, target) {
                Ok(written())
            } else if bin.exists(name) == Some(true) {
                Err(changed)
            } else {
                Err(failed)
            }
        }
        Seen::Present(_) if now.as_deref() == Some(target) => Ok(LinkedOne::Kept),
        Seen::Present(existing) if now.as_ref() != Some(existing) => Err(changed),
        Seen::Present(existing) => match bin.swap(name, existing, target) {
            Swapped::Done => Ok(written()),
            Swapped::Changed => Err(changed),
            Swapped::Failed => Err(failed),
        },
        Seen::HandOff(old, earlier) => {
            match bin.swap_from(name, old, earlier, target, &bin.store, || {}) {
                Swapped::Done => Ok(written()),
                Swapped::Changed => Err(changed),
                Swapped::Failed => Err(failed),
            }
        }
    }
}

fn put_back_launcher(
    bin: &Bin,
    name: &str,
    linked: &LinkedOne,
    before: Option<(&[u8], &Path)>,
) -> bool {
    let LinkedOne::Written(written) = linked else {
        return true;
    };
    match before {
        Some((before, before_store)) => {
            bin.swap_from(name, written, &bin.store, before, before_store, || {}) == Swapped::Done
        }
        None => bin.remove_holding(name, written),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Swapped {
    Done,
    Changed,
    Failed,
}

fn moved_without_replacing(from: &Path, to: &Path) -> bool {
    crate::library_actions::exclusive_rename_path(from, to)
}

fn unlink_others(plugin: &str, keeping: &BTreeSet<String>, places: &Places, bin: &Bin) {
    remove_still_held(bin, &owned_launchers(plugin, keeping, places, bin));
}

pub(crate) fn owned_launchers(
    plugin: &str,
    keeping: &BTreeSet<String>,
    places: &Places,
    bin: &Bin,
) -> Vec<(String, Vec<u8>)> {
    bin.links_into_store(places)
        .into_iter()
        .filter(|(name, target)| {
            !keeping.contains(name) && is_launcher_path(target, &places.store, Some(plugin))
        })
        .collect()
}

pub(crate) fn remove_still_held(bin: &Bin, stale: &[(String, Vec<u8>)]) {
    for (name, target) in stale {
        bin.remove_holding(name, target);
    }
}

fn read_manifest(folder: &Path) -> Option<String> {
    let path = folder.join(MANIFEST_FILE);
    let bytes =
        crate::opened_file::read_regular(&path, MANIFEST_LIMIT, crate::opened_file::Links::Refuse)?;
    String::from_utf8(bytes).ok()
}

fn local_program(folder: &Path, relative: &str) -> bool {
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return false;
    }
    let mut current = folder.to_path_buf();
    for part in path.components() {
        current.push(part);
        if std::fs::symlink_metadata(&current).is_ok_and(|m| m.file_type().is_symlink()) {
            return false;
        }
    }
    os::runnable_name(&current)
        && std::fs::symlink_metadata(&current).is_ok_and(|m| m.is_file() && os::executable(&m))
}

fn copy_tree(
    source: &Path,
    destination: &Path,
    relative: &str,
    pinned: Option<&Pinned>,
) -> Result<(), String> {
    let shown = |name: &str| {
        if relative.is_empty() {
            name.to_owned()
        } else {
            format!("{relative}/{name}")
        }
    };
    let here = if relative.is_empty() {
        "its folder"
    } else {
        relative
    };
    let mut names: Vec<String> = std::fs::read_dir(source)
        .map_err(|_| format!("{here} couldn't be read"))?
        .filter_map(|e| e.ok().map(|e| e.file_name()))
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let label = shown(&name);
        if name.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f) {
            return Err(format!("a name in {here} has control characters"));
        }
        if relative.is_empty() && RESERVED.contains(&name.to_lowercase().as_str()) {
            return Err(format!("{label} is reserved for Ardia"));
        }
        let from = source.join(&name);
        let meta =
            std::fs::symlink_metadata(&from).map_err(|_| format!("{label} couldn't be read"))?;
        if name == CACHES && meta.is_dir() {
            continue;
        }
        let to = destination.join(&name);
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{label} is a link; a plugin's programs may not contain links"
            ));
        } else if meta.is_dir() {
            std::fs::DirBuilder::new()
                .unix_mode(0o755)
                .create(&to)
                .map_err(|e| format!("{label} couldn't be copied ({e})"))?;
            copy_tree(&from, &to, &label, pinned)?;
        } else if meta.is_file() {
            let mut input = OpenOptions::new()
                .read(true)
                .open_flags(NO_FOLLOW | NO_WAIT)
                .open(&from)
                .map_err(|_| format!("{label} couldn't be read"))?;
            let opened = super::beneath::file_stamp(&input)
                .map_err(|_| format!("{label} couldn't be read"))?;
            if opened.kind != EntryKind::File {
                return Err(format!("{label} changed while it was copied"));
            }
            if os::link_count(&input) != Some(1) {
                return Err(format!(
                    "{label} is a hard link; a plugin's programs may not contain links"
                ));
            }
            let mode = (opened.stamp[8] as u32) & 0o755;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .unix_mode(mode)
                .open_flags(NO_FOLLOW)
                .open(&to)
                .map_err(|e| format!("{label} couldn't be copied ({e})"))?;
            match pinned {
                Some(pinned) => {
                    let untrusted =
                        || format!("{label} doesn't match the download this Ardia trusts");
                    let expected = pinned.file(&label).ok_or_else(untrusted)?;
                    if opened
                        .executable
                        .is_some_and(|executable| executable != expected.executable)
                    {
                        return Err(untrusted());
                    }
                    let mut hashed = PinnedHasher::new(&mut output, expected);
                    std::io::copy(&mut input, &mut hashed)
                        .map_err(|e| format!("{label} couldn't be copied ({e})"))?;
                    if !hashed.matched() {
                        return Err(untrusted());
                    }
                }
                None => {
                    std::io::copy(&mut input, &mut output)
                        .map_err(|e| format!("{label} couldn't be copied ({e})"))?;
                }
            }
            set_file_mode(&output, mode)
                .map_err(|e| format!("{label} couldn't be copied ({e})"))?;
        } else {
            return Err(format!("{label} isn't a file or a folder"));
        }
    }
    Ok(())
}

fn check_tree(folder: &Path, root: bool) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().all(|entry| {
        let name = entry.file_name();
        if root && RESERVED.contains(&name.to_string_lossy().as_ref()) {
            return true;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            return false;
        };
        if meta.is_dir() {
            check_tree(&entry.path(), false)
        } else {
            meta.is_file()
                && os::plain_mode(&meta)
                && OpenOptions::new()
                    .read(true)
                    .open_flags(NO_FOLLOW | NO_WAIT)
                    .open(entry.path())
                    .ok()
                    .and_then(|file| os::link_count(&file))
                    == Some(1)
        }
    })
}

fn pinned_file_matches(path: &Path, pinned: &super::official::PinnedFile) -> bool {
    use sha2::Digest;
    let Ok(mut input) = OpenOptions::new()
        .read(true)
        .open_flags(NO_FOLLOW | NO_WAIT)
        .open(path)
    else {
        return false;
    };
    let Ok(opened) = super::beneath::file_stamp(&input) else {
        return false;
    };
    if opened.kind != EntryKind::File
        || os::link_count(&input) != Some(1)
        || opened
            .executable
            .is_some_and(|executable| executable != pinned.executable)
    {
        return false;
    }
    let mut hasher = sha2::Sha256::new();
    if std::io::copy(&mut input, &mut hasher).is_err() {
        return false;
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        == pinned.digest
}

fn matches_pinned(folder: &Path, pinned: &super::official::Pinned) -> bool {
    fn walk(
        dir: &Path,
        relative: &str,
        pinned: &super::official::Pinned,
        seen: &mut usize,
    ) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                return false;
            };
            if relative.is_empty() && RESERVED.contains(&name.as_str()) {
                continue;
            }
            let label = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                return false;
            };
            if meta.is_dir() {
                if !walk(&entry.path(), &label, pinned, seen) {
                    return false;
                }
            } else if let Some(expected) = pinned.file(&label) {
                if !pinned_file_matches(&entry.path(), expected) {
                    return false;
                }
                *seen += 1;
            } else {
                return false;
            }
        }
        true
    }
    let mut seen = 0;
    let expected = pinned
        .files()
        .filter(|(path, _)| !path.split('/').any(|part| part == CACHES))
        .count();
    walk(folder, "", pinned, &mut seen) && seen == expected
}

fn holds_approved(folder: &Path, folder_id: &str, approved: &str, programs: &[Program]) -> bool {
    is_real_folder(folder)
        && read_manifest(folder).is_some_and(|text| approval_hash(&text, folder_id) == approved)
        && check_tree(folder, true)
        && programs.iter().all(|p| local_program(folder, &p.path))
}

fn leases_ready(version_folder: &Path) -> bool {
    let leases = version_folder.join(LEASES);
    match std::fs::symlink_metadata(&leases) {
        Ok(_) => is_real_folder(&leases),
        Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new()
                .unix_mode(0o700)
                .create(&leases)
                .is_ok()
        }
        Err(_) => false,
    }
}

fn seal_keeping_root(root: &Path) -> bool {
    fn walk(path: &Path, is_root: bool) -> bool {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
        if meta.is_dir() {
            let Ok(entries) = std::fs::read_dir(path) else {
                return false;
            };
            for entry in entries.flatten() {
                if !walk(&entry.path(), false) {
                    return false;
                }
            }
        }
        if is_root {
            return true;
        }
        let mode = if meta.is_dir() || mode_of(&meta) & 0o111 != 0 {
            0o555
        } else {
            0o444
        };
        set_mode(path, mode).is_ok()
    }
    walk(root, true)
}

fn official_pinned(
    folder: &Path,
    folder_id: &str,
) -> Result<Option<std::sync::Arc<Pinned>>, String> {
    let Some(sha) = super::official::sha_of_folder_id(folder_id) else {
        return Ok(None);
    };
    let untrusted = || "its copy doesn't match the download this Ardia trusts".to_owned();
    let plugin = folder.parent().ok_or_else(untrusted)?;
    let name = plugin
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(untrusted)?;
    let root = plugin.parent().ok_or_else(untrusted)?;
    let copy = super::official::Store::new(root.to_path_buf())
        .pinned_copy(name, sha)
        .map_err(|_| untrusted())?;
    (copy.path == folder)
        .then_some(Some(copy.pinned))
        .ok_or_else(untrusted)
}

fn stage(
    folder: &Path,
    plugin_store: &Path,
    folder_id: &str,
    approved: &str,
    programs: &[Program],
    pinned: Option<&Pinned>,
) -> Result<PathBuf, String> {
    let staged = plugin_store.join(format!(".stage-{}", unique_tag()));
    std::fs::DirBuilder::new()
        .unix_mode(0o755)
        .create(&staged)
        .map_err(|_| "its programs couldn't be staged".to_owned())?;
    let refuse = |reason: String| {
        discard(&staged);
        Err(reason)
    };
    if let Err(problem) = copy_tree(folder, &staged, "", pinned) {
        return refuse(problem);
    }
    if read_manifest(&staged).is_none_or(|text| approval_hash(&text, folder_id) != approved) {
        return refuse("its plugin.json changed since you approved it".into());
    }
    if let Some(program) = programs.iter().find(|p| !local_program(&staged, &p.path)) {
        return refuse(format!(
            "its program {} isn't an executable file in its folder",
            program.path
        ));
    }
    if !seal_keeping_root(&staged) {
        return refuse("its programs couldn't be made read-only".into());
    }
    if std::fs::DirBuilder::new()
        .unix_mode(0o700)
        .create(staged.join(LEASES))
        .is_err()
    {
        return refuse("its programs' lease folder couldn't be made".into());
    }
    Ok(staged)
}

pub(super) fn is_leased(version_folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(version_folder.join(LEASES)) else {
        return false;
    };
    let mut live = false;
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|p| *p > 0)
        else {
            continue;
        };
        let holder = super::os_fs::holder_in(&entry.path(), pid);
        if holder.is_some_and(|token| super::os_fs::holder_still_running(pid, token.as_deref())) {
            live = true;
        } else {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    live
}

fn older_than(path: &Path, seconds: u64) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        now.saturating_sub(modified_secs(&m)) > seconds
    })
}

fn sweep_locked(plugin: &str, places: &Places, keep_current: bool) {
    let plugin_store = places.plugin_store(plugin);
    let Ok(entries) = std::fs::read_dir(&plugin_store) else {
        return;
    };
    let mut keep = BTreeSet::new();
    if keep_current {
        for link in [CURRENT, PREVIOUS] {
            if let Some(target) = link_target(&plugin_store.join(link)) {
                keep.insert(target);
            }
        }
    }
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name == CURRENT || name == PREVIOUS || keep.contains(&name) || name.ends_with(".lock") {
            continue;
        }
        let path = entry.path();
        if name.starts_with(".stage-") || name.starts_with(".trash-") {
            if name.starts_with(".trash-") || older_than(&path, STALE_SECONDS) {
                discard(&path);
            }
            continue;
        }
        if is_real_folder(&path) && !is_leased(&path) {
            discard(&path);
        }
    }
}

pub fn install(
    plugin: &str,
    folder: &Path,
    folder_id: &str,
    approved: &str,
    version: Option<&str>,
    programs: &[Program],
    places: &Places,
) -> Result<Linked, String> {
    install_adopting(
        plugin, folder, folder_id, approved, version, programs, places, None, None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn install_adopting(
    plugin: &str,
    folder: &Path,
    folder_id: &str,
    approved: &str,
    version: Option<&str>,
    programs: &[Program],
    places: &Places,
    adoption: Option<&LegacyInstall>,
    trusted: Option<std::sync::Arc<Pinned>>,
) -> Result<Linked, String> {
    let Some(_held) = plugin_lock(places, plugin) else {
        return Err("its program folder couldn't be locked".into());
    };
    if let Some(program) = programs.iter().find(|p| !os::launchable_path(&p.path)) {
        return Err(format!(
            "its program {} can't be launched on Windows: use ASCII names without % \" ^ & | < > ! or : in its path",
            program.path
        ));
    }
    let store_shown = places.plugin_store(plugin).display().to_string();
    let Some(plugin_store) = real_folder(&places.plugin_store(plugin)) else {
        return Err(format!(
            "its program folder ({store_shown}) isn't a folder you own"
        ));
    };
    if !private_folder(&places.store) {
        return Err(format!(
            "its program folder ({store_shown}) is inside a folder other users can change"
        ));
    }
    let base = version_folder_name(version, approved);
    let mut reusable = vec![base.clone()];
    let mut rebuilt: Vec<String> = std::fs::read_dir(&plugin_store)
        .map(|dir| {
            dir.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| n.starts_with(&format!("{base}-r")))
                .collect()
        })
        .unwrap_or_default();
    rebuilt.sort();
    reusable.extend(rebuilt);
    let pinned = match trusted {
        Some(pinned) => Some(pinned),
        None => official_pinned(folder, folder_id)?,
    };
    let name = match reusable.iter().find(|n| {
        let candidate = plugin_store.join(n);
        if !holds_approved(&candidate, folder_id, approved, programs) || !leases_ready(&candidate) {
            return false;
        }
        let matches = pinned
            .as_deref()
            .is_none_or(|pinned| matches_pinned(&candidate, pinned));
        if !matches {
            ardia_telemetry::counts::count("plugin_official_programs_mismatched");
        }
        matches
    }) {
        Some(found) => found.clone(),
        None => {
            let name = if std::fs::symlink_metadata(plugin_store.join(&base)).is_ok() {
                format!(
                    "{base}-r{}",
                    &uuid::Uuid::new_v4().simple().to_string()[..7]
                )
            } else {
                base
            };
            let staged = stage(
                folder,
                &plugin_store,
                folder_id,
                approved,
                programs,
                pinned.as_deref(),
            )?;
            let target = plugin_store.join(&name);
            if std::fs::symlink_metadata(&target).is_ok()
                || std::fs::rename(&staged, &target).is_err()
            {
                discard(&staged);
                return Err("its programs couldn't be put in place".into());
            }
            name
        }
    };
    let managed = plugin_store.join(CURRENT);
    let legacy = adoption.map(|entry| legacy_install::lock(entry, &managed));
    if legacy.as_ref().is_some_and(|l| l.outcome == Adoption::Busy) {
        return Ok(Linked {
            version: name,
            linked: Vec::new(),
            refused: BTreeMap::new(),
            kept: None,
            adoption: Adoption::Busy,
        });
    }
    let launcher = adoption.map(LegacyInstall::launcher);
    let adoptable = |program: &Program| -> Option<Adoptable<'_>> {
        adoption.filter(|e| e.program == program.name)?;
        let legacy = legacy.as_ref()?;
        let launcher = launcher.as_deref()?;
        if legacy.held() {
            Some(Adoptable {
                launcher,
                only_dead: false,
            })
        } else if legacy.outcome == Adoption::None {
            Some(Adoptable {
                launcher,
                only_dead: true,
            })
        } else {
            None
        }
    };
    let before = link_target(&plugin_store.join(CURRENT));
    let replacing = before
        .as_ref()
        .is_some_and(|b| *b != name && is_real_folder(&plugin_store.join(b)));
    let Some(_bin_held) = bin_lock(places) else {
        let refused = programs
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    refusal(
                        format!("{} couldn't be locked", places.bin_dir.display()),
                        Cause::Busy,
                    ),
                )
            })
            .collect();
        return Ok(Linked {
            version: name,
            linked: Vec::new(),
            refused,
            kept: if replacing { before } else { None },
            adoption: Adoption::None,
        });
    };
    let bin = Bin::open(places, true);
    if replacing {
        let held: BTreeMap<String, Refusal> = programs
            .iter()
            .filter_map(|p| {
                check_link(p, plugin, places, &bin, adoptable(p))
                    .err()
                    .map(|r| (p.name.clone(), r))
            })
            .collect();
        if !held.is_empty() {
            return Ok(Linked {
                version: name,
                linked: Vec::new(),
                refused: held,
                kept: before,
                adoption: Adoption::None,
            });
        }
    }
    let snapshot: BTreeMap<String, Option<(Vec<u8>, PathBuf)>> = programs
        .iter()
        .map(|p| {
            let prior = bin.as_ref().ok().and_then(|b| {
                b.target_bytes(&p.name)
                    .map(|target| (target, places.store.clone()))
                    .or_else(|| {
                        places.handoff.as_deref().and_then(|earlier| {
                            b.handed_off(&p.name, plugin, earlier)
                                .map(|old| (old, earlier.to_path_buf()))
                        })
                    })
            });
            (p.name.clone(), prior)
        })
        .collect();
    if !swap_link(&plugin_store, CURRENT, &name) {
        return Err("its programs couldn't be switched to the new version".into());
    }
    let mut linked = Vec::new();
    let mut refused = BTreeMap::new();
    for program in programs {
        match link_one(program, plugin, places, &bin, adoptable(program)) {
            Err(problem) => {
                refused.insert(program.name.clone(), problem);
            }
            Ok(done) => linked.push((program.name.clone(), done)),
        }
    }
    if replacing && !refused.is_empty() {
        let before = before.unwrap_or_default();
        let mut restored = swap_link(&plugin_store, CURRENT, &before);
        for (program, done) in &linked {
            let earlier = snapshot.get(program).and_then(Option::as_ref);
            let put_back = match &bin {
                Ok(bin) => put_back_launcher(
                    bin,
                    program,
                    done,
                    earlier.map(|(bytes, store)| (bytes.as_slice(), store.as_path())),
                ),
                Err(_) => *done == LinkedOne::Kept,
            };
            if !put_back {
                restored = false;
            }
        }
        if !restored {
            let first = refused
                .values()
                .next()
                .map_or("a program was refused".to_owned(), |r| r.reason.clone());
            return Err(format!(
                "{first}, and the earlier version couldn't be put back on PATH"
            ));
        }
        return Ok(Linked {
            version: name,
            linked: Vec::new(),
            refused,
            kept: Some(before),
            adoption: Adoption::None,
        });
    }
    if let Some(before) = before.filter(|b| *b != name) {
        swap_link(&plugin_store, PREVIOUS, &before);
    }
    if let Ok(bin) = &bin {
        let keeping = programs.iter().map(|p| p.name.clone()).collect();
        unlink_others(plugin, &keeping, places, bin);
    }
    sweep_locked(plugin, places, true);
    let linked: Vec<String> = linked.into_iter().map(|(name, _)| name).collect();
    let mut adopted = match &legacy {
        Some(l) if l.outcome == Adoption::Failed => Adoption::Failed,
        _ => Adoption::None,
    };
    if let (Some(held), Some(entry)) = (&legacy, adoption)
        && held.held()
        && linked.contains(&entry.program)
    {
        adopted = legacy_install::adopt_locked(held, entry, &managed);
    }
    Ok(Linked {
        version: name,
        linked,
        refused,
        kept: None,
        adoption: adopted,
    })
}

fn unlink_plugin(plugin: &str, places: &Places) {
    if let Some(_bin_held) = bin_lock(places)
        && let Ok(bin) = Bin::open(places, false)
    {
        unlink_others(plugin, &BTreeSet::new(), places, &bin);
    }
}

fn withdraw_locked(plugin: &str, places: &Places) {
    unlink_plugin(plugin, places);
    let plugin_store = places.plugin_store(plugin);
    if !is_real_folder(&plugin_store) {
        return;
    }
    #[cfg(target_os = "linux")]
    if plugin == "cli" {
        pointer::remove(&plugin_store, launcher::BROWSER);
    }
    for link in [CURRENT, PREVIOUS] {
        pointer::remove(&plugin_store, link);
    }
    sweep_locked(plugin, places, false);
}

pub fn withdraw(plugin: &str, places: &Places, keep_copy: bool) {
    let Some(_held) = plugin_lock(places, plugin) else {
        return;
    };
    if keep_copy {
        unlink_plugin(plugin, places);
        return;
    }
    withdraw_locked(plugin, places);
}

pub fn remove(plugin: &str, places: &Places) -> bool {
    let Some(_held) = plugin_lock(places, plugin) else {
        return false;
    };
    withdraw_locked(plugin, places);
    let plugin_store = places.plugin_store(plugin);
    if !is_real_folder(&plugin_store) {
        return true;
    }
    let left_only_hidden = std::fs::read_dir(&plugin_store).is_ok_and(|dir| {
        dir.flatten()
            .all(|e| e.file_name().to_string_lossy().starts_with('.'))
    });
    if !left_only_hidden {
        return false;
    }
    discard(&plugin_store);
    true
}

pub fn withdraw_all_but(
    active: &BTreeSet<String>,
    places: &Places,
    keeping_copies: &BTreeSet<String>,
) {
    if let Some(_bin_held) = bin_lock(places)
        && let Ok(bin) = Bin::open(places, false)
    {
        let stale: Vec<(String, Vec<u8>)> = bin
            .links_into_store(places)
            .into_iter()
            .filter(|(_, target)| {
                launcher_owner(target, &places.store).is_some_and(|owner| !active.contains(&owner))
            })
            .collect();
        remove_still_held(&bin, &stale);
    }
    let plugins: Vec<String> = std::fs::read_dir(&places.store)
        .map(|dir| {
            dir.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| is_plugin_id(&places.store, n) && !active.contains(n))
                .collect()
        })
        .unwrap_or_default();
    for plugin in plugins {
        if is_real_folder(&places.plugin_store(&plugin)) {
            withdraw(&plugin, places, keeping_copies.contains(&plugin));
        }
    }
}

mod launcher;
mod os;

#[cfg(test)]
pub mod tests;
