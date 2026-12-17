use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::Focusable;
use gpui::{Modifiers, SharedString, TestAppContext, VisualTestContext, WindowHandle};

use super::support::settings_window;
use super::support::{
    AnyWindow, OpenWindow, click_selector as click, send_settings_command as send, shown,
};
use crate::host::{
    OfficialPlugin, OfficialPluginState, PendingUpdate, PluginCommand, PluginDetail, SwitchPhase,
    UpdateChannel, UpdaterReport, UpdaterState,
};
use crate::mock::{HostCall, MockUiHost};
use crate::msg::Msg;
use crate::onboarding::setup_code::{self, SetupChoices};
use crate::settings::SettingsWindowView;
use crate::settings::subpages::Detail;
use crate::{UiHost, bind_global_keybindings};

fn settings(cx: &mut TestAppContext, host: Arc<MockUiHost>) -> WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    handle
}

fn updater(configured: bool) -> UpdaterState {
    UpdaterState {
        configured,
        automatic_checks: true,
        automatic_downloads: true,
        can_check: true,
        session_in_progress: false,
        last_check_ms: None,
        version: "0.3.0-nightly.2".into(),
        display_version: "0.3.0 Nightly 2".into(),
        channel: UpdateChannel::Nightly,
        switch_check: None,
    }
}

#[gpui::test]
fn settings_lists_and_can_clear_both_tab_switcher_shortcuts(cx: &mut TestAppContext) {
    use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
    use ardia_state::shortcuts::Platform;

    let handle = settings(cx, MockUiHost::fresh());
    handle.read_view(cx, |view, _| {
        let rows = crate::settings::panes::shortcut_entries(view);
        let platform = Platform::current();
        let map = view.state.shortcut_map(platform);
        for (id, title) in [
            (SWITCHER_FORWARD, "Tab Switcher (forward)"),
            (SWITCHER_BACKWARD, "Tab Switcher (backward)"),
        ] {
            let row = rows.iter().find(|row| row.id.as_ref() == id).expect(title);
            assert_eq!(row.title.as_ref(), title);
            let combo = map.primary(id).expect("the runtime binding");
            assert_eq!(row.shown, combo.format(platform));
        }
    });

    for id in [SWITCHER_FORWARD, SWITCHER_BACKWARD] {
        send(cx, handle, &format!("settings:hoverShortcut:in:{id}"));
        handle.read_view(cx, |view, _| {
            assert_eq!(view.hovered_shortcut.as_deref(), Some(id))
        });
        send(cx, handle, &format!("settings:clearShortcut:{id}"));
        handle.read_view(cx, |view, _| {
            assert!(
                view.state
                    .shortcut_map(Platform::current())
                    .primary(id)
                    .is_none()
            );
        });
    }
}

#[gpui::test]
fn settings_lists_and_records_a_shortcut_for_each_profile(cx: &mut TestAppContext) {
    use ardia_state::shortcuts::{Platform, Shortcut};

    let host = MockUiHost::fresh();
    host.dispatch(ardia_state::Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    });
    let handle = settings(cx, host.clone());
    send(cx, handle, "keyboardShortcuts");
    let state = host.store().snapshot();
    let first = format!("switchProfile:{}", state.profile_order[0]);
    let work = format!("switchProfile:{}", state.profile_order[1]);
    let default_keys = |id: &str| {
        host.store()
            .snapshot()
            .shortcut_map(Platform::current())
            .primary(id)
            .copied()
    };
    let first_keys = default_keys(&first);

    click(cx, handle.into(), "shortcuts-key-search");
    let second_digit = if Platform::current().is_mac() {
        "ctrl-2"
    } else {
        "alt-2"
    };
    cx.simulate_keystrokes(handle.into(), second_digit);
    cx.run_until_parked();
    let rows = handle.read_view(cx, |view, _| crate::settings::panes::shortcut_entries(view));
    assert_eq!(
        rows.iter()
            .map(|row| (row.id.to_string(), row.title.to_string()))
            .collect::<Vec<_>>(),
        vec![(work.clone(), "Work".to_owned())]
    );

    handle.with_view(cx, |view, _, cx| {
        view.shortcut_query = "switch work".into();
        cx.notify();
    });
    cx.run_until_parked();
    let found = handle.read_view(cx, |view, _| crate::settings::panes::shortcut_entries(view));
    assert_eq!(
        found
            .iter()
            .map(|row| row.id.to_string())
            .collect::<Vec<_>>(),
        vec![work.clone()]
    );

    let selector: &'static str = format!("shortcut:{work}").leak();
    click(cx, handle.into(), selector);
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-shift-k"));
    cx.run_until_parked();

    assert_eq!(default_keys(&work), Shortcut::parse_glyphs("⇧⌘K"));
    assert_eq!(default_keys(&first), first_keys);
}

