pub mod expect;
mod hist;
mod names;
#[cfg(test)]
mod parity;
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
mod platform;
pub mod report;
use platform::{freeze, record, runloop};
pub mod strict;
mod stuck_note;
pub mod trace;

pub use expect::gate;
pub use stuck_note::set_freeze_details;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

pub use freeze::cause::{WaitKind, cause_names};
pub use freeze::load::Load;
pub use freeze::{
    Frame, Image, MAX_FRAMES, RAW_FIELDS as FREEZE_RAW_FIELDS, Stack, set_app_active,
};
pub use hist::{BUCKETS, Histogram, Snapshot, bucket_of, bucket_range};
pub use names::{FrameMetric, FrameSlot, InputKind, Span, field_name};
pub use record::{
    ActionRow, CommandGuard, ENABLED, FRAME_BUDGET_US, FrameActivity, FrameCadence, FrameCounts,
    FramePacer, Hang, InputLatency, LATENCY_BAND_NAMES, LATENCY_BANDS_US, Opening, PresentedFrame,
    STALL_FLOOR_US, SpanGuard, WindowFps, WindowFrameMark, WindowFrames, actions, command,
    current_span, frame_counts, hang_total, input_waited, keystroke_began, keystroke_handled,
    latency_band, main_busy_for, mark_main_thread, note_input, note_window_input, now_ns,
    recent_hangs, record, record_input_latency, record_latency_since, record_since,
    set_action_in_flight, span, static_bytes, window_frame_counts, window_frame_mark,
    window_frames_since, window_opening,
};

pub const ENV: &str = "ARDIA_PROFILE";

#[derive(Clone, Copy, Debug)]
pub struct MainLoopHooks {
    pub woke: fn(),
    pub waiting: fn(),
}

pub fn host_main_loop_hooks() -> Option<MainLoopHooks> {
    (ENABLED && runloop::attach_host()).then_some(MainLoopHooks {
        woke: main_loop_woke,
        waiting: main_loop_waiting,
    })
}

pub fn main_loop_woke() {
    if ENABLED && record::on_main() {
        record::main_busy_began_reading(now_ns, |_| now_ns());
    }
}

pub fn main_loop_waiting() {
    if ENABLED && record::on_main() {
        record::main_busy_ended(now_ns());
    }
}
pub const TELEMETRY_INTERVAL: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    On,
    Summary,
    Trace,
}

impl Mode {
    pub fn from_env(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("1" | "summary" | "log") => Mode::Summary,
            Some("trace") => Mode::Trace,
            _ => Mode::On,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::On => "on",
            Mode::Summary => "summary",
            Mode::Trace => "trace",
        }
    }

    fn tick(self) -> Duration {
        match self {
            Mode::On => Duration::from_secs(60),
            Mode::Summary => Duration::from_secs(10),
            Mode::Trace => Duration::from_secs(5),
        }
    }
}

pub type Sink = Arc<dyn Fn(&'static str, Map<String, Value>, &str) + Send + Sync>;
pub type Consent = Arc<dyn Fn() -> Option<String> + Send + Sync>;

struct Started {
    mode: Mode,
    at: Instant,
    trace_path: Option<PathBuf>,
}

static STARTED: OnceLock<Started> = OnceLock::new();
static TELEMETRY: Mutex<Option<(Consent, Sink)>> = Mutex::new(None);
static STOPPING: AtomicBool = AtomicBool::new(false);
type ReporterWake = (mpsc::SyncSender<()>, Mutex<mpsc::Receiver<()>>);
static REPORT_WAKE: OnceLock<ReporterWake> = OnceLock::new();

fn report_wake() -> &'static ReporterWake {
    REPORT_WAKE.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel(1);
        (sender, Mutex::new(receiver))
    })
}

pub(crate) fn wake_reporter() {
    let _ = report_wake().0.try_send(());
}

pub fn notify_consent_change() {
    wake_reporter();
}

pub fn start(mode: Mode, data_dir: Option<&Path>) -> bool {
    if !ENABLED {
        return false;
    }
    mark_main_thread();
    let at = Instant::now();
    let trace_path = (mode == Mode::Trace).then(|| {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        data_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("profile-{stamp}.json"))
    });
    if STARTED
        .set(Started {
            mode,
            at,
            trace_path,
        })
        .is_err()
    {
        return false;
    }
    if mode == Mode::Trace {
        trace::start(trace::CAPACITY);
    }
    if let Some(dir) = data_dir {
        expect::launched(dir, wall_ms());
        stuck_note::launched(dir);
    }
    if strict::enabled() {
        log::info!(target: "ardia::strict", "strict mode on: main-thread blocking, frames over {} ms and allocation-heavy frames are logged (ARDIA_STRICT=0 silences)", strict::FRAME_LIMIT_US / 1_000);
    }
    let watching = runloop::install();
    let sampling = watching && freeze::start();
    let _ = report_wake();
    let spawned = std::thread::Builder::new()
        .name("ardia-profile".into())
        .spawn(ardia_platform::scheduling::background(move || {
            report_loop(mode, at)
        }));
    if let Err(problem) = spawned {
        log::warn!("profiling can't report: {problem}");
    }
    log::info!(
        "profiling {} (main-thread stalls {}{}{})",
        mode.name(),
        if watching { "watched" } else { "not watched" },
        if sampling { ", freezes sampled" } else { "" },
        crate::trace_path()
            .map(|p| format!(", trace at {}", p.display()))
            .unwrap_or_default()
    );
    true
}

pub fn mode() -> Option<Mode> {
    STARTED.get().map(|s| s.mode)
}

pub fn trace_path() -> Option<&'static Path> {
    STARTED.get().and_then(|s| s.trace_path.as_deref())
}

pub fn snapshot_json() -> Value {
    let started = STARTED.get();
    let mut snapshot = report::snapshot_json(
        started.map(|s| s.mode.name()).unwrap_or("off"),
        started.map(|s| s.at),
    );
    if let Some(fields) = snapshot.as_object_mut() {
        fields.insert("strict".into(), strict::snapshot_json());
    }
    snapshot
}

pub fn set_telemetry(consent: Consent, sink: Sink) {
    if let Ok(mut slot) = TELEMETRY.lock() {
        *slot = Some((consent, sink));
    }
    wake_reporter();
}

