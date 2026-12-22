#[cfg_attr(windows, path = "tests/windows.rs")]
mod links;

use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::freeze::{Captured, Frame, Image, Images, MAX_FRAMES, Range, Stack, load::Load};
use crate::record::now_ns;
use crate::tests::GLOBALS;

type Sent = Arc<Mutex<Vec<Map<String, Value>>>>;

struct Run {
    dir: tempfile::TempDir,
    sharing: Arc<Mutex<Option<String>>>,
    sent: Sent,
    telemetry: report::Telemetry,
    clock: record::FrozenClock,
    _guard: MutexGuard<'static, ()>,
}

impl Run {
    fn new(sharing: Option<&str>) -> Self {
        let guard = GLOBALS.lock().unwrap_or_else(PoisonError::into_inner);
        record::reset_for_tests();
        details_for_tests();
        let clock = record::freeze_clock(1_000_000_000);
        let sharing = Arc::new(Mutex::new(sharing.map(str::to_owned)));
        let sent = Sent::default();
        let (consent, seen) = (Arc::clone(&sharing), Arc::clone(&sent));
        crate::set_telemetry(
            Arc::new(move || consent.lock().unwrap().clone()),
            Arc::new(move |name, fields, _| {
                if name == report::FREEZE_EVENT {
                    seen.lock().unwrap().push(fields);
                }
            }),
        );
        let mut run = Run {
            dir: tempfile::tempdir().expect("a folder"),
            sharing,
            sent,
            telemetry: report::Telemetry::new(clock.now()),
            clock,
            _guard: guard,
        };
        run.launch();
        run
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join(FILE)
    }

    fn launch(&mut self) {
        reset_for_tests();
        record::BUSY_SINCE_NS.store(0, Ordering::SeqCst);
        launched(self.dir.path());
        collect();
        self.telemetry = report::Telemetry::new(self.clock.now());
        self.report();
    }

    fn report(&mut self) {
        crate::send_telemetry(
            &mut self.telemetry,
            self.clock.now(),
            crate::TELEMETRY_INTERVAL,
        );
    }

    fn hang(&self) -> u64 {
        self.clock.advance(Duration::from_millis(1));
        let since = now_ns();
        record::main_busy_began(since);
        self.clock.advance(Duration::from_secs(2));
        record::main_stuck(since, now_ns(), captured());
        since
    }

    fn end(&self) {
        self.clock.advance(Duration::from_millis(1));
        record::main_busy_ended(now_ns());
    }

    fn share(&self, epoch: Option<&str>) {
        *self.sharing.lock().unwrap() = epoch.map(str::to_owned);
    }

    fn take_sent(&self) -> Vec<Map<String, Value>> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

fn stack(offset: u64, frames: usize) -> Stack {
    Stack::from_frames(&vec![
        Frame {
            image: Image::Ardia,
            offset,
        };
        frames
    ])
}

fn captured() -> Captured {
    Captured {
        app_active: Some(true),
        samples: Some(5),
        stack: stack(0x100, 1),
        late_stack: Stack::EMPTY,
        wait: None,
        leaf_samples: Some(5),
        load: Load::default(),
    }
}

fn build(uuid: u8) {
    crate::freeze::set_images(Images {
        ardia: Some(Range {
            low: 1,
            high: 2,
            uuid: [uuid; 16],
        }),
        ..Images::default()
    });
}

#[test]
fn a_force_quit_hang_is_sent_once_at_the_next_launch_as_the_build_that_hung_saw_it() {
    let mut run = Run::new(Some("a"));
    build(0xaa);
    run.hang();
    run.report();
    assert!(run.path().exists());
    assert!(run.take_sent().is_empty(), "nothing is sent while it lasts");
    let mut note = read(&run.path()).expect("the note reads back");
    note.fields.insert(VERSION.into(), "0.0.1-hung".into());
    std::fs::write(run.path(), encode("a", &note.fields).unwrap()).unwrap();

    build(0xbb);
    run.launch();
    assert!(!run.path().exists());
    let sent = run.take_sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0], note.fields, "every field comes from the note");
    assert_eq!(sent[0]["freeze_ongoing"], true);
    assert_eq!(sent[0]["freeze_ms"], 2_000);
    assert_eq!(sent[0]["layout"], "top");
    assert_eq!(sent[0]["freeze_frames"], "A100");
    assert_eq!(
        sent[0]["freeze_images"][0]["uuid"],
        "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
    );
    run.report();
    run.launch();
    assert!(run.take_sent().is_empty(), "one report for one hang");
}

