use super::*;
use std::sync::atomic::Ordering;

#[test]
fn steps_and_states_match_the_old_writer() {
    let ours = |id: &str| Disk::Ours(id.into());
    assert_eq!(step("default", &ours("plum"), false), Step::Clear);
    assert_eq!(step("default", &Disk::None, true), Step::Keep);
    assert_eq!(step("default", &Disk::Foreign, true), Step::Keep);
    assert_eq!(step("plum", &ours("plum"), false), Step::Keep);
    assert_eq!(step("plum", &ours("noir"), false), Step::Write);
    assert_eq!(step("plum", &Disk::None, false), Step::Write);
    assert_eq!(step("plum", &Disk::Foreign, false), Step::Keep);
    assert_eq!(step("plum", &Disk::Foreign, true), Step::Write);
    assert_eq!(state("default", &ours("plum")), "missing");
    assert_eq!(state("default", &Disk::Foreign), "other");
    assert_eq!(state("plum", &Disk::Foreign), "other");
    assert_eq!(state("default", &Disk::None), "default");
    assert_eq!(state("plum", &ours("plum")), "picked");
    assert_eq!(state("plum", &ours("noir")), "missing");
    assert_eq!(state("plum", &Disk::None), "missing");
}

#[test]
fn the_engines_alert_helpers_are_found_and_keep_their_own_records() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("Ardia.app");
    let helpers = app.join(ENGINE_HELPERS);
    for name in [
        "Chromium Helper.app",
        "Chromium Helper (Alerts).app",
        "Chromium Helper (Aperitif Alerts).app",
        "Chromium Helper (GPU).app",
    ] {
        std::fs::create_dir_all(helpers.join(name)).unwrap();
    }
    std::fs::write(helpers.join("Fake (Alerts).app"), b"").unwrap();
    let found = alert_helpers(&app);
    assert_eq!(
        found,
        vec![
            helpers.join("Chromium Helper (Alerts).app"),
            helpers.join("Chromium Helper (Aperitif Alerts).app"),
        ]
    );
    assert_eq!(
        helper_written_key(&found[0]),
        "ACAppIconWritten.ChromiumHelperAlerts"
    );
    assert_ne!(helper_written_key(&found[0]), helper_written_key(&found[1]));
    assert!(alert_helpers(&dir.path().join("Missing.app")).is_empty());
}

#[test]
fn remembered_fingerprints_keep_the_newest_32() {
    let mut written = Vec::new();
    for n in 0..40 {
        written = remembered(&written, &format!("fp{n}"), "plum");
    }
    assert_eq!(written.len(), WRITTEN_LIMIT);
    assert_eq!(written[0].0, "fp8");
    let again = remembered(&written, "fp8", "noir");
    assert_eq!(again.last(), Some(&("fp8".to_owned(), "noir".to_owned())));
    assert_eq!(again.len(), WRITTEN_LIMIT);
    assert_eq!(disk_of(Some("fp8"), &again), Disk::Ours("noir".into()));
    assert_eq!(disk_of(Some("zz"), &again), Disk::Foreign);
    assert_eq!(disk_of(None, &again), Disk::None);
}

struct FakeDisk {
    icon: Mutex<Option<String>>,
    written: Mutex<Vec<(String, String)>>,
    writable: bool,
    reregistered: std::sync::atomic::AtomicUsize,
    refuses_registration: std::sync::atomic::AtomicBool,
    skips_registration: std::sync::atomic::AtomicBool,
    registrations: std::sync::atomic::AtomicUsize,
    refusals: std::sync::atomic::AtomicUsize,
    pending: Mutex<bool>,
    damaged: std::sync::atomic::AtomicBool,
    fails_writes: std::sync::atomic::AtomicBool,
    pick: Mutex<Option<Pick>>,
    unreadable: std::sync::atomic::AtomicBool,
    finder_races: Mutex<Option<String>>,
    fork_unreadable: std::sync::atomic::AtomicBool,
    on_identity: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    finder_touches: Mutex<Option<String>>,
    touched: Mutex<Option<String>>,
    turn: Mutex<()>,
    queued: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

impl IconDisk for FakeDisk {
    fn written(&self) -> Vec<(String, String)> {
        self.written.lock().unwrap().clone()
    }
    fn remember(&self, written: Vec<(String, String)>) {
        *self.written.lock().unwrap() = written;
    }
    fn probe(&self) -> IconProbe {
        if self.damaged.load(Ordering::SeqCst) {
            return IconProbe::Damaged;
        }
        match self.icon.lock().unwrap().as_ref() {
            Some(_) if self.fork_unreadable.load(Ordering::SeqCst) => IconProbe::Unreadable,
            Some(id) => IconProbe::Valid(format!("fp-{id}")),
            None => IconProbe::None,
        }
    }
    fn writable(&self) -> bool {
        self.writable
    }
    fn identity(&self) -> IconIdentity {
        let touched = self.touched.lock().unwrap().clone();
        let identity = if let Some(touched) = touched {
            IconIdentity::Known(touched)
        } else if self.unreadable.load(Ordering::SeqCst) {
            IconIdentity::Unknown
        } else {
            match self.icon.lock().unwrap().as_ref() {
                Some(id) => IconIdentity::Known(format!("id-{id}")),
                None => IconIdentity::Absent,
            }
        };
        let hook = self.on_identity.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        identity
    }
    fn exclusive(&self) -> Turn<'_> {
        if let Some(queued) = self.queued.lock().unwrap().take() {
            queued.send(()).unwrap();
        }
        Turn::of(&self.turn)
    }
    fn set_icon(&self, _turn: &Turn<'_>, id: Option<&str>, planned: &Planned) -> bool {
        if let Some(users) = self.finder_races.lock().unwrap().take() {
            self.damaged.store(false, Ordering::SeqCst);
            *self.icon.lock().unwrap() = Some(users);
        }
        if let Some(touched) = self.finder_touches.lock().unwrap().take() {
            *self.touched.lock().unwrap() = Some(touched);
        }
        if self.fails_writes.load(Ordering::SeqCst)
            || self.probe() != planned.probe
            || self.identity() != planned.identity
        {
            return false;
        }
        *self.touched.lock().unwrap() = None;
        self.damaged.store(false, Ordering::SeqCst);
        *self.icon.lock().unwrap() = id.map(str::to_owned);
        true
    }
    fn reregister(&self) -> Registration {
        self.reregistered.fetch_add(1, Ordering::SeqCst);
        if self.skips_registration.load(Ordering::SeqCst) {
            Registration::Skipped
        } else if self.refuses_registration.load(Ordering::SeqCst) {
            self.refusals.fetch_add(1, Ordering::SeqCst);
            Registration::Refused
        } else {
            self.registrations.fetch_add(1, Ordering::SeqCst);
            Registration::Registered
        }
    }
    fn refresh_pending(&self) -> bool {
        *self.pending.lock().unwrap()
    }
    fn set_refresh_pending(&self, pending: bool) {
        *self.pending.lock().unwrap() = pending;
    }
    fn pick(&self) -> Option<Pick> {
        self.pick.lock().unwrap().clone()
    }
    fn set_pick(&self, pick: Option<&Pick>) {
        *self.pick.lock().unwrap() = pick.cloned();
    }
}