pub fn flush() {
    write_trace(trace::write);
}

fn write_trace(write: fn(&Path) -> std::io::Result<usize>) {
    if let Some(path) = trace_path()
        && let Err(problem) = write(path)
    {
        log::warn!("the profile trace wasn't written: {problem}");
    }
}

pub fn stop() {
    STOPPING.store(true, Ordering::SeqCst);
    expect::quitting(wall_ms(), current_epoch().as_deref());
    freeze::stop_watching();
    wake_reporter();
    stuck_note::wait_until_gone();
    write_trace(trace::finish);
}

#[cfg(test)]
pub(crate) fn reset_telemetry_for_tests() {
    STOPPING.store(false, Ordering::Release);
    if let Ok(receiver) = report_wake().1.lock() {
        let _ = receiver.try_recv();
    }
    if let Ok(mut slot) = TELEMETRY.lock() {
        *slot = None;
    }
    stuck_note::reset_for_tests();
}

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

fn sooner(wait: Option<Duration>, due_ns: Option<u64>) -> Option<Duration> {
    match (wait, due_ns.map(Duration::from_nanos)) {
        (Some(wait), Some(due)) => Some(wait.min(due)),
        (wait, due) => wait.or(due),
    }
}

fn current_epoch() -> Option<String> {
    let (consent, _) = TELEMETRY.lock().ok().and_then(|slot| slot.clone())?;
    consent().filter(|epoch| !epoch.is_empty())
}

fn send_expectations(now_ns: u64) -> usize {
    let wired = TELEMETRY.lock().ok().and_then(|slot| slot.clone());
    let epoch = wired
        .as_ref()
        .and_then(|(consent, _)| consent())
        .filter(|epoch| !epoch.is_empty());
    let delivery = match (&wired, epoch.as_deref()) {
        (None, _) => expect::Delivery::Unwired,
        (Some(_), None) => expect::Delivery::Off,
        (Some(_), Some(epoch)) => expect::Delivery::On(epoch),
    };
    let events = expect::drain(now_ns, delivery);
    let (Some((_, sink)), Some(epoch)) = (wired, epoch) else {
        return 0;
    };
    let sent = events.len();
    for (name, fields) in events {
        sink(name, fields, &epoch);
    }
    sent
}

fn wait_report_wake(timeout: Option<Duration>) -> bool {
    let receiver = report_wake()
        .1
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match timeout {
        Some(limit) => receiver.recv_timeout(limit).is_ok(),
        None => receiver.recv().is_ok(),
    }
}

fn report_loop(mode: Mode, started: Instant) {
    run_report_loop(mode, started, TELEMETRY_INTERVAL);
}

fn run_report_loop(mode: Mode, started: Instant, interval: Duration) {
    let mut telemetry = report::Telemetry::new(started);
    let mut last_summary: Option<report::Totals> = None;
    let mut written = 0;
    let mut last_telemetry = Instant::now();
    let mut last_diagnostic = last_telemetry;
    stuck_note::collect();
    send_telemetry(&mut telemetry, Instant::now(), interval);
    while !STOPPING.load(Ordering::Acquire) {
        let wait = match mode {
            Mode::On => telemetry.next_due_in(Instant::now(), interval),
            Mode::Summary | Mode::Trace => {
                Some(mode.tick().saturating_sub(last_diagnostic.elapsed()))
            }
        };
        let woken = wait_report_wake(sooner(wait, expect::due_in_ns(now_ns())));
        if STOPPING.load(Ordering::Acquire) {
            break;
        }
        send_expectations(now_ns());
        let diagnostic_due = last_diagnostic.elapsed() >= mode.tick();
        if diagnostic_due {
            last_diagnostic = Instant::now();
        }
        if diagnostic_due && mode == Mode::Summary {
            let now = report::totals();
            log::info!(target: "ardia::profile", "{}", report::summary_text(last_summary.as_ref(), &now, 10));
            last_summary = Some(now);
        }
        if diagnostic_due && mode == Mode::Trace && trace::pushed() != written {
            written = trace::pushed();
            flush();
        }
        if mode == Mode::On || woken || last_telemetry.elapsed() >= Duration::from_secs(60) {
            last_telemetry = Instant::now();
            send_telemetry(&mut telemetry, Instant::now(), interval);
        }
    }
    stuck_note::close();
}

