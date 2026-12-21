use ardia_state::model::Orientation;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::FindState;
use ardia_state::{Action, NewTab, TabId};
use gpui::{Bounds, Pixels, TestAppContext};

use super::a11y_scenes::frames;
use super::support::send_and_park as send;
use super::support::{Browser, SteppedClock};
use crate::host::UiHost;
use crate::msg::Msg;
use crate::window::page_overlays::{ControlCaller, HandoffCard, PageOverlay, ProgramControl};

fn web_in(cx: &mut TestAppContext, address_bar: &str) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    browser.patch(cx, SettingsPatch::new().set("addressBar", address_bar));
    let tab = browser.new_tab(cx, "https://news.example/story");
    (browser, tab)
}

fn open_find(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.act(
        cx,
        Action::SetFind {
            tab: tab.clone(),
            find: FindState {
                open: true,
                query: "q".into(),
                ..Default::default()
            },
        },
    );
}

fn handoff_pill(browser: &Browser, tab: &TabId) {
    browser.host.set_page_overlay(
        tab.clone(),
        PageOverlay {
            handoff: Some(HandoffCard {
                id: "stage".into(),
                site: "news.example".into(),
                reason: "Solve the CAPTCHA to continue".into(),
                hint: None,
                collapsed: true,
            }),
            ..Default::default()
        },
    );
}

fn window_centre(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    browser
        .view(cx, |view| view.chrome_layout().map(|layout| layout.width))
        .expect("a laid out window")
        / 2.0
}

fn centre_x(bounds: Bounds<Pixels>) -> f32 {
    crate::scale::points(bounds.center().x)
}

fn assert_apart(name: &str, a: Bounds<Pixels>, b: Bounds<Pixels>) {
    assert!(!a.intersects(&b), "{name}: {a:?} overlaps {b:?}");
}

#[gpui::test]
fn the_zoom_bubble_stacks_under_the_find_bar_instead_of_covering_it(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for address_bar in ["toolbar", "sidebar"] {
        let (browser, tab) = web_in(cx, address_bar);
        open_find(&browser, cx, &tab);
        send(&browser, cx, Msg::command("zoomIn"));
        frames(&browser, cx, 400);
        let find = browser.drawn(cx, "find-bar");
        let zoom = browser.drawn(cx, "site-zoom-panel");
        assert_apart(address_bar, find, zoom);
        if address_bar == "toolbar" {
            assert!(
                zoom.top() >= find.bottom(),
                "zoom {zoom:?} sits under find {find:?}"
            );
        }
    }
}

#[gpui::test]
fn the_handoff_pill_stacks_under_find_and_zoom(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tab) = web_in(cx, "toolbar");
    open_find(&browser, cx, &tab);
    send(&browser, cx, Msg::command("zoomIn"));
    handoff_pill(&browser, &tab);
    frames(&browser, cx, 400);
    let find = browser.drawn(cx, "find-bar");
    let zoom = browser.drawn(cx, "site-zoom-panel");
    let pill = browser.drawn(cx, "handoff-pill");
    assert_apart("find and pill", find, pill);
    assert_apart("zoom and pill", zoom, pill);
    assert!(pill.top() >= zoom.bottom(), "{pill:?} under {zoom:?}");
}

#[gpui::test]
fn overlays_slide_back_up_once_the_find_bar_closes(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tab) = web_in(cx, "toolbar");
    handoff_pill(&browser, &tab);
    frames(&browser, cx, 400);
    let resting = browser.drawn(cx, "handoff-pill").top();
    open_find(&browser, cx, &tab);
    frames(&browser, cx, 400);
    let stacked = browser.drawn(cx, "handoff-pill").top();
    assert!(stacked > resting, "{stacked:?} drops below the find bar");
    browser.act(
        cx,
        Action::SetFind {
            tab: tab.clone(),
            find: FindState::default(),
        },
    );
    frames(&browser, cx, 400);
    assert_eq!(browser.drawn(cx, "handoff-pill").top(), resting);
}

fn split_pair(cx: &mut TestAppContext) -> (Browser, TabId, TabId) {
    let (browser, left) = web_in(cx, "toolbar");
    let right = browser.new_tab(cx, "https://second.example/story");
    browser.split_tabs(
        cx,
        vec![left.clone(), right.clone()],
        Orientation::Horizontal,
    );
    browser.activate_tab(cx, &left);
    browser.settle_split_motion(cx);
    (browser, left, right)
}

fn pane_find(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    browser
        .bounds(cx, "find-bar")
        .or_else(|| browser.bounds(cx, "find-bar-pane"))
        .expect("a find bar is drawn")
}

fn pill_tops_while(
    browser: &Browser,
    cx: &mut TestAppContext,
    focus: &TabId,
    for_ms: u64,
) -> Vec<Pixels> {
    browser.activate_tab(cx, focus);
    (0..for_ms / 16)
        .map(|_| {
            frames(browser, cx, 16);
            browser.drawn(cx, "handoff-pill").top()
        })
        .collect()
}

#[gpui::test]
fn a_handoff_in_the_other_pane_stacks_under_that_panes_find_bar(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, left, right) = split_pair(cx);
    open_find(&browser, cx, &right);
    handoff_pill(&browser, &right);
    browser.activate_tab(cx, &left);
    frames(&browser, cx, 400);
    let find = pane_find(&browser, cx);
    let pill = browser.drawn(cx, "handoff-pill");
    assert_apart("find and pill", find, pill);
    assert!(pill.top() >= find.bottom(), "{pill:?} under {find:?}");
}

