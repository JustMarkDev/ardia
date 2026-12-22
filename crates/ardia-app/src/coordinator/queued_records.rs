use std::collections::HashMap;
use std::path::{Path, PathBuf};

use parking_lot::{Mutex, MutexGuard};

struct Opening {
    file: PathBuf,
    links: usize,
    holds: usize,
}

#[derive(Default)]
pub(crate) struct QueuedRecords {
    delivery: Mutex<()>,
    opening: Mutex<HashMap<u64, Opening>>,
}

impl QueuedRecords {
    pub(crate) fn one_delivery(&self) -> MutexGuard<'_, ()> {
        self.delivery.lock()
    }

    pub(crate) fn is_opening(&self, file: &Path) -> bool {
        self.opening
            .lock()
            .values()
            .any(|record| record.file == file)
    }

    pub(super) fn add(&self, batch: u64, file: PathBuf, links: usize) {
        let holds = 0;
        self.opening
            .lock()
            .insert(batch, Opening { file, links, holds });
    }

    pub(super) fn link_settled(&self, batch: u64) {
        self.update(batch, |record| {
            record.links = record.links.saturating_sub(1)
        });
    }

    pub(super) fn hold(&self, batch: u64) {
        self.update(batch, |record| record.holds += 1);
    }

    pub(super) fn release(&self, batch: u64) {
        self.update(batch, |record| {
            record.holds = record.holds.saturating_sub(1)
        });
    }

    fn update(&self, batch: u64, change: impl FnOnce(&mut Opening)) {
        let mut opening = self.opening.lock();
        let Some(record) = opening.get_mut(&batch) else {
            return;
        };
        change(record);
        if record.links > 0 || record.holds > 0 {
            return;
        }
        if crate::instance::finish_queued(&record.file) {
            opening.remove(&batch);
        } else {
            log::warn!("a launch queue record whose links are open couldn't be removed");
        }
    }
}

#[cfg(test)]
mod tests;
