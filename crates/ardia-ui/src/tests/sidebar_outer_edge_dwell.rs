use std::time::Duration;

use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::{Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, SteppedClock, peeking};
use crate::sidebar::edge_peek::OUTER_EDGE_DWELL_DEBOUNCE;
use crate::sidebar::motion_clock;

const STEP: Duration = Duration::from_millis(20);

#[derive(Clone, Copy)]
struct Setup {
    side: &'static str,
    page_frame: u8,
}

const SETUPS: [Setup; 4] = [
    Setup {
        side: "left",
        page_frame: 0,
    },
    Setup {
        side: "left",
        page_frame: 9,
    },
    Setup {
        side: "right",
        page_frame: 0,
    },
    Setup {
        side: "right",
        page_frame: 9,
    },
];

struct Peeked {
    browser: Browser,
    trailing: bool,
    width: f32,
    page: Point<Pixels>,
    in_sidebar: Point<Pixels>,
}

impl Peeked {
    fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.browser.handle.into(), cx)
    }

    fn move_to(&self, cx: &mut TestAppContext, at: Point<Pixels>) {
        let mut visual = self.visual(cx);
        visual.simulate_mouse_move(at, None, Modifiers::none());
        visual.run_until_parked();
        self.browser.redraw(cx);
    }

    fn leave_past_outer_edge(&self, cx: &mut TestAppContext) {
        let x = if self.trailing {
            self.width + 6.0
        } else {
            -6.0
        };
        self.visual(cx).simulate_event(gpui::MouseExitEvent {
            position: point(px(x), self.in_sidebar.y),
            ..Default::default()
        });
        self.browser.redraw(cx);
    }

    fn wait(&self, cx: &mut TestAppContext, for_time: Duration) {
        let mut waited = Duration::ZERO;
        while waited < for_time {
            motion_clock::advance(STEP);
            cx.executor().advance_clock(STEP);
            self.browser.redraw(cx);
            waited += STEP;
        }
    }

    fn peeking(&self) -> bool {
        peeking(&self.browser)
    }
}

fn peek_out(cx: &mut TestAppContext, setup: Setup) -> Peeked {
    for window in cx.update(|cx| cx.windows()) {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    cx.run_until_parked();
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("sidebarSide", setup.side)
                .set("pageFrame", setup.page_frame),
            from_sync: false,
        },
    );
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.snap_dock(0.0))
        .expect("open");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar").is_none(), "the sidebar hides");
    let trailing = setup.side == "right";
    let width = browser
        .handle
        .update(cx, |_, window, _| f32::from(window.viewport_size().width))
        .expect("open");
    let page = browser.bounds(cx, "page").expect("the page").center();
    let peeked = Peeked {
        browser,
        trailing,
        width,
        page,
        in_sidebar: page,
    };
    peeked.move_to(cx, page);
    let edge_x = if trailing { width - 1.0 } else { 1.0 };
    peeked.move_to(cx, point(px(edge_x), page.y));
    assert!(peeked.peeking(), "the edge floats the sidebar out");
    peeked
        .browser
        .handle
        .update(cx, |view, window, cx| {
            view.peek.snap(1.0);
            window.refresh();
            cx.notify();
        })
        .expect("open");
    peeked.browser.redraw(cx);
    let sidebar = peeked
        .browser
        .bounds(cx, "peek-sidebar")
        .expect("the floating sidebar");
    let near_outer_edge = if trailing {
        sidebar.origin.x + sidebar.size.width - px(4.0)
    } else {
        sidebar.origin.x + px(4.0)
    };
    let in_sidebar = point(near_outer_edge, sidebar.center().y);
    peeked.move_to(cx, in_sidebar);
    assert!(peeked.peeking(), "the pointer rests on the sidebar");
    Peeked {
        in_sidebar,
        ..peeked
    }
}

fn label(setup: Setup) -> String {
    format!("{} sidebar, page frame {}", setup.side, setup.page_frame)
}

