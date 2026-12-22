mod causes;
mod state_space;
mod timers;

use super::*;
use crate::freeze::stacks::set_images;
use crate::freeze::*;
use crate::record::{self, now_ns};
use crate::tests::GLOBALS;

const MS: u64 = 1_000_000;
const ARDIA_UUID: [u8; 16] = [
    0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x00,
];
const CACHE_UUID: [u8; 16] = [0xab; 16];

struct Fake {
    replies: Vec<Taken>,
    addresses: Vec<u64>,
    calls: usize,
    wait: Option<WaitKind>,
    reading: Reading,
}

impl Fake {
    fn with(addresses: &[u64]) -> Self {
        Fake {
            replies: Vec::new(),
            addresses: addresses.to_vec(),
            calls: 0,
            wait: None,
            reading: Reading::default(),
        }
    }
}

impl Sampler for Fake {
    fn take(&mut self, out: &mut RawStack) -> Taken {
        let reply = self
            .replies
            .get(self.calls)
            .copied()
            .unwrap_or(Taken::Stack);
        self.calls += 1;
        if reply == Taken::Stack {
            for address in &self.addresses {
                out.push(*address);
            }
            out.wait = self.wait;
        }
        reply
    }

    fn reading(&self) -> Reading {
        self.reading
    }
}

fn setup() -> MutexGuard<'static, ()> {
    let guard = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    reset();
    guard
}

fn reset() {
    record::reset_for_tests();
    set_images(Images {
        ardia: Some(Range {
            low: 0x1000,
            high: 0x9000,
            uuid: ARDIA_UUID,
        }),
        chromium: Some(Range {
            low: 0x10_0000,
            high: 0x20_0000,
            uuid: [0x0c; 16],
        }),
        system: Some(Range {
            low: 0x100_0000,
            high: 0x200_0000,
            uuid: CACHE_UUID,
        }),
    });
}

fn began() -> u64 {
    let since = now_ns();
    record::main_busy_began(since);
    since
}

fn only_hang() -> crate::Hang {
    let hangs = crate::recent_hangs();
    assert_eq!(hangs.len(), 1);
    hangs[0]
}

#[test]
fn fnv1a_matches_the_published_vectors() {
    assert_eq!(fnv1a(""), 0x811c_9dc5);
    assert_eq!(fnv1a("a"), 0xe40c_292c);
    assert_eq!(fnv1a("foobar"), 0xbf9c_f968);
}

#[test]
fn a_stretch_is_sampled_at_300_ms_then_every_100_ms_three_times_then_whenever_it_doubles() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mark = since + 300 * MS;
    let mut fake = Fake::with(&[0x1100, 0x1200]);
    assert_eq!(turn(since + 299 * MS, &mut fake), Wait::Until(mark));
    assert_eq!(fake.calls, 0);
    assert_eq!(turn(mark, &mut fake), Wait::Until(mark + 100 * MS));
    assert_eq!(
        turn(mark + 50 * MS, &mut fake),
        Wait::Until(mark + 100 * MS)
    );
    assert_eq!(fake.calls, 1);
    assert_eq!(
        turn(mark + 100 * MS, &mut fake),
        Wait::Until(mark + 200 * MS)
    );
    assert_eq!(
        turn(mark + 200 * MS, &mut fake),
        Wait::Until(since + 1_000 * MS)
    );
    assert_eq!(
        turn(mark + 300 * MS, &mut fake),
        Wait::Until(since + 1_000 * MS)
    );
    assert_eq!(fake.calls, MAX_SAMPLES);
    record::main_busy_ended(since + 700 * MS);
    let hang = only_hang();
    assert_eq!(hang.samples, Some(3));
    assert_eq!(
        hang.stack.frames(),
        [
            Frame {
                image: Image::Ardia,
                offset: 0x100
            },
            Frame {
                image: Image::Ardia,
                offset: 0x200
            },
        ]
    );
}

#[test]
fn an_idle_main_thread_is_never_sampled() {
    let _guard = setup();
    let mut fake = Fake::with(&[0x1100]);
    assert_eq!(turn(now_ns() + 10_000 * MS, &mut fake), Wait::Idle(0));
    assert_eq!(fake.calls, 0);
}

