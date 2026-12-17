#[cfg(target_os = "macos")]
#[path = "power_up/macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "power_up/other.rs"]
mod platform;

#[cfg(target_os = "macos")]
mod metal;

use platform::{Job, work};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_ui::ntp::power_up::{PowerUpFrame, PowerUpRequest};
use parking_lot::{Condvar, Mutex};

pub const PAGE_SCALE: f32 = 0.25;
pub const HALO_SCALE: f32 = 2.0;
pub const PAGE_BLUR_POINTS: f32 = 24.0;
pub const FRAME_SECONDS: f32 = 1.0 / 60.0;
pub const HALO_DELAY: f32 = 0.18;
pub const HALO_FADE_START: f32 = 1.0;
pub const HALO_FADE_DURATION: f32 = 0.2;
pub const PAGE_DELAY: f32 = 0.0;
pub const PAGE_FADE_START: f32 = 1.0;
pub const PAGE_FADE_DURATION: f32 = 2.0;
const FRAME: Duration = Duration::from_nanos(16_666_667);
const EARLY: Duration = Duration::from_micros(4_167);

pub fn shader_time(index: u32) -> f32 {
    index as f32 * FRAME_SECONDS
}

#[derive(Default)]
struct Reel {
    frames: VecDeque<PowerUpFrame>,
    due: Option<Instant>,
    cancelled: bool,
}

impl Reel {
    fn advance(&mut self, now: Instant) -> bool {
        let Some(due) = self.due else {
            if !self.frames.is_empty() {
                self.due = Some(now);
            }
            return false;
        };
        let next = due + FRAME;
        if now + EARLY < next {
            return false;
        }
        if self.frames.len() < 2 {
            return now > next + FRAME;
        }
        self.frames.pop_front();
        let stalled = now > next + FRAME;
        self.due = Some(if stalled { now } else { next });
        stalled
    }
}

#[derive(Default)]
struct Clip {
    reel: Mutex<Reel>,
    changed: Condvar,
}

impl Clip {
    fn show(&self, now: Instant) -> (PowerUpFrame, bool) {
        let mut reel = self.reel.lock();
        let late = reel.advance(now);
        self.changed.notify_all();
        (reel.frames.front().cloned().unwrap_or_default(), late)
    }

    fn push(&self, frame: PowerUpFrame) {
        self.reel.lock().frames.push_back(frame);
        self.changed.notify_all();
    }

    fn finish(&self, time: f32) {
        self.push(PowerUpFrame {
            page: None,
            halo: None,
            done: true,
            time,
        });
    }

    fn cancel(&self) {
        self.reel.lock().cancelled = true;
        self.changed.notify_all();
    }
}

struct Running {
    key: String,
    clip: Arc<Clip>,
    consent: Option<ardia_telemetry::consent::Consent>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.clip.cancel();
    }
}

static PLAYER: Mutex<Option<Running>> = Mutex::new(None);

#[cfg(test)]
static ONE_PLAYER: parking_lot::ReentrantMutex<()> = parking_lot::ReentrantMutex::new(());
static WORKER: Mutex<Option<std::sync::mpsc::Sender<Job>>> = Mutex::new(None);

pub fn oklab([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    let lin = |x: f32| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        a,
    ]
}

pub fn halo_colors(palette: &[[f32; 4]]) -> [[f32; 4]; 2] {
    let first = palette
        .first()
        .copied()
        .unwrap_or([1.0, 0.5176, 0.3098, 1.0]);
    [first, palette.get(1).copied().unwrap_or(first)]
}

pub fn frame(request: &PowerUpRequest) -> Option<PowerUpFrame> {
    #[cfg(test)]
    let _one = ONE_PLAYER.lock();
    frame_at(request, Instant::now())
}

fn frame_at(request: &PowerUpRequest, now: Instant) -> Option<PowerUpFrame> {
    let mut player = PLAYER.lock();
    let running = match player.take() {
        Some(running) if running.key == request.key => running,
        previous => {
            drop(previous);
            let clip = Arc::new(Clip::default());
            if !start(Job::new(request, &clip)) {
                return None;
            }
            ardia_telemetry::counts::count("power_up_intros");
            Running {
                key: request.key.clone(),
                clip,
                consent: ardia_telemetry::counts::consent_in_scope(),
            }
        }
    };
    let (shown, late) = running.clip.show(now);
    if late {
        ardia_telemetry::counts::add_for(running.consent.as_ref(), "power_up_late_frames", 1);
    }
    *player = Some(running);
    Some(shown)
}

fn start(job: Job) -> bool {
    let mut worker = WORKER.lock();
    let job = match worker.as_ref() {
        Some(jobs) => match jobs.send(job) {
            Ok(()) => return true,
            Err(std::sync::mpsc::SendError(job)) => job,
        },
        None => job,
    };
    let (jobs, inbox) = std::sync::mpsc::channel::<Job>();
    let spawned = std::thread::Builder::new()
        .name("ardia-power-up".into())
        .spawn(move || work(inbox))
        .is_ok();
    if !spawned || jobs.send(job).is_err() {
        return false;
    }
    *worker = Some(jobs);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_matches_the_old_conversion_for_white_and_black() {
        let white = oklab([1.0, 1.0, 1.0, 1.0]);
        assert!((white[0] - 1.0).abs() < 1e-3 && white[1].abs() < 1e-3 && white[2].abs() < 1e-3);
        let black = oklab([0.0, 0.0, 0.0, 0.5]);
        assert!(black[0].abs() < 1e-6);
        assert_eq!(black[3], 0.5);
    }

    #[test]
    fn the_halo_uses_the_first_two_palette_colours() {
        let one = [[0.2, 0.3, 0.4, 1.0]];
        assert_eq!(halo_colors(&one), [one[0], one[0]]);
    }
}

#[cfg(all(test, target_os = "macos"))]
#[path = "power_up/tests/glow_pixels.rs"]
mod glow_pixels;
#[cfg(all(test, target_os = "macos"))]
#[path = "power_up/tests/glow_timing.rs"]
mod glow_timing;
#[cfg(all(test, target_os = "macos"))]
#[path = "power_up/tests/rays.rs"]
mod rays;
