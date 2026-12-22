use std::sync::Arc;

use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::{Popover, WindowKind};
use gpui::{TestAppContext, VisualTestContext};

use super::support::settings_window;
use super::support::{AnyWindow, Browser, OpenWindow};
use crate::host_data::{
    CastDevice, CastDeviceKind, CastDeviceState, CastPanel, ExtensionItem, ExtensionPopupView,
    StageState, SyncFolderState, SyncStatus,
};
use crate::import::ImportWindowView;
use crate::mock::{HostCall, MockUiHost};
use crate::msg::{MenuTarget, Msg};
use crate::settings::SettingsWindowView;
use crate::settings::rows::Pane;
use crate::{UiHost, bind_global_keybindings, open_import_window};

fn extension(id: &str, name: &str, pinned: bool) -> ExtensionItem {
    ExtensionItem {
        id: id.into(),
        name: name.into(),
        enabled: true,
        pinned,
        pinned_index: pinned.then_some(0),
        has_action: true,
        ..ExtensionItem::default()
    }
}

fn show(browser: &Browser, cx: &mut TestAppContext, popover: Option<Popover>) {
    browser.act(
        cx,
        Action::SetPopover {
            window: browser.window.clone(),
            popover,
        },
    );
    browser.redraw(cx);
}

fn menu(browser: &Browser, cx: &mut TestAppContext, target: MenuTarget) {
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::Menu(Some((target, gpui::point(gpui::px(400.), gpui::px(60.))))),
            window,
            cx,
        )
    });
    browser.redraw(cx);
}

fn cast_panel(tab: &ardia_state::TabId, devices: Vec<CastDevice>) -> CastPanel {
    CastPanel {
        tab: Some(tab.clone()),
        dialog_id: 7,
        header: String::new(),
        devices,
        permission_rejected: false,
        screen: false,
    }
}

fn sink(id: &str, modes: i32) -> CastDevice {
    CastDevice {
        id: id.into(),
        name: id.to_uppercase(),
        kind: CastDeviceKind::Tv,
        modes,
        ..CastDevice::default()
    }
}

#[gpui::test]
fn new_tab_extension_buttons_and_menu_rows_run_on_the_blank_tab(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_extensions(vec![
            extension("a", "Alpha", true),
            extension("b", "Bravo", false),
        ]);
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("addressBar", "sidebar")
                .set("addressBarButtons", "always"),
            from_sync: false,
        });
    });
    let tab = browser.new_tab(cx, "");
    browser.click(cx, "toolbar-action:a");
    menu(&browser, cx, MenuTarget::Extensions);
    browser.click(cx, "menu-extension:b");
    for id in ["a", "b"] {
        assert!(browser.host.calls().contains(&HostCall::Extension {
            tab: tab.clone(),
            extension: id.into(),
        }));
    }
}

#[gpui::test]
fn the_extensions_menu_shows_logos_and_keeps_extension_order(cx: &mut TestAppContext) {
    let logo = |color: &str| {
        crate::primitives::favicon::encoded_data_uri(&format!(
            "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><circle cx='4' cy='4' r='4' fill='{color}'/></svg>"
        )).expect("extension icon")
    };
    let blue = logo("blue");
    let red = logo("red");
    let browser = Browser::open_with(cx, |host| {
        let mut bravo = extension("b", "Bravo", false);
        bravo.icon = Some(blue.clone());
        let mut alpha = extension("a", "Alpha", true);
        alpha.icon = Some(red.clone());
        host.set_extensions(vec![
            bravo,
            alpha,
            extension("c", "Charlie", true),
            extension("d", "Delta", true),
            extension("e", "Echo", true),
        ]);
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("addressBar", "sidebar")
                .set("sidebarWidth", 188)
                .set("addressBarButtons", "always"),
            from_sync: false,
        });
    });
    let puzzle = browser.drawn(cx, "toolbar-extensions");
    browser.click(cx, "toolbar-extensions");
    let bravo = browser.drawn(cx, "menu-extension:b");
    let alpha = browser.drawn(cx, "menu-extension:a");
    assert!(
        bravo.origin.y < alpha.origin.y,
        "the menu keeps the extension order"
    );
    let unpinned = browser.drawn(cx, "menu-extension:b:image");
    let pinned = browser.drawn(cx, "menu-extension:a:image");
    assert_eq!(unpinned.origin.x, pinned.origin.x);
    assert!(browser.bounds(cx, "menu-extension:c:image").is_none());
    let [bravo, alpha, charlie] = [
        "menu-extension:b:title",
        "menu-extension:a:title",
        "menu-extension:c:title",
    ]
    .map(|key| browser.drawn(cx, key));
    assert!(alpha.left() > pinned.right());
    assert_eq!(bravo.left(), alpha.left());
    assert_eq!(charlie.left(), alpha.left());
    assert!(
        alpha.right() < bravo.right(),
        "only pinned rows reserve space for a trailing pin"
    );
    assert_eq!(alpha.right(), charlie.right());
    assert!(browser.bounds(cx, "menu-manage").is_some());
    assert!(browser.bounds(cx, "menu-add").is_some());
    let tab = browser.active();
    browser.click(cx, "menu-extension:a");
    let anchor = browser.host.take_extension_anchor().expect("menu anchor");
    assert!((anchor.x + anchor.w - f32::from(puzzle.right())).abs() < 1.0);
    assert!((anchor.y + anchor.h - f32::from(puzzle.bottom())).abs() < 1.0);
    assert!(browser.host.calls().contains(&HostCall::Extension {
        tab,
        extension: "a".into(),
    }));
    assert!(
        browser.view(cx, |view| view.ui().menu.is_none()),
        "choosing closes the menu"
    );
    browser.host.set_menu_pick(Some(None));
    browser.click(cx, "toolbar-extensions");
    let items = browser
        .host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::ShowMenu(items) => Some(items),
            _ => None,
        })
        .expect("native extensions menu");
    assert_eq!(items[0].image.as_ref(), Some(&blue));
    assert!(items[0].state_symbol.is_none());
    assert_eq!(items[1].image.as_ref(), Some(&red));
    assert_eq!(items[1].state_symbol, Some("pin.fill"));
    assert!(items[2].image.is_none());
    assert_eq!(items[2].symbol.as_deref(), Some("puzzlepiece.extension"));
}

