use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, SteppedClock, tab_selector as selector, top_strip};
use crate::sidebar::{motion_clock, strip_motion};

fn hover(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn title_and_close(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
) -> (Bounds<Pixels>, Option<Bounds<Pixels>>) {
    let title = browser
        .bounds(cx, selector("strip-title", tab))
        .expect("the chip's title");
    (title, browser.bounds(cx, selector("strip-close", tab)))
}

#[gpui::test]
fn interrupted_close_drops_the_sliding_strip_chip_at_once(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = top_strip(cx);
    let b = browser.new_tab(cx, "https://b.test/");
    let c = browser.new_tab(cx, "https://c.test/");
    let d = browser.new_tab(cx, "https://d.test/");
    browser.act(cx, Action::ActivateTab { tab: c.clone() });
    browser.redraw(cx);
    motion_clock::advance(strip_motion::SLIDE);
    browser.redraw(cx);

    let chip = |cx: &mut TestAppContext, tab: &TabId| {
        browser
            .bounds(cx, selector("strip-tab", tab))
            .expect("chip")
    };
    let center = chip(cx, &b).center();
    hover(&browser, cx, center);
    browser.settle_strip(cx);
    browser.click(cx, selector("strip-close", &b));
    browser.redraw(cx);
    motion_clock::advance(strip_motion::SLIDE / 2);
    browser.redraw(cx);
    let neighbor = chip(cx, &d);
    assert_eq!(browser.active(), c);
    strip_motion::with(&browser.window, |m| {
        assert!(m.offset(c.as_str(), motion_clock::now()) > 1.0);
    });
    browser.keys(cx, "cmd-w");
    browser.redraw(cx);
    assert_eq!(chip(cx, &d).left(), neighbor.left());
    assert!(browser.bounds(cx, selector("strip-tab", &c)).is_none());
    strip_motion::with(&browser.window, |m| {
        assert!(m.offset(d.as_str(), motion_clock::now()) > 1.0);
    });
    motion_clock::advance(strip_motion::SLIDE);
    browser.redraw(cx);
    strip_motion::with(&browser.window, |m| {
        assert!(!m.structural_running(motion_clock::now()));
    });
    assert!(chip(cx, &d).left() < neighbor.left());
}

#[gpui::test]
fn a_hovered_strip_tab_clips_its_title_before_the_close_button(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let tab = browser.new_tab(
        cx,
        "https://example.org/a-page-with-a-title-long-enough-to-clip",
    );
    let other = browser.new_tab(cx, "https://example.net/");
    for shown in [tab, other] {
        let chip = browser
            .bounds(cx, selector("strip-tab", &shown))
            .expect("the strip chip");
        let (resting, resting_close) = title_and_close(&browser, cx, &shown);
        hover(&browser, cx, chip.center());
        let (title, close) = title_and_close(&browser, cx, &shown);
        let close = close.expect("the hovered chip shows its close button");
        assert!(
            title.right() <= close.left(),
            "the title's clip edge {:?} runs under the close button at {:?}",
            title.right(),
            close.left()
        );
        assert_eq!(
            resting.right() - title.right(),
            close.size.width,
            "hovering gives the close button its own room"
        );
        assert!(
            resting_close.is_none(),
            "the close button waits for the pointer"
        );
        hover(&browser, cx, point(px(1.), px(400.)));
        let (back, close) = title_and_close(&browser, cx, &shown);
        assert!(close.is_none(), "leaving hides the close button");
        assert_eq!(back, resting, "leaving gives the title its room back");
    }
}

#[gpui::test]
fn a_double_click_that_selects_a_strip_tab_does_not_close_it(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let _clock = SteppedClock::start();
    let first = browser.new_tab(cx, "https://example.org/first");
    let second = browser.new_tab(cx, "https://example.net/second");
    browser.settle_strip(cx);
    assert_eq!(browser.active(), second);
    let chip = browser
        .bounds(cx, selector("strip-tab", &first))
        .expect("the strip chip");
    hover(&browser, cx, chip.center());
    let (_, close) = title_and_close(&browser, cx, &first);
    let at = close
        .expect("the hovered chip shows its close button")
        .center();
    hover(&browser, cx, point(px(1.), px(400.)));
    assert!(title_and_close(&browser, cx, &first).1.is_none());
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.active(), first, "the first click selects the tab");
    hover(&browser, cx, at);
    let close = title_and_close(&browser, cx, &first)
        .1
        .expect("the close button now sits under the pointer");
    assert!(close.contains(&at));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    assert!(
        browser.state().tab(first.as_str()).is_some(),
        "the second click of the double click closed the tab it selected"
    );
    let other = browser
        .bounds(cx, selector("strip-tab", &second))
        .expect("the other chip");
    hover(&browser, cx, other.center());
    let close = title_and_close(&browser, cx, &second)
        .1
        .expect("the other chip's close button");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(close.center(), Modifiers::none());
    visual.run_until_parked();
    assert!(
        browser.state().tab(second.as_str()).is_none(),
        "a close click that follows no selecting press still closes"
    );
}