#[gpui::test]
fn settings_records_side_buttons_for_the_profile_commands(cx: &mut TestAppContext) {
    use gpui::{MouseButton, NavigationDirection};

    let host = MockUiHost::fresh();
    let handle = settings(cx, host.clone());
    send(cx, handle, "keyboardShortcuts");
    for (id, direction, number) in [
        ("previousProfile", NavigationDirection::Back, 3),
        ("nextProfile", NavigationDirection::Forward, 4),
    ] {
        handle.with_view(cx, |view, window, cx| {
            assert!(
                crate::settings::panes::shortcut_entries(view)
                    .iter()
                    .any(|row| row.id.as_ref() == id)
            );
            view.handle(
                Msg::Recording(Some(SharedString::new_static(id))),
                window,
                cx,
            );
        });
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        let at = gpui::point(gpui::px(200.), gpui::px(100.));
        let button = MouseButton::Navigate(direction);
        visual.simulate_mouse_down(at, button, Modifiers::none());
        visual.simulate_mouse_up(at, button, Modifiers::none());
        visual.run_until_parked();

        let state = host.store().snapshot();
        let shortcuts = crate::keybindings::MouseShortcutTable::of(&state);
        assert_eq!(shortcuts.command(number, 0), Some(id));
    }
}

#[gpui::test]
fn tab_switcher_mouse_bindings_resolve_to_directional_commands(cx: &mut TestAppContext) {
    use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
    use ardia_state::{Action, settings::SettingsPatch};

    let host = MockUiHost::fresh();
    let _ = settings(cx, host.clone());
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set(
            "mouseShortcuts",
            serde_json::json!({
                (SWITCHER_FORWARD): ["mouse:middle"],
                (SWITCHER_BACKWARD): ["mouse:4"],
            }),
        ),
        from_sync: false,
    });
    let table = crate::keybindings::MouseShortcutTable::of(&host.store().snapshot());
    assert_eq!(table.command(2, 0), Some(SWITCHER_FORWARD));
    assert_eq!(table.command(3, 0), Some(SWITCHER_BACKWARD));
}

#[gpui::test]
fn updates_rows_follow_the_old_unconfigured_build(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_updater(Some(updater(false)));
    let handle = settings(cx, host.clone());
    assert!(shown(cx, handle.into(), "toggle:autoUpdate"));
    assert!(shown(cx, handle.into(), "choice:updateChannel"));
    let title = handle.read_view(cx, |view, _| crate::settings::updates::version_title(view));
    assert_eq!(title.as_ref(), "Ardia 0.3.0 Nightly 2");
    let detail = handle.read_view(cx, |view, _| {
        crate::settings::updates::header_detail(view, "Updates")
    });
    assert_eq!(detail, Some(crate::settings::updates::NOT_SET_UP));
    host.take_calls();
    send(cx, handle, "settings:updates:auto:false");
    send(cx, handle, "settings:updates:channel:stable");
    assert!(!host.calls().iter().any(|call| matches!(
        call,
        HostCall::Update(
            crate::host::UpdateCommand::SetAutomatic(_) | crate::host::UpdateCommand::SetChannel(_)
        )
    )));
    send(cx, handle, "settings:updates:check");
    assert_eq!(
        host.calls()
            .contains(&HostCall::Update(crate::host::UpdateCommand::Check)),
        crate::settings::updates::EXPLAINS_NOT_SET_UP
    );
}

#[gpui::test]
fn configured_updates_write_through_the_host(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_updater(Some(updater(true)));
    let handle = settings(cx, host.clone());
    let detail = handle.read_view(cx, |view, _| {
        crate::settings::updates::header_detail(view, "Updates")
    });
    assert_eq!(detail, None);
    host.take_calls();
    send(cx, handle, "settings:updates:auto:false");
    send(cx, handle, "settings:updates:channel:stable");
    let calls = host.calls();
    assert!(
        calls.contains(&HostCall::Update(crate::host::UpdateCommand::SetAutomatic(
            false
        )))
    );
    assert!(
        calls.contains(&HostCall::Update(crate::host::UpdateCommand::SetChannel(
            UpdateChannel::Stable
        )))
    );
}

#[gpui::test]
fn check_now_turns_into_the_update_button_while_an_update_waits(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_updater(Some(updater(true)));
    let handle = settings(cx, host.clone());
    assert!(shown(cx, handle.into(), "updates-check-now:check"));
    host.take_calls();
    send(cx, handle, "settings:updates:install");
    assert!(
        !host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::Update(_)))
    );
    host.set_pending_update(Some(crate::host::PendingUpdate::ready("0.3.0 Nightly 3")));
    assert!(shown(cx, handle.into(), "updates-check-now:install"));
    assert!(!shown(cx, handle.into(), "updates-check-now:check"));
    send(cx, handle, "settings:updates:check");
    assert!(
        !host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::Update(_)))
    );
    send(cx, handle, "settings:updates:install");
    assert_eq!(
        host.take_calls()
            .into_iter()
            .filter(|call| matches!(call, HostCall::Update(_)))
            .collect::<Vec<_>>(),
        [HostCall::Update(crate::host::UpdateCommand::Install)]
    );
    host.set_pending_update(None);
    assert!(shown(cx, handle.into(), "updates-check-now:check"));
}

