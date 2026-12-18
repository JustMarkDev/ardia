use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::{
    Bounds, Entity, Hsla, Modifiers, Pixels, Point, SharedString, TestAppContext,
    VisualTestContext, WindowHandle, px, size,
};

use super::support::{OpenWindow, settings_window};
use crate::host_data::{SyncDevice, SyncStatus, SyncedProfile};
use crate::mock::{HostCall, MockUiHost};
use crate::msg::Msg;
use crate::settings::SettingsWindowView;
use crate::sync_api::{
    DeviceKind, FolderInfo, PhraseProblem, RemoteProfile, SyncAction, SyncAnswer, SyncEngineView,
    SyncState, SyncedDevice,
};
use crate::{UiHost, bind_global_keybindings};

fn open(cx: &mut TestAppContext, host: &Arc<MockUiHost>) -> WindowHandle<SettingsWindowView> {
    host.open_window(WindowKind::Main, Some("https://example.com"));
    open_settings(cx, host)
}

fn open_settings(
    cx: &mut TestAppContext,
    host: &Arc<MockUiHost>,
) -> WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    handle
}

fn run(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, command: &str) {
    handle.with_view(cx, |view, window, cx| {
        view.handle(
            Msg::Command(SharedString::from(format!("settings:sync:{command}"))),
            window,
            cx,
        )
    });
    cx.run_until_parked();
}

fn sheet(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> Option<&'static str> {
    handle.read_view(cx, |view, _| view.sync.sheet_name())
}

fn shown(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds(selector).is_some()
}

fn folder() -> FolderInfo {
    FolderInfo {
        path: "/tmp/sync-test/Ardia Sync".into(),
        default_path: "/tmp/sync-test/Ardia Sync".into(),
        icloud_available: true,
        exists: true,
        writable: true,
        ..FolderInfo::default()
    }
}

fn on(state: SyncState) -> SyncStatus {
    SyncStatus {
        loaded: true,
        enabled: true,
        folder: Some(folder().path),
        engine: SyncEngineView {
            state,
            folder_info: Some(folder()),
            ..SyncEngineView::default()
        },
        ..SyncStatus::default()
    }
}

#[gpui::test]
fn turning_on_shows_the_recovery_kit(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.queue_sync_answer(SyncAnswer::Folder(Some(folder())));
    let handle = open(cx, &host);
    assert!(shown(cx, handle, "sync-turn-on"));
    assert!(shown(cx, handle, "sync-more"));
    run(cx, handle, "turnOn");
    assert_eq!(sheet(cx, handle), Some("recoveryKit"));
    assert!(
        matches!(host.sync_actions().iter().find(|a| matches!(a, SyncAction::TurnOn { .. })), Some(SyncAction::TurnOn { folder }) if folder == "/tmp/sync-test/Ardia Sync")
    );
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::RecoveryKitPreview { width } if *width == 168.))
    );
    assert!(shown(cx, handle, "sync-kit-preview"));
    assert!(shown(cx, handle, "sync-kit-warning"));
    host.queue_sync_answer(SyncAnswer::Flag(false));
    run(cx, handle, "menu:kitCopy");
    assert!(shown(cx, handle, "sync-kit-error"));
    host.queue_sync_answer(SyncAnswer::Flag(true));
    run(cx, handle, "menu:kitCopy");
    assert!(!shown(cx, handle, "sync-kit-error"));
    host.queue_sync_answer(SyncAnswer::Path(Some(
        "/Users/me/Desktop/Ardia Recovery Kit.pdf".into(),
    )));
    run(cx, handle, "kitSave");
    assert!(shown(cx, handle, "sync-kit-saved"));
    run(cx, handle, "close");
    assert_eq!(sheet(cx, handle), None);
}

#[gpui::test]
fn a_failed_turn_on_shows_the_reason_under_the_row(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.queue_sync_answer(SyncAnswer::Folder(Some(folder())));
    let handle = open(cx, &host);
    host.queue_sync_answer(SyncAnswer::Failed(
        "Couldn’t use that folder: denied".into(),
    ));
    run(cx, handle, "turnOn");
    assert_eq!(sheet(cx, handle), None);
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.sync.failure.clone())
            .expect("open")
            .as_deref(),
        Some("Couldn’t use that folder: denied")
    );
    assert!(shown(cx, handle, "sync-failure"));
}

