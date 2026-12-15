use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_shell::HostModule;
use ardia_ui::host::{LinkedProgram, OfficialPlugin, OfficialPluginState, PluginDetail};
use ardia_ui::plugins::model::{PluginPrograms, PluginRemoval, ProgramsStatus, RemovalIdentity};
use sha2::{Digest, Sha256};

use super::super::host::{self, PluginCtx};
use super::super::manifest::ManifestV3;
use super::super::migrate;
use super::super::official::{self, Receipt, TAMPERED_OFFICIAL};
use super::super::programs::{LinkState, Linker, Request};
use super::Manager;
use crate::plugins::folders::PinEntry;
use crate::plugins::official::{Download, Pinned};
use crate::plugins::programs::Places;

pub struct LaunchPin {
    dir: PathBuf,
    stamp: official::TreeStamp,
    pinned: Arc<Pinned>,
}

impl LaunchPin {
    fn still_current(self, dir: &Path) -> Option<Arc<Pinned>> {
        (self.dir == dir && official::tree_stamp(dir).as_ref() == Some(&self.stamp))
            .then_some(self.pinned)
    }
}

impl Manager {
    pub fn programs(&self) -> &Arc<Linker> {
        &self.programs
    }

    pub fn set_program_places(&self, places: Result<Places, String>) {
        self.programs.set_places(places);
    }

    pub fn official_catalog(&self) -> Vec<PinEntry> {
        self.programs.catalog()
    }

    pub fn set_official_catalog(&self, catalog: Vec<PinEntry>) {
        self.programs.set_catalog(catalog);
    }

    pub fn set_official_transport(&self, transport: Option<Arc<dyn Download>>) {
        *self.official_transport.lock() = transport;
    }

    pub fn official_root(&self) -> PathBuf {
        self.roots()[1].0.clone()
    }

    pub fn is_verified_official(&self, id: &str) -> bool {
        let Some(dir) = self.folder(id) else {
            return false;
        };
        official::verified(
            &self.official_catalog(),
            &official::read_receipts(&self.config.data_dir),
            &self.official_root(),
            id,
            &dir,
        )
    }

    pub fn program_status(&self, id: &str) -> Option<serde_json::Value> {
        let manifest = self.manifest(id)?;
        Some(self.programs.status(id, &manifest))
    }

    fn pins(&self, id: &str, claims: bool) -> bool {
        claims || official::read_receipts(&self.config.data_dir).contains_key(id)
    }

    pub(super) fn link_programs(
        &self,
        id: &str,
        launch_pin: Option<LaunchPin>,
    ) -> Option<LinkState> {
        let manifest = self.manifest(id)?;
        if manifest.contributions.programs.is_empty() {
            self.programs.unlink(id, false);
            return None;
        }
        let dir = self.folder(id)?;
        let official = self.pins(id, manifest.official);
        let approved_hash = self.book.lock().get(id)?.approved.clone();
        let request = Request {
            id: id.to_owned(),
            dir,
            manifest,
            official,
            approved_hash,
        };
        match launch_pin.and_then(|pin| pin.still_current(&request.dir)) {
            Some(pinned) => self.programs.link_verified(request, Some(pinned)),
            None => self.programs.link(request),
        }
    }

    #[cfg(test)]
    pub fn link_programs_after_launch_check(
        &self,
        id: &str,
        between: impl FnOnce(),
    ) -> Option<LinkState> {
        let dir = self.folder(id)?;
        let manifest = self.manifest(id)?;
        let (_, launch_pin) = self.runtime_manifest(id, &dir, manifest).ok()?;
        between();
        self.link_programs(id, launch_pin)
    }

    pub(super) fn runtime_manifest(
        &self,
        id: &str,
        dir: &Path,
        manifest: ManifestV3,
    ) -> Result<(ManifestV3, Option<LaunchPin>), String> {
        if !self.pins(id, manifest.official) {
            return Ok((manifest, None));
        }
        let receipts = official::read_receipts(&self.config.data_dir);
        let before = (dir == self.official_root().join(id))
            .then(|| official::tree_stamp(dir))
            .flatten();
        let verified = (dir == self.official_root().join(id))
            .then(|| official::verified_copy(&self.official_catalog(), &receipts, id, dir))
            .flatten();
        let Some((manifest, pinned)) = verified else {
            self.invalidate_intact(id);
            self.unlink_programs(id, false);
            return Err(TAMPERED_OFFICIAL.to_owned());
        };
        let settled = before.filter(|stamp| official::tree_stamp(dir).as_ref() == Some(stamp));
        match (settled, receipts.get(id)) {
            (Some(stamp), Some(receipt)) => {
                self.record_intact(id, receipt.digest.clone(), stamp.clone(), true);
                let launch_pin = LaunchPin {
                    dir: dir.to_path_buf(),
                    stamp,
                    pinned,
                };
                Ok((manifest, Some(launch_pin)))
            }
            _ => {
                self.invalidate_intact(id);
                Ok((manifest, None))
            }
        }
    }