#[test]
fn a_600_ms_stretch_while_inactive_reports_app_active_false() {
    let _guard = setup();
    sampling_for_tests(true);
    set_app_active(true);
    let since = began();
    let mark = since + 400 * MS;
    set_app_active(false);
    let mut fake = Fake::with(&[0x1100]);
    turn(mark, &mut fake);
    set_app_active(true);
    record::main_busy_ended(since + 600 * MS);
    let hang = only_hang();
    assert_eq!(hang.app_active, Some(false));
    let event = crate::report::freeze_event(&hang, std::time::Duration::from_secs(60));
    assert_eq!(event["app_active"], Value::Bool(false));
}

#[test]
fn the_activity_at_the_first_sample_wins_over_what_changed_after_it() {
    let _guard = setup();
    sampling_for_tests(true);
    set_app_active(false);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    set_app_active(true);
    turn(since + 400 * MS, &mut fake);
    set_app_active(false);
    record::main_busy_ended(since + 900 * MS);
    assert_eq!(only_hang().app_active, Some(true));
}

#[test]
fn a_freeze_the_watchdog_never_saw_reports_the_current_activity() {
    let _guard = setup();
    sampling_for_tests(true);
    set_app_active(true);
    let since = began();
    record::main_busy_ended(since + 500 * MS);
    let hang = only_hang();
    assert_eq!((hang.app_active, hang.samples), (Some(true), Some(0)));
    assert!(hang.stack.is_empty());
}

#[test]
fn without_a_watchdog_or_activity_nothing_is_added_to_the_event() {
    let _guard = setup();
    let since = began();
    record::main_busy_ended(since + 500 * MS);
    let hang = only_hang();
    assert_eq!((hang.app_active, hang.samples), (None, None));
    let event = crate::report::freeze_event(&hang, std::time::Duration::from_secs(60));
    for key in ["app_active", "samples", "signature", "freeze_frames"] {
        assert!(event.get(key).is_none(), "{key}");
    }
}

#[test]
fn a_hang_with_sampled_own_frames_gets_a_sig_signature_and_its_frames() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100, 0x10_0200, 0x100_0300, 0x5, 0x1400]);
    turn(since + 400 * MS, &mut fake);
    record::main_busy_ended(since + 650 * MS);
    let hang = only_hang();
    let event = crate::report::freeze_event(&hang, std::time::Duration::from_secs(60));
    let expected = format!(
        "sig_{:08x}",
        fnv1a(
            "main|Ardia@11223344-5566-7788-99aa-bbccddeeff00+100|Chromium Framework@0c0c0c0c-0c0c-0c0c-0c0c-0c0c0c0c0c0c+200|Ardia@11223344-5566-7788-99aa-bbccddeeff00+400"
        )
    );
    assert_eq!(event["signature"], Value::String(expected));
    assert_eq!(event["samples"], 1);
    assert_eq!(event["freeze_frames"], "A100 C200 s300 o0 A400");
    assert_eq!(
        event["freeze_images"],
        json!([
            {"name": "Ardia", "uuid": "11223344-5566-7788-99aa-bbccddeeff00"},
            {"name": "Chromium Framework", "uuid": "0c0c0c0c-0c0c-0c0c-0c0c-0c0c0c0c0c0c"},
        ])
    );
    assert_eq!(
        event["freeze_system_cache"],
        "abababab-abab-abab-abab-abababababab"
    );
}

#[test]
fn a_stack_with_only_system_frames_has_no_own_signature() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x100_0300, 0x100_0400]);
    turn(since + 400 * MS, &mut fake);
    record::main_busy_ended(since + 650 * MS);
    let hang = only_hang();
    let stack = hang.stack;
    assert_eq!(signature("main", &stack, &images()), "none_main".to_owned());
    let event = crate::report::freeze_event(&hang, std::time::Duration::from_secs(60));
    assert_eq!(event["signature"], "none_main");
    assert_eq!(event["freeze_images"], json!([]));
    assert_eq!(
        event["freeze_system_cache"],
        "abababab-abab-abab-abab-abababababab"
    );
}

#[test]
fn the_signature_reads_only_the_first_three_own_frames() {
    let _guard = setup();
    let images = images();
    let frame = |offset| Frame {
        image: Image::Ardia,
        offset,
    };
    let short = Stack::from_frames(&[frame(1), frame(2), frame(3)]);
    let long = Stack::from_frames(&[
        frame(1),
        Frame {
            image: Image::System,
            offset: 9,
        },
        frame(2),
        frame(3),
        frame(4),
    ]);
    assert_eq!(
        signature("main", &short, &images),
        signature("main", &long, &images)
    );
    let other = Stack::from_frames(&[frame(1), frame(2), frame(4)]);
    assert_ne!(
        signature("main", &short, &images),
        signature("main", &other, &images)
    );
    assert_ne!(
        signature("main", &short, &images),
        signature("js", &short, &images)
    );
}

