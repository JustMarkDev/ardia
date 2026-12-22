use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_ui::plugins::model::{PluginRemoval, RemovalIdentity};

use super::super::manifest::ManifestV3;
use super::super::migrate::{self, Migration};
use super::super::official::{self, Installed, NOT_IN_CATALOG, NOT_OURS, Package, Receipt};
use super::Manager;
use super::updates::CHANGED_WHILE_UPDATING;
use crate::plugins::folders::PinEntry;
use crate::plugins::official::{CANCELLED, Download, Limits};

impl Manager {
    fn package<'a>(
        &'a self,
        entry: &'a PinEntry,
        root: &'a Path,
        cancel: Arc<AtomicBool>,
    ) -> Package<'a> {
        Package {
            data_dir: &self.config.data_dir,
            root,
            entry,
            limits: Limits::default(),
            cancel,
        }
    }

    pub(in super::super) fn begin_official_install(&self, name: &str) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        let earlier = self
            .official_installs
            .lock()
            .insert(name.to_owned(), Arc::clone(&cancel));
        if let Some(earlier) = earlier {
            earlier.store(true, Ordering::Release);
        }
        cancel
    }

    pub(in super::super) fn end_official_install(&self, name: &str, cancel: &Arc<AtomicBool>) {
        let mut installs = self.official_installs.lock();
        if installs
            .get(name)
            .is_some_and(|held| Arc::ptr_eq(held, cancel))
        {
            installs.remove(name);
        }
    }

    pub fn cancel_official_install(&self, name: &str) -> bool {
        let installs = self.official_installs.lock();
        let Some(cancel) = installs.get(name) else {
            return false;
        };
        cancel.store(true, Ordering::Release);
        true
    }

    pub fn installing_official(&self, name: &str) -> bool {
        self.official_installs.lock().contains_key(name)
    }

    pub fn install_official_archive(
        self: &Arc<Self>,
        name: &str,
        archive: &Path,
    ) -> Result<Installed, String> {
        let cancel = self.begin_official_install(name);
        let installed = self.install_archive_cancellable(name, archive, Arc::clone(&cancel), None);
        self.end_official_install(name, &cancel);
        installed
    }

    fn install_archive_cancellable(
        self: &Arc<Self>,
        name: &str,
        archive: &Path,
        cancel: Arc<AtomicBool>,
        replacing: Option<&Receipt>,
    ) -> Result<Installed, String> {
        let catalog = self.official_catalog();
        let entry = official::entry(&catalog, name).ok_or(NOT_IN_CATALOG)?;
        let root = self.official_root();
        let serial = self.lifecycle.lock();
        if cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.to_owned());
        }
        if let Some(seen) = replacing
            && (official::read_receipts(&self.config.data_dir).get(name) != Some(seen)
                || !self.intact_verified(name, seen))
        {
            return Err(CHANGED_WHILE_UPDATING.to_owned());
        }
        let local = self.roots()[0].0.join(name);
        if local != root.join(name) && std::fs::symlink_metadata(&local).is_ok() {
            return Err(official::FOLDER_TAKEN.to_owned());
        }
        self.stop_locked(name, false);
        self.invalidate_intact(name);
        let installed = official::install_archive(&self.package(entry, &root, cancel), archive);
        if installed.as_ref().err().map(String::as_str) == Some(CANCELLED) {
            ardia_telemetry::counts::count("plugin_v3_official_cancelled");
        }
        self.discover_locked();
        let hot = self.hot.lock().clone();
        if installed.is_ok()
            && let Some(hot) = hot
        {
            hot.track_replacing(self.hot_targets(), Some(name));
        }
        let wanted = self
            .effective(name)
            .is_some_and(|effective| effective.enabled);
        if !wanted {
            self.unlink_programs(name, false);
        } else if !self.refuses_in_safe_mode()
            && let Err(problem) = self.start_or_retire(name)
        {
            log::warn!(target: "ardia_app::plugins::v3", "{name} didn't start after its update: {problem}");
        }
        if replacing.is_some()
            && installed.is_ok()
            && name == super::super::CONTROL_PLUGIN
            && let Some(ctx) = self.running(name)
        {
            self.restore_approved_control(&ctx.manifest, true);
        }
        drop(serial);
        self.look_at_officials();
        self.env.changed();
        installed
    }

    pub fn install_official(
        self: &Arc<Self>,
        name: &str,
        transport: &dyn Download,
    ) -> Result<Installed, String> {
        let cancel = self.begin_official_install(name);
        let installed = self.download_and_install(name, transport, Arc::clone(&cancel), None);
        self.end_official_install(name, &cancel);
        installed
    }

    pub(super) fn download_and_install(
        self: &Arc<Self>,
        name: &str,
        transport: &dyn Download,
        cancel: Arc<AtomicBool>,
        replacing: Option<&Receipt>,
    ) -> Result<Installed, String> {
        let catalog = self.official_catalog();
        let entry = official::entry(&catalog, name).ok_or(NOT_IN_CATALOG)?;
        let root = self.official_root();
        let downloaded =
            official::download(&self.package(entry, &root, Arc::clone(&cancel)), transport)
                .inspect_err(|problem| {
                    if problem == CANCELLED {
                        ardia_telemetry::counts::count("plugin_v3_official_cancelled");
                    }
                })?;
        self.install_archive_cancellable(name, &downloaded.archive, cancel, replacing)
    }

    pub fn update_official(
        self: &Arc<Self>,
        name: &str,
        transport: &dyn Download,
    ) -> Result<Option<Installed>, String> {
        let cancel = self.begin_official_install(name);
        let updated = self.update_official_with_cancel(name, transport, Arc::clone(&cancel));
        self.end_official_install(name, &cancel);
        updated
    }

    pub(super) fn update_official_with_cancel(
        self: &Arc<Self>,
        name: &str,
        transport: &dyn Download,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<Installed>, String> {
        if cancel.load(Ordering::Acquire) {
            ardia_telemetry::counts::count("plugin_v3_official_cancelled");
            return Err(CANCELLED.to_owned());
        }
        let receipts = official::read_receipts(&self.config.data_dir);
        if official::up_to_date(&self.official_catalog(), &receipts, name)
            && receipts
                .get(name)
                .is_some_and(|receipt| self.intact_verified(name, receipt))
        {
            return Ok(None);
        }
        self.download_and_install(name, transport, cancel, None)
            .map(Some)
    }

    pub fn deliver_official(
        self: &Arc<Self>,
        name: &str,
        transport: &dyn Download,
    ) -> Result<Option<Installed>, String> {
        let cancel = self.begin_official_install(name);
        let delivered = self.deliver_official_with_cancel(name, transport, Arc::clone(&cancel));
        self.end_official_install(name, &cancel);
        delivered
    }

    pub(in super::super) fn deliver_official_with_cancel(
        self: &Arc<Self>,
        name: &str,
        transport: &dyn Download,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<Installed>, String> {
        if !self.serves_official(name) {
            return Err(NOT_IN_CATALOG.into());
        }
        let delivered = self.update_official_with_cancel(name, transport, Arc::clone(&cancel))?;
        if cancel.load(Ordering::Acquire) {
            ardia_telemetry::counts::count("plugin_v3_official_cancelled");
            return Err(CANCELLED.to_owned());
        }
        match self.migrate_official_v2(name)? {
            Migration::NeedsReview(reason) => {
                log::warn!(target: "ardia_app::plugins::v3", "{name} didn't migrate: {reason}");
            }
            Migration::NotApproved if migrate::legacy_enabled(&self.config.data_dir, name) => {
                log::warn!(target: "ardia_app::plugins::v3", "{name} needs approval again. Review it in Settings › Plugins.");
            }
            _ => {}
        }
        Ok(delivered)
    }

    pub fn migrate_official_v2(self: &Arc<Self>, name: &str) -> Result<Migration, String> {
        let _serial = self.lifecycle.lock();
        let discovered = self
            .manifest(name)
            .ok_or_else(|| format!("there's no manifest 3 {name} plugin"))?;
        let catalog = self.official_catalog();
        let snapshot = self
            .folder(name)
            .filter(|dir| *dir == self.official_root().join(name))
            .and_then(|dir| {
                official::verified_manifest(
                    &catalog,
                    &official::read_receipts(&self.config.data_dir),
                    name,
                    &dir,
                )
            })
            .filter(|verified| verified.capability_hash() == discovered.capability_hash());
        let verified = snapshot.is_some();
        let manifest = snapshot.unwrap_or(discovered);
        let approved = if verified {
            migrate::legacy_approval(&self.config.data_dir, &catalog, name, &manifest)
        } else {
            migrate::LegacyApproval::NotApproved
        };
        let outcome =
            self.write_book(|book| migrate::carry_over(book, &manifest, verified, approved))?;
        let approved_update = name == super::super::CONTROL_PLUGIN
            && outcome == Migration::Already
            && approved != migrate::LegacyApproval::Approved
            && self.book.lock().pending_control_grant(&manifest).is_none();
        let should_start = outcome == Migration::Migrated
            || (outcome == Migration::Already && !self.is_running(name));
        if should_start && !self.refuses_in_safe_mode() {
            self.enable_locked(name)?;
            self.env.changed();
        }
        if approved_update
            && self.is_running(name)
            && let Err(problem) = self.env.restore_migrated_control()
        {
            log::warn!("Command Line: couldn't restore control: {problem}");
        }
        Ok(outcome)
    }

    fn restore_approved_control(&self, manifest: &ManifestV3, updated: bool) {
        let Some(state) = self.env.state() else {
            return;
        };
        let key = crate::program_control::CONTROL_KEY;
        if state.settings.cli_control
            || state.settings_meta.chosen_here(key)
            || (!updated && state.settings_meta.inferred.iter().any(|k| k == key))
        {
            return;
        }
        let approved = self.book.lock().get(&manifest.id).is_some_and(|grant| {
            grant.is_enabled()
                && !grant.is_pending_control()
                && grant.approved == manifest.capability_hash()
        });
        if !approved {
            return;
        }
        let legacy = migrate::legacy_approval(
            &self.config.data_dir,
            &self.official_catalog(),
            &manifest.id,
            manifest,
        );
        if matches!(
            legacy,
            migrate::LegacyApproval::ApprovedWithControl | migrate::LegacyApproval::NotApproved
        ) && let Err(problem) = self.env.restore_migrated_control()
        {
            log::warn!("Command Line: couldn't restore control: {problem}");
        }
    }

    pub(super) fn restore_control_after_start(&self, manifest: &ManifestV3) {
        if self.book.lock().pending_control_grant(manifest).is_none() {
            self.restore_approved_control(manifest, false);
            return;
        }
        if migrate::legacy_approval(
            &self.config.data_dir,
            &self.official_catalog(),
            &manifest.id,
            manifest,
        ) != migrate::LegacyApproval::ApprovedWithControl
        {
            log::warn!(target: "ardia_app::plugins::v3", "Command Line's earlier approval changed. Review it in Settings › Plugins.");
        } else if let Err(problem) = self.env.restore_migrated_control() {
            log::warn!("Command Line: couldn't restore control: {problem}");
            return;
        }
        let (cleared, landed) = self.write_book_at(|book| book.clear_pending_control(manifest));
        if let Err(problem) = cleared {
            self.report(&manifest.id, &problem, landed);
        }
    }

    pub fn remove_confirmed_official(
        self: &Arc<Self>,
        name: &str,
        confirmed: &RemovalIdentity,
    ) -> PluginRemoval {
        let _serial = self.lifecycle.lock();
        if self.removal_identity(name).as_ref() != Some(confirmed) {
            return PluginRemoval {
                removed: false,
                reason: Some("It changed while you were deciding. Try again.".into()),
            };
        }
        match self.uninstall_official_locked(name) {
            Ok(reason) => PluginRemoval {
                removed: true,
                reason,
            },
            Err(problem) => PluginRemoval {
                removed: false,
                reason: Some(problem),
            },
        }
    }

    pub fn uninstall_official(self: &Arc<Self>, name: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.uninstall_official_locked(name).map(|_| ())
    }

    fn plugin_secrets(&self) -> Option<crate::plugins::secrets::PluginSecrets> {
        #[cfg(test)]
        {
            Some(if self.config.isolated {
                crate::plugins::secrets::PluginSecrets::isolated(self.config.data_dir.clone())
            } else {
                crate::plugins::secrets::PluginSecrets::keychain()
            })
        }
        #[cfg(not(test))]
        {
            (!self.config.isolated).then(crate::plugins::secrets::PluginSecrets::keychain)
        }
    }

    fn uninstall_official_locked(self: &Arc<Self>, name: &str) -> Result<Option<String>, String> {
        self.cancel_official_install(name);
        if !official::read_receipts(&self.config.data_dir).contains_key(name) {
            return Err(format!("{name} {NOT_OURS}"));
        }
        self.disable_locked(name);
        self.invalidate_intact(name);
        let folder = self.official_root().join(name);
        if let Err(problem) = std::fs::remove_dir_all(&folder)
            && problem.kind() != std::io::ErrorKind::NotFound
        {
            self.recheck_officials();
            return Err(format!("couldn't remove {}: {problem}", folder.display()));
        }
        official::forget_receipt(&self.config.data_dir, name)
            .inspect_err(|_| self.recheck_officials())?;
        let mut warnings = Vec::new();
        if let Err(problem) = self.write_book(|book| book.forget(name)) {
            log::warn!(target: "ardia_app::plugins::v3", "{name}'s access couldn't be forgotten: {problem}");
            warnings.push(format!(
                "Its approval couldn't be cleared, so installing it again may turn it on without asking. {problem}"
            ));
        }
        self.unlink_programs(name, true);
        let legacy_store = crate::plugins::official::Store::new(
            self.config
                .data_dir
                .join(crate::plugins::folders::OFFICIAL_FOLDER),
        );
        if !legacy_store.remove(name) {
            warnings.push(format!(
                "Couldn't remove the earlier official copy of {name}."
            ));
        }
        if let Err(problem) = crate::plugins::records::forget_record(&self.config.data_dir, name) {
            warnings.push(problem);
        }
        if let Some(secrets) = self.plugin_secrets() {
            if let Err(problem) = secrets.clear(&super::host::secrets::SecretStore::namespace(name))
            {
                warnings.push(problem);
            }
            if let Err(problem) = secrets.clear(name) {
                warnings.push(problem);
            }
        }
        self.plugins.lock().remove(name);
        self.discover_locked();
        self.shown.forget(name);
        self.env.changed();
        Ok((!warnings.is_empty()).then(|| warnings.join(" ")))
    }
}
