use std::time::{Duration, Instant};

use super::folder_art::FOLDER_OPEN;
use crate::sidebar::motion_clock;

#[derive(Clone, Copy)]
pub(super) struct FolderMotion {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

#[derive(Clone, Copy, Default)]
pub(super) struct FolderState {
    pub(super) progress: f32,
    wants: Option<f32>,
    pub(super) motion: Option<FolderMotion>,
}

impl FolderState {
    pub(super) fn now(&self) -> f32 {
        match self.motion {
            Some(m) => {
                let t = (motion_clock::since(m.start).as_secs_f32() / m.duration.as_secs_f32())
                    .clamp(0., 1.);
                m.from + (m.to - m.from) * t
            }
            None => self.progress,
        }
    }

    pub(super) fn step(mut self, to: f32, still: bool) -> Self {
        if still {
            self.progress = to;
            self.wants = Some(to);
            self.motion = None;
            return self;
        }
        match self.wants {
            None => {
                self.progress = to;
                self.motion = None;
            }
            Some(was) if was != to => {
                let from = self.now();
                let duration = FOLDER_OPEN.mul_f32((to - from).abs());
                self.progress = to;
                self.motion = (!duration.is_zero()).then(|| FolderMotion {
                    from,
                    to,
                    start: motion_clock::now(),
                    duration,
                });
            }
            Some(_) => {
                if self
                    .motion
                    .is_some_and(|m| motion_clock::since(m.start) >= m.duration)
                {
                    self.motion = None;
                }
            }
        }
        self.wants = Some(to);
        self
    }
}
