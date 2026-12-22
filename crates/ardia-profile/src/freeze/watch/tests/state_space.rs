use std::sync::{Arc, Mutex};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kernel {
    Cancels,
    Lazy,
}

#[derive(Clone, Copy, Debug, Default)]
struct Clock {
    armed: bool,
    fired: bool,
    woken: bool,
}

struct ModelTimer {
    kernel: Kernel,
    clock: Mutex<Clock>,
}

impl ModelTimer {
    fn new(kernel: Kernel) -> Self {
        Self {
            kernel,
            clock: Mutex::new(Clock::default()),
        }
    }

    fn read(&self) -> Clock {
        *self.clock.lock().unwrap()
    }

    fn fire(&self) -> bool {
        let mut clock = self.clock.lock().unwrap();
        let fires = clock.armed;
        if fires {
            clock.armed = false;
            clock.fired = true;
        }
        fires
    }

    fn consume(&self) -> bool {
        let mut clock = self.clock.lock().unwrap();
        let ready = clock.fired || clock.woken;
        if clock.woken {
            clock.woken = false;
        } else {
            clock.fired = false;
        }
        ready
    }
}

impl WatchBackend for ModelTimer {
    fn arm_timer(&self, _: u64) -> bool {
        self.clock.lock().unwrap().armed = true;
        true
    }

    fn disarm_timer(&self) -> bool {
        let mut clock = self.clock.lock().unwrap();
        match self.kernel {
            Kernel::Cancels => {
                let pending = clock.armed || clock.fired;
                clock.armed = false;
                clock.fired = false;
                pending
            }
            Kernel::Lazy => false,
        }
    }

    fn wake(&self) {
        self.clock.lock().unwrap().woken = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    MainWakes,
    MainWaits,
    WatcherTurns,
    TimerFires,
}

const STEPS: [Step; 4] = [
    Step::MainWakes,
    Step::MainWaits,
    Step::WatcherTurns,
    Step::TimerFires,
];
const DEPTH: u32 = 14;

struct World {
    core: WatchCore,
    timer: ModelTimer,
    busy_since: AtomicU64,
    stopping: AtomicBool,
    next_stretch: u64,
    watcher_blocked: bool,
}

impl World {
    fn new(kernel: Kernel) -> Self {
        let world = Self {
            core: WatchCore::new(),
            timer: ModelTimer::new(kernel),
            busy_since: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            next_stretch: 1,
            watcher_blocked: true,
        };
        world.core.mark_awake();
        world.core.disarm(0, &world.busy_since);
        world
    }

    fn apply(&mut self, step: Step) -> bool {
        match step {
            Step::MainWakes => {
                if self.busy_since.load(Ordering::SeqCst) != 0 {
                    return false;
                }
                let start = self.next_stretch * MARK_NS * 4;
                self.next_stretch += 1;
                self.busy_since.store(start, Ordering::SeqCst);
                self.core
                    .busy_began(start, start, &self.stopping, Some(&self.timer), None);
            }
            Step::MainWaits => {
                if self.busy_since.swap(0, Ordering::SeqCst) == 0 {
                    return false;
                }
                self.core.busy_ended(Some(&self.timer));
            }
            Step::TimerFires => return self.timer.fire(),
            Step::WatcherTurns => {
                if self.watcher_blocked {
                    if !self.timer.consume() {
                        return false;
                    }
                    self.core.mark_awake();
                    self.watcher_blocked = false;
                    return true;
                }
                let since = self.busy_since.load(Ordering::SeqCst);
                self.watcher_blocked = if since == 0 {
                    !self.core.disarm(0, &self.busy_since)
                } else {
                    self.core.arm_wait(
                        MARK_NS,
                        since,
                        &self.busy_since,
                        &self.stopping,
                        &self.timer,
                    ) == Armed::Waiting
                };
            }
        }
        true
    }

