use std::time::{Duration, Instant};

use ardia_ui::ntp::power_up::PAGE_SECONDS;

use super::*;

const DISPLAY_TICK: Duration = Duration::from_micros(8_333);
const TICK_JITTER_MICROS: [i64; 4] = [0, 1_000, -1_000, 500];
const STALL_AT_TICK: usize = 90;
const STALL: Duration = Duration::from_millis(150);
const RENDER_DEADLINE: Duration = Duration::from_secs(60);

fn request(key: &str) -> PowerUpRequest {
    PowerUpRequest {
        key: key.into(),
        page: [400.0, 300.0],
        halo: [100.0, 120.0, 200.0, 60.0],
        palette: vec![[0.565, 0.808, 0.004, 1.0]],
        dark: true,
        corner_radius: 22.0,
        speed: 1.0,
        origin: 0.5,
    }
}

fn drawn(frame: &PowerUpFrame) -> bool {
    frame.page.is_some() || frame.halo.is_some() || frame.done
}

fn sixtieths(time: f32) -> u32 {
    let steps = time / FRAME_SECONDS;
    assert!(
        (steps - steps.round()).abs() < 1e-3,
        "a frame was drawn at {time}s, between the old app's 1/60 s steps"
    );
    steps.round() as u32
}

fn display_tick(start: Instant, tick: usize) -> Instant {
    let jitter = TICK_JITTER_MICROS[tick % TICK_JITTER_MICROS.len()];
    let mut at = start + DISPLAY_TICK * tick as u32;
    if tick >= STALL_AT_TICK {
        at += STALL;
    }
    if jitter >= 0 {
        at + Duration::from_micros(jitter as u64)
    } else {
        at - Duration::from_micros(jitter.unsigned_abs())
    }
}

fn rendered_ahead(key: &str) {
    assert!(
        platform::wait_for_next_frame(key, Instant::now() + RENDER_DEADLINE),
        "{key}: the worker rendered no next frame within {RENDER_DEADLINE:?}"
    );
}

fn first_drawn_frame(key: &str) -> Duration {
    let request = request(key);
    let asked = Instant::now();
    let _ = super::frame(&request).expect("the intro starts");
    rendered_ahead(key);
    let frame = super::frame(&request).expect("the intro runs");
    assert!(frame.page.is_some(), "{key} showed no first frame");
    asked.elapsed()
}

#[test]
fn the_intro_shows_every_old_app_frame_in_sixtieths_and_pauses_through_a_stall() {
    let _one = ONE_PLAYER.lock();
    let key = "glow-timing";
    let request = request(key);
    let start = Instant::now() + Duration::from_secs(1);
    let mut changes: Vec<(usize, u32)> = Vec::new();
    for tick in 0..2_000 {
        let frame = super::frame_at(&request, display_tick(start, tick)).expect("the intro runs");
        if drawn(&frame) {
            let index = sixtieths(frame.time);
            if changes.last().is_none_or(|&(_, last)| last != index) {
                changes.push((tick, index));
            }
            if frame.done {
                break;
            }
        }
        rendered_ahead(key);
    }
    assert_eq!(changes.first().map(|&(_, index)| index), Some(0));
    for pair in changes.windows(2) {
        let ((before_tick, before), (tick, after)) = (pair[0], pair[1]);
        assert_eq!(
            after,
            before + 1,
            "at display tick {tick} the glow jumped from frame {before} to {after}: it skipped frames the old app would have drawn"
        );
        let refreshes = tick - before_tick;
        if tick == STALL_AT_TICK {
            assert!(
                refreshes <= 2,
                "after the stall the glow waited {refreshes} refreshes to move on"
            );
        } else {
            assert_eq!(
                refreshes, 1,
                "at display tick {tick} frame {after} came {refreshes} refreshes after frame {before}; the 120 fps view changes every 120 Hz refresh"
            );
        }
    }
    let last = changes.last().map_or(0, |&(_, index)| index);
    assert!(
        shader_time(last) >= PAGE_SECONDS,
        "the intro ended at frame {last}, before the old app's {PAGE_SECONDS}s"
    );
}

