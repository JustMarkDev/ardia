use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use parking_lot::Mutex;

use super::super::official::{self, Receipt};
use super::Manager;
use crate::counted;
use crate::plugins::folders::OFFICIAL_FOLDER;
use crate::plugins::official::Store;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Seen {
    pub(super) receipts: BTreeMap<String, Receipt>,
    pub(super) damaged: BTreeSet<String>,
    pub(super) legacy: BTreeSet<String>,
}

#[derive(Default)]
struct Latest {
    started: u64,
    landed: u64,
    seen: Arc<Seen>,
}

pub(super) struct Shown {
    latest: Mutex<Latest>,
    ask: SyncSender<counted::Counted<()>>,
    #[cfg(test)]
    landing: parking_lot::Condvar,
}

impl Shown {
    pub(super) fn new(
        receipts: BTreeMap<String, Receipt>,
    ) -> (Self, Receiver<counted::Counted<()>>) {
        let (ask, asked) = sync_channel(1);
        let seen = Arc::new(Seen {
            receipts,
            ..Seen::default()
        });
        let shown = Shown {
            latest: Mutex::new(Latest {
                seen,
                ..Latest::default()
            }),
            ask,
            #[cfg(test)]
            landing: parking_lot::Condvar::new(),
        };
        (shown, asked)
    }

    pub(super) fn seen(&self) -> Arc<Seen> {
        Arc::clone(&self.latest.lock().seen)
    }

    pub(super) fn ask(&self) {
        let _ = self.ask.try_send(counted::Counted::new(()));
    }

    fn begin(&self) -> u64 {
        let mut latest = self.latest.lock();
        latest.started += 1;
        latest.started
    }

    fn land(&self, read: u64, seen: Seen) -> bool {
        let mut latest = self.latest.lock();
        if read < latest.landed {
            return false;
        }
        latest.landed = read;
        #[cfg(test)]
        self.landing.notify_all();
        if *latest.seen == seen {
            return false;
        }
        latest.seen = Arc::new(seen);
        true
    }

    pub(super) fn forget(&self, name: &str) {
        {
            let mut latest = self.latest.lock();
            latest.started += 1;
            latest.landed = latest.started;
            let seen = Arc::make_mut(&mut latest.seen);
            seen.receipts.remove(name);
            seen.damaged.remove(name);
            seen.legacy.remove(name);
        }
        self.ask();
    }

    #[cfg(test)]
    fn asked_again(&self) -> bool {
        self.ask.try_send(counted::Counted::new(())).is_err()
    }

    #[cfg(test)]
    fn settle(&self) {
        let mut latest = self.latest.lock();
        let asked = latest.started;
        self.ask();
        while latest.landed <= asked {
            let waited = self
                .landing
                .wait_for(&mut latest, std::time::Duration::from_secs(60));
            assert!(!waited.timed_out(), "no read of the plugins ever landed");
        }
    }
}

impl Manager {
    pub(super) fn look_when_asked(self: &Arc<Self>, asked: Receiver<counted::Counted<()>>) {
        let manager = Arc::downgrade(self);
        let started =
            counted::utility_under("ardia-plugins-v3-shown", counted::token(), move || {
                while let Ok(ask) = asked.recv() {
                    let Some(manager) = manager.upgrade() else {
                        return;
                    };
                    ask.run(|()| {
                        if manager.look_at_officials() {
                            manager.env.changed();
                        }
                    });
                }
            });
        if started.is_err() {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't start checking official plugins for Settings");
        }
    }

    pub fn recheck_officials(&self) {
        self.shown.ask();
    }

    pub(super) fn look_at_officials(&self) -> bool {
        let read = self.shown.begin();
        let receipts = official::read_receipts(&self.config.data_dir);
        let damaged = receipts
            .iter()
            .filter(|(name, receipt)| !self.intact_cached(name, receipt))
            .map(|(name, _)| name.clone())
            .collect();
        let store = Store::new(self.config.data_dir.join(OFFICIAL_FOLDER));
        let legacy = self
            .official_catalog()
            .into_iter()
            .filter(|entry| entry.v3 && !receipts.contains_key(&entry.name))
            .map(|entry| entry.name)
            .filter(|name| {
                store
                    .active_sha(name)
                    .is_some_and(|sha| store.verified_copy(name, &sha, false).is_ok())
            })
            .collect();
        self.shown.land(
            read,
            Seen {
                receipts,
                damaged,
                legacy,
            },
        )
    }

