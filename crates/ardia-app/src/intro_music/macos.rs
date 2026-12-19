use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::intro_music;
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

struct Playing {
    engine: usize,
    mixer: usize,
    session: u64,
    muted: bool,
}

static PLAYING: Mutex<Option<Playing>> = Mutex::new(None);
static SESSION: Mutex<u64> = Mutex::new(0);

fn new(class: &std::ffi::CStr) -> *mut AnyObject {
    let Some(class) = AnyClass::get(class) else {
        return std::ptr::null_mut();
    };
    unsafe {
        let allocated: *mut AnyObject = msg_send![class, alloc];
        msg_send![allocated, init]
    }
}

fn set_volume(mixer: usize, volume: f32) {
    let mixer = mixer as *mut AnyObject;
    if !mixer.is_null() {
        let _: () = unsafe { msg_send![mixer, setOutputVolume: volume] };
    }
}

fn ramp(mixer: usize, from: f32, to: f32, seconds: f64) {
    let start = Instant::now();
    loop {
        let t = if seconds > 0.0 {
            (start.elapsed().as_secs_f64() / seconds).min(1.0)
        } else {
            1.0
        };
        let eased = (t * t * (3.0 - 2.0 * t)) as f32;
        set_volume(mixer, from + (to - from) * eased);
        if t >= 1.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn stop_engine(engine: usize) {
    let engine = engine as *mut AnyObject;
    if !engine.is_null() {
        unsafe {
            let _: () = msg_send![engine, stop];
            let _: () = msg_send![engine, release];
        }
    }
}

pub(crate) fn play(muted: bool) {
    let cues = intro_music::Cues::intro();
    stop_now();
    let session = {
        let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        *s += 1;
        *s
    };
    let requested = Instant::now();
    std::thread::spawn(move || {
        let mix = intro_music::synthesize(cues, intro_music::SAMPLE_RATE);
        let frames = mix.left.len();
        let offset = (requested.elapsed().as_secs_f64() * intro_music::SAMPLE_RATE) as usize;
        if offset >= frames {
            return;
        }
        unsafe {
            let engine = new(c"AVAudioEngine");
            let player = new(c"AVAudioPlayerNode");
            let reverb = new(c"AVAudioUnitReverb");
            let Some(format_class) = AnyClass::get(c"AVAudioFormat") else {
                return;
            };
            let Some(buffer_class) = AnyClass::get(c"AVAudioPCMBuffer") else {
                return;
            };
            if engine.is_null() || player.is_null() || reverb.is_null() {
                return;
            }
            let format_alloc: *mut AnyObject = msg_send![format_class, alloc];
            let format: *mut AnyObject = msg_send![format_alloc, initStandardFormatWithSampleRate: intro_music::SAMPLE_RATE, channels: 2u32];
            let count = (frames - offset) as u32;
            let buffer_alloc: *mut AnyObject = msg_send![buffer_class, alloc];
            let buffer: *mut AnyObject =
                msg_send![buffer_alloc, initWithPCMFormat: format, frameCapacity: count];
            if format.is_null() || buffer.is_null() {
                return;
            }
            let _: () = msg_send![buffer, setFrameLength: count];
            let channels: *const *mut f32 = msg_send![buffer, floatChannelData];
            if channels.is_null() {
                return;
            }
            let fade_in = ((0.06 * intro_music::SAMPLE_RATE) as usize).min(count as usize);
            for (ch, source) in [&mix.left, &mix.right].into_iter().enumerate() {
                let out = std::slice::from_raw_parts_mut(*channels.add(ch), count as usize);
                out.copy_from_slice(&source[offset..]);
                if offset > 0 {
                    for (i, v) in out.iter_mut().take(fade_in).enumerate() {
                        *v *= i as f32 / fade_in as f32;
                    }
                }
            }
            let _: () = msg_send![reverb, loadFactoryPreset: intro_music::LARGE_HALL];
            let _: () = msg_send![reverb, setWetDryMix: intro_music::WET_DRY];
            let _: () = msg_send![engine, attachNode: player];
            let _: () = msg_send![engine, attachNode: reverb];
            let mixer: *mut AnyObject = msg_send![engine, mainMixerNode];
            let _: () = msg_send![engine, connect: player, to: reverb, format: format];
            let _: () = msg_send![engine, connect: reverb, to: mixer, format: format];
            let _: () =
                msg_send![mixer, setOutputVolume: if muted { 0.0f32 } else { intro_music::VOLUME }];
            let mut error: *mut AnyObject = std::ptr::null_mut();
            let started: bool = msg_send![engine, startAndReturnError: &mut error];
            if !started {
                log::info!("intro music couldn't start the audio engine");
                stop_engine(engine as usize);
                return;
            }
            let none: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![player, scheduleBuffer: buffer, atTime: none, options: 0usize, completionHandler: none];
            let _: () = msg_send![player, play];
            let mut playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
            if *SESSION.lock().unwrap_or_else(|e| e.into_inner()) != session {
                stop_engine(engine as usize);
                return;
            }
            *playing = Some(Playing {
                engine: engine as usize,
                mixer: mixer as usize,
                session,
                muted,
            });
        }
        let total = Duration::from_secs_f64(count_seconds(frames - offset) + 2.5);
        std::thread::sleep(total);
        let mut playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        if playing.as_ref().is_some_and(|p| p.session == session)
            && let Some(done) = playing.take()
        {
            stop_engine(done.engine);
        }
    });
}

fn count_seconds(frames: usize) -> f64 {
    frames as f64 / intro_music::SAMPLE_RATE
}

pub fn set_muted(muted: bool) {
    let mixer = {
        let mut playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = playing.as_mut() else {
            return;
        };
        p.muted = muted;
        p.mixer
    };
    std::thread::spawn(move || {
        ramp(
            mixer,
            if muted { intro_music::VOLUME } else { 0.0 },
            if muted { 0.0 } else { intro_music::VOLUME },
            0.25,
        )
    });
}

pub fn stop(fade: f64) {
    let taken = PLAYING.lock().unwrap_or_else(|e| e.into_inner()).take();
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    if let Some(p) = taken {
        std::thread::spawn(move || {
            ramp(
                p.mixer,
                if p.muted { 0.0 } else { intro_music::VOLUME },
                0.0,
                fade,
            );
            stop_engine(p.engine);
        });
    }
}

fn stop_now() {
    if let Some(p) = PLAYING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        stop_engine(p.engine);
    }
}