fn fake(icon: Option<&str>, writable: bool) -> Arc<FakeDisk> {
    Arc::new(FakeDisk {
        icon: Mutex::new(icon.map(str::to_owned)),
        written: Mutex::new(Vec::new()),
        writable,
        reregistered: std::sync::atomic::AtomicUsize::new(0),
        refuses_registration: std::sync::atomic::AtomicBool::new(false),
        skips_registration: std::sync::atomic::AtomicBool::new(false),
        registrations: std::sync::atomic::AtomicUsize::new(0),
        refusals: std::sync::atomic::AtomicUsize::new(0),
        pending: Mutex::new(false),
        damaged: std::sync::atomic::AtomicBool::new(false),
        fails_writes: std::sync::atomic::AtomicBool::new(false),
        pick: Mutex::new(None),
        unreadable: std::sync::atomic::AtomicBool::new(false),
        finder_races: Mutex::new(None),
        fork_unreadable: std::sync::atomic::AtomicBool::new(false),
        on_identity: Mutex::new(None),
        finder_touches: Mutex::new(None),
        touched: Mutex::new(None),
        turn: Mutex::new(()),
        queued: Mutex::new(None),
    })
}

fn sync(writer: &BundleIconWriter, shown: &str, chosen: bool) -> Option<Step> {
    let t = writer.ticket(chosen.then_some(shown));
    writer.sync_now(t, shown).map(|s| s.step)
}

#[test]
fn a_sync_queued_behind_another_icon_write_plans_after_that_write_lands() {
    let disk = fake(None, true);
    let writer = BundleIconWriter::new(disk.clone());
    let held = disk.exclusive();
    let (queued, waiting) = std::sync::mpsc::channel();
    *disk.queued.lock().unwrap() = Some(queued);
    let ticket = writer.ticket(Some("noir"));
    let synced = std::thread::scope(|scope| {
        let worker = scope.spawn(|| writer.sync_now(ticket, "noir"));
        waiting.recv().unwrap();
        *disk.icon.lock().unwrap() = Some("plum".into());
        disk.remember(remembered(&[], "fp-plum", "plum"));
        drop(held);
        worker.join().unwrap()
    });
    assert_eq!(
        synced,
        Some(Synced {
            step: Step::Write,
            ok: true
        })
    );
    assert_eq!(*disk.icon.lock().unwrap(), Some("noir".into()));
    assert_eq!(writer.state_now("noir"), "picked");
    assert_eq!(writer.waiting_pick(), None);
}

#[test]
fn a_superseded_sync_never_waits_for_or_writes_after_the_icon_lock() {
    let disk = fake(None, true);
    let writer = BundleIconWriter::new(disk.clone());
    let (queued, untouched) = std::sync::mpsc::channel();
    *disk.queued.lock().unwrap() = Some(queued);
    let stale = writer.ticket(Some("plum"));
    writer.ticket(Some("noir"));
    assert_eq!(writer.sync_now(stale, "plum"), None);
    assert!(untouched.try_recv().is_err());
    assert!(disk.queued.lock().unwrap().take().is_some());

    let held = disk.exclusive();
    let (queued, waiting) = std::sync::mpsc::channel();
    *disk.queued.lock().unwrap() = Some(queued);
    let ticket = writer.ticket(Some("plum"));
    let synced = std::thread::scope(|scope| {
        let worker = scope.spawn(|| writer.sync_now(ticket, "plum"));
        waiting.recv().unwrap();
        writer.ticket(Some("noir"));
        drop(held);
        worker.join().unwrap()
    });
    assert_eq!(synced, None);
    assert_eq!(*disk.icon.lock().unwrap(), None);
    assert_eq!(
        writer.waiting_pick().map(|pick| pick.id),
        Some("noir".into())
    );
}