#[gpui::test]
fn the_status_line_names_the_update_the_button_installs(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let checked = UpdaterState {
        last_check_ms: Some(1_700_000_000_000.0),
        ..updater(true)
    };
    host.set_updater(Some(UpdaterState {
        switch_check: Some(UpdaterReport {
            phase: SwitchPhase::Failed,
            channel: UpdateChannel::Nightly,
            version: None,
        }),
        ..checked.clone()
    }));
    let update = PendingUpdate::ready("0.3.0 Nightly 3");
    host.set_pending_update(Some(update));
    let window = settings(cx, host.clone()).into();
    assert!(shown(cx, window, "updates-check-now:install"));
    assert!(shown(
        cx,
        window,
        "updates-status:Ardia 0.3.0 Nightly 3 is ready. Restart to finish updating."
    ));
    host.set_pending_update(None);
    assert!(shown(cx, window, "updates-check-now:check"));
    assert!(shown(
        cx,
        window,
        "updates-status:Couldn't check Nightly. Try Check Now."
    ));
    host.set_updater(Some(checked));
    host.set_pending_update(Some(PendingUpdate::downloading(
        "0.3.0 Nightly 3",
        38_400_000,
        Some(91_200_000),
    )));
    assert!(shown(
        cx,
        window,
        "updates-status:Downloading Ardia 0.3.0 Nightly 3… 42% (38.4 of 91.2 MB)"
    ));
    assert!(shown(cx, window, "updates-progress-bar"));
    host.set_pending_update(Some(PendingUpdate::extracting(
        "0.3.0 Nightly 3",
        Some(0.65),
    )));
    assert!(shown(
        cx,
        window,
        "updates-status:Preparing Ardia 0.3.0 Nightly 3… 65%"
    ));
    assert!(shown(cx, window, "updates-progress-bar"));
    host.set_pending_update(Some(PendingUpdate::available("0.3.0 Nightly 3")));
    assert!(shown(cx, window, "updates-check-now:install"));
    assert!(shown(
        cx,
        window,
        "updates-status:Ardia 0.3.0 Nightly 3 is available."
    ));
    assert!(!shown(cx, window, "updates-progress-bar"));
}

fn click_segment(
    cx: &mut TestAppContext,
    window: gpui::AnyWindowHandle,
    selector: &'static str,
    index: usize,
    count: usize,
) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    let viewport = visual.update(|window, _| window.viewport_size());
    assert!(
        bounds.bottom() <= viewport.height,
        "{selector} is scrolled into view"
    );
    let width = f32::from(bounds.size.width) / count as f32;
    let at = gpui::point(
        bounds.left() + gpui::px(width * (index as f32 + 0.5)),
        bounds.center().y,
    );
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
}

fn reveal_channel(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) {
    handle.with_view(cx, |view, _, cx| view.reveal("general.updateChannel", cx));
    cx.run_until_parked();
}

