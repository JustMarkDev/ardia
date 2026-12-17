use std::collections::HashMap;
use std::time::Instant;

use ardia_state::windows::Toast;

use super::{HEIGHTS, STACK_SLIDE, ToastHold, measured_height, motion_span_ms, toast_moving_late};
use crate::popovers::toast_motion::{self, Pose};
use crate::primitives::tokens::{Curve, toast_layout};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shift {
    from: f32,
    at: Instant,
}

impl Shift {
    fn offset(&self, now: Instant) -> f32 {
        let t = now.saturating_duration_since(self.at).as_secs_f32() / STACK_SLIDE.as_secs_f32();
        self.from * (1.0 - Curve::Enter.ease(t))
    }

    fn running(&self, now: Instant) -> bool {
        now < self.at + STACK_SLIDE
    }
}

#[derive(Debug, Default)]
pub struct ToastStack {
    shown: Vec<u64>,
    shifts: HashMap<u64, Shift>,
    clocks: HashMap<u64, MotionClock>,
    leaving: HashMap<u64, Leave>,
    recovering: HashMap<u64, Recover>,
    frame_ms: i64,
    painted: Vec<Toast>,
    vacated: HashMap<u64, f32>,
    slots: HashMap<u64, f32>,
    synced_at: Option<Instant>,
    departures: Vec<Departure>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Departure {
    pub toast: Toast,
    pub top: f32,
    from: Pose,
    started: i64,
}

impl Departure {
    fn begun_ms(&self) -> f32 {
        (1.0 - self.from.opacity.clamp(0.0, 1.0)) * toast_motion::LEAVE_MS as f32
    }

    pub fn pose(&self, now_ms: i64) -> Pose {
        let begun = self.begun_ms();
        let at = begun + (now_ms - self.started).max(0) as f32;
        let (start, now) = (toast_motion::leave(begun), toast_motion::leave(at));
        Pose {
            opacity: now.opacity,
            dy: self.from.dy + now.dy - start.dy,
        }
    }