#[test]
fn a_refused_clear_is_retried_on_the_next_launch_and_only_once() {
    let disk = fake(None, true);
    let first = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&first, "flat", true), Some(Step::Write));
    assert!(!*disk.pending.lock().unwrap());

    disk.refuses_registration.store(true, Ordering::SeqCst);
    assert_eq!(sync(&first, "default", true), Some(Step::Clear));
    assert_eq!(*disk.icon.lock().unwrap(), None);
    assert!(*disk.pending.lock().unwrap());
    assert_eq!(reregistered(&disk), 2);

    disk.refuses_registration.store(false, Ordering::SeqCst);
    let second = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&second, "default", false), Some(Step::Keep));
    assert_eq!(reregistered(&disk), 3);
    assert!(!*disk.pending.lock().unwrap());

    let third = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&third, "default", false), Some(Step::Keep));
    assert_eq!(reregistered(&disk), 3);
}

#[test]
fn a_pick_before_registration_is_enabled_registers_once_it_is() {
    let disk = fake(None, true);
    disk.skips_registration.store(true, Ordering::SeqCst);
    let writer = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&writer, "flat", true), Some(Step::Write));
    assert_eq!(disk.registrations.load(Ordering::SeqCst), 0);
    assert!(*disk.pending.lock().unwrap());

    disk.skips_registration.store(false, Ordering::SeqCst);
    assert_eq!(sync(&writer, "flat", false), Some(Step::Keep));
    assert_eq!(disk.registrations.load(Ordering::SeqCst), 1);
    assert_eq!(disk.refusals.load(Ordering::SeqCst), 0);
    assert!(!*disk.pending.lock().unwrap());

    assert_eq!(sync(&writer, "flat", false), Some(Step::Keep));
    assert_eq!(disk.registrations.load(Ordering::SeqCst), 1);
}

#[test]
fn each_bundle_keeps_its_own_pending_refresh_marker() {
    assert_eq!(
        refresh_pending_key(WRITTEN_KEY),
        "ACAppIconWritten.RefreshPending"
    );
    let helper = helper_written_key(Path::new("Chromium Helper (Alerts).app"));
    assert_eq!(
        refresh_pending_key(&helper),
        "ACAppIconWritten.ChromiumHelperAlerts.RefreshPending"
    );
    assert_ne!(refresh_pending_key(WRITTEN_KEY), helper);
}

#[test]
fn registration_answers_map_to_refresh_states() {
    assert_eq!(refresh_after(Registration::Registered), Refresh::Current);
    assert_eq!(refresh_after(Registration::Refused), Refresh::Pending);
    assert_eq!(refresh_after(Registration::Skipped), Refresh::Pending);
}

fn reregistered(disk: &FakeDisk) -> usize {
    disk.reregistered.load(Ordering::SeqCst)
}

#[test]
fn a_written_or_cleared_icon_is_registered_again_so_notifications_draw_it() {
    let disk = fake(None, true);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("flat"));
    assert_eq!(
        writer.sync_now(t, "flat").map(|s| s.step),
        Some(Step::Write)
    );
    assert_eq!(reregistered(&disk), 1);
    let t = writer.ticket(Some("noir"));
    assert_eq!(
        writer.sync_now(t, "noir").map(|s| s.step),
        Some(Step::Write)
    );
    assert_eq!(reregistered(&disk), 2);
    let t = writer.ticket(Some("default"));
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Clear)
    );
    assert_eq!(reregistered(&disk), 3);
}

#[test]
fn a_launch_that_finds_the_pick_on_disk_registers_it_once() {
    let disk = fake(None, true);
    let picked = BundleIconWriter::new(disk.clone());
    let t = picked.ticket(Some("flat"));
    assert_eq!(
        picked.sync_now(t, "flat").map(|s| s.step),
        Some(Step::Write)
    );
    disk.reregistered.store(0, Ordering::SeqCst);

    let relaunched = BundleIconWriter::new(disk.clone());
    let t = relaunched.ticket(None);
    assert_eq!(
        relaunched.sync_now(t, "flat").map(|s| s.step),
        Some(Step::Keep)
    );
    assert_eq!(reregistered(&disk), 1);
    let t = relaunched.ticket(None);
    assert_eq!(
        relaunched.sync_now(t, "flat").map(|s| s.step),
        Some(Step::Keep)
    );
    assert_eq!(reregistered(&disk), 1);
}

#[test]
fn nothing_is_registered_when_the_icon_on_disk_is_not_ours_or_unchanged() {
    let users = fake(Some("mine"), true);
    let writer = BundleIconWriter::new(users.clone());
    let t = writer.ticket(None);
    assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
    assert_eq!(reregistered(&users), 0);

    let plain = fake(None, true);
    let writer = BundleIconWriter::new(plain.clone());
    let t = writer.ticket(None);
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Keep)
    );
    assert_eq!(reregistered(&plain), 0);

    let read_only = fake(None, false);
    let writer = BundleIconWriter::new(read_only.clone());
    let t = writer.ticket(Some("flat"));
    assert_eq!(
        writer.sync_now(t, "flat"),
        Some(Synced {
            step: Step::Write,
            ok: false
        })
    );
    assert_eq!(reregistered(&read_only), 0);
}