#[gpui::test]
fn switching_panes_keeps_the_stacked_handoff_in_place(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, left, right) = split_pair(cx);
    open_find(&browser, cx, &right);
    handoff_pill(&browser, &right);
    frames(&browser, cx, 400);
    let stacked = browser.drawn(cx, "handoff-pill").top();
    for focus in [&right, &left, &right] {
        for top in pill_tops_while(&browser, cx, focus, 400) {
            assert_eq!(
                top, stacked,
                "focusing {focus} keeps the pill at {stacked:?}"
            );
        }
    }
    assert!(stacked >= pane_find(&browser, cx).bottom());
}

#[gpui::test]
fn a_find_bar_in_one_pane_leaves_the_other_panes_handoff_alone(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, left, right) = split_pair(cx);
    handoff_pill(&browser, &right);
    frames(&browser, cx, 400);
    let resting = browser.drawn(cx, "handoff-pill").top();
    open_find(&browser, cx, &left);
    for focus in [&left, &right, &left] {
        for top in pill_tops_while(&browser, cx, focus, 400) {
            assert_eq!(
                top, resting,
                "focusing {focus} leaves the pill at {resting:?}"
            );
        }
    }
}

fn window_with_alert(cx: &mut TestAppContext) -> (Browser, TabId) {
    use crate::live::{CalendarEvent, CalendarView};
    let browser = Browser::open_with(cx, |host| {
        host.stage(|data| {
            data.calendar = Some(std::sync::Arc::new(CalendarView {
                alert: Some(CalendarEvent {
                    occurrence: "standup".into(),
                    title: "Standup".into(),
                    ..CalendarEvent::default()
                }),
                ..CalendarView::default()
            }));
        });
    });
    browser.patch(cx, SettingsPatch::new().set("addressBar", "toolbar"));
    let tab = browser.new_tab(cx, "https://news.example/story");
    (browser, tab)
}

#[gpui::test]
fn a_measured_handoff_restacks_the_alert_with_motion_disabled(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (browser, tab) = window_with_alert(cx);
    browser.host.set_page_overlay(
        tab,
        PageOverlay {
            handoff: Some(HandoffCard {
                id: "tall".into(),
                site: "news.example".into(),
                reason: "Complete the verification in this tab to continue. ".repeat(5),
                hint: Some("Return to the article after verification.".into()),
                collapsed: false,
            }),
            ..Default::default()
        },
    );
    browser.redraw(cx);
    let card = browser.drawn(cx, "handoff-card");
    assert!(
        crate::scale::points(card.size.height)
            > crate::window::page_overlays::HANDOFF_CARD_ESTIMATE
    );
    browser.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    let alert = browser.drawn(cx, "meeting-alert");
    assert!(alert.top() >= card.bottom(), "{alert:?} under {card:?}");
}

#[gpui::test]
fn a_meeting_alert_in_the_page_corner_stacks_under_the_find_bar(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tab) = window_with_alert(cx);
    open_find(&browser, cx, &tab);
    frames(&browser, cx, 600);
    let find = browser.drawn(cx, "find-bar");
    let alert = browser.drawn(cx, "meeting-alert");
    assert_apart("find and alert", find, alert);
    assert!(alert.top() >= find.bottom(), "{alert:?} under {find:?}");
}

#[gpui::test]
fn the_new_tab_toast_centres_on_the_window_beside_an_open_sidebar(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, _) = web_in(cx, "sidebar");
    let sidebar = browser.drawn(cx, "sidebar");
    let opened = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some("https://opened.example/".into()),
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("a tab id");
    browser.act(
        cx,
        Action::PushToast {
            window: browser.window.clone(),
            toast: crate::popovers::toast::new_tab_toast(
                &opened,
                crate::sidebar::motion_clock::now_ms(),
            ),
        },
    );
    frames(&browser, cx, 600);
    let toast = browser.drawn(cx, "new-tab-toast");
    assert!(
        (centre_x(toast) - window_centre(&browser, cx)).abs() < 1.0,
        "{toast:?} centres on the window"
    );
    assert!(
        toast.left() > sidebar.right(),
        "{toast:?} clears {sidebar:?}"
    );
}

#[gpui::test]
fn the_agent_pill_centres_on_the_window_beside_an_open_sidebar(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Claude Code".into(),
                    app: None,
                    title: None,
                }),
                hidden: false,
            });
        });
    });
    browser.patch(cx, SettingsPatch::new().set("addressBar", "sidebar"));
    frames(&browser, cx, 600);
    let sidebar = browser.drawn(cx, "sidebar");
    let shell = browser.drawn(cx, "control-pill-stop");
    let page = browser
        .view(cx, |view| view.chrome_layout().map(|layout| layout.page()))
        .expect("a laid out window");
    let window = window_centre(&browser, cx);
    let page_centre = page.x + page.w / 2.0;
    assert!(
        page_centre - window > 40.0,
        "the sidebar pushes the page right"
    );
    assert!(
        (centre_x(shell) - window).abs() < (centre_x(shell) - page_centre).abs(),
        "{shell:?} sits nearer the window centre {window} than the page centre {page_centre}"
    );
    assert!(shell.left() > sidebar.right());
}
