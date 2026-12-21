pub(crate) const MOVE_SLOP: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    at: (f32, f32),
    last: (f32, f32),
    slop: f32,
    armed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MoveGate {
    held: Option<Held>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoveRequest {
    Now,
    Armed,
}

fn beyond(held: &Held) -> bool {
    let (dx, dy) = (held.last.0 - held.at.0, held.last.1 - held.at.1);
    dx.hypot(dy) >= held.slop
}

impl MoveGate {
    pub(crate) fn pressed(&mut self, at: (f32, f32), slop: f32) {
        self.held = Some(Held {
            at,
            last: at,
            slop,
            armed: false,
        });
    }

    pub(crate) fn released(&mut self) {
        self.held = None;
    }

    pub(crate) fn request(&mut self) -> MoveRequest {
        match self.held.as_mut() {
            None => MoveRequest::Now,
            Some(held) if beyond(held) => {
                self.held = None;
                MoveRequest::Now
            }
            Some(held) => {
                held.armed = true;
                MoveRequest::Armed
            }
        }
    }

    pub(crate) fn moved(&mut self, at: (f32, f32), button_held: bool) -> bool {
        let Some(held) = self.held.as_mut() else {
            return false;
        };
        if !button_held {
            self.held = None;
            return false;
        }
        held.last = at;
        if held.armed && beyond(held) {
            self.held = None;
            return true;
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn is_armed(&self) -> bool {
        self.held.is_some_and(|held| held.armed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: (f32, f32) = (100.0, 40.0);

    #[test]
    fn a_click_without_motion_never_moves_the_window() {
        let mut gate = MoveGate::default();
        gate.pressed(AT, MOVE_SLOP);
        assert_eq!(gate.request(), MoveRequest::Armed);
        assert!(!gate.moved((101.0, 41.0), true));
        gate.released();
        assert!(!gate.moved((300.0, 300.0), true));
        assert!(!gate.is_armed());
    }

    #[test]
    fn a_held_drag_past_the_slop_starts_the_move_once() {
        let mut gate = MoveGate::default();
        gate.pressed(AT, MOVE_SLOP);
        assert_eq!(gate.request(), MoveRequest::Armed);
        assert!(!gate.moved((103.0, 43.0), true));
        assert!(gate.moved((106.0, 40.0), true));
        assert!(!gate.moved((140.0, 40.0), true));
    }

    #[test]
    fn motion_after_the_button_lifts_disarms() {
        let mut gate = MoveGate::default();
        gate.pressed(AT, MOVE_SLOP);
        assert_eq!(gate.request(), MoveRequest::Armed);
        assert!(!gate.moved((200.0, 40.0), false));
        assert!(!gate.moved((260.0, 40.0), true));
    }

    #[test]
    fn a_caller_that_already_saw_the_drag_starts_at_once() {
        let mut gate = MoveGate::default();
        gate.pressed(AT, MOVE_SLOP);
        assert!(!gate.moved((120.0, 40.0), true));
        assert_eq!(gate.request(), MoveRequest::Now);
        assert!(!gate.moved((140.0, 40.0), true));
    }

    #[test]
    fn a_request_with_no_press_starts_at_once() {
        assert_eq!(MoveGate::default().request(), MoveRequest::Now);
    }

    #[test]
    fn the_slop_scales_with_the_caller() {
        let mut gate = MoveGate::default();
        gate.pressed(AT, MOVE_SLOP * 2.0);
        assert_eq!(gate.request(), MoveRequest::Armed);
        assert!(!gate.moved((110.0, 40.0), true));
        assert!(gate.moved((112.0, 40.0), true));
    }

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Press,
        Request,
        Near,
        Far,
        Lifted,
        Release,
    }

    #[test]
    fn every_sequence_starts_only_on_a_request_and_a_held_drag_past_the_slop() {
        const STEPS: [Step; 6] = [
            Step::Press,
            Step::Request,
            Step::Near,
            Step::Far,
            Step::Lifted,
            Step::Release,
        ];
        const DEPTH: u32 = 7;
        for code in 0..STEPS.len().pow(DEPTH) {
            let mut gate = MoveGate::default();
            let mut pressed_down = false;
            let mut requested = false;
            let mut started = 0;
            let mut code = code;
            let mut trail = Vec::new();
            for _ in 0..DEPTH {
                let step = STEPS[code % STEPS.len()];
                code /= STEPS.len();
                trail.push(step);
                match step {
                    Step::Press => {
                        gate.pressed(AT, MOVE_SLOP);
                        pressed_down = true;
                        requested = false;
                    }
                    Step::Request => {
                        if gate.request() == MoveRequest::Now {
                            started += 1;
                            requested = false;
                        } else {
                            assert!(pressed_down, "{trail:?}");
                            requested = true;
                        }
                    }
                    Step::Near => {
                        assert!(!gate.moved((AT.0 + 2.0, AT.1), pressed_down), "{trail:?}");
                    }
                    Step::Far => {
                        let fired = gate.moved((AT.0 + 50.0, AT.1), pressed_down);
                        assert_eq!(fired, pressed_down && requested, "{trail:?}");
                        if fired {
                            started += 1;
                            requested = false;
                        }
                    }
                    Step::Lifted => {
                        assert!(!gate.moved((AT.0 + 50.0, AT.1), false), "{trail:?}");
                        pressed_down = false;
                        requested = false;
                    }
                    Step::Release => {
                        gate.released();
                        pressed_down = false;
                        requested = false;
                    }
                }
                assert_eq!(gate.is_armed(), requested, "{trail:?}");
            }
            let presses = trail
                .iter()
                .filter(|step| matches!(step, Step::Press))
                .count();
            let unpressed_requests = trail
                .iter()
                .filter(|step| matches!(step, Step::Request))
                .count();
            assert!(started <= presses + unpressed_requests, "{trail:?}");
        }
    }
}
