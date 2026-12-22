use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::Thread;

use super::cause::WaitKind;
use super::load::{Load, Reading};
use super::{
    Captured, Frame, Image, Images, MAX_FRAMES, NO_FRAME, Stack, app_active, images, platform,
};
use crate::record::{BUSY_SINCE_NS, HANG_EVENT_FLOOR_US, now_ns};

const MAX_SAMPLES: usize = 3;

impl Images {
    pub fn resolve(&self, address: u64) -> Frame {
        [Image::Ardia, Image::Chromium, Image::System]
            .into_iter()
            .find_map(|image| {
                let range = self.range(image)?;
                (address >= range.low && address < range.high).then(|| Frame {
                    image,
                    offset: address - range.low,
                })
            })
            .unwrap_or(NO_FRAME)
    }
}

#[derive(Clone, Copy)]
pub(super) struct RawStack {
    pub(super) at_ns: u64,
    pub(super) len: usize,
    pub(super) addresses: [u64; MAX_FRAMES],
    pub(super) wait: Option<WaitKind>,
}

impl RawStack {
    pub(super) const EMPTY: RawStack = RawStack {
        at_ns: 0,
        len: 0,
        addresses: [0; MAX_FRAMES],
        wait: None,
    };

    fn resolved(&self, images: &Images) -> Stack {
        let mut stack = Stack::EMPTY;
        for address in &self.addresses[..self.len] {
            stack.frames[usize::from(stack.len)] = images.resolve(*address);
            stack.len += 1;
        }
        stack
    }

    fn leaf(&self) -> Leaf {
        (self.addresses[0], self.wait)
    }
}

const MAX_LEAVES: usize = 12;

type Leaf = (u64, Option<WaitKind>);

#[derive(Clone, Copy)]
struct Leaves {
    seen: [(u64, Leaf); MAX_LEAVES],
    len: usize,
}

impl Leaves {
    const EMPTY: Leaves = Leaves {
        seen: [(0, (0, None)); MAX_LEAVES],
        len: 0,
    };

    fn push(&mut self, at_ns: u64, leaf: Leaf) {
        if let Some(slot) = self.seen.get_mut(self.len) {
            *slot = (at_ns, leaf);
            self.len += 1;
        }
    }

    fn like(&self, leaf: Leaf, from_ns: u64) -> u8 {
        let same = self.seen[..self.len]
            .iter()
            .filter(|(at_ns, seen)| *at_ns >= from_ns && *seen == leaf);
        u8::try_from(same.count()).unwrap_or(u8::MAX)
    }
}

struct Pending {
    since_ns: u64,
    active: Option<bool>,
    taken: u8,
    stacks: [RawStack; MAX_SAMPLES],
    late: RawStack,
    late_taken: u8,
    progress: Progress,
    mark: Mark,
    leaves: Leaves,
}

#[derive(Clone, Copy)]
struct Mark {
    at_ns: u64,
    reading: Reading,
}

impl Mark {
    const EMPTY: Mark = Mark {
        at_ns: 0,
        reading: Reading {
            main_cpu_ns: None,
            machine: None,
            page_ins: None,
        },
    };

    fn load(&self, now_ns: u64, now: &Reading) -> Load {
        if self.at_ns == 0 {
            return Load::default();
        }
        Load::between(&self.reading, now, now_ns.saturating_sub(self.at_ns))
    }
}

impl Pending {
    const EMPTY: Pending = Pending {
        since_ns: 0,
        active: None,
        taken: 0,
        stacks: [RawStack::EMPTY; MAX_SAMPLES],
        late: RawStack::EMPTY,
        late_taken: 0,
        progress: Progress::EMPTY,
        mark: Mark::EMPTY,
        leaves: Leaves::EMPTY,
    };
}

static PENDING: Mutex<Pending> = Mutex::new(Pending::EMPTY);
static SAMPLING: AtomicBool = AtomicBool::new(false);

fn pending() -> MutexGuard<'static, Pending> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn take(at_ns: u64) -> Captured {
    take_reading(at_ns, now_ns(), &platform::reading())
}

