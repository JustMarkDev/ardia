use std::sync::Mutex;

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
