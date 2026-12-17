use ardia_state::Action;
use ardia_state::model::{Orientation, TabLayout};
use ardia_state::settings::SettingsPatch;
use gpui::{Modifiers, TestAppContext, point, px};

use super::support::{Browser, SteppedClock};
use crate::sidebar::motion_clock;
use crate::sidebar::tab_strip::{PEEK_IN, with_peek};

#[gpui::test]
fn the_split_focus_ring_rides_down_with_the_card_when_the_hidden_strip_peeks(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    let first = browser.new_tab(cx, "https://first.example/");
    let second = browser.new_tab(cx, "https://second.example/");
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first, second],
            orientation: Orientation::Horizontal,
        },
    );
    browser.settle_split_motion(cx);
    browser.patch(cx, SettingsPatch::new().set("autoHideTabs", true));
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    let hidden = browser.drawn(cx, "split-focus-ring");

    browser
        .visual(cx)
        .simulate_mouse_move(point(px(200.0), px(2.0)), None, Modifiers::none());
    with_peek(&browser.window, |peek| {
        assert!(peek.out, "hovering the top edge peeks the hidden strip");
        peek.moved_at = Some(motion_clock::now() - PEEK_IN);
    });
    browser.redraw(cx);
    let layout = browser
        .view(cx, |view| view.chrome_layout())
        .expect("the window is laid out");
    let cover = layout.strip_cover(1.0);
    let ring = browser.drawn(cx, "split-focus-ring");
    assert!(
        cover > layout.card.y + 20.0,
        "the peek pushes the card down: cover {cover}, card {}",
        layout.card.y
    );
    assert!(
        f32::from(ring.top()) >= cover - 3.0,
        "the focus ring stays at the hidden card's top {:?} and frames the peeked tabs instead of following the card down to {cover}",
        ring.top()
    );
    assert_eq!(
        ring.bottom(),
        hidden.bottom(),
        "the focus ring's bottom edge moved with the peek"
    );
}
