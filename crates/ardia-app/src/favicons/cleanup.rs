use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime};

use ardia_state::BrowserState;
use futures::channel::oneshot;

use super::{DISK_ICON_TTL, DiskCache, DiskMessage, disk_name};
use crate::counted::Counted;

#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    static CLEARS_ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) struct DiskClear {
    listed: Option<Arc<BrowserState>>,
    answer: oneshot::Sender<bool>,
}

pub fn prune_disk(dir: &Path, budget: u64, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut icons: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_icon = path
            .extension()
            .is_some_and(|ext| ext == "icon" || ext == "partial");
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !is_icon || !meta.is_file() {
            continue;
        }
        let at = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let expired = now.duration_since(at).unwrap_or(Duration::ZERO) >= DISK_ICON_TTL;
        if expired {
            let _ = std::fs::remove_file(&path);
        } else {
            icons.push((at, meta.len(), path));
        }
    }
    let mut used: u64 = icons.iter().map(|(_, size, _)| size).sum();
    icons.sort_by_key(|(at, _, _)| *at);
    for (_, size, path) in icons {
        if used <= budget {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            used = used.saturating_sub(size);
        }
    }
}

fn is_cache_file_name(name: &str) -> bool {
    name.strip_suffix(".partial")
        .unwrap_or(name)
        .strip_suffix(".icon")
        .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn removed(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn listed_icons(state: &BrowserState) -> impl Iterator<Item = &str> {
    let tabs = state
        .tabs
        .values()
        .filter(|tab| !tab.is_incognito())
        .flat_map(|tab| {
            let pinned = tab.pinned_favicon.as_ref();
            [
                tab.favicon.as_deref(),
                pinned.and_then(|pinned| pinned.icon.as_deref()),
            ]
        });
    let bookmarks = state.bookmarks.values().flat_map(|tree| tree.rows());
    let history = state.history.values().flat_map(|history| history.rows());
    tabs.chain(bookmarks.chain(history).map(|row| row.favicon))
        .flatten()
}

#[cfg_attr(debug_assertions, track_caller)]
pub(super) fn clear_disk(dir: &Path, kept: &HashSet<String>) -> io::Result<()> {
    ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(io::ErrorKind::NotADirectory.into()),
        Err(problem) => return removed(Err(problem)),
    }
    let mut outcome = Ok(());
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|name| is_cache_file_name(name) && !kept.contains(name))
        {
            continue;
        }
        let gone = match entry.file_type() {
            Ok(kind) if kind.is_file() => removed(std::fs::remove_file(entry.path())),
            Ok(_) => Ok(()),
            Err(problem) => removed(Err(problem)),
        };
        outcome = outcome.and(gone);
    }
    outcome
}

pub(super) fn run_clears(
    dir: &Path,
    first: DiskClear,
    inbox: &mpsc::Receiver<Counted<DiskMessage>>,
) -> Option<Counted<DiskMessage>> {
    let mut asked = vec![first];
    let mut next = None;
    while let Ok(message) = inbox.try_recv() {
        next = message.run(|message| match message {
            DiskMessage::Clear(clear) => {
                asked.push(clear);
                None
            }
            other => Some(Counted::new(other)),
        });
        if next.is_some() {
            break;
        }
    }
    let kept = if asked.iter().all(|clear| clear.listed.is_some()) {
        let latest = asked.last().and_then(|clear| clear.listed.as_deref());
        latest
            .into_iter()
            .flat_map(listed_icons)
            .map(disk_name)
            .collect()
    } else {
        HashSet::new()
    };
    let cleared = clear_disk(dir, &kept);
    if let Err(problem) = &cleared {
        log::warn!("stored favicons weren't all deleted: {problem}");
    }
    for clear in asked {
        let _ = clear.answer.send(cleared.is_ok());
    }
    next
}

impl DiskCache {
    pub(crate) fn clear(&self, listed: Option<Arc<BrowserState>>) -> oneshot::Receiver<bool> {
        #[cfg(test)]
        CLEARS_ASKED.set(CLEARS_ASKED.get() + 1);
        let (answer, cleared) = oneshot::channel();
        let message = Counted::new(DiskMessage::Clear(DiskClear { listed, answer }));
        if self.jobs.try_send(message).is_err() {
            log::warn!("stored favicons weren't deleted: the disk worker took no more work");
        }
        cleared
    }
}
