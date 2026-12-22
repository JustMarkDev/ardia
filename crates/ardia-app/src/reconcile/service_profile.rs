use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn with_service_profile(
        &self,
        profile: &ardia_state::ProfileId,
        then: impl FnOnce(&AppCoordinator, Option<String>) + Send + 'static,
    ) {
        if let Some(dir) = self.service_profile_dir(profile) {
            return then(self, Some(dir));
        }
        let wanted = profile.clone();
        self.when_profile_loaded(
            profile,
            Box::new(move |me: &AppCoordinator| {
                let dir = me.service_profile_dir(&wanted);
                then(me, dir)
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_call_loads_a_profile_the_engine_unloaded_on_its_own() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("service-profile-unloaded"),
        ));
        let mock = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            mock.clone(),
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.start();
        let work = app
            .dispatch_action(ardia_state::actions::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let settle = || {
            for _ in 0..24 {
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        settle();
        for profile in [work, ardia_state::ProfileId::default_profile()] {
            let asked = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
            let ask = || {
                let asked = asked.clone();
                app.with_service_profile(&profile, move |_, dir| asked.lock().push(dir));
                settle();
            };
            ask();
            let first = app.engine_profile(&profile).expect("a call loads it");
            ardia_engine::BrowserEngine::release_profile(mock.as_ref(), first).unwrap();
            assert_eq!(app.service_profile_dir(&profile), None);
            ask();
            assert_ne!(app.engine_profile(&profile), None);
            let asked = asked.lock();
            assert_eq!(asked.len(), 2, "each call goes ahead exactly once");
            assert!(asked.iter().all(Option::is_some), "{profile}: {asked:?}");
        }
    }
}