#[gpui::test]
fn an_extensions_own_menu_pins_and_unpins_it(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_extensions(vec![ExtensionItem {
            options_url: Some("chrome-extension://a/options.html".into()),
            may_modify: true,
            ..extension("a", "Alpha", true)
        }])
    });
    menu(&browser, cx, MenuTarget::Extension("a".into()));
    assert!(browser.bounds(cx, "menu-options").is_some());
    assert!(browser.bounds(cx, "menu-manage").is_some());
    assert!(browser.bounds(cx, "menu-remove").is_some());
    browser.click(cx, "menu-pin");
    assert!(browser.host.calls().contains(&HostCall::PinExtension {
        window: browser.window.clone(),
        extension: "a".into(),
        pinned: false,
    }));
}

#[gpui::test]
fn an_extension_popup_cuts_no_page_hole_until_it_is_sized_and_shown(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    let popup = |sized| ExtensionPopupView {
        extension_id: "a".into(),
        anchor: None,
        name: "Alpha".into(),
        view: None,
        size: (400.0, 300.0),
        content_scale: None,
        sized,
    };
    browser.redraw(cx);
    cx.run_until_parked();
    assert!(browser.host.measured_page_holes().is_empty());
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup(false)));
    browser.redraw(cx);
    cx.run_until_parked();
    assert!(
        browser.bounds(cx, "extension-popup").is_some(),
        "the unsized popup is laid out"
    );
    assert!(
        browser.host.measured_page_holes().is_empty(),
        "an invisible popup leaves the page whole"
    );
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup(true)));
    browser.redraw(cx);
    cx.run_until_parked();
    assert!(
        !browser.host.measured_page_holes().is_empty(),
        "the shown popup cuts its hole"
    );
}

#[gpui::test]
fn an_extension_popup_waits_for_its_size_and_closes_on_escape(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let popup = |sized| ExtensionPopupView {
        extension_id: "a".into(),
        anchor: None,
        name: "Alpha".into(),
        view: None,
        size: (2000.0, 300.0),
        content_scale: None,
        sized,
    };
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup(false)));
    cx.run_until_parked();
    browser.redraw(cx);
    let hidden = browser.drawn(cx, "extension-popup");
    assert_eq!(hidden.size.width, gpui::px(26.0));
    browser
        .host
        .set_extension_popup(browser.window.clone(), Some(popup(true)));
    cx.run_until_parked();
    browser.redraw(cx);
    let shown = browser.drawn(cx, "extension-popup");
    assert_eq!(shown.size.width, gpui::px(801.0));
    assert_eq!(shown.size.height, gpui::px(301.0));
    browser.keys(cx, "escape");
    assert!(
        browser
            .host
            .calls()
            .contains(&HostCall::CloseExtensionPopup(browser.window.clone()))
    );
}