#[gpui::test]
fn the_phrase_sheet_counts_words_and_shows_errors(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let mut found = folder();
    found.has_sync_data = true;
    host.queue_sync_answer(SyncAnswer::Folder(Some(found)));
    let handle = open(cx, &host);
    assert!(shown(cx, handle, "sync-phrase"));
    run(cx, handle, "phrase");
    assert_eq!(sheet(cx, handle), Some("phrase"));
    assert!(shown(cx, handle, "sync-phrase-folder"));
    assert!(shown(cx, handle, "sync-phrase-change"));
    let input: Entity<crate::primitives::text_input::TextInput> = handle
        .read_view(cx, |view, _| view.sync.phrase_input.clone())
        .expect("input");
    let words = ["abandon"; 24].join(" ");
    cx.update(|cx| input.update(cx, |input, cx| input.set_text(words.clone(), false, cx)));
    cx.run_until_parked();
    host.queue_sync_answer(SyncAnswer::Phrase(Err(PhraseProblem::Checksum)));
    run(cx, handle, "phraseConnect");
    let error = handle.read_view(cx, |view, _| match &view.sync.sheet {
        Some(crate::settings::sync_sheets::SyncSheet::Phrase { error, .. }) => error.clone(),
        _ => None,
    });
    assert_eq!(
        error.as_deref(),
        Some("This recovery phrase is not valid. Please check for typos.")
    );
    host.queue_sync_answer(SyncAnswer::Phrase(Ok(())));
    run(cx, handle, "phraseConnect");
    assert_eq!(sheet(cx, handle), Some("joined"));
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::EnterPhrase { phrase, .. } if phrase.0 == words))
    );
}

#[gpui::test]
fn syncing_lists_devices_and_profiles_from_other_devices(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let mut status = on(SyncState::Updated);
    status.profiles = vec![SyncedProfile {
        profile_id: ardia_state::ProfileId::new("default"),
        enabled: true,
    }];
    status.devices = vec![SyncDevice::default()];
    status.engine.devices = vec![
        SyncedDevice {
            id: "ME".into(),
            name: "Studio".into(),
            current: true,
            ..SyncedDevice::default()
        },
        SyncedDevice {
            id: "PH".into(),
            name: "iPhone".into(),
            kind: DeviceKind::Phone,
            last_seen: Some(1),
            ..SyncedDevice::default()
        },
    ];
    status.engine.remote_profiles = vec![
        RemoteProfile {
            sync_id: "A".into(),
            name: "Work".into(),
            color: "blue".into(),
            ..RemoteProfile::default()
        },
        RemoteProfile {
            sync_id: "B".into(),
            name: "Home".into(),
            color: "green".into(),
            ..RemoteProfile::default()
        },
    ];
    host.set_sync_status(status);
    cx.run_until_parked();
    assert!(shown(cx, handle, "sync-connect"));
    assert!(shown(cx, handle, "sync-advanced"));
    assert!(shown(cx, handle, "sync-device-remove:PH"));
    assert!(shown(cx, handle, "sync-add-all"));
    assert!(shown(cx, handle, "sync-icon-on"));
    run(cx, handle, "addAll");
    let adds: Vec<String> = host
        .sync_actions()
        .into_iter()
        .filter_map(|a| match a {
            SyncAction::AddRemoteProfile(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(adds, ["A", "B"]);
    host.set_confirm_answer(true);
    run(cx, handle, "removeDevice:PH");
    assert!(host.calls().iter().any(|c| matches!(c, HostCall::Confirm { question, .. } if question.title == "Remove “iPhone” from Sync?" && question.destructive)));
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::RemoveDevice(id) if id == "PH"))
    );
}

fn with_other_devices_and_profiles() -> SyncStatus {
    let mut status = on(SyncState::Updated);
    status.engine.devices = [("first", "Phone"), ("second", "Laptop")]
        .into_iter()
        .map(|(id, name)| SyncedDevice {
            id: id.into(),
            name: name.into(),
            ..SyncedDevice::default()
        })
        .collect();
    status.engine.remote_profiles = [("first", "Personal"), ("second", "Work")]
        .into_iter()
        .map(|(id, name)| RemoteProfile {
            sync_id: id.into(),
            name: name.into(),
            ..RemoteProfile::default()
        })
        .collect();
    status
}

fn button_fills(visual: &mut VisualTestContext, bounds: Bounds<Pixels>) -> Vec<Hsla> {
    visual.update(|window, _| {
        let bounds = bounds.scale(window.scale_factor());
        let center = bounds.center();
        let near = |a: gpui::ScaledPixels, b: gpui::ScaledPixels| (a.0 - b.0).abs() <= 1.;
        window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                quad.content_mask.bounds.contains(&center)
                    && near(quad.bounds.left(), bounds.left())
                    && near(quad.bounds.right(), bounds.right())
                    && near(quad.bounds.top(), bounds.top())
                    && near(quad.bounds.bottom(), bounds.bottom())
            })
            .filter_map(|quad| quad.background.as_solid())
            .collect()
    })
}

