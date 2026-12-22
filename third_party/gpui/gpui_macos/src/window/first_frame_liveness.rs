use super::fetch_service::{FetchService, Landing};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Invalidate,
    FetchSlow,
    FetchLands,
    BeforeWaiting,
    LinkUpdate,
    Occlude,
    Reveal,
    ScreenLost,
    ScreenBack,
    ModalOpens,
    ModalCloses,
    LinkHeals,
    RaceNextFetch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arming {
    OnPendingFetch,
    OnOwedFrame,
}

const EVENTS: [Event; 13] = [
    Event::Invalidate,
    Event::FetchSlow,
    Event::FetchLands,
    Event::BeforeWaiting,
    Event::LinkUpdate,
    Event::Occlude,
    Event::Reveal,
    Event::ScreenLost,
    Event::ScreenBack,
    Event::ModalOpens,
    Event::ModalCloses,
    Event::LinkHeals,
    Event::RaceNextFetch,
];

#[derive(Clone, Copy, Debug)]
struct Window {
    owed: bool,
    fetch_out: bool,
    slow: bool,
    race: bool,
    arming: Arming,
    visible: bool,
    screen: bool,
    link_works: bool,
    link_attached: bool,
    demand: bool,
    commit_pending: bool,
    in_callback: bool,
    service: FetchService,
    fallback: bool,
    commit_frames: u32,
}

impl Window {
    fn first_frame_owed(fallback: bool, link_works: bool) -> Self {
        Self::first_frame_owed_with(fallback, Arming::OnOwedFrame, link_works, false)
    }

    fn first_frame_owed_with(fallback: bool, arming: Arming, link_works: bool, race: bool) -> Self {
        let mut window = Self {
            owed: true,
            fetch_out: false,
            slow: true,
            race,
            arming,
            visible: true,
            screen: true,
            link_works,
            link_attached: false,
            demand: false,
            commit_pending: false,
            in_callback: false,
            service: FetchService::default(),
            fallback,
            commit_frames: 0,
        };
        window.first_draw();
        window
    }

    fn can_run_link(&self) -> bool {
        self.visible && self.screen && self.link_works
    }

    fn start_link(&mut self) {
        self.link_attached = self.can_run_link();
    }

    fn draw(&mut self) -> bool {
        if !self.visible || self.fetch_out {
            return false;
        }
        if self.slow {
            self.slow = false;
            self.fetch_out = !std::mem::take(&mut self.race);
            return false;
        }
        self.owed = false;
        self.service.presented();
        true
    }

    fn after_failed_frame(&mut self) {
        self.demand = true;
        self.start_link();
        if !self.fallback || self.link_attached {
            return;
        }
        match self.arming {
            Arming::OnPendingFetch if self.fetch_out => self.service.arm(),
            Arming::OnPendingFetch => {}
            Arming::OnOwedFrame if self.owed => {
                self.service.arm();
                let can_see = self.visible && self.screen;
                if !self.fetch_out && self.service.landed(self.owed, can_see) == Landing::Serve {
                    self.commit_pending = true;
                }
            }
            Arming::OnOwedFrame => {}
        }
    }

    fn first_draw(&mut self) {
        if !self.draw() {
            self.after_failed_frame();
        }
    }

    fn wake(&mut self) {
        self.demand = true;
        if self.in_callback {
            return;
        }
        if self.link_attached {
            return;
        }
        self.commit_pending = true;
    }

    fn served_on_return(&mut self) {
        if !self.owed {
            return;
        }
        self.start_link();
        if !self.link_attached {
            self.commit_pending = true;
        }
    }

    fn shown_again(&mut self) {
        self.start_link();
        if !self.owed {
            return;
        }
        if self.link_attached {
            self.demand = true;
        } else if self.fallback {
            self.service.shown();
            if self.fetch_out {
                self.service.arm();
            } else {
                self.commit_pending = true;
            }
        }
    }

    fn step(&mut self, event: Event) {
        match event {
            Event::Invalidate => {
                if !self.owed {
                    self.owed = true;
                    self.wake();
                }
            }
            Event::FetchSlow => self.slow = true,
            Event::RaceNextFetch => self.race = true,
            Event::FetchLands => {
                if self.fetch_out {
                    self.fetch_out = false;
                    let can_see = self.visible && self.screen;
                    if self.service.landed(self.owed, can_see) == Landing::Serve {
                        self.commit_pending = true;
                    }
                }
            }
            Event::BeforeWaiting => {
                if self.commit_pending && !self.in_callback {
                    self.commit_pending = false;
                    self.commit_frames += 1;
                    if self.owed && !self.draw() {
                        self.link_attached = false;
                        self.after_failed_frame();
                    }
                }
            }
            Event::LinkUpdate => {
                if self.link_attached && self.demand && !self.in_callback && self.visible {
                    self.demand = false;
                    if self.owed && !self.draw() {
                        self.after_failed_frame();
                    }
                }
            }
            Event::Occlude => {
                self.visible = false;
                self.link_attached = false;
            }
            Event::Reveal => {
                if !self.visible {
                    self.visible = true;
                    self.shown_again();
                }
            }
            Event::ScreenLost => {
                self.screen = false;
                self.link_attached = false;
            }
            Event::ScreenBack => {
                if !self.screen {
                    self.screen = true;
                    self.shown_again();
                }
            }
            Event::LinkHeals => self.link_works = true,
            Event::ModalOpens => self.in_callback = true,
            Event::ModalCloses => {
                if self.in_callback {
                    self.in_callback = false;
                    self.served_on_return();
                }
            }
        }
    }

