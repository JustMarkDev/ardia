use ardia_state::downloads::engine_profile_of_folder;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn extensions_changed(&self, profile_filter: Option<&str>) {
        self.refresh_toolbar_extensions(profile_filter);
        self.refresh_extension_settings(profile_filter);
    }

    pub(crate) fn extension_action_needs_list(&self, service: &ardia_engine::ServiceEvent) -> bool {
        if service.payload.get("kind").and_then(Value::as_str) == Some("registry") {
            return true;
        }
        let Some(id) = service.payload.get("id").and_then(Value::as_str) else {
            return false;
        };
        if !crate::import_readers::extensions::is_extension_id(id) {
            return false;
        }
        let source = service.profile.as_deref().map(engine_profile_of_folder);
        let state = self.store.snapshot();
        self.bridge
            .lock()
            .extension_lists
            .iter()
            .any(|(profile, items)| {
                source.is_none_or(|source| {
                    source == engine_profile_of_folder(&state.engine_profile(profile))
                }) && !items.iter().any(|(item, _)| item.id == id)
            })
    }

    pub(crate) fn refresh_toolbar_extensions(&self, profile_filter: Option<&str>) {
        let state = self.store.snapshot();
        let source = profile_filter.map(engine_profile_of_folder);
        let profiles = {
            let mut bridge = self.bridge.lock();
            let profiles: std::collections::HashSet<_> = bridge
                .extension_loads
                .keys()
                .chain(bridge.extension_lists.keys())
                .filter(|profile| {
                    source.is_none_or(|source| {
                        source == engine_profile_of_folder(&state.engine_profile(profile))
                    })
                })
                .cloned()
                .collect();
            if profiles.is_empty() {
                return;
            }
            if source.is_none() {
                bridge.clear_action_states();
                bridge
                    .action_refresh
                    .mark_refreshed(std::time::Instant::now());
            } else {
                for profile in &profiles {
                    bridge.clear_profile_action_states(&state, profile);
                }
            }
            let before = bridge.extension_lists.len();
            bridge
                .extension_lists
                .retain(|profile, _| !profiles.contains(profile));
            if before != bridge.extension_lists.len() {
                bridge.extension_lists_revision = bridge.extension_lists_revision.wrapping_add(1);
            }
            profiles
        };
        for profile in profiles {
            self.reload_extensions(&profile);
        }
        self.refresh_snapshots();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{BrowserState, BrowserStore, ProfileId};

    use super::*;

    #[test]
    fn an_early_action_matches_a_prefixed_profile_data_id() {
        let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let profile = ProfileId::default_profile();
        let saved = Arc::make_mut(&mut state.profiles)
            .get_mut(&profile)
            .unwrap();
        Arc::make_mut(saved).data_id = Some("Profile work".into());
        let app = AppCoordinator::new(
            Arc::new(BrowserStore::in_memory(
                state,
                IdGen::with_launch("extensions"),
            )),
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig::default(),
        );
        app.bridge
            .lock()
            .extension_lists
            .insert(profile, Vec::new());
        let needs_list = |source: &str| {
            app.extension_action_needs_list(&ardia_engine::ServiceEvent {
                topic: "extensions.action".into(),
                profile: Some(source.into()),
                off_the_record: false,
                payload: serde_json::json!({"id": "b".repeat(32), "kind": "action"}),
            })
        };
        assert!(needs_list("/data/Chromium/Profile work"));
        assert!(needs_list("work"));
        assert!(!needs_list("other"));
    }
}