fn rendered_segments(
    cx: &mut TestAppContext,
    window: gpui::AnyWindowHandle,
) -> Vec<(String, Option<bool>, bool)> {
    window.with_view(cx, |_, window, _| window.activate_a11y_for_tests());
    cx.run_until_parked();
    window.with_view(cx, |_, window, cx| {
        window.refresh();
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let tree = window
        .with_view(cx, |_, window, _| window.a11y_tree_for_tests())
        .expect("an accessibility tree");
    ["Stable", "Nightly"]
        .into_iter()
        .map(|label| {
            let node = tree
                .nodes
                .iter()
                .map(|(_, data)| data)
                .find(|data| data.label() == Some(label))
                .unwrap_or_else(|| panic!("the {label} segment is rendered"));
            (label.to_owned(), node.is_selected(), node.is_disabled())
        })
        .collect()
}

#[gpui::test]
fn an_unconfigured_nightly_draws_nightly_in_a_disabled_picker(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_updater(Some(updater(false)));
    let handle = settings(cx, host);
    reveal_channel(cx, handle);
    assert_eq!(
        rendered_segments(cx, handle.into()),
        vec![
            ("Stable".to_owned(), Some(false), true),
            ("Nightly".to_owned(), Some(true), true),
        ]
    );
}

#[gpui::test]
fn a_configured_channel_click_switches_in_an_enabled_picker(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_updater(Some(UpdaterState {
        channel: UpdateChannel::Stable,
        ..updater(true)
    }));
    let handle = settings(cx, host.clone());
    reveal_channel(cx, handle);
    assert_eq!(
        rendered_segments(cx, handle.into()),
        vec![
            ("Stable".to_owned(), Some(true), false),
            ("Nightly".to_owned(), Some(false), false),
        ]
    );
    host.take_calls();
    click_segment(cx, handle.into(), "choice:updateChannel", 1, 2);
    assert!(
        host.calls()
            .contains(&HostCall::Update(crate::host::UpdateCommand::SetChannel(
                UpdateChannel::Nightly
            )))
    );
}

#[gpui::test]
fn updates_rows_hide_without_an_updater(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = settings(cx, host);
    assert!(!shown(cx, handle.into(), "toggle:autoUpdate"));
    assert!(!shown(cx, handle.into(), "choice:updateChannel"));
}

fn details() -> Vec<PluginDetail> {
    vec![
        PluginDetail {
            name: "cli".into(),
            title: "Command Line".into(),
            loads: true,
            official: true,
            active: true,
            removable: true,
            ..PluginDetail::default()
        },
        PluginDetail {
            name: "demo".into(),
            title: "Demo".into(),
            version: Some("1.0".into()),
            description: "Does things".into(),
            loads: true,
            removable: true,
            ..PluginDetail::default()
        },
    ]
}

#[gpui::test]
fn the_plugins_pane_lists_official_plugins_apart_from_yours(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_official_plugins(
        Some(vec![OfficialPlugin {
            name: "cli".into(),
            title: "Command Line".into(),
            blurb: "Drive Ardia from your terminal or an agent.".into(),
            icon: "terminal.fill".into(),
            state: OfficialPluginState::Installed,
            version: Some("0.6.0".into()),
            update: None,
            example: None,
        }]),
        None,
    );
    host.set_plugin_details(details());
    let handle = settings(cx, host.clone());
    click(cx, handle.into(), "settings-pane:Plugins");
    assert!(shown(cx, handle.into(), "official:cli"));
    assert!(shown(cx, handle.into(), "plugin:demo"));
    assert!(!shown(cx, handle.into(), "plugin:cli"));
    click(cx, handle.into(), "plugin:demo");
    let detail = handle.read_view(cx, |view, _| view.detail().cloned());
    assert_eq!(detail, Some(Detail::Plugin("demo".into())));
    assert!(shown(cx, handle.into(), "plugin-state"));
    assert!(shown(cx, handle.into(), "plugin-remove"));
    let title = handle.read_view(cx, |view, _| crate::settings::extras::plugin_title(view));
    assert_eq!(title.as_ref().map(|t| t.as_ref()), Some("Demo"));
    host.take_calls();
    send(cx, handle, "settings:extras:restart:demo");
    assert!(host.calls().contains(&HostCall::PluginCommand(
        "demo".into(),
        PluginCommand::Restart
    )));
}

#[gpui::test]
fn your_plugin_keeps_its_switch_while_the_official_one_of_the_same_name_is_not_installed(
    cx: &mut TestAppContext,
) {
    for state in [
        OfficialPluginState::Available,
        OfficialPluginState::ComingSoon,
    ] {
        let host = MockUiHost::fresh();
        host.set_official_plugins(
            Some(vec![OfficialPlugin {
                state,
                version: None,
                ..installed_cli(None)
            }]),
            None,
        );
        host.set_plugin_details(vec![PluginDetail {
            name: "cli".into(),
            title: "My CLI".into(),
            loads: true,
            removable: true,
            ..PluginDetail::default()
        }]);
        let handle = settings(cx, host);
        click(cx, handle.into(), "settings-pane:Plugins");
        assert!(shown(cx, handle.into(), "official:cli"), "{state:?}");
        assert!(shown(cx, handle.into(), "plugin:cli"), "{state:?}");
        assert!(shown(cx, handle.into(), "toggle:plugin:cli"), "{state:?}");
    }
}

fn installed_cli(example: Option<&str>) -> OfficialPlugin {
    OfficialPlugin {
        name: "cli".into(),
        title: "Command Line".into(),
        blurb: "Drive Ardia from your terminal or an agent.".into(),
        icon: "terminal.fill".into(),
        state: OfficialPluginState::Installed,
        version: Some("0.9.0".into()),
        update: None,
        example: example.map(str::to_owned),
    }
}

fn plugins_pane(cx: &mut TestAppContext) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    let host = MockUiHost::fresh();
    host.set_official_plugins(Some(vec![installed_cli(Some("ardia tabs"))]), None);
    host.set_plugin_details(details());
    host.set_access_disclosures(vec![crate::plugins::disclosure::AccessDisclosure {
        id: "cli".into(),
        title: "Command Line".into(),
        version: "0.9.0".into(),
        toggles: vec![crate::plugins::disclosure::ToggleState {
            toggle: crate::plugins::disclosure::AccessToggle::Enabled,
            on: false,
            available: true,
        }],
        ..Default::default()
    }]);
    let handle = settings(cx, host.clone());
    click(cx, handle.into(), "settings-pane:Plugins");
    (host, handle)
}

#[gpui::test]
fn every_installed_plugin_row_carries_the_same_on_off_switch(cx: &mut TestAppContext) {
    let (host, handle) = plugins_pane(cx);
    assert!(shown(cx, handle.into(), "official:cli"));
    assert!(shown(cx, handle.into(), "toggle:plugin:cli"));
    assert!(shown(cx, handle.into(), "toggle:plugin:demo"));
    host.take_calls();
    send(cx, handle, "settings:extras:off:cli");
    assert!(
        host.calls()
            .contains(&HostCall::TurnPluginOff("cli".into()))
    );
    send(cx, handle, "settings:extras:on:seen:cli");
    assert!(host.calls().contains(&HostCall::TurnPluginOn("cli".into())));
    host.take_calls();
    send(cx, handle, "settings:extras:on:seen:demo");
    assert!(
        host.calls().iter().any(|call| matches!(
            call,
            HostCall::Confirm { question, .. }
                if question.title == "Turn on Demo?"
                    && question.message == crate::settings::extras::NO_ACCESS_LINE
        )),
        "your own plugin asks first and lists What it gets"
    );
    assert!(
        !host
            .calls()
            .contains(&HostCall::TurnPluginOn("demo".into()))
    );
    host.set_confirm_answer(true);
    send(cx, handle, "settings:extras:on:seen:demo");
    assert!(
        host.calls()
            .contains(&HostCall::TurnPluginOn("demo".into()))
    );
    handle.with_view(cx, |view, _, cx| {
        view.extras.official_busy.push("cli".into());
        cx.notify();
    });
    assert!(shown(cx, handle.into(), "toggle:plugin:cli"));
    send(cx, handle, "settings:extras:open:cli");
    assert!(shown(cx, handle.into(), "plugin-official-status"));
}

fn cli_shown(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> crate::settings::extras::OfficialView {
    handle.read_view(cx, |view, _| {
        let plugin = crate::settings::extras::official_plugins(view)
            .into_iter()
            .find(|plugin| plugin.name == "cli")
            .expect("Command Line is listed");
        crate::settings::extras::official_shown(view, &plugin, None, None)
    })
}

#[gpui::test]
fn an_official_plugin_updating_on_its_own_reads_updating_then_its_new_version(
    cx: &mut TestAppContext,
) {
    let (host, handle) = plugins_pane(cx);
    host.stage(|staged| staged.official_installing.push("cli".into()));
    let outdated = OfficialPlugin {
        update: Some("0.11.0".into()),
        ..installed_cli(None)
    };
    host.set_official_plugins(Some(vec![outdated]), None);
    let updating = cli_shown(cx, handle);
    assert_eq!(updating.status.as_deref(), Some("Updating…"));
    assert!(updating.busy && updating.installed);
    assert_eq!(updating.action, None, "no Update… while Ardia updates it");
    send(cx, handle, "settings:extras:open:cli");
    assert!(shown(cx, handle.into(), "plugin-official-status"));
    host.stage(|staged| staged.official_installing.clear());
    let updated = OfficialPlugin {
        version: Some("0.11.0".into()),
        ..installed_cli(None)
    };
    host.set_official_plugins(Some(vec![updated]), None);
    let done = cli_shown(cx, handle);
    assert_eq!((done.status, done.action, done.busy), (None, None, false));
    assert!(
        !shown(cx, handle.into(), "plugin-official-status"),
        "the updating row and Update… are gone once it's on the new version"
    );
}

#[gpui::test]
fn why_control_stopped_shows_on_the_command_line_plugin(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.stage(|staged| {
        staged.program_control_note = Some("the engine sent a reply that couldn't be read".into());
    });
    host.set_official_plugins(Some(vec![installed_cli(None)]), None);
    host.set_plugin_details(details());
    let handle = settings(cx, host);
    click(cx, handle.into(), "settings-pane:Plugins");
    assert!(shown(cx, handle.into(), "official:cli"));
    let notes = handle.read_view(cx, |view, _| {
        [
            crate::settings::extras::control_note(view, "cli", true),
            crate::settings::extras::control_note(view, "cli", false),
            crate::settings::extras::control_note(view, "ai", true),
        ]
    });
    assert_eq!(
        notes,
        [
            Some("the engine sent a reply that couldn't be read".to_owned()),
            None,
            None
        ],
        "the reason control stopped shows on the installed Command Line row and page only"
    );
}

#[gpui::test]
fn a_plugin_that_failed_to_start_reads_on_can_be_turned_off_and_says_why(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_plugin_details(vec![PluginDetail {
        name: "demo".into(),
        title: "Demo".into(),
        loads: true,
        enabled: true,
        active: false,
        problems: vec!["main.ts threw: boom".into()],
        removable: true,
        ..PluginDetail::default()
    }]);
    let handle = settings(cx, host.clone());
    click(cx, handle.into(), "settings-pane:Plugins");
    let line = handle.read_view(cx, |view, _| {
        view.host
            .plugin_detail("demo")
            .map(|detail| crate::settings::extras::plugin_row_line(&detail))
    });
    assert!(
        line.as_deref()
            .is_some_and(|line| line.contains("main.ts threw: boom")),
        "{line:?}"
    );
    click(cx, handle.into(), "plugin:demo");
    assert!(shown(cx, handle.into(), "plugin-gets:0"));
    assert!(
        shown(cx, handle.into(), "plugin-problem:0"),
        "a startup error stays on the page even though the manifest loads"
    );
    host.take_calls();
    click(cx, handle.into(), "toggle:plugin:demo");
    assert!(
        host.calls()
            .contains(&HostCall::TurnPluginOff("demo".into())),
        "the switch reads the saved On, so pressing it turns the plugin off"
    );
}

#[gpui::test]
fn the_plugins_pane_has_no_second_access_switch_but_keeps_the_inspector(cx: &mut TestAppContext) {
    let (_, handle) = plugins_pane(cx);
    assert!(!shown(cx, handle.into(), "plugins-access"));
    assert!(!shown(cx, handle.into(), "access-card:cli"));
    assert!(shown(cx, handle.into(), "plugins-inspector"));
}

#[gpui::test]
fn what_it_gets_always_lists_the_plugins_access(cx: &mut TestAppContext) {
    let (host, handle) = plugins_pane(cx);
    click(cx, handle.into(), "official:cli");
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.detail().cloned())
            .expect("open"),
        Some(Detail::Plugin("cli".into()))
    );
    assert!(
        shown(cx, handle.into(), "plugin-gets:0"),
        "an empty list still says what it gets"
    );
    let mut listed = details();
    listed[0].consent = vec![
        crate::host::PluginLine {
            icon: "terminal".into(),
            text: "Ardia control: every tab".into(),
        },
        crate::host::PluginLine {
            icon: "terminal".into(),
            text: "Subprocesses: Puts the ardia command on your PATH".into(),
        },
    ];
    host.set_plugin_details(listed);
    handle.with_view(cx, |_, _, cx| cx.notify());
    assert!(shown(cx, handle.into(), "plugin-gets:0"));
    assert!(shown(cx, handle.into(), "plugin-gets:1"));
}