#[gpui::test]
fn the_cast_picker_matches_the_old_one(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    show(&browser, cx, Some(Popover::Cast(tab.clone(), 7)));
    assert!(
        browser.bounds(cx, "cast-popover").is_none(),
        "no dialog, no picker"
    );
    browser
        .host
        .set_cast_panel(tab.clone(), Some(cast_panel(&tab, vec![])));
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(browser.bounds(cx, "cast-looking").is_some());
    assert!(
        browser.bounds(cx, "cast-sources").is_none(),
        "no screen sink, no Sources"
    );
    let mut gone = sink("gone", 2);
    gone.state = CastDeviceState::Unavailable;
    browser.host.set_cast_panel(
        tab.clone(),
        Some(cast_panel(
            &tab,
            vec![sink("tv", 2 | 4), sink("mirror", 4), gone],
        )),
    );
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        browser.bounds(cx, "cast-popover").map(|b| b.size.width),
        Some(gpui::px(340.0))
    );
    assert!(browser.bounds(cx, "cast-sources").is_some());
    assert!(browser.bounds(cx, "cast-done").is_some());
    assert!(browser.bounds(cx, "cast-device:gone").is_none());
    let mut permission = cast_panel(&tab, vec![]);
    permission.permission_rejected = true;
    browser.host.set_cast_panel(tab, Some(permission));
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(browser.bounds(cx, "cast-network-settings").is_some());
}

#[gpui::test]
fn the_cast_search_message_wraps_between_the_spinner_and_the_panel_inset(cx: &mut TestAppContext) {
    use ardia_theme::layout::panel;
    use ardia_theme::tokens::{TypeSize, space};
    use gpui::px;

    let browser = Browser::open(cx);
    let tab = browser.active();
    let mut panel = cast_panel(&tab, vec![]);
    panel.header = "Cast www.youtube.com".into();
    browser.host.set_cast_panel(tab.clone(), Some(panel));
    show(&browser, cx, Some(Popover::Cast(tab, 7)));
    let card = browser.drawn(cx, "cast-popover");
    let row = browser.drawn(cx, "cast-looking");
    let spinner = browser.drawn(cx, "cast-looking-spinner");
    let message = browser.drawn(cx, "cast-looking-message");
    let hint = browser.drawn(cx, "cast-looking-hint");
    let done = browser.drawn(cx, "cast-done");
    assert!((message.left() - card.left() - px(panel::TEXT_COLUMN)).abs() <= px(1.));
    assert!((spinner.center().y - message.center().y).abs() <= px(0.5));
    assert!(spinner.right() + px(panel::ICON_GAP) <= message.left() + px(0.5));
    assert_eq!(message.left(), hint.left());
    for line in [message, hint] {
        assert!(line.right() <= card.right() - px(panel::INSET) + px(0.5));
    }
    assert!(hint.top() >= message.bottom() + px(space::XS) - px(0.5));
    let line = px(TypeSize::Small.line_height());
    assert!(
        [line, line * 2.]
            .iter()
            .any(|h| (hint.size.height - *h).abs() <= px(1.)),
        "the network hint needs one or two full lines: {hint:?}"
    );
    assert!(hint.bottom() <= row.bottom() && row.bottom() < done.top());
}

#[gpui::test]
fn the_cast_picker_uses_the_visible_dialog_owner(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let source = browser.new_tab(cx, "https://source.example/");
    browser.open_peek(cx, "https://peek.example/", Some(source.clone()));
    browser.open_peek_fully(cx);
    let peek = browser
        .state()
        .shown_peek(browser.window.as_str())
        .expect("the Peek is shown")
        .tab_id
        .clone();
    for (tab, sink_id) in [(&source, "source-tv"), (&peek, "peek-tv")] {
        browser
            .host
            .set_cast_panel(tab.clone(), Some(cast_panel(tab, vec![sink(sink_id, 2)])));
    }
    show(&browser, cx, Some(Popover::Cast(peek, 7)));
    assert!(browser.bounds(cx, "cast-device:peek-tv").is_some());
    assert!(browser.bounds(cx, "cast-device:source-tv").is_none());
    show(&browser, cx, Some(Popover::Cast(source, 7)));
    assert!(browser.bounds(cx, "cast-device:source-tv").is_some());
    assert!(browser.bounds(cx, "cast-device:peek-tv").is_none());
}

