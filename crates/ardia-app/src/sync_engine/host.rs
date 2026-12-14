use crate::coordinator::AppCoordinator;
use ardia_engine::{SecretValue, Services};
use ardia_state::actions::Outcome;
use ardia_state::{Action, ActionError, BrowserStore, ProfileId};
pub use ardia_sync::host::*;
use serde_json::Value;

impl MainThread for AppCoordinator {
    fn is_shutting_down(&self) -> bool {
        self.is_shutting_down()
    }

    fn on_main_thread(&self) -> bool {
        self.on_main_thread()
    }

    fn post(&self, job: MainJob) {
        self.post(move |app| job(app))
    }

    fn store(&self) -> &BrowserStore {
        self.store()
    }

    fn dispatch_action(&self, action: Action) -> Result<Outcome, ActionError> {
        self.dispatch_action(action)
    }

    fn profile_open(&self, profile: &ProfileId) -> bool {
        self.engine_profile(profile).is_some()
    }

    fn history_ready(&self, profile: &ProfileId) -> bool {
        matches!(
            self.bridge.lock().history_loaded.get(profile),
            Some(crate::history_sync::HistoryLoadState::Ready)
        )
    }

    fn bookmarks_read(&self, engine: &str) -> bool {
        crate::bookmark_engine::engine_read(engine)
    }

    fn data_dir(&self) -> Option<std::path::PathBuf> {
        self.data_dir()
    }

    fn call(
        &self,
        profile: &ProfileId,
        name: &str,
        args: Value,
        sender: std::sync::mpsc::SyncSender<Option<Value>>,
    ) -> bool {
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(profile)) else {
            return false;
        };
        let reply = Services::new(engine.as_ref(), &dir).call(name, args);
        self.spawn(async move {
            let _ = sender.send(reply.await.ok());
        });
        true
    }

    fn call_secret(
        &self,
        profile: &ProfileId,
        name: &str,
        args: Value,
        sender: std::sync::mpsc::SyncSender<Option<SecretValue>>,
    ) -> bool {
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(profile)) else {
            return false;
        };
        let reply = Services::new(engine.as_ref(), &dir).call_secret(name, args);
        self.spawn(async move {
            let _ = sender.send(reply.await.ok());
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::BrowserState;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use std::sync::{Arc, atomic::AtomicBool};
    use std::time::Duration;

    fn coordinator() -> Arc<AppCoordinator> {
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("sync-host"),
        ));
        let engine: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        app
    }

    #[test]
    fn main_thread_jobs_run_inline_instead_of_waiting_on_their_own_pump() {
        let app = coordinator();
        let host = SyncHost::new(
            app.store.clone(),
            Some(app.weak()),
            Arc::new(AtomicBool::new(false)),
        );
        let started = std::time::Instant::now();
        assert_eq!(host.on_main(Duration::from_secs(3), |_| 7), Some(7));
        let windows = app.store.snapshot().windows.len();
        let opened = host.dispatch_started_by_sync(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: Some(ProfileId::new("default")),
            url: Some("https://example.com/".to_owned()),
            frame: None,
        });
        assert!(opened.is_ok(), "{opened:?}");
        assert_eq!(app.store.snapshot().windows.len(), windows + 1);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[cfg(unix)]
    #[test]
    fn cold_start_and_quit_mark_races() {
        use crate::race_lab::{Lab, LabOptions};
        let lab = Lab::new(LabOptions {
            data_dir: true,
            telemetry: false,
            prepare_data: None,
        });
        let host = SyncHost::new(
            lab.app.store.clone(),
            Some(lab.app.weak()),
            Arc::new(AtomicBool::new(false)),
        );
        crate::sync_engine::session_marks::write_store_mark(&host, "sm-before".into());
        lab.settle();
        assert_eq!(lab.app.store.snapshot().sync_mark(), "sm-before");
        crate::sync_engine::session_marks::write_store_mark(&host, "sm-late".into());
        lab.quit();
        lab.settle();
        assert_eq!(lab.app.store.snapshot().sync_mark(), "sm-before");
    }
}