#[test]
fn a_stretch_that_ends_while_it_is_sampled_keeps_no_sample() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    struct Ends;
    impl Sampler for Ends {
        fn take(&mut self, out: &mut RawStack) -> Taken {
            out.push(0x1100);
            BUSY_SINCE_NS.store(0, Ordering::SeqCst);
            Taken::Stack
        }
    }
    turn(since + 400 * MS, &mut Ends);
    assert_eq!(pending().taken, 0);
    record::main_busy_began(since + 1_000 * MS);
    record::main_busy_ended(since + 1_600 * MS);
    let hang = only_hang();
    assert_eq!(hang.samples, Some(0));
    assert!(hang.stack.is_empty());
}

#[test]
fn a_debugger_ends_the_sampling_of_that_stretch() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    fake.replies = vec![Taken::Declined];
    assert_eq!(turn(since + 400 * MS, &mut fake), Wait::Idle(since));
    assert_eq!(turn(since + 500 * MS, &mut fake), Wait::Idle(since));
    assert_eq!(fake.calls, 1);
    record::main_busy_ended(since + 700 * MS);
    assert_eq!(only_hang().samples, Some(0));
}

#[test]
fn a_missed_sample_is_retried_after_100_ms() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mark = since + 400 * MS;
    let mut fake = Fake::with(&[0x1100]);
    fake.replies = vec![Taken::Missed];
    assert_eq!(turn(mark, &mut fake), Wait::Until(mark + 100 * MS));
    assert_eq!(
        turn(mark + 100 * MS, &mut fake),
        Wait::Until(mark + 200 * MS)
    );
    record::main_busy_ended(since + 700 * MS);
    assert_eq!(only_hang().samples, Some(1));
}

#[test]
fn a_new_stretch_starts_its_own_samples() {
    let _guard = setup();
    sampling_for_tests(true);
    let first = began();
    let mut fake = Fake::with(&[0x1100]);
    turn(first + 400 * MS, &mut fake);
    record::main_busy_ended(first + 450 * MS);
    let second = first + 2_000 * MS;
    record::main_busy_began(second);
    assert_eq!(
        turn(second + 400 * MS, &mut fake),
        Wait::Until(second + 500 * MS)
    );
    assert_eq!(fake.calls, 2);
    assert_eq!(pending().taken, 1);
}

#[test]
fn samples_from_before_a_span_began_do_not_belong_to_it() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    turn(since + 400 * MS, &mut fake);
    turn(since + 500 * MS, &mut fake);
    let during = take(since + 450 * MS);
    assert_eq!(during.samples, Some(1));
    let before = take(since + 250 * MS);
    assert_eq!(before.samples, Some(2));
    let after = take(since + 700 * MS);
    assert_eq!(after.samples, Some(0));
    assert!(after.stack.is_empty());
}

#[test]
fn samples_of_an_earlier_stretch_are_not_handed_to_a_later_stall() {
    let _guard = setup();
    sampling_for_tests(true);
    set_app_active(false);
    let first = began();
    let mut fake = Fake::with(&[0x1100]);
    turn(first + 400 * MS, &mut fake);
    record::main_busy_ended(first + 450 * MS);
    set_app_active(true);
    let later = first + 5_000 * MS;
    record::main_busy_began(later);
    let captured = take(later + 10 * MS);
    assert_eq!(captured.samples, Some(0));
    assert_eq!(captured.app_active, Some(true));
}

fn sampled_three_times(since: u64, fake: &mut Fake) {
    for at in [400, 500, 600] {
        turn(since + at * MS, fake);
    }
}

