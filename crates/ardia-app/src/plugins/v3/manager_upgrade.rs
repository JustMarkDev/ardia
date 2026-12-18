use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::super::grants::GRANTS_FOLDER;
use super::super::{CONTROL_PLUGIN, migrate, official};
use super::Manager;

pub const UPGRADE_FILE: &str = "browser-upgrade.json";
pub const MAX_UPGRADE_BYTES: u64 = 4 * 1024;
pub const PLUGINS_CURRENT: &str = "plugin_v3_plugins_current_after_browser_update";
pub const COMMAND_LINE_TURNED_ON: &str = "plugin_v3_command_line_turned_on_once";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpgradeMarker {
    pub plugins_current_for: String,
    pub command_line_turned_on_once: bool,
}

pub fn marker_path(data_dir: &Path) -> PathBuf {
    data_dir.join(GRANTS_FOLDER).join(UPGRADE_FILE)
}

pub fn read_marker(data_dir: &Path) -> UpgradeMarker {
    crate::plugins::folders::read_regular_capped(&marker_path(data_dir), MAX_UPGRADE_BYTES)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn write_marker(data_dir: &Path, marker: &UpgradeMarker) -> Result<(), String> {
    serde_json::to_vec_pretty(marker)
        .map_err(std::io::Error::other)
        .and_then(|bytes| super::super::staging::write_atomic(&marker_path(data_dir), &bytes))
        .map_err(|error| format!("Ardia couldn't record its plugin update progress ({error})"))
}

impl Manager {
    pub fn update_plugins_for_browser(
        self: &Arc<Self>,
        version: &str,
    ) -> BTreeMap<String, Result<(), String>> {
        let before = read_marker(&self.config.data_dir);
        let mut marker = before.clone();
        let reachable = self.official_transport.lock().is_some();
        let outcomes = self.update_officials_at_start();
        if !marker.command_line_turned_on_once && !self.closing() && !self.refuses_in_safe_mode() {
            marker.command_line_turned_on_once = self.turn_on_command_line_once();
        }
        let current = reachable
            && !self.closing()
            && outcomes.values().all(Result::is_ok)
            && self.official_updates_due().is_empty()
            && self.legacy_upgrades_due().is_empty();
        if current && marker.plugins_current_for != version {
            ardia_telemetry::counts::count(PLUGINS_CURRENT);
            log::info!(target: "ardia_app::plugins::v3", "installed plugins are current for Ardia {version}");
            marker.plugins_current_for = version.to_owned();
        }
        if marker != before
            && let Err(problem) = write_marker(&self.config.data_dir, &marker)
        {
            log::warn!(target: "ardia_app::plugins::v3", "{problem}");
        }
        self.env.changed();
        outcomes
    }

    fn turn_on_command_line_once(self: &Arc<Self>) -> bool {
        let name = CONTROL_PLUGIN;
        let Some(receipt) = self.official_receipt(name) else {
            return !migrate::legacy_installed(&self.config.data_dir, name);
        };
        if !self.intact_cached(name, &receipt) {
            log::warn!(target: "ardia_app::plugins::v3", "{name} didn't turn on: {}", official::TAMPERED_OFFICIAL);
            return false;
        }
        let Some(manifest) = self.manifest(name) else {
            return false;
        };
        let approved = self
            .book
            .lock()
            .get(name)
            .is_some_and(|grant| !grant.approved.is_empty());
        if !approved {
            log::info!(target: "ardia_app::plugins::v3", "{name} stays off: it was never approved, so it waits for your review in Settings › Plugins");
            return true;
        }
        if !self.effective(name).is_some_and(|grant| grant.enabled) {
            let (saved, landed) = self.write_book_at(|book| book.turn_on_with_access(&manifest));
            if let Err(problem) = &saved {
                self.report(name, problem, landed);
                return false;
            }
        }
        if let Err(problem) = self.reconcile(name) {
            log::warn!(target: "ardia_app::plugins::v3", "{name} didn't start after turning on: {problem}");
        }
        if let Err(problem) = self.env.turn_on_control() {
            log::warn!(target: "ardia_app::plugins::v3", "Command Line: couldn't turn on control: {problem}");
            return false;
        }
        ardia_telemetry::counts::count(COMMAND_LINE_TURNED_ON);
        log::info!(target: "ardia_app::plugins::v3", "{name} turned on once after the browser update");
        true
    }
}