fn hover_second_button(
    visual: &mut VisualTestContext,
    first: &'static str,
    second: &'static str,
) -> Point<Pixels> {
    visual.simulate_resize(size(px(850.), px(1200.)));
    visual.run_until_parked();
    let needed = visual.debug_bounds(second).expect(second).bottom() + px(80.);
    if needed > px(1200.) {
        visual.simulate_resize(size(px(850.), needed));
        visual.run_until_parked();
    }
    let first_bounds = visual.debug_bounds(first).expect(first);
    let second_bounds = visual.debug_bounds(second).expect(second);
    let first_rest = button_fills(visual, first_bounds);
    let second_rest = button_fills(visual, second_bounds);
    assert!(!first_rest.is_empty(), "{first} paints a fill");
    assert!(!second_rest.is_empty(), "{second} paints a fill");
    let at = second_bounds.center();
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    assert_ne!(
        button_fills(visual, second_bounds),
        second_rest,
        "{second} should highlight"
    );
    assert_eq!(
        button_fills(visual, first_bounds),
        first_rest,
        "{first} should keep its resting fill"
    );
    at
}

fn assert_only_confirmed(host: &MockUiHost, title: &str) {
    let calls = host.calls();
    let confirmations: Vec<_> = calls
        .iter()
        .filter_map(|call| match call {
            HostCall::Confirm { window, question } => Some((window.as_str(), question)),
            _ => None,
        })
        .collect();
    assert_eq!(confirmations.len(), 1);
    let (window, question) = confirmations[0];
    assert_eq!(window, crate::host::SETTINGS_WINDOW_ID);
    assert_eq!(question.title, title);
    assert!(question.destructive);
}