fn take_reading(at_ns: u64, ended_ns: u64, reading: &Reading) -> Captured {
    let sampling = SAMPLING.load(Ordering::Acquire);
    let busy = BUSY_SINCE_NS.load(Ordering::SeqCst);
    let images = images();
    let mut pending = pending();
    let ours = pending.since_ns != 0 && (pending.since_ns == at_ns || pending.since_ns == busy);
    let kept = usize::from(pending.taken);
    let mut matched = pending.stacks[..kept]
        .iter()
        .filter(|stack| ours && stack.at_ns >= at_ns)
        .copied();
    let first = matched.next();
    let (mut latest, mut samples) = (None, u8::from(first.is_some()));
    for stack in matched {
        latest = Some(stack);
        samples = samples.saturating_add(1);
    }
    if ours && pending.late_taken > 0 && pending.late.at_ns >= at_ns {
        latest = Some(pending.late);
        samples = samples.saturating_add(pending.late_taken);
    }
    let (first, latest) = match first {
        Some(first) => (Some(first), latest),
        None => (latest, None),
    };
    let decisive = latest.or(first);
    let leaf_samples = decisive.map(|decisive| pending.leaves.like(decisive.leaf(), at_ns));
    let load = if ours {
        pending.mark.load(ended_ns, reading)
    } else {
        Load::default()
    };
    let at_mark = ours.then_some(pending.active).flatten();
    let active = at_mark.or_else(app_active);
    if pending.since_ns == at_ns {
        *pending = Pending::EMPTY;
    }
    Captured {
        app_active: active,
        samples: sampling.then_some(samples),
        stack: first.map_or(Stack::EMPTY, |raw| raw.resolved(&images)),
        late_stack: latest.map_or(Stack::EMPTY, |raw| raw.resolved(&images)),
        wait: decisive.and_then(|raw| raw.wait),
        leaf_samples,
        load,
    }
}

fn late_due(since_ns: u64, last_ns: u64) -> u64 {
    last_ns.saturating_add(last_ns.saturating_sub(since_ns).max(GAP_NS))
}

const TIMER_SLACK_NS: u64 = 100_000_000;
pub(super) const MARK_NS: u64 = HANG_EVENT_FLOOR_US * 1_000 - TIMER_SLACK_NS;
const GAP_NS: u64 = 100_000_000;
const NOTE_HANG_NS: u64 = 2_000_000_000;
const LIVE_HANG_NS: u64 = 10_000_000_000;
const FALLBACK_REST_NS: u64 = GAP_NS;

