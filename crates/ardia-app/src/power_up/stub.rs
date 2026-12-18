use std::sync::Arc;

use super::{Clip, PowerUpRequest};

pub(super) struct Job {
    clip: Arc<Clip>,
}

impl Job {
    pub(super) fn new(_request: &PowerUpRequest, clip: &Arc<Clip>) -> Self {
        Self {
            clip: Arc::clone(clip),
        }
    }
}

pub(super) fn work(inbox: std::sync::mpsc::Receiver<Job>) {
    for job in inbox {
        job.clip.finish(0.0);
    }
}
