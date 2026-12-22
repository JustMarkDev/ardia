use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use super::discovery::read_manifest_text;
use super::grants::GRANTS_FOLDER;
use super::manifest::{self, ManifestV3};
use crate::plugins::folders::PinEntry;
use crate::plugins::official::{
    self as legacy, CANCELLED, Download, Limits, Pinned, discard, snapshot, tree_pinned,
    unpack_pinned,
};
pub use crate::plugins::official::{TreeStamp, tree_stamp};

#[path = "official_interrupted.rs"]
pub mod interrupted;

use interrupted::{parked_path, step};

pub const RECEIPTS_FILE: &str = "official.json";
pub const MAX_RECEIPTS_BYTES: u64 = 64 * 1024;
pub const NOT_IN_CATALOG: &str = "Ardia's catalog has no official plugin by that name";
pub const NOT_FOR_PLATFORM: &str = "Ardia's catalog has no download of it for this computer";
pub const FOLDER_TAKEN: &str = "a plugin folder by that name is already there and isn't Ardia's official copy, so it was left alone";
pub const TAMPERED_OFFICIAL: &str = "its official copy changed after Ardia installed it, so it won't run; reinstall it from Settings › Plugins";
pub const NOT_OURS: &str = "isn't an official plugin Ardia installed";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Receipt {
    pub sha256: String,
    pub version: String,
    pub digest: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    plugins: BTreeMap<String, Receipt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub version: String,
    pub previous: Option<String>,
    pub folder: PathBuf,
}

pub fn receipts_path(data_dir: &Path) -> PathBuf {
    data_dir.join(GRANTS_FOLDER).join(RECEIPTS_FILE)
}

fn load_receipts(data_dir: &Path) -> Result<BTreeMap<String, Receipt>, String> {
    #[cfg(test)]
    held_reads::pass(data_dir);
    let text = match crate::plugins::folders::read_regular_capped(
        &receipts_path(data_dir),
        MAX_RECEIPTS_BYTES,
    ) {
        Ok(text) => text,
        Err(crate::plugins::folders::ReadProblem::Missing) => return Ok(BTreeMap::new()),
        Err(_) => return Err("Ardia couldn't read its official plugin receipts".to_owned()),
    };
    let stored: Stored = serde_json::from_str(&text)
        .map_err(|error| format!("Ardia's official plugin receipts are unreadable ({error})"))?;
    Ok(stored
        .plugins
        .into_iter()
        .filter(|(name, receipt)| manifest::valid_id(name) && legacy::is_sha(&receipt.sha256))
        .collect())
}

pub fn read_receipts(data_dir: &Path) -> BTreeMap<String, Receipt> {
    load_receipts(data_dir).unwrap_or_default()
}

fn write_receipts(data_dir: &Path, plugins: BTreeMap<String, Receipt>) -> Result<(), String> {
    let path = receipts_path(data_dir);
    let stored = Stored {
        version: 1,
        plugins,
    };
    serde_json::to_vec_pretty(&stored)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            ardia_fs::durable::replace(&path, &bytes, ardia_fs::durable::Options::PLAIN)
        })
        .map_err(|error| format!("Ardia couldn't record its official plugin copy ({error})"))
}

pub fn forget_receipt(data_dir: &Path, name: &str) -> Result<bool, String> {
    let mut receipts = load_receipts(data_dir)?;
    if receipts.remove(name).is_none() {
        return Ok(false);
    }
    write_receipts(data_dir, receipts).map(|()| true)
}

pub fn entry<'a>(catalog: &'a [PinEntry], name: &str) -> Option<&'a PinEntry> {
    catalog.iter().find(|entry| entry.name == name)
}

pub fn trusted_copy(
    catalog: &[PinEntry],
    receipts: &BTreeMap<String, Receipt>,
    id: &str,
    dir: &Path,
) -> Option<Arc<Pinned>> {
    let receipt = receipts.get(id)?;
    entry(catalog, id)?;
    if dir.file_name()? != id {
        return None;
    }
    let pinned = tree_pinned(dir)?;
    (pinned.payload() == receipt.digest).then(|| Arc::new(pinned))
}

pub fn intact_receipt(receipt: &Receipt, id: &str, dir: &Path) -> bool {
    dir.file_name().is_some_and(|name| name == id) && matches_receipt(receipt, dir)
}

fn matches_receipt(receipt: &Receipt, dir: &Path) -> bool {
    tree_pinned(dir).is_some_and(|pinned| pinned.payload() == receipt.digest)
}