#[gpui::test]
fn device_remove_only_highlights_and_removes_the_clicked_device(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let host = MockUiHost::fresh();
    host.set_sync_status(with_other_devices_and_profiles());
    host.set_confirm_answer(true);
    let handle = open_settings(cx, &host);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let at = hover_second_button(
        &mut visual,
        "sync-device-remove:first",
        "sync-device-remove:second",
    );
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    assert_only_confirmed(&host, "Remove “Laptop” from Sync?");
    let actions = host.sync_actions();
    let removals: Vec<_> = actions
        .iter()
        .filter_map(|action| match action {
            SyncAction::RemoveDevice(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(removals, ["second"]);
}

#[gpui::test]
fn remote_profile_remove_only_highlights_and_removes_the_clicked_profile(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let host = MockUiHost::fresh();
    host.set_sync_status(with_other_devices_and_profiles());
    host.set_confirm_answer(true);
    let handle = open(cx, &host);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let at = hover_second_button(
        &mut visual,
        "sync-remote-remove:first",
        "sync-remote-remove:second",
    );
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    assert_only_confirmed(&host, "Remove “Work” from Sync?");
    let actions = host.sync_actions();
    let removals: Vec<_> = actions
        .iter()
        .filter_map(|action| match action {
            SyncAction::RemoveRemoteProfile(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(removals, ["second"]);
}

#[gpui::test]
fn remote_profile_add_only_highlights_and_adds_the_clicked_profile(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let host = MockUiHost::fresh();
    host.set_sync_status(with_other_devices_and_profiles());
    let handle = open(cx, &host);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let at = hover_second_button(
        &mut visual,
        "sync-remote-add:first",
        "sync-remote-add:second",
    );
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    let actions = host.sync_actions();
    let adds: Vec<_> = actions
        .iter()
        .filter_map(|action| match action {
            SyncAction::AddRemoteProfile(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(adds, ["second"]);
}

#[gpui::test]
fn reopened_connect_ignores_replies_from_the_previous_sheet(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_sync_status(on(SyncState::Updated));
    let handle = open(cx, &host);
    let image = gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        include_bytes!("../../assets/new-tab-mark.png").to_vec(),
    );
    run(cx, handle, "connect");
    for (command, answer) in [
        ("showCode", SyncAnswer::Image(None)),
        ("toggleWords", SyncAnswer::Failed("unavailable".into())),
        ("showCode", SyncAnswer::Image(Some(Arc::new(image)))),
        (
            "toggleWords",
            SyncAnswer::Words(Some(vec!["example".into(); 24])),
        ),
    ] {
        host.queue_sync_answer(answer);
        handle.with_view(cx, |view, window, cx| {
            for action in [command, "close", "connect"] {
                view.handle(
                    Msg::Command(SharedString::from(format!("settings:sync:{action}"))),
                    window,
                    cx,
                );
            }
        });
        cx.run_until_parked();
        assert!(shown(cx, handle, "sync-show-code"));
        assert!(!shown(cx, handle, "sync-words"));
        assert!(!shown(cx, handle, "sync-connect-verification"));
        assert!(!shown(cx, handle, "sync-connect-failed"));
    }
}

#[gpui::test]
fn recovery_requests_explain_empty_and_failed_replies(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    host.set_sync_status(on(SyncState::Updated));
    let handle = open(cx, &host);
    let image = gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        include_bytes!("../../assets/new-tab-mark.png").to_vec(),
    );
    for (command, empty, success) in [
        (
            "showCode",
            SyncAnswer::Image(None),
            SyncAnswer::Image(Some(Arc::new(image))),
        ),
        (
            "toggleWords",
            SyncAnswer::Words(None),
            SyncAnswer::Words(Some((0..24).map(|i| format!("w{i}")).collect())),
        ),
    ] {
        run(cx, handle, "connect");
        assert!(!shown(cx, handle, "sync-connect-verification"));
        host.queue_sync_answer(empty);
        run(cx, handle, command);
        assert!(shown(cx, handle, "sync-connect-verification"));
        assert!(shown(cx, handle, "sync-show-code"));
        assert!(!shown(cx, handle, "sync-words"));

        host.queue_sync_answer(SyncAnswer::Failed("internal details".into()));
        run(cx, handle, command);
        assert!(shown(cx, handle, "sync-connect-failed"));
        assert!(!shown(cx, handle, "sync-connect-verification"));
        assert!(shown(cx, handle, "sync-show-code"));
        assert!(!shown(cx, handle, "sync-words"));

        host.queue_sync_answer(success);
        run(cx, handle, command);
        assert_eq!(shown(cx, handle, "sync-show-code"), command != "showCode");
        assert_eq!(shown(cx, handle, "sync-words"), command == "toggleWords");
        assert!(!shown(cx, handle, "sync-connect-failed"));
        run(cx, handle, "close");
    }
}

#[gpui::test]
fn connecting_another_device_reveals_the_code_and_words(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    host.set_sync_status(on(SyncState::Updated));
    cx.run_until_parked();
    run(cx, handle, "connect");
    assert_eq!(sheet(cx, handle), Some("connect"));
    assert!(shown(cx, handle, "sync-show-code"));
    host.queue_sync_answer(SyncAnswer::Words(Some(
        (0..24).map(|i| format!("w{i}")).collect(),
    )));
    run(cx, handle, "toggleWords");
    assert!(shown(cx, handle, "sync-words"));
    run(cx, handle, "toggleWords");
    assert!(!shown(cx, handle, "sync-words"));
    run(cx, handle, "copyWords");
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::CopyRecoveryPhrase))
    );
}

fn click(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) {
    super::support::click_selector(cx, handle.into(), selector);
}

#[gpui::test]
fn sync_menus_open_in_the_window_without_native_menus(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(850.), px(1200.)));
    visual.run_until_parked();
    assert!(!host.native_menus());
    host.queue_sync_answer(SyncAnswer::Folder(Some(folder())));
    click(cx, handle, "sync-more");
    assert!(shown(cx, handle, "sync-more-menu"));
    assert!(shown(cx, handle, "sync-menu:phrase"));
    click(cx, handle, "sync-more-menu-dismiss");
    assert!(!shown(cx, handle, "sync-more-menu"));
    host.set_sync_status(on(SyncState::Updated));
    cx.run_until_parked();
    click(cx, handle, "sync-advanced");
    assert!(shown(cx, handle, "sync-advanced-menu"));
    click(cx, handle, "sync-menu:now");
    assert!(!shown(cx, handle, "sync-advanced-menu"));
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::SyncNow))
    );
    click(cx, handle, "sync-advanced");
    click(cx, handle, "sync-menu:stop");
    assert_eq!(sheet(cx, handle), Some("stop"));
    run(cx, handle, "close");
    run(cx, handle, "kit");
    assert_eq!(sheet(cx, handle), Some("recoveryKit"));
    click(cx, handle, "sync-kit-more");
    assert!(shown(cx, handle, "sync-kit-more-menu"));
    host.queue_sync_answer(SyncAnswer::Path(None));
    click(cx, handle, "sync-menu:kitText");
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::SaveRecoveryKit { text: true }))
    );
}