#[gpui::test]
fn drifting_past_the_outer_edge_keeps_the_sidebar_for_the_dwell(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for setup in SETUPS {
        let peeked = peek_out(cx, setup);
        peeked.leave_past_outer_edge(cx);
        peeked.wait(cx, OUTER_EDGE_DWELL_DEBOUNCE - STEP * 5);
        assert!(
            peeked.peeking(),
            "{}: the sidebar stays out while the pointer drifts past its outer edge",
            label(setup)
        );
        peeked.wait(cx, STEP * 10);
        assert!(
            !peeked.peeking(),
            "{}: the sidebar closes once the dwell runs out",
            label(setup)
        );
    }
}

#[gpui::test]
fn coming_back_from_past_the_outer_edge_keeps_the_sidebar(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for setup in SETUPS {
        let peeked = peek_out(cx, setup);
        peeked.leave_past_outer_edge(cx);
        peeked.wait(cx, OUTER_EDGE_DWELL_DEBOUNCE / 2);
        peeked.move_to(cx, peeked.in_sidebar);
        peeked.wait(cx, OUTER_EDGE_DWELL_DEBOUNCE * 2);
        assert!(
            peeked.peeking(),
            "{}: returning to the sidebar cancels the close",
            label(setup)
        );
    }
}

#[gpui::test]
fn entering_the_page_after_drifting_out_closes_at_once(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for setup in SETUPS {
        let peeked = peek_out(cx, setup);
        peeked.leave_past_outer_edge(cx);
        peeked.wait(cx, STEP * 5);
        assert!(peeked.peeking(), "{}: still dwelling", label(setup));
        peeked.move_to(cx, peeked.page);
        peeked.wait(cx, STEP);
        assert!(
            !peeked.peeking(),
            "{}: re-entering the page closes the sidebar without waiting out the dwell",
            label(setup)
        );
    }
}

#[gpui::test]
fn losing_focus_after_drifting_out_closes_at_once(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for setup in SETUPS {
        let peeked = peek_out(cx, setup);
        peeked.leave_past_outer_edge(cx);
        peeked.wait(cx, STEP * 5);
        assert!(peeked.peeking(), "{}: still dwelling", label(setup));
        peeked.visual(cx).deactivate_window();
        peeked.wait(cx, STEP);
        assert!(
            !peeked.peeking(),
            "{}: the window losing focus closes the sidebar without waiting out the dwell",
            label(setup)
        );
    }
}

#[gpui::test]
fn leaving_through_the_page_side_still_closes_at_once(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for setup in SETUPS {
        let peeked = peek_out(cx, setup);
        peeked.visual(cx).simulate_event(gpui::MouseExitEvent {
            position: peeked.page,
            ..Default::default()
        });
        peeked.wait(cx, STEP);
        assert!(
            !peeked.peeking(),
            "{}: leaving the window anywhere but the outer edge closes at once",
            label(setup)
        );
    }
}

#[gpui::test]
fn the_dwell_close_waits_for_the_motion_clock_not_the_executor(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for setup in SETUPS {
        let peeked = peek_out(cx, setup);
        peeked.leave_past_outer_edge(cx);
        cx.executor().advance_clock(OUTER_EDGE_DWELL_DEBOUNCE * 3);
        peeked.browser.redraw(cx);
        assert!(
            peeked.peeking(),
            "{}: the executor passing the dwell alone keeps the sidebar out while the motion clock holds",
            label(setup)
        );
        peeked.wait(cx, OUTER_EDGE_DWELL_DEBOUNCE - STEP);
        assert!(
            peeked.peeking(),
            "{}: the sidebar stays out until the motion clock reaches the dwell",
            label(setup)
        );
        peeked.wait(cx, STEP * 2);
        assert!(
            !peeked.peeking(),
            "{}: the sidebar closes once the motion clock reaches the dwell",
            label(setup)
        );
    }
}
