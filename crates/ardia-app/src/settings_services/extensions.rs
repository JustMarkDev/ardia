use std::collections::HashSet;

use ardia_state::downloads::engine_profile_of_folder;
use ardia_ui::settings::data::SettingsQuery;
use serde_json::Value;

use super::{AppCoordinator, grants_differ};

impl AppCoordinator {
    pub(crate) fn refresh_extension_settings(&self, profile_filter: Option<&str>) {
        let state = self.store.snapshot();
        let source = profile_filter.map(engine_profile_of_folder);
        let known = {
            let mut bridge = self.bridge.lock();
            let services = &mut bridge.settings_services;
            let known: HashSet<_> = services
                .values
                .keys()
                .chain(services.asked.iter())
                .filter(|query| {
                    let SettingsQuery::Extensions(profile) = query else {
                        return false;
                    };
                    source.is_none_or(|source| {
                        source == engine_profile_of_folder(&state.engine_profile(profile))
                    })
                })
                .cloned()
                .collect();
            for query in &known {
                if let SettingsQuery::Extensions(profile) = query {
                    let generation = services
                        .extension_generations
                        .entry(profile.clone())
                        .or_default();
                    *generation = generation.wrapping_add(1);
                }
            }
            known
        };
        self.refetch_settings_queries(known);
    }

    pub(crate) fn extension_grants_changed(&self, grants: &Value) {
        let stale: Vec<SettingsQuery> = {
            let bridge = self.bridge.lock();
            let values = &bridge.settings_services.values;
            values
                .keys()
                .filter(|query| matches!(query, SettingsQuery::Extensions(_)))
                .filter(|query| {
                    values
                        .get(query)
                        .is_some_and(|listed| grants_differ(listed, grants))
                })
                .cloned()
                .collect()
        };
        self.refetch_settings_queries(stale);
    }
}