#[gpui::test]
fn escape_and_sync_changes_close_only_the_in_window_sync_menu(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_resize(size(px(850.), px(1200.)));
    visual.run_until_parked();
    host.set_sync_status(on(SyncState::Updated));
    cx.run_until_parked();
    let menu = |cx: &mut TestAppContext| handle.read_view(cx, |view, _| view.menu.clone());
    run(cx, handle, "kit");
    click(cx, handle, "sync-kit-more");
    assert!(shown(cx, handle, "sync-kit-more-menu"));
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert_eq!(sheet(cx, handle), Some("recoveryKit"));
    assert_eq!(menu(cx), None);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert_eq!(sheet(cx, handle), None);
    click(cx, handle, "sync-advanced");
    assert!(shown(cx, handle, "sync-advanced-menu"));
    handle
        .update(cx, |view, _, cx| view.menu_return = Some(cx.focus_handle()))
        .unwrap();
    host.set_sync_status(SyncStatus {
        loaded: true,
        ..SyncStatus::default()
    });
    cx.run_until_parked();
    assert_eq!(menu(cx), None);
    assert!(
        handle
            .update(cx, |view, window, _| view.focus.is_focused(window))
            .unwrap()
    );
    host.set_sync_status(on(SyncState::Updated));
    cx.run_until_parked();
    assert!(!shown(cx, handle, "sync-advanced-menu"));
}

#[gpui::test]
fn stopping_asks_whether_to_delete_the_data(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    host.set_sync_status(on(SyncState::Updated));
    cx.run_until_parked();
    run(cx, handle, "stop");
    assert_eq!(sheet(cx, handle), Some("stop"));
    run(cx, handle, "stopConfirm");
    assert_eq!(sheet(cx, handle), Some("deleteData"));
    run(cx, handle, "deleteData");
    assert!(
        !host
            .sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::Stop { .. })),
        "nothing is deleted until the box is ticked"
    );
    run(cx, handle, "understood");
    run(cx, handle, "deleteData");
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::Stop { delete_data: true }))
    );
    assert_eq!(sheet(cx, handle), None);
}

#[gpui::test]
fn a_locked_mac_offers_the_phrase_and_shows_why(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let mut status = on(SyncState::Locked);
    status.engine.error = Some("Enter your recovery phrase to keep syncing on this Mac.".into());
    host.set_sync_status(status);
    cx.run_until_parked();
    assert!(shown(cx, handle, "sync-phrase"));
    assert!(shown(cx, handle, "sync-error"));
    assert!(shown(cx, handle, "sync-icon-off"));
    run(cx, handle, "lockedPhrase");
    assert_eq!(sheet(cx, handle), Some("phrase"));
    assert!(!shown(cx, handle, "sync-phrase-change"));
}

fn locked_on(legacy: &str, folder_info: Option<FolderInfo>) -> SyncStatus {
    let mut status = on(SyncState::Locked);
    status.folder = Some(legacy.into());
    status.engine.folder_info = folder_info;
    status
}

fn type_words(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) -> String {
    let input: Entity<crate::primitives::text_input::TextInput> = handle
        .read_view(cx, |view, _| view.sync.phrase_input.clone())
        .expect("input");
    let words = ["abandon"; 24].join(" ");
    cx.update(|cx| input.update(cx, |input, cx| input.set_text(words.clone(), false, cx)));
    cx.run_until_parked();
    words
}

