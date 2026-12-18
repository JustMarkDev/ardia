use ardia_engine::services::Services;
use ardia_state::ProfileId;
pub use ardia_webkit::site_answers::*;
use serde_json::Value;

use super::site_settings;
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn webkit_engine_profile_dir(&self, engine_profile: &str) -> Option<String> {
        let state = self.store().snapshot();
        let profile: ProfileId = state
            .profiles
            .keys()
            .find(|id| state.engine_profile(id) == engine_profile)
            .cloned()
            .or_else(|| {
                engine_profile
                    .is_empty()
                    .then(|| ProfileId::from(ardia_state::ids::DEFAULT_PROFILE_ID))
            })?;
        self.service_profile_dir(&profile)
    }

    pub(crate) fn load_webkit_answers(
        &self,
        profile: &str,
        origin: &str,
        then: impl FnOnce(&AppCoordinator) + 'static,
    ) {
        if site_settings::is_private(profile) {
            then(self);
            return;
        }
        let (Some(engine), Some(dir)) = (self.engine(), self.webkit_engine_profile_dir(profile))
        else {
            log::debug!("WebKit site answers for {origin} have no Chromium profile to read");
            then(self);
            return;
        };
        let reply = Services::new(engine.as_ref(), &dir)
            .sites()
            .settings(origin);
        let me = self.weak();
        let profile = profile.to_owned();
        let origin = origin.to_owned();
        self.spawn(async move {
            match reply.await {
                Ok(rules) => note_rules(&profile, &origin, &rules),
                Err(problem) => log::debug!("WebKit site answers didn't load: {problem}"),
            }
            if let Some(me) = me.upgrade() {
                then(&me);
            }
        });
    }

    pub(crate) fn prime_webkit_answers(&self, profile: &str) {
        if site_settings::is_private(profile) {
            return;
        }
        let (Some(engine), Some(dir)) = (self.engine(), self.webkit_engine_profile_dir(profile))
        else {
            return;
        };
        let reply = Services::new(engine.as_ref(), &dir).sites().origins();
        let me = self.weak();
        let profile = profile.to_owned();
        self.spawn(async move {
            let Ok(value) = reply.await else {
                return;
            };
            let Some(me) = me.upgrade() else {
                return;
            };
            let mut seen = std::collections::HashSet::new();
            for origin in site_settings::origins_from(&value)
                .into_iter()
                .filter_map(|origin| site_settings::origin_of(&origin))
            {
                if seen.insert(origin.clone()) {
                    let profile_name = profile.clone();
                    let announced = origin.clone();
                    me.load_webkit_answers(&profile, &origin, move |c| {
                        c.webkit_answers_changed(&profile_name, &announced)
                    });
                }
            }
        });
    }

    pub(crate) fn set_webkit_answer(
        &self,
        profile: &str,
        origin: &str,
        kind: &str,
        answer: Option<bool>,
    ) {
        note(profile, origin, kind, answer);
        self.webkit_answers_changed(profile, origin);
        if site_settings::is_private(profile) {
            self.invalidate_autoplay();
            return;
        }
        let (Some(engine), Some(dir)) = (self.engine(), self.webkit_engine_profile_dir(profile))
        else {
            return;
        };
        let value = match answer {
            Some(true) => "allow",
            Some(false) => "block",
            None => "default",
        };
        let reply = self.write_site_setting(
            Services::new(engine.as_ref(), &dir),
            origin,
            Some((kind, value)),
        );
        self.spawn(async move {
            if let Err(problem) = reply.await {
                log::warn!("the WebKit site choice wasn't saved: {problem}");
            }
        });
    }

    pub(crate) fn note_webkit_answers_for(&self, profile: &str, origin: &str, rules: &Value) {
        note_rules(profile, origin, rules);
        self.webkit_answers_changed(profile, origin);
    }

    pub(crate) fn webkit_answers_changed(&self, profile: &str, origin: &str) {
        super::notification_workers::announce_policy(profile, origin);
    }
}