#[gpui::test]
fn a_screen_only_sink_in_tab_mode_switches_to_cast_screen_instead_of_mirroring(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    show(&browser, cx, Some(Popover::Cast(tab.clone(), 7)));
    browser.host.set_cast_panel(
        tab.clone(),
        Some(cast_panel(
            &tab,
            vec![sink("tv", 1 | 2 | 4), sink("mirror", 4)],
        )),
    );
    cx.run_until_parked();
    browser.redraw(cx);
    browser.click(cx, "cast-device:mirror");
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::StartCasting { .. })),
        "nothing starts casting"
    );
    assert!(browser.host.cast_panel(&tab).unwrap().screen);
    assert_eq!(
        browser.host.cast_panel(&tab).unwrap().title(),
        "Cast screen"
    );
    browser.click(cx, "cast-device:mirror");
    assert!(browser.host.calls().contains(&HostCall::StartCasting {
        tab: tab.clone(),
        device: "mirror".into(),
        mode: 4,
    }));
    browser.redraw(cx);
    browser.click(cx, "cast-stop:mirror");
    assert!(browser.host.calls().contains(&HostCall::StopCasting {
        tab: tab.clone(),
        device: "mirror".into(),
    }));
    menu(&browser, cx, MenuTarget::CastSource(tab.clone()));
    browser.click(cx, "menu-tab");
    assert!(!browser.host.cast_panel(&tab).unwrap().screen);
    browser.click(cx, "cast-device:tv");
    assert!(
        browser.host.calls().contains(&HostCall::StartCasting {
            tab,
            device: "tv".into(),
            mode: 1,
        }),
        "tab mode uses the preferred non-screen mode"
    );
}

#[gpui::test]
fn the_import_window_shows_the_old_progress_and_done_steps(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    host.set_import_browsers(Some(vec![crate::host_data::ImportBrowser {
        id: "chrome".into(),
        name: "Chrome".into(),
        profiles: vec![crate::host_data::ImportBrowserProfile {
            id: "Default".into(),
            name: "Personal".into(),
            path: "/browsers/chrome".into(),
            email: None,
            is_default: true,
            ..Default::default()
        }],
        kinds: vec!["bookmarks".into(), "history".into()],
        ..Default::default()
    }]));
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens")
        .downcast::<ImportWindowView>()
        .expect("an import window");
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let start = visual.debug_bounds("import-start").expect("Continue");
    visual.simulate_click(start.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    let running = handle
        .read_view(cx, |view, _| view.progress().cloned())
        .expect("progress arrives");
    assert_eq!(
        running.stage("bookmarks").unwrap().state,
        StageState::Running
    );
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("import-stage:bookmarks").is_some());
    assert!(visual.debug_bounds("import-cancel").is_some());
    host.update_import(|progress| {
        for stage in &mut progress.stages {
            stage.state = if stage.key == "bookmarks" {
                StageState::Done
            } else {
                StageState::Failed("Not available yet".into())
            };
            stage.done = 3;
        }
        progress.finished = true;
    });
    cx.run_until_parked();
    cx.executor().advance_clock(crate::import::DONE_DELAY);
    cx.run_until_parked();
    assert!(
        handle
            .read_with(cx, |view, _| view.showing_done())
            .expect("open")
    );
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("import-again").is_some(),
        "a failed step offers Try Again"
    );
    assert!(visual.debug_bounds("import-done").is_some());
}

#[gpui::test]
fn the_general_pane_shows_the_old_sync_section(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    assert!(host.calls().contains(&HostCall::RefreshSync));
    assert_eq!(
        handle.read_with(cx, |view, _| view.pane()).expect("open"),
        Pane::General
    );
    host.set_sync_status(SyncStatus {
        loaded: true,
        enabled: true,
        folder: Some("/Volumes/Gone/Sync".into()),
        folder_state: SyncFolderState::Missing,
        errors: vec!["The sync folder is missing.".into()],
        engine: crate::sync_api::SyncEngineView {
            state: crate::sync_api::SyncState::Offline,
            error: Some("The sync folder can’t be read. Check that it’s still there and that Ardia can open it.".into()),
            ..Default::default()
        },
        ..SyncStatus::default()
    });
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("sync-section").is_some());
    assert!(visual.debug_bounds("sync-error").is_some());
    assert!(visual.debug_bounds("sync-type:bookmarks").is_some());
}