    fn watched(&self) -> Result<(), String> {
        let busy = self.busy_since.load(Ordering::SeqCst) != 0;
        let clock = self.timer.read();
        if busy && self.watcher_blocked && !(clock.armed || clock.fired || clock.woken) {
            return Err(format!(
                "the watcher sleeps through a busy main thread with nothing to wake it: {clock:?}"
            ));
        }
        Ok(())
    }
}

fn explore(kernel: Kernel, path: &mut Vec<Step>, reached: &mut u64) {
    let mut world = World::new(kernel);
    for step in path.iter() {
        assert!(world.apply(*step));
    }
    *reached += 1;
    if let Err(problem) = world.watched() {
        panic!("{kernel:?} after {path:?}: {problem}");
    }
    if path.len() as u32 == DEPTH {
        return;
    }
    for step in STEPS {
        let mut probe = World::new(kernel);
        for done in path.iter() {
            probe.apply(*done);
        }
        if probe.apply(step) {
            path.push(step);
            explore(kernel, path, reached);
            path.pop();
        }
    }
}

#[test]
fn every_interleaving_of_main_turns_watcher_turns_and_timer_fires_keeps_a_busy_main_thread_watched()
{
    for kernel in [Kernel::Cancels, Kernel::Lazy] {
        let mut reached = 0;
        explore(kernel, &mut Vec::new(), &mut reached);
        assert!(reached > 1_000, "{kernel:?} reached only {reached} states");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Begins,
    TwoSeconds,
    TenSeconds,
    Ends,
    Reports,
    SharingOn,
    SharingOff,
}

const EVENTS: [Event; 7] = [
    Event::Begins,
    Event::TwoSeconds,
    Event::TenSeconds,
    Event::Ends,
    Event::Reports,
    Event::SharingOn,
    Event::SharingOff,
];
const NOTE_DEPTH: usize = 7;

struct Stretch {
    frames: String,
    seconds: u64,
    began_under: Option<String>,
}

struct Session {
    telemetry: crate::report::Telemetry,
    fake: Fake,
    stretch: Option<Stretch>,
    stretches: u64,
    epochs: u64,
    seen_epoch: Option<String>,
    sharing: Arc<Mutex<Option<String>>>,
    sent: Arc<Mutex<Vec<String>>>,
    clock: record::FrozenClock,
}

fn frames_of(fields: &Map<String, Value>) -> String {
    fields["freeze_frames"].as_str().unwrap().to_owned()
}

impl Session {
    fn new(dir: &std::path::Path) -> Self {
        reset();
        sampling_for_tests(true);
        crate::stuck_note::details_for_tests();
        crate::stuck_note::launched(dir);
        crate::stuck_note::collect();
        crate::stuck_note::take_left("");
        let clock = record::freeze_clock(1_000 * MS);
        let sharing = Arc::new(Mutex::new(Some("epoch-0".to_owned())));
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (consent, seen) = (Arc::clone(&sharing), Arc::clone(&sent));
        crate::set_telemetry(
            Arc::new(move || consent.lock().unwrap().clone()),
            Arc::new(move |name, fields, _| {
                if name == crate::report::FREEZE_EVENT {
                    let frames = frames_of(&fields);
                    let noted = crate::stuck_note::on_disk().map(|(_, note)| frames_of(&note));
                    assert_ne!(
                        noted.as_ref(),
                        Some(&frames),
                        "sent before its note was erased"
                    );
                    seen.lock().unwrap().push(frames);
                }
            }),
        );
        let mut session = Self {
            telemetry: crate::report::Telemetry::new(clock.now()),
            fake: Fake::with(&[]),
            stretch: None,
            stretches: 0,
            epochs: 0,
            seen_epoch: None,
            sharing,
            sent,
            clock,
        };
        session.reports();
        session
    }

    fn epoch(&self) -> Option<String> {
        self.sharing.lock().unwrap().clone()
    }

    fn looks(&mut self, after_ms: u64) {
        self.clock
            .advance(std::time::Duration::from_millis(after_ms));
        turn(now_ns(), &mut self.fake);
    }

    fn reports(&mut self) {
        crate::send_telemetry(
            &mut self.telemetry,
            self.clock.now(),
            crate::TELEMETRY_INTERVAL,
        );
        self.seen_epoch = self.epoch();
    }

    fn apply(&mut self, event: Event) -> bool {
        let seconds = self.stretch.as_ref().map(|stretch| stretch.seconds);
        match (event, seconds) {
            (Event::Begins, None) => {
                self.clock.advance(std::time::Duration::from_millis(1));
                self.stretches += 1;
                let offset = self.stretches * 0x10;
                self.fake = Fake::with(&[0x1000 + offset]);
                self.stretch = Some(Stretch {
                    frames: format!("A{offset:x}"),
                    seconds: 0,
                    began_under: self.seen_epoch.clone(),
                });
                record::main_busy_began(now_ns());
            }
            (Event::TwoSeconds, Some(0)) => {
                self.looks(2_000);
                self.stretch.as_mut().unwrap().seconds = 2;
            }
            (Event::TenSeconds, Some(2)) => {
                for after_ms in [100, 100, 7_800] {
                    self.looks(after_ms);
                }
                self.stretch.as_mut().unwrap().seconds = 10;
            }
            (Event::Ends, Some(_)) => {
                self.clock.advance(std::time::Duration::from_millis(1));
                self.stretch = None;
                record::main_busy_ended(now_ns());
            }
            (Event::Reports, _) => self.reports(),
            (Event::SharingOn, _) if self.epoch().is_none() => {
                self.epochs += 1;
                *self.sharing.lock().unwrap() = Some(format!("epoch-{}", self.epochs));
            }
            (Event::SharingOff, _) if self.epoch().is_some() => {
                *self.sharing.lock().unwrap() = None;
            }
            _ => return false,
        }
        true
    }

    fn check(&self, event: Event) -> Result<bool, String> {
        let note = crate::stuck_note::on_disk();
        let epoch = self.epoch();
        if let Some((written_under, fields)) = &note
            && epoch.as_ref() == Some(written_under)
            && self.sent.lock().unwrap().contains(&frames_of(fields))
        {
            return Err("a force quit now would report this hang twice".to_owned());
        }
        if event == Event::Reports {
            let wanted = self
                .stretch
                .as_ref()
                .filter(|stretch| stretch.seconds == 2 && epoch.is_some())
                .filter(|stretch| stretch.began_under == epoch)
                .map(|stretch| stretch.frames.clone());
            let kept = note.as_ref().map(|(_, fields)| frames_of(fields));
            if kept != wanted {
                return Err(format!("the note is {kept:?}, not {wanted:?}"));
            }
        }
        Ok(note.is_some())
    }
}

fn explore_notes(dir: &std::path::Path, path: &mut Vec<Event>, noted: &mut u64) -> u64 {
    let mut reached = 1;
    if path.len() == NOTE_DEPTH {
        return reached;
    }
    for event in EVENTS {
        if event == Event::Reports && path.last() == Some(&event) {
            continue;
        }
        let mut session = Session::new(dir);
        for done in path.iter() {
            assert!(session.apply(*done));
        }
        if !session.apply(event) {
            continue;
        }
        match session.check(event) {
            Ok(on_disk) => *noted += u64::from(on_disk),
            Err(problem) => panic!("after {path:?} then {event:?}: {problem}"),
        }
        drop(session);
        path.push(event);
        reached += explore_notes(dir, path, noted);
        path.pop();
    }
    reached
}

#[test]
fn a_force_quit_in_any_order_of_hangs_reports_and_consent_leaves_at_most_one_unsent_note() {
    let _guard = setup();
    let dir = tempfile::tempdir().unwrap();
    let mut noted = 0;
    let reached = explore_notes(dir.path(), &mut Vec::new(), &mut noted);
    assert!(reached > 1_000, "reached only {reached} states");
    assert!(noted > 100, "only {noted} states had a note");
}