pub fn verified_manifest(
    catalog: &[PinEntry],
    receipts: &BTreeMap<String, Receipt>,
    id: &str,
    dir: &Path,
) -> Option<ManifestV3> {
    verified_copy(catalog, receipts, id, dir).map(|(manifest, _)| manifest)
}

pub fn verified_copy(
    catalog: &[PinEntry],
    receipts: &BTreeMap<String, Receipt>,
    id: &str,
    dir: &Path,
) -> Option<(ManifestV3, Arc<Pinned>)> {
    let pinned = trusted_copy(catalog, receipts, id, dir)?;
    let text = read_manifest_text(dir)?;
    if !pinned.matches(manifest::MANIFEST_FILE, text.as_bytes()) {
        return None;
    }
    let parsed = manifest::parse(&text).ok()?;
    (parsed.id == id).then_some((parsed, pinned))
}

pub fn verified(
    catalog: &[PinEntry],
    receipts: &BTreeMap<String, Receipt>,
    root: &Path,
    id: &str,
    dir: &Path,
) -> bool {
    dir == root.join(id) && trusted_copy(catalog, receipts, id, dir).is_some()
}

pub fn up_to_date(catalog: &[PinEntry], receipts: &BTreeMap<String, Receipt>, name: &str) -> bool {
    entry(catalog, name)
        .zip(receipts.get(name))
        .is_some_and(|(entry, receipt)| entry.sha256 == receipt.sha256)
}

fn unique_tag() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple())
}

fn scratch_in(data_dir: &Path) -> Result<PathBuf, String> {
    let scratch = data_dir
        .join(GRANTS_FOLDER)
        .join(format!(".official-{}", unique_tag()));
    std::fs::create_dir_all(&scratch)
        .map_err(|error| format!("its download folder couldn't be made ({error})"))?;
    Ok(scratch)
}

fn checked_manifest(bytes: &[u8], name: &str) -> Result<ManifestV3, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "its plugin.json can't be read")?;
    if !manifest::declares_v3(text) {
        return Err("it isn't a manifest 3 plugin".into());
    }
    let parsed = manifest::parse(text).map_err(|problems| problems.join("; "))?;
    if parsed.id != name {
        return Err(format!("its plugin.json names {}, not {name}", parsed.id));
    }
    Ok(parsed)
}

fn place_first(stage: &Path, target: &Path) -> Result<(), String> {
    if crate::library_actions::exclusive_rename_path(stage, target) {
        return Ok(());
    }
    Err(if std::fs::symlink_metadata(target).is_ok() {
        FOLDER_TAKEN.to_owned()
    } else {
        "the new copy couldn't be put in place".to_owned()
    })
}

fn swap_in(stage: &Path, target: &Path) -> Result<Option<PathBuf>, String> {
    let parked = parked_path(target);
    let had = std::fs::symlink_metadata(target).is_ok();
    if had {
        step(|| std::fs::rename(target, &parked))
            .map_err(|error| format!("the earlier copy couldn't be moved aside ({error})"))?;
    }
    if let Err(error) = step(|| std::fs::rename(stage, target)) {
        if had {
            let _ = step(|| std::fs::rename(&parked, target));
        }
        return Err(format!("the new copy couldn't be put in place ({error})"));
    }
    Ok(had.then_some(parked))
}

fn swap_back(target: &Path, parked: Option<PathBuf>) {
    step(|| discard(target));
    if let Some(parked) = parked {
        let _ = step(|| std::fs::rename(parked, target));
    }
}

pub struct Package<'a> {
    pub data_dir: &'a Path,
    pub root: &'a Path,
    pub entry: &'a PinEntry,
    pub limits: Limits,
    pub cancel: Arc<AtomicBool>,
}

impl Package<'_> {
    fn go_on(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.to_owned());
        }
        Ok(())
    }
}

pub fn install_archive(package: &Package<'_>, archive: &Path) -> Result<Installed, String> {
    let scratch = scratch_in(package.data_dir)?;
    let outcome = install_with_scratch(package, archive, &scratch);
    discard(&scratch);
    outcome
}