#[gpui::test]
fn interface_size_is_a_pop_up_of_steps_that_resizes_the_chrome_live(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser
        .host
        .set_cast_panel(tab.clone(), Some(cast_panel(&tab, vec![sink("tv", 2)])));
    show(&browser, cx, Some(Popover::Cast(tab, 7)));
    let before = browser.drawn(cx, "cast-popover");
    assert_eq!(before.size.width, gpui::px(340.0));
    browser.patch(
        cx,
        SettingsPatch::new().set("interfaceScale", serde_json::json!(1.25)),
    );
    browser.redraw(cx);
    assert_eq!(crate::scale::current(), 1.25);
    let after = browser.drawn(cx, "cast-popover");
    assert_eq!(after.size.width, gpui::px(425.0));
    let card = browser.drawn(cx, "content-card");
    let viewport = browser.update(cx, |_, window, _| window.viewport_size());
    assert!(card.origin.x + card.size.width <= viewport.width + gpui::px(0.5));
    browser.patch(
        cx,
        SettingsPatch::new().set("interfaceScale", serde_json::json!(1.0)),
    );
    browser.redraw(cx);
    assert_eq!(crate::scale::current(), 1.0);
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings = settings_window(cx, shared);
    settings.with_view(cx, |view, _, cx| {
        view.select(Pane::Appearance, cx);
        view.query = "interface size".into();
        cx.notify();
    });
    let mut visual = VisualTestContext::from_window(settings.into(), cx);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("interface-size").is_some(),
        "the pop-up shows"
    );
    assert!(
        visual.debug_bounds("interface-size-reset").is_none(),
        "no reset at 100%"
    );
    settings.with_view(cx, |view, window, cx| {
        view.handle(
            Msg::Command(gpui::SharedString::new_static("settings:interfaceSizeMenu")),
            window,
            cx,
        )
    });
    let mut visual = VisualTestContext::from_window(settings.into(), cx);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("interface-size:125").is_some(),
        "125% is offered"
    );
    settings.with_view(cx, |view, window, cx| {
        view.handle(
            crate::settings::panes::set("interfaceScale", 1.25),
            window,
            cx,
        )
    });
    let mut visual = VisualTestContext::from_window(settings.into(), cx);
    visual.run_until_parked();
    assert_eq!(browser.state().settings.interface_scale, 1.25);
    assert!(visual.debug_bounds("interface-size-reset").is_some());
    browser.patch(
        cx,
        SettingsPatch::new().set("interfaceScale", serde_json::json!(1.0)),
    );
}

fn interface_size_menu_in(
    cx: &mut TestAppContext,
    height: f32,
) -> (
    Browser,
    gpui::WindowHandle<SettingsWindowView>,
    VisualTestContext,
) {
    let browser = Browser::open(cx);
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings = settings_window(cx, shared);
    VisualTestContext::from_window(settings.into(), cx)
        .simulate_resize(gpui::size(gpui::px(720.0), gpui::px(height)));
    settings.with_view(cx, |view, _, cx| {
        view.reveal("appearance.interfaceScale", cx);
    });
    let mut visual = VisualTestContext::from_window(settings.into(), cx);
    visual.run_until_parked();
    click_interface_size(&mut visual);
    assert!(
        settings
            .read_with(cx, |view, _| view.scale_menu)
            .expect("open"),
        "with no native menu the click opens Ardia's own"
    );
    (browser, settings, visual)
}

fn click_interface_size(visual: &mut VisualTestContext) {
    let pop_up = visual
        .debug_bounds("interface-size")
        .expect("the pop-up shows");
    visual.simulate_click(pop_up.center(), gpui::Modifiers::none());
    visual.run_until_parked();
}

fn menu_state(
    settings: gpui::WindowHandle<SettingsWindowView>,
    cx: &mut TestAppContext,
) -> (bool, bool, Option<usize>) {
    settings.with_view(cx, |view, window, _| {
        (
            view.scale_menu,
            view.menu_focus.is_focused(window),
            view.menu_active,
        )
    })
}

fn back_to_full_size(browser: &Browser, cx: &mut TestAppContext) {
    browser.patch(
        cx,
        SettingsPatch::new().set("interfaceScale", serde_json::json!(1.0)),
    );
}

#[gpui::test]
fn every_interface_size_is_in_reach_in_a_short_settings_window_without_native_menus(
    cx: &mut TestAppContext,
) {
    let (browser, settings, mut visual) = interface_size_menu_in(cx, 480.0);
    let viewport = settings.with_view(cx, |_, window, _| window.viewport_size());
    let menu = visual
        .debug_bounds("interface-size-menu")
        .expect("the menu shows");
    let trigger = visual
        .debug_bounds("interface-size")
        .expect("the pop-up shows");
    assert!(
        menu.origin.y >= gpui::px(0.) && menu.origin.y + menu.size.height <= viewport.height,
        "the menu {menu:?} stays inside the {viewport:?} window"
    );
    assert!(
        menu.origin.y >= trigger.origin.y + trigger.size.height
            || menu.origin.y + menu.size.height <= trigger.origin.y,
        "the menu {menu:?} leaves its trigger {trigger:?} uncovered"
    );
    visual.simulate_event(gpui::ScrollEvent {
        position: menu.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-2000.))),
        modifiers: gpui::Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    visual.run_until_parked();
    let largest = visual
        .debug_bounds("interface-size:150")
        .expect("150% is offered");
    assert!(
        menu.contains(&largest.center()),
        "150% {largest:?} scrolls into the menu {menu:?}"
    );
    visual.simulate_click(largest.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.state().settings.interface_scale, 1.5);
    assert!(
        !menu_state(settings, cx).0,
        "picking a size closes the menu"
    );
    back_to_full_size(&browser, cx);
}