#[test]
fn reregisters_follows_changes_pending_refreshes_and_a_first_kept_pick() {
    use Refresh::{Current, Pending, Unknown};
    let ours = |id: &str| Disk::Ours(id.into());
    let none = Disk::None;
    assert!(reregisters(Step::Write, true, true, &none, "flat", Current));
    assert!(!reregisters(
        Step::Write,
        false,
        true,
        &none,
        "flat",
        Unknown
    ));
    assert!(reregisters(
        Step::Write,
        false,
        true,
        &none,
        "flat",
        Pending
    ));
    assert!(reregisters(
        Step::Clear,
        true,
        true,
        &ours("flat"),
        "default",
        Current
    ));
    assert!(!reregisters(
        Step::Clear,
        false,
        true,
        &ours("flat"),
        "default",
        Unknown
    ));
    assert!(reregisters(
        Step::Keep,
        true,
        true,
        &ours("flat"),
        "flat",
        Unknown
    ));
    assert!(!reregisters(
        Step::Keep,
        true,
        true,
        &ours("flat"),
        "flat",
        Current
    ));
    assert!(!reregisters(
        Step::Keep,
        true,
        false,
        &ours("flat"),
        "flat",
        Unknown
    ));
    assert!(!reregisters(
        Step::Keep,
        true,
        false,
        &none,
        "default",
        Pending
    ));
    assert!(reregisters(
        Step::Keep,
        true,
        true,
        &none,
        "default",
        Pending
    ));
    assert!(reregisters(
        Step::Keep,
        true,
        true,
        &ours("noir"),
        "flat",
        Pending
    ));
    assert!(!reregisters(
        Step::Keep,
        true,
        true,
        &Disk::Foreign,
        "flat",
        Unknown
    ));
    assert!(!reregisters(
        Step::Keep,
        true,
        true,
        &none,
        "default",
        Unknown
    ));
}

#[test]
fn a_refused_refresh_of_a_second_pick_is_retried_after_the_first_succeeded() {
    let disk = fake(None, true);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("flat"));
    assert_eq!(
        writer.sync_now(t, "flat").map(|s| s.step),
        Some(Step::Write)
    );
    assert_eq!(reregistered(&disk), 1);

    disk.refuses_registration.store(true, Ordering::SeqCst);
    let t = writer.ticket(Some("noir"));
    assert_eq!(
        writer.sync_now(t, "noir").map(|s| s.step),
        Some(Step::Write)
    );
    assert_eq!(reregistered(&disk), 2);

    disk.refuses_registration.store(false, Ordering::SeqCst);
    let t = writer.ticket(None);
    assert_eq!(writer.sync_now(t, "noir").map(|s| s.step), Some(Step::Keep));
    assert_eq!(reregistered(&disk), 3);

    let t = writer.ticket(None);
    assert_eq!(writer.sync_now(t, "noir").map(|s| s.step), Some(Step::Keep));
    assert_eq!(reregistered(&disk), 3);
}

#[test]
fn a_refused_refresh_after_clearing_to_default_is_retried() {
    let disk = fake(None, true);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("flat"));
    assert_eq!(
        writer.sync_now(t, "flat").map(|s| s.step),
        Some(Step::Write)
    );
    assert_eq!(reregistered(&disk), 1);

    disk.refuses_registration.store(true, Ordering::SeqCst);
    let t = writer.ticket(Some("default"));
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Clear)
    );
    assert_eq!(*disk.icon.lock().unwrap(), None);
    assert_eq!(reregistered(&disk), 2);

    disk.refuses_registration.store(false, Ordering::SeqCst);
    let t = writer.ticket(None);
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Keep)
    );
    assert_eq!(reregistered(&disk), 3);

    let t = writer.ticket(None);
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Keep)
    );
    assert_eq!(reregistered(&disk), 3);
}

#[test]
fn a_fresh_launch_on_the_default_icon_never_registers() {
    let disk = fake(None, true);
    let writer = BundleIconWriter::new(disk.clone());
    for _ in 0..3 {
        let t = writer.ticket(None);
        assert_eq!(
            writer.sync_now(t, "default").map(|s| s.step),
            Some(Step::Keep)
        );
    }
    assert_eq!(reregistered(&disk), 0);
}

#[test]
fn a_read_only_bundle_carrying_the_pick_is_not_registered_at_launch() {
    let disk = fake(Some("flat"), false);
    *disk.written.lock().unwrap() = vec![("fp-flat".to_owned(), "flat".to_owned())];
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(None);
    assert_eq!(writer.state_now("flat"), "picked");
    assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
    assert_eq!(reregistered(&disk), 0);
}

#[test]
fn a_refused_registration_is_tried_again_on_the_next_sync() {
    let disk = fake(None, true);
    disk.refuses_registration.store(true, Ordering::SeqCst);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("flat"));
    assert_eq!(
        writer.sync_now(t, "flat").map(|s| s.step),
        Some(Step::Write)
    );
    assert_eq!(reregistered(&disk), 1);

    disk.refuses_registration.store(false, Ordering::SeqCst);
    let t = writer.ticket(Some("flat"));
    assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
    assert_eq!(reregistered(&disk), 2);

    let t = writer.ticket(None);
    assert_eq!(writer.sync_now(t, "flat").map(|s| s.step), Some(Step::Keep));
    assert_eq!(reregistered(&disk), 2);
}

