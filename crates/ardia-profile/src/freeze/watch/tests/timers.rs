use super::*;

struct MockBackend {
    arms: std::sync::atomic::AtomicUsize,
    last_arm_ns: AtomicU64,
    disarms: std::sync::atomic::AtomicUsize,
    wakes: std::sync::atomic::AtomicUsize,
    arm_hits: AtomicBool,
    disarm_hits: AtomicBool,
}

impl MockBackend {
    fn new() -> Self {
        Self {
            arms: std::sync::atomic::AtomicUsize::new(0),
            last_arm_ns: AtomicU64::new(0),
            disarms: std::sync::atomic::AtomicUsize::new(0),
            wakes: std::sync::atomic::AtomicUsize::new(0),
            arm_hits: AtomicBool::new(true),
            disarm_hits: AtomicBool::new(true),
        }
    }
}

impl WatchBackend for MockBackend {
    fn arm_timer(&self, delay_ns: u64) -> bool {
        self.arms.fetch_add(1, Ordering::SeqCst);
        self.last_arm_ns.store(delay_ns, Ordering::SeqCst);
        self.arm_hits.load(Ordering::SeqCst)
    }

    fn disarm_timer(&self) -> bool {
        self.disarms.fetch_add(1, Ordering::SeqCst);
        self.disarm_hits.load(Ordering::SeqCst)
    }