#[test]
fn only_the_reporter_touches_the_file_never_the_main_thread_or_the_launch() {
    let mut run = Run::new(Some("a"));
    run.hang();
    assert!(!run.path().exists(), "the hang is noted, not written");
    run.report();
    assert!(run.path().exists());
    run.end();
    assert!(
        run.path().exists(),
        "the end of a hang leaves the file alone"
    );
    run.report();
    assert!(!run.path().exists());
    assert_eq!(run.take_sent().len(), 1, "the finished freeze, once");
    run.hang();
    run.report();
    launched(run.dir.path());
    assert!(
        run.path().exists(),
        "launching only remembers where to look"
    );
}

#[test]
fn a_note_needs_sharing_on_from_the_hang_until_it_is_sent() {
    let mut run = Run::new(None);
    run.hang();
    run.report();
    assert!(!run.path().exists(), "sharing is off");
    run.end();

    run.share(Some("a"));
    run.report();
    run.hang();
    run.report();
    assert!(run.path().exists());
    run.share(None);
    run.report();
    assert!(!run.path().exists(), "turning sharing off erases it");

    for next in [None, Some("b")] {
        run.share(Some("a"));
        run.launch();
        run.hang();
        run.report();
        assert!(run.path().exists());
        run.share(next);
        run.launch();
        run.report();
        assert!(!run.path().exists(), "{next:?} erases it");
        run.share(Some("b"));
        run.report();
        assert!(run.take_sent().is_empty(), "{next:?} never sends it");
    }
}

#[test]
fn a_third_long_hang_keeps_its_note_because_no_live_report_went_out() {
    let mut run = Run::new(Some("a"));
    for hang in 0..=record::MAX_STILL_BUSY_EVENTS {
        let since = run.hang();
        run.report();
        run.clock.advance(Duration::from_secs(8));
        record::main_still_busy(since, now_ns(), captured());
        run.report();
        assert_eq!(run.path().exists(), hang == record::MAX_STILL_BUSY_EVENTS);
        if hang < record::MAX_STILL_BUSY_EVENTS {
            run.end();
        }
    }
}

#[test]
fn a_hang_partly_reported_by_a_span_leaves_no_note() {
    let mut run = Run::new(Some("a"));
    crate::mark_main_thread();
    record::main_busy_began(now_ns());
    crate::span(crate::Span::SessionSave).end_after(Duration::from_millis(500));
    run.clock.advance(Duration::from_secs(2));
    record::main_stuck(
        record::BUSY_SINCE_NS.load(Ordering::SeqCst),
        now_ns(),
        captured(),
    );
    run.report();
    assert!(!run.path().exists());
}

#[test]
fn another_data_folder_never_sends_or_erases_the_note() {
    let mut run = Run::new(Some("a"));
    run.hang();
    run.report();
    let mine = std::mem::replace(&mut run.dir, tempfile::tempdir().unwrap());
    run.launch();
    run.report();
    assert!(run.take_sent().is_empty());
    assert!(mine.path().join(FILE).exists());
}

