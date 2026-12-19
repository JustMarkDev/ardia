#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use super::schedule::TICK_GENERATION;
use super::skip::clear_skip_sent;
use super::staging::{
    ANSWERING, DROP_FAILURES, DROPPED_FOR, FOLLOW_UP, HURRY_UNTIL, INSTALLING, READING, STAGED,
    STAGED_ACTION, staged_action_waiting,
};
use super::*;
use crate::updater_progress::{DownloadThrottle, ExtractThrottle, PROGRESS_MIN_BYTES};
use StagedAction as Act;
use StagedAnswer as Ans;
use SwitchEvent as E;
use SwitchPhase as P;
use ardia_ui::host::SwitchPhase;

const NIGHTLY: UpdateChannel = UpdateChannel::Nightly;
const STABLE: UpdateChannel = UpdateChannel::Stable;
const N1: &str = "0.2.50 Nightly 1";
const N2: &str = "0.2.50 Nightly 2";

struct CleanState;

impl Drop for CleanState {
    fn drop(&mut self) {
        reset();
    }
}

fn reset() {
    STAGED.with(|s| *s.borrow_mut() = None);
    STAGED_ACTION.with(|s| *s.borrow_mut() = None);
    DROPPED_FOR.with(|s| *s.borrow_mut() = None);
    READING.with(|s| *s.borrow_mut() = None);
    INSTALLING.with(|s| *s.borrow_mut() = None);
    FOLLOW_UP.with(|s| s.set(false));
    ANSWERING.with(|s| *s.borrow_mut() = None);
    DROP_FAILURES.with(|f| f.set(0));
    HURRY_UNTIL.with(|u| u.set(None));
    set_install_when_ready(false);
    clear_skip_sent(None);
    CHANNEL.with(|s| s.set(NIGHTLY));
    set_pending(None);
}

fn phase(c: &SwitchCheck) -> Option<SwitchPhase> {
    c.report().map(|r| r.phase)
}

fn step(s: &mut SwitchCheck, r: &mut SwitchRetry, busy: bool) -> (bool, Option<Duration>) {
    let st = s.step(busy);
    (st == SwitchStep::Start, r.next(st, false))
}

fn sw(events: impl IntoIterator<Item = SwitchEvent>) -> SwitchCheck {
    let mut c = SwitchCheck::default();
    events.into_iter().for_each(|e| c.handle(e));
    c
}

fn pair(events: impl IntoIterator<Item = SwitchEvent>) -> (SwitchCheck, SwitchRetry) {
    (sw(events), SwitchRetry::default())
}

fn stage(build: &str, shown: &str, ch: Option<&str>) {
    let entry = Staged {
        build: build.into(),
        shown: shown.into(),
        channel: ch.map(str::to_owned),
    };
    STAGED.with(|s| *s.borrow_mut() = Some(entry));
}

fn ok(build: &str) -> Result<Option<String>, ()> {
    Ok(Some(build.into()))
}

fn read(build: &str, ch: UpdateChannel, outcome: Result<Option<String>, ()>) {
    let seq = begin_read(build, ch).expect("no read in flight");
    staged_checked(build.into(), ch, seq, outcome);
}

fn ready(ver: &str) -> PendingUpdate {
    PendingUpdate::ready(ver)
}

