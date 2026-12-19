use ardia_state::windows::Popover;
use gpui::TestAppContext;

use super::support::{Browser, SteppedClock, apply_settings_and_redraw, popover, send_and_park};
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::native_popover::PopoverEvent;

fn shown(browser: &Browser) -> Vec<serde_json::Value> {
    browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::ShowPopover(json) => serde_json::from_str(&json).ok(),
            _ => None,
        })
        .collect()
}

fn closes(browser: &Browser) -> usize {
    browser
        .host
        .calls()
        .into_iter()
        .filter(|call| matches!(call, HostCall::ClosePopover))
        .count()
}

fn open_site_controls(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    browser.host.set_native_popovers(true);
    toggle_site_controls(&browser, cx);
    browser
}

fn toggle_site_controls(browser: &Browser, cx: &mut TestAppContext) {
    send_and_park(browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.redraw(cx);
}

#[gpui::test]
fn site_controls_open_as_a_native_popover(cx: &mut TestAppContext) {
    let browser = open_site_controls(cx);
    let all = shown(&browser);
    assert_eq!(all.len(), 1);
    let panel = &all[0];
    assert_eq!(panel["kind"], "site");
    let style = &panel["style"];
    assert_eq!(style["width"], crate::site::parts::SITE_PANEL_WIDTH);
    assert_eq!(
        style["controlRadius"],
        ardia_theme::tokens::radius::control()
    );
    assert_eq!(style["rowRadius"], ardia_theme::layout::panel::row_radius());
    assert_ne!(style["tileFill"], style["tileHover"]);
    assert!(
        panel["body"]["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .any(|action| action["id"] == "site-copy")
    );
    assert!(panel["body"]["rows"].is_array());
    assert_eq!(panel["body"]["chip"]["id"], "site-connection");
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
    assert_eq!(browser.bounds(cx, "site-controls"), None);
}

#[gpui::test]
fn a_native_press_runs_its_messages_and_closes_the_popover(cx: &mut TestAppContext) {
    let browser = open_site_controls(cx);
    browser
        .host
        .popover_event(PopoverEvent::Press("site-copy".to_owned()));
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(popover(&browser), None);
    assert_eq!(closes(&browser), 1);
}

#[gpui::test]
fn a_native_menu_press_asks_for_the_native_menu(cx: &mut TestAppContext) {
    let browser = open_site_controls(cx);
    browser.host.set_menu_pick(Some(None));
    browser
        .host
        .popover_event(PopoverEvent::Press("site-more".to_owned()));
    cx.run_until_parked();
    browser.redraw(cx);
    cx.run_until_parked();
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::ShowMenu(items) if !items.is_empty()))
    );
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
}

#[gpui::test]
fn dismissing_the_native_popover_closes_it_and_ignores_the_button_click_that_did_it(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = open_site_controls(cx);
    browser.host.popover_event(PopoverEvent::Closed);
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(popover(&browser), None);
    toggle_site_controls(&browser, cx);
    assert_eq!(popover(&browser), None);
    toggle_site_controls(&browser, cx);
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
    assert_eq!(shown(&browser).len(), 2);
}

#[gpui::test]
fn downloads_open_as_a_native_popover(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.host.set_native_popovers(true);
    browser.set_popover(cx, Some(Popover::Downloads));
    cx.run_until_parked();
    browser.redraw(cx);
    let all = shown(&browser);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["kind"], "downloads");
    let style = &all[0]["style"];
    assert_eq!(style["buttonSide"], crate::popovers::downloads::ROW_BUTTON);
    assert_eq!(
        style["buttonRadius"],
        crate::popovers::downloads::action_radius()
    );
    assert_eq!(style["downloadHeight"], crate::popovers::downloads::ROW);
    assert_eq!(
        style["footerRadius"],
        ardia_theme::layout::panel::footer_radius()
    );
    assert_eq!(all[0]["body"]["all"], "downloads-all");
    assert_eq!(browser.bounds(cx, "downloads-popover"), None);
    browser
        .host
        .popover_event(PopoverEvent::Press("downloads-all".to_owned()));
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(popover(&browser), None);
}