#[gpui::test]
fn the_first_agent_task_requires_an_active_linked_official_command(cx: &mut TestAppContext) {
    use crate::plugins::model::{PluginPrograms, ProgramsStatus};
    let (host, handle) = plugins_pane(cx);
    let mut listed = details();
    listed[0].programs = vec!["ardia".into()];
    host.set_plugin_details(listed.clone());
    click(cx, handle.into(), "official:cli");
    assert!(!shown(cx, handle.into(), "plugin-agent-task"));
    host.set_plugin_programs(vec![PluginPrograms {
        plugin: "cli".into(),
        title: "Command Line".into(),
        programs: vec!["ardia".into()],
        status: ProgramsStatus::Linked {
            linked: vec!["ardia".into()],
            refused: vec![],
            bin_dir: "~/.local/bin".into(),
        },
    }]);
    handle.with_view(cx, |_, _, cx| cx.notify());
    assert!(shown(cx, handle.into(), "plugin-agent-task"));
    listed[0].active = false;
    host.set_plugin_details(listed.clone());
    handle.with_view(cx, |_, _, cx| cx.notify());
    assert!(!shown(cx, handle.into(), "plugin-agent-task"));
    listed[0].active = true;
    listed[0].official = false;
    host.set_plugin_details(listed);
    handle.with_view(cx, |_, _, cx| cx.notify());
    assert!(!shown(cx, handle.into(), "plugin-agent-task"));
}