#[test]
fn switch_check_state_machine_resumes_and_retries() {
    let fin = |failed| E::Finished {
        failed,
        session: None,
    };
    let nf = |newer_than_latest| E::NotFound { newer_than_latest };

    let mut c = sw([E::Switched(NIGHTLY)]);
    assert!(!c.starts_now(true) && c.waiting() && c.starts_now(false));
    c.handle(E::Started);
    assert!(!c.starts_now(false));

    let mut c = sw([E::Switched(NIGHTLY)]);
    assert!(c.pending() && !c.take_resume());
    c.handle(E::ManualCheck);
    assert!(c.user_asked());
    c.handle(fin(false));
    assert!(c.take_resume() && !c.take_resume());
    for e in [E::Started, nf(false), fin(false)] {
        c.handle(e);
    }
    assert!(!c.pending() && phase(&c) == Some(P::UpToDate));
    c.handle(E::ManualCheck);
    assert!(!c.pending());

    let mut c = SwitchCheck::default();
    assert_eq!(c.report(), None);
    for (ev, exp) in [
        (E::Started, None),
        (E::Switched(NIGHTLY), Some(P::Waiting)),
        (E::Found("1".into()), Some(P::Waiting)),
        (E::Started, Some(P::Checking)),
        (E::ManualCheck, Some(P::Checking)),
        (E::Found("0.3 Nightly 2".into()), Some(P::Found)),
        (fin(true), Some(P::Found)),
    ] {
        c.handle(ev);
        assert_eq!(phase(&c), exp);
    }
    let r = c.report().unwrap();
    let ver = r.version.as_deref();
    assert!(c.user_asked() && r.channel == NIGHTLY && ver == Some("0.3 Nightly 2"));
    c.handle(E::ManualCheck);
    assert_eq!(c.report(), None);

    assert!(!sw([fin(false)]).take_resume());
    for (ev, exp) in [
        (nf(true), Some(P::NewerThanLatest)),
        (fin(true), Some(P::Failed)),
        (fin(false), None),
    ] {
        let mut c = sw([E::Switched(STABLE), E::Started, ev]);
        assert!(!c.take_resume() && phase(&c) == exp);
    }

    let (mut s, mut r) = pair([E::Switched(NIGHTLY), fin(false)]);
    assert_eq!(
        step(&mut s, &mut r, true),
        (false, Some(SWITCH_RETRY_EVERY))
    );
    assert_eq!(step(&mut s, &mut r, true), (false, None));
    for i in 1..=3 {
        r.fired();
        let (go, retry) = step(&mut s, &mut r, i < 3);
        assert!(go == (i == 3) && retry.is_some() == (i < 3));
    }
    s.handle(E::Started);
    r.fired();
    assert_eq!(step(&mut s, &mut r, false), (false, None));

    let (mut s, mut r) = pair([E::Switched(NIGHTLY)]);
    assert!(step(&mut s, &mut r, true).1.is_some());
    s.handle(E::ManualCheck);
    s.handle(E::Switched(STABLE));
    assert_eq!(step(&mut s, &mut r, true), (false, None));
    r.fired();
    assert!(step(&mut s, &mut r, true).1.is_some());

    let (mut s, mut r) = pair([E::Switched(NIGHTLY)]);
    assert_eq!(r.next(s.step(true), true), None);

    let (mut s, mut r) = pair([E::Switched(STABLE)]);
    let mut scheduled = 0u32;
    for _ in 0..SWITCH_RETRY_LIMIT + 50 {
        scheduled += u32::from(step(&mut s, &mut r, true).1.is_some());
        r.fired();
    }
    assert!(scheduled == SWITCH_RETRY_LIMIT && r.gave_up() && s.waiting());
    assert_eq!(s.step(false), SwitchStep::Start);
}

#[test]
fn pure_update_policy_helpers() {
    let (drop_a, inst_a) = (("142".into(), Act::Drop), ("142".into(), Act::Install));
    for (act, b, ok_ch, man, exp) in [
        (Some(&drop_a), "142", true, false, Ans::Skip),
        (Some(&inst_a), "142", true, false, Ans::Install),
        (Some(&drop_a), "143", true, false, Ans::Keep),
        (None, "142", true, false, Ans::Keep),
        (None, "142", true, true, Ans::Ask),
        (Some(&inst_a), "142", false, true, Ans::Skip),
    ] {
        assert_eq!(staged_answer(act, b, ok_ch, man), exp);
    }
    for (tag, ch, exp) in [
        (None, STABLE, true),
        (Some("nightly"), NIGHTLY, true),
        (Some("nightly"), STABLE, false),
    ] {
        assert_eq!(on_channel(tag, ch), exp);
    }
    let found = PendingUpdate::available("0.2.51");
    for (prev, next, exp) in [
        (None, Some(found.clone()), true),
        (Some("0.2.51"), Some(ready("0.2.51")), false),
        (Some("0.2.51"), Some(found), false),
        (Some("0.2.51"), Some(ready("0.2.52")), true),
        (Some("0.2.51"), None, false),
        (None, None, false),
    ] {
        assert_eq!(newly_shown(prev, next.as_ref()), exp);
    }
    for (raw, shown) in [
        ("0.2.49-nightly.1", "0.2.49 Nightly 1"),
        ("0.2.49", "0.2.49"),
        ("0.2.49-nightly.", "0.2.49-nightly."),
        ("0.2.49-nightly.x", "0.2.49-nightly.x"),
    ] {
        assert_eq!(display_version(raw), shown);
    }
    for (url, key, valid) in [
        ("https://ardia.dev/appcast.xml", "key", true),
        (" http://x/appcast.xml ", "key", true),
        ("https://ardia.dev/appcast.xml", " ", false),
        ("file:///appcast.xml", "key", false),
        ("", "key", false),
    ] {
        assert_eq!(feed_configured(url, key), valid);
    }
    assert!(allowed_channels(NIGHTLY) == ["nightly"] && allowed_channels(STABLE).is_empty());
    assert!(channel_named("nightly") == Some(NIGHTLY) && channel_name(STABLE) == "stable");
}

