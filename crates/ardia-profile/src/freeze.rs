use std::fmt::Write as _;
#[cfg(target_os = "macos")]
use std::sync::Arc;
#[cfg(any(target_os = "macos", test))]
use std::sync::OnceLock;
#[cfg(any(target_os = "macos", test))]
use std::sync::atomic::AtomicU64;
#[cfg(any(target_os = "macos", test))]
use std::sync::atomic::fence;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
#[cfg(any(target_os = "macos", test))]
use std::thread::Thread;

use serde_json::{Map, Value, json};

use crate::record::BUSY_SINCE_NS;
#[cfg(any(target_os = "macos", test))]
use crate::record::HANG_EVENT_FLOOR_US;

pub const MAX_FRAMES: usize = 24;
pub const MAX_SAMPLES: usize = 3;
pub const RAW_FIELDS: [&str; 3] = ["freeze_frames", "freeze_images", "freeze_system_cache"];

#[cfg(any(target_os = "macos", test))]
const MARK_NS: u64 = HANG_EVENT_FLOOR_US * 1_000;
#[cfg(any(target_os = "macos", test))]
const GAP_NS: u64 = 100_000_000;
#[cfg(any(target_os = "macos", test))]
pub(crate) const LIVE_HANG_NS: u64 = 10_000_000_000;
#[cfg(any(target_os = "macos", test))]
const FALLBACK_REST_NS: u64 = GAP_NS;

#[cfg(any(target_os = "macos", test))]
pub(crate) fn fallback_rest(delay_ns: u64) -> std::time::Duration {
    std::time::Duration::from_nanos(delay_ns.min(FALLBACK_REST_NS))
}
const SIGNATURE_FRAMES: usize = 3;
const ACTIVE_UNKNOWN: u8 = 0;
const ACTIVE_NO: u8 = 1;
const ACTIVE_YES: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    Ardia,
    Chromium,
    System,
    Other,
}

impl Image {
    pub const fn name(self) -> &'static str {
        match self {
            Image::Ardia => "Ardia",
            Image::Chromium => "Chromium Framework",
            Image::System => "system",
            Image::Other => "other",
        }
    }

    const fn is_own(self) -> bool {
        matches!(self, Image::Ardia | Image::Chromium)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub image: Image,
    pub offset: u64,
}