#[gpui::test]
fn the_command_line_page_holds_the_control_pill_switch_and_the_programs_you_let_in(
    cx: &mut TestAppContext,
) {
    let (host, handle) = plugins_pane(cx);
    click(cx, handle.into(), "official:cli");
    assert!(shown(cx, handle.into(), "plugin-control-pill"));
    assert!(
        !shown(cx, handle.into(), "approval:k1"),
        "no grants, no list"
    );
    assert!(host.store().snapshot().settings.show_cli_pill);
    click(cx, handle.into(), "toggle:showCliPill");
    assert!(!host.store().snapshot().settings.show_cli_pill);

    host.set_settings_value(
        crate::settings::data::SettingsQuery::ControlApprovals,
        serde_json::json!({"approvals": [{"key": "k1", "name": "python3", "signedBy": "Not signed"}], "doorbell": true}),
    );
    handle.with_view(cx, |_, _, cx| cx.notify());
    assert!(shown(cx, handle.into(), "approval:k1"));
    let chinese = crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
        crate::i18n::tr(crate::settings::data::ALLOWED_PROGRAMS_BASE).to_owned()
    });
    assert_ne!(chinese, crate::settings::data::ALLOWED_PROGRAMS_BASE);
    send(cx, handle, "settings:sub:approval:revoke:k1");
    assert!(
        host.settings_calls()
            .contains(&crate::settings::data::SettingsCall::RevokeApproval(
                "k1".into()
            ))
    );

    send(cx, handle, "settings:extras:open:demo");
    assert!(!shown(cx, handle.into(), "plugin-control-pill"));
    assert!(!shown(cx, handle.into(), "approval:k1"));

    let mut yours = details();
    yours[0].official = false;
    host.set_plugin_details(yours);
    send(cx, handle, "settings:extras:open:cli");
    assert!(shown(cx, handle.into(), "plugin-state"));
    assert!(
        !shown(cx, handle.into(), "plugin-control-pill"),
        "a plugin of yours named cli isn't Command Line"
    );
    assert!(!shown(cx, handle.into(), "approval:k1"));
}