    pub(super) fn reconcile_programs_at_start(&self) {
        let installed: BTreeSet<String> = self.ids().into_iter().collect();
        let eligible: BTreeSet<String> = installed
            .iter()
            .filter(|id| {
                self.manifest(id)
                    .is_some_and(|manifest| !manifest.contributions.programs.is_empty())
                    && self
                        .effective(id)
                        .is_some_and(|effective| effective.enabled)
            })
            .cloned()
            .collect();
        self.programs.reconcile(&eligible, &installed);
    }

    pub(super) fn migrate_at_start(self: &Arc<Self>) {
        let receipts = official::read_receipts(&self.config.data_dir);
        for id in self.ids() {
            if !receipts.contains_key(&id)
                || self.book.lock().get(&id).is_some()
                || !migrate::legacy_enabled(&self.config.data_dir, &id)
            {
                continue;
            }
            match self.migrate_official_v2(&id) {
                Ok(outcome) => {
                    log::info!(target: "ardia_app::plugins::v3", "{id} migration: {outcome:?}")
                }
                Err(problem) => {
                    log::warn!(target: "ardia_app::plugins::v3", "{id} didn't migrate: {problem}")
                }
            }
        }
    }

    pub fn awaiting_v3_upgrade(&self, name: &str) -> bool {
        official::entry(&self.official_catalog(), name).is_some_and(|entry| entry.v3)
            && !official::read_receipts(&self.config.data_dir).contains_key(name)
            && migrate::legacy_installed(&self.config.data_dir, name)
    }

    pub fn legacy_upgrades_due(&self) -> Vec<String> {
        self.official_catalog()
            .into_iter()
            .filter(|entry| entry.v3)
            .map(|entry| entry.name)
            .filter(|name| {
                self.awaiting_v3_upgrade(name)
                    && migrate::legacy_enabled(&self.config.data_dir, name)
            })
            .collect()
    }

    pub fn upgrade_legacy_officials(self: &Arc<Self>) -> BTreeMap<String, Result<(), String>> {
        let Some(transport) = self.official_transport.lock().clone() else {
            return BTreeMap::new();
        };
        let mut upgraded = BTreeMap::new();
        for name in self.legacy_upgrades_due() {
            if self.closing() {
                break;
            }
            let delivered = self.deliver_official(&name, transport.as_ref()).map(|_| ());
            if let Err(problem) = &delivered {
                log::warn!(target: "ardia_app::plugins::v3", "{name} didn't move to its manifest 3 copy: {problem}");
            }
            upgraded.insert(name, delivered);
        }
        if !upgraded.is_empty() {
            self.env.changed();
        }
        upgraded
    }

    pub fn notify_changed(&self) {
        self.env.changed();
    }

    pub(super) fn invalidate_intact(&self, name: &str) {
        self.intact_cache.lock().remove(name);
    }

    pub(super) fn record_intact(
        &self,
        name: &str,
        digest: String,
        stamp: official::TreeStamp,
        intact: bool,
    ) {
        self.intact_cache.lock().insert(
            name.to_owned(),
            super::IntactCacheEntry {
                digest,
                stamp,
                intact,
                verified_at: std::time::Instant::now(),
            },
        );
    }

    pub(super) fn warm_intact_cache(&self) {
        self.warm_intact_cache_except(&BTreeSet::new());
    }

    pub(super) fn warm_intact_cache_except(&self, verified_by_launch: &BTreeSet<String>) {
        let receipts = official::read_receipts(&self.config.data_dir);
        for (name, receipt) in &receipts {
            if !verified_by_launch.contains(name) {
                let _ = self.intact_cached(name, receipt);
            }
        }
    }

