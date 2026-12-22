use crate::display_link::FrameDemand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Invalidate,
    LinkUpdate,
    NestedLinkUpdate,
    MaterialChange,
    LinkStopsForUnpresentedDrawables,
    Occlude,
    Reveal,
    Park,
    Input,
}

const EVENTS: [Event; 9] = [
    Event::Invalidate,
    Event::LinkUpdate,
    Event::NestedLinkUpdate,
    Event::MaterialChange,
    Event::LinkStopsForUnpresentedDrawables,
    Event::Occlude,
    Event::Reveal,
    Event::Park,
    Event::Input,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Recovery {
    Off,
    RestartLink,
    RestartLinkAndReleaseChrome,
}

struct Window {
    demand: FrameDemand,
    attached: bool,
    paused: bool,
    link_alive: bool,
    chrome_bound: bool,
    visible: bool,
    parked: bool,
    dirty: bool,
    dirty_inputs: u8,
    recovered_this_stall: bool,
    recovery: Recovery,
}

impl Window {
    fn new(recovery: Recovery) -> Self {
        Self {
            demand: FrameDemand::default(),
            attached: true,
            paused: true,
            link_alive: true,
            chrome_bound: false,
            visible: true,
            parked: false,
            dirty: false,
            dirty_inputs: 0,
            recovered_this_stall: false,
            recovery,
        }
    }

    fn replay(recovery: Recovery, path: &[Event]) -> Self {
        let mut window = Self::new(recovery);
        for event in path {
            window.step(*event);
        }
        window
    }

    fn wake(&mut self) {
        if self.demand.request() && self.attached {
            self.paused = false;
        }
    }

    fn restart_link(&mut self) {
        self.attached = self.visible;
        self.link_alive = true;
        if self.attached && self.demand.pending() {
            self.paused = false;
        }
    }

    fn link_update(&mut self, callback_available: bool) {
        if !(self.attached && !self.paused && self.link_alive && self.visible && !self.parked) {
            return;
        }
        self.demand.take();
        let drew = callback_available && self.dirty;
        if drew {
            self.dirty = false;
        }
        self.paused = self.demand.end_update(drew);
    }

    fn step(&mut self, event: Event) {
        match event {
            Event::Invalidate => {
                if !self.dirty {
                    self.dirty = true;
                    self.dirty_inputs = 0;
                    self.recovered_this_stall = false;
                    self.wake();
                }
            }
            Event::LinkUpdate => self.link_update(true),
            Event::NestedLinkUpdate => {
                self.link_update(false);
                if self.dirty {
                    self.wake();
                }
            }
            Event::MaterialChange => {
                if self.visible && !self.parked {
                    self.chrome_bound = true;
                    self.dirty = false;
                }
            }
            Event::LinkStopsForUnpresentedDrawables => {
                if self.chrome_bound {
                    self.link_alive = false;
                }
            }
            Event::Occlude => {
                self.visible = false;
                self.attached = false;
            }
            Event::Reveal => {
                self.visible = true;
                self.parked = false;
                self.restart_link();
            }
            Event::Park => {
                self.parked = !self.parked;
                if self.parked {
                    self.chrome_bound = false;
                }
            }
            Event::Input => {
                if self.dirty {
                    self.dirty_inputs = self.dirty_inputs.saturating_add(1);
                }
                if self.recovery != Recovery::Off
                    && self.dirty
                    && self.dirty_inputs >= 2
                    && !self.recovered_this_stall
                    && self.visible
                    && !self.parked
                {
                    self.recovered_this_stall = true;
                    if self.recovery == Recovery::RestartLinkAndReleaseChrome {
                        self.chrome_bound = false;
                    }
                    self.demand.request();
                    self.restart_link();
                }
            }
        }
    }

    fn drains_while_typed_into(mut self) -> bool {
        for _ in 0..4 {
            if !self.dirty {
                return true;
            }
            self.step(Event::Input);
            self.step(Event::LinkStopsForUnpresentedDrawables);
            self.step(Event::LinkUpdate);
        }
        !self.dirty
    }
}

fn counterexamples(recovery: Recovery, depth: usize) -> Vec<Vec<Event>> {
    let mut found = Vec::new();
    for mut code in 0..EVENTS.len().pow(depth as u32) {
        let path: Vec<Event> = (0..depth)
            .map(|_| {
                let event = EVENTS[code % EVENTS.len()];
                code /= EVENTS.len();
                event
            })
            .collect();
        let window = Window::replay(recovery, &path);
        if window.dirty
            && window.visible
            && !window.parked
            && !window.drains_while_typed_into()
            && found.len() < 4
        {
            found.push(path);
        }
    }
    found
}

#[test]
fn without_recovery_a_link_that_stops_for_unpresented_drawables_strands_a_dirty_window() {
    let stuck = counterexamples(Recovery::Off, 6);
    assert!(!stuck.is_empty());
    assert!(
        stuck
            .iter()
            .all(|path| path.contains(&Event::MaterialChange)),
        "only a window in chrome mode can lose its link: {stuck:?}"
    );
}

#[test]
fn restarting_the_link_alone_is_undone_by_chrome_mode_dropping_its_drawables() {
    let stuck = counterexamples(Recovery::RestartLink, 6);
    assert!(
        stuck
            .iter()
            .any(|path| path.contains(&Event::MaterialChange)),
        "{stuck:?}"
    );
}

#[test]
fn restarting_the_link_and_releasing_chrome_surfaces_always_draws_again() {
    let stuck = counterexamples(Recovery::RestartLinkAndReleaseChrome, 6);
    assert!(stuck.is_empty(), "counterexamples: {stuck:?}");
}

#[test]
fn a_link_update_nested_in_the_follow_up_frame_leaves_demand_armed() {
    let mut window = Window::new(Recovery::Off);
    window.step(Event::Invalidate);
    window.step(Event::NestedLinkUpdate);
    assert!(window.dirty);
    assert!(window.demand.pending() && window.attached && !window.paused);
}