    fn settle(&mut self) {
        self.step(Event::ModalCloses);
        for _ in 0..8 {
            self.step(Event::FetchLands);
            self.step(Event::BeforeWaiting);
            self.step(Event::LinkUpdate);
        }
    }
}

fn paths(depth: u32) -> impl Iterator<Item = Vec<Event>> {
    (0..EVENTS.len().pow(depth)).map(move |mut code| {
        (0..depth)
            .map(|_| {
                let event = EVENTS[code % EVENTS.len()];
                code /= EVENTS.len();
                event
            })
            .collect()
    })
}

fn replay(fallback: bool, link_works: bool, path: &[Event]) -> Window {
    let mut window = Window::first_frame_owed(fallback, link_works);
    for event in path {
        window.step(*event);
    }
    window
}

#[test]
fn without_the_fallback_a_first_frame_whose_fetch_misses_waits_for_input_when_the_link_cannot_start()
 {
    let mut window = replay(false, false, &[]);
    window.settle();
    assert!(window.owed && window.visible && window.screen);
    let mut window = replay(false, false, &[Event::LinkHeals]);
    window.settle();
    assert!(window.owed, "a link that could start later isn't retried");
    let mut window = replay(true, false, &[]);
    window.settle();
    assert!(!window.owed, "the landed fetch serves it");
}

#[test]
fn with_the_fallback_every_owed_frame_a_window_can_show_is_served_without_input() {
    for link_works in [true, false] {
        for path in paths(6) {
            let mut window = replay(true, link_works, &path);
            window.settle();
            if window.visible && window.screen {
                window.settle();
                assert!(!window.owed, "still owed after {path:?}: {window:?}");
            }
        }
    }
}

#[test]
fn a_window_nobody_can_see_goes_quiet() {
    for link_works in [true, false] {
        for path in paths(6) {
            let mut window = replay(true, link_works, &path);
            if window.visible && window.screen {
                continue;
            }
            window.settle();
            let before = window.commit_frames;
            for _ in 0..4 {
                window.step(Event::FetchSlow);
                window.settle();
            }
            assert_eq!(
                window.commit_frames, before,
                "a hidden or screenless window kept drawing after {path:?}"
            );
        }
    }
}

#[test]
fn a_window_whose_link_starts_draws_exactly_as_without_the_fallback() {
    let unseen = [
        Event::Occlude,
        Event::Reveal,
        Event::ScreenLost,
        Event::ScreenBack,
        Event::LinkHeals,
    ];
    for path in paths(6).filter(|path| !path.iter().any(|event| unseen.contains(event))) {
        let mut with = replay(true, true, &path);
        let mut without = replay(false, true, &path);
        with.settle();
        without.settle();
        assert_eq!(
            (with.owed, with.commit_frames, with.link_attached),
            (without.owed, without.commit_frames, without.link_attached),
            "{path:?}"
        );
    }
}

#[test]
fn a_frame_requested_while_a_modal_runs_inside_a_frame_is_served_when_it_returns() {
    for (fallback, link_works) in [(false, true), (true, true), (true, false)] {
        let mut window = Window::first_frame_owed(fallback, link_works);
        window.settle();
        assert!(!window.owed);
        window.step(Event::ModalOpens);
        window.step(Event::Invalidate);
        window.step(Event::BeforeWaiting);
        window.step(Event::LinkUpdate);
        assert!(window.owed, "nothing draws while the modal holds the frame");
        window.step(Event::ModalCloses);
        window.settle();
        assert!(!window.owed);
    }
}

#[test]
fn a_fetch_that_lands_between_the_missed_frame_and_arming_is_served_at_once() {
    let mut old = Window::first_frame_owed_with(true, Arming::OnPendingFetch, false, true);
    old.settle();
    assert!(
        old.owed,
        "arming only on a pending fetch misses a fetch that already landed"
    );
    let mut fixed = Window::first_frame_owed_with(true, Arming::OnOwedFrame, false, true);
    fixed.settle();
    assert!(!fixed.owed, "arming on the owed frame serves it at once");
}