fn send_telemetry(telemetry: &mut report::Telemetry, now: Instant, interval: Duration) -> usize {
    let wired = TELEMETRY.lock().ok().and_then(|slot| slot.clone());
    let epoch = wired
        .as_ref()
        .and_then(|(consent, _)| consent())
        .filter(|epoch| !epoch.is_empty());
    let mut events = telemetry.tick(epoch.as_deref(), now, interval);
    stuck_note::settle(epoch.as_deref().map(|epoch| (epoch, telemetry.uptime(now))));
    let (Some((_, sink)), Some(epoch)) = (wired, epoch) else {
        return 0;
    };
    events.extend(stuck_note::take_left(&epoch).map(|fields| (report::FREEZE_EVENT, fields)));
    let sent = events.len();
    for (name, fields) in events {
        sink(name, fields, &epoch);
    }
    sent
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use FrameMetric as FM;
    use FrameSlot as FS;
    use InputKind as IK;
    use Span as S;
    use serde_json::json;
    use std::sync::Mutex;

    pub(crate) static GLOBALS: Mutex<()> = Mutex::new(());

    fn setup() -> std::sync::MutexGuard<'static, ()> {
        let guard = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        guard
    }

    fn reset_main() {
        record::reset_for_tests();
        mark_main_thread();
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn us(n: u64) -> Duration {
        Duration::from_micros(n)
    }

    pub(crate) fn drawn(start: Instant, phases_ms: [u64; 3], handoff_ms: u64) -> PresentedFrame {
        let [layout, prepaint, paint] = phases_ms.map(ms);
        let draw_end = start + layout + prepaint + paint;
        PresentedFrame {
            draw_start: start,
            layout_start: start,
            layout,
            prepaint,
            paint,
            draw_end,
            submitted_at: draw_end + ms(handoff_ms),
            target_presented_at: None,
        }
    }

    fn unit(start: Instant) -> PresentedFrame {
        drawn(start, [1, 1, 1], 1)
    }

    fn frame(slot: FS, window: u64, start: Instant, phases_ms: [u64; 3]) -> Instant {
        let f = drawn(start, phases_ms, 0);
        record::record_frame(slot, window, &f, 0);
        f.submitted_at
    }

    fn input_at(kind: IK, event_time: Instant, dur_ms: u64, late: Option<bool>) -> InputLatency {
        InputLatency {
            kind,
            event_time,
            presented_time: event_time + ms(dur_ms),
            late,
        }
    }

    fn sc(span: S) -> u64 {
        report::totals().spans[span as usize].count
    }

    fn input_to_frame(slot: FS) -> u64 {
        report::totals().frames[slot as usize][FM::InputToFrame as usize].count
    }

    fn busy(dur_ms: u64, body: impl FnOnce()) {
        let start = now_ns();
        record::main_busy_began(start);
        body();
        record::main_busy_ended(start + dur_ms * 1_000_000);
    }

    fn tick_empty(t: &mut report::Telemetry, epoch: Option<&str>, at: Instant) {
        assert!(t.tick(epoch, at, TELEMETRY_INTERVAL).is_empty());
    }

    fn assert_omnibox_stall() -> Hang {
        mark_main_thread();
        busy(450, || {
            record(S::SessionSave, ms(30));
            record(S::OmniboxQuery, ms(300));
        });
        let hangs = recent_hangs();
        assert_eq!((hangs.len(), hangs[0].culprit), (1, "omnibox.query"));
        hangs[0]
    }

    type Captured = Vec<(&'static str, Map<String, Value>, String)>;

    fn capture_telemetry(epoch: Option<&'static str>) -> Arc<Mutex<Captured>> {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&sent);
        set_telemetry(
            Arc::new(move || epoch.map(str::to_owned)),
            Arc::new(move |n, f, e| seen.lock().unwrap().push((n, f, e.to_owned()))),
        );
        sent
    }

    fn check_fields(map: &Map<String, Value>, want: Value) {
        for (k, v) in want.as_object().unwrap() {
            assert_eq!(map.get(k), Some(v), "{k}");
        }
    }

    fn with_frozen(f: impl FnOnce(record::FrozenClock)) {
        record::reset_for_tests();
        f(record::freeze_clock(1_000_000));
    }

    fn frozen_rotation<T>(
        before_fn: impl FnOnce(Instant) -> T,
        after_fn: impl FnOnce(T, Instant, Instant),
    ) -> Map<String, Value> {
        record::reset_for_tests();
        let clock = record::freeze_clock(1_000_000);
        let started = clock.now();
        let mut t = report::Telemetry::new(started);
        tick_empty(&mut t, Some("a"), started);
        let state = before_fn(started);
        let changed = started + TELEMETRY_INTERVAL;
        tick_empty(&mut t, Some("b"), changed);
        let after = clock.advance(ms(1));
        record::period_began_at(record::ns_at(started) + 1);
        after_fn(state, started, after);
        t.tick(Some("b"), changed + TELEMETRY_INTERVAL, TELEMETRY_INTERVAL)
            .into_iter()
            .find_map(|(n, m)| (n == "perf_gpui").then_some(m))
            .expect("perf")
    }

    fn run_reporter_until(
        started: Instant,
        interval: Duration,
        trigger: impl FnOnce(),
        done: impl Fn() -> bool,
    ) {
        let handle = std::thread::spawn(move || run_report_loop(Mode::On, started, interval));
        trigger();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !done() {
            std::thread::sleep(ms(10));
        }
        STOPPING.store(true, Ordering::Release);
        wake_reporter();
        handle.join().expect("report loop exits");
        reset_telemetry_for_tests();
    }

    #[test]
    fn window_frame_counts_slides_and_period_filtering() {
        let _lock = setup();
        let before = frame_counts(FS::Main);
        let slot = &record::SLOTS[FS::Main as usize];
        slot.frames.fetch_add(24, Ordering::Relaxed);
        slot.late.fetch_add(2, Ordering::Relaxed);
        slot.dropped.fetch_add(3, Ordering::Relaxed);
        let slide = frame_counts(FS::Main).since(before);
        assert_eq!((slide.frames, slide.late, slide.dropped), (24, 2, 3));
        assert_eq!(before.since(frame_counts(FS::Main)), FrameCounts::default());

        record::reset_for_tests();
        let start = Instant::now();
        let before = window_frame_counts(9_001);
        let present_n = |w: u64, range: std::ops::Range<u64>| {
            let mut wf = WindowFrames::new(FS::Main, w);
            for i in range {
                wf.presented(&unit(start + ms(17 * i)));
            }
            wf
        };
        present_n(9_001, 0..5);
        present_n(9_002, 0..7);
        assert_eq!(window_frame_counts(9_001).since(before).frames, 5);
        assert_eq!(window_frame_counts(9_002).frames, 7);
        assert_eq!(window_frame_counts(9_003), FrameCounts::default());

        record::reset_for_tests();
        let mut frames = present_n(9_100, 0..1);
        let kept = window_frame_mark(9_100);
        for i in 1..4 {
            frames.presented(&unit(start + ms(17 * i)));
        }
        assert_eq!(window_frames_since(kept).map(|c| c.frames), Some(3));
        let displaced = window_frame_mark(9_100);
        for w in 0..32 {
            WindowFrames::new(FS::Main, 9_200 + w).presented(&unit(start + ms(80)));
        }
        frames.presented(&unit(start + ms(100)));
        assert_eq!(window_frames_since(displaced), None);
        assert_eq!(window_frames_since(window_frame_mark(9_999)), None);

        record::reset_for_tests();
        let mut frames = WindowFrames::new(FS::Main, 9_004);
        let drawn_before = Instant::now();
        record::period_began_at(now_ns() + 1);
        frames.presented(&unit(drawn_before));
        assert_eq!(window_frame_counts(9_004).frames, 0);
        frames.presented(&unit(Instant::now() + ms(5)));
        assert_eq!(window_frame_counts(9_004).frames, 1);
    }

    #[test]
    fn pacer_restarts_each_clock_without_losing_real_drops() {
        let mut pacer = FramePacer::default();
        let start = Instant::now() + Duration::from_secs(1);
        let refresh = Duration::from_micros(16_667);
        let mut sample = |tick, targeted: bool| {
            let mut frame = unit(start + refresh * tick);
            frame.target_presented_at = targeted.then_some(frame.submitted_at + refresh * 2);
            pacer.dropped(&frame)
        };
        for tick in 0..4 {
            assert_eq!(sample(tick, true), 0);
        }
        for tick in 4..8 {
            assert_eq!(sample(tick, false), 0);
        }
        assert_eq!(sample(9, false), 1);
        for tick in 10..14 {
            assert_eq!(sample(tick, true), 0);
        }
        assert_eq!(sample(16, true), 2);
        assert_eq!(sample(21, false), 0);
        assert_eq!(pacer.refresh_us(), Some(16_667));
    }

    #[test]
    fn modes_frame_phases_lateness_pacer_and_memory_budget() {
        let modes = [
            (None, Mode::On),
            (Some("0"), Mode::On),
            (Some("1"), Mode::Summary),
            (Some("trace"), Mode::Trace),
        ];
        for (raw, want) in modes {
            assert_eq!(Mode::from_env(raw), want);
        }

        let start = Instant::now();
        let late_cases = [
            ([10, 5, 5], 2, Some(25), false),
            ([1, 1, 1], 1, Some(2), true),
            ([10, 5, 1], 1, None, true),
            ([10, 4, 1], 1, None, false),
        ];
        for (phases, handoff, target_ms, want_late) in late_cases {
            let mut f = drawn(start, phases, handoff);
            f.target_presented_at = target_ms.map(|t| start + ms(t));
            assert_eq!(f.late(), want_late);
        }

        let mut f = drawn(start, [3, 4, 5], 2);
        f.draw_start = start - ms(1);
        assert_eq!(
            (f.prepaint_start(), f.paint_start()),
            (start + ms(3), start + ms(7))
        );
        assert_eq!((f.draw(), f.handoff(), f.total()), (ms(13), ms(2), ms(15)));

        let targeted = |target: Instant| {
            let mut f = drawn(target - ms(6), [1, 1, 1], 0);
            f.target_presented_at = Some(target);
            f
        };
        let (refresh, mut pacer, mut target) = (
            us(8_333),
            FramePacer::default(),
            Instant::now() + Duration::from_secs(1),
        );
        for _ in 0..6 {
            assert_eq!(pacer.dropped(&targeted(target)), 0);
            target += refresh;
        }
        assert_eq!(pacer.refresh_us(), Some(8_333));
        target += refresh * 2;
        assert_eq!(pacer.dropped(&targeted(target)), 2);
        target += ms(400);
        assert_eq!(pacer.dropped(&targeted(target)), 0);

        let (mut slow, mut target) = (
            FramePacer::default(),
            Instant::now() + Duration::from_secs(1),
        );
        for _ in 0..12 {
            assert_eq!(slow.dropped(&targeted(target)), 0);
            target += us(16_667);
        }

        assert!(static_bytes() < 64 * 1024, "{}", static_bytes());
        assert!(trace::CAPACITY * std::mem::size_of::<trace::Event>() < 1024 * 1024);
    }

    #[test]
    fn spans_frames_window_open_and_input_latency_recording() {
        let _guard = setup();
        mark_main_thread();
        {
            let _outer = span(S::OmniboxQuery);
            assert_eq!(current_span(), Some(S::OmniboxQuery));
            {
                let _inner = span(S::FaviconDecode);
                assert_eq!(current_span(), Some(S::FaviconDecode));
            }
            assert_eq!(current_span(), Some(S::OmniboxQuery));
        }
        assert_eq!(current_span(), None);
        record(S::EngineReply, ms(3));
        let reply = report::totals().spans[S::EngineReply as usize];
        assert_eq!([S::OmniboxQuery, S::FaviconDecode].map(sc), [1, 1]);
        assert_eq!((reply.count, reply.max_us), (1, 3_000));

        record::reset_for_tests();
        let (mut win, mut at) = (WindowFrames::new(FS::Settings, 9), Instant::now());
        for _ in 0..5 {
            win.presented(&drawn(at, [2, 1, 1], 1));
            at += us(FRAME_BUDGET_US);
        }
        win.presented(&drawn(at + us(FRAME_BUDGET_US), [20, 1, 1], 1));
        let totals = report::totals();
        assert_eq!(totals.frame_counts[FS::Settings as usize], [6, 1, 2]);
        assert_eq!(totals.frame_counts[FS::Main as usize], [0, 0, 0]);
        let m = |metric: FM| totals.frames[FS::Settings as usize][metric as usize];
        assert_eq!((m(FM::Layout).count, m(FM::Layout).max_us), (6, 20_000));
        assert_eq!(
            [FM::Draw, FM::Handoff, FM::Frame].map(|k| m(k).max_us),
            [22_000, 1_000, 23_000]
        );

        record::reset_for_tests();
        let (t0, win) = (Instant::now(), WindowFrames::new(FS::Main, 4));
        win.input_latency(&input_at(IK::Scroll, t0, 12, Some(false)));
        win.input_latency(&input_at(IK::Scroll, t0, 40, Some(true)));
        win.input_latency(&input_at(IK::Momentum, t0, 20, None));
        record_input_latency(FS::Little, &input_at(IK::Magnify, t0, 150, Some(true)));
        let totals = report::totals();
        let inp = |s: FS, k: IK| &totals.inputs[s as usize][k as usize];
        let scroll = inp(FS::Main, IK::Scroll);
        assert_eq!(
            (scroll.latency.count, scroll.latency.max_us, scroll.late),
            (2, 40_000, 1)
        );
        assert_eq!(scroll.bands, [1, 0, 1, 0, 0]);
        let mom = inp(FS::Main, IK::Momentum);
        assert_eq!(
            (mom.latency.count, mom.late, mom.bands),
            (1, 0, [0, 1, 0, 0, 0])
        );
        assert_eq!(inp(FS::Little, IK::Magnify).bands, [0, 0, 0, 0, 1]);
        assert_eq!(inp(FS::Settings, IK::Scroll).latency.count, 0);
        assert_eq!([16_666, 16_667, 100_000].map(latency_band), [0, 1, 4]);

        record::reset_for_tests();
        let opening = window_opening(FS::Settings);
        std::thread::sleep(ms(5));
        opening.opened(77);
        frame(FS::Settings, 12, Instant::now(), [1, 1, 1]);
        assert_eq!(sc(S::FirstFrameSettings), 0);
        frame(FS::Settings, 77, Instant::now(), [1, 1, 1]);
        frame(FS::Settings, 77, Instant::now(), [1, 1, 1]);
        let first = report::totals().spans[S::FirstFrameSettings as usize];
        assert_eq!((sc(S::OpenSettingsWindow), first.count), (1, 1));
        assert!(first.max_us >= 5_000);
    }

    #[test]
    fn pending_input_stays_isolated_across_windows_and_slot_collisions() {
        let _guard = setup();
        for other in [2, 17] {
            with_frozen(|clock| {
                let at = clock.now();
                frame(FS::Main, 1, at, [1, 1, 1]);
                frame(FS::Main, other, at, [1, 1, 1]);
                note_window_input(1);
                frame(FS::Main, other, clock.advance(ms(2)), [1, 1, 1]);
                assert_eq!(input_to_frame(FS::Main), 0, "other={other}");
                frame(FS::Main, 1, clock.advance(ms(2)), [1, 1, 1]);
                assert_eq!(input_to_frame(FS::Main), 1, "other={other}");
            });
        }
    }

    #[test]
    fn main_thread_stalls_freezes_culprits_and_nested_spans() {
        let _guard = setup();
        let hang = assert_omnibox_stall();
        assert!(hang.us >= 450_000);
        assert_eq!(report::totals().stalls, [1, 0, 0, 0, 0, 0]);
        busy(1, || ());
        assert_eq!(recent_hangs().len(), 1);
        busy(2_500, || {
            keystroke_began();
            keystroke_handled(Some("workspace::NewTab"));
        });
        assert_eq!(report::totals().stalls, [1, 0, 0, 1, 0, 0]);
        assert_eq!(actions()[0].name, "workspace::NewTab");

        reset_main();
        input_waited(ms(900));
        set_action_in_flight(|| "switchTab");
        busy(600, || {
            for wait in [120, 380, 40] {
                input_waited(ms(wait));
            }
        });
        let hang = recent_hangs()[0];
        assert_eq!(
            (hang.input_wait_us, hang.action_in_flight),
            (380_000, "switchTab")
        );
        let freeze = report::freeze_event(&hang, Duration::from_secs(60));
        check_fields(
            &freeze,
            json!({ "input_wait_ms": 380, "action_in_flight": "switchTab" }),
        );
        busy(700, || ());
        assert_eq!(recent_hangs()[0].input_wait_us, 0);
        std::thread::spawn(|| input_waited(ms(500))).join().unwrap();
        busy(800, || ());
        assert_eq!(recent_hangs()[0].input_wait_us, 0);
        record::reset_for_tests();
        busy(500, || ());
        assert_eq!(recent_hangs()[0].action_in_flight, "none");

        reset_main();
        busy(500, || {
            record(S::EngineReply, ms(700));
            record(S::WebkitReply, ms(650));
            let past = Instant::now()
                .checked_sub(ms(600))
                .unwrap_or_else(Instant::now);
            record_latency_since(S::SettingsQuery, past);
            record(S::SessionSave, ms(300));
        });
        let hang = recent_hangs()[0];
        assert_eq!(hang.culprit, "session.save");
        assert!(sc(S::SettingsQuery) >= 1);
        assert_eq!(
            report::freeze_event(&hang, Duration::from_secs(60))["activity"],
            "session_save"
        );
        let all_names = S::ALL
            .iter()
            .map(|s| s.name())
            .chain(FS::ALL.iter().map(|s| s.trace_name(FM::Frame)));
        for name in all_names {
            assert!(!names::field_name(name).contains('.'), "{name}");
        }

        reset_main();
        {
            let _open = span(S::OpenSettingsWindow);
            {
                let _inner = span(S::SettingsQuery);
                std::thread::sleep(ms(260));
            }
            std::thread::sleep(ms(5));
        }
        let hangs = recent_hangs();
        assert_eq!((hangs.len(), hangs[0].culprit), (1, "settings.query"));
        record::main_busy_began(hangs[0].at_ns + 1);
        record::main_busy_ended(hangs[0].at_ns + 400_000_000);
        assert_eq!(recent_hangs().len(), 1);
        std::thread::spawn(|| {
            let _s = span(S::SyncCycle);
            std::thread::sleep(ms(260));
        })
        .join()
        .unwrap();
        assert_eq!(recent_hangs().len(), 1);
    }

    #[test]
    fn work_begun_on_or_crossing_period_boundary_stays_out_of_new_period() {
        let _guard = setup();
        with_frozen(|_| {
            mark_main_thread();
            let crossing = span(S::SessionSave);
            record::period_began_at(crossing.began_ns());
            drop(crossing);
            drop(span(S::SettingsQuery));
            assert_eq!((sc(S::SessionSave), sc(S::SettingsQuery)), (0, 1));
        });

        with_frozen(|_| {
            keystroke_began();
            record::period_began_at(record::keystroke_began_ns());
            keystroke_handled(Some("workspace::NewTab"));
            assert_eq!(sc(S::KeyAction), 0);
            keystroke_began();
            keystroke_handled(Some("workspace::NewTab"));
            assert_eq!(sc(S::KeyAction), 1);
        });

        with_frozen(|clock| {
            let opening = window_opening(FS::Settings);
            record::period_began_at(opening.began_ns());
            opening.opened(77);
            frame(FS::Settings, 77, clock.now(), [1, 1, 1]);
            assert_eq!(
                [S::OpenSettingsWindow, S::FirstFrameSettings].map(sc),
                [0, 0]
            );
        });

        with_frozen(|clock| {
            note_input(FS::Main, 5);
            record::period_began_at(record::pending_input_ns(5));
            frame(FS::Main, 5, clock.now(), [1, 1, 1]);
            assert_eq!(input_to_frame(FS::Main), 0);
            let at = clock.advance(ms(5));
            note_input(FS::Main, 5);
            frame(FS::Main, 5, at, [1, 1, 1]);
            assert_eq!(input_to_frame(FS::Main), 1);
            let at = clock.advance(ms(5));
            note_input(FS::Main, 5);
            record::period_began_at(now_ns());
            note_input(FS::Main, 5);
            frame(FS::Main, 5, at, [1, 1, 1]);
            assert_eq!(input_to_frame(FS::Main), 2);
        });

        for (raced, expect_recent) in [(false, 1), (true, 0)] {
            reset_main();
            let since = if raced {
                record::main_busy_began_while_a_period_begins()
            } else {
                let s = now_ns();
                record::main_busy_began(s);
                record::period_began_at(s);
                s
            };
            record::main_busy_ended(since + 450_000_000);
            assert_eq!((sc(S::MainBusy), report::totals().stalls), (0, [0; 6]));
            assert!(record::take_queued_hangs().is_empty());
            if expect_recent > 0 {
                assert_eq!(recent_hangs().len(), expect_recent);
            }
        }

        fn rotate_period() -> &'static str {
            record::begin_period(|| ());
            "rotate"
        }
        reset_main();
        set_action_in_flight(rotate_period);
        span(S::SessionSave).end_after(ms(450));
        assert_eq!(sc(S::SessionSave), 0);
        assert!(record::take_queued_hangs().is_empty());
        assert_eq!(recent_hangs().len(), 1);
    }

    #[test]
    fn the_last_freeze_is_the_newest_real_one_and_says_what_was_running() {
        let _guard = setup();
        assert_eq!(report::last_freeze_text(), None);
        let clock = record::freeze_clock(60_000_000_000);
        record::note_stall(now_ns(), 300_000, "session.save");
        assert_eq!(
            report::last_freeze_text().as_deref(),
            Some("No freeze since Ardia started. The longest pause was 300 ms.")
        );
        record::note_stall(now_ns(), 900_000, "sync.cycle");
        clock.advance(ms(5_000));
        record::note_stall(now_ns(), 300_000, "session.save");
        clock.advance(ms(7_000));
        let text = report::last_freeze_text().expect("a freeze");
        assert!(
            text.starts_with("The main thread froze for 900 ms, 12 s ago\n"),
            "{text}"
        );
        assert!(text.contains("\"activity\": \"sync_cycle\""), "{text}");
        for _ in 0..record::MAX_HANGS {
            record::note_stall(now_ns(), 300_000, "session.save");
        }
        assert_eq!(
            report::last_freeze_text().as_deref(),
            Some(
                "No freeze in the recent record. The longest pause since Ardia started was 900 ms."
            )
        );
    }

    #[test]
    fn a_long_pause_around_a_shorter_recorded_one_still_counts_as_the_longest() {
        let _guard = setup();
        mark_main_thread();
        busy(900, || span(S::OmniboxQuery).end_after(ms(300)));
        assert_eq!(recent_hangs()[0].us, 300_000);
        assert_eq!(
            report::last_freeze_text().as_deref(),
            Some(
                "No freeze in the recent record. The longest pause since Ardia started was 900 ms."
            )
        );
    }

    #[test]
    fn telemetry_consent_gating_and_period_rotation() {
        let _guard = setup();
        let started = Instant::now();
        let mut telemetry = report::Telemetry::new(started);
        record(S::OmniboxQuery, ms(4));
        record::note_stall(now_ns(), 900_000, "sync.cycle");
        let later = started + Duration::from_secs(7_200);
        tick_empty(&mut telemetry, None, started);
        tick_empty(&mut telemetry, None, later);

        let sent = capture_telemetry(None);
        record::note_stall(now_ns(), 900_000, "sync.cycle");
        assert_eq!(send_telemetry(&mut telemetry, later, Duration::ZERO), 0);
        assert!(sent.lock().unwrap().is_empty());

        let on_at = later + Duration::from_secs(1);
        tick_empty(&mut telemetry, Some("a"), on_at);
        record::period_began_at(now_ns().saturating_sub(10_000_000));
        record(S::OmniboxQuery, ms(6));
        record::note_stall(record::ns_at(on_at) + 1, 500_000, "omnibox.query");
        let events = telemetry.tick(Some("a"), on_at + TELEMETRY_INTERVAL, TELEMETRY_INTERVAL);
        let names: Vec<_> = events.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["app_freeze", "perf_gpui", "perf_omnibox"]);
        check_fields(&events[0].1, json!({ "activity": "omnibox_query" }));
        check_fields(
            &events[1].1,
            json!({ "main_stall_500ms_1s": 1, "main_stall_250_500ms": 0 }),
        );
        check_fields(&events[2].1, json!({ "samples": 1, "max_ms": 6.0 }));
        assert!(events[1].1.get("omnibox_query_count").is_none());
        tick_empty(&mut telemetry, None, on_at);
        *TELEMETRY.lock().unwrap() = None;

        record::reset_for_tests();
        let started = Instant::now();
        let mut t = report::Telemetry::new(started);
        tick_empty(&mut t, Some("a"), started);
        let crossing = span(S::SessionSave);
        let changed = started + TELEMETRY_INTERVAL;
        tick_empty(&mut t, Some("b"), changed);
        drop(crossing);
        drop(span(S::SettingsQuery));
        let events = t.tick(Some("b"), changed + TELEMETRY_INTERVAL, TELEMETRY_INTERVAL);
        let (_, perf) = events
            .iter()
            .find(|(n, _)| *n == "perf_gpui")
            .expect("perf");
        assert_eq!(perf["settings_query_count"], 1);
        assert!(perf.get("session_save_count").is_none());

        let perf = frozen_rotation(
            |_| window_opening(FS::Main),
            |opening, before, after| {
                opening.opened(41);
                let lat = InputLatency {
                    kind: IK::Scroll,
                    event_time: before,
                    presented_time: after,
                    late: Some(true),
                };
                record_input_latency(FS::Main, &lat);
                record::record_frame(FS::Main, 41, &unit(after), 0);
                record::note_stall(record::ns_at(before), 900_000, "sync.cycle");
                record::main_busy_began(record::ns_at(before));
                record::main_busy_ended(now_ns());
                drop(span(S::SettingsQuery));
            },
        );
        for k in [
            "input_main_scroll_count",
            "input_main_scroll_late",
            "main_busy_count",
        ] {
            assert!(perf.get(k).is_none(), "{k}");
        }
        assert!(!perf.keys().any(|k| k.contains("first_frame")));
        for name in record::STALL_NAMES {
            assert_eq!(perf[&format!("main_stall_{name}")], 0, "{name}");
        }
        assert_eq!(perf["main_stall_longest_ms"], 0);

        let perf = frozen_rotation(
            |_| (),
            |_, before, _| {
                WindowFrames::new(FS::Main, 43).presented(&drawn(before, [30, 1, 1], 40));
            },
        );
        assert!(!perf.keys().any(|k| k.starts_with("frame_main")));

        record::reset_for_tests();
        let started = Instant::now();
        let mut t = report::Telemetry::new(started);
        tick_empty(&mut t, Some("a"), started);
        record(S::SettingsQuery, ms(12));
        record::note_stall(record::ns_at(started) + 1, 900_000, "sync.cycle");
        let changed = started + TELEMETRY_INTERVAL;
        tick_empty(&mut t, Some("b"), changed);
        drop(span(S::SessionSave));
        record::note_stall(record::ns_at(changed) + 1, 300_000, "session.save");
        let sent = capture_telemetry(Some("b"));
        assert_eq!(
            send_telemetry(&mut t, changed + TELEMETRY_INTERVAL, TELEMETRY_INTERVAL),
            1
        );
        let sent = sent.lock().unwrap();
        let (name, perf, epoch) = &sent[0];
        assert_eq!((*name, epoch.as_str()), ("perf_gpui", "b"));
        assert!(perf.get("settings_query_count").is_none());
        let want = json!({
            "session_save_count": 1,
            "main_stall_250_500ms": 1,
            "main_stall_500ms_1s": 0,
            "main_stall_longest_ms": 300
        });
        check_fields(perf, want);
        *TELEMETRY.lock().unwrap() = None;
    }

    #[test]
    fn telemetry_fields_snapshot_shape_and_summary_text() {
        let _guard = setup();
        let before = report::totals();
        record(S::SettingsQuery, ms(12));
        frame(FS::Main, 3, Instant::now(), [3, 2, 1]);
        let t0 = Instant::now();
        for dur in [9, 21, 120] {
            record_input_latency(
                FS::Settings,
                &input_at(IK::Momentum, t0, dur, Some(dur > 100)),
            );
        }
        let fields = report::perf_event(&before, &report::totals(), TELEMETRY_INTERVAL);
        check_fields(
            &fields,
            json!({
                "input_settings_momentum_count": 3,
                "input_settings_momentum_late": 1,
                "input_settings_momentum_under_17ms": 1,
                "input_settings_momentum_17_33ms": 1,
                "input_settings_momentum_over_100ms": 1,
                "frame_main_draw_count": 1,
                "frame_main_draw_max_ms": 6.0,
                "settings_query_count": 1,
                "settings_query_max_ms": 12.0,
                "frame_main_frames": 1,
                "frame_main_layout_max_ms": 3.0,
                "interval_s": 3_600
            }),
        );
        assert!(fields.get("input_settings_momentum_p50_ms").is_none());
        assert!(fields.get("input_main_scroll_count").is_none());
        for (k, v) in &fields {
            let ok = v.is_number()
                && k.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            assert!(ok, "{k}");
        }

        record::reset_for_tests();
        record(S::ControlRequest, ms(2));
        let snap = snapshot_json();
        let top_keys = "enabled mode spans frames main_thread hangs actions trace memory_bytes strict input_latency";
        for k in top_keys.split_whitespace() {
            assert!(snap.get(k).is_some(), "{k}");
        }
        assert_eq!(snap["spans"].as_object().unwrap().len(), S::COUNT);
        assert_eq!(snap["spans"]["control.request"]["count"], 1);
        for f in "count mean_ms p50_ms p90_ms p99_ms max_ms total_ms".split_whitespace() {
            assert!(snap["spans"]["omnibox.query"][f].is_number(), "{f}");
        }
        assert_eq!(snap["frames"].as_object().unwrap().len(), FS::COUNT);
        assert!(snap["frames"]["settings"]["input_to_frame"]["p99_ms"].is_number());
        assert!(snap["frames"]["main"]["handoff"]["p99_ms"].is_number());
        for slot in FS::ALL {
            for kind in IK::ALL {
                let entry = &snap["input_latency"][slot.name()][kind.name()];
                assert!(entry["p99_ms"].is_number() && entry["late"].is_u64());
            }
        }
        assert!(snap["main_thread"]["stalls"]["over_10s"].is_number());

        record::reset_for_tests();
        let before = report::totals();
        record(S::SessionRestore, ms(80));
        frame(FS::Settings, 5, Instant::now(), [30, 2, 1]);
        record_input_latency(
            FS::Main,
            &input_at(IK::Scroll, Instant::now(), 25, Some(true)),
        );
        let text = report::summary_text(Some(&before), &report::totals(), 5);
        let expected = [
            "frames settings: 1 drawn, 1 late",
            "input to present main scroll",
            "1 late",
            "session.restore",
        ];
        for needle in expected {
            assert!(text.contains(needle), "{needle} missing from {text}");
        }
    }

    #[test]
    fn reset_for_tests_clears_leaked_globals_and_culprits() {
        let _guard = setup();
        mark_main_thread();
        record::main_busy_began(now_ns());
        span(S::SessionSave).end_after(ms(450));
        keystroke_began();
        keystroke_handled(Some("leaked::Action"));
        keystroke_began();
        window_opening(FS::Main).opened(99);
        std::mem::forget(span(S::SyncCycle));
        assert!(record::has_culprit());

        record::reset_for_tests();
        assert!(!record::has_culprit() && !record::on_main() && actions().is_empty());
        assert_eq!((current_span(), main_busy_for()), (None, None));
        keystroke_handled(Some("after::Reset"));
        frame(FS::Main, 99, Instant::now(), [1, 1, 1]);
        assert_eq!((sc(S::KeyAction), sc(S::FirstFrameMain)), (0, 0));
        assert_omnibox_stall();

        reset_main();
        span(S::SessionSave).end_after(ms(450));
        assert!(record::has_culprit());
        record::reset_for_tests();
        assert!(!record::has_culprit());
        assert_omnibox_stall();
    }

    #[test]
    fn report_loop_wakeups_and_delayed_consent() {
        let _guard = setup();
        reset_telemetry_for_tests();
        let wire_perf = |epoch: &'static str, slot: &Arc<Mutex<Option<Instant>>>| {
            let seen = Arc::clone(slot);
            set_telemetry(
                Arc::new(move || Some(epoch.into())),
                Arc::new(move |name, _, _| {
                    if name == report::PERF_EVENT
                        && let Ok(mut first) = seen.lock()
                    {
                        first.get_or_insert_with(Instant::now);
                    }
                }),
            );
        };

        let first_perf: Arc<Mutex<Option<Instant>>> = Arc::default();
        wire_perf("epoch-1", &first_perf);
        let started = Instant::now();
        run_reporter_until(
            started,
            Duration::from_secs(1),
            || {
                std::thread::sleep(ms(800));
                wake_reporter();
            },
            || first_perf.lock().is_ok_and(|f| f.is_some()),
        );
        let first = first_perf.lock().unwrap().expect("perf summary");
        assert!(first.saturating_duration_since(started) < ms(1_600));

        wake_reporter();
        let before = Instant::now();
        assert!(wait_report_wake(Some(Duration::from_secs(5))));
        assert!(before.elapsed() < Duration::from_secs(1));

        let late_perf: Arc<Mutex<Option<Instant>>> = Arc::default();
        let slot = Arc::clone(&late_perf);
        run_reporter_until(
            Instant::now(),
            ms(60),
            || {
                std::thread::sleep(ms(30));
                wire_perf("epoch-late", &slot);
            },
            || late_perf.lock().is_ok_and(|f| f.is_some()),
        );
        assert!(late_perf.lock().unwrap().is_some());
    }
}

