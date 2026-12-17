use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ardia_engine::{BrowserEngine, EngineProfileId, ProfileCommand};
use ardia_state::{BrowserState, TabId, WindowId};

use super::AppCoordinator;

const SPARE_RENDERER_SETTLE: Duration = Duration::from_millis(150);
const SPARE_RENDERER_SESSION_PAGES: usize = 2;

impl AppCoordinator {
    pub(crate) fn warm_spare_renderer_after_insert(&self, profile: Option<EngineProfileId>) {
        if let Some(profile) =
            profile.filter(|profile| self.bound_pages_in(*profile) >= SPARE_RENDERER_SESSION_PAGES)
        {
            self.warm_spare_renderer_soon(profile);
        }
    }

    pub(crate) fn warm_spare_renderer_for_blank_tab(&self, tab: &TabId) {
        let profile = self
            .store
            .read(|state| state.tab(tab.as_str()).map(|tab| tab.profile_id.clone()));
        let engine_profile =
            profile.and_then(|profile| self.bridge.lock().profiles.engine_of(&profile));
        if let Some(profile) = engine_profile {
            self.warm_spare_renderer_soon(profile);
        }
    }

    pub(crate) fn warm_spare_renderer_for_launch(
        &self,
        state: &BrowserState,
        window: Option<&WindowId>,
        engine: &Arc<dyn BrowserEngine>,
    ) {
        let Some(tab) = window
            .and_then(|window| state.active_tab(window.as_str()))
            .filter(|tab| {
                !tab.url.is_empty()
                    && !tab.is_incognito()
                    && !tab.page.is_asleep()
                    && !ardia_ui::pages::is_internal(&tab.url)
                    && !self.bridge.lock().tab_bindings.contains_key(&tab.id)
            })
        else {
            return;
        };
        let known = self.bridge.lock().profiles.engine_of(&tab.profile_id);
        let wanted =
            crate::reconcile::chromium_profile_folder(&state.engine_profile(&tab.profile_id));
        let profile = known.or_else(|| {
            engine.default_profile().ok().filter(|id| {
                engine.profile_info(*id).is_ok_and(|info| {
                    !info.destroyed
                        && Path::new(&info.path)
                            .file_name()
                            .is_some_and(|name| name == wanted.as_str())
                })
            })
        });
        if let Some(profile) = profile {
            self.warm_spare_renderer(profile);
        }
    }

    fn warm_spare_renderer_soon(&self, profile: EngineProfileId) {
        if self.spare_renderer_due.lock().replace(profile).is_some() {
            return;
        }
        let wait = self
            .clock()
            .sleep("ardia-spare-renderer", SPARE_RENDERER_SETTLE);
        let me = self.weak();
        self.spawn(async move {
            let _ = wait.await;
            let Some(coordinator) = me.upgrade() else {
                return;
            };
            let due = coordinator.spare_renderer_due.lock().take();
            if let Some(profile) = due {
                coordinator.warm_spare_renderer(profile);
            }
        });
    }

    fn warm_spare_renderer(&self, profile: EngineProfileId) {
        if self.is_shutting_down() {
            return;
        }
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return;
        };
        if let Err(problem) = engine.profile_command(profile, ProfileCommand::WarmSpareRenderer) {
            log::debug!("the spare renderer didn't warm: {problem}");
        }
    }

    fn bound_pages_in(&self, profile: EngineProfileId) -> usize {
        self.bridge
            .lock()
            .tab_bindings
            .values()
            .filter(|binding| binding.profile.is_some_and(|(bound, _)| bound == profile))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use ardia_engine::ProfileCommand;
    use ardia_engine::mock::MockCall;
    use parking_lot::Mutex;

    use super::SPARE_RENDERER_SETTLE;
    use crate::tab_lifecycle::tests::World;

    fn warmed(world: &World) -> usize {
        world
            .engine
            .take_calls()
            .into_iter()
            .filter(|call| {
                matches!(
                    call,
                    MockCall::Profile(_, ProfileCommand::WarmSpareRenderer)
                )
            })
            .count()
    }

    fn settle(world: &World, reading: &Mutex<Instant>) {
        world.app.poll_parked();
        *reading.lock() += SPARE_RENDERER_SETTLE;
        world.app.clock().moved();
        world.app.poll_parked();
    }

    fn stepped(count: usize) -> (World, Arc<Mutex<Instant>>) {
        let world = World::new(count);
        let reading = Arc::new(Mutex::new(Instant::now()));
        let clock = Arc::clone(&reading);
        world.app.set_clock(move || *clock.lock());
        world.engine.take_calls();
        (world, reading)
    }

    fn bound_profile(world: &World) -> ardia_engine::EngineProfileId {
        world
            .app
            .bridge
            .lock()
            .tab_bindings
            .values()
            .find_map(|binding| binding.profile.map(|(profile, _)| profile))
            .expect("a bound profile")
    }

    #[test]
    fn inserts_in_a_busy_session_warm_one_spare_renderer_once_they_settle() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (world, reading) = stepped(2);
        let profile = bound_profile(&world);
        world.app.warm_spare_renderer_after_insert(Some(profile));
        world.app.warm_spare_renderer_after_insert(Some(profile));
        world.app.poll_parked();
        assert_eq!(warmed(&world), 0, "the insert's own page loads first");
        settle(&world, &reading);
        assert_eq!(warmed(&world), 1, "back-to-back inserts share one warm-up");
        settle(&world, &reading);
        assert_eq!(warmed(&world), 0);
    }

    #[test]
    fn a_lone_page_keeps_no_spare_renderer() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (world, reading) = stepped(0);
        let profile = bound_profile(&world);
        {
            let mut bridge = world.app.bridge.lock();
            let kept = bridge.tab_bindings.keys().next().cloned();
            bridge
                .tab_bindings
                .retain(|tab, _| Some(tab) == kept.as_ref());
        }
        world.app.warm_spare_renderer_after_insert(Some(profile));
        settle(&world, &reading);
        assert_eq!(warmed(&world), 0);
    }

    #[test]
    fn a_blank_new_tab_warms_a_spare_renderer_for_its_profile() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (world, reading) = stepped(0);
        let window = world.app.store().snapshot().window_order[0].clone();
        world
            .app
            .dispatch_action(ardia_state::actions::Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab::default(),
            })
            .expect("a blank tab opens");
        settle(&world, &reading);
        assert_eq!(warmed(&world), 1);
    }
}