fn fallback_rest(delay_ns: u64) -> std::time::Duration {
    std::time::Duration::from_nanos(delay_ns.min(FALLBACK_REST_NS))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Taken {
    Stack,
    Missed,
    Declined,
}

pub(super) trait Sampler {
    fn take(&mut self, out: &mut RawStack) -> Taken;

    fn reading(&self) -> Reading {
        platform::reading()
    }
}

pub(super) struct Unsampled;

impl Sampler for Unsampled {
    fn take(&mut self, _: &mut RawStack) -> Taken {
        Taken::Missed
    }
}

struct Progress {
    attempts: u8,
    last_ns: u64,
    noted: bool,
    live_settled: bool,
}

impl Progress {
    const EMPTY: Self = Self {
        attempts: 0,
        last_ns: 0,
        noted: false,
        live_settled: false,
    };
}

impl Pending {
    fn at_mark(since_ns: u64) -> Self {
        Pending {
            since_ns,
            active: app_active(),
            ..Self::EMPTY
        }
    }
}

const STATE_IDLE: u8 = 0;
const STATE_ARMED: u8 = 1;
const STATE_AWAKE: u8 = 2;

pub(super) trait WatchBackend: Send + Sync {
    fn arm_timer(&self, delay_ns: u64) -> bool;
    fn disarm_timer(&self) -> bool;
    fn wake(&self);
}

pub(super) struct WatchCore {
    state: AtomicU8,
}

impl WatchCore {
    pub(super) const fn new() -> Self {
        Self {
            state: AtomicU8::new(STATE_IDLE),
        }
    }

    #[cfg(test)]
    fn reset(&self) {
        self.state.store(STATE_IDLE, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(super) fn is_armed(&self) -> bool {
        self.state.load(Ordering::SeqCst) != STATE_IDLE
    }

    fn mark_awake(&self) {
        self.state.store(STATE_AWAKE, Ordering::SeqCst);
    }

    pub(super) fn busy_began(
        &self,
        start_ns: u64,
        now_ns: u64,
        stopping: &AtomicBool,
        backend: Option<&dyn WatchBackend>,
        fallback: Option<&Thread>,
    ) {
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        fence(Ordering::SeqCst);
        if self.state.load(Ordering::SeqCst) != STATE_IDLE {
            return;
        }
        let remaining_ns = MARK_NS.saturating_sub(now_ns.saturating_sub(start_ns));
        let next_state = if remaining_ns == 0 {
            STATE_AWAKE
        } else {
            STATE_ARMED
        };
        if self
            .state
            .compare_exchange(STATE_IDLE, next_state, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        if let Some(backend) = backend {
            if remaining_ns == 0 {
                backend.wake();
                return;
            }
            if !backend.arm_timer(remaining_ns) {
                let _ = self.state.compare_exchange(
                    STATE_ARMED,
                    STATE_AWAKE,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
                backend.wake();
                return;
            }
            if stopping.load(Ordering::SeqCst) && backend.disarm_timer() {
                let _ = self.state.compare_exchange(
                    STATE_ARMED,
                    STATE_IDLE,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
            }
        } else if let Some(watchdog) = fallback {
            watchdog.unpark();
        }
    }

    pub(super) fn busy_ended(&self, backend: Option<&dyn WatchBackend>) {
        fence(Ordering::SeqCst);
        let Some(backend) = backend else {
            return;
        };
        if self.state.load(Ordering::SeqCst) == STATE_ARMED && backend.disarm_timer() {
            let _ = self.state.compare_exchange(
                STATE_ARMED,
                STATE_IDLE,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        }
    }

    fn arm_wait(
        &self,
        delay_ns: u64,
        stretch: u64,
        busy_since: &AtomicU64,
        stopping: &AtomicBool,
        backend: &dyn WatchBackend,
    ) -> Armed {
        if stopping.load(Ordering::SeqCst) {
            return Armed::Failed;
        }
        if !backend.arm_timer(delay_ns) {
            return Armed::Failed;
        }
        self.state.store(STATE_ARMED, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        if busy_since.load(Ordering::SeqCst) != stretch {
            backend.disarm_timer();
            self.state.store(STATE_AWAKE, Ordering::SeqCst);
            return Armed::Stale;
        }
        if stopping.load(Ordering::SeqCst) && backend.disarm_timer() {
            let _ = self.state.compare_exchange(
                STATE_ARMED,
                STATE_IDLE,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            return Armed::Failed;
        }
        Armed::Waiting
    }

    fn disarm(&self, done: u64, busy_since: &AtomicU64) -> bool {
        self.state.store(STATE_IDLE, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        let since = busy_since.load(Ordering::SeqCst);
        if since != 0 && since != done {
            self.state
                .compare_exchange(STATE_IDLE, STATE_AWAKE, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        } else {
            false
        }
    }

    fn stop_watching(&self, backend: Option<&dyn WatchBackend>, fallback: Option<&Thread>) {
        if let Some(backend) = backend {
            if backend.disarm_timer() {
                let _ = self.state.compare_exchange(
                    STATE_ARMED,
                    STATE_IDLE,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
            }
            backend.wake();
        }
        if let Some(watchdog) = fallback {
            watchdog.unpark();
        }
    }
}

static CORE: WatchCore = WatchCore::new();
static WATCHDOG: OnceLock<Thread> = OnceLock::new();
static BACKEND: OnceLock<Arc<dyn WatchBackend>> = OnceLock::new();

fn active_backend() -> Option<&'static dyn WatchBackend> {
    SAMPLING
        .load(Ordering::Acquire)
        .then(|| BACKEND.get().map(Arc::as_ref))
        .flatten()
}

#[inline]
pub(crate) fn busy_began(start_ns: u64, now_ns: u64) {
    CORE.busy_began(
        start_ns,
        now_ns,
        &crate::STOPPING,
        active_backend(),
        WATCHDOG.get(),
    );
}

#[inline]
pub(crate) fn busy_ended() {
    CORE.busy_ended(active_backend());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Armed {
    Waiting,
    Stale,
    Failed,
}

static TURNED_FOR_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn stop_watching() {
    CORE.stop_watching(active_backend(), WATCHDOG.get());
}

fn disarm(done: u64) -> bool {
    CORE.disarm(done, &BUSY_SINCE_NS)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    Until(u64),
    Idle(u64),
}

fn turn(now_ns: u64, sampler: &mut impl Sampler) -> Wait {
    let since = BUSY_SINCE_NS.load(Ordering::SeqCst);
    TURNED_FOR_NS.store(since, Ordering::SeqCst);
    if since == 0 {
        return Wait::Idle(0);
    }
    let mark = since.saturating_add(MARK_NS);
    if now_ns < mark {
        return Wait::Until(mark);
    }
    let (due, late) = {
        let mut pending = pending();
        if pending.since_ns != since {
            *pending = Pending::at_mark(since);
        }
        if usize::from(pending.progress.attempts) >= MAX_SAMPLES {
            if pending.progress.live_settled {
                return Wait::Idle(since);
            }
            let live_at = since.saturating_add(LIVE_HANG_NS);
            if now_ns >= live_at {
                pending.progress.live_settled = true;
                drop(pending);
                report_still_busy(since, now_ns, sampler);
                return Wait::Idle(since);
            }
            let late_at = late_due(since, pending.progress.last_ns);
            if now_ns < late_at {
                return Wait::Until(late_at.min(live_at));
            }
            (late_at, true)
        } else if pending.progress.attempts == 0 {
            (mark, false)
        } else {
            (pending.progress.last_ns.saturating_add(GAP_NS), false)
        }
    };
    if now_ns < due {
        return Wait::Until(due);
    }
    let first = pending().mark.at_ns == 0;
    let mark = first.then(|| Mark {
        at_ns: now_ns,
        reading: sampler.reading(),
    });
    let mut stack = RawStack::EMPTY;
    let taken = sampler.take(&mut stack);
    let mut pending = pending();
    if pending.since_ns != since || BUSY_SINCE_NS.load(Ordering::SeqCst) != since {
        return Wait::Until(now_ns);
    }
    stack.at_ns = now_ns;
    if let Some(mark) = mark {
        pending.mark = mark;
    }
    if taken == Taken::Stack {
        pending.leaves.push(now_ns, stack.leaf());
    }
    match (taken, late) {
        (Taken::Declined, _) => {
            pending.progress.attempts = MAX_SAMPLES as u8;
            pending.progress.live_settled = true;
        }
        (Taken::Missed, true) => {}
        (Taken::Stack, true) => {
            pending.late = stack;
            pending.late_taken = pending.late_taken.saturating_add(1);
        }
        (Taken::Missed, false) => pending.progress.attempts += 1,
        (Taken::Stack, false) => {
            pending.progress.attempts += 1;
            let slot = usize::from(pending.taken);
            if let Some(kept) = pending.stacks.get_mut(slot) {
                *kept = stack;
                pending.taken += 1;
            }
        }
    }
    pending.progress.last_ns = now_ns;
    let notes = !pending.progress.noted
        && !pending.progress.live_settled
        && now_ns >= since.saturating_add(NOTE_HANG_NS);
    pending.progress.noted |= notes;
    let next = if pending.progress.live_settled {
        Wait::Idle(since)
    } else if usize::from(pending.progress.attempts) >= MAX_SAMPLES {
        Wait::Until(late_due(since, now_ns).min(since.saturating_add(LIVE_HANG_NS)))
    } else {
        Wait::Until(now_ns.saturating_add(GAP_NS))
    };
    drop(pending);
    if notes && let Some(captured) = captured_so_far(since, now_ns, None, &sampler.reading()) {
        crate::record::main_stuck(since, now_ns, captured);
    }
    next
}

fn report_still_busy(since: u64, now_ns: u64, sampler: &mut impl Sampler) {
    let mut fresh = RawStack::EMPTY;
    let taken = sampler.take(&mut fresh);
    if taken == Taken::Declined || BUSY_SINCE_NS.load(Ordering::SeqCst) != since {
        return;
    }
    let fresh = (taken == Taken::Stack).then_some(fresh);
    if let Some(captured) = captured_so_far(since, now_ns, fresh, &sampler.reading()) {
        crate::record::main_still_busy(since, now_ns, captured);
    }
}

fn captured_so_far(
    since: u64,
    now_ns: u64,
    fresh: Option<RawStack>,
    reading: &Reading,
) -> Option<Captured> {
    let images = images();
    let pending = pending();
    if pending.since_ns != since {
        return None;
    }
    let kept = &pending.stacks[..usize::from(pending.taken)];
    let latest = fresh
        .or_else(|| (pending.late_taken > 0).then_some(pending.late))
        .or_else(|| kept.last().copied());
    let extra = u8::from(fresh.is_some());
    let samples = pending
        .taken
        .saturating_add(pending.late_taken)
        .saturating_add(extra);
    Some(Captured {
        app_active: pending.active.or_else(app_active),
        samples: SAMPLING.load(Ordering::Acquire).then_some(samples),
        stack: latest.map_or(Stack::EMPTY, |raw| raw.resolved(&images)),
        late_stack: Stack::EMPTY,
        wait: latest.and_then(|raw| raw.wait),
        leaf_samples: latest.map(|latest| {
            pending
                .leaves
                .like(latest.leaf(), since)
                .saturating_add(extra)
        }),
        load: pending.mark.load(now_ns, reading),
    })
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    use super::{ACTIVE_UNKNOWN, APP_ACTIVE};

    *pending() = Pending::EMPTY;
    APP_ACTIVE.store(ACTIVE_UNKNOWN, Ordering::Relaxed);
    SAMPLING.store(false, Ordering::Release);
    CORE.reset();
    *super::IMAGES.lock().unwrap_or_else(PoisonError::into_inner) = Images::NONE;
}