#[test]
fn staged_reads_drops_channel_switches_and_cycle_recovery() {
    reset();
    let _g = CleanState;
    let fresh_142 = || {
        reset();
        stage("142", N1, Some("nightly"));
    };
    let ans = |s| answer_for_staged("142", s, Some("nightly"), false);
    let drop_ans = || ANSWERING.with(|s| *s.borrow_mut() = Some(("142".into(), Act::Drop)));

    fresh_142();
    read("142", NIGHTLY, ok("143"));
    assert!(pending_update().is_none() && staged_action_waiting() && ans(N1) == Ans::Skip);
    let fu = FOLLOW_UP.with(|f| f.replace(false));
    assert!(staged().is_none() && fu && !staged_action_waiting());
    stage("143", N2, Some("nightly"));
    read("143", NIGHTLY, ok("143"));
    assert_eq!(pending_update(), Some(ready(N2)));

    fresh_142();
    read("142", NIGHTLY, ok("143"));
    read("142", NIGHTLY, ok("143"));
    assert!(pending_update().is_none() && staged_action_waiting());
    on_staged("142", N1, Some("nightly"));
    assert!(pending_update().is_none() && READING.with(|r| r.borrow().is_none()));

    fresh_142();
    let first = begin_read("142", NIGHTLY).expect("first");
    assert_eq!(begin_read("142", NIGHTLY), None);
    READING.with(|s| *s.borrow_mut() = None);
    let second = begin_read("142", NIGHTLY).expect("second");
    staged_checked("142".into(), NIGHTLY, first, ok("143"));
    assert!(!staged_action_waiting());
    staged_checked("142".into(), NIGHTLY, second, ok("142"));
    assert!(pending_update().is_some());

    fresh_142();
    read("142", NIGHTLY, ok("143"));
    assert_eq!(ans("x"), Ans::Skip);
    stage("142", N1, Some("nightly"));
    read("142", NIGHTLY, ok("143"));
    assert!(!staged_action_waiting() && pending_update().is_some());

    fresh_142();
    CHANNEL.with(|s| s.set(STABLE));
    read("142", STABLE, ok("140"));
    assert!(pending_update().is_none() && staged_action_waiting());

    fresh_142();
    CHANNEL.with(|s| s.set(STABLE));
    read("142", NIGHTLY, ok("142"));
    assert_eq!(pending_update(), None);

    reset();
    stage("150", "0.2.52", None);
    read("150", NIGHTLY, Err(()));
    assert_eq!(pending_update().map(|p| p.version), Some("0.2.52".into()));
    read("999", NIGHTLY, ok("1000"));
    assert!(!staged_action_waiting());

    reset();
    let mut up = Updater::new(true, true);
    STAGED_ACTION.with(|s| *s.borrow_mut() = Some(("142".into(), Act::Drop)));
    drop_ans();
    stage("143", N2, Some("nightly"));
    set_pending(Some(ready(N2)));
    up.cycle_finished(false, None);
    assert_eq!(staged().map(|s| s.build), Some("143".into()));
    assert!(pending_update().is_some() && !staged_action_waiting() && up.force_next);

    fresh_142();
    let mut up = Updater::new(true, true);
    set_pending(Some(ready(N1)));
    INSTALLING.with(|s| *s.borrow_mut() = Some("142".into()));
    up.cycle_finished(true, None);
    assert!(staged().is_none() && pending_update().is_none());

    reset();
    let mut up = Updater::new(true, true);
    reject_staged_for_test("142");
    for i in 0..9 {
        drop_ans();
        up.cycle_finished(true, None);
        if i == 0 {
            assert!(rejected_update_outstanding() && staged_action_waiting());
        }
    }
    let gen0 = TICK_GENERATION.with(|g| g.get());
    assert!(DROP_FAILURES.with(|f| f.get()) >= 8);
    hurry_drop_for_quit();
    assert!(DROP_FAILURES.with(|f| f.get()) == 0 && TICK_GENERATION.with(|g| g.get()) > gen0);

    reset();
    let caches = tempfile::tempdir().unwrap();
    let copy = caches.path().join("abc/Ardia.app");
    std::fs::create_dir_all(copy.join("Contents")).unwrap();
    let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                 <key>CFBundleVersion</key><string>142</string></dict></plist>";
    std::fs::write(copy.join("Contents/Info.plist"), plist).unwrap();
    staged_copies::under_for_test(caches.path().to_path_buf());
    staged_skipped_by_user(Some("142".into()));
    wait_for_skip_probe_for_test();
    assert!(rejected_update_outstanding());
    std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
    recheck_skip_probe_for_test();
    assert!(!rejected_update_outstanding());
}