#[gpui::test]
fn the_fallback_menu_takes_the_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let (browser, settings, mut visual) = interface_size_menu_in(cx, 640.0);
    assert_eq!(
        menu_state(settings, cx),
        (true, true, None),
        "the open menu has the keyboard, on the current size"
    );
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    assert_eq!(
        menu_state(settings, cx),
        (true, true, Some(6)),
        "two steps down from 100% is 110%"
    );
    visual.simulate_keystrokes("up");
    visual.run_until_parked();
    assert_eq!(menu_state(settings, cx).2, Some(5), "up steps back");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    assert_eq!(browser.state().settings.interface_scale, 1.05);
    assert_eq!(
        menu_state(settings, cx),
        (false, false, None),
        "Return picks, closes and gives the keyboard back"
    );
    click_interface_size(&mut visual);
    visual.simulate_keystrokes("end");
    visual.run_until_parked();
    assert_eq!(menu_state(settings, cx).2, Some(14), "End goes to 150%");
    let menu = visual
        .debug_bounds("interface-size-menu")
        .expect("the menu shows");
    let largest = visual
        .debug_bounds("interface-size:150")
        .expect("150% is offered");
    assert!(
        menu.contains(&largest.center()),
        "the active size {largest:?} scrolls into the menu {menu:?}"
    );
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert_eq!(
        menu_state(settings, cx),
        (false, false, None),
        "Escape closes without picking and gives the keyboard back"
    );
    assert_eq!(browser.state().settings.interface_scale, 1.05);
    back_to_full_size(&browser, cx);
}