fn setup_field_focused(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) -> bool {
    handle.with_view(cx, |view, window, cx| {
        view.extras.setup_input.focus_handle(cx).is_focused(window)
    })
}

#[gpui::test]
fn tab_leaves_the_setup_code_field_and_shift_tab_comes_back(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = settings(cx, host);
    assert!(shown(cx, handle.into(), "setup-code-field"));
    handle.with_view(cx, |view, window, cx| {
        let field = view.extras.setup_input.focus_handle(cx);
        window.focus(&field, cx);
    });
    cx.run_until_parked();
    assert!(setup_field_focused(cx, handle));
    cx.simulate_keystrokes(handle.into(), "tab");
    cx.run_until_parked();
    assert!(
        !setup_field_focused(cx, handle),
        "Tab has to leave the setup code field"
    );
    let landed = handle.with_view(cx, |_, window, cx| window.focused(cx).is_some());
    assert!(landed, "Tab has to land on the next control");
    cx.simulate_keystrokes(handle.into(), "shift-tab");
    cx.run_until_parked();
    assert!(
        setup_field_focused(cx, handle),
        "Shift-Tab comes back to the setup code field"
    );
}

#[test]
fn every_settings_text_field_hands_tab_on() {
    let mut missing = Vec::new();
    let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/settings")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("the settings sources") {
            let path = entry.expect("a settings source").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("a readable source");
            for (at, _) in source.match_indices("TextInput::new(") {
                let made = &source[at..];
                let made = &made[..made.find(';').unwrap_or(made.len())];
                if !made.contains(".tab_to_next()") && !made.contains(".multiline()") {
                    let line = source[..at].lines().count();
                    missing.push(format!("{}:{line}", path.display()));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "single-line Settings text fields that keep Tab instead of moving on: {missing:#?}"
    );
}

#[gpui::test]
fn no_plugins_shows_how_to_add_one(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = settings(cx, host);
    click(cx, handle.into(), "settings-pane:Plugins");
    assert!(shown(cx, handle.into(), "plugins-none"));
    send(cx, handle, "settings:extras:howToAdd");
    let how = handle.read_view(cx, |view, _| view.extras.how_to_add);
    assert!(how);
}

#[gpui::test]
fn a_setup_code_applies_its_settings(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = settings(cx, host.clone());
    assert!(shown(cx, handle.into(), "setup-code"));
    let mut choices = SetupChoices::default();
    choices
        .settings
        .insert("tabLayout".into(), serde_json::json!("top"));
    let code = setup_code::encode(&choices);
    handle.with_view(cx, |view, window, cx| {
        view.extras
            .setup_input
            .update(cx, |input, cx| input.set_text(&code, true, cx));
        view.extras.setup_typed = code.clone();
        let _ = window;
    });
    cx.run_until_parked();
    send(cx, handle, "settings:extras:setupCode:apply");
    let layout = host.store().snapshot().settings.tab_layout;
    assert_eq!(layout, ardia_state::model::TabLayout::Top);
    let result = handle.read_view(cx, |view, _| view.extras.setup_result.clone());
    assert!(matches!(result, Some(Ok(_))));
    send(cx, handle, "settings:extras:setupCode:apply");
    handle.with_view(cx, |view, _, cx| {
        view.extras
            .setup_input
            .update(cx, |input, cx| input.set_text("nope", true, cx));
        view.extras.setup_typed = "nope".into();
    });
    cx.run_until_parked();
    send(cx, handle, "settings:extras:setupCode:apply");
    let result = handle.read_view(cx, |view, _| view.extras.setup_result.clone());
    assert_eq!(result, Some(Err(setup_code::ERROR_SHAPE)));
}

#[gpui::test]
fn the_tab_strip_cards_show_only_with_tabs_across_the_top(cx: &mut TestAppContext) {
    use crate::settings::rows::Pane;
    use ardia_state::Action;
    use ardia_state::settings::SettingsPatch;
    let host = MockUiHost::fresh();
    let handle = settings(cx, host.clone());
    let window: gpui::AnyWindowHandle = handle.into();
    let go = |cx: &mut TestAppContext| {
        handle.with_view(cx, |view, _, cx| view.go_to(Pane::Tabs, cx));
        cx.run_until_parked();
    };
    let set = |cx: &mut TestAppContext, patch: SettingsPatch| {
        host.dispatch(Action::UpdateSettings {
            patch,
            from_sync: false,
        });
        cx.run_until_parked();
    };
    go(cx);
    assert!(!shown(cx, window, "setting:tabs.tabStripMode"));
    set(cx, SettingsPatch::new().set("tabLayout", "top"));
    go(cx);
    assert!(shown(cx, window, "card:tabs.tabStripMode:simple"));
    assert!(shown(cx, window, "card:tabs.tabStripMode:genius"));
    assert!(
        !shown(cx, window, "card:tabs.tabStripMode:classic"),
        "only installs still on Classic see its card"
    );
    click(cx, window, "card:tabs.tabStripMode:genius");
    assert_eq!(
        host.store().snapshot().settings.tab_strip_mode,
        ardia_state::settings::TabStripMode::Genius
    );
    set(cx, SettingsPatch::new().set("tabStripMode", "classic"));
    go(cx);
    assert!(shown(cx, window, "card:tabs.tabStripMode:classic"));
}

#[gpui::test]
#[cfg(target_os = "macos")]
fn a_ctrl_tab_taken_in_shortcuts_says_so_and_can_be_given_back(cx: &mut TestAppContext) {
    use crate::settings::rows::Pane;
    use ardia_state::Action;
    use ardia_state::settings::SettingsPatch;
    let host = MockUiHost::fresh();
    let handle = settings(cx, host.clone());
    let window: gpui::AnyWindowHandle = handle.into();
    let switching_tabs = |cx: &mut TestAppContext| {
        handle
            .update(cx, |view, _, cx| {
                view.go_to(Pane::Appearance, cx);
                view.reveal("tabs.ctrlTab", cx);
            })
            .expect("open");
        cx.run_until_parked();
        assert_eq!(
            handle.read_with(cx, |view, _| view.pane()).expect("open"),
            Pane::Tabs
        );
    };
    switching_tabs(cx);
    assert!(shown(cx, window, "card:tabs.ctrlTab:recent"));
    assert!(!shown(cx, window, "ctrl-tab-custom-note"));
    handle
        .update(cx, |view, _, cx| view.reveal("appearance.addressBar", cx))
        .expect("open");
    assert!(shown(cx, window, "card:appearance.addressBar:toolbar"));
    assert!(!shown(cx, window, "address-bar-menu-note"));
    let description = |cx: &mut TestAppContext| {
        handle.read_view(cx, |view, _| {
            let row = crate::settings::rows::find("shortcuts.ctrlTab").expect("row");
            crate::settings::panes::description(view, row).map(|d| d.to_string())
        })
    };
    assert_eq!(
        description(cx).as_deref(),
        Some("Goes to your recent tabs, with page previews.")
    );
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set(
            "shortcuts",
            serde_json::json!({ "nextTab": ["\t", "control"] }),
        ),
        from_sync: false,
    });
    cx.run_until_parked();
    switching_tabs(cx);
    assert!(shown(cx, window, "ctrl-tab-custom-note"));
    assert_eq!(
        description(cx).as_deref(),
        Some("Set to your own shortcuts below.")
    );
    click(cx, window, "ctrl-tab-use");
    assert!(
        host.store().snapshot().settings.shortcuts.is_empty(),
        "{:?}",
        host.store().snapshot().settings.shortcuts
    );
    switching_tabs(cx);
    assert!(!shown(cx, window, "ctrl-tab-custom-note"));
}

#[gpui::test]
fn the_on_launch_popup_offers_three_choices_and_sets_both_keys(cx: &mut TestAppContext) {
    use ardia_state::settings::OnLaunch;
    let host = MockUiHost::fresh();
    let handle = settings(cx, host.clone());
    for (pick, expected) in [
        ("unloaded", OnLaunch::KeepTabsUnloaded),
        ("close", OnLaunch::StartFresh),
        ("unloaded", OnLaunch::KeepTabsUnloaded),
        ("keep", OnLaunch::KeepWindowsAndTabs),
    ] {
        host.set_menu_pick(Some(Some(pick.into())));
        click(cx, handle.into(), "popup:general.windowsAndTabs");
        let settings = host.store().snapshot().settings.clone();
        assert_eq!(settings.on_launch(), expected, "{pick}");
        assert_eq!(
            settings.restore_tabs_unloaded,
            expected == OnLaunch::KeepTabsUnloaded,
            "{pick}"
        );
    }
    let offered = host.calls().into_iter().rev().find_map(|call| match call {
        HostCall::ShowMenu(items) => Some(items.len()),
        _ => None,
    });
    assert_eq!(offered, Some(3));
}