#[test]
fn a_window_test_waits_for_the_intro_test_that_owns_the_player() {
    let one = ONE_PLAYER.lock();
    let key = "glow-owner";
    let start = Instant::now() + Duration::from_secs(1);
    super::frame_at(&request(key), start).expect("the intro starts");
    let (shown, intruder_shown) = std::sync::mpsc::channel();
    let intruder = std::thread::spawn(move || {
        let _ = super::frame(&request("window-test-tab"));
        let _ = shown.send(());
    });
    assert!(
        intruder_shown
            .recv_timeout(Duration::from_millis(200))
            .is_err(),
        "another test's new tab took the player while an intro test owned it"
    );
    rendered_ahead(key);
    drop(one);
    intruder.join().expect("the window test's frame returns");
}

#[test]
fn a_pass_waits_while_an_exit_waits_out_the_frame_on_the_gpu() {
    let request = request("glow-exit");
    let unheld = Instant::now();
    assert!(metal::delivered_page_image(&request, 0.5).is_some());
    let held_back = (unheld.elapsed() * 4).max(Duration::from_millis(500));

    let exiting = metal::last_frame_drawn().expect("the frame on the GPU finished");
    let (drew, drawn) = std::sync::mpsc::channel();
    let renderer = std::thread::spawn(move || {
        let _ = drew.send(metal::delivered_page_image(&request, 0.5).is_some());
    });
    assert!(
        drawn.recv_timeout(held_back).is_err(),
        "a frame reached the GPU while the process was exiting"
    );
    drop(exiting);
    assert_eq!(drawn.recv_timeout(RENDER_DEADLINE), Ok(true));
    renderer.join().expect("the held back frame draws");
}

const AFTER_EXIT: &str = "ARDIA_POWER_UP_AFTER_EXIT";

#[test]
fn no_glow_pass_reaches_the_gpu_once_the_exit_hook_ran() {
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "platform::power_up::platform::glow_timing::after_exit_case",
            "--test-threads=1",
        ])
        .env(AFTER_EXIT, "1")
        .output()
        .unwrap();
    let report =
        String::from_utf8_lossy(&ran.stdout).into_owned() + &String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{report}");
    assert!(report.contains("1 passed"), "{report}");
}

#[test]
fn after_exit_case() {
    if std::env::var_os(AFTER_EXIT).is_none() {
        return;
    }
    let request = request("glow-after-exit");
    assert!(metal::delivered_page_image(&request, 0.5).is_some());
    metal::stop_drawing_once_the_gpu_is_done();
    assert!(
        metal::delivered_page_image(&request, 0.5).is_none(),
        "a glow pass reached the GPU after the exit hook ran"
    );
}

#[test]
fn a_second_intro_reuses_the_compiled_shaders() {
    let _one = ONE_PLAYER.lock();
    let first = first_drawn_frame("glow-reuse-a");
    let second = first_drawn_frame("glow-reuse-b");
    let compile = Instant::now();
    let _ = metal::Renderer::new();
    eprintln!(
        "first intro drew after {first:?}, the second after {second:?}; compiling the shaders takes {:?}",
        compile.elapsed()
    );
    assert_eq!(
        platform::RENDERERS_MADE.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "every intro compiled the power-up shaders again"
    );
}

#[test]
fn wait_for_room_wakes_immediately_on_cancel_without_polling() {
    let clip = Arc::new(Clip::default());
    for i in 0..=platform::RENDERED_AHEAD {
        clip.push(PowerUpFrame {
            page: None,
            halo: None,
            done: false,
            time: i as f32,
        });
    }
    let waiter = Arc::clone(&clip);
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let _ = tx.send(waiter.wait_for_room());
    });
    assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    clip.cancel();
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(false));
    handle.join().unwrap();
}