#[gpui::test]
fn a_click_outside_the_fallback_menu_closes_it_without_acting(cx: &mut TestAppContext) {
    let (browser, settings, mut visual) = interface_size_menu_in(cx, 640.0);
    let pane = settings.read_view(cx, |view, _| view.pane);
    let menu = visual
        .debug_bounds("interface-size-menu")
        .expect("the menu shows");
    visual.simulate_click(
        gpui::point(gpui::px(12.), menu.center().y),
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(
        !menu_state(settings, cx).0,
        "a click outside closes the menu"
    );
    assert_eq!(
        settings.read_with(cx, |view, _| view.pane).expect("open"),
        pane,
        "the click doesn't reach what's under it"
    );
    click_interface_size(&mut visual);
    assert!(menu_state(settings, cx).0, "the menu opens again");
    click_interface_size(&mut visual);
    assert!(
        !menu_state(settings, cx).0,
        "a click on its own trigger closes it and doesn't reopen it"
    );
    assert_eq!(browser.state().settings.interface_scale, 1.0);
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn assert_fallback_menu_fits(cx: &mut TestAppContext, row: &'static str, id: &str) {
    let shared: Arc<dyn UiHost> = Browser::open(cx).host;
    let settings = settings_window(cx, shared);
    VisualTestContext::from_window(settings.into(), cx)
        .simulate_resize(gpui::size(gpui::px(720.0), gpui::px(480.0)));
    settings.with_view(cx, |view, _, cx| view.reveal(row, cx));
    let mut visual = VisualTestContext::from_window(settings.into(), cx);
    visual.run_until_parked();
    let trigger_selector = selector(format!("popup:{id}"));
    let revealed = visual
        .debug_bounds(trigger_selector)
        .unwrap_or_else(|| panic!("the {id} pop-up shows"));
    visual.simulate_event(gpui::ScrollEvent {
        position: gpui::point(gpui::px(360.), gpui::px(240.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(
            gpui::px(0.),
            gpui::px(420.) - revealed.bottom(),
        )),
        modifiers: gpui::Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    visual.run_until_parked();
    let trigger = visual
        .debug_bounds(trigger_selector)
        .unwrap_or_else(|| panic!("the {id} pop-up shows"));
    visual.simulate_click(trigger.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    let menu_id = format!("popup-menu:{id}");
    let menu_selector = selector(menu_id.clone());
    let menu = visual
        .debug_bounds(menu_selector)
        .unwrap_or_else(|| panic!("with no native menu the {id} click opens Ardia's own"));
    let viewport = settings.with_view(cx, |_, window, _| window.viewport_size());
    assert!(
        menu.origin.y >= gpui::px(0.) && menu.origin.y + menu.size.height <= viewport.height,
        "the {id} menu {menu:?} stays inside the {viewport:?} window"
    );
    assert!(
        visual
            .debug_bounds(selector(format!("{menu_id}-dismiss")))
            .is_some(),
        "the {id} menu closes on a click outside"
    );
    assert!(
        settings
            .update(cx, |view, window, _| view.menu_focus.is_focused(window))
            .expect("open"),
        "the {id} menu takes the keyboard"
    );
    assert!(
        menu.origin.y >= trigger.origin.y + trigger.size.height
            || menu.origin.y + menu.size.height <= trigger.origin.y,
        "the {id} menu {menu:?} leaves its trigger {trigger:?} uncovered"
    );
    visual.simulate_resize(gpui::size(gpui::px(860.), viewport.height));
    visual.run_until_parked();
    visual.update(|window, cx| window.simulate_next_frame(cx));
    visual.run_until_parked();
    let resized = visual
        .debug_bounds(trigger_selector)
        .expect("the trigger stays visible");
    let menu = visual
        .debug_bounds(menu_selector)
        .expect("the menu stays open");
    assert_ne!(trigger.right(), resized.right());
    assert_eq!(
        menu.right(),
        resized.right(),
        "the {id} menu follows its trigger"
    );
    let last = (0..)
        .map_while(|index| visual.debug_bounds(selector(format!("popup-item:{id}:{index}"))))
        .last()
        .unwrap_or_else(|| panic!("the {id} menu has rows"));
    assert!(
        menu.contains(&last.center()),
        "the {id} menu's last row {last:?} is inside the menu {menu:?}"
    );
    visual.simulate_click(last.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        settings
            .read_with(cx, |view, _| view.menu.clone())
            .expect("open"),
        None,
        "picking the {id} menu's last row closes it"
    );
}

#[gpui::test]
fn the_password_manager_fallback_menu_fits_a_short_settings_window(cx: &mut TestAppContext) {
    assert_fallback_menu_fits(cx, "profiles.passwordManager", "passwordManager");
}

#[gpui::test]
fn the_automations_fallback_menu_fits_a_short_settings_window(cx: &mut TestAppContext) {
    assert_fallback_menu_fits(cx, "automations.linkFallback", "auto:fallback");
}

#[gpui::test]
fn little_ardia_fits_its_window_when_scaled(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    let little = host
        .open_window(WindowKind::LittleArdia, Some("https://news.example"))
        .expect("a little window");
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("interfaceScale", serde_json::json!(1.25)),
        from_sync: false,
    });
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| {
            crate::open_little_ardia_window(
                shared,
                crate::OpenWindowTarget {
                    window_id: little,
                    ..crate::OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens");
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.run_until_parked();
    let card = visual.debug_bounds("little-ardia-card").expect("a card");
    let viewport = handle.with_view(cx, |_, window, _| window.viewport_size());
    assert_eq!(crate::scale::current(), 1.25);
    assert!(
        card.origin.x + card.size.width <= viewport.width + gpui::px(0.5)
            && card.origin.y + card.size.height <= viewport.height + gpui::px(0.5),
        "card {card:?} overflows {viewport:?}"
    );
}

#[gpui::test]
fn an_open_tab_menu_follows_new_send_targets(cx: &mut TestAppContext) {
    use crate::sync_api::{DeviceKind, SendTarget};
    let browser = Browser::open(cx);
    let tab = browser.active();
    let profile = browser
        .state()
        .tab(tab.as_str())
        .expect("tab")
        .profile_id
        .clone();
    menu(&browser, cx, MenuTarget::Tab(tab));
    assert!(browser.bounds(cx, "menu-sendTo:P").is_none());
    let mut status = SyncStatus::default();
    status.engine.send_targets.insert(
        profile,
        vec![SendTarget {
            id: "P".into(),
            name: "Phone".into(),
            kind: DeviceKind::Phone,
            os: None,
        }],
    );
    browser.host.set_sync_status(status);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "menu-sendTo:P").is_some(),
        "the open menu offers the new device"
    );
    browser.host.set_sync_status(SyncStatus::default());
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "menu-sendTo:P").is_none(),
        "the open menu drops a device that left"
    );
}

#[gpui::test]
fn a_recent_device_tab_opens_through_the_checked_sync_action(cx: &mut TestAppContext) {
    use crate::sync_api::{DeviceKind, RemoteTab, RemoteTabs, SyncAction};
    let browser = Browser::open(cx);
    let window = browser.window.clone();
    let profile = browser
        .state()
        .window(window.as_str())
        .expect("window")
        .profile_id
        .clone();
    let mut status = SyncStatus::default();
    status.engine.remote_tabs.insert(
        profile.clone(),
        vec![RemoteTabs {
            device_id: "D".into(),
            name: "Phone".into(),
            kind: DeviceKind::Phone,
            os: None,
            tabs: vec![RemoteTab {
                url: "file:///etc/hosts".into(),
                title: "Hosts".into(),
            }],
        }],
    );
    browser.host.set_sync_status(status);
    let tabs_before = browser.state().tabs.len();
    menu(&browser, cx, MenuTarget::SidebarOverflow);
    let bounds = browser.drawn(cx, "menu-synced");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.click(cx, "menu-synced:D:0");
    let asked: Vec<_> = browser
        .host
        .sync_actions()
        .into_iter()
        .filter_map(|action| match action {
            SyncAction::OpenRemoteTab {
                window,
                profile,
                device,
                url,
            } => Some((window, profile, device, url)),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        vec![(
            window,
            profile,
            "D".to_owned(),
            "file:///etc/hosts".to_owned()
        )]
    );
    assert_eq!(
        browser.state().tabs.len(),
        tabs_before,
        "the menu never opens the synced URL itself"
    );
}

#[gpui::test]
fn a_recent_device_tab_asks_for_the_profile_its_menu_showed(cx: &mut TestAppContext) {
    use crate::popovers::context_menu::MenuEntry;
    use crate::sync_api::{DeviceKind, RemoteTab, RemoteTabs, SyncAction};
    let browser = Browser::open(cx);
    let window = browser.window.clone();
    let shown = browser
        .state()
        .window(window.as_str())
        .expect("window")
        .clone();
    let devices = vec![RemoteTabs {
        device_id: "D".into(),
        name: "Phone".into(),
        kind: DeviceKind::Phone,
        os: None,
        tabs: vec![RemoteTab {
            url: "https://example.com/synced".into(),
            title: "Synced".into(),
        }],
    }];
    let entries =
        crate::sidebar::overflow_menu::overflow_menu_with(&browser.state(), &shown, &devices);
    let command = entries
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Submenu(sub) if sub.key == "synced" => {
                sub.children.iter().find_map(|c| match c {
                    MenuEntry::Item(item) if item.key == "synced:D:0" => {
                        item.msgs.iter().find_map(|msg| match msg {
                            Msg::Command(command) => Some(command.to_string()),
                            _ => None,
                        })
                    }
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("the Recent Tabs row");
    let work = ardia_state::ProfileId::new("work");
    browser.act(
        cx,
        Action::CreateProfileAs {
            id: work.clone(),
            name: "Work".into(),
            color: None,
            icon: None,
        },
    );
    browser.act(
        cx,
        Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        },
    );
    assert_eq!(
        browser.state().window(window.as_str()).unwrap().profile_id,
        work
    );
    browser.update(cx, |view, w, cx| view.run_command(&command, w, cx));
    cx.run_until_parked();
    let asked: Vec<_> = browser
        .host
        .sync_actions()
        .into_iter()
        .filter_map(|action| match action {
            SyncAction::OpenRemoteTab {
                window,
                profile,
                device,
                url,
            } => Some((window, profile, device, url)),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        vec![(
            window,
            shown.profile_id.clone(),
            "D".to_owned(),
            "https://example.com/synced".to_owned()
        )],
        "the click asks for the profile whose devices the menu listed, not the one the window shows now"
    );
}

#[gpui::test]
fn the_cast_sources_menu_hangs_below_its_button(cx: &mut TestAppContext) {
    for (width, layout) in [(1280.0, "sidebar"), (700.0, "sidebar"), (1280.0, "top")] {
        let browser = Browser::open(cx);
        browser.patch(cx, SettingsPatch::new().set("tabLayout", layout));
        cx.simulate_window_resize(
            browser.handle.into(),
            gpui::size(gpui::px(width), gpui::px(800.0)),
        );
        let tab = browser.active();
        browser
            .host
            .set_cast_panel(tab.clone(), Some(cast_panel(&tab, vec![sink("tv", 2 | 4)])));
        show(&browser, cx, Some(Popover::Cast(tab, 7)));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(400));
        browser.redraw(cx);
        let button = browser.drawn(cx, "cast-sources");
        browser.click(cx, "cast-sources");
        browser.redraw(cx);
        let menu = browser.drawn(cx, "context-menu");
        let case = format!("{width} pt window, {layout} tabs");
        assert!(
            menu.top() >= button.bottom() && menu.top() <= button.bottom() + gpui::px(8.),
            "{case}: the Sources menu {menu:?} hangs below its button {button:?}"
        );
        assert!(
            menu.left() < button.right() && menu.right() > button.left(),
            "{case}: the Sources menu {menu:?} sits under its button {button:?}"
        );
    }
}
