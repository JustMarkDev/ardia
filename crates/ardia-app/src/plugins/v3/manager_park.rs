use std::sync::Arc;

use ardia_telemetry::plugins_v3::{self as telemetry, Event};

use super::super::discovery::{self, Found};
use super::super::hot_reload::{apply::apply_locked, plan::Plan};
use super::super::manifest::valid_id;
use super::super::pillars;
use super::{Entry, Manager};

impl Manager {
    pub(super) fn parks(&self, id: &str) -> bool {
        let broken = self
            .plugins
            .lock()
            .get(id)
            .is_some_and(|entry| entry.found.manifest.is_err());
        broken
            && self
                .book
                .lock()
                .get(id)
                .is_some_and(super::super::grants::Grants::is_enabled)
    }

    pub(super) fn recover_parked(&self) {
        let _serial = self.lifecycle.lock();
        let owners = self.pillar_shared.journal.lock().plugins();
        let roots = self.roots();
        let mut recovered = Vec::new();
        {
            let book = self.book.lock();
            let mut plugins = self.plugins.lock();
            for id in owners {
                let approved = book
                    .get(&id)
                    .is_some_and(super::super::grants::Grants::is_enabled);
                if !approved || !valid_id(&id) || plugins.contains_key(&id) {
                    continue;
                }
                let Some(found) = roots.iter().find_map(|(root, source)| {
                    let dir = root.join(&id);
                    discovery::broken(&dir).map(|problems| Found {
                        id: id.clone(),
                        dir,
                        source: *source,
                        manifest: Err(problems),
                    })
                }) else {
                    continue;
                };
                plugins.insert(
                    id.clone(),
                    Entry {
                        found,
                        running: None,
                        failure: None,
                        unsaved: Vec::new(),
                        announced: false,
                    },
                );
                recovered.push(id);
            }
        }
        for id in recovered {
            self.pillar_shared.claim(&id);
            log::warn!(target: "ardia_app::plugins::v3", "{id} stays paused: its plugin.json doesn't parse, so it waits for a fix");
        }
    }

    pub(super) fn stop_stale(&self, id: &str) {
        if self.parks(id) {
            if self.stop_locked(id, false) {
                log::warn!(target: "ardia_app::plugins::v3", "{id} paused: its plugin.json doesn't parse, so it waits for a fix");
            }
        } else if self.disable_locked(id) {
            log::warn!(target: "ardia_app::plugins::v3", "{id} stopped: its plugin.json changed, so it needs a fresh review");
        }
    }

    pub(super) fn disable_locked(&self, id: &str) -> bool {
        let stopped = self.stop_locked(id, true);
        self.forget_failure(id);
        self.unlink_programs(id, false);
        if !stopped {
            self.retire_leftovers(id);
        }
        stopped
    }

    fn forget_failure(&self, id: &str) {
        if let Some(entry) = self.plugins.lock().get_mut(id) {
            entry.failure = None;
        }
    }

    pub(super) fn retire_leftovers(&self, id: &str) {
        if self.pillar_shared.holds(id) {
            self.pillar_shared
                .retire_plugin(id, pillars::latest_generation());
        }
    }

    pub(super) fn start_or_retire(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let started = self.enable_locked(id);
        if started.is_err() || !self.is_running(id) {
            self.unlink_programs(id, false);
            if !self.parks(id) {
                self.retire_leftovers(id);
            }
        }
        started
    }

    pub fn reconcile(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.reconcile_locked(id)
    }

    fn reconcile_locked(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let wanted = self
            .manifest(id)
            .and_then(|manifest| Some((self.effective(id)?, manifest)))
            .filter(|(effective, _)| effective.enabled);
        if wanted.is_none() {
            self.forget_failure(id);
        }
        match (wanted, self.running(id)) {
            (Some((effective, manifest)), Some(ctx)) => {
                if ctx.effective == effective && ctx.manifest == manifest {
                    return Ok(());
                }
                self.stop_locked(id, false);
                self.start_or_retire(id)
            }
            (Some(_), None) => self.enable_locked(id),
            (None, Some(_)) => {
                if self.parks(id) {
                    self.stop_locked(id, false);
                } else {
                    self.disable_locked(id);
                }
                Ok(())
            }
            (None, None) => {
                if !self.parks(id) {
                    self.retire_leftovers(id);
                }
                Ok(())
            }
        }
    }

    pub(in super::super) fn apply_hot_reload_if(
        self: &Arc<Self>,
        id: &str,
        plan: &Plan,
        current: impl FnOnce() -> bool,
    ) -> Option<Result<(), String>> {
        let _serial = self.lifecycle.lock();
        current().then(|| apply_locked(self, id, plan))
    }

    pub fn reload(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.reload_locked(id)
    }

    pub(in super::super) fn reload_locked(self: &Arc<Self>, id: &str) -> Result<(), String> {
        if self.refuses_in_safe_mode() {
            return Err(super::super::safe_mode::SAFE_MODE_ON.into());
        }
        self.stop_locked(id, false);
        self.discover_locked();
        telemetry::note(Event::Reloaded);
        let started = self.start_or_retire(id);
        self.env.changed();
        started
    }
}
