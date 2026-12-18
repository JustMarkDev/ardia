pub use ardia_webkit::site_settings::*;
use serde_json::Value;

impl crate::coordinator::AppCoordinator {
    pub(crate) fn load_webkit_policies(&self) {
        let Some(engine) = self.engine() else {
            return;
        };
        let state = self.store().snapshot();
        for profile in state.profiles.values() {
            let Some(dir) = self.service_profile_dir(&profile.id) else {
                continue;
            };
            let name = profile.engine_profile();
            let listing = ardia_engine::Services::new(engine.as_ref(), &dir)
                .sites()
                .origins();
            let engine = engine.clone();
            self.spawn(async move {
                let Ok(value) = listing.await else {
                    return;
                };
                for origin in origins_from(&value) {
                    let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
                        .sites()
                        .settings(&origin);
                    if let Ok(rules) = reply.await {
                        remember_policy(&name, &origin, &rules);
                    }
                }
            });
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn load_webkit_policy(
        &self,
        profile: &str,
        origin: &str,
        then: impl FnOnce() + 'static,
    ) {
        let (Some(engine), Some(dir)) = (self.engine(), self.webkit_engine_profile_dir(profile))
        else {
            return then();
        };
        let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(origin);
        let profile = profile.to_owned();
        let origin = origin.to_owned();
        self.spawn(async move {
            match reply.await {
                Ok(rules) => remember_policy(&profile, &origin, &rules),
                Err(problem) => log::debug!("WebKit site settings didn't load: {problem}"),
            }
            then();
        });
    }

    pub(crate) fn webkit_page_profile(&self, tab: &ardia_state::TabId) -> Option<(String, String)> {
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str())?;
        if ardia_state::engines::tab_engine(&state, tab.as_str())
            != ardia_state::model::PageEngine::Webkit
        {
            return None;
        }
        let origin = origin_of(&listed.url)?;
        Some((state.engine_profile(&listed.profile_id), origin))
    }

    pub(crate) fn remember_webkit_policy(&self, tab: &ardia_state::TabId, rules: &Value) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let Some(origin) = origin_of(&listed.url) else {
            return;
        };
        let profile = state.engine_profile(&listed.profile_id);
        if !is_private(&profile) {
            remember_policy(&profile, &origin, rules);
        }
    }

    pub(crate) fn webkit_private_site_settings(&self, tab: &ardia_state::TabId) -> Option<Value> {
        let (profile, origin) = self.webkit_page_profile(tab)?;
        is_private(&profile).then(|| private_settings(&profile, &origin))
    }

    pub(crate) fn set_webkit_private_site_setting(
        &self,
        tab: &ardia_state::TabId,
        kind: &str,
        value: &str,
    ) -> bool {
        let Some((profile, origin)) = self.webkit_page_profile(tab) else {
            return false;
        };
        if !is_private(&profile) {
            return false;
        }
        self.invalidate_autoplay();
        set_private_choice(&profile, &origin, kind, value);
        true
    }
}