fn phrase_error(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> Option<String> {
    handle.read_view(cx, |view, _| match &view.sync.sheet {
        Some(crate::settings::sync_sheets::SyncSheet::Phrase { error, .. }) => error.clone(),
        _ => None,
    })
}

#[gpui::test]
fn a_locked_sheet_submits_to_its_saved_legacy_folder_while_it_is_disconnected(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let legacy = "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync";
    host.set_sync_status(locked_on(
        legacy,
        Some(FolderInfo {
            path: legacy.into(),
            default_path: String::new(),
            exists: false,
            writable: false,
            has_sync_data: false,
            ..folder()
        }),
    ));
    cx.run_until_parked();
    run(cx, handle, "lockedPhrase");
    assert_eq!(sheet(cx, handle), Some("phrase"));
    assert!(shown(cx, handle, "sync-phrase-folder"));
    assert!(!shown(cx, handle, "sync-phrase-change"));
    type_words(cx, handle);
    host.queue_sync_answer(SyncAnswer::Phrase(Err(PhraseProblem::FolderMissing)));
    run(cx, handle, "phraseConnect");
    assert_eq!(sheet(cx, handle), Some("phrase"));
    assert_eq!(
        phrase_error(cx, handle).as_deref(),
        Some(
            "The sync folder isn’t connected. Reconnect it or wait for it to finish syncing, then try again."
        )
    );
    host.queue_sync_answer(SyncAnswer::Phrase(Ok(())));
    run(cx, handle, "phraseConnect");
    assert_eq!(sheet(cx, handle), None);
    let sent = host
        .sync_actions()
        .iter()
        .filter(|a| matches!(a, SyncAction::EnterPhrase { folder, .. } if folder == legacy))
        .count();
    assert_eq!(sent, 2);
}

#[gpui::test]
fn a_locked_sheet_submits_to_the_saved_folder_over_stale_cached_folder_info(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let legacy = "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync";
    let stale = "/home/me/Dropbox/Old Sync";
    host.set_sync_status(locked_on(
        legacy,
        Some(FolderInfo {
            path: stale.into(),
            has_sync_data: true,
            ..folder()
        }),
    ));
    cx.run_until_parked();
    run(cx, handle, "lockedPhrase");
    let shown_folder = handle.read_view(cx, |view, _| match &view.sync.sheet {
        Some(crate::settings::sync_sheets::SyncSheet::Phrase { folder, .. }) => {
            folder.as_ref().map(|info| info.path.clone())
        }
        _ => None,
    });
    assert_eq!(shown_folder.as_deref(), Some(legacy));
    assert!(!shown(cx, handle, "sync-phrase-no-saved-folder"));
    type_words(cx, handle);
    host.queue_sync_answer(SyncAnswer::Phrase(Ok(())));
    run(cx, handle, "phraseConnect");
    let sent: Vec<String> = host
        .sync_actions()
        .into_iter()
        .filter_map(|a| match a {
            SyncAction::EnterPhrase { folder, .. } => Some(folder),
            _ => None,
        })
        .collect();
    assert_eq!(sent, vec![legacy.to_owned()]);
}

#[gpui::test]
fn a_locked_sheet_without_a_saved_folder_says_so_even_with_a_default_folder(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let mut status = on(SyncState::Locked);
    status.folder = None;
    status.engine.folder_info = Some(FolderInfo {
        has_sync_data: true,
        ..folder()
    });
    host.set_sync_status(status);
    cx.run_until_parked();
    run(cx, handle, "lockedPhrase");
    assert_eq!(sheet(cx, handle), Some("phrase"));
    assert!(shown(cx, handle, "sync-phrase-folder"));
    assert!(shown(cx, handle, "sync-phrase-no-saved-folder"));
    let placeholder = handle.read_view(cx, |view, _| match &view.sync.sheet {
        Some(crate::settings::sync_sheets::SyncSheet::Phrase { folder, change, .. }) => (folder
            .is_none())
        .then(|| crate::settings::sync_sheets::phrase_folder_placeholder(*change)),
        _ => None,
    });
    assert_eq!(
        placeholder,
        Some(crate::settings::sync_sheets::NO_SAVED_FOLDER_LABEL)
    );
    type_words(cx, handle);
    run(cx, handle, "phraseConnect");
    assert!(
        !host
            .sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::EnterPhrase { .. }))
    );
}

#[gpui::test]
fn a_locked_sheet_opened_before_the_folder_lookup_answers_uses_the_saved_folder(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let legacy = "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync";
    host.set_sync_status(locked_on(legacy, None));
    cx.run_until_parked();
    run(cx, handle, "lockedPhrase");
    assert_eq!(sheet(cx, handle), Some("phrase"));
    let folder = handle.read_view(cx, |view, _| match &view.sync.sheet {
        Some(crate::settings::sync_sheets::SyncSheet::Phrase { folder, .. }) => {
            folder.as_ref().map(|info| info.path.clone())
        }
        _ => None,
    });
    assert_eq!(folder.as_deref(), Some(legacy));
    type_words(cx, handle);
    host.queue_sync_answer(SyncAnswer::Phrase(Ok(())));
    run(cx, handle, "phraseConnect");
    assert!(host.sync_actions().iter().any(|a| matches!(
        a,
        SyncAction::EnterPhrase { folder, .. } if folder == legacy
    )));
}

#[gpui::test]
fn a_missing_folder_offers_recreate_and_reports_what_it_found(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let mut status = on(SyncState::Offline);
    status.engine.folder_info = Some(FolderInfo {
        exists: false,
        writable: false,
        ..folder()
    });
    status.engine.error = Some(crate::sync_api::unavailable_folder_error(
        status.engine.folder_info.as_ref(),
        "Mac",
    ));
    host.set_sync_status(status);
    cx.run_until_parked();
    assert!(shown(cx, handle, "sync-recreate"));
    assert!(!shown(cx, handle, "sync-connect"));
    host.set_confirm_answer(true);
    host.queue_sync_answer(SyncAnswer::Recreated(
        crate::sync_api::FolderRecreateResult::Exists,
    ));
    run(cx, handle, "recreate");
    assert!(host.calls().iter().any(|call| matches!(
        call,
        HostCall::Confirm { question, .. } if question.title == "Recreate Sync Folder?" && question.confirm == "Recreate Folder"
    )));
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::RecreateFolder))
    );
    let said = handle.read_view(cx, |view, _| view.sync.recreated.clone());
    assert_eq!(
        said,
        Some((
            "A folder already exists there. Sync will check it in a moment.".to_owned(),
            true
        ))
    );
    assert!(shown(cx, handle, "sync-failure"));
}