#[test]
fn deferred_start_waits_for_its_turn_respects_stop_and_yields_to_eager_user_action() {
    reset();
    UPDATER.with(|slot| *slot.borrow_mut() = None);
    let first_gen = schedule_deferred_start(true, true).expect("deferred start scheduled");
    assert!(
        UPDATER.with(|slot| slot.borrow().is_none()),
        "scheduling deferred start does not eagerly initialize Sparkle on the first frame"
    );
    assert!(
        !deferred_start_if(first_gen, true, true, true),
        "quitting before the deferred timer cancels startup"
    );
    assert!(UPDATER.with(|slot| slot.borrow().is_none()));
    let second_gen = schedule_deferred_start(true, true).expect("rescheduled");
    assert!(
        !deferred_start_if(first_gen, true, true, false),
        "stale deferred-start generation is ignored"
    );
    assert!(UPDATER.with(|slot| slot.borrow().is_none()));
    assert!(deferred_start_if(second_gen, true, true, false));
    assert!(UPDATER.with(|slot| slot.borrow().is_some()));
    assert!(
        !deferred_start_if(second_gen, true, true, false),
        "already-started updater is never initialized twice"
    );
    assert_eq!(schedule_deferred_start(true, true), None);

    UPDATER.with(|slot| *slot.borrow_mut() = None);
    let eager_gen = schedule_deferred_start(true, true).expect("scheduled");
    let _state = with(true, true, |updater| updater.state());
    assert!(UPDATER.with(|slot| slot.borrow().is_some()));
    assert!(
        !deferred_start_if(eager_gen, true, true, false),
        "user opening Settings or clicking Check for Updates starts immediately and supersedes the timer"
    );
    UPDATER.with(|slot| *slot.borrow_mut() = None);
    reset();
}

#[test]
fn a_nightly_version_belongs_to_the_nightly_channel() {
    for (version, channel) in [
        ("0.2.51-nightly.2", NIGHTLY),
        ("0.2.51", STABLE),
        ("0.2.51-nightly.", STABLE),
        ("0.2.51-nightly.x", STABLE),
        ("", STABLE),
    ] {
        assert_eq!(channel_of_version(version), channel, "{version}");
    }
}