    fn wake(&self) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn every_short_turn_cancels_its_timer_even_in_a_burst() {
    let core = WatchCore::new();
    let stopping = AtomicBool::new(false);
    let backend = MockBackend::new();

    for step in 0..20 {
        let start = (1_000 + step * 16) * MS;
        core.busy_began(start, start, &stopping, Some(&backend), None);
        assert!(core.is_armed());
        assert_eq!(backend.last_arm_ns.load(Ordering::SeqCst), MARK_NS);
        core.busy_ended(Some(&backend));
        assert!(!core.is_armed());
    }
    assert_eq!(backend.arms.load(Ordering::SeqCst), 20);
    assert_eq!(backend.disarms.load(Ordering::SeqCst), 20);
    assert_eq!(backend.wakes.load(Ordering::SeqCst), 0);
}

#[test]
fn delayed_busy_start_arms_remaining_deadline_or_wakes_immediately() {
    let core = WatchCore::new();
    let stopping = AtomicBool::new(false);
    let backend = MockBackend::new();

    core.busy_began(1_000 * MS, 1_100 * MS, &stopping, Some(&backend), None);
    assert_eq!(backend.arms.load(Ordering::SeqCst), 1);
    assert_eq!(
        backend.last_arm_ns.load(Ordering::SeqCst),
        MARK_NS - 100 * MS
    );
    assert_eq!(backend.wakes.load(Ordering::SeqCst), 0);

    core.reset();
    core.busy_began(
        2_000 * MS,
        2_000 * MS + MARK_NS + 25 * MS,
        &stopping,
        Some(&backend),
        None,
    );
    assert_eq!(backend.arms.load(Ordering::SeqCst), 1);
    core.reset();
    backend.arm_hits.store(false, Ordering::SeqCst);
    core.busy_began(3_000 * MS, 3_000 * MS, &stopping, Some(&backend), None);
    assert_eq!(backend.arms.load(Ordering::SeqCst), 2);
    assert_eq!(backend.wakes.load(Ordering::SeqCst), 2);
    assert!(core.is_armed());
}

#[test]
fn a_stretch_ending_before_ten_seconds_cancels_that_wait_and_the_next_stretch_arms_its_own() {
    let core = WatchCore::new();
    let stopping = AtomicBool::new(false);
    let backend = MockBackend::new();
    let busy = AtomicU64::new(0);

    busy.store(1_000 * MS, Ordering::SeqCst);
    core.busy_began(1_000 * MS, 1_000 * MS, &stopping, Some(&backend), None);
    core.mark_awake();
    assert_eq!(
        core.arm_wait(
            LIVE_HANG_NS - 600 * MS,
            1_000 * MS,
            &busy,
            &stopping,
            &backend
        ),
        Armed::Waiting
    );
    assert_eq!(
        backend.last_arm_ns.load(Ordering::SeqCst),
        LIVE_HANG_NS - 600 * MS
    );

    busy.store(0, Ordering::SeqCst);
    core.busy_ended(Some(&backend));
    assert!(
        !core.is_armed(),
        "the ten second wait goes with its stretch"
    );

    busy.store(2_000 * MS, Ordering::SeqCst);
    core.busy_began(2_000 * MS, 2_000 * MS, &stopping, Some(&backend), None);
    assert!(core.is_armed());
    assert_eq!(
        backend.last_arm_ns.load(Ordering::SeqCst),
        MARK_NS,
        "the next stretch is sampled from its own 400 ms mark"
    );
}

#[test]
fn a_wait_armed_after_its_stretch_changed_never_sleeps_on_the_old_deadline() {
    let core = WatchCore::new();
    let stopping = AtomicBool::new(false);
    let backend = MockBackend::new();
    let busy = AtomicU64::new(0);

    busy.store(1_000 * MS, Ordering::SeqCst);
    core.busy_began(1_000 * MS, 1_000 * MS, &stopping, Some(&backend), None);
    core.mark_awake();

    busy.store(0, Ordering::SeqCst);
    core.busy_ended(Some(&backend));
    busy.store(2_000 * MS, Ordering::SeqCst);
    core.busy_began(2_000 * MS, 2_000 * MS, &stopping, Some(&backend), None);
    assert_eq!(
        backend.arms.load(Ordering::SeqCst),
        1,
        "with the watchdog awake, the next stretch arms nothing"
    );

    let disarms = backend.disarms.load(Ordering::SeqCst);
    assert_eq!(
        core.arm_wait(
            LIVE_HANG_NS - 600 * MS,
            1_000 * MS,
            &busy,
            &stopping,
            &backend
        ),
        Armed::Stale,
        "a ten second wait for a stretch that already ended is dropped"
    );
    assert_eq!(backend.disarms.load(Ordering::SeqCst), disarms + 1);
    assert!(core.is_armed(), "the watchdog stays awake to look again");

    busy.store(0, Ordering::SeqCst);
    assert_eq!(
        core.arm_wait(MARK_NS, 2_000 * MS, &busy, &stopping, &backend),
        Armed::Stale,
        "the same holds when the main thread went idle in between"
    );
}

#[test]
fn already_fired_timer_and_shutdown_keep_watch_core_consistent() {
    let core = WatchCore::new();
    let stopping = AtomicBool::new(false);
    let backend = MockBackend::new();
    let busy = AtomicU64::new(0);

    busy.store(2_000 * MS, Ordering::SeqCst);
    core.busy_began(2_000 * MS, 2_000 * MS, &stopping, Some(&backend), None);
    backend.disarm_hits.store(false, Ordering::SeqCst);
    busy.store(0, Ordering::SeqCst);
    core.busy_ended(Some(&backend));
    assert!(core.is_armed());
    core.mark_awake();
    assert!(!core.disarm(0, &busy));
    assert!(!core.is_armed());

    backend.disarm_hits.store(true, Ordering::SeqCst);
    busy.store(3_000 * MS, Ordering::SeqCst);
    core.busy_began(3_000 * MS, 3_000 * MS, &stopping, Some(&backend), None);
    assert!(core.is_armed());
    stopping.store(true, Ordering::SeqCst);
    core.stop_watching(Some(&backend), None);
    assert!(!core.is_armed());
    assert_eq!(backend.wakes.load(Ordering::SeqCst), 1);

    let arms_before = backend.arms.load(Ordering::SeqCst);
    core.busy_began(3_100 * MS, 3_100 * MS, &stopping, Some(&backend), None);
    assert_eq!(backend.arms.load(Ordering::SeqCst), arms_before);
    assert!(!core.is_armed());
    assert_eq!(
        core.arm_wait(MARK_NS, 0, &busy, &stopping, &backend),
        Armed::Failed
    );
}
