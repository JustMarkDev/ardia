use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

use super::support::{OpenWindow, settings_window};
use crate::host::{OfficialPlugin, OfficialPluginState};
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::rows::{self, Pane};
use crate::{UiHost, bind_global_keybindings};

const MAC_ONLY_ROWS: [&str; 7] = [
    "tabs.littleArdiaShortcutFromAnyApp",
    "automations.calendarAccess",
    "automations.meetingAlert",
    "automations.countdown",
    "automations.calendarPreview",
    "general.engineMode",
    "advanced.pageEngine",
];

fn plugin(name: &str, title: &str, state: OfficialPluginState) -> OfficialPlugin {
    OfficialPlugin {
        name: name.into(),
        title: title.into(),
        blurb: String::new(),
        icon: "terminal.fill".into(),
        state,
        version: None,
        update: None,
        example: None,
    }
}

fn settings_on(
    cx: &mut TestAppContext,
    mac: bool,
    cli: OfficialPluginState,
) -> WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.set_webkit(mac, false, false);
    host.set_calendar_source(mac);
    host.set_global_shortcut(mac);
    host.set_official_plugins(
        Some(vec![
            plugin("cli", "Command Line", cli),
            plugin("ai", "AI", OfficialPluginState::ComingSoon),
        ]),
        None,
    );
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    handle
}

fn hits(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    id: &str,
) -> (bool, bool) {
    let row = rows::find(id).expect(id);
    handle.read_view(cx, |view, _| {
        let found = rows::search_in(row.title, &view.state.settings, &view.system)
            .iter()
            .any(|hit| hit.id == row.id);
        let shown = crate::settings::panes::shown_rows(view, row.pane)
            .iter()
            .any(|shown| shown.id == row.id);
        (found, shown)
    })
}

fn on_screen(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    pane: Pane,
    selector: &'static str,
) -> bool {
    handle.with_view(cx, |view, _, cx| view.select(pane, cx));
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds(selector).is_some()
}

#[gpui::test]
fn linux_and_windows_settings_never_offer_mac_only_rows(cx: &mut TestAppContext) {
    for cli in [
        OfficialPluginState::Available,
        OfficialPluginState::Unsupported,
    ] {
        let handle = settings_on(cx, false, cli);
        for id in MAC_ONLY_ROWS {
            assert_eq!(hits(cx, handle, id), (false, false), "{id} {cli:?}");
        }
        let cli_offered = cli != OfficialPluginState::Unsupported;
        assert_eq!(
            hits(cx, handle, "plugins.cli"),
            (cli_offered, cli_offered),
            "{cli:?}"
        );
        assert!(!on_screen(
            cx,
            handle,
            Pane::Automations,
            "setting:automations.calendarAccess"
        ));
        assert!(!on_screen(
            cx,
            handle,
            Pane::Automations,
            "calendar-connect"
        ));
        assert!(on_screen(
            cx,
            handle,
            Pane::Automations,
            "setting:automations.liveFolders"
        ));
        assert_eq!(
            hits(cx, handle, "automations.groupMeetingTabs"),
            (true, true),
            "{cli:?}"
        );
        assert!(on_screen(
            cx,
            handle,
            Pane::Automations,
            "setting:automations.groupMeetingTabs"
        ));
        let grouped = |cx: &mut TestAppContext| {
            handle.read_view(cx, |view, _| view.state.settings.auto_group_meeting_tabs)
        };
        assert!(grouped(cx));
        {
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            visual.run_until_parked();
            let toggle = visual
                .debug_bounds("toggle:groupMeetingTabs")
                .expect("the meeting tabs toggle");
            visual.simulate_click(toggle.center(), gpui::Modifiers::none());
            visual.run_until_parked();
        }
        assert!(!grouped(cx), "{cli:?}");
    }
}

#[gpui::test]
fn macos_settings_keep_offering_its_own_rows(cx: &mut TestAppContext) {
    let handle = settings_on(cx, true, OfficialPluginState::Available);
    for id in MAC_ONLY_ROWS {
        assert!(hits(cx, handle, id).0, "{id}");
    }
    assert_eq!(hits(cx, handle, "plugins.cli"), (true, true));
    assert!(on_screen(
        cx,
        handle,
        Pane::Automations,
        "setting:automations.calendarAccess"
    ));
}

#[gpui::test]
fn revealing_a_row_below_a_hidden_calendar_lands_on_that_row(cx: &mut TestAppContext) {
    for mac in [false, true] {
        let handle = settings_on(cx, mac, OfficialPluginState::Available);
        for (id, _) in crate::settings::automations::BLOCK_OF {
            let row = rows::find(id).expect(id);
            let revealable = handle.read_view(cx, |view, _| {
                rows::search_in(row.title, &view.state.settings, &view.system)
                    .iter()
                    .any(|hit| hit.id == row.id)
            });
            if !revealable {
                assert!(!mac && row.section == "Calendar", "{id} mac={mac}");
                continue;
            }
            handle.with_view(cx, |view, _, cx| view.reveal(id, cx));
            cx.run_until_parked();
            handle.read_view(cx, |view, _| {
                assert_eq!(view.pane, Pane::Automations);
                let index = crate::settings::panes::block_index(
                    &view.state.settings,
                    &view.system,
                    Pane::Automations,
                    id,
                )
                .expect(id);
                let blocks = crate::settings::panes::content(view);
                assert!(
                    blocks[index].rows.contains(id),
                    "{id} mac={mac} lands on {:?}",
                    blocks[index].rows
                );
            });
        }
        VisualTestContext::from_window(handle.into(), cx)
            .simulate_resize(gpui::size(gpui::px(900.0), gpui::px(320.0)));
        handle.with_view(cx, |view, _, cx| {
            view.select(Pane::Automations, cx);
            view.scroll
                .set_offset(gpui::point(gpui::px(0.0), gpui::px(0.0)));
            cx.notify();
        });
        let (row, viewport) = row_in(cx, handle, "setting:automations.testLink");
        assert!(
            row.top() >= viewport.bottom(),
            "mac={mac} starts in view: {row:?} {viewport:?}"
        );
        handle.with_view(cx, |view, _, cx| view.reveal("automations.testLink", cx));
        let (row, viewport) = row_in(cx, handle, "setting:automations.testLink");
        assert!(
            row.top() >= viewport.top() && row.bottom() <= viewport.bottom(),
            "mac={mac} not scrolled into view: {row:?} {viewport:?}"
        );
    }
}

fn row_in(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
    let row = {
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual.debug_bounds(selector).expect(selector)
    };
    let viewport = handle.read_view(cx, |view, _| view.scroll.bounds());
    (row, viewport)
}
