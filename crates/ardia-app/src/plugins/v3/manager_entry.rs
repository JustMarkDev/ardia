use super::super::discovery::Found;
use super::super::grants;
use super::super::manifest::ManifestV3;
use super::{Manager, Running};

pub(super) struct Entry {
    pub(super) found: Found,
    pub(super) running: Option<Running>,
    pub(super) failure: Option<String>,
    pub(super) unsaved: Vec<String>,
    pub(super) announced: bool,
}

impl Entry {
    pub(super) fn problems(&self) -> Vec<String> {
        let mut problems = self
            .found
            .manifest
            .as_ref()
            .err()
            .cloned()
            .unwrap_or_default();
        problems.extend(self.failure.iter().cloned());
        problems.extend(self.unsaved.iter().cloned());
        problems
    }

    pub(super) fn rediscovered(&mut self, found: Found) {
        let changed = self.found.dir != found.dir
            || self.found.source != found.source
            || self.found.manifest != found.manifest;
        if changed {
            self.failure = None;
        }
        self.found = found;
    }
}

impl Manager {
    pub(super) fn write_book<T>(&self, change: impl FnOnce(&mut grants::GrantBook) -> T) -> T {
        self.write_book_at(change).0
    }

    pub(super) fn write_book_at<T>(
        &self,
        change: impl FnOnce(&mut grants::GrantBook) -> T,
    ) -> (T, u64) {
        let mut book = self.book.lock();
        let before = book.landed();
        let changed = change(&mut book);
        let landed = book.landed();
        if landed != before {
            for entry in self.plugins.lock().values_mut() {
                entry.unsaved.clear();
            }
        }
        (changed, landed)
    }

    #[cfg(all(test, unix))]
    pub(crate) fn grants_landed(&self) -> u64 {
        self.book.lock().landed()
    }

    pub(super) fn wants_to_run(&self, id: &str) -> bool {
        !self.refuses_in_safe_mode() && self.effective(id).is_some_and(|grant| grant.enabled)
    }

    pub(super) fn refresh_official_approval(
        &self,
        id: &str,
        manifest: &ManifestV3,
        verified_official: bool,
    ) {
        if verified_official
            && let Err(problem) = self.write_book(|book| book.refresh_official_approved(manifest))
        {
            log::warn!(target: "ardia_app::plugins::v3", "{id}: couldn't refresh official approval: {problem}");
        }
    }
}

pub(super) fn still_approved(
    found: &Found,
    running: &Running,
    grants: Option<&grants::Grants>,
) -> bool {
    found.source == running.source
        && found.dir == running.dir
        && found.manifest.as_ref().is_ok_and(|manifest| {
            grants.is_some_and(|grants| grants::effective(manifest, grants).enabled)
        })
}
