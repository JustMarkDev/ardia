use std::sync::Arc;
#[cfg(test)]
use std::time::Instant;

use super::*;

#[path = "metal.rs"]
mod metal;

#[cfg(test)]
#[path = "tests/glow_pixels.rs"]
mod glow_pixels;
#[cfg(test)]
#[path = "tests/glow_timing.rs"]
mod glow_timing;
#[cfg(test)]
#[path = "tests/rays.rs"]
mod rays;

pub(super) const RENDERED_AHEAD: usize = 2;

impl Clip {
    pub(super) fn wait_for_room(&self) -> bool {
        let mut reel = self.reel.lock();
        while !reel.cancelled && reel.frames.len() > RENDERED_AHEAD {
            self.changed.wait(&mut reel);
        }
        !reel.cancelled
    }

    #[cfg(test)]
    fn wait_for_next_frame(&self, deadline: Instant) -> bool {
        let mut reel = self.reel.lock();
        loop {
            let ready = reel.frames.len() >= 2 || reel.frames.back().is_some_and(|last| last.done);
            if ready || reel.cancelled {
                return ready;
            }
            if Instant::now() >= deadline {
                return false;
            }
            self.changed.wait_until(&mut reel, deadline);
        }
    }
}

pub(super) struct Job {
    request: PowerUpRequest,
    clip: Arc<Clip>,
}

impl Job {
    pub(super) fn new(request: &PowerUpRequest, clip: &Arc<Clip>) -> Self {
        Self {
            request: request.clone(),
            clip: Arc::clone(clip),
        }
    }
}

#[cfg(test)]
pub(super) static RENDERERS_MADE: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub(super) fn work(inbox: std::sync::mpsc::Receiver<Job>) {
    #[cfg(test)]
    RENDERERS_MADE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let renderer = metal::Renderer::new();
    for job in inbox {
        match &renderer {
            Some(renderer) => metal::play(renderer, &job.request, &job.clip),
            None => job.clip.finish(0.0),
        }
    }
}

#[cfg(test)]
pub(super) fn wait_for_next_frame(key: &str, deadline: Instant) -> bool {
    let clip = super::PLAYER
        .lock()
        .as_ref()
        .filter(|running| running.key == key)
        .map(|running| Arc::clone(&running.clip));
    clip.is_some_and(|clip| clip.wait_for_next_frame(deadline))
}
