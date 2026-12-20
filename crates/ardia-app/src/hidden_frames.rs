use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Window};

mod batch;

pub const HIDDEN_FRAME_PACE: Duration = Duration::from_millis(16);

pub fn request_frame(window: &mut Window) {
    crate::host_window::request_hidden_frame(window);
}

pub fn nudges_hidden_windows(background: bool) -> bool {
    nudges_hidden_windows_when(background, gpui::frame_tap::films_hidden_windows())
}

fn nudges_hidden_windows_when(background: bool, filmed: bool) -> bool {
    background && !filmed
}

pub fn keep_drawing(cx: &mut App) {
    nudge_on_demand(cx, request_frame);
}

fn nudge_on_demand(cx: &mut App, nudge: impl Fn(&mut Window) + 'static) {
    let nudge: Rc<dyn Fn(&mut Window)> = Rc::new(nudge);
    let scheduled = Rc::new(RefCell::new(batch::FrameBatch::new()));
    let executor = cx.foreground_executor().clone();
    let async_cx = cx.to_async();
    cx.on_frame_demand(move |handle| {
        if !scheduled.borrow_mut().request(handle) {
            return;
        }
        let scheduled = Rc::clone(&scheduled);
        let nudge = Rc::clone(&nudge);
        let mut cx = async_cx.clone();
        executor
            .spawn(async move {
                cx.background_executor().timer(HIDDEN_FRAME_PACE).await;
                let due = scheduled.borrow_mut().take();
                for handle in due {
                    let _ = handle.update(&mut cx, |_, window, _| {
                        if window.wants_frame() {
                            nudge(window);
                        }
                    });
                }
            })
            .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AnyWindowHandle, AppContext};
    use std::cell::Cell;

    struct Blank;

    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    struct Animating(Rc<Cell<u32>>);

    impl gpui::Render for Animating {
        fn render(
            &mut self,
            window: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            if self.0.get() > 0 {
                self.0.set(self.0.get() - 1);
                window.request_animation_frame();
            }
            gpui::div()
        }
    }

    #[gpui::test]
    fn an_animating_hidden_window_is_nudged_for_each_frame_until_it_settles(
        cx: &mut gpui::TestAppContext,
    ) {
        let nudged = Rc::new(Cell::new(0));
        cx.update({
            let nudged = Rc::clone(&nudged);
            move |cx| nudge_on_demand(cx, move |_| nudged.set(nudged.get() + 1))
        });
        let frames_left = Rc::new(Cell::new(0));
        let window: AnyWindowHandle = cx
            .add_window({
                let frames_left = Rc::clone(&frames_left);
                move |_, _| Animating(frames_left)
            })
            .into();
        cx.run_until_parked();
        let deliver = |cx: &mut gpui::TestAppContext| {
            cx.executor().advance_clock(HIDDEN_FRAME_PACE);
            cx.run_until_parked();
            let asked = nudged.replace(0);
            if asked > 0 {
                cx.simulate_display_frame(window);
                cx.run_until_parked();
            }
            asked
        };
        while deliver(cx) > 0 {}

        frames_left.set(4);
        cx.update_window(window, |_, window, _| window.refresh())
            .unwrap();
        let asks: Vec<u32> = (0..8).map(|_| deliver(cx)).collect();
        assert_eq!(
            frames_left.get(),
            0,
            "hidden nudges carry an animation to its last frame: {asks:?}"
        );
        assert!(
            asks.iter().filter(|asked| **asked > 0).count() >= 4,
            "each animation frame asked for the next: {asks:?}"
        );
        assert!(
            asks.iter().all(|asked| *asked <= 1),
            "a window is nudged once per frame: {asks:?}"
        );
        assert_eq!(
            asks[5..],
            [0, 0, 0],
            "nudges stop once the animation settles"
        );
        assert!(
            !cx.executor()
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer(),
            "no timer stays armed after the animation settles"
        );
    }

    #[gpui::test]
    fn idle_hidden_windows_get_no_nudges_and_a_refresh_gets_one_within_a_frame(
        cx: &mut gpui::TestAppContext,
    ) {
        let nudged = Rc::new(Cell::new(0));
        cx.update({
            let nudged = Rc::clone(&nudged);
            move |cx| nudge_on_demand(cx, move |_| nudged.set(nudged.get() + 1))
        });
        let window: AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.executor().advance_clock(HIDDEN_FRAME_PACE);
        cx.run_until_parked();
        nudged.set(0);

        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert_eq!(nudged.get(), 0, "an idle hidden window was nudged");
        assert!(
            !cx.executor()
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer(),
            "a timer stays armed while every hidden window is idle"
        );

        cx.update_window(window, |_, window, _| {
            window.refresh();
            window.refresh();
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(nudged.get(), 0, "nudged before the frame pace");
        cx.executor().advance_clock(HIDDEN_FRAME_PACE);
        cx.run_until_parked();
        assert_eq!(nudged.get(), 1, "a dirty hidden window waits for one nudge");
    }

    #[test]
    fn hidden_windows_are_nudged_unless_the_frame_tap_films_them() {
        assert!(nudges_hidden_windows_when(true, false));
        assert!(!nudges_hidden_windows_when(true, true));
        assert!(!nudges_hidden_windows_when(false, false));
        assert!(!nudges_hidden_windows_when(false, true));
    }

    #[test]
    fn without_the_frame_tap_hidden_windows_are_nudged_as_before() {
        if std::env::var_os(gpui::frame_tap::FRAME_TAP_ENV).is_none() {
            assert!(nudges_hidden_windows(true));
            assert!(!nudges_hidden_windows(false));
        }
    }
}