#[gpui::test]
fn recreate_asks_in_settings_when_no_browser_window_is_open(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open_settings(cx, &host);
    let mut status = on(SyncState::Offline);
    status.engine.folder_info = Some(FolderInfo {
        exists: false,
        ..folder()
    });
    host.set_sync_status(status);
    cx.run_until_parked();
    host.set_confirm_answer(true);
    run(cx, handle, "recreate");
    assert!(
        host.sync_actions()
            .iter()
            .any(|a| matches!(a, SyncAction::RecreateFolder)),
        "Recreate did nothing with only Settings open"
    );
}

fn phrase_folder(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> Option<String> {
    handle.read_view(cx, |view, _| match view.sync.sheet.as_ref() {
        Some(crate::settings::sync_sheets::SyncSheet::Phrase { folder, .. }) => {
            folder.as_ref().map(|info| info.path.clone())
        }
        _ => None,
    })
}

#[gpui::test]
fn the_recovery_phrase_sheet_picks_a_folder_when_none_is_set_and_uses_the_one_picked(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    run(cx, handle, "menu:phrase");
    assert_eq!(sheet(cx, handle), Some("phrase"));
    assert_eq!(phrase_folder(cx, handle), None);
    assert!(shown(cx, handle, "sync-phrase-folder"));
    assert!(shown(cx, handle, "sync-phrase-change"));

    let picked = |path: &str| FolderInfo {
        path: path.into(),
        exists: true,
        writable: true,
        has_sync_data: true,
        ..FolderInfo::default()
    };
    host.queue_sync_answer(SyncAnswer::Path(Some("/tmp/sync-test/First".into())));
    host.queue_sync_answer(SyncAnswer::Folder(Some(picked("/tmp/sync-test/First"))));
    run(cx, handle, "phraseChange");
    assert_eq!(
        phrase_folder(cx, handle).as_deref(),
        Some("/tmp/sync-test/First")
    );
    assert!(shown(cx, handle, "sync-phrase-change"));

    host.queue_sync_answer(SyncAnswer::Path(Some("/tmp/sync-test/Second".into())));
    host.queue_sync_answer(SyncAnswer::Folder(Some(picked("/tmp/sync-test/Second"))));
    run(cx, handle, "phraseChange");
    assert_eq!(
        phrase_folder(cx, handle).as_deref(),
        Some("/tmp/sync-test/Second")
    );
    let asked: Vec<String> = host
        .sync_actions()
        .into_iter()
        .filter_map(|action| match action {
            SyncAction::FolderInfo(Some(path)) => Some(path),
            _ => None,
        })
        .collect();
    assert_eq!(asked, ["/tmp/sync-test/First", "/tmp/sync-test/Second"]);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_cloud_drive_turned_off_offers_its_settings_instead(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let mut status = on(SyncState::Offline);
    status.engine.folder_info = Some(FolderInfo {
        exists: false,
        in_icloud: true,
        icloud_available: false,
        ..folder()
    });
    host.set_sync_status(status);
    cx.run_until_parked();
    assert!(shown(cx, handle, "sync-open-icloud"));
    assert!(!shown(cx, handle, "sync-recreate"));
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn an_icloud_folder_never_offers_icloud_settings_off_the_mac(cx: &mut TestAppContext) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let mut status = on(SyncState::Offline);
    status.engine.folder_info = Some(FolderInfo {
        exists: false,
        in_icloud: true,
        icloud_available: false,
        ..folder()
    });
    host.set_sync_status(status);
    cx.run_until_parked();
    assert!(!shown(cx, handle, "sync-open-icloud"));
    assert!(shown(cx, handle, "sync-recreate"));
}

#[test]
fn send_tab_and_your_devices_menus_read_like_the_old_ones() {
    use crate::popovers::context_menu::{MenuEntry, titles};
    use crate::popovers::menu_items::{send_tab_entry, tab_or_selection_with};
    use crate::sidebar::overflow_menu::overflow_menu_with;
    use crate::sync_api::{RemoteTab, RemoteTabs, SendTarget};
    let host = MockUiHost::fresh();
    let window_id = host
        .open_window(WindowKind::Main, Some("https://example.com"))
        .expect("window");
    let state = host.store().snapshot();
    let window = state.windows.get(&window_id).expect("window").clone();
    let tab = state
        .tabs
        .values()
        .find(|t| t.window_id == window_id)
        .expect("tab")
        .clone();
    let phone = SendTarget {
        id: "P".into(),
        name: "Mantra’s iPhone".into(),
        kind: DeviceKind::Phone,
        os: None,
    };
    let mac = SendTarget {
        id: "M".into(),
        name: "Studio".into(),
        kind: DeviceKind::Mac,
        os: None,
    };
    assert!(send_tab_entry(&tab, &[]).is_none());
    let one = send_tab_entry(&tab, std::slice::from_ref(&phone)).expect("one");
    assert_eq!(one.title(), Some("Send to Mantra’s iPhone"));
    let both = send_tab_entry(&tab, &[phone.clone(), mac]).expect("two");
    assert!(
        matches!(&both, MenuEntry::Submenu(sub) if sub.title.as_ref() == "Send to Device" && sub.children.len() == 2)
    );
    assert!(
        titles(&tab_or_selection_with(&state, &window, &tab.id, &[phone]))
            .iter()
            .any(|t| t == "Send to Mantra’s iPhone")
    );
    let devices = vec![RemoteTabs {
        device_id: "M".into(),
        name: "Ann’s MacBook Pro".into(),
        kind: DeviceKind::Mac,
        tabs: vec![RemoteTab {
            url: "https://a.com".into(),
            title: String::new(),
        }],
        os: None,
    }];
    let menu = titles(&overflow_menu_with(&state, &window, &devices));
    let at = menu
        .iter()
        .position(|t| t == "Your MacBook Pro Tabs")
        .expect("listed");
    assert_eq!(menu[at - 1], "Open Tabs");
    assert_eq!(menu[at + 1], "Recently Closed");
    let mut two = devices;
    two.push(RemoteTabs {
        device_id: "P".into(),
        name: "iPhone".into(),
        kind: DeviceKind::Phone,
        tabs: vec![RemoteTab {
            url: "https://b.com".into(),
            title: "B".into(),
        }],
        os: None,
    });
    assert!(
        titles(&overflow_menu_with(&state, &window, &two))
            .iter()
            .any(|t| t == "Your Devices")
    );
    let synced = |name: &str, kind: DeviceKind, os: &str| {
        let only = [RemoteTabs {
            device_id: "X".into(),
            name: name.into(),
            kind,
            tabs: two[0].tabs.clone(),
            os: Some(os.into()),
        }];
        match crate::popovers::context_menu::find(
            &overflow_menu_with(&state, &window, &only),
            &[&format!(
                "Your {} Tabs",
                crate::sync_api::device_label_for(kind, name, Some(os))
            )],
        ) {
            Some(MenuEntry::Submenu(sub)) => (sub.title.to_string(), sub.icon),
            other => panic!("{name}: {other:?}"),
        }
    };
    use crate::primitives::icons::Icon;
    assert_eq!(
        synced("Ann’s Desktop", DeviceKind::Mac, "Windows 11"),
        (
            "Your Ann’s Desktop Tabs".into(),
            Some(Icon::DesktopComputer)
        )
    );
    assert_eq!(
        synced("ThinkPad", DeviceKind::Mac, "Linux 6.8"),
        ("Your ThinkPad Tabs".into(), Some(Icon::Laptop))
    );
    assert_eq!(
        synced("Pixel 9", DeviceKind::Phone, "Android 15"),
        ("Your Android Tabs".into(), Some(Icon::Iphone))
    );
    let pc = SendTarget {
        id: "W".into(),
        name: "Office PC".into(),
        kind: DeviceKind::Mac,
        os: Some("Windows 11".into()),
    };
    match send_tab_entry(&tab, &[pc]) {
        Some(MenuEntry::Item(item)) => {
            assert_eq!(item.title.as_ref(), "Send to Office PC");
            assert_eq!(item.icon, Some(Icon::DesktopComputer));
        }
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn a_long_stall_reason_wraps_inside_the_section_instead_of_running_off_the_window(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open(cx, &host);
    let mut status = on(SyncState::Stalled);
    status.engine.error = Some(
        "sync's saved state is damaged, so sync is paused: sync-state.nns couldn't be read: /Users/someone/Library/Application Support/Ardia/sync-state.nns is 1099511627776 bytes, over the 2147483648 a sync file may be"
            .into(),
    );
    host.set_sync_status(status);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let row = visual.debug_bounds("sync-error").expect("the error row");
    let text = visual
        .debug_bounds("sync-error-text")
        .expect("the error text");
    assert!(
        text.right() <= row.right() + gpui::px(0.5),
        "the reason stays inside its row: {text:?} in {row:?}"
    );
    assert!(
        text.size.height > gpui::px(crate::primitives::tokens::line_height::caption() * 1.5),
        "the reason wraps onto more lines: {text:?}"
    );
}
