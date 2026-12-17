use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::super::official;
use super::Manager;
use crate::plugins::official::{
    CANCELLED, Download, FetchFailure, HttpDownload, Limits, copy_local, instance_source,
};

pub const AUTO_UPDATED: &str = "plugin_v3_official_auto_updated";
pub const AUTO_UPDATE_FAILED: &str = "plugin_v3_official_auto_update_failed";
pub const CHANGED_WHILE_UPDATING: &str =
    "it changed or was removed while its update downloaded, so Ardia left it alone";

pub struct LocalDownload(pub PathBuf);

impl Download for LocalDownload {
    fn download(
        &self,
        url: &str,
        to: &Path,
        _cancel: &Arc<AtomicBool>,
        _progress: &mut dyn FnMut(u64, u64),
        limits: &Limits,
    ) -> Result<(), FetchFailure> {
        let file = url.rsplit('/').next().unwrap_or(url);
        copy_local(&self.0, file, to, limits)
    }
}

pub(super) fn transport(isolated: bool) -> Option<Arc<dyn Download>> {
    let folder = std::env::var("ARDIA_INSTANCE")
        .ok()
        .and_then(|text| instance_source(&text));
    match folder {
        Some(folder) => Some(Arc::new(LocalDownload(folder))),
        None if isolated => None,
        None => Some(Arc::new(HttpDownload)),
    }
}

impl Manager {
    pub fn official_download(&self) -> Arc<dyn Download> {
        self.official_transport
            .lock()
            .clone()
            .unwrap_or_else(|| Arc::new(HttpDownload))
    }

    pub fn official_updates_due(&self) -> Vec<String> {
        let catalog = self.official_catalog();
        let receipts = official::read_receipts(&self.config.data_dir);
        catalog
            .iter()
            .filter(|entry| entry.v3 && entry.url.is_some())
            .filter(|entry| !official::up_to_date(&catalog, &receipts, &entry.name))
            .filter(|entry| {
                receipts
                    .get(&entry.name)
                    .is_some_and(|receipt| self.intact_verified(&entry.name, receipt))
            })
            .map(|entry| entry.name.clone())
            .collect()
    }

    pub fn update_officials_at_start(self: &Arc<Self>) -> BTreeMap<String, Result<(), String>> {
        let mut outcomes = self.upgrade_legacy_officials();
        let Some(transport) = self.official_transport.lock().clone() else {
            return outcomes;
        };
        for name in self.official_updates_due() {
            if self.closing() {
                break;
            }
            let updated = self.update_installed_official(&name, transport.as_ref());
            outcomes.insert(name, updated);
        }
        outcomes
    }

    fn update_installed_official(
        self: &Arc<Self>,
        name: &str,
        transport: &dyn Download,
    ) -> Result<(), String> {
        let cancel = self.begin_official_install(name);
        self.env.changed();
        let updated = match official::read_receipts(&self.config.data_dir).remove(name) {
            Some(seen) => self
                .download_and_install(name, transport, Arc::clone(&cancel), Some(&seen))
                .map(Some),
            None => Err(CHANGED_WHILE_UPDATING.to_owned()),
        };
        self.end_official_install(name, &cancel);
        self.env.changed();
        match &updated {
            Ok(Some(installed)) => {
                ardia_telemetry::counts::count(AUTO_UPDATED);
                log::info!(target: "ardia_app::plugins::v3", "{name} updated to {} on its own", installed.version);
                self.env.official_updated(name);
            }
            Ok(None) => {}
            Err(problem) if problem == CANCELLED || problem == CHANGED_WHILE_UPDATING => {
                log::info!(target: "ardia_app::plugins::v3", "{name} didn't update on its own: {problem}");
            }
            Err(problem) => {
                ardia_telemetry::counts::count(AUTO_UPDATE_FAILED);
                log::warn!(target: "ardia_app::plugins::v3", "{name} didn't update on its own, so its earlier copy stays and Settings › Plugins still offers the update: {problem}");
            }
        }
        updated.map(|_| ())
    }
}