#[gpui::test]
fn each_open_popover_has_one_renderer_across_every_host_transition(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for (kind, selector) in [
        (Popover::Downloads, "downloads-popover"),
        (Popover::SiteControls, "site-controls"),
    ] {
        let browser = Browser::open(cx);
        browser.new_tab(cx, "https://example.com/");
        browser.set_popover(cx, Some(kind.clone()));
        browser.redraw(cx);
        for (before, after) in [(false, false), (false, true), (true, true), (true, false)] {
            crate::sidebar::motion_clock::advance(super::support::CLICK_REACH);
            browser.redraw(cx);
            let opened = shown(&browser).len();
            let closed = closes(&browser);
            browser.host.set_native_popovers(after);
            browser.redraw(cx);
            assert_eq!(popover(&browser).as_ref(), Some(&kind));
            assert_eq!(
                shown(&browser).len() - opened,
                usize::from(!before && after)
            );
            assert_eq!(closes(&browser) - closed, usize::from(before && !after));
            assert_eq!(browser.bounds(cx, selector).is_some(), !after, "{kind:?}");
            if kind == Popover::Downloads {
                let opacity = browser.update(cx, |view, _, _| {
                    view.downloads_motion
                        .appear(crate::sidebar::motion_clock::now())
                });
                assert_eq!(opacity, if after { 0.0 } else { 1.0 });
            }
        }
        browser.set_popover(cx, None);
        browser.redraw(cx);
        assert!(browser.bounds(cx, selector).is_some());
        crate::sidebar::motion_clock::advance(super::support::CLICK_REACH);
        browser.redraw(cx);
        assert!(browser.bounds(cx, selector).is_none());
    }
}

#[gpui::test]
fn downloads_wait_for_their_owner_while_little_ardia_is_key(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.host.set_native_popovers(true);
    let little = browser
        .host
        .open_window(
            ardia_state::windows::WindowKind::LittleArdia,
            Some("https://example.com/"),
        )
        .expect("Little Ardia");
    browser.visual(cx).deactivate_window();
    browser.act(cx, ardia_state::Action::FocusWindow { window: little });
    browser.set_popover(cx, Some(Popover::Downloads));
    browser.redraw(cx);
    assert!(shown(&browser).is_empty());
    assert_eq!(popover(&browser), Some(Popover::Downloads));

    browser.update(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(shown(&browser).len(), 1);
    browser.visual(cx).deactivate_window();
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(closes(&browser), 0);
    assert_eq!(shown(&browser).len(), 1);
}

#[gpui::test]
fn the_built_in_panels_stay_when_the_host_has_no_native_popovers(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    toggle_site_controls(&browser, cx);
    cx.executor().advance_clock(super::support::CLICK_REACH);
    browser.redraw(cx);
    assert!(shown(&browser).is_empty());
    assert!(browser.bounds(cx, "site-controls").is_some());
}

#[gpui::test]
fn both_native_popovers_follow_the_interface_style(cx: &mut TestAppContext) {
    use ardia_state::settings::SettingsPatch;

    let available = crate::look::liquid_glass_available();
    for (style, glass) in [("glass", true), ("classic", false)] {
        for (panel, kind) in [
            (Popover::SiteControls, "site"),
            (Popover::Downloads, "downloads"),
        ] {
            let browser = Browser::open(cx);
            browser.new_tab(cx, "https://example.com/");
            browser.host.set_native_popovers(true);
            crate::look::note_liquid_glass_available(true);
            apply_settings_and_redraw(
                &browser,
                cx,
                SettingsPatch::new().set("interfaceStyle", style),
            );
            browser.act(
                cx,
                ardia_state::Action::SetPopover {
                    window: browser.window.clone(),
                    popover: Some(panel),
                },
            );
            cx.run_until_parked();
            browser.redraw(cx);
            let all = shown(&browser);
            assert_eq!(all.len(), 1);
            assert_eq!(all[0]["kind"], kind);
            assert_eq!(all[0]["glass"], glass, "{style} {kind}");
        }
    }
    crate::look::note_liquid_glass_available(available);
}

fn anchor_of(browser: &Browser) -> gpui::Bounds<gpui::Pixels> {
    let all = shown(browser);
    let anchor = &all[0]["anchor"];
    let value = |index: usize| gpui::px(anchor[index].as_f64().expect("anchor") as f32);
    gpui::Bounds::new(
        gpui::point(value(0), value(1)),
        gpui::size(value(2), value(3)),
    )
}

fn open_with_visible_buttons(cx: &mut TestAppContext, bar: &str, scale: f64) -> Browser {
    use ardia_state::settings::SettingsPatch;

    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    browser.host.set_native_popovers(true);
    apply_settings_and_redraw(
        &browser,
        cx,
        SettingsPatch::new()
            .set("addressBar", bar)
            .set("addressBarButtons", "always")
            .set("interfaceScale", scale),
    );
    browser.redraw(cx);
    browser
}

fn assert_close(anchor: gpui::Bounds<gpui::Pixels>, button: gpui::Bounds<gpui::Pixels>) {
    let close = |a: gpui::Pixels, b: gpui::Pixels| (f32::from(a) - f32::from(b)).abs() <= 1.0;
    assert!(close(anchor.left(), button.left()), "{anchor:?} {button:?}");
    assert!(close(anchor.top(), button.top()), "{anchor:?} {button:?}");
    assert!(
        close(anchor.right(), button.right()),
        "{anchor:?} {button:?}"
    );
    assert!(
        close(anchor.bottom(), button.bottom()),
        "{anchor:?} {button:?}"
    );
}

#[gpui::test]
fn a_sidebar_address_bar_anchors_the_native_popover_on_its_button(cx: &mut TestAppContext) {
    let browser = open_with_visible_buttons(cx, "sidebar", 1.5);
    let button = browser
        .bounds(cx, "field-site-trailing")
        .or_else(|| browser.bounds(cx, "field-site"))
        .expect("site button");
    toggle_site_controls(&browser, cx);
    assert_close(anchor_of(&browser), button);
}

#[gpui::test]
fn a_toolbar_address_bar_anchors_the_native_popover_on_its_button(cx: &mut TestAppContext) {
    let browser = open_with_visible_buttons(cx, "toolbar", 1.5);
    let button = browser.drawn(cx, "url-site-controls");
    toggle_site_controls(&browser, cx);
    assert_close(anchor_of(&browser), button);
}

#[gpui::test]
fn the_native_popover_stays_open_while_its_window_holds_key(cx: &mut TestAppContext) {
    let browser = open_site_controls(cx);
    gpui::VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
    assert_eq!(closes(&browser), 0);
}

fn popover_rows(json: &serde_json::Value) -> Vec<(String, bool)> {
    json["body"]["items"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            (
                row["id"].as_str().expect("id").to_owned(),
                row["exists"].as_bool().expect("exists"),
            )
        })
        .collect()
}