    #[cfg(test)]
    pub fn settle_shown(&self) {
        for _ in 0..2 {
            self.shown.settle();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;

    use ardia_ui::UiHost as _;
    use ardia_ui::host::OfficialPluginState;

    use super::super::super::official::held_reads;
    use super::super::super::programs_tests::{
        Bench, bench, programs_manifest, tool, trust, write_plugin,
    };
    use super::super::super::settings_route::Route;
    use super::*;

    const WAIT: Duration = Duration::from_secs(60);

    struct StalledDisk {
        reached: Receiver<()>,
        release: Sender<()>,
        _held: held_reads::Held,
    }

    fn stall_reads(data_dir: &Path) -> StalledDisk {
        let asking = std::thread::current().id();
        let (reach, reached) = channel();
        let (release, released) = channel::<()>();
        let released = Mutex::new(released);
        let held = held_reads::hold(data_dir, move || {
            assert_ne!(
                std::thread::current().id(),
                asking,
                "Settings read the disk on its own thread"
            );
            let _ = reach.send(());
            let _ = released.lock().recv();
        });
        StalledDisk {
            reached,
            release,
            _held: held,
        }
    }

    fn write_kit(bench: &Bench) -> PathBuf {
        let dir = bench.manager.official_root().join("kit");
        write_plugin(
            &dir,
            &programs_manifest("kit", "1.0.0", &tool("kit"), ""),
            &["kit"],
        );
        trust(bench, "kit", &dir);
        dir
    }

    #[test]
    fn a_stalled_disk_never_holds_up_settings_and_drawing_it_asks_for_no_read() {
        let bench = bench();
        let manager = &bench.manager;
        let dir = write_kit(&bench);
        manager.discover();
        manager.settle_shown();
        let disk = stall_reads(&bench.data);
        std::fs::remove_dir_all(&dir).unwrap();
        manager.recheck_officials();
        disk.reached.recv_timeout(WAIT).unwrap();

        let route = Route { v3: Some(manager) };
        for _ in 0..3 {
            assert_eq!(
                manager.official_plugins()[0].state,
                OfficialPluginState::Installed
            );
            assert!(route.detail("kit").is_some_and(|kit| kit.official));
            assert!(route.user_plugins().is_empty());
            assert!(route.linked_programs("kit").is_empty());
        }
        assert!(!manager.shown.asked_again(), "a draw asked for a read");
        manager.shutdown();

        drop(disk.release);
        manager.settle_shown();
        assert_eq!(
            manager.official_plugins()[0].state,
            OfficialPluginState::Available
        );
    }

    #[test]
    fn an_installed_plugin_is_never_offered_before_the_first_read() {
        let bench = bench();
        write_kit(&bench);
        let relaunched = Manager::new(
            super::super::ManagerConfig::isolated(&bench.data, &bench.config, false),
            Arc::new(super::super::super::test_support::NoBrowser),
            Arc::new(super::super::super::test_support::Quiet),
        );
        relaunched.set_official_catalog(bench.manager.official_catalog());
        let disk = stall_reads(&bench.data);
        relaunched.recheck_officials();
        disk.reached.recv_timeout(WAIT).unwrap();
        assert_eq!(
            relaunched.official_plugins()[0].state,
            OfficialPluginState::Installed
        );
    }

    #[test]
    fn settings_asks_for_a_read_when_it_comes_forward_and_not_when_it_leaves() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let app = crate::tab_lifecycle::tests::World::new(0).app;
        let manager = super::super::super::create(&app, data.path(), true);
        app.plugins_v3.lock().replace(Arc::clone(&manager));
        let disk = stall_reads(data.path());
        app.settings_pane_shown(Some("plugins"));
        disk.reached.recv_timeout(WAIT).unwrap();
        app.settings_pane_shown(None);
        assert!(!manager.shown.asked_again());
    }

    #[derive(Clone, Copy, Debug)]
    enum Step {
        ChangeElsewhere,
        Ask,
        WorkerReads,
        WorkerLands,
        InstallCommits,
        InstallReads,
        InstallLands,
        Remove,
    }

    const STEPS: [Step; 8] = [
        Step::ChangeElsewhere,
        Step::Ask,
        Step::WorkerReads,
        Step::WorkerLands,
        Step::InstallCommits,
        Step::InstallReads,
        Step::InstallLands,
        Step::Remove,
    ];
    const LENGTH: u32 = 6;

    struct Model {
        shown: Shown,
        asked: Receiver<counted::Counted<()>>,
        installs: u32,
        kit: Option<u32>,
        elsewhere: u32,
        wanted: u32,
        committed: bool,
        unseen: bool,
        worker: Option<(u64, Seen)>,
        install: Option<(u64, Seen)>,
    }

    fn on_disk(kit: Option<u32>, elsewhere: u32) -> Seen {
        let versions = [("kit", kit), ("elsewhere", Some(elsewhere))];
        let receipts = versions
            .into_iter()
            .filter_map(|(name, version)| {
                let receipt = Receipt {
                    version: version?.to_string(),
                    ..Receipt::default()
                };
                Some((name.to_owned(), receipt))
            })
            .collect();
        Seen {
            receipts,
            ..Seen::default()
        }
    }

    impl Model {
        fn new() -> Self {
            let (shown, asked) = Shown::new(on_disk(None, 0).receipts);
            Model {
                shown,
                asked,
                installs: 0,
                kit: None,
                elsewhere: 0,
                wanted: 0,
                committed: false,
                unseen: false,
                worker: None,
                install: None,
            }
        }

        fn read(&self) -> (u64, Seen) {
            (self.shown.begin(), on_disk(self.kit, self.elsewhere))
        }

        fn land(&self, (read, seen): (u64, Seen)) {
            let before = self.shown.seen();
            let changed = self.shown.land(read, seen);
            assert_eq!(changed, *before != *self.shown.seen());
        }

        fn take(&mut self, step: Step) {
            match step {
                Step::ChangeElsewhere => self.elsewhere += 1,
                Step::Ask => {
                    self.shown.ask();
                    self.wanted = self.elsewhere;
                }
                Step::WorkerReads => {
                    if self.worker.is_none() && self.asked.try_recv().is_ok() {
                        self.worker = Some(self.read());
                    }
                }
                Step::WorkerLands => {
                    if let Some(read) = self.worker.take() {
                        self.land(read);
                    }
                }
                Step::InstallCommits => {
                    if !self.committed {
                        self.installs += 1;
                        self.kit = Some(self.installs);
                        self.committed = true;
                        self.unseen = true;
                    }
                }
                Step::InstallReads => {
                    if self.committed && self.install.is_none() {
                        self.install = Some(self.read());
                    }
                }
                Step::InstallLands => {
                    if let Some(read) = self.install.take() {
                        self.land(read);
                        self.committed = false;
                        self.unseen = false;
                    }
                }
                Step::Remove => {
                    if self.kit.take().is_some() {
                        self.shown.forget("kit");
                        self.unseen = false;
                    }
                }
            }
        }

        fn shows(&self, name: &str) -> Option<u32> {
            let seen = self.shown.seen();
            seen.receipts.get(name)?.version.parse().ok()
        }
    }

    #[test]
    fn no_order_of_reads_installs_and_removals_shows_a_stale_answer_or_drops_a_request() {
        for order in 0..STEPS.len().pow(LENGTH) {
            let steps: Vec<Step> = (0..LENGTH)
                .map(|at| STEPS[order / STEPS.len().pow(at) % STEPS.len()])
                .collect();
            let mut model = Model::new();
            for step in &steps {
                model.take(*step);
                assert!(
                    model.unseen || model.shows("kit") == model.kit,
                    "{steps:?} shows a stale answer after {step:?}"
                );
            }
            for step in [
                Step::InstallReads,
                Step::InstallLands,
                Step::WorkerLands,
                Step::WorkerReads,
                Step::WorkerLands,
            ] {
                model.take(step);
            }
            assert!(model.asked.try_recv().is_err(), "{steps:?} queued up reads");
            assert_eq!(model.shows("kit"), model.kit, "{steps:?}");
            assert!(
                model.shows("elsewhere") >= Some(model.wanted),
                "{steps:?} answered the last request with an older read"
            );
        }
    }
}