#[gpui::test]
fn the_selected_strip_tab_meets_its_feet_on_one_device_pixel_at_every_interface_size(
    cx: &mut TestAppContext,
) {
    let browser = top_strip(cx);
    let tabs: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://seam{i}.example/")))
        .collect();
    for percent in (80..=150).step_by(5) {
        let scale = f64::from(percent) / 100.0;
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("interfaceScale", serde_json::json!(scale)),
                from_sync: false,
            },
        );
        for tab in &tabs {
            browser.act(cx, Action::ActivateTab { tab: tab.clone() });
            browser.redraw(cx);
            let mut drawn = |name: &'static str| {
                browser
                    .bounds(cx, name)
                    .unwrap_or_else(|| panic!("{name} is drawn at {scale}"))
            };
            let body = drawn("strip-selected-body");
            let left = drawn("strip-selected-foot:left");
            let right = drawn("strip-selected-foot:right");
            assert_eq!(
                (left.right(), body.right(), left.bottom(), right.bottom()),
                (body.left(), right.left(), body.bottom(), body.bottom()),
                "the feet meet the body at {scale} with the chip at {:?}",
                body.left()
            );
        }
    }
}

#[gpui::test]
fn the_first_selected_strip_tab_lands_its_foot_past_the_cards_corner(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let first = browser.new_tab(cx, "https://first.example/");
    browser.new_tab(cx, "https://second.example/");
    for full_screen in [false, true] {
        if full_screen {
            browser
                .handle
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .expect("the window is open");
            cx.run_until_parked();
            browser.redraw(cx);
            assert!(
                browser
                    .state()
                    .window(browser.window.as_str())
                    .is_some_and(|w| w.is_full_screen()),
                "the window didn't enter full screen"
            );
        }
        for frame in [0, 4, 9, 12] {
            for scale in [0.8, 1.0, 1.5] {
                for minimalism in [false, true] {
                    for zero_in_full_screen in [false, true] {
                        browser.act(
                            cx,
                            Action::UpdateSettings {
                                patch: SettingsPatch::new()
                                    .set("pageFrame", serde_json::json!(frame))
                                    .set("interfaceScale", serde_json::json!(scale))
                                    .set("minimalismMode", serde_json::json!(minimalism))
                                    .set(
                                        "pageFrameZeroInFullScreen",
                                        serde_json::json!(zero_in_full_screen),
                                    ),
                                from_sync: false,
                            },
                        );
                        let leading = browser
                            .state()
                            .view_tabs(browser.window.as_str(), None)
                            .first()
                            .map(|t| t.id.clone())
                            .unwrap_or_else(|| first.clone());
                        browser.act(cx, Action::ActivateTab { tab: leading });
                        browser.redraw(cx);
                        let config = format!(
                            "full screen {full_screen}, frame {frame}, scale {scale}, minimalism {minimalism}, no frame in full screen {zero_in_full_screen}"
                        );
                        let card = browser
                            .bounds(cx, "content-card")
                            .unwrap_or_else(|| panic!("the content card with {config}"));
                        let foot = browser
                            .bounds(cx, "strip-selected-foot:left")
                            .unwrap_or_else(|| {
                                panic!("the selected tab's left foot with {config}")
                            });
                        let radius = browser.view(cx, |view| {
                            view.chrome_layout().expect("laid out").frame.radius
                        });
                        let corner_end = card.left() + px(radius * crate::scale::current());
                        assert!(
                            foot.left() >= corner_end - px(0.5),
                            "{config}: the foot starts at {:?}, inside the card's corner that ends at {:?}",
                            foot.left(),
                            corner_end
                        );
                    }
                }
            }
        }
    }
}