#[test]
fn a_stretch_still_running_after_ten_seconds_is_reported_before_it_ends() {
    let _guard = setup();
    sampling_for_tests(true);
    set_app_active(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100, 0x1200]);
    sampled_three_times(since, &mut fake);
    turn(since + 9_999 * MS, &mut fake);
    assert!(record::take_queued_hangs().is_empty());
    fake.addresses = vec![0x1300, 0x1400];
    turn(since + 10_000 * MS, &mut fake);
    let queued = record::take_queued_hangs();
    assert_eq!(
        queued.len(),
        1,
        "one report while the main thread is still stuck"
    );
    let hang = queued[0];
    assert!(hang.ongoing);
    assert_eq!(hang.at_ns, since);
    assert_eq!(hang.us, 10_000_000);
    assert_eq!(hang.app_active, Some(true));
    assert_eq!(hang.samples, Some(5));
    assert_eq!(
        hang.stack.frames()[0],
        Frame {
            image: Image::Ardia,
            offset: 0x300
        },
        "the stack is the one sampled at ten seconds"
    );
    let event = crate::report::freeze_event(&hang, std::time::Duration::from_secs(60));
    assert_eq!(event["freeze_ongoing"], Value::Bool(true));
    assert_eq!(event["freeze_ms"], json!(10_000));
    assert!(
        event["signature"]
            .as_str()
            .is_some_and(|s| s.starts_with("sig_"))
    );
    turn(since + 20_000 * MS, &mut fake);
    assert!(
        record::take_queued_hangs().is_empty(),
        "a stretch is reported live once"
    );
}

#[test]
fn a_stretch_is_noted_once_at_the_first_look_two_seconds_in_and_adds_no_look_of_its_own() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    sampled_three_times(since, &mut fake);
    turn(since + 1_200 * MS, &mut fake);
    assert_eq!(record::stuck(), None);
    fake.addresses = vec![0x1300];
    turn(since + 2_400 * MS, &mut fake);
    let noted = record::stuck().expect("noted two seconds in");
    assert_eq!(fake.calls, MAX_SAMPLES + 2);
    assert!(noted.ongoing);
    assert_eq!((noted.at_ns, noted.us), (since, 2_400_000));
    assert_eq!(noted.samples, Some(5));
    assert_eq!(noted.stack.frames()[0].offset, 0x300);
    turn(since + 4_800 * MS, &mut fake);
    assert_eq!(record::stuck(), Some(noted));
    turn(since + 10_000 * MS, &mut fake);
    assert_eq!(record::stuck(), None, "the live report replaces the note");
    record::main_busy_ended(since + 11_000 * MS);
}

#[test]
fn a_live_report_is_not_held_back_by_the_sessions_earlier_freezes() {
    let _guard = setup();
    sampling_for_tests(true);
    for n in 0..record::MAX_HANG_EVENTS as u64 {
        record::note_stall(now_ns() + n, 500_000, "unattributed");
    }
    assert_eq!(record::take_queued_hangs().len(), record::MAX_HANG_EVENTS);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    sampled_three_times(since, &mut fake);
    turn(since + 10_000 * MS, &mut fake);
    assert_eq!(record::take_queued_hangs().len(), 1);
}

#[test]
fn a_debugger_pause_is_never_reported_as_a_live_freeze() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    fake.replies = vec![Taken::Declined];
    turn(since + 400 * MS, &mut fake);
    turn(since + 30_000 * MS, &mut fake);
    assert!(record::take_queued_hangs().is_empty());
}

#[test]
fn a_stretch_that_ends_before_ten_seconds_is_never_reported_live() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    sampled_three_times(since, &mut fake);
    record::main_busy_ended(since + 9_000 * MS);
    let ended = record::take_queued_hangs();
    assert_eq!(ended.len(), 1);
    assert!(!ended[0].ongoing);
    let event = crate::report::freeze_event(&ended[0], std::time::Duration::from_secs(60));
    assert_eq!(event["freeze_ongoing"], Value::Bool(false));
    turn(since + 10_000 * MS, &mut fake);
    assert!(record::take_queued_hangs().is_empty());
}

#[test]
fn live_reports_have_their_own_small_cap_a_session() {
    let _guard = setup();
    sampling_for_tests(true);
    let mut fake = Fake::with(&[0x1100]);
    let mut since = now_ns();
    for _ in 0..record::MAX_STILL_BUSY_EVENTS + 2 {
        record::main_busy_began(since);
        sampled_three_times(since, &mut fake);
        turn(since + 10_000 * MS, &mut fake);
        record::main_busy_ended(since + 11_000 * MS);
        since += 20_000 * MS;
    }
    let live = record::take_queued_hangs()
        .into_iter()
        .filter(|hang| hang.ongoing)
        .count();
    assert_eq!(live, record::MAX_STILL_BUSY_EVENTS);
}