    pub(super) fn intact_verified(&self, name: &str, receipt: &Receipt) -> bool {
        let dir = self.official_root().join(name);
        let before = official::tree_stamp(&dir);
        let intact = official::intact_receipt(receipt, name, &dir);
        match before.filter(|stamp| official::tree_stamp(&dir).as_ref() == Some(stamp)) {
            Some(stamp) => self.record_intact(name, receipt.digest.clone(), stamp, intact),
            None => self.invalidate_intact(name),
        }
        intact
    }

    pub(super) fn intact_cached(&self, name: &str, receipt: &Receipt) -> bool {
        let dir = self.official_root().join(name);
        if dir.file_name().is_none_or(|leaf| leaf != name) {
            self.invalidate_intact(name);
            return false;
        }
        let Some(stamp) = official::tree_stamp(&dir) else {
            self.invalidate_intact(name);
            return false;
        };
        if let Some(cached) = self.intact_cache.lock().get(name)
            && cached.digest == receipt.digest
            && cached.stamp == stamp
            && cached.is_fresh()
        {
            return cached.intact;
        }
        let intact = official::intact_receipt(receipt, name, &dir);
        if official::tree_stamp(&dir).as_ref() == Some(&stamp) {
            self.record_intact(name, receipt.digest.clone(), stamp, intact);
        } else {
            self.invalidate_intact(name);
        }
        intact
    }

    pub fn official_plugins(&self) -> Vec<OfficialPlugin> {
        let catalog = self.official_catalog();
        let mut shown: Vec<OfficialPlugin> = catalog
            .iter()
            .map(|entry| {
                let offered = entry.url.is_some();
                OfficialPlugin {
                    name: entry.name.clone(),
                    title: entry.title.clone(),
                    blurb: entry.blurb.clone(),
                    icon: entry.icon.clone(),
                    state: if offered {
                        OfficialPluginState::Available
                    } else {
                        OfficialPluginState::Unsupported
                    },
                    version: Some(entry.version.clone()).filter(|version| !version.is_empty()),
                    update: None,
                    example: entry.example.clone().filter(|_| offered),
                }
            })
            .collect();
        for soon in crate::plugins::folders::bundled_coming_soon() {
            if !crate::plugins::folders::experiment_on(&soon.experiment)
                || shown.iter().any(|plugin| plugin.name == soon.name)
            {
                continue;
            }
            shown.push(OfficialPlugin {
                name: soon.name.clone(),
                title: soon.title.clone(),
                blurb: soon.blurb.clone(),
                icon: soon.icon.clone(),
                state: OfficialPluginState::ComingSoon,
                version: None,
                update: None,
                example: None,
            });
        }
        self.show_officials_with_catalog(&catalog, &mut shown);
        shown
    }

    pub fn show_officials(&self, shown: &mut [OfficialPlugin]) {
        let catalog = self.official_catalog();
        self.show_officials_with_catalog(&catalog, shown);
    }

    fn show_officials_with_catalog(&self, catalog: &[PinEntry], shown: &mut [OfficialPlugin]) {
        let receipts = official::read_receipts(&self.config.data_dir);
        for plugin in shown {
            let entry = official::entry(catalog, &plugin.name);
            let newest = entry.map(|entry| entry.version.clone());
            match receipts.get(&plugin.name) {
                Some(receipt) if self.intact_cached(&plugin.name, receipt) => {
                    plugin.state = OfficialPluginState::Installed;
                    plugin.version = Some(receipt.version.clone()).filter(|v| !v.is_empty());
                    plugin.update =
                        newest.filter(|_| !official::up_to_date(catalog, &receipts, &plugin.name));
                }
                Some(_) => {
                    plugin.state = OfficialPluginState::Available;
                    plugin.version = None;
                    plugin.update = None;
                }
                None if entry.is_some_and(|entry| entry.v3)
                    && migrate::legacy_installed(&self.config.data_dir, &plugin.name) =>
                {
                    plugin.update = newest;
                }
                None => {}
            }
        }
    }

    pub fn official_receipt(&self, name: &str) -> Option<Receipt> {
        official::read_receipts(&self.config.data_dir).remove(name)
    }

    pub fn serves_official(&self, name: &str) -> bool {
        official::entry(&self.official_catalog(), name).is_some_and(|entry| entry.v3)
            || self.official_receipt(name).is_some()
    }

    pub fn owns_official(&self, name: &str) -> bool {
        self.official_receipt(name).is_some()
    }

    pub fn removal_identity(&self, name: &str) -> Option<RemovalIdentity> {
        self.official_receipt(name).map(|receipt| RemovalIdentity {
            official: true,
            folder_id: format!("v3:{}:{}", receipt.sha256, receipt.digest),
        })
    }