#[gpui::test]
fn the_native_downloads_popover_opens_without_waiting_for_the_disk_and_updates_when_it_answers(
    cx: &mut TestAppContext,
) {
    let dir = std::env::temp_dir().join(format!("ardia-native-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("report.pdf");
    std::fs::write(&path, b"x").expect("the file");
    let identity = ardia_state::downloads::FileIdentity::of(path.to_str().unwrap()).unwrap();
    let browser = Browser::open(cx);
    browser.host.set_native_popovers(true);
    browser.upsert_download(
        cx,
        ardia_state::downloads::Download {
            id: ardia_state::DownloadId::new("report"),
            url: "https://files.example/report.pdf".into(),
            filename: "report.pdf".into(),
            path: path.to_string_lossy().into_owned(),
            state: ardia_state::downloads::DownloadState::Finished,
            failure_reason: None,
            paused: false,
            dangerous: None,
            received: 10.0,
            total: 10.0,
            speed: 0.0,
            mime_type: String::new(),
            profile: None,
            off_the_record: None,
            staging: None,
            start_time: Some(1_000.0),
            file: Some(identity),
            extra: Default::default(),
        },
    );
    browser.redraw(cx);
    std::fs::remove_file(&path).expect("the file goes");
    browser.set_popover(cx, Some(Popover::Downloads));
    browser.redraw(cx);
    let opened = shown(&browser);
    assert_eq!(opened.len(), 1);
    assert_eq!(
        opened[0]["body"]["items"][0]["identity"],
        serde_json::to_string(&identity).unwrap(),
        "the native drag must recheck the file recorded at download time"
    );
    assert_eq!(
        popover_rows(&opened[0]),
        [("report".to_owned(), true)],
        "the popover opens on what it already knew instead of probing the disk first"
    );
    let updated: Vec<serde_json::Value> = browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::UpdatePopover(json) => serde_json::from_str(&json).ok(),
            _ => None,
        })
        .collect();
    assert_eq!(
        updated.last().map(popover_rows),
        Some(vec![("report".to_owned(), false)]),
        "the open popover strikes the file through once the background probe answers"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