#[cfg(unix)]
#[test]
fn registration_only_follows_the_bundle_it_was_made_for() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("Ardia.app");
    std::fs::create_dir(&app).unwrap();
    let identity = bundle_identity(&app);
    assert!(identity.is_some());
    assert!(still_names(&app, identity));
    assert!(!still_names(&app, None));

    let moved = dir.path().join("Old.app");
    std::fs::rename(&app, &moved).unwrap();
    std::fs::create_dir(&app).unwrap();
    assert!(
        !still_names(&app, identity),
        "a new folder at the same path"
    );

    std::fs::remove_dir(&app).unwrap();
    std::os::unix::fs::symlink(&moved, &app).unwrap();
    assert!(!still_names(&app, identity), "a symlink to the original");
    assert_eq!(bundle_identity(&app), None);

    std::fs::remove_file(&app).unwrap();
    std::fs::write(&app, b"").unwrap();
    assert_eq!(bundle_identity(&app), None);
    assert_eq!(bundle_identity(&dir.path().join("Missing.app")), None);
}

#[test]
fn scratch_instances_never_change_or_register_the_installed_bundle() {
    assert!(bundle_changes_allowed(false));
    assert!(!bundle_changes_allowed(true));
}

#[test]
fn a_pick_writes_owns_and_clears_only_its_own_icon() {
    let disk = fake(None, true);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("plum"));
    assert_eq!(
        writer.sync_now(t, "plum"),
        Some(Synced {
            step: Step::Write,
            ok: true
        })
    );
    assert_eq!(writer.state_now("plum"), "picked");
    let t = writer.ticket(None);
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Clear)
    );
    assert_eq!(*disk.icon.lock().unwrap(), None);
    assert_eq!(writer.state_now("default"), "default");
}

#[test]
fn a_users_finder_icon_is_replaced_only_by_a_pick() {
    let disk = fake(Some("mine"), true);
    let writer = BundleIconWriter::new(disk);
    let t = writer.ticket(None);
    assert_eq!(writer.sync_now(t, "plum").map(|s| s.step), Some(Step::Keep));
    assert_eq!(writer.state_now("plum"), "other");
    let picked = writer.ticket(Some("plum"));
    let launch = writer.ticket(None);
    assert_eq!(writer.sync_now(picked, "plum"), None, "a later sync wins");
    assert_eq!(
        writer.sync_now(launch, "plum").map(|s| s.step),
        Some(Step::Write),
        "the later sync keeps the pick's right to replace"
    );
}

#[test]
fn a_read_only_install_is_left_alone() {
    let disk = fake(None, false);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("plum"));
    assert_eq!(
        writer.sync_now(t, "plum"),
        Some(Synced {
            step: Step::Write,
            ok: false
        })
    );
    assert_eq!(*disk.icon.lock().unwrap(), None);
}

#[test]
fn a_damaged_icon_is_replaced_by_a_pick_or_cleared_for_default() {
    assert_eq!(state("default", &Disk::Damaged), "missing");
    assert_eq!(state("plum", &Disk::Damaged), "missing");
    for (shown, chosen, expected, left, settled) in [
        ("default", false, Step::Clear, None, "default"),
        ("default", true, Step::Clear, None, "default"),
        ("plum", false, Step::Write, Some("plum"), "picked"),
        ("plum", true, Step::Write, Some("plum"), "picked"),
    ] {
        let disk = fake(None, true);
        disk.damaged.store(true, Ordering::SeqCst);
        let writer = BundleIconWriter::new(disk.clone());
        let t = writer.ticket(chosen.then_some(shown));
        assert_eq!(
            writer.sync_now(t, shown),
            Some(Synced {
                step: expected,
                ok: true
            }),
            "{shown} chosen={chosen}"
        );
        assert_eq!(disk.icon.lock().unwrap().as_deref(), left);
        assert_eq!(reregistered(&disk), 1);
        assert_eq!(writer.state_now(shown), settled);
    }
}

fn picked_under_tinted(disk: &Arc<FakeDisk>) -> Arc<BundleIconWriter> {
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("plum"));
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Keep)
    );
    writer
}

#[test]
fn a_pick_made_under_tinted_replaces_the_users_icon_once_the_style_returns() {
    let disk = fake(Some("mine"), true);
    let writer = picked_under_tinted(&disk);
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    assert_eq!(
        writer.waiting_pick().map(|pick| pick.id),
        Some("plum".into())
    );
    assert_eq!(sync(&writer, "plum", false), Some(Step::Write));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
    assert_eq!(writer.waiting_pick(), None);
    assert_eq!(*disk.pick.lock().unwrap(), None);
}

#[test]
fn a_pick_waiting_under_tinted_survives_a_relaunch() {
    let disk = fake(Some("mine"), true);
    drop(picked_under_tinted(&disk));
    assert_eq!(
        *disk.pick.lock().unwrap(),
        Some(Pick {
            id: "plum".into(),
            replaces: Some("id-mine".into())
        })
    );
    let relaunched = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&relaunched, "plum", false), Some(Step::Write));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
    assert_eq!(*disk.pick.lock().unwrap(), None);
}