#[test]
fn a_note_that_is_not_exactly_what_ardia_wrote_is_erased_and_never_sent() {
    let mut run = Run::new(Some("a"));
    run.hang();
    run.report();
    let good = std::fs::read(run.path()).unwrap();
    let mut flipped = good.clone();
    let at = flipped.len() / 2;
    flipped[at] ^= 1;
    let unversioned = encode("a", &Map::new()).unwrap().into_bytes();
    let mut long = good.clone();
    long.resize(MAX_BYTES + 1, b' ');
    let bad = [
        Vec::new(),
        good[..good.len() - 1].to_vec(),
        flipped,
        vec![0xff; 64],
        unversioned,
        long,
    ];
    for (n, bytes) in bad.into_iter().enumerate() {
        std::fs::write(run.path(), bytes).unwrap();
        run.launch();
        assert!(!run.path().exists(), "{n}");
        assert!(run.take_sent().is_empty(), "{n}");
    }
    std::fs::create_dir(run.path()).unwrap();
    run.launch();
    run.hang();
    run.report();
    assert!(run.path().is_dir());
    std::fs::remove_dir(run.path()).unwrap();
    run.report();
    assert!(run.path().is_file(), "a failed write is tried again");
}

#[test]
fn a_note_whose_file_cannot_be_deleted_is_emptied_so_it_is_never_sent() {
    let mut run = Run::new(Some("a"));
    run.hang();
    run.report();
    run.end();
    let path = run.path();
    links::while_undeletable(&path, || run.report());
    let left = std::fs::metadata(&path).expect("the delete really failed");
    assert_eq!(left.len(), 0, "the note is empty");
    assert_eq!(run.take_sent().len(), 1);
    run.launch();
    assert!(run.take_sent().is_empty());
}

#[test]
fn a_link_is_never_followed_to_read_or_to_write() {
    let mut run = Run::new(Some("a"));
    run.hang();
    run.report();
    let elsewhere = run.dir.path().join("elsewhere");
    std::fs::rename(run.path(), &elsewhere).unwrap();
    let kept = std::fs::read(&elsewhere).unwrap();
    if !links::link(&elsewhere, &run.path()) {
        return;
    }
    run.launch();
    assert!(run.take_sent().is_empty());
    assert!(std::fs::symlink_metadata(run.path()).is_err());

    assert!(links::link(&elsewhere, &run.path()));
    run.hang();
    run.report();
    assert!(
        std::fs::symlink_metadata(run.path())
            .unwrap()
            .file_type()
            .is_file()
    );
    assert_eq!(std::fs::read(&elsewhere).unwrap(), kept);
}

#[test]
fn the_longest_note_fits() {
    let _run = Run::new(None);
    build(0xaa);
    let hang = crate::Hang {
        us: u64::MAX,
        input_wait_us: u64::MAX,
        samples: Some(u8::MAX),
        stack: stack(u64::MAX, MAX_FRAMES),
        late_stack: stack(u64::MAX - 1, MAX_FRAMES),
        leaf_samples: Some(u8::MAX),
        unmeasured_ms: u64::MAX,
        last_action_ago_ms: Some(u64::MAX),
        input_ago_ms: Some(u64::MAX),
        ..crate::Hang::default()
    };
    let mut fields = report::freeze_event(&hang, Duration::MAX);
    fields.insert(VERSION.into(), "x".repeat(64).into());
    let text = encode(&"e".repeat(128), &fields).expect("it fits");
    assert!(text.len() * 3 / 2 < MAX_BYTES, "{}", text.len());
}

#[test]
fn a_quit_returns_only_after_the_note_is_gone() {
    let run = Run::new(Some("a"));
    let reporter = std::thread::spawn(|| {
        crate::run_report_loop(crate::Mode::On, Instant::now(), crate::TELEMETRY_INTERVAL)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut written = false;
    while !written && Instant::now() < deadline {
        run.hang();
        std::thread::sleep(Duration::from_millis(20));
        written = run.path().exists();
    }
    crate::stop();
    let left = run.path().exists();
    reporter.join().expect("the reporter exits");
    crate::reset_telemetry_for_tests();
    assert!(written, "the reporter wrote a note");
    assert!(!left);
}
