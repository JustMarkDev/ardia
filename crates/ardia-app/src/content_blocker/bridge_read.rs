#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadEnd {
    Answered,
    Failed,
    Moved,
}

pub(crate) const MOVED_REREADS: u32 = 3;

pub(crate) fn read_end<P: Copy + Eq>(
    read_from: P,
    source_now: Option<P>,
    answered: bool,
) -> ReadEnd {
    if source_now.is_some_and(|now| now != read_from) {
        ReadEnd::Moved
    } else if answered {
        ReadEnd::Answered
    } else {
        ReadEnd::Failed
    }
}

pub(crate) fn launch_read_stops(end: ReadEnd) -> bool {
    end == ReadEnd::Answered
}

pub(crate) fn refresh_reads_again(end: ReadEnd, moved_so_far: u32) -> bool {
    end == ReadEnd::Moved && moved_so_far < MOVED_REREADS
}

#[cfg(any(test, kani))]
const PROFILES: u8 = 3;

#[cfg(any(test, kani))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Unread,
    Dead,
    Ready(u8),
}

#[cfg(any(test, kani))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reader {
    Launch,
    Refresh(u32),
}

#[cfg(any(test, kani))]
#[derive(Clone, Copy, Debug)]
struct Model {
    source: Option<u8>,
    view: View,
    reading: Option<(u8, Reader)>,
    launch_reading: bool,
}

#[cfg(any(test, kani))]
impl Model {
    fn launched() -> Model {
        Model {
            source: None,
            view: View::Unread,
            reading: None,
            launch_reading: true,
        }
    }

    fn start(&mut self, reader: Reader) {
        if self.reading.is_none()
            && let Some(source) = self.source
        {
            self.reading = Some((source, reader));
        }
    }

    fn settings_opened(&mut self) {
        if !matches!(self.view, View::Ready(_)) {
            self.start(Reader::Refresh(0));
        }
    }

    fn launch_tick(&mut self) {
        if self.launch_reading && !matches!(self.view, View::Ready(_)) {
            self.start(Reader::Launch);
        }
    }

    fn finish(&mut self, answered: bool) {
        let Some((from, reader)) = self.reading.take() else {
            return;
        };
        let end = read_end(from, self.source, answered);
        match end {
            ReadEnd::Answered => self.view = View::Ready(from),
            ReadEnd::Failed if !matches!(self.view, View::Ready(_)) || reader != Reader::Launch => {
                self.view = View::Dead
            }
            ReadEnd::Failed | ReadEnd::Moved => {}
        }
        match reader {
            Reader::Launch => {
                if launch_read_stops(end) {
                    self.launch_reading = false;
                }
            }
            Reader::Refresh(moved) => {
                if refresh_reads_again(end, moved) {
                    self.start(Reader::Refresh(moved + 1));
                }
            }
        }
    }

    fn step(&mut self, event: u8) {
        match event {
            0..PROFILES => self.source = Some(event),
            3 => self.source = None,
            4 => self.launch_tick(),
            5 => self.settings_opened(),
            6 => self.finish(true),
            _ => self.finish(false),
        }
    }

    fn drain(&mut self, profile: u8, mut tick: impl FnMut(&mut Model)) -> View {
        self.source = Some(profile);
        for _ in 0..=MOVED_REREADS + 1 {
            tick(self);
            self.finish(true);
        }
        self.view
    }
}

#[cfg(any(test, kani))]
fn check(events: &[u8]) {
    let mut model = Model::launched();
    for event in events {
        model.step(*event);
        if let Some((from, _)) = model.reading {
            assert!(from < PROFILES);
        }
    }
    for profile in 0..PROFILES {
        if let Some((from, reader)) = model.reading
            && from != profile
        {
            let mut overtaken = model;
            overtaken.source = Some(profile);
            overtaken.finish(true);
            assert_eq!(overtaken.view, model.view);
            if reader == Reader::Launch {
                assert!(overtaken.launch_reading);
            }
        }
        let shown_before = model.view;
        if model.launch_reading && !matches!(shown_before, View::Ready(_)) {
            let mut launch_only = model;
            assert_eq!(
                launch_only.drain(profile, Model::launch_tick),
                View::Ready(profile)
            );
        }
        let mut settings_only = model;
        let settings_only = settings_only.drain(profile, Model::settings_opened);
        match shown_before {
            View::Ready(_) if model.reading.is_none() => assert_eq!(settings_only, shown_before),
            _ => assert!(matches!(settings_only, View::Ready(_))),
        }
        if !matches!(shown_before, View::Ready(_)) && model.reading.is_none() {
            assert_eq!(settings_only, View::Ready(profile));
        }
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(8)]
fn the_blocker_view_follows_the_current_default_and_never_stays_dead() {
    let events: [u8; 4] = kani::any();
    kani::assume(events.iter().all(|event| *event < 8));
    check(&events);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_six_step_bridge_sequence_reads_the_current_default_and_recovers() {
        for mut code in 0..8usize.pow(6) {
            let events: [u8; 6] = std::array::from_fn(|_| {
                let event = (code % 8) as u8;
                code /= 8;
                event
            });
            check(&events);
        }
    }

    #[test]
    fn a_launch_read_overtaken_by_a_default_switch_keeps_reading() {
        let mut model = Model::launched();
        model.step(0);
        model.step(4);
        model.step(1);
        model.step(6);
        assert_eq!(model.view, View::Unread);
        assert!(model.launch_reading);
        model.step(4);
        model.step(6);
        assert_eq!(model.view, View::Ready(1));
        assert!(!model.launch_reading);
    }

    #[test]
    fn settings_reopened_on_a_dead_view_asks_again() {
        let mut model = Model::launched();
        model.launch_reading = false;
        model.view = View::Dead;
        model.step(2);
        model.step(5);
        assert_eq!(model.reading, Some((2, Reader::Refresh(0))));
        model.step(6);
        assert_eq!(model.view, View::Ready(2));
    }

    #[test]
    fn a_refresh_overtaken_by_a_switch_reads_the_new_default() {
        assert_eq!(read_end(1u8, Some(2), true), ReadEnd::Moved);
        assert_eq!(read_end(1u8, Some(1), true), ReadEnd::Answered);
        assert_eq!(read_end(1u8, None, false), ReadEnd::Failed);
        assert!(!launch_read_stops(ReadEnd::Moved));
        assert!(refresh_reads_again(ReadEnd::Moved, 0));
        assert!(!refresh_reads_again(ReadEnd::Moved, MOVED_REREADS));
        assert!(!refresh_reads_again(ReadEnd::Failed, 0));
    }
}