#[test]
fn a_pick_that_couldnt_be_written_still_replaces_the_users_icon_once_it_can_be() {
    let disk = fake(Some("mine"), true);
    disk.fails_writes.store(true, Ordering::SeqCst);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("plum"));
    assert_eq!(
        writer.sync_now(t, "plum"),
        Some(Synced {
            step: Step::Write,
            ok: false
        })
    );
    assert!(disk.pick.lock().unwrap().is_some());

    disk.fails_writes.store(false, Ordering::SeqCst);
    let relaunched = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&relaunched, "plum", false), Some(Step::Write));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
    assert_eq!(*disk.pick.lock().unwrap(), None);
}

#[test]
fn a_finder_icon_set_while_a_pick_waits_stays_the_users() {
    let disk = fake(Some("mine"), true);
    let writer = picked_under_tinted(&disk);
    *disk.icon.lock().unwrap() = Some("newer".into());
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("newer"));
    assert_eq!(writer.waiting_pick(), None);

    *disk.icon.lock().unwrap() = Some("mine".into());
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
}

#[test]
fn a_finder_icon_set_on_a_plain_bundle_while_a_pick_waits_stays_the_users() {
    let disk = fake(None, true);
    let writer = picked_under_tinted(&disk);
    assert_eq!(
        writer.waiting_pick(),
        Some(Pick {
            id: "plum".into(),
            replaces: None
        })
    );
    *disk.icon.lock().unwrap() = Some("mine".into());
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    assert_eq!(writer.waiting_pick(), None);
}

#[test]
fn a_newer_pick_takes_over_the_waiting_one() {
    let disk = fake(Some("mine"), true);
    let writer = picked_under_tinted(&disk);
    let t = writer.ticket(Some("ocean"));
    assert_eq!(
        writer.sync_now(t, "default").map(|s| s.step),
        Some(Step::Keep)
    );
    assert_eq!(
        writer.waiting_pick().map(|pick| pick.id),
        Some("ocean".into())
    );
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(sync(&writer, "ocean", false), Some(Step::Write));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("ocean"));
}

#[test]
fn a_pick_is_stored_the_moment_it_is_made() {
    let disk = fake(Some("mine"), true);
    let writer = BundleIconWriter::new(disk.clone());
    writer.ticket(Some("plum"));
    assert_eq!(
        *disk.pick.lock().unwrap(),
        Some(Pick {
            id: "plum".into(),
            replaces: Some("id-mine".into())
        })
    );
    drop(writer);
    let relaunched = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&relaunched, "plum", false), Some(Step::Write));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
}

#[test]
fn a_finder_icon_set_between_the_click_and_the_worker_stays_the_users() {
    let disk = fake(Some("mine"), true);
    let writer = BundleIconWriter::new(disk.clone());
    let t = writer.ticket(Some("plum"));
    *disk.icon.lock().unwrap() = Some("newer".into());
    assert_eq!(writer.sync_now(t, "plum").map(|s| s.step), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("newer"));
    assert_eq!(writer.waiting_pick(), None);
}

#[test]
fn an_unreadable_icon_never_authorizes_a_pick() {
    let disk = fake(Some("mine"), true);
    disk.unreadable.store(true, Ordering::SeqCst);
    let writer = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&writer, "plum", true), Some(Step::Keep));
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
}

#[test]
fn a_pick_waits_out_an_icon_it_cant_read_for_a_moment() {
    let disk = fake(Some("mine"), true);
    let writer = picked_under_tinted(&disk);
    disk.unreadable.store(true, Ordering::SeqCst);
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    assert!(writer.waiting_pick().is_some());
    disk.unreadable.store(false, Ordering::SeqCst);
    assert_eq!(sync(&writer, "plum", false), Some(Step::Write));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
}

#[test]
fn a_repair_or_pick_never_writes_over_an_icon_finder_set_after_the_probe() {
    let damaged = fake(None, true);
    damaged.damaged.store(true, Ordering::SeqCst);
    *damaged.finder_races.lock().unwrap() = Some("mine".into());
    let writer = BundleIconWriter::new(damaged.clone());
    let t = writer.ticket(None);
    assert_eq!(
        writer.sync_now(t, "default"),
        Some(Synced {
            step: Step::Clear,
            ok: false
        })
    );
    assert_eq!(damaged.icon.lock().unwrap().as_deref(), Some("mine"));

    let users = fake(Some("mine"), true);
    let writer = picked_under_tinted(&users);
    *users.finder_races.lock().unwrap() = Some("newer".into());
    assert_eq!(
        writer.sync_now(writer.ticket(None), "plum"),
        Some(Synced {
            step: Step::Write,
            ok: false
        })
    );
    assert_eq!(users.icon.lock().unwrap().as_deref(), Some("newer"));
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(users.icon.lock().unwrap().as_deref(), Some("newer"));
    assert_eq!(writer.waiting_pick(), None);
}

