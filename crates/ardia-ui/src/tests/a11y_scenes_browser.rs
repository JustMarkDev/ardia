use std::sync::Arc;

use ardia_state::ntp_extras::{NtpExtras, RELEASE_NOTES, TelemetryChoice};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab};
use gpui::accesskit::{Action as A11yAction, Role};
use gpui::{AnyWindowHandle, TestAppContext, point, px};

use super::a11y_scenes::{Node, frames, titled, tree};
use super::support::{AnyWindow, Browser, SteppedClock};
use crate::{OpenWindowTarget, UiHost, open_browser_window};

pub(super) fn press(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    role: Role,
    label: &str,
) -> bool {
    window.with_view(cx, |_, window, _| window.activate_a11y_for_tests());
    cx.run_until_parked();
    window.with_view(cx, |_, window, cx| {
        window.refresh();
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let node = window
        .with_view(cx, |_, window, _| window.a11y_tree_for_tests())
        .and_then(|update| {
            update
                .nodes
                .iter()
                .find(|(_, data)| data.role() == role && data.label() == Some(label))
                .map(|(id, _)| *id)
        });
    let Some(node) = node else {
        return false;
    };
    window.with_view(cx, |_, window, cx| {
        window.perform_a11y_action_for_tests(node, A11yAction::Click, cx)
    });
    cx.run_until_parked();
    true
}

fn address_in_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
    );
}

pub fn frozen_page(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let shown = browser.active();
    browser.patch(cx, SettingsPatch::new().set("shareTabsAcrossWindows", true));
    let second = browser
        .host
        .open_window(WindowKind::Main, None)
        .expect("a second window");
    cx.run_until_parked();
    let state = browser.state();
    let family = state
        .tab(shown.as_str())
        .map(|tab| tab.pin_key().to_owned())
        .unwrap_or_else(|| shown.as_str().to_owned());
    let copy = state
        .tabs
        .values()
        .find(|tab| tab.window_id == second && tab.id != shown && tab.pin_key() == family)
        .map(|tab| tab.id.clone());
    if let Some(copy) = copy {
        browser.activate_tab(cx, &copy);
    }
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let other = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: second,
                    background: true,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the second window opens");
    cx.run_until_parked();
    browser.redraw(cx);
    frames(&browser, cx, 200);
    let mut nodes = tree(cx, browser.handle.into());
    nodes.extend(tree(cx, other));
    nodes
}

pub fn share_permission(cx: &mut TestAppContext) -> Vec<Node> {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://meet.example/room");
    browser.host.set_display_request(
        &tab,
        crate::media::share::DisplayRequest {
            id: "req-permission".into(),
            origin: "https://meet.example".into(),
            frame_origin: "https://meet.example".into(),
            audio: None,
            controller: false,
        },
    );
    browser.redraw(cx);
    press(cx, browser.handle.into(), Role::RadioButton, "Windows");
    browser.redraw(cx);
    tree(cx, browser.handle.into())
}

pub(super) fn ntp_with(cx: &mut TestAppContext, extras: NtpExtras) -> Browser {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| staged.ntp_extras = Some(extras))
    });
    browser.keys(cx, "cmd-t");
    frames(&browser, cx, 900);
    browser
}

pub fn telemetry_ask(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = ntp_with(
        cx,
        NtpExtras {
            check_in: false,
            telemetry: TelemetryChoice {
                sharing: false,
                decided: false,
                ask_done: false,
            },
            existing_user: true,
            release_notes: None,
        },
    );
    tree(cx, browser.handle.into())
}

pub fn release_notes_open(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = ntp_with(
        cx,
        NtpExtras {
            check_in: false,
            telemetry: TelemetryChoice {
                sharing: false,
                decided: true,
                ask_done: true,
            },
            existing_user: true,
            release_notes: RELEASE_NOTES.first(),
        },
    );
    press(
        cx,
        browser.handle.into(),
        Role::Button,
        "What's new in Ardia",
    );
    frames(&browser, cx, 800);
    tree(cx, browser.handle.into())
}

pub fn loading_pill(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    address_in_sidebar(&browser, cx);
    let tab = titled(&browser, cx, "https://slow.example/page", "Slow Page");
    browser.keys(cx, "cmd-s");
    browser.activate_tab(cx, &tab);
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: ardia_state::PageUpdate {
                loading: Some(true),
                ..Default::default()
            },
        },
    );
    browser.redraw(cx);
    frames(
        &browser,
        cx,
        crate::window::page_overlays::LOADING_SHOW_AFTER.as_millis() as u64 + 450,
    );
    tree(cx, browser.handle.into())
}

pub fn selected_pill(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    for i in 0..200 {
        browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: NewTab {
                    url: Some(format!("https://row{i}.test/")),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a tab");
    }
    let chosen = browser.new_tab(cx, "https://chosen.test/");
    browser.activate_tab(cx, &chosen);
    browser.redraw(cx);
    browser.settle_rows(cx);
    let list = browser.drawn(cx, "sidebar-list");
    let mut visual = browser.visual(cx);
    for _ in 0..4 {
        visual.simulate_event(gpui::ScrollEvent {
            position: list.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-1500.))),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    let mut visual = browser.visual(cx);
    for _ in 0..2 {
        visual.simulate_event(gpui::ScrollEvent {
            position: list.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(1500.))),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    frames(&browser, cx, crate::sidebar::selected_pill::SETTLE_MS + 300);
    tree(cx, browser.handle.into())
}

pub fn profile_dots(cx: &mut TestAppContext) -> Vec<Node> {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    browser.redraw(cx);
    frames(&browser, cx, 200);
    tree(cx, browser.handle.into())
}
