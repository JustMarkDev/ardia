use std::time::{Duration, Instant};

use ardia_state::settled::Settled;

use super::{
    AppCoordinator, restore_choices, save_choices_then, shutdown_saving_choices_by, take_choices,
};

const CHOICES_SAVE_TIME: Duration = Duration::from_secs(1);

pub fn shutdown_by(coordinator: &AppCoordinator, deadline: Instant) -> Settled {
    stop_before_returned_choices_by(coordinator, deadline)
        .and(save_returned_choices_by(coordinator, deadline))
}

pub fn stop_before_returned_choices_by(coordinator: &AppCoordinator, deadline: Instant) -> Settled {
    shutdown_saving_choices_by(
        coordinator,
        leaving_time_to_save_choices(deadline),
        deadline,
    )
}

fn leaving_time_to_save_choices(deadline: Instant) -> Instant {
    let left = deadline.saturating_duration_since(Instant::now());
    deadline - CHOICES_SAVE_TIME.min(left / 2)
}

pub fn save_returned_choices_by(coordinator: &AppCoordinator, deadline: Instant) -> Settled {
    let drain_save = coordinator.bridge.lock().sync_init.drain_save.clone();
    let Some(_serial) = drain_save.try_lock_until(deadline) else {
        return Settled::of(false, false);
    };
    let held = take_choices(coordinator);
    if held.is_empty() {
        return Settled::DONE;
    }
    if Instant::now() >= deadline {
        restore_choices(coordinator, held);
        return Settled::of(true, false);
    }
    let saved = save_choices_then(coordinator, held, true);
    restore_choices(coordinator, saved.remaining);
    Settled::of(true, saved.ok)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_state::{IdGen, ProfileId};

    use super::super::{HeldChoice, SyncChoice};
    use super::*;

    fn app_with_a_choice_the_disk_refuses(data: &std::path::Path) -> Arc<AppCoordinator> {
        std::fs::write(
            data.join("sync.json"),
            br#"{"v":1,"enabled":true,"deviceId":"WAIT","profiles":{"p:2":{"syncId":"y"}}}"#,
        )
        .unwrap();
        std::fs::write(data.join("sync"), b"in the way of the sync store").unwrap();
        let app = AppCoordinator::new(
            Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
                "returned-choices",
            ))),
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig {
                data_dir: Some(data.to_owned()),
                scratch: true,
                ..Default::default()
            },
        );
        app.bridge.lock().sync_init.choices.push(HeldChoice {
            choice: SyncChoice::Profile(ProfileId::from("p:2"), true),
            ack: None,
        });
        app
    }

    fn saved(data: &std::path::Path) -> bool {
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(data.join("sync.json")).unwrap()).unwrap();
        doc["profiles"]["p:2"]["enabled"] == true
    }

    #[test]
    fn a_choice_refused_at_first_is_saved_by_the_quits_second_try() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let app = app_with_a_choice_the_disk_refuses(data.path());
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(stop_before_returned_choices_by(&app, deadline).finished);
        assert_eq!(app.bridge.lock().sync_init.choices.len(), 1);
        assert!(!saved(data.path()));
        std::fs::remove_file(data.path().join("sync")).unwrap();
        assert_eq!(save_returned_choices_by(&app, deadline), Settled::DONE);
        assert!(saved(data.path()), "the second try didn't save the choice");
        assert!(app.bridge.lock().sync_init.choices.is_empty());
    }

    #[test]
    fn a_second_try_behind_a_stuck_save_gives_up_at_the_deadline() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let app = app_with_a_choice_the_disk_refuses(data.path());
        let drain_save = app.bridge.lock().sync_init.drain_save.clone();
        let _stuck = drain_save.lock();
        assert!(!save_returned_choices_by(&app, Instant::now()).finished);
        assert_eq!(app.bridge.lock().sync_init.choices.len(), 1);
    }

    #[test]
    fn a_choice_refused_both_times_makes_the_quit_say_a_save_failed() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let app = app_with_a_choice_the_disk_refuses(data.path());
        let settled = shutdown_by(&app, Instant::now() + Duration::from_secs(60));
        assert!(settled.finished && !settled.succeeded);
        assert_eq!(app.bridge.lock().sync_init.choices.len(), 1);
    }
}