#[test]
fn a_live_report_never_takes_the_next_stretchs_input_wait_or_culprit() {
    let _guard = setup();
    sampling_for_tests(true);
    let first = began();
    let captured = Captured {
        app_active: Some(true),
        samples: Some(3),
        stack: Stack::EMPTY,
        late_stack: Stack::EMPTY,
        wait: None,
        leaf_samples: None,
        load: Load::default(),
    };
    record::main_busy_ended(first + 500 * MS);
    record::take_queued_hangs();
    record::main_busy_began(first + 600 * MS);
    record::mark_main_thread();
    record::input_waited(std::time::Duration::from_millis(250));
    record::main_still_busy(first, first + 10_000 * MS, captured);
    assert!(
        record::take_queued_hangs().is_empty(),
        "the first stretch ended, so the next one's input wait is never sent as its own"
    );
}

#[test]
fn a_fallback_rest_never_sleeps_through_the_next_stretch() {
    assert_eq!(
        fallback_rest(LIVE_HANG_NS - 600 * MS),
        std::time::Duration::from_nanos(GAP_NS),
        "without the kqueue timer nothing cuts a ten second rest short"
    );
    assert_eq!(fallback_rest(30 * MS), std::time::Duration::from_millis(30));
}

#[test]
fn after_its_first_samples_the_watchdog_samples_each_time_the_stretch_doubles_until_ten_seconds() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    sampled_three_times(since, &mut fake);
    assert_eq!(
        turn(since + 700 * MS, &mut fake),
        Wait::Until(since + 1_200 * MS)
    );
    for (at, next) in [(1_200, 2_400), (2_400, 4_800), (4_800, 9_600)] {
        assert_eq!(
            turn(since + at * MS, &mut fake),
            Wait::Until(since + next * MS)
        );
    }
    assert_eq!(
        turn(since + 9_600 * MS, &mut fake),
        Wait::Until(since + LIVE_HANG_NS)
    );
    assert_eq!(fake.calls, MAX_SAMPLES + 4);
}

#[test]
fn a_freeze_whose_first_samples_all_missed_keeps_its_late_sample_as_its_stack() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    fake.replies = vec![Taken::Missed; MAX_SAMPLES];
    sampled_three_times(since, &mut fake);
    turn(since + 1_200 * MS, &mut fake);
    record::main_busy_ended(since + 1_300 * MS);
    let hang = only_hang();
    assert_eq!(hang.samples, Some(1));
    assert_eq!(hang.stack.frames()[0].offset, 0x100);
    assert!(hang.late_stack.is_empty());
    let event = crate::report::freeze_event(&hang, std::time::Duration::from_secs(60));
    assert!(
        event["signature"]
            .as_str()
            .is_some_and(|s| s.starts_with("sig_"))
    );
    assert_eq!(event["freeze_frames"], "A100");
}

#[test]
fn a_freeze_whose_culprit_starts_after_the_first_samples_still_names_it_in_its_late_stack() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    sampled_three_times(since, &mut fake);
    fake.addresses = vec![0x1300, 0x1400, 0x1500];
    turn(since + 1_200 * MS, &mut fake);
    turn(since + 2_400 * MS, &mut fake);
    record::main_busy_ended(since + 2_500 * MS);
    let hang = only_hang();
    assert_eq!(hang.samples, Some(5));
    assert_eq!(hang.stack.frames()[0].offset, 0x100);
    assert_eq!(hang.late_stack.frames()[0].offset, 0x300);
    let event = crate::report::freeze_event(&hang, std::time::Duration::from_secs(60));
    assert_eq!(event["freeze_frames"], "A100");
    assert_eq!(event["freeze_late_frames"], "A300 A400 A500");
    assert_eq!(event["leaf_samples"], 2);
    assert_eq!(event["cause"], "app_code");
}

#[test]
fn the_watchdog_is_woken_only_when_it_is_asleep() {
    let _guard = setup();
    assert!(!armed_for_tests());
    busy_began(1_000 * MS, 1_000 * MS);
    assert!(armed_for_tests());
    busy_began(1_000 * MS, 1_000 * MS);
    assert!(armed_for_tests());
}

#[test]
fn going_idle_rechecks_for_a_stretch_that_began_meanwhile() {
    let _guard = setup();
    busy_began(1_000 * MS, 1_000 * MS);
    assert!(!disarm(0));
    assert!(!armed_for_tests());
    let since = began();
    assert!(disarm(0));
    assert!(armed_for_tests());
    assert!(!disarm(since));
    assert!(!armed_for_tests());
    record::main_busy_ended(since + 1);
    assert!(!disarm(since));
}

fn sampling_for_tests(on: bool) {
    SAMPLING.store(on, Ordering::Release);
}

fn armed_for_tests() -> bool {
    CORE.is_armed()
}
