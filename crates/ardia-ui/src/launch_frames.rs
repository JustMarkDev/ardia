use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use gpui::Window;

pub const USABLE_GAP: Duration = Duration::from_millis(50);
pub const USABLE_GIVE_UP: Duration = Duration::from_secs(30);

static WATCHING: AtomicBool = AtomicBool::new(false);
static CONTENT_AT: AtomicI64 = AtomicI64::new(0);
static USABLE_AT: AtomicI64 = AtomicI64::new(0);

fn now_ms() -> i64 {
    ardia_telemetry::ids::now_ms()
}

pub fn content_at() -> Option<i64> {
    Some(CONTENT_AT.load(Ordering::Acquire)).filter(|at| *at > 0)
}

pub fn usable_at() -> Option<i64> {
    Some(USABLE_AT.load(Ordering::Acquire)).filter(|at| *at > 0)
}

pub fn note_content(at: i64) -> bool {
    CONTENT_AT
        .compare_exchange(0, at, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

pub fn note_usable(at: i64) -> bool {
    USABLE_AT
        .compare_exchange(0, at, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

pub fn answered_in_time(waited: Duration, since_content: Duration) -> bool {
    waited < USABLE_GAP || since_content > USABLE_GIVE_UP
}

pub fn watch_journey_frames(window: &Window) {
    window
        .on_frame_presented(|_, _, _| ardia_telemetry::journeys::frame_presented(now_ms()))
        .detach();
}

pub fn watch_first_window(window: &Window, host: std::sync::Weak<dyn crate::host::UiHost>) {
    if WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    window
        .on_frame_presented(move |_, _, cx| {
            if !note_content(now_ms()) {
                return;
            }
            let painted = Instant::now();
            let host = host.clone();
            cx.spawn(async move |cx| {
                loop {
                    let asked = Instant::now();
                    cx.background_executor().timer(Duration::ZERO).await;
                    let answered = cx.update(|_| Instant::now());
                    if answered_in_time(answered - asked, answered - painted) {
                        if note_usable(now_ms())
                            && let Some(host) = host.upgrade()
                        {
                            host.note_usable_window();
                        }
                        return;
                    }
                }
            })
            .detach();
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_thread_counts_as_usable_once_it_answers_within_fifty_ms() {
        assert!(answered_in_time(Duration::from_millis(10), Duration::ZERO));
        assert!(!answered_in_time(
            Duration::from_millis(80),
            Duration::from_secs(1)
        ));
        assert!(answered_in_time(
            Duration::from_millis(80),
            Duration::from_secs(31)
        ));
    }

    #[test]
    fn only_the_first_frame_and_the_first_answer_are_kept() {
        assert!(note_content(1_000));
        assert!(!note_content(2_000));
        assert_eq!(content_at(), Some(1_000));
        assert!(note_usable(1_200));
        assert!(!note_usable(1_500));
        assert_eq!(usable_at(), Some(1_200));
    }
}