#[test]
fn a_saved_channel_wins_over_the_build_channel() {
    let unused = || -> UpdateChannel { panic!("a saved channel skips the build channel") };
    assert_eq!(chosen_channel(Some("stable"), unused), STABLE);
    assert_eq!(chosen_channel(Some("nightly"), unused), NIGHTLY);
    assert_eq!(chosen_channel(None, || NIGHTLY), NIGHTLY);
    assert_eq!(chosen_channel(Some("beta"), || NIGHTLY), NIGHTLY);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_build_without_a_bundle_reports_the_ardia_version_and_its_channel() {
    let version = crate::cli::current_app_version();
    let state = Updater::new(true, false).state();
    assert!(!version.is_empty());
    assert_eq!(state.version, version);
    assert_eq!(state.display_version, display_version(&version));
    assert_eq!(state.channel, channel_of_version(&version));
    assert_eq!(Updater::build_channel(), channel_of_version(&version));
    assert!(!state.configured);
}

#[test]
fn download_and_extract_throttles_emit_smoothly_without_frame_spam() {
    let start = std::time::Instant::now();
    let mut dl = DownloadThrottle::default();
    assert_eq!(
        dl.set_expected(Some(10_000_000), start),
        (0, Some(10_000_000))
    );
    assert_eq!(dl.add_bytes(10_000, start + Duration::from_millis(5)), None);
    assert_eq!(
        dl.add_bytes(90_000, start + Duration::from_millis(10)),
        Some((100_000, Some(10_000_000)))
    );
    assert_eq!(
        dl.add_bytes(10_000, start + Duration::from_millis(20)),
        None
    );
    assert_eq!(
        dl.add_bytes(10_000, start + Duration::from_millis(120)),
        Some((120_000, Some(10_000_000)))
    );
    assert_eq!(
        dl.add_bytes(9_880_000, start + Duration::from_millis(125)),
        Some((10_000_000, Some(10_000_000)))
    );

    let mut unknown = DownloadThrottle::default();
    assert_eq!(unknown.add_bytes(1_024, start), Some((1_024, None)));
    assert_eq!(
        unknown.add_bytes(1_024, start + Duration::from_millis(10)),
        None
    );
    assert_eq!(
        unknown.add_bytes(PROGRESS_MIN_BYTES, start + Duration::from_millis(15)),
        Some((2_048 + PROGRESS_MIN_BYTES, None))
    );

    let mut ex = ExtractThrottle::default();
    assert_eq!(ex.record(f64::NAN, start), None);
    assert_eq!(ex.record(0.0, start), Some(0.0));
    assert_eq!(ex.record(0.002, start + Duration::from_millis(5)), None);
    assert_eq!(
        ex.record(0.02, start + Duration::from_millis(10)),
        Some(0.02)
    );
    assert_eq!(ex.record(1.4, start + Duration::from_millis(15)), Some(1.0));
}

#[test]
fn manual_check_tracks_full_lifecycle_in_switch_check() {
    let mut check = SwitchCheck::default();
    check.handle(E::ManualStarted(STABLE));
    assert_eq!(phase(&check), Some(P::Checking));
    assert!(check.user_asked());
    check.handle(E::Found("0.2.53".into()));
    assert_eq!(phase(&check), Some(P::Found));
    check.handle(E::Downloading {
        channel: STABLE,
        version: Some("0.2.53".into()),
    });
    assert_eq!(phase(&check), Some(P::Downloading));
    check.handle(E::Installing {
        channel: STABLE,
        version: Some("0.2.53".into()),
    });
    assert_eq!(phase(&check), Some(P::Installing));
    check.handle(E::Ready {
        channel: STABLE,
        version: Some("0.2.53".into()),
    });
    assert_eq!(phase(&check), Some(P::Ready));
    assert_eq!(check.report().unwrap().version.as_deref(), Some("0.2.53"));

    let mut failed = SwitchCheck::default();
    failed.handle(E::ManualStarted(STABLE));
    failed.handle(E::Downloading {
        channel: STABLE,
        version: Some("0.2.53".into()),
    });
    failed.handle(E::Finished {
        failed: true,
        session: None,
    });
    assert_eq!(phase(&failed), Some(P::Failed));

    let mut up_to_date = SwitchCheck::default();
    up_to_date.handle(E::ManualStarted(NIGHTLY));
    up_to_date.handle(E::NotFound {
        newer_than_latest: false,
    });
    assert_eq!(phase(&up_to_date), Some(P::UpToDate));
}

#[test]
fn retire_ready_clears_only_ready_phase_and_stale_desktop_sessions_are_rejected() {
    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());
    CHANNEL.with(|channel| channel.set(STABLE));

    let mut check = SwitchCheck::default();
    check.handle(E::Ready {
        channel: STABLE,
        version: Some("0.2.53".into()),
    });
    assert_eq!(phase(&check), Some(P::Ready));
    check.handle(E::RetireReady);
    assert_eq!(phase(&check), None);

    check.handle(E::ManualStarted(STABLE));
    check.handle(E::Found("0.2.53".into()));
    check.handle(E::RetireReady);
    assert_eq!(phase(&check), Some(P::Found));

    crate::updater_progress::desktop::deliver_desktop_progress(
        Some(1),
        1,
        STABLE,
        "0.2.53".into(),
        500,
        1000,
    );
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::downloading("0.2.53", 500, Some(1000)))
    );

    set_pending(None);
    crate::updater_progress::desktop::deliver_desktop_progress(
        None,
        1,
        STABLE,
        "0.2.53".into(),
        750,
        1000,
    );
    assert_eq!(pending_update(), None);

    crate::updater_progress::desktop::deliver_desktop_progress(
        Some(2),
        1,
        STABLE,
        "0.2.53".into(),
        900,
        1000,
    );
    assert_eq!(pending_update(), None);

    crate::updater_progress::desktop::deliver_desktop_progress(
        Some(2),
        2,
        STABLE,
        "0.2.54".into(),
        200,
        1000,
    );
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::downloading("0.2.54", 200, Some(1000)))
    );

    let worker = crate::desktop_update_worker::UpdateWorker::<u32>::default();
    assert_eq!(worker.active_session(), None);
    let (tx1, rx1) = std::sync::mpsc::channel();
    let (done1_tx, done1_rx) = std::sync::mpsc::channel();
    let (finish1_tx, finish1_rx) = std::sync::mpsc::channel();
    let probe1 = worker.clone();
    let started1 = worker
        .begin(
            "updater-session-test-1",
            "failed",
            move || {
                let id = probe1.active_session();
                tx1.send(id).unwrap();
                done1_rx.recv().unwrap();
                1u32
            },
            |_, _| {},
            move |session, _| {
                finish1_tx.send(session).unwrap();
            },
        )
        .expect("session 1 started");
    let session1 = rx1.recv().unwrap().expect("session 1 active");
    assert_eq!(started1, session1);
    done1_tx.send(()).unwrap();
    assert_eq!(finish1_rx.recv().unwrap(), session1);
    assert_eq!(worker.active_session(), None);
    assert_eq!(worker.current_session(), session1);
    let (tx2, rx2) = std::sync::mpsc::channel();
    let (done2_tx, done2_rx) = std::sync::mpsc::channel();
    let (finish2_tx, finish2_rx) = std::sync::mpsc::channel();
    let probe2 = worker.clone();
    let started2 = worker
        .begin(
            "updater-session-test-2",
            "failed",
            move || {
                let id = probe2.active_session();
                tx2.send(id).unwrap();
                done2_rx.recv().unwrap();
                2u32
            },
            |_, _| {},
            move |session, _| {
                finish2_tx.send(session).unwrap();
            },
        )
        .expect("session 2 started");
    let session2 = rx2.recv().unwrap().expect("session 2 active");
    assert_eq!(started2, session2);
    assert_ne!(session1, session2);
    assert_eq!(worker.current_session(), session2);
    done2_tx.send(()).unwrap();
    assert_eq!(finish2_rx.recv().unwrap(), session2);
    NOTED.with(|noted| noted.borrow_mut().clear());
}

