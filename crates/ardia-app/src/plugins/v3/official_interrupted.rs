use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Receipt, intact_receipt, matches_receipt, read_receipts, swap_in, unique_tag};
use crate::plugins::os_fs::is_real_folder;
use crate::plugins::v3::manifest::valid_id;

const PARKED: &str = ".previous-";

pub(super) fn step<T>(change: impl FnOnce() -> T) -> T {
    #[cfg(test)]
    stops::pass();
    let done = change();
    #[cfg(test)]
    stops::pass();
    done
}

pub(super) fn parked_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("plugin");
    target.with_file_name(format!(".{name}{PARKED}{}", unique_tag()))
}

fn parked_plugin(leaf: &str) -> Option<&str> {
    let (name, tag) = leaf.strip_prefix('.')?.split_once(PARKED)?;
    let (process, unique) = tag.split_once('-')?;
    let tagged = process.parse::<u32>().is_ok()
        && process.bytes().all(|byte| byte.is_ascii_digit())
        && unique.len() == 32
        && unique
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    (tagged && valid_id(name)).then_some(name)
}

fn parked_copies(root: &Path) -> BTreeMap<String, Vec<PathBuf>> {
    let mut parked: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return parked;
    };
    for entry in entries.filter_map(Result::ok) {
        let leaf = entry.file_name();
        let Some(name) = leaf.to_str().and_then(parked_plugin) else {
            continue;
        };
        let path = entry.path();
        if is_real_folder(&path) {
            parked.entry(name.to_owned()).or_default().push(path);
        }
    }
    parked
}

pub fn repair(data_dir: &Path, root: &Path) {
    let parked = parked_copies(root);
    if parked.is_empty() {
        return;
    }
    let receipts = read_receipts(data_dir);
    for (name, copies) in parked {
        if let Some(receipt) = receipts.get(&name) {
            repair_one(receipt, &name, &root.join(&name), copies);
        }
    }
}

fn repair_one(receipt: &Receipt, name: &str, target: &Path, mut copies: Vec<PathBuf>) {
    if !intact_receipt(receipt, name, target) {
        if std::fs::symlink_metadata(target).is_ok() && !is_real_folder(target) {
            return;
        }
        let Some(at) = copies
            .iter()
            .position(|copy| matches_receipt(receipt, copy))
        else {
            return;
        };
        match swap_in(&copies.remove(at), target) {
            Ok(displaced) => copies.extend(displaced),
            Err(problem) => {
                log::warn!(target: "ardia_app::plugins::v3", "{name}'s update was interrupted and its earlier copy couldn't be put back: {problem}");
                return;
            }
        }
        if !intact_receipt(receipt, name, target) {
            return;
        }
        log::info!(target: "ardia_app::plugins::v3", "{name}'s update was interrupted, so its earlier copy was put back");
    }
    for copy in copies {
        if let Err(problem) = step(|| std::fs::remove_dir_all(&copy)) {
            log::warn!(target: "ardia_app::plugins::v3", "a leftover copy of {name} couldn't be removed: {problem}");
        }
    }
}

#[cfg(test)]
pub(super) mod stops {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

    struct Crash;

    thread_local! {
        static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub fn pass() {
        match LEFT.get() {
            Some(0) => {
                LEFT.set(None);
                resume_unwind(Box::new(Crash));
            }
            Some(left) => LEFT.set(Some(left - 1)),
            None => {}
        }
    }

    pub fn crashes_at(stop: usize, run: impl FnOnce()) -> bool {
        LEFT.set(Some(stop));
        let ended = catch_unwind(AssertUnwindSafe(run));
        LEFT.set(None);
        match ended {
            Ok(()) => false,
            Err(cause) if cause.is::<Crash>() => true,
            Err(cause) => resume_unwind(cause),
        }
    }
}

#[cfg(test)]
#[path = "official_interrupted_tests.rs"]
mod tests;