#[cfg(test)]
mod overhead {
    use super::*;

    fn bench(rounds: u32, mut f: impl FnMut(u32)) -> f64 {
        let start = Instant::now();
        for n in 0..rounds {
            f(n);
        }
        start.elapsed().as_nanos() as f64 / f64::from(rounds)
    }

    #[test]
    #[ignore = "@mantrakp04 until 2027-02-28: opt-in timing measurement, cargo test --release -p ardia-profile -- --ignored --nocapture, #4901"]
    fn per_frame_and_per_span_cost() {
        let _guard = tests::GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
        record::reset_for_tests();
        mark_main_thread();
        const ROUNDS: u32 = 2_000_000;
        let clock_ns = bench(ROUNDS, |_| {
            std::hint::black_box(Instant::now());
        });
        let span_ns = bench(ROUNDS, |_| {
            drop(span(std::hint::black_box(Span::OmniboxQuery)));
        });
        let mut windows: Vec<_> = (1..=3)
            .map(|w| WindowFrames::new(FrameSlot::Main, w))
            .collect();
        let frame_ns = bench(ROUNDS, |n| {
            let draw_start = Instant::now();
            let frame = PresentedFrame {
                draw_start,
                layout_start: draw_start,
                layout: Duration::from_micros(400),
                prepaint: Duration::from_micros(300),
                paint: Duration::from_micros(200),
                draw_end: Instant::now(),
                submitted_at: Instant::now(),
                target_presented_at: Some(draw_start + Duration::from_micros(8_333)),
            };
            windows[std::hint::black_box(n as usize % 3)].presented(&frame);
        });
        const MISS_EVERY: u32 = 60;
        const BATCH_MISSES: u32 = 32;
        const BATCH_FRAMES: u32 = BATCH_MISSES * MISS_EVERY;
        const BATCHES: u32 = ROUNDS / BATCH_FRAMES;
        for enabled in [false, true, true, false] {
            record::report_fps(enabled);
            let expected_events = if enabled { BATCH_MISSES as usize } else { 0 };
            let cadence = FrameCadence::new(FrameSlot::Main);
            let totals = || record::fps_totals()[FrameSlot::Main as usize];
            let before = totals();
            let tick = Duration::from_nanos(8_333_333);
            let mut at = Duration::ZERO;
            let mut cost = 0.0;
            for _ in 0..BATCHES {
                cost += bench(BATCH_FRAMES, |i| {
                    cadence.submit(
                        Some(tick),
                        Some(FrameActivity::ProfileSwipe),
                        Duration::from_millis(2),
                        Some(i as usize),
                    );
                    let miss = (i + 1).is_multiple_of(MISS_EVERY);
                    at += tick * if miss { 2 } else { 1 };
                    cadence.displayed(i as usize, at);
                });
                assert_eq!(wait_report_wake(Some(Duration::ZERO)), enabled);
                assert_eq!(record::take_fps_events(0).len(), expected_events);
            }
            let mut fields = Map::new();
            totals().write(&before, &mut fields, "");
            assert_eq!(fields["fps_intervals"], BATCH_FRAMES * BATCHES - 1);
            assert_eq!(fields["missed_refreshes"], BATCH_MISSES * BATCHES);
            assert_eq!(fields["fps_source"], "displayed");
            let cost = cost / f64::from(BATCHES);
            println!(
                "cadence reporting={enabled} submit+display {cost:.1} ns/frame, one missed refresh every {MISS_EVERY} frames, queue drains excluded"
            );
        }
        let event_time = Instant::now();
        let input_ns = bench(ROUNDS, |n| {
            record_input_latency(
                FrameSlot::Main,
                &InputLatency {
                    kind: InputKind::Scroll,
                    event_time,
                    presented_time: event_time + Duration::from_micros(u64::from(n % 40_000)),
                    late: Some(n % 7 == 0),
                },
            );
        });
        println!("input latency sample {input_ns:.1} ns");
        println!(
            "Instant::now {clock_ns:.1} ns, span {span_ns:.1} ns, frame bookkeeping {frame_ns:.1} ns ({:.4}% of a 16.67 ms frame), static memory {} bytes",
            frame_ns / 16_666_667.0 * 100.0,
            static_bytes()
        );
    }
}
