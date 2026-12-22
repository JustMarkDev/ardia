use std::sync::Arc;

use ardia_ui::host::{LinkedProgram, PluginDetail};
use ardia_ui::plugins::disclosure::AccessToggle;
use ardia_ui::plugins::model::{PluginPrograms, PluginRemoval, RemovalIdentity};

use super::Manager;

pub struct Route<'a> {
    pub v3: Option<&'a Arc<Manager>>,
}

impl Route<'_> {
    fn owner(&self, name: &str) -> Option<&Arc<Manager>> {
        self.v3.filter(|manager| manager.shows_official(name))
    }

    pub fn detail(&self, name: &str) -> Option<PluginDetail> {
        self.v3?.shown_detail(name)
    }

    pub fn user_plugins(&self) -> Vec<String> {
        self.v3
            .map(|manager| manager.user_plugin_ids())
            .unwrap_or_default()
    }

    pub fn removal_identity(&self, name: &str) -> Option<RemovalIdentity> {
        let manager = self.v3?;
        if manager.owns_official(name) {
            manager.removal_identity(name)
        } else {
            manager.user_removal_identity(name)
        }
    }

    pub fn remove(&self, name: &str, confirmed: &RemovalIdentity) -> PluginRemoval {
        match self.v3 {
            Some(manager) if manager.owns_official(name) => {
                manager.remove_confirmed_official(name, confirmed)
            }
            Some(manager) => manager.remove_confirmed_user(name, confirmed),
            None => PluginRemoval::default(),
        }
    }

    pub fn linked_programs(&self, name: &str) -> Vec<LinkedProgram> {
        self.owner(name)
            .map(|manager| manager.linked_programs(name))
            .unwrap_or_default()
    }

    pub fn turn_off(&self, name: &str) {
        if let Some(manager) = self.v3 {
            manager.set_toggle(name, AccessToggle::Enabled, false, "");
        }
    }

    pub fn turn_on(&self, name: &str, reviewed: &str) {
        if let Some(manager) = self.v3 {
            manager.turn_on_with_access(name, Some(reviewed));
        }
    }

    pub fn plugin_programs(&self) -> Vec<PluginPrograms> {
        let mut programs = self
            .v3
            .map(|manager| manager.plugin_programs())
            .unwrap_or_default();
        programs.sort_by(|left, right| left.plugin.cmp(&right.plugin));
        programs
    }

    pub fn relink_programs(&self, name: &str) -> Result<(), String> {
        match self.v3.filter(|manager| {
            manager.owns_official(name) || manager.programs().state(name).is_some()
        }) {
            Some(manager) => manager.relink_programs(name),
            None => Err("This plugin has no programs.".to_owned()),
        }
    }
}
