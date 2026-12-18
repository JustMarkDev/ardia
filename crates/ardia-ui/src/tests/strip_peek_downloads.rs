use std::time::Instant;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use gpui::{Modifiers, TestAppContext, point, px};

use super::support::Browser;
use crate::mock::HostCall;
use crate::sidebar::tab_strip::{PEEK_CLOSE_DEBOUNCE, PEEK_IN, with_peek};

fn finished_download() -> ardia_state::downloads::Download {
    ardia_state::downloads::Download {
        id: ardia_state::DownloadId::new("sample-1"),
        url: "https://files.example/sample.pdf".into(),
        filename: "sample.pdf".into(),
        path: "/tmp/sample.pdf".into(),
        state: ardia_state::downloads::DownloadState::Finished,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 13.0,
        total: 13.0,
        speed: 0.0,
        mime_type: "application/pdf".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    }
}

fn native_anchor(browser: &Browser) -> Option<[f32; 4]> {
    browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::ShowPopover(json) => serde_json::from_str::<serde_json::Value>(&json).ok(),
            _ => None,
        })
        .next_back()
        .map(|json| std::array::from_fn(|i| json["anchor"][i].as_f64().unwrap_or(f64::NAN) as f32))
}

fn peek_out(browser: &Browser) -> bool {
    with_peek(&browser.window, |peek| peek.out)
}

#[gpui::test]
fn downloads_opened_from_the_peeked_strip_point_at_its_button_and_hold_the_peek(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.patch(cx, SettingsPatch::new().set("autoHideTabs", true));
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.upsert_download(cx, finished_download());
    browser.host.set_native_popovers(true);
    browser.redraw(cx);
    browser
        .visual(cx)
        .simulate_mouse_move(point(px(200.0), px(2.0)), None, Modifiers::none());
    with_peek(&browser.window, |peek| {
        assert!(peek.out, "hovering the top edge peeks the hidden strip");
        peek.moved_at = Some(Instant::now() - PEEK_IN);
    });
    browser.redraw(cx);
    let button = browser.drawn(cx, "downloads-button");

    browser.set_popover(cx, Some(Popover::Downloads));
    cx.run_until_parked();
    browser.redraw(cx);
    let anchor = native_anchor(&browser).expect("Downloads opens as a native popover");
    let drawn = [
        f32::from(button.origin.x),
        f32::from(button.origin.y),
        f32::from(button.size.width),
        f32::from(button.size.height),
    ];
    assert!(
        anchor.iter().zip(drawn).all(|(a, b)| (a - b).abs() <= 1.0),
        "the popover's arrow anchors on the peeked strip's Downloads button: anchor {anchor:?}, button {drawn:?}"
    );

    browser.visual(cx).simulate_event(gpui::MouseExitEvent {
        position: point(px(1100.0), px(-4.0)),
        ..Default::default()
    });
    with_peek(&browser.window, |peek| {
        if peek.leave_at.is_some() {
            peek.leave_at = Some(Instant::now() - PEEK_CLOSE_DEBOUNCE);
        }
    });
    browser.redraw(cx);
    browser.redraw(cx);
    assert!(
        peek_out(&browser),
        "the strip stays peeked while the pointer is in the Downloads popover"
    );
    assert!(browser.bounds(cx, "strip-peek").is_some());

    browser
        .visual(cx)
        .simulate_mouse_move(point(px(400.0), px(400.0)), None, Modifiers::none());
    browser.set_popover(cx, None);
    cx.run_until_parked();
    browser.redraw(cx);
    with_peek(&browser.window, |peek| {
        assert!(
            peek.leave_at.is_some(),
            "closing Downloads with the pointer away lets the strip leave"
        );
    });
}