#[test]
fn an_icon_whose_fork_cant_be_read_never_authorizes_or_retires_a_pick() {
    let disk = fake(Some("mine"), true);
    disk.fork_unreadable.store(true, Ordering::SeqCst);
    let writer = BundleIconWriter::new(disk.clone());
    assert_eq!(sync(&writer, "plum", true), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    assert_eq!(
        writer.waiting_pick().map(|pick| pick.id),
        Some("plum".into())
    );
    assert_eq!(sync(&writer, "default", true), Some(Step::Keep));
    assert_eq!(
        writer.waiting_pick().map(|pick| pick.id),
        Some("default".into()),
        "a Default pick waits too while the icon can't be read"
    );
    assert_eq!(sync(&writer, "plum", true), Some(Step::Keep));
    disk.fork_unreadable.store(false, Ordering::SeqCst);
    assert_eq!(sync(&writer, "plum", false), Some(Step::Write));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
    assert_eq!(writer.waiting_pick(), None);
}

#[test]
fn an_older_worker_never_retires_a_pick_made_while_it_ran() {
    let disk = fake(Some("mine"), true);
    let writer = BundleIconWriter::new(disk.clone());
    let older = writer.ticket(None);
    let newer = Arc::new(Mutex::new(None));
    let finder = Arc::clone(&disk);
    let clicked = Arc::clone(&writer);
    let made = Arc::clone(&newer);
    *disk.on_identity.lock().unwrap() = Some(Box::new(move || {
        *finder.icon.lock().unwrap() = Some("newer".into());
        *made.lock().unwrap() = Some(clicked.ticket(Some("plum")));
    }));
    assert_eq!(
        writer.sync_now(older, "plum").map(|s| s.step),
        Some(Step::Keep)
    );
    assert_eq!(
        writer.waiting_pick(),
        Some(Pick {
            id: "plum".into(),
            replaces: Some("id-newer".into())
        })
    );
    let newer = newer.lock().unwrap().take().expect("the pick was made");
    assert_eq!(
        writer.sync_now(newer, "plum").map(|s| s.step),
        Some(Step::Write)
    );
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("plum"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_bare_flag_repair_clears_only_the_flag_and_never_while_an_icon_file_exists() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Bare.app");
    std::fs::create_dir_all(&bundle).unwrap();
    set_custom_icon_flag(&bundle);
    std::fs::write(custom_icon_path(&bundle), []).unwrap();
    assert!(!clear_bare_custom_icon_flag(&bundle));
    assert!(has_custom_icon_flag(&bundle));
    assert!(has_custom_icon(&bundle));
    std::fs::remove_file(custom_icon_path(&bundle)).unwrap();
    assert!(clear_bare_custom_icon_flag(&bundle));
    assert!(!has_custom_icon_flag(&bundle));
    assert!(clear_bare_custom_icon_flag(&bundle));
}

#[cfg(target_os = "macos")]
#[test]
fn a_bare_flag_that_cant_be_read_is_never_reported_cleared() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let sealed = dir.path().join("Sealed");
    let bundle = sealed.join("Bare.app");
    std::fs::create_dir_all(&bundle).unwrap();
    set_custom_icon_flag(&bundle);
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let cleared = clear_bare_custom_icon_flag(&bundle);
    std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!cleared);
    assert!(has_custom_icon_flag(&bundle));
}

#[test]
fn a_write_skips_an_icon_finder_touched_after_the_probe() {
    let disk = fake(Some("mine"), true);
    let writer = picked_under_tinted(&disk);
    *disk.finder_touches.lock().unwrap() = Some("touched".into());
    assert_eq!(
        writer.sync_now(writer.ticket(None), "plum"),
        Some(Synced {
            step: Step::Write,
            ok: false
        })
    );
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    assert!(writer.waiting_pick().is_some());
    assert_eq!(sync(&writer, "plum", false), Some(Step::Keep));
    assert_eq!(disk.icon.lock().unwrap().as_deref(), Some("mine"));
    assert_eq!(writer.waiting_pick(), None);
}

#[test]
fn picks_follow_the_icon_they_were_made_over() {
    let plum = |replaces: Option<&str>| Pick {
        id: "plum".into(),
        replaces: replaces.map(str::to_owned),
    };
    assert!(pick_allows(&plum(Some("a")), "plum", Some("a")));
    assert!(!pick_allows(&plum(Some("a")), "plum", Some("b")));
    assert!(!pick_allows(&plum(Some("a")), "default", Some("a")));
    assert!(!pick_allows(&plum(None), "plum", Some("a")));
    assert!(pick_outlived(&plum(None), Some("a")));
    assert!(pick_outlived(&plum(Some("a")), Some("b")));
    assert!(!pick_outlived(&plum(Some("a")), Some("a")));
    assert!(!pick_outlived(&plum(Some("a")), None));
    assert_eq!(pick_after(Some(plum(None)), "plum", None, true), None);
    assert_eq!(
        pick_after(Some(plum(None)), "plum", None, false),
        Some(plum(None))
    );
    assert_eq!(
        pick_after(Some(plum(None)), "default", None, true),
        Some(plum(None))
    );
    let unreadable = Some(UNREADABLE_ICON);
    assert!(!pick_allows(&plum(unreadable), "plum", unreadable));
    assert!(!pick_outlived(&plum(Some("a")), unreadable));
    assert!(pick_outlived(&plum(unreadable), Some("a")));
    let readable = IconProbe::Valid("fp".into());
    assert_eq!(
        foreign_seen(&readable, &Disk::Foreign, IconIdentity::Known("a".into())),
        Some("a".into())
    );
    assert_eq!(
        foreign_seen(&readable, &Disk::Foreign, IconIdentity::Unknown),
        Some(UNREADABLE_ICON.into())
    );
    assert_eq!(
        foreign_seen(
            &IconProbe::Unreadable,
            &Disk::Foreign,
            IconIdentity::Known("a".into())
        ),
        Some(UNREADABLE_ICON.into())
    );
    assert_eq!(
        foreign_seen(
            &readable,
            &Disk::Ours("plum".into()),
            IconIdentity::Known("a".into())
        ),
        None
    );
    assert!(!pick_landed(Step::Keep, true, "default", unreadable));
    assert!(!pick_landed(Step::Keep, true, "plum", Some("a")));
    assert!(pick_landed(Step::Keep, true, "default", Some("a")));
    assert!(pick_landed(Step::Write, true, "plum", Some("a")));
    assert!(pick_landed(Step::Keep, true, "plum", None));
    assert!(!pick_landed(Step::Write, false, "plum", None));
    assert_eq!(replaces_of(IconIdentity::Absent), None);
    assert_eq!(
        replaces_of(IconIdentity::Unknown),
        Some(UNREADABLE_ICON.into())
    );
    assert_ne!(
        pick_key(Path::new("/Applications/Ardia.app")),
        pick_key(Path::new("/Applications/Ardia copy.app"))
    );
}