    pub fn official_detail(&self, name: &str) -> Option<PluginDetail> {
        let receipt = self.official_receipt(name)?;
        let manifest = self.manifest(name);
        let running = self.is_running(name);
        let enabled = self
            .effective(name)
            .is_some_and(|effective| effective.enabled);
        let mut problems = self
            .plugins
            .lock()
            .get(name)
            .map(super::Entry::problems)
            .unwrap_or_default();
        if !self.intact_cached(name, &receipt) && !problems.iter().any(|p| p == TAMPERED_OFFICIAL) {
            problems.push(TAMPERED_OFFICIAL.to_owned());
        }
        if !running
            && (self.refuses_in_safe_mode() || problems.is_empty())
            && let Some(reason) = self.start_problem(name)
        {
            problems.insert(0, reason.to_owned());
        }
        Some(PluginDetail {
            name: name.to_owned(),
            title: manifest
                .as_ref()
                .map_or_else(|| name.to_owned(), |m| m.name.clone()),
            version: manifest
                .as_ref()
                .map(|m| m.version.clone())
                .filter(|v| !v.is_empty()),
            description: manifest
                .as_ref()
                .map(|m| m.description.clone())
                .unwrap_or_default(),
            icon: None,
            loads: manifest.is_some(),
            official: true,
            ignores_user_folder: false,
            active: running,
            enabled,
            needs_review: manifest
                .as_ref()
                .is_some_and(|m| super::super::grants::needs_review(m, self.book.lock().get(name))),
            status: running.then(|| "Running".to_owned()),
            program: None,
            programs: manifest
                .as_ref()
                .map(|m| {
                    m.contributions
                        .programs
                        .iter()
                        .map(|p| p.name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            full_control: false,
            consent: manifest
                .as_ref()
                .map(|m| {
                    super::super::grants::what_it_gets(m, name == super::super::CONTROL_PLUGIN)
                })
                .unwrap_or_default(),
            problems,
            password_manager: false,
            plugins_folder: self.official_root().display().to_string(),
            unsaved: false,
            auto_update: None,
            removable: true,
            access_hash: manifest
                .as_ref()
                .map(|m| m.capability_hash())
                .unwrap_or_default(),
        })
    }

    pub fn user_plugin_ids(&self) -> Vec<String> {
        self.ids()
            .into_iter()
            .filter(|id| !self.owns_official(id))
            .collect()
    }

    pub fn user_detail(&self, id: &str) -> Option<PluginDetail> {
        if self.owns_official(id) {
            return None;
        }
        let (found, running, problems) = {
            let plugins = self.plugins.lock();
            let entry = plugins.get(id)?;
            (
                entry.found.clone(),
                entry.running.is_some(),
                entry.problems(),
            )
        };
        let manifest = found.manifest.as_ref().ok();
        let grants = self.book.lock().get(id).cloned();
        let enabled = manifest
            .zip(grants.as_ref())
            .is_some_and(|(m, g)| super::super::grants::effective(m, g).enabled);
        Some(PluginDetail {
            name: id.to_owned(),
            title: manifest.map_or_else(|| id.to_owned(), |m| m.name.clone()),
            version: manifest
                .map(|m| m.version.clone())
                .filter(|v| !v.is_empty()),
            description: manifest.map(|m| m.description.clone()).unwrap_or_default(),
            icon: None,
            loads: manifest.is_some(),
            official: false,
            ignores_user_folder: false,
            active: running,
            enabled,
            needs_review: manifest
                .is_some_and(|m| super::super::grants::needs_review(m, grants.as_ref())),
            status: running.then(|| "Running".to_owned()),
            program: None,
            programs: manifest
                .map(|m| {
                    m.contributions
                        .programs
                        .iter()
                        .map(|p| p.name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            full_control: manifest.is_some_and(|m| {
                m.capabilities
                    .has(super::super::capabilities::Capability::FullAccess)
            }),
            consent: manifest
                .map(|m| super::super::grants::what_it_gets(m, false))
                .unwrap_or_default(),
            problems,
            password_manager: false,
            plugins_folder: self.official_root().display().to_string(),
            unsaved: false,
            auto_update: None,
            removable: found.source == super::super::discovery::Source::Installed,
            access_hash: manifest.map(|m| m.capability_hash()).unwrap_or_default(),
        })
    }

    pub fn user_removal_identity(&self, id: &str) -> Option<RemovalIdentity> {
        let hash = self
            .manifest(id)
            .map(|manifest| manifest.capability_hash())
            .unwrap_or_default();
        self.user_removal_identity_with(id, &hash)
    }

    fn user_removal_identity_on_disk(&self, id: &str) -> Option<RemovalIdentity> {
        let dir = self.folder(id)?;
        let hash = super::super::discovery::load(&dir, id)
            .and_then(Result::ok)
            .map(|manifest| manifest.capability_hash())
            .unwrap_or_default();
        self.user_removal_identity_with(id, &hash)
    }

    fn user_removal_identity_with(&self, id: &str, hash: &str) -> Option<RemovalIdentity> {
        let detail = self.user_detail(id).filter(|detail| detail.removable)?;
        let written = self
            .folder(id)
            .and_then(|dir| super::super::discovery::read_manifest_text(&dir))
            .map(|text| format!("{:x}", Sha256::digest(text.as_bytes())))
            .unwrap_or_default();
        Some(RemovalIdentity {
            official: false,
            folder_id: format!("v3:user:{}:{hash}:{written}", detail.name),
        })
    }

    pub fn remove_confirmed_user(&self, id: &str, confirmed: &RemovalIdentity) -> PluginRemoval {
        let _serial = self.lifecycle.lock();
        if self.user_removal_identity_on_disk(id).as_ref() != Some(confirmed) {
            return PluginRemoval {
                removed: false,
                reason: Some("It changed while you were deciding. Try again.".into()),
            };
        }
        match self.uninstall_locked(id) {
            Ok(()) => PluginRemoval {
                removed: true,
                reason: None,
            },
            Err(problem) => PluginRemoval {
                removed: !self.ids().iter().any(|known| known == id),
                reason: Some(problem),
            },
        }
    }

    pub fn turn_on_installed_official(
        self: &Arc<Self>,
        name: &str,
        reviewed: Option<&str>,
    ) -> bool {
        let reason = match self.official_receipt(name) {
            None => Some(official::NOT_OURS),
            Some(receipt) if !self.intact_cached(name, &receipt) => Some(TAMPERED_OFFICIAL),
            Some(_) if self.refuses_in_safe_mode() => Some(super::super::safe_mode::SAFE_MODE_ON),
            Some(_) => None,
        };
        if let Some(reason) = reason {
            log::warn!(target: "ardia_app::plugins::v3", "{name} didn't turn on: {reason}");
            return false;
        }
        self.turn_on_with_access(name, reviewed)
    }

    pub fn linked_programs(&self, name: &str) -> Vec<LinkedProgram> {
        let version = self
            .manifest(name)
            .map(|manifest| manifest.version)
            .filter(|version| !version.is_empty());
        match self.programs.state(name) {
            Some(LinkState::Linked { linked, .. }) => linked
                .into_iter()
                .map(|program| LinkedProgram {
                    program,
                    version: version.clone(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn plugin_programs(&self) -> Vec<PluginPrograms> {
        self.ids()
            .into_iter()
            .filter_map(|plugin| {
                let manifest = self.manifest(&plugin)?;
                if manifest.contributions.programs.is_empty() {
                    return None;
                }
                let status = match self.programs.state(&plugin)? {
                    LinkState::Linking => ProgramsStatus::Linking,
                    LinkState::Linked {
                        linked,
                        failed,
                        bin_dir,
                        ..
                    } => ProgramsStatus::Linked {
                        linked,
                        refused: failed.into_iter().collect(),
                        bin_dir,
                    },
                    LinkState::Failed(reason) => ProgramsStatus::Failed { reason },
                };
                Some(PluginPrograms {
                    plugin,
                    title: manifest.name,
                    programs: manifest
                        .contributions
                        .programs
                        .into_iter()
                        .map(|program| program.name)
                        .collect(),
                    status,
                })
            })
            .collect()
    }

    pub fn relink_programs(&self, id: &str) -> Result<(), String> {
        let result = self.programs.relink(id).map(|_| ());
        self.env.changed();
        result
    }

    pub(super) fn unlink_programs(&self, id: &str, uninstalled: bool) {
        self.programs.unlink(id, uninstalled);
    }

    pub(super) fn programs_module(&self, ctx: &Arc<PluginCtx>) -> Option<HostModule> {
        host::programs::wanted(ctx).then(|| host::programs::module(ctx, &self.programs))
    }
}