const NO_FRAME: Frame = Frame {
    image: Image::Other,
    offset: 0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stack {
    len: u8,
    frames: [Frame; MAX_FRAMES],
}

impl Stack {
    pub const EMPTY: Stack = Stack {
        len: 0,
        frames: [NO_FRAME; MAX_FRAMES],
    };

    #[cfg(test)]
    pub(crate) fn from_frames(frames: &[Frame]) -> Self {
        let mut stack = Self::EMPTY;
        for frame in frames.iter().take(MAX_FRAMES) {
            stack.frames[usize::from(stack.len)] = *frame;
            stack.len += 1;
        }
        stack
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames[..usize::from(self.len)]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for Stack {
    fn default() -> Self {
        Self::EMPTY
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub low: u64,
    pub high: u64,
    pub uuid: [u8; 16],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Images {
    pub ardia: Option<Range>,
    pub chromium: Option<Range>,
    pub system: Option<Range>,
}

impl Images {
    const NONE: Images = Images {
        ardia: None,
        chromium: None,
        system: None,
    };

    fn range(&self, image: Image) -> Option<Range> {
        match image {
            Image::Ardia => self.ardia,
            Image::Chromium => self.chromium,
            Image::System => self.system,
            Image::Other => None,
        }
    }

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

static IMAGES: Mutex<Images> = Mutex::new(Images::NONE);

#[cfg(any(target_os = "macos", test))]
pub(crate) fn set_images(images: Images) {
    *IMAGES.lock().unwrap_or_else(PoisonError::into_inner) = images;
}

fn images() -> Images {
    *IMAGES.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy)]
pub(crate) struct RawStack {
    at_ns: u64,
    len: usize,
    addresses: [u64; MAX_FRAMES],
}

impl RawStack {
    pub(crate) const EMPTY: RawStack = RawStack {
        at_ns: 0,
        len: 0,
        addresses: [0; MAX_FRAMES],
    };

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn push(&mut self, address: u64) -> bool {
        match self.addresses.get_mut(self.len) {
            Some(slot) => {
                *slot = address;
                self.len += 1;
                true
            }
            None => false,
        }
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    fn resolved(&self, images: &Images) -> Stack {
        let mut stack = Stack::EMPTY;
        for address in &self.addresses[..self.len] {
            stack.frames[usize::from(stack.len)] = images.resolve(*address);
            stack.len += 1;
        }
        stack
    }
}

#[cfg(any(target_os = "macos", test))]
const ADDRESS_MASK: u64 = 0x0000_7fff_ffff_ffff;
#[cfg(any(target_os = "macos", test))]
const FRAME_ALIGN: usize = 16;

#[cfg(any(target_os = "macos", test))]
pub(crate) struct Registers {
    pub pc: u64,
    pub lr: u64,
    pub fp: usize,
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn walk(
    registers: &Registers,
    stack: std::ops::Range<usize>,
    read: impl Fn(usize) -> Option<[u64; 2]>,
    out: &mut RawStack,
) {
    let pc = registers.pc & ADDRESS_MASK;
    let lr = registers.lr & ADDRESS_MASK;
    for address in [pc, lr] {
        if address != 0 {
            out.push(address);
        }
    }
    let last = stack.end.saturating_sub(FRAME_ALIGN);
    let mut frame = registers.fp;
    while out.len() < MAX_FRAMES {
        if !frame.is_multiple_of(FRAME_ALIGN) || frame < stack.start || frame > last {
            break;
        }
        let Some([next, returns_to]) = read(frame) else {
            break;
        };
        let returns_to = returns_to & ADDRESS_MASK;
        if returns_to == 0 {
            break;
        }
        if !(lr != 0 && out.len() == 2 && returns_to == lr) {
            out.push(returns_to);
        }
        let next = next as usize;
        if next <= frame {
            break;
        }
        frame = next;
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Taken {
    Stack,
    Missed,
    Declined,
}

#[cfg(any(target_os = "macos", test))]
pub(crate) trait Sampler {
    fn take(&mut self, out: &mut RawStack) -> Taken;
}

struct Pending {
    since_ns: u64,
    active: Option<bool>,
    #[cfg(any(target_os = "macos", test))]
    attempts: u8,
    taken: u8,
    #[cfg(any(target_os = "macos", test))]
    last_ns: u64,
    #[cfg(any(target_os = "macos", test))]
    live_settled: bool,
    stacks: [RawStack; MAX_SAMPLES],
}

impl Pending {
    const EMPTY: Pending = Pending {
        since_ns: 0,
        active: None,
        #[cfg(any(target_os = "macos", test))]
        attempts: 0,
        taken: 0,
        #[cfg(any(target_os = "macos", test))]
        last_ns: 0,
        #[cfg(any(target_os = "macos", test))]
        live_settled: false,
        stacks: [RawStack::EMPTY; MAX_SAMPLES],
    };

    #[cfg(any(target_os = "macos", test))]
    fn at_mark(since_ns: u64) -> Self {
        Pending {
            since_ns,
            active: app_active(),
            ..Self::EMPTY
        }
    }
}

static PENDING: Mutex<Pending> = Mutex::new(Pending::EMPTY);
static APP_ACTIVE: AtomicU8 = AtomicU8::new(ACTIVE_UNKNOWN);
static SAMPLING: AtomicBool = AtomicBool::new(false);
#[cfg(any(target_os = "macos", test))]
const STATE_IDLE: u8 = 0;
#[cfg(any(target_os = "macos", test))]
const STATE_ARMED: u8 = 1;
#[cfg(any(target_os = "macos", test))]
const STATE_AWAKE: u8 = 2;

#[cfg(any(target_os = "macos", test))]
pub(crate) trait WatchBackend: Sync {
    fn arm_timer(&self, delay_ns: u64) -> bool;
    fn disarm_timer(&self) -> bool;
    fn wake(&self);
}

#[cfg(any(target_os = "macos", test))]
pub(crate) struct WatchCore {
    state: AtomicU8,
}

#[cfg(any(target_os = "macos", test))]
impl WatchCore {
    pub(crate) const fn new() -> Self {
        Self {
            state: AtomicU8::new(STATE_IDLE),
        }
    }

    #[cfg(test)]
    fn reset(&self) {
        self.state.store(STATE_IDLE, Ordering::SeqCst);
    }

    #[cfg(test)]
    fn is_armed(&self) -> bool {
        self.state.load(Ordering::SeqCst) != STATE_IDLE
    }

    #[cfg(any(target_os = "macos", test))]
    fn mark_awake(&self) {
        self.state.store(STATE_AWAKE, Ordering::SeqCst);
    }

    fn busy_began(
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

    fn busy_ended(&self, backend: Option<&dyn WatchBackend>) {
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

    #[cfg(any(target_os = "macos", test))]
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

#[cfg(target_os = "macos")]
const TIMER_IDENT: libc::uintptr_t = 1;
#[cfg(target_os = "macos")]
const WAKE_IDENT: libc::uintptr_t = 2;

#[cfg(target_os = "macos")]
pub(crate) struct WatchKq {
    fd: libc::c_int,
}

#[cfg(target_os = "macos")]
impl WatchKq {
    pub(crate) fn new() -> Option<Self> {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return None;
        }
        unsafe {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        let user_event = libc::kevent {
            ident: WAKE_IDENT,
            filter: libc::EVFILT_USER,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        if !Self::apply(fd, &user_event) {
            unsafe {
                libc::close(fd);
            }
            return None;
        }
        Some(Self { fd })
    }

    fn apply(fd: libc::c_int, change: &libc::kevent) -> bool {
        loop {
            let rc =
                unsafe { libc::kevent(fd, change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
            if rc == 0 {
                return true;
            }
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                return false;
            }
        }
    }

    pub(crate) fn wait(&self) -> Option<bool> {
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        loop {
            let rc = unsafe {
                libc::kevent(
                    self.fd,
                    std::ptr::null(),
                    0,
                    &mut event,
                    1,
                    std::ptr::null(),
                )
            };
            if rc > 0 {
                return Some(event.filter == libc::EVFILT_TIMER);
            }
            if rc < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
    }
}

#[cfg(target_os = "macos")]
fn freeze_timer(delay_ns: u64) -> libc::kevent {
    libc::kevent {
        ident: TIMER_IDENT,
        filter: libc::EVFILT_TIMER,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_NSECONDS,
        data: delay_ns.max(1).min(libc::intptr_t::MAX as u64) as libc::intptr_t,
        udata: std::ptr::null_mut(),
    }
}

#[cfg(target_os = "macos")]
impl WatchBackend for WatchKq {
    fn arm_timer(&self, delay_ns: u64) -> bool {
        Self::apply(self.fd, &freeze_timer(delay_ns))
    }

    fn disarm_timer(&self) -> bool {
        let change = libc::kevent {
            ident: TIMER_IDENT,
            filter: libc::EVFILT_TIMER,
            flags: libc::EV_DELETE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        Self::apply(self.fd, &change)
    }

    fn wake(&self) {
        let change = libc::kevent {
            ident: WAKE_IDENT,
            filter: libc::EVFILT_USER,
            flags: 0,
            fflags: libc::NOTE_TRIGGER,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let _ = Self::apply(self.fd, &change);
    }
}

#[cfg(target_os = "macos")]
impl Drop for WatchKq {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
        }
    }
}

#[cfg(any(target_os = "macos", test))]
static CORE: WatchCore = WatchCore::new();
#[cfg(any(target_os = "macos", test))]
static WATCHDOG: OnceLock<Thread> = OnceLock::new();
#[cfg(target_os = "macos")]
static KQ: OnceLock<Arc<WatchKq>> = OnceLock::new();

fn pending() -> MutexGuard<'static, Pending> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_app_active(active: bool) {
    APP_ACTIVE.store(
        if active { ACTIVE_YES } else { ACTIVE_NO },
        Ordering::Relaxed,
    );
}

fn app_active() -> Option<bool> {
    match APP_ACTIVE.load(Ordering::Relaxed) {
        ACTIVE_YES => Some(true),
        ACTIVE_NO => Some(false),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn attach_watchdog(watchdog: Thread, kq: Option<Arc<WatchKq>>) {
    let _ = WATCHDOG.set(watchdog);
    if let Some(kq) = kq {
        let _ = KQ.set(kq);
    }
    CORE.mark_awake();
    SAMPLING.store(true, Ordering::Release);
    if let Some(backend) = active_backend() {
        backend.wake();
    } else if let Some(thread) = WATCHDOG.get() {
        thread.unpark();
    }
}

#[cfg(target_os = "macos")]
fn active_backend() -> Option<&'static dyn WatchBackend> {
    SAMPLING
        .load(Ordering::Acquire)
        .then(|| KQ.get().map(|kq| kq.as_ref() as &dyn WatchBackend))
        .flatten()
}

#[cfg(all(test, not(target_os = "macos")))]
fn active_backend() -> Option<&'static dyn WatchBackend> {
    None
}

#[cfg(any(target_os = "macos", test))]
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

#[cfg(any(target_os = "macos", test))]
#[inline]
pub(crate) fn busy_ended() {
    CORE.busy_ended(active_backend());
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Armed {
    Waiting,
    Stale,
    Failed,
}

#[cfg(any(target_os = "macos", test))]
static TURNED_FOR_NS: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "macos")]
pub(crate) fn arm_wait(delay_ns: u64, kq: &WatchKq) -> Armed {
    CORE.arm_wait(
        delay_ns,
        TURNED_FOR_NS.load(Ordering::SeqCst),
        &BUSY_SINCE_NS,
        &crate::STOPPING,
        kq,
    )
}

#[cfg(target_os = "macos")]
pub(crate) fn on_woken() {
    CORE.mark_awake();
}

pub(crate) fn stop_watching() {
    #[cfg(any(target_os = "macos", test))]
    CORE.stop_watching(active_backend(), WATCHDOG.get());
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn disarm(done: u64) -> bool {
    CORE.disarm(done, &BUSY_SINCE_NS)
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    Until(u64),
    Idle(u64),
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn turn(now_ns: u64, sampler: &mut impl Sampler) -> Wait {
    let since = BUSY_SINCE_NS.load(Ordering::SeqCst);
    TURNED_FOR_NS.store(since, Ordering::SeqCst);
    if since == 0 {
        return Wait::Idle(0);
    }
    let mark = since.saturating_add(MARK_NS);
    if now_ns < mark {
        return Wait::Until(mark);
    }
    let due = {
        let mut pending = pending();
        if pending.since_ns != since {
            *pending = Pending::at_mark(since);
        }
        if usize::from(pending.attempts) >= MAX_SAMPLES {
            if pending.live_settled {
                return Wait::Idle(since);
            }
            let live_at = since.saturating_add(LIVE_HANG_NS);
            if now_ns < live_at {
                return Wait::Until(live_at);
            }
            pending.live_settled = true;
            drop(pending);
            report_still_busy(since, now_ns, sampler);
            return Wait::Idle(since);
        }
        if pending.attempts == 0 {
            mark
        } else {
            pending.last_ns.saturating_add(GAP_NS)
        }
    };
    if now_ns < due {
        return Wait::Until(due);
    }
    let mut stack = RawStack::EMPTY;
    let taken = sampler.take(&mut stack);
    let mut pending = pending();
    if pending.since_ns != since || BUSY_SINCE_NS.load(Ordering::SeqCst) != since {
        return Wait::Until(now_ns);
    }
    match taken {
        Taken::Declined => {
            pending.attempts = MAX_SAMPLES as u8;
            pending.live_settled = true;
        }
        Taken::Missed => pending.attempts += 1,
        Taken::Stack => {
            pending.attempts += 1;
            stack.at_ns = now_ns;
            let slot = usize::from(pending.taken);
            if let Some(kept) = pending.stacks.get_mut(slot) {
                *kept = stack;
                pending.taken += 1;
            }
        }
    }
    pending.last_ns = now_ns;
    if pending.live_settled {
        Wait::Idle(since)
    } else if usize::from(pending.attempts) >= MAX_SAMPLES {
        Wait::Until(since.saturating_add(LIVE_HANG_NS))
    } else {
        Wait::Until(now_ns.saturating_add(GAP_NS))
    }
}
#[cfg(any(target_os = "macos", test))]
fn report_still_busy(since: u64, now_ns: u64, sampler: &mut impl Sampler) {
    let mut fresh = RawStack::EMPTY;
    let taken = sampler.take(&mut fresh);
    if taken == Taken::Declined || BUSY_SINCE_NS.load(Ordering::SeqCst) != since {
        return;
    }
    let images = images();
    let captured = {
        let pending = pending();
        if pending.since_ns != since {
            return;
        }
        let kept = &pending.stacks[..usize::from(pending.taken)];
        let latest = if taken == Taken::Stack {
            Some(fresh)
        } else {
            kept.last().copied()
        };
        let samples = pending
            .taken
            .saturating_add(u8::from(taken == Taken::Stack));
        Captured {
            app_active: pending.active.or_else(app_active),
            samples: SAMPLING.load(Ordering::Acquire).then_some(samples),
            stack: latest.map_or(Stack::EMPTY, |raw| raw.resolved(&images)),
        }
    };
    crate::record::main_still_busy(since, now_ns, captured);
}

pub(crate) struct Captured {
    pub app_active: Option<bool>,
    pub samples: Option<u8>,
    pub stack: Stack,
}

pub(crate) fn take(at_ns: u64) -> Captured {
    let sampling = SAMPLING.load(Ordering::Acquire);
    let busy = BUSY_SINCE_NS.load(Ordering::SeqCst);
    let images = images();
    let mut pending = pending();
    let ours = pending.since_ns != 0 && (pending.since_ns == at_ns || pending.since_ns == busy);
    let kept = usize::from(pending.taken);
    let mut matched = pending.stacks[..kept]
        .iter()
        .filter(|stack| ours && stack.at_ns >= at_ns);
    let first = matched.next().copied();
    let samples = u8::from(first.is_some()) + u8::try_from(matched.count()).unwrap_or(u8::MAX);
    let at_mark = ours.then_some(pending.active).flatten();
    let active = at_mark.or_else(app_active);
    if pending.since_ns == at_ns {
        *pending = Pending::EMPTY;
    }
    Captured {
        app_active: active,
        samples: sampling.then_some(samples),
        stack: first.map_or(Stack::EMPTY, |raw| raw.resolved(&images)),
    }
}

fn fnv1a(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

fn uuid_text(bytes: &[u8; 16]) -> String {
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn build_of(images: &Images, image: Image) -> String {
    images
        .range(image)
        .map(|range| uuid_text(&range.uuid))
        .unwrap_or_default()
}

pub fn signature(thread: &str, stack: &Stack, images: &Images) -> String {
    let own: Vec<String> = stack
        .frames()
        .iter()
        .filter(|frame| frame.image.is_own())
        .take(SIGNATURE_FRAMES)
        .map(|frame| {
            format!(
                "{}@{}+{:x}",
                frame.image.name(),
                build_of(images, frame.image),
                frame.offset
            )
        })
        .collect();
    if own.is_empty() {
        format!("none_{thread}")
    } else {
        format!("sig_{:08x}", fnv1a(&format!("{thread}|{}", own.join("|"))))
    }
}

fn frames_json(stack: &Stack) -> Value {
    Value::Array(
        stack
            .frames()
            .iter()
            .rev()
            .map(|frame| {
                let name = frame.image.name();
                let offset = format!("0x{:x}", frame.offset);
                json!({
                    "platform": "custom",
                    "lang": "native",
                    "function": format!("{name} + {offset}"),
                    "module": name,
                    "filename": name,
                    "lineno": Value::Null,
                    "colno": Value::Null,
                    "resolved": false,
                    "in_app": frame.image.is_own(),
                    "image_offset": offset,
                })
            })
            .collect(),
    )
}

fn images_json(stack: &Stack, images: &Images) -> Value {
    Value::Array(
        [Image::Ardia, Image::Chromium]
            .into_iter()
            .filter(|image| stack.frames().iter().any(|frame| frame.image == *image))
            .filter_map(|image| {
                let range = images.range(image)?;
                Some(json!({"name": image.name(), "uuid": uuid_text(&range.uuid)}))
            })
            .collect(),
    )
}

pub(crate) fn describe(
    app_active: Option<bool>,
    samples: Option<u8>,
    stack: &Stack,
    fields: &mut Map<String, Value>,
) {
    if let Some(active) = app_active {
        fields.insert("app_active".into(), active.into());
    }
    let Some(samples) = samples else {
        return;
    };
    fields.insert("samples".into(), samples.into());
    if stack.is_empty() {
        return;
    }
    let images = images();
    fields.insert("signature".into(), signature("main", stack, &images).into());
    fields.insert("freeze_frames".into(), frames_json(stack));
    fields.insert("freeze_images".into(), images_json(stack, &images));
    let in_system = stack
        .frames()
        .iter()
        .any(|frame| frame.image == Image::System);
    fields.insert(
        "freeze_system_cache".into(),
        match images.system {
            Some(range) if in_system => uuid_text(&range.uuid).into(),
            _ => Value::Null,
        },
    );
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    *pending() = Pending::EMPTY;
    APP_ACTIVE.store(ACTIVE_UNKNOWN, Ordering::Relaxed);
    SAMPLING.store(false, Ordering::Release);
    CORE.reset();
    set_images(Images::NONE);
}

#[cfg(test)]
pub(crate) fn sampling_for_tests(on: bool) {
    SAMPLING.store(on, Ordering::Release);
}

#[cfg(test)]
pub(crate) fn armed_for_tests() -> bool {
    CORE.is_armed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{self, now_ns};
    use crate::tests::GLOBALS;

    const MS: u64 = 1_000_000;
    const ARDIA_UUID: [u8; 16] = [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
        0x00,
    ];
    const CACHE_UUID: [u8; 16] = [0xab; 16];

    struct Fake {
        replies: Vec<Taken>,
        addresses: Vec<u64>,
        calls: usize,
    }

    impl Fake {
        fn with(addresses: &[u64]) -> Self {
            Fake {
                replies: Vec::new(),
                addresses: addresses.to_vec(),
                calls: 0,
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
            }
            reply
        }
    }

    fn setup() -> MutexGuard<'static, ()> {
        let guard = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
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
        guard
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

    fn stack_of(records: &[(usize, [u64; 2])]) -> impl Fn(usize) -> Option<[u64; 2]> {
        let records = records.to_vec();
        move |at| {
            records
                .iter()
                .find(|(address, _)| *address == at)
                .map(|(_, record)| *record)
        }
    }

    fn walked(registers: &Registers, records: &[(usize, [u64; 2])]) -> Vec<u64> {
        let mut out = RawStack::EMPTY;
        walk(registers, 0x7000..0x8000, stack_of(records), &mut out);
        out.addresses[..out.len].to_vec()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn freeze_timer_allows_kernel_coalescing() {
        let timer = freeze_timer(400_000_000);
        let flags = timer.fflags;
        let delay = timer.data;
        assert_eq!(flags, libc::NOTE_NSECONDS);
        assert_eq!(delay, 400_000_000);
    }

    #[test]
    fn the_walk_reports_pc_and_lr_then_each_frames_return_address() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0xb2,
            fp: 0x7100,
        };
        let records = [
            (0x7100, [0x7200, 0xb2]),
            (0x7200, [0x7300, 0xc3]),
            (0x7300, [0x7400, 0xd4]),
            (0x7400, [0, 0]),
        ];
        assert_eq!(walked(&registers, &records), [0xa1, 0xb2, 0xc3, 0xd4]);
    }

    #[test]
    fn a_leaf_function_before_its_prologue_keeps_the_callers_frame() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0xb2,
            fp: 0x7100,
        };
        let records = [(0x7100, [0x7200, 0xc3]), (0x7200, [0, 0])];
        assert_eq!(walked(&registers, &records), [0xa1, 0xb2, 0xc3]);
    }

    #[test]
    fn without_a_link_register_every_frame_record_counts() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0,
            fp: 0x7100,
        };
        let records = [(0x7100, [0x7200, 0xb2]), (0x7200, [0x7300, 0xc3])];
        assert_eq!(walked(&registers, &records), [0xa1, 0xb2, 0xc3]);
    }

    #[test]
    fn the_walk_stops_at_a_bad_frame_pointer() {
        let live = |fp| Registers {
            pc: 0xa1,
            lr: 0,
            fp,
        };
        let record = [(0x7100, [0x7200, 0xb2]), (0x7200, [0x7300, 0xc3])];
        for fp in [0x7101, 0x6ff0, 0x7ff8, 0x8000, 0] {
            assert_eq!(walked(&live(fp), &record), [0xa1], "{fp:#x}");
        }
        let unreadable = [(0x7100, [0x7200, 0xb2])];
        assert_eq!(walked(&live(0x7100), &unreadable), [0xa1, 0xb2]);
    }

    #[test]
    fn a_frame_pointer_that_does_not_climb_ends_the_walk() {
        let registers = Registers {
            pc: 0xa1,
            lr: 0,
            fp: 0x7100,
        };
        let cycle = [(0x7100, [0x7100, 0xb2])];
        assert_eq!(walked(&registers, &cycle), [0xa1, 0xb2]);
        let down = [(0x7200, [0x7100, 0xb2]), (0x7100, [0x7200, 0xc3])];
        let registers = Registers {
            fp: 0x7200,
            ..registers
        };
        assert_eq!(walked(&registers, &down), [0xa1, 0xb2]);
    }

    #[test]
    fn the_walk_keeps_at_most_24_frames_and_strips_pointer_authentication() {
        let records: Vec<(usize, [u64; 2])> = (0..40)
            .map(|index| {
                let at = 0x7100 + index * 0x20;
                (
                    at,
                    [
                        (at + 0x20) as u64,
                        0xffff_8000_0000_0000 | (0x100 + index as u64),
                    ],
                )
            })
            .collect();
        let registers = Registers {
            pc: 0xdead_0000_0000_00a1,
            lr: 0,
            fp: 0x7100,
        };
        let mut out = RawStack::EMPTY;
        walk(&registers, 0x7000..0x9000, stack_of(&records), &mut out);
        assert_eq!(out.len(), MAX_FRAMES);
        assert_eq!(out.addresses[0], 0xa1);
        assert_eq!(out.addresses[1], 0x100);
        assert_eq!(out.addresses[MAX_FRAMES - 1], 0x100 + 22);
    }

    #[test]
    fn fnv1a_matches_the_published_vectors() {
        assert_eq!(fnv1a(""), 0x811c_9dc5);
        assert_eq!(fnv1a("a"), 0xe40c_292c);
        assert_eq!(fnv1a("foobar"), 0xbf9c_f968);
    }

    #[test]
    fn a_stretch_is_sampled_at_400_ms_then_every_100_ms_up_to_three_times() {
        let _guard = setup();
        sampling_for_tests(true);
        let since = began();
        let mark = since + 400 * MS;
        let mut fake = Fake::with(&[0x1100, 0x1200]);
        assert_eq!(turn(since + 399 * MS, &mut fake), Wait::Until(mark));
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
            Wait::Until(since + LIVE_HANG_NS)
        );
        assert_eq!(
            turn(mark + 300 * MS, &mut fake),
            Wait::Until(since + LIVE_HANG_NS)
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
    fn the_activity_at_the_400_ms_mark_wins_over_what_changed_after_it() {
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
        let frames = event["freeze_frames"].as_array().expect("frames");
        let modules: Vec<_> = frames
            .iter()
            .map(|frame| frame["module"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(
            modules,
            ["Ardia", "other", "system", "Chromium Framework", "Ardia"]
        );
        assert_eq!(frames[4]["image_offset"], "0x100");
        assert_eq!(frames[4]["in_app"], true);
        assert_eq!(frames[2]["in_app"], false);
        assert_eq!(frames[2]["image_offset"], "0x300");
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
        assert_eq!(hang.samples, Some(4));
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
    fn the_watchdog_waits_for_ten_seconds_after_its_samples() {
        let _guard = setup();
        sampling_for_tests(true);
        let since = began();
        let mut fake = Fake::with(&[0x1100]);
        sampled_three_times(since, &mut fake);
        assert_eq!(
            turn(since + 700 * MS, &mut fake),
            Wait::Until(since + LIVE_HANG_NS)
        );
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

    #[cfg(target_os = "macos")]
    #[test]
    fn paired_turns_leave_no_idle_timer_wakeup() {
        let core = WatchCore::new();
        let stopping = AtomicBool::new(false);
        let kq = WatchKq::new().expect("kqueue");
        for start in [1_000 * MS, 1_016 * MS] {
            core.busy_began(start, start, &stopping, Some(&kq), None);
            assert!(core.is_armed());
            core.busy_ended(Some(&kq));
        }

        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: (MARK_NS + 100 * MS) as _,
        };
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        let events = loop {
            let count =
                unsafe { libc::kevent(kq.fd, std::ptr::null(), 0, &mut event, 1, &timeout) };
            if count >= 0 {
                break count;
            }
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EINTR)
            );
        };
        assert_eq!(
            events, 0,
            "watchdog wakeups during idle after two short turns"
        );
        assert!(!core.is_armed());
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

    #[cfg(target_os = "macos")]
    #[test]
    fn kqueue_timer_cancels_before_expiry_and_fires_when_left_armed() {
        let kq = WatchKq::new().expect("kqueue");
        assert!(kq.arm_timer(200 * MS));
        assert!(kq.disarm_timer());
        assert!(!kq.disarm_timer());
        assert!(kq.arm_timer(20 * MS));
        assert_eq!(kq.wait(), Some(true));
        assert!(!kq.disarm_timer());
    }
}