#[test]
fn stale_session_completion_preserves_newer_sessions_install_request() {
    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());
    CHANNEL.with(|channel| channel.set(STABLE));

    set_install_when_ready_for(Some(2));
    clear_install_when_ready_for(Some(1));
    assert!(install_when_ready());
    clear_install_when_ready_for(None);
    assert!(install_when_ready());
    assert!(!take_install_when_ready_for(Some(1)));
    assert!(install_when_ready());

    let mut up = Updater::new(true, true);
    note_later(E::Finished {
        failed: false,
        session: Some(1),
    });
    note_later(E::Finished {
        failed: true,
        session: Some(1),
    });
    up.settle_noted();
    assert!(install_when_ready());

    assert!(take_install_when_ready_for(Some(2)));
    assert!(!install_when_ready());

    set_install_when_ready_for(Some(2));
    note_later(E::Finished {
        failed: false,
        session: Some(2),
    });
    up.settle_noted();
    assert!(!install_when_ready());
    NOTED.with(|noted| noted.borrow_mut().clear());
}

#[test]
fn transfer_install_when_ready_moves_only_matching_session_request() {
    reset();
    let _clean = CleanState;

    assert!(!transfer_install_when_ready(Some(1), Some(2)));
    assert!(!install_when_ready());

    set_install_when_ready_for(Some(1));
    assert!(install_when_ready_for(Some(1)));
    assert!(!install_when_ready_for(Some(2)));
    assert!(!transfer_install_when_ready(Some(9), Some(2)));
    assert!(install_when_ready_for(Some(1)));

    assert!(transfer_install_when_ready(Some(1), Some(2)));
    assert!(!install_when_ready_for(Some(1)));
    assert!(install_when_ready_for(Some(2)));
    assert!(!take_install_when_ready_for(Some(1)));
    assert!(take_install_when_ready_for(Some(2)));
    assert!(!install_when_ready());
}
