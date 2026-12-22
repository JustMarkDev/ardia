use super::super::event_journal::EventJournal;
use super::*;

impl Manager {
    pub fn new(config: ManagerConfig, env: Arc<dyn V3Env>, ui: Arc<dyn UiSink>) -> Arc<Manager> {
        let manager = Self::prepare(config, env, ui);
        manager.start_journal_watch();
        manager
    }

    fn threads_that_hashed(&self) -> Vec<std::thread::ThreadId> {
        crate::plugins::official::threads_that_hashed(
            &self.official_root(),
            self.tree_hashes_before.load(Ordering::Acquire),
        )
    }

    pub fn intact_hash_passes(&self) -> usize {
        let here = std::thread::current().id();
        self.threads_that_hashed()
            .into_iter()
            .filter(|thread| *thread == here)
            .count()
    }

    pub fn intact_hash_passes_on_any_thread(&self) -> usize {
        self.threads_that_hashed().len()
    }

    pub fn intact_hash_passes_during_discovery(&self) -> usize {
        self.hashes_during_discovery.load(Ordering::Acquire)
    }

    pub fn reset_intact_hash_passes(&self) {
        self.tree_hashes_before.store(
            crate::plugins::official::tree_hashes_so_far(),
            Ordering::Release,
        );
    }
}

#[test]
fn preloading_restores_the_cursor_without_observing_or_starting_plugins() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().unwrap();
    let journal = EventJournal::open(dir.path(), true);
    let cursor = journal.record("changed", serde_json::json!({}));
    journal.flush();
    let app = crate::tab_lifecycle::tests::World::new(0).app;
    let launch = super::super::Launch::preload(&app, dir.path(), true)
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(launch.manager.journal.latest_cursor(), cursor);
    assert!(!launch.active);
    assert!(launch.manager.journal_watch.lock().is_none());
    assert!(app.plugins_v3().is_none());
    launch.manager.start_journal_watch();
    assert!(launch.manager.journal_watch.lock().is_some());
}