fn install_with_scratch(
    package: &Package<'_>,
    archive: &Path,
    scratch: &Path,
) -> Result<Installed, String> {
    let entry = package.entry;
    let held =
        snapshot(archive, scratch, &package.limits).ok_or("the download couldn't be read")?;
    if held.sha != entry.sha256 {
        ardia_telemetry::counts::count("plugin_v3_official_refused");
        return Err(format!(
            "the download doesn't match the copy Ardia's catalog pins (SHA-256 {}…, not {}…)",
            &held.sha[..12],
            &entry.sha256[..12.min(entry.sha256.len())]
        ));
    }
    package.go_on()?;
    let mut receipts = load_receipts(package.data_dir)?;
    let previous = receipts
        .get(&entry.name)
        .map(|receipt| receipt.version.clone());
    let target = package.root.join(&entry.name);
    let present = std::fs::symlink_metadata(&target).is_ok();
    let recovering = present && previous.is_none();
    std::fs::create_dir_all(package.root)
        .map_err(|error| format!("the plugins folder couldn't be made ({error})"))?;
    let stage = package
        .root
        .join(format!(".{}.staging-{}", entry.name, unique_tag()));
    let mut file = held.file;
    let staged = std::fs::create_dir(&stage)
        .map_err(|error| format!("its folder couldn't be made ({error})"))
        .and_then(|()| {
            unpack_pinned(
                &mut file,
                &entry.name,
                &stage,
                scratch,
                &package.limits,
                &|| package.cancel.load(Ordering::Acquire),
            )
        })
        .and_then(|found| {
            let parsed = checked_manifest(&found.manifest, &entry.name)?;
            package.go_on()?;
            Ok((parsed, found.pinned))
        });
    let placed = staged.and_then(|(parsed, pinned)| {
        let parked = if recovering {
            if tree_pinned(&target).as_ref() != Some(&pinned) {
                return Err(FOLDER_TAKEN.into());
            }
            package.go_on()?;
            discard(&stage);
            None
        } else if present {
            swap_in(&stage, &target)?
        } else {
            step(|| place_first(&stage, &target))?;
            None
        };
        Ok((parsed, pinned, parked))
    });
    let (parsed, pinned, parked) = placed.inspect_err(|_| discard(&stage))?;
    receipts.insert(
        entry.name.clone(),
        Receipt {
            sha256: held.sha,
            version: parsed.version.clone(),
            digest: pinned.payload().to_owned(),
        },
    );
    if let Err(problem) = step(|| write_receipts(package.data_dir, receipts)) {
        if !recovering {
            swap_back(&target, parked);
        }
        return Err(problem);
    }
    if let Some(parked) = parked {
        step(|| discard(&parked));
    }
    ardia_telemetry::counts::count("plugin_v3_official_installed");
    Ok(Installed {
        name: entry.name.clone(),
        version: parsed.version,
        previous,
        folder: target,
    })
}

pub struct Downloaded {
    scratch: PathBuf,
    pub archive: PathBuf,
}

impl Drop for Downloaded {
    fn drop(&mut self) {
        discard(&self.scratch);
    }
}

pub fn download(package: &Package<'_>, transport: &dyn Download) -> Result<Downloaded, String> {
    let entry = package.entry;
    let (Some(url), Some(file)) = (entry.url.as_deref(), entry.file.as_deref()) else {
        return Err(NOT_FOR_PLATFORM.into());
    };
    package.go_on()?;
    let scratch = scratch_in(package.data_dir)?;
    let downloaded = Downloaded {
        archive: scratch.join(file),
        scratch,
    };
    let fetched = transport.download(
        url,
        &downloaded.archive,
        &package.cancel,
        &mut |_, _| {},
        &package.limits,
    );
    package.go_on()?;
    fetched.map_err(|failure| failure.detail)?;
    Ok(downloaded)
}

#[cfg(test)]
pub(super) mod held_reads {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use parking_lot::Mutex;

    type Gate = Arc<dyn Fn() + Send + Sync>;

    static GATES: Mutex<BTreeMap<PathBuf, Gate>> = Mutex::new(BTreeMap::new());

    pub struct Held(PathBuf);

    impl Drop for Held {
        fn drop(&mut self) {
            GATES.lock().remove(&self.0);
        }
    }

    pub fn hold(data_dir: &Path, gate: impl Fn() + Send + Sync + 'static) -> Held {
        GATES.lock().insert(data_dir.to_owned(), Arc::new(gate));
        Held(data_dir.to_owned())
    }

    pub fn pass(data_dir: &Path) {
        let gate = GATES.lock().get(data_dir).cloned();
        if let Some(gate) = gate {
            gate();
        }
    }
}

#[cfg(all(test, unix))]
#[path = "official_tests.rs"]
pub(super) mod tests;