    fn running(&self, now_ms: i64) -> bool {
        self.begun_ms() + ((now_ms - self.started) as f32) < toast_motion::LEAVE_MS as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Leave {
    started: i64,
    created_at: i64,
    deadline: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Recover {
    from: Pose,
    started: i64,
    created_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MotionClock {
    created_at: i64,
    painted_at: i64,
    age: i64,
    carried: i64,
}

pub const MAX_FRAME_STEP_MS: i64 = 34;

impl ToastStack {
    pub fn note_painted(&mut self, shown: &[&Toast], now_ms: i64, still: bool) -> Vec<u64> {
        self.frame_ms = now_ms;
        let heirs = self.hand_over_or_depart(shown, now_ms, still);
        self.clocks.retain(|id, clock| {
            shown
                .iter()
                .any(|toast| toast.id == *id && toast.created_at == clock.created_at)
        });
        self.leaving.retain(|id, leave| {
            shown
                .iter()
                .any(|toast| toast.id == *id && toast.created_at == leave.created_at)
        });
        self.recovering.retain(|id, recover| {
            !still
                && now_ms < recover.started + toast_motion::LEAVE_MS
                && shown
                    .iter()
                    .any(|toast| toast.id == *id && toast.created_at == recover.created_at)
        });
        let mut fresh = Vec::new();
        for toast in shown {
            match self.clocks.get_mut(&toast.id) {
                Some(clock) => {
                    let step = (now_ms - clock.painted_at).max(0);
                    let paced = !still && clock.age < motion_span_ms(toast);
                    clock.age += if paced {
                        step.min(MAX_FRAME_STEP_MS)
                    } else {
                        step
                    };
                    clock.painted_at = now_ms;
                }
                None => {
                    self.clocks.insert(
                        toast.id,
                        MotionClock {
                            created_at: toast.created_at,
                            painted_at: now_ms,
                            age: 0,
                            carried: 0,
                        },
                    );
                    fresh.push(toast.id);
                }
            }
        }
        self.painted = shown.iter().map(|toast| (*toast).clone()).collect();
        fresh.extend(heirs);
        fresh
    }

    fn hand_over_or_depart(&mut self, shown: &[&Toast], now_ms: i64, still: bool) -> Vec<u64> {
        let vacated = std::mem::take(&mut self.vacated);
        let gone: Vec<Toast> = std::mem::take(&mut self.painted)
            .into_iter()
            .filter(|painted| shown.iter().all(|toast| toast.id != painted.id))
            .collect();
        let mut heirs = Vec::new();
        for toast in gone {
            let heir = shown.iter().find(|heir| {
                !self.clocks.contains_key(&heir.id)
                    && !heirs.contains(&heir.id)
                    && toast.is_twin_of(heir)
            });
            match heir {
                Some(heir) => {
                    self.hand_over(&toast, heir, vacated.get(&toast.id).copied(), now_ms);
                    heirs.push(heir.id);
                }
                None if !still => {
                    let from = self.pose_at(&toast, now_ms);
                    if let Some(top) = vacated.get(&toast.id).filter(|_| from.opacity > 0.0) {
                        self.departures.push(Departure {
                            toast,
                            top: *top,
                            from,
                            started: now_ms,
                        });
                    }
                }
                None => {}
            }
        }
        self.departures
            .retain(|departure| !still && departure.running(now_ms));
        heirs
    }

    fn hand_over(&mut self, gone: &Toast, heir: &Toast, vacated: Option<f32>, now_ms: i64) {
        let arrived = self.clocks.get(&gone.id).map_or(0, |clock| {
            clock.carried + clock.age + (now_ms - clock.painted_at).max(0)
        });
        self.clocks.insert(
            heir.id,
            MotionClock {
                created_at: heir.created_at,
                painted_at: now_ms,
                age: 0,
                carried: arrived.min(toast_motion::ARRIVE_MS as i64),
            },
        );
        let leave = self.leaving_since(gone.id).map_or_else(
            || self.recovery_pose(gone, now_ms, false),
            |started| toast_motion::leave((now_ms - started) as f32),
        );
        if leave != Pose::REST {
            self.recovering.insert(
                heir.id,
                Recover {
                    from: leave,
                    started: now_ms,
                    created_at: heir.created_at,
                },
            );
        }
        if let (Some(from), Some(to), Some(at)) =
            (vacated, self.slots.get(&heir.id), self.synced_at)
        {
            self.shifts.insert(
                heir.id,
                Shift {
                    from: from - to,
                    at,
                },
            );
        }
    }

    fn pose_at(&self, toast: &Toast, now_ms: i64) -> Pose {
        let base = super::toast_pose_late(
            toast,
            self.lateness(toast),
            self.carried(toast),
            &ToastHold::default(),
            now_ms,
            false,
            self.leaving_since(toast.id),
        );
        super::with_recovery(base, self.recovery_pose(toast, now_ms, false))
    }

    pub fn carried(&self, toast: &Toast) -> i64 {
        self.clocks
            .get(&toast.id)
            .filter(|clock| clock.created_at == toast.created_at)
            .map_or(0, |clock| clock.carried)
    }

    pub fn departures(&self) -> &[Departure] {
        &self.departures
    }

    pub fn frame_ms(&self) -> i64 {
        self.frame_ms
    }

    pub fn start_leaving(&mut self, toast: &Toast, deadline: i64, now_ms: i64) {
        self.recovering.remove(&toast.id);
        self.leaving.insert(
            toast.id,
            Leave {
                started: now_ms,
                created_at: toast.created_at,
                deadline,
            },
        );
    }

    pub fn painted(&self, toast: &Toast) -> bool {
        self.clocks
            .get(&toast.id)
            .is_some_and(|clock| clock.created_at == toast.created_at)
    }

    pub fn stop_leaving(&mut self, id: u64) {
        if let Some(leave) = self.leaving.remove(&id) {
            let now_ms = self.frame_ms.max(leave.started);
            let from = toast_motion::leave((now_ms - leave.started) as f32);
            if from.opacity < 1.0 - 1e-4 || from.dy.abs() > 0.01 {
                self.recovering.insert(
                    id,
                    Recover {
                        from,
                        started: now_ms,
                        created_at: leave.created_at,
                    },
                );
            }
        }
    }

    pub fn recovery_pose(&self, toast: &Toast, now_ms: i64, still: bool) -> Pose {
        if still {
            return Pose::REST;
        }
        let Some(recover) = self
            .recovering
            .get(&toast.id)
            .filter(|recover| recover.created_at == toast.created_at)
        else {
            return Pose::REST;
        };
        let elapsed = (now_ms - recover.started).max(0) as f32;
        let t = (elapsed / toast_motion::LEAVE_MS as f32).clamp(0.0, 1.0);
        let eased = Curve::Enter.ease(t);
        Pose {
            opacity: recover.from.opacity + (1.0 - recover.from.opacity) * eased,
            dy: recover.from.dy * (1.0 - eased),
        }
    }

    pub fn leaving_since(&self, id: u64) -> Option<i64> {
        self.leaving.get(&id).map(|leave| leave.started)
    }

    pub fn lateness(&self, toast: &Toast) -> i64 {
        self.clocks
            .get(&toast.id)
            .filter(|clock| clock.created_at == toast.created_at)
            .map_or(0, |clock| {
                (clock.painted_at - clock.age - toast.created_at).max(0)
            })
    }

    pub fn leaving_still_matches(&self, toast: &Toast, deadline: Option<i64>) -> bool {
        self.leaving.get(&toast.id).is_some_and(|leave| {
            leave.created_at == toast.created_at && Some(leave.deadline) == deadline
        })
    }

    pub fn leave_still_due(&self, toast: &Toast, hold: &ToastHold) -> bool {
        self.leaving_still_matches(toast, hold.deadline(&self.as_shown(toast)))
    }

    pub fn leave_start_for(&self, toast: &Toast, hold: &ToastHold) -> Option<i64> {
        self.leaving_since(toast.id)
            .filter(|_| self.leave_still_due(toast, hold))
    }

    pub fn finished_leaving(&self, shown: &[&Toast], hold: &ToastHold, now_ms: i64) -> Vec<u64> {
        shown
            .iter()
            .filter(|toast| {
                self.leave_still_due(toast, hold)
                    && self
                        .leaving_since(toast.id)
                        .is_some_and(|start| now_ms >= start + toast_motion::LEAVE_MS)
            })
            .map(|toast| toast.id)
            .collect()
    }

    pub fn as_shown(&self, toast: &Toast) -> Toast {
        let late = self.lateness(toast);
        Toast {
            created_at: toast.created_at + late,
            expires_at: toast.expires_at.map(|expires| expires + late),
            ..toast.clone()
        }
    }

    pub fn moving(&self, shown: &[&Toast], now_ms: i64, still: bool, sliding: bool) -> bool {
        !still
            && (sliding
                || shown.iter().any(|toast| {
                    toast_moving_late(
                        toast,
                        self.lateness(toast),
                        now_ms,
                        self.leaving_since(toast.id),
                    ) || self.recovering.get(&toast.id).is_some_and(|recover| {
                        recover.created_at == toast.created_at
                            && now_ms < recover.started + toast_motion::LEAVE_MS
                    })
                })
                || self
                    .departures
                    .iter()
                    .any(|departure| departure.running(now_ms)))
    }

    pub fn sync(&mut self, ids: &[u64], still: bool, now: Instant) -> bool {
        let moving = self.sync_with(ids, still, now, measured_height);
        HEIGHTS.with(|heights| heights.borrow_mut().retain(|id, _| ids.contains(id)));
        moving
    }

    pub fn sync_with(
        &mut self,
        ids: &[u64],
        still: bool,
        now: Instant,
        height: impl Fn(u64) -> Option<f32>,
    ) -> bool {
        self.synced_at = Some(now);
        self.vacated.clear();
        if ids != self.shown.as_slice() {
            let before = slot_tops(&self.shown, &height);
            self.vacated = self
                .shown
                .iter()
                .filter(|id| !ids.contains(id))
                .map(|id| (*id, before[id] + self.offset(*id, now)))
                .collect();
            self.slots = slot_tops(ids, &height);
            let mut lifts = Vec::new();
            let mut lift = 0.0;
            for id in &self.shown {
                if ids.contains(id) {
                    if lift > 0.0 {
                        lifts.push((*id, lift));
                    }
                } else {
                    lift += height(*id).map_or(0.0, |h| h + toast_layout::STACK_GAP);
                }
            }
            if !still {
                for (id, delta) in lifts {
                    let from = self.offset(id, now) + delta;
                    self.shifts.insert(id, Shift { from, at: now });
                }
                let sliding = ids
                    .iter()
                    .rev()
                    .find(|id| self.shown.contains(id))
                    .and_then(|id| self.shifts.get(id))
                    .filter(|shift| shift.running(now))
                    .copied();
                if let Some(shift) = sliding {
                    for id in ids.iter().filter(|id| !self.shown.contains(id)) {
                        self.shifts.insert(*id, shift);
                    }
                }
            }
            self.shown = ids.to_vec();
        }
        self.shifts
            .retain(|id, shift| ids.contains(id) && shift.running(now) && !still);
        !self.shifts.is_empty()
    }

    pub fn offset(&self, id: u64, now: Instant) -> f32 {
        self.shifts.get(&id).map_or(0.0, |shift| shift.offset(now))
    }
}

fn slot_tops(order: &[u64], height: &impl Fn(u64) -> Option<f32>) -> HashMap<u64, f32> {
    let mut top = 0.0;
    order
        .iter()
        .map(|id| {
            let slot = (*id, top);
            top += height(*id).map_or(0.0, |h| h + toast_layout::STACK_GAP);
            slot
        })
        .collect()
}