#[test]
fn the_custom_icon_bit_is_read_from_finder_info() {
    let mut info = [0u8; 32];
    assert!(!finder_info_has_custom_icon(&info));
    info[8] = 0x04;
    assert!(finder_info_has_custom_icon(&info));
    info[8] = 0x40;
    assert!(!finder_info_has_custom_icon(&info));
    assert!(!finder_info_has_custom_icon(&info[..8]));
}

#[cfg(target_os = "macos")]
#[test]
fn a_custom_icon_flag_without_its_icon_file_is_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Flagged.app");
    std::fs::create_dir_all(&bundle).unwrap();
    let decodes = |_: &[u8]| true;
    assert_eq!(probe_icon(&bundle, decodes), IconProbe::None);
    assert!(!has_custom_icon_flag(&bundle));
    set_custom_icon_flag(&bundle);
    assert!(has_custom_icon_flag(&bundle));
    assert_eq!(probe_icon(&bundle, decodes), IconProbe::BareFlag);
    assert_eq!(disk_of_probe(&IconProbe::BareFlag, &[]), Disk::Damaged);
    std::fs::write(custom_icon_path(&bundle), []).unwrap();
    assert_eq!(probe_icon(&bundle, decodes), IconProbe::Damaged);
}

#[cfg(target_os = "macos")]
#[test]
fn an_icon_fork_that_cant_be_read_is_someone_elses() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Locked.app");
    std::fs::create_dir_all(&bundle).unwrap();
    let icon = custom_icon_path(&bundle);
    std::fs::write(&icon, []).unwrap();
    let mut fork = icon.clone().into_os_string();
    fork.push("/..namedfork/rsrc");
    std::fs::write(fork, b"....icnsGOOD....").unwrap();
    std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o000)).unwrap();
    let probed = probe_icon(&bundle, |_| true);
    let identity = icon_identity(&bundle);
    std::fs::set_permissions(&icon, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(probed, IconProbe::Unreadable);
    assert!(matches!(identity, IconIdentity::Known(_)));
    assert_eq!(
        foreign_seen(&probed, &disk_of_probe(&probed, &[]), identity),
        Some(UNREADABLE_ICON.into())
    );
    assert_eq!(
        step("plum", &disk_of_probe(&probed, &[]), false),
        Step::Keep
    );
    assert_eq!(
        step("default", &disk_of_probe(&probed, &[]), false),
        Step::Keep
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_probe_tells_damaged_forks_from_icons() {
    let dir = tempfile::tempdir().unwrap();
    let decodes = |icns: &[u8]| icns.starts_with(b"icnsGOOD");
    let with_fork = |name: &str, fork: Option<&[u8]>| {
        let bundle = dir.path().join(name);
        std::fs::create_dir_all(&bundle).unwrap();
        let icon = custom_icon_path(&bundle);
        std::fs::write(&icon, []).unwrap();
        if let Some(fork) = fork {
            let mut path = icon.into_os_string();
            path.push("/..namedfork/rsrc");
            std::fs::write(path, fork).unwrap();
        }
        probe_icon(&bundle, decodes)
    };
    let mut empty_map = vec![0u8; 286];
    empty_map[0..4].copy_from_slice(&256u32.to_be_bytes());
    empty_map[4..8].copy_from_slice(&256u32.to_be_bytes());
    empty_map[12..16].copy_from_slice(&30u32.to_be_bytes());
    assert_eq!(with_fork("NoFork.app", None), IconProbe::Damaged);
    assert_eq!(
        with_fork("EmptyMap.app", Some(&empty_map)),
        IconProbe::Damaged
    );
    assert_eq!(
        with_fork("BadIcns.app", Some(b"....icnsBAD.....icns")),
        IconProbe::Damaged
    );
    assert!(matches!(
        with_fork("Icns.app", Some(b"....icnsGOOD....icns")),
        IconProbe::Valid(_)
    ));
    assert!(matches!(
        with_fork("Legacy.app", Some(b"....ICN#........")),
        IconProbe::Valid(_)
    ));

    let plain = dir.path().join("Plain.app");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(probe_icon(&plain, decodes), IconProbe::None);

    let target = dir.path().join("outside");
    std::fs::write(&target, b"not-an-icon").unwrap();
    let linked = dir.path().join("Linked.app");
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(&target, custom_icon_path(&linked)).unwrap();
    assert!(has_custom_icon(&linked));
    assert!(!has_regular_custom_icon(&linked));
    assert_eq!(probe_icon(&linked, decodes), IconProbe::Foreign);
}
