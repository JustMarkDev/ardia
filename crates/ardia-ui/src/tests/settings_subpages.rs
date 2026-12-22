use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::{SharedString, TestAppContext, WindowHandle};
use serde_json::json;

use super::support::{
    OpenWindow, click_selector as click, default_profile as profile, open_settings as settings,
    send_settings_command as send, shown,
};
use crate::UiHost;
use crate::mock::MockUiHost;
use crate::msg::Msg;
use crate::settings::SettingsWindowView;
use crate::settings::data::{SettingsCall, SettingsQuery};
use crate::settings::rows::Pane;
use crate::settings::subpages::{Detail, Sheet};

fn detail(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) -> Option<Detail> {
    handle.read_view(cx, |view, _| view.detail().cloned())
}

#[gpui::test]
fn settings_advanced_keeps_program_grants_accessible_without_the_cli(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.set_settings_value(
        SettingsQuery::ControlApprovals,
        json!({
            "approvals": [{"key":"k1", "name":"Example", "signedBy":"Not signed"}],
            "doorbell":true
        }),
    );
    click(cx, handle.into(), "settings-pane:Advanced");
    assert!(shown(cx, handle.into(), "approval:k1"));
    send(cx, handle, "settings:sub:approval:revoke:k1");
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::RevokeApproval("k1".into()))
    );
    host.set_settings_value(
        SettingsQuery::ControlApprovals,
        json!({"problem":"Unreadable", "doorbell":true}),
    );
    handle.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.run_until_parked();
    assert!(shown(cx, handle.into(), "allowed-programs"));
}

#[gpui::test]
fn settings_content_scrolls_under_a_fixed_toolbar(cx: &mut TestAppContext) {
    let (_host, handle) = settings(cx);
    let scroll = handle.read_with(cx, |view, _| view.scroll.clone()).unwrap();
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    let toolbar = visual.debug_bounds("settings-toolbar").unwrap();
    let content = visual.debug_bounds("settings-content").unwrap();
    assert_eq!(toolbar.top(), content.top());
    scroll.set_offset(gpui::point(gpui::px(0.), -toolbar.size.height));
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(scroll.offset().y < gpui::px(0.));
    assert_eq!(visual.debug_bounds("settings-toolbar"), Some(toolbar));
}

#[gpui::test]
fn linked_rows_paint_their_own_inner_corners_on_hover(cx: &mut TestAppContext) {
    use crate::primitives::tokens::{THICK_HAIRLINE, radius, space, spacing};
    use crate::scale::px;

    let _clock = super::support::SteppedClock::start();
    let (_host, handle) = settings(cx);
    click(cx, handle.into(), "settings-pane:Tabs");
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    for selector in ["settings-open:media", "settings-open:links"] {
        let row = visual.debug_bounds(selector).expect("linked row");
        visual.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
        visual.run_until_parked();
        crate::sidebar::motion_clock::advance(super::support::CLICK_REACH);
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scale = window.scale_factor();
            let inset = spacing(space::XS);
            let expected = row.inset(px(inset)).scale(scale);
            let scene = window.rendered_scene().flatten_groups();
            let inner = px(radius::card() - THICK_HAIRLINE - inset).scale(scale);
            let corners = expected.inset(gpui::ScaledPixels(1.));
            let mut seen = [false; 4];
            for fill in scene.quads.iter().filter(|q| q.bounds == expected) {
                let radii = fill.corner_radii;
                let samples = [
                    (corners.origin, radii.top_left),
                    (corners.top_right(), radii.top_right),
                    (corners.bottom_left(), radii.bottom_left),
                    (corners.bottom_right(), radii.bottom_right),
                ];
                for (index, (point, radius)) in samples.into_iter().enumerate() {
                    if fill.content_mask.bounds.contains(&point) {
                        assert_eq!(radius, inner, "{selector} at {point:?}");
                        seen[index] = true;
                    }
                }
            }
            assert_eq!(seen, [true; 4], "{selector}");
        });
    }
}

fn click_collection_add(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) {
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let card = visual
        .debug_bounds("collection-card")
        .expect("settings card");
    let button = visual.debug_bounds("collection-add").expect("add action");
    assert!(card.contains(&button.origin) && card.contains(&button.bottom_right()));
    visual.simulate_click(button.center(), gpui::Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn settings_nested_preferences_share_history_and_search_destinations(cx: &mut TestAppContext) {
    use crate::settings::subpages::Preferences;
    let (_host, handle) = settings(cx);
    for (pane, link, page, row) in [
        (
            "settings-pane:Tabs",
            "settings-open:media",
            Preferences::Media,
            "tabs.autoPictureInPicture",
        ),
        (
            "settings-pane:Tabs",
            "settings-open:links",
            Preferences::Links,
            "tabs.openLinksInLittleArdia",
        ),
        (
            "settings-pane:Appearance",
            "settings-open:toolbar",
            Preferences::Toolbar,
            "appearance.addressBar",
        ),
        (
            "settings-pane:Shortcuts",
            "settings-open:clicks",
            Preferences::Clicks,
            "shortcuts.peekModifier",
        ),
        (
            "settings-pane:Tabs",
            "settings-open:switchingTabs",
            Preferences::SwitchingTabs,
            "appearance.ctrlTab",
        ),
    ] {
        click(cx, handle.into(), pane);
        click(cx, handle.into(), link);
        let expected = Some(Detail::Preferences(page));
        assert_eq!(detail(cx, handle), expected);
        click(cx, handle.into(), "settings-back");
        assert_eq!(detail(cx, handle), None);
        click(cx, handle.into(), "settings-forward");
        assert_eq!(detail(cx, handle), expected);
        click(cx, handle.into(), "settings-back");
        handle
            .update(cx, |view, _, cx| view.reveal(row, cx))
            .expect("open");
        cx.run_until_parked();
        assert_eq!(detail(cx, handle), expected);
    }
}

#[gpui::test]
fn settings_native_menu_toggles_checked_and_unchecked_confirmations(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let original = host.store().snapshot().settings.warn_before_quitting;
    host.set_menu_pick(Some(Some("0".into())));
    for checked in [original, !original] {
        click(cx, handle.into(), "checklist:general.askBefore");
        let items = host
            .take_calls()
            .into_iter()
            .find_map(|call| match call {
                crate::HostCall::ShowMenu(items) => Some(items),
                _ => None,
            })
            .expect("native confirmation menu");
        assert_eq!(items.len(), crate::settings::rows::ASK_BEFORE.len());
        assert_eq!(items[0].checked, checked);
        assert_eq!(
            host.store().snapshot().settings.warn_before_quitting,
            !checked
        );
        assert!(!shown(cx, handle.into(), "select-panel"));
    }
}

#[gpui::test]
fn settings_confirmations_toggle_independently_without_closing_the_menu(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let original = host.store().snapshot().settings.clone();
    click(cx, handle.into(), "checklist:general.askBefore");
    {
        use crate::primitives::tokens::{THICK_HAIRLINE, line_height, space, spacing};
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        let panel = visual.debug_bounds("select-panel").expect("open checklist");
        let check = visual
            .debug_bounds("select-choice-2:check")
            .expect("leading check");
        let text = visual
            .debug_bounds("select-choice-2:title")
            .expect("checked title");
        let unchecked = visual
            .debug_bounds("select-choice-0:title")
            .expect("unchecked title");
        assert!(check.right() <= text.left());
        assert_eq!(text.left(), unchecked.left());
        let row = line_height::body() + spacing(space::M);
        let padding = spacing(space::XS) + THICK_HAIRLINE;
        assert!(
            panel.size.height <= crate::scale::px(row * 5. + padding * 2.),
            "{panel:?}"
        );
    }
    cx.simulate_keystrokes(handle.into(), "home enter");
    cx.run_until_parked();
    let changed = host.store().snapshot().settings.clone();
    assert_ne!(changed.warn_before_quitting, original.warn_before_quitting);
    assert_eq!(
        changed.warn_before_closing_window,
        original.warn_before_closing_window
    );
    assert!(shown(cx, handle.into(), "select-panel"));
    cx.simulate_keystrokes(handle.into(), "home enter escape");
    cx.run_until_parked();
    assert_eq!(
        host.store().snapshot().settings.warn_before_quitting,
        original.warn_before_quitting
    );
    assert!(!shown(cx, handle.into(), "select-panel"));
}

#[gpui::test]
fn the_passwords_row_opens_its_page_and_back_returns(cx: &mut TestAppContext) {
    let (_, handle) = settings(cx);
    click(cx, handle.into(), "settings-pane:Profiles");
    let link = crate::settings::rows::find("profiles.passwords").map(|row| row.control);
    assert_eq!(
        link,
        Some(crate::settings::rows::Control::Link(
            crate::settings::rows::Act::Command(crate::settings::subpages::OPEN_PASSWORDS)
        ))
    );
    send(cx, handle, crate::settings::subpages::OPEN_PASSWORDS);
    assert_eq!(detail(cx, handle), Some(Detail::Passwords));
    assert!(shown(cx, handle.into(), "passwords-locked"));
    click(cx, handle.into(), "settings-back");
    assert_eq!(detail(cx, handle), None);
    assert_eq!(
        handle.read_with(cx, |view, _| view.pane()).expect("open"),
        Pane::Profiles
    );
    click(cx, handle.into(), "settings-forward");
    assert_eq!(detail(cx, handle), Some(Detail::Passwords));
}

#[gpui::test]
fn unlocking_lists_passwords_and_a_click_opens_the_sheet(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:open:passwords");
    click(cx, handle.into(), "passwords-unlock");
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::UnlockPasswords(profile.clone()))
    );
    host.set_settings_value(
        SettingsQuery::PasswordsUnlocked(profile.clone()),
        json!(true),
    );
    host.set_settings_value(
        SettingsQuery::Passwords(profile),
        json!({"passwords": [{"origin": "https://github.com", "username": "ada"}]}),
    );
    host.reply_to_settings("RevealPassword", json!({"password": "hunter2"}));
    send(cx, handle, "settings:sub:open:sites");
    send(cx, handle, "settings:sub:open:passwords");
    click(cx, handle.into(), "password:0");
    let sheet = handle.read_view(cx, |view, _| view.sub.sheet.clone());
    match sheet {
        Some(Sheet::Password {
            saved, revealed, ..
        }) => {
            assert_eq!(saved.username, "ada");
            assert_eq!(revealed.as_deref(), Some("hunter2"));
        }
        other => panic!("a password sheet, got {other:?}"),
    }
    send(cx, handle, "settings:sub:sheetClose");
    assert!(
        handle
            .read_with(cx, |view, _| view.sub.sheet.is_none())
            .expect("open")
    );
}

fn open_unlocked_password_sheet(
    cx: &mut TestAppContext,
) -> (
    Arc<MockUiHost>,
    WindowHandle<SettingsWindowView>,
    ardia_state::ProfileId,
) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    click(cx, handle.into(), "settings-pane:Profiles");
    host.set_settings_value(
        SettingsQuery::PasswordsUnlocked(profile.clone()),
        json!(true),
    );
    host.set_settings_value(
        SettingsQuery::Passwords(profile.clone()),
        json!({"passwords": [{"origin": "https://github.com", "username": "ada"}]}),
    );
    send(cx, handle, "settings:sub:open:passwords");
    (host, handle, profile)
}

#[gpui::test]
fn the_passwords_search_clears_when_settings_is_left_and_reopened(cx: &mut TestAppContext) {
    use crate::tests::support::{activate, bring_forward, other_window};
    let (_, handle, _) = open_unlocked_password_sheet(cx);
    let browser = other_window(cx);
    activate(cx, handle.into());
    click(cx, handle.into(), "passwords-search");
    cx.simulate_input(handle.into(), "git");
    cx.run_until_parked();
    let query = |cx: &mut TestAppContext| {
        handle.read_view(cx, |view, cx| {
            (
                view.sub.query.clone(),
                view.sub
                    .search
                    .as_ref()
                    .map(|search| search.read(cx).text().to_owned()),
            )
        })
    };
    assert_eq!(query(cx), ("git".to_owned(), Some("git".to_owned())));
    activate(cx, browser);
    assert!(bring_forward(cx, handle.into()));
    assert_eq!(query(cx), (String::new(), Some(String::new())));
    assert_eq!(detail(cx, handle), Some(Detail::Passwords));
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-z"));
    cx.run_until_parked();
    assert_eq!(query(cx), (String::new(), Some(String::new())));
}

#[gpui::test]
fn relocking_closes_the_password_sheet_and_forgets_the_password(cx: &mut TestAppContext) {
    let (host, handle, profile) = open_unlocked_password_sheet(cx);
    host.reply_to_settings("RevealPassword", json!({"password": "hunter2"}));
    click(cx, handle.into(), "password:0");
    send(cx, handle, "settings:sub:pwEdit");
    assert!(
        handle
            .read_with(cx, |view, _| matches!(
                view.sub.sheet,
                Some(Sheet::Password {
                    revealed: Some(_),
                    editing: true,
                    ..
                })
            ) && !view.sub.fields.is_empty())
            .expect("open")
    );
    host.set_settings_value(SettingsQuery::PasswordsUnlocked(profile), json!(false));
    host.signal().emit(crate::host_data::HostTopics::SYNC);
    cx.run_until_parked();
    assert!(
        handle
            .read_with(cx, |view, _| view.sub.sheet.is_none()
                && view.sub.fields.is_empty())
            .expect("open")
    );
}

#[gpui::test]
fn a_password_that_arrives_after_relocking_is_dropped(cx: &mut TestAppContext) {
    let (host, handle, profile) = open_unlocked_password_sheet(cx);
    host.reply_to_settings("RevealPassword", json!({"password": "hunter2"}));
    let command = SharedString::from("settings:sub:password:0");
    handle.with_view(cx, |view, window, cx| {
        view.handle(Msg::Command(command), window, cx)
    });
    host.set_settings_value(SettingsQuery::PasswordsUnlocked(profile), json!(false));
    cx.run_until_parked();
    let revealed = handle.read_view(cx, |view, _| match &view.sub.sheet {
        Some(Sheet::Password { revealed, .. }) => revealed.clone(),
        _ => None,
    });
    assert_eq!(revealed, None);
}

#[gpui::test]
fn a_reveal_for_one_profile_never_fills_another_profiles_sheet(cx: &mut TestAppContext) {
    let (host, handle, _) = open_unlocked_password_sheet(cx);
    host.dispatch(ardia_state::Action::CreateProfile {
        name: "Work".to_owned(),
        color: None,
        icon: None,
    });
    cx.run_until_parked();
    let other = host
        .store()
        .snapshot()
        .profile_order
        .last()
        .cloned()
        .expect("a second profile");
    host.set_settings_value(SettingsQuery::PasswordsUnlocked(other.clone()), json!(true));
    host.set_settings_value(
        SettingsQuery::Passwords(other.clone()),
        json!({"passwords": [{"origin": "https://github.com", "username": "ada"}]}),
    );
    host.reply_to_settings(
        "RevealPassword",
        json!({"password": "first-profile-secret"}),
    );
    let command = SharedString::from("settings:sub:password:0");
    handle.with_view(cx, |view, window, cx| {
        view.handle(Msg::Command(command), window, cx);
        let saved = match &view.sub.sheet {
            Some(Sheet::Password { saved, .. }) => saved.clone(),
            other => panic!("a password sheet, got {other:?}"),
        };
        view.profile = Some(other.clone());
        view.sub.sheet = Some(Sheet::Password {
            profile: other.clone(),
            saved,
            revealed: None,
            shown: false,
            editing: false,
            busy: false,
            error: None,
        });
    });
    cx.run_until_parked();
    let revealed = handle.read_view(cx, |view, _| match &view.sub.sheet {
        Some(Sheet::Password { revealed, .. }) => revealed.clone(),
        _ => None,
    });
    assert_eq!(revealed, None);
}

#[gpui::test]
fn a_reveal_for_a_closed_sheet_never_fills_the_reopened_one(cx: &mut TestAppContext) {
    let (host, handle, _) = open_unlocked_password_sheet(cx);
    host.reply_to_settings("RevealPassword", json!({"password": "stale"}));
    let command = SharedString::from("settings:sub:password:0");
    handle.with_view(cx, |view, window, cx| {
        view.handle(Msg::Command(command), window, cx);
        let reopened = view.sub.sheet.clone();
        view.handle(Msg::Command("settings:sub:sheetClose".into()), window, cx);
        view.sub.sheet = reopened;
    });
    cx.run_until_parked();
    let revealed = handle.read_view(cx, |view, _| match &view.sub.sheet {
        Some(Sheet::Password { revealed, .. }) => revealed.clone(),
        _ => None,
    });
    assert_eq!(revealed, None);
}

#[gpui::test]
fn site_pages_set_permissions_and_clear_data(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    host.set_settings_value(
        SettingsQuery::SiteOrigins(profile.clone()),
        json!({"origins": ["https://maps.example"]}),
    );
    host.set_settings_value(
        SettingsQuery::Site(profile.clone(), "https://maps.example".into()),
        json!({"location": {"value": "ask", "isDefault": true}}),
    );
    click(cx, handle.into(), "settings-pane:Profiles");
    click(cx, handle.into(), "setting:profiles.siteSettings");
    assert_eq!(detail(cx, handle), Some(Detail::Sites));
    click(cx, handle.into(), "site:https://maps.example");
    assert_eq!(
        detail(cx, handle),
        Some(Detail::Site("https://maps.example".into()))
    );
    send(cx, handle, "settings:sub:siteSet:location:allow");
    host.reply_to_settings("ClearSiteData", json!({"cookies": 2, "storage": true}));
    send(cx, handle, "settings:sub:siteClear");
    let calls = host.settings_calls();
    assert!(calls.contains(&SettingsCall::SetSiteSetting {
        profile,
        origin: "https://maps.example".into(),
        kind: "location".into(),
        value: "allow".into(),
    }));
    let status = handle.read_view(cx, |view, _| view.sub.site_status.clone());
    assert_eq!(
        status,
        Some((
            "https://maps.example".to_owned(),
            "Cleared 2 cookies and site data.".to_owned()
        ))
    );
}

#[gpui::test]
fn custom_search_engines_add_validate_and_delete(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    click(cx, handle.into(), "settings-open:search");
    send(cx, handle, crate::settings::subpages::OPEN_OTHER_ENGINES);
    assert_eq!(detail(cx, handle), Some(Detail::OtherEngines));
    click_collection_add(cx, handle);
    send(cx, handle, "settings:sub:sheetSave");
    let error = handle.read_view(cx, |view, _| match &view.sub.sheet {
        Some(Sheet::Engine { error, .. }) => error.clone(),
        _ => None,
    });
    assert_eq!(error.as_deref(), Some("Enter a name."));
    let fields = handle.read_view(cx, |view, _| view.sub.fields.clone());
    let texts = ["Docs", "d", "https://docs.rs/releases/search?query=%s"];
    for (field, text) in fields.iter().zip(texts) {
        cx.update(|cx| field.update(cx, |input, cx| input.set_text(text, false, cx)));
    }
    send(cx, handle, "settings:sub:sheetSave");
    let engines = host
        .store()
        .snapshot()
        .settings
        .custom_search_engines
        .clone();
    assert_eq!(engines.len(), 1);
    assert_eq!(engines[0].keyword, "d");
    let id = engines[0].id.clone();
    send(cx, handle, &format!("settings:sub:engine:edit:{id}"));
    send(cx, handle, "settings:sub:engine:delete");
    assert!(
        host.store()
            .snapshot()
            .settings
            .custom_search_engines
            .is_empty()
    );
}

#[gpui::test]
fn custom_site_searches_add_edit_delete_without_changing_default_engines(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    click(cx, handle.into(), "settings-open:search");
    send(cx, handle, crate::settings::subpages::OPEN_SITE_SEARCH);
    assert_eq!(detail(cx, handle), Some(Detail::SiteSearch));
    click_collection_add(cx, handle);
    send(cx, handle, "settings:sub:sheetSave");
    let error = handle.read_view(cx, |view, _| match &view.sub.sheet {
        Some(Sheet::SiteSearch { error, .. }) => error.clone(),
        _ => None,
    });
    assert_eq!(error.as_deref(), Some("Enter a name."));
    let fields = handle.read_view(cx, |view, _| view.sub.fields.clone());
    assert_eq!(fields.len(), 4);
    let invalid = ["Prshv", "prshv", "https://prshv.com/search?q=%s", "nope"];
    for (field, text) in fields.iter().zip(invalid) {
        cx.update(|cx| field.update(cx, |input, cx| input.set_text(text, false, cx)));
    }
    send(cx, handle, "settings:sub:sheetSave");
    let color_err = handle.read_view(cx, |view, _| match &view.sub.sheet {
        Some(Sheet::SiteSearch { error, .. }) => error.clone(),
        _ => None,
    });
    assert_eq!(
        color_err.as_deref(),
        Some("Enter a hex color like #D97757.")
    );

    cx.update(|cx| fields[3].update(cx, |input, cx| input.set_text("#6366f1", false, cx)));
    send(cx, handle, "settings:sub:sheetSave");
    let snap = host.store().snapshot();
    assert_eq!(snap.settings.custom_site_searches.len(), 1);
    assert_eq!(snap.settings.custom_site_searches[0].keyword, "prshv");
    assert_eq!(
        snap.settings.custom_site_searches[0].brand_color.as_deref(),
        Some("#6366F1")
    );
    assert_eq!(snap.default_search_engine().id, "google");
    assert!(!snap.search_engines().iter().any(|e| e.keyword == "prshv"));

    let id = snap.settings.custom_site_searches[0].id.clone();
    send(cx, handle, &format!("settings:sub:siteSearch:edit:{id}"));
    let edit_fields = handle.read_view(cx, |view, _| view.sub.fields.clone());
    cx.update(|cx| edit_fields[1].update(cx, |input, cx| input.set_text("p", false, cx)));
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(
        host.store().snapshot().settings.custom_site_searches[0].keyword,
        "p"
    );

    send(cx, handle, &format!("settings:sub:siteSearch:edit:{id}"));
    send(cx, handle, "settings:sub:siteSearch:delete");
    assert!(
        host.store()
            .snapshot()
            .settings
            .custom_site_searches
            .is_empty()
    );
}

#[gpui::test]
fn addresses_save_through_the_sheet(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    host.set_settings_value(SettingsQuery::Addresses(profile), json!({"addresses": []}));
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, crate::settings::subpages::OPEN_ADDRESSES);
    click_collection_add(cx, handle);
    let fields = handle
        .read_with(cx, |view, _| view.sub.fields.clone())
        .expect("open");
    assert_eq!(fields.len(), 10);
    cx.update(|cx| fields[0].update(cx, |input, cx| input.set_text("Ada", false, cx)));
    cx.update(|cx| fields[2].update(cx, |input, cx| input.set_text("1 Main St", false, cx)));
    send(cx, handle, "settings:sub:sheetSave");
    let saved = host
        .settings_calls()
        .into_iter()
        .find_map(|call| match call {
            SettingsCall::SaveAddress { address, .. } => Some(address),
            _ => None,
        });
    let saved = saved.expect("an address was saved");
    assert_eq!(saved["name"], "Ada");
    assert_eq!(saved["street"], "1 Main St");
    assert!(handle.read_view(cx, |view, _| view.sub.sheet.is_none()));
}

fn address_editor(cx: &mut TestAppContext) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    host.set_settings_value(SettingsQuery::Addresses(profile), json!({"addresses": []}));
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, crate::settings::subpages::OPEN_ADDRESSES);
    click_collection_add(cx, handle);
    (host, handle)
}

fn type_a_name(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    name: &'static str,
) {
    let fields = handle.read_view(cx, |view, _| view.sub.fields.clone());
    cx.update(|cx| fields[0].update(cx, |input, cx| input.set_text(name, false, cx)));
}

fn open_address(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> Option<(bool, bool, String)> {
    handle.read_view(cx, |view, cx| match &view.sub.sheet {
        Some(Sheet::Address { busy, error, .. }) => {
            let name = view.sub.fields[0].read(cx).text().to_string();
            Some((*busy, error.is_some(), name))
        }
        _ => None,
    })
}

#[gpui::test]
fn an_address_that_was_not_saved_keeps_the_editor_and_what_was_typed(cx: &mut TestAppContext) {
    let (host, handle) = address_editor(cx);
    type_a_name(cx, handle, "Ada");
    host.refuse_settings("SaveAddress", "the change wasn't saved");
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(
        open_address(cx, handle),
        Some((false, true, "Ada".to_owned()))
    );
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(
        open_address(cx, handle),
        None,
        "a save that works closes the editor"
    );
}

#[gpui::test]
fn text_typed_while_an_address_saves_stays_and_updates_the_same_address(cx: &mut TestAppContext) {
    let (host, handle) = address_editor(cx);
    type_a_name(cx, handle, "Ada");
    host.hold_settings();
    send(cx, handle, "settings:sub:sheetSave");
    type_a_name(cx, handle, "Ada Lane");
    host.answer_held_settings(0, Ok(json!({"id": "a1"})));
    cx.run_until_parked();
    assert_eq!(
        open_address(cx, handle),
        Some((false, false, "Ada Lane".to_owned()))
    );
    send(cx, handle, "settings:sub:sheetSave");
    let sent: Vec<_> = host
        .settings_calls()
        .into_iter()
        .filter_map(|call| match call {
            SettingsCall::SaveAddress { address, .. } => Some((
                address["id"].as_str().map(str::to_owned),
                address["name"].clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        [
            (None, json!("Ada")),
            (Some("a1".to_owned()), json!("Ada Lane"))
        ]
    );
    host.answer_held_settings(0, Ok(json!({"id": "a1"})));
    cx.run_until_parked();
    assert_eq!(open_address(cx, handle), None);
}

#[gpui::test]
fn a_late_answer_never_touches_another_address_editor(cx: &mut TestAppContext) {
    for navigates_away in [false, true] {
        for answer in [Ok(json!({"id": "a1"})), Err("late".to_owned())] {
            let (host, handle) = address_editor(cx);
            type_a_name(cx, handle, "Ada");
            host.hold_settings();
            send(cx, handle, "settings:sub:sheetSave");
            if navigates_away {
                send(cx, handle, crate::settings::subpages::OPEN_ADDRESSES);
                assert_eq!(open_address(cx, handle), None);
            } else {
                send(cx, handle, "settings:sub:sheetClose");
            }
            click_collection_add(cx, handle);
            type_a_name(cx, handle, "Grace");
            let typing = Some((false, false, "Grace".to_owned()));
            assert_eq!(open_address(cx, handle), typing);
            host.answer_held_settings(0, answer);
            cx.run_until_parked();
            assert_eq!(open_address(cx, handle), typing);
            send(cx, handle, "settings:sub:sheetSave");
            let sent = host
                .settings_calls()
                .into_iter()
                .rev()
                .find_map(|call| match call {
                    SettingsCall::SaveAddress { address, .. } => Some(address),
                    _ => None,
                });
            assert!(sent.expect("a second save").get("id").is_none());
            host.answer_held_settings(0, Ok(json!({"id": "a2"})));
            cx.run_until_parked();
            assert_eq!(open_address(cx, handle), None);
        }
    }
}

#[gpui::test]
fn extensions_list_in_profiles_and_open_their_page(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    host.set_settings_value(
        SettingsQuery::Extensions(profile.clone()),
        json!({"extensions": [{"id": "abc", "name": "Dark Reader", "version": "4.9", "enabled": true,
            "fromWebStore": true, "mayModify": true, "permissions": ["storage"]}]}),
    );
    click(cx, handle.into(), "settings-pane:Profiles");
    handle.with_view(cx, |view, _, cx| view.reveal("profiles.extensions", cx));
    cx.run_until_parked();
    assert!(shown(cx, handle.into(), "extension:abc"));
    send(cx, handle, "settings:sub:open:extension:abc");
    assert_eq!(detail(cx, handle), Some(Detail::Extension("abc".into())));
    send(cx, handle, "settings:sub:ext:configure:pinned:true");
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::ConfigureExtension {
                profile,
                id: "abc".into(),
                options: json!({"pinned": true}),
            })
    );
}

#[gpui::test]
fn export_bookmarks_reports_where_it_saved(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.reply_to_settings(
        "ExportBookmarks",
        json!({"path": "/Users/me/Documents/Ardia Bookmarks.html"}),
    );
    click(cx, handle.into(), "settings-pane:Profiles");
    assert!(shown(cx, handle.into(), "button:profiles.exportBookmarks"));
    send(cx, handle, crate::settings::subpages::EXPORT_BOOKMARKS);
    let status = handle.read_view(cx, |view, _| view.sub.bookmarks_status.clone());
    assert_eq!(
        status.as_deref(),
        Some("Saved “Ardia Bookmarks.html” to “Documents”.")
    );
}

fn blocker_calls(host: &MockUiHost) -> Vec<crate::site::model::ContentBlockerCommand> {
    host.calls()
        .into_iter()
        .filter_map(|call| match call {
            crate::mock::HostCall::ContentBlocker(command) => Some(command),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn content_blocking_toggles_and_filter_lists_drive_the_blocker(cx: &mut TestAppContext) {
    use crate::site::model::{
        BlockerList, BlockerStats, ContentBlockerCommand, ContentBlockerView,
    };
    let (host, handle) = settings(cx);
    host.set_content_blocker(Some(ContentBlockerView {
        enabled: true,
        version: "1.60".into(),
        lists: vec![
            BlockerList {
                id: "easyprivacy".into(),
                title: "EasyPrivacy".into(),
                category: "trackers".into(),
                enabled: false,
                default_on: true,
                filters: 40,
                failed: false,
            },
            BlockerList {
                id: "easylist".into(),
                title: "EasyList".into(),
                category: "ads".into(),
                enabled: true,
                default_on: true,
                filters: 70,
                failed: false,
            },
        ],
        allowed_hosts: vec!["news.example".into()],
        stats: BlockerStats {
            ready: true,
            enabled: true,
            ..BlockerStats::default()
        },
    }));
    send(cx, handle, "settings:sub:blocker:category:trackers:true");
    assert!(
        blocker_calls(&host).contains(&ContentBlockerCommand::SetListEnabled {
            id: "easyprivacy".into(),
            enabled: true
        })
    );
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    assert_eq!(detail(cx, handle), Some(Detail::FilterLists));
    assert!(shown(cx, handle.into(), "custom-list-field"));
    send(cx, handle, "settings:sub:blocker:blockAgain:news.example");
    assert!(
        blocker_calls(&host).contains(&ContentBlockerCommand::SetAllowed {
            host: "news.example".into(),
            allowed: false
        })
    );
}

#[gpui::test]
fn filter_lists_and_try_again_update_when_blocker_answers_on_site_topic(cx: &mut TestAppContext) {
    use crate::host_data::HostTopics;
    use crate::site::model::{
        BlockerList, BlockerStats, ContentBlockerCommand, ContentBlockerView,
    };

    let (host, handle) = settings(cx);
    host.refuse_settings("ReadUserFilters", "uBlock Origin isn't answering");
    host.set_content_blocker(Some(ContentBlockerView {
        stats: BlockerStats {
            error: Some("the call timed out".into()),
            ..BlockerStats::default()
        },
        ..ContentBlockerView::default()
    }));
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    assert_eq!(detail(cx, handle), Some(Detail::FilterLists));
    assert!(shown(cx, handle.into(), "blocker-retry-button"));
    assert!(!shown(cx, handle.into(), "check:list:easylist"));

    let refreshes_before = blocker_calls(&host)
        .iter()
        .filter(|call| matches!(call, ContentBlockerCommand::Refresh))
        .count();
    host.reply_to_settings("ReadUserFilters", json!("example.com##.ad"));
    click(cx, handle.into(), "blocker-retry-button");
    let refreshes_after = blocker_calls(&host)
        .iter()
        .filter(|call| matches!(call, ContentBlockerCommand::Refresh))
        .count();
    assert!(refreshes_after > refreshes_before);

    host.set_content_blocker(Some(ContentBlockerView {
        enabled: true,
        version: "1.77.4".into(),
        lists: vec![BlockerList {
            id: "easylist".into(),
            title: "EasyList".into(),
            category: "ads".into(),
            enabled: true,
            default_on: true,
            filters: 70,
            failed: false,
        }],
        allowed_hosts: Vec::new(),
        stats: BlockerStats {
            ready: true,
            enabled: true,
            network_filters: 70,
            cosmetic_filters: 5,
            error: None,
        },
    }));
    host.signal().emit(HostTopics::SITE);

    assert!(!shown(cx, handle.into(), "blocker-retry-button"));
    assert!(shown(cx, handle.into(), "check:list:easylist"));
    let loaded = handle.read_view(cx, |view, _| {
        view.sub
            .filters_loaded
            .as_ref()
            .map(|(_, text)| text.clone())
    });
    assert_eq!(loaded.as_deref(), Some("example.com##.ad"));
}

#[gpui::test]
fn settings_opened_on_an_unanswering_blocker_asks_it_again_once(cx: &mut TestAppContext) {
    use crate::site::model::{BlockerStats, ContentBlockerCommand, ContentBlockerView};

    cx.update(crate::bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    host.set_content_blocker(Some(ContentBlockerView {
        stats: BlockerStats {
            error: Some("the launch read timed out".into()),
            ..BlockerStats::default()
        },
        ..ContentBlockerView::default()
    }));
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = super::support::settings_window(cx, shared);
    cx.run_until_parked();
    let refreshes = |host: &MockUiHost| {
        blocker_calls(host)
            .iter()
            .filter(|call| matches!(call, ContentBlockerCommand::Refresh))
            .count()
    };
    assert_eq!(
        refreshes(&host),
        1,
        "a reopened Settings asks uBlock Origin again"
    );
    handle.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.run_until_parked();
    assert_eq!(refreshes(&host), 1, "redraws never ask again on their own");
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    assert!(shown(cx, handle.into(), "blocker-retry-button"));
    let after_opening_lists = refreshes(&host);
    handle.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.run_until_parked();
    assert_eq!(
        refreshes(&host),
        after_opening_lists,
        "redraws of Filter lists never ask again on their own"
    );
}

#[gpui::test]
fn general_content_blocking_updates_when_initial_blocker_load_answers(cx: &mut TestAppContext) {
    use crate::host_data::HostTopics;
    use crate::site::model::{
        BlockerList, BlockerStats, ContentBlockerCommand, ContentBlockerView,
    };

    let (host, handle) = settings(cx);
    assert!(shown(cx, handle.into(), "toggle:general.blockAds"));
    assert!(
        blocker_calls(&host).contains(&ContentBlockerCommand::Refresh),
        "opening General asks for blocker state"
    );
    let calls_before = blocker_calls(&host).len();
    click(cx, handle.into(), "toggle:general.blockAds");
    assert_eq!(
        blocker_calls(&host).len(),
        calls_before,
        "disabled toggle does not dispatch before uBlock Origin answers"
    );

    host.set_content_blocker(Some(ContentBlockerView {
        enabled: true,
        version: "1.77.4".into(),
        lists: vec![BlockerList {
            id: "easylist".into(),
            title: "EasyList".into(),
            category: "ads".into(),
            enabled: false,
            default_on: true,
            filters: 70,
            failed: false,
        }],
        allowed_hosts: Vec::new(),
        stats: BlockerStats {
            ready: true,
            enabled: true,
            ..BlockerStats::default()
        },
    }));
    host.signal().emit(HostTopics::SITE);
    assert!(shown(cx, handle.into(), "toggle:general.blockAds"));
    click(cx, handle.into(), "toggle:general.blockAds");
    assert!(
        blocker_calls(&host).contains(&ContentBlockerCommand::SetListEnabled {
            id: "easylist".into(),
            enabled: true,
        })
    );
}

#[gpui::test]
fn crash_details_show_the_identity_and_reset_it(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.set_settings_value(
        SettingsQuery::SavedInstallId,
        json!({"installId": "abc-123"}),
    );
    host.reply_to_settings("ResetAnonymousId", json!({"installId": "fresh-id"}));
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_CRASH_DETAILS,
    );
    assert_eq!(detail(cx, handle), Some(Detail::CrashDetails));
    click(cx, handle.into(), "identity-reset");
    click(cx, handle.into(), "reset-confirm");
    let sheet = handle.read_view(cx, |view, _| view.sub.sheet.clone());
    let name = crate::report::identity::anonymous_identity("fresh-id").name;
    assert_eq!(sheet, Some(Sheet::ResetId { done: Some(name) }));
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::ResetAnonymousId)
    );
}

#[gpui::test]
fn crash_details_show_a_running_watch_and_stop_it(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.set_settings_value(
        SettingsQuery::SavedInstallId,
        json!({"installId": "abc-123", "watch": {"report": "FB-9", "until": 1_800_000_000_000_i64, "turnedSharingOn": true}}),
    );
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_CRASH_DETAILS,
    );
    assert!(shown(cx, handle.into(), "watch-stop"));
    click(cx, handle.into(), "watch-stop");
    assert!(host.settings_calls().contains(&SettingsCall::StopWatch));
    let status = crate::settings::data::watch_status(
        &json!({"watch": {"report": "FB-9", "until": 0, "turnedSharingOn": false}}),
    )
    .expect("watch");
    assert_eq!(
        crate::settings::data::watch_row_detail(&status, "May 1 at 9:00\u{202f}AM"),
        "Following FB-9 until May 1 at 9:00\u{202f}AM."
    );
    assert!(
        crate::settings::data::watch_status(&json!({"installId": "abc-123", "watch": null}))
            .is_none()
    );
}

#[gpui::test]
fn search_controls_target_the_profile_that_owns_the_extension(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let (owner, _) = open_second_profile_window(&host, cx);
    host.dispatch(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set(
            "extensionSearchEngines",
            json!([{"profile": owner.as_str(), "extensionId": "ext1", "extensionName": "Bing Plus",
                "name": "Bing", "keyword": "b", "url": "https://bing.com/?q=%s", "isDefault": true}]),
        ),
        from_sync: false,
    });
    click(cx, handle.into(), "settings-pane:Profiles");
    handle.with_view(cx, |view, _, cx| view.reveal("profiles.searchEngine", cx));
    cx.run_until_parked();
    assert!(shown(cx, handle.into(), "setting:general.searchControlled"));
    assert_ne!(profile(&host), owner);
    send(cx, handle, "settings:sub:searchController:disable");
    let profile = owner;
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::SetExtensionEnabled {
                profile,
                id: "ext1".into(),
                enabled: false,
            })
    );
}

fn open_second_profile_window(
    host: &MockUiHost,
    cx: &mut TestAppContext,
) -> (ardia_state::ProfileId, ardia_state::WindowId) {
    host.dispatch(ardia_state::Action::CreateProfile {
        name: "Work".to_owned(),
        color: None,
        icon: None,
    });
    let work = host
        .store()
        .snapshot()
        .profile_order
        .last()
        .cloned()
        .expect("a second profile");
    let window = host
        .store()
        .dispatch(ardia_state::Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(work.clone()),
            url: Some("https://example.org".to_owned()),
            frame: None,
        })
        .ok()
        .and_then(|outcome| outcome.window)
        .expect("a Work window");
    cx.run_until_parked();
    (work, window)
}

fn focus(host: &MockUiHost, cx: &mut TestAppContext, window: &ardia_state::WindowId) {
    host.dispatch(ardia_state::Action::FocusWindow {
        window: window.clone(),
    });
    cx.run_until_parked();
}

fn shown_profile(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> Option<ardia_state::ProfileId> {
    handle.read_view(cx, |view, _| crate::settings::panes::selected_profile(view))
}

#[gpui::test]
fn allowing_subdomains_after_a_focus_change_grants_only_the_opening_profile(
    cx: &mut TestAppContext,
) {
    let (host, handle) = settings(cx);
    let opener = profile(&host);
    let first_window = host
        .store()
        .snapshot()
        .main_window_for(None)
        .cloned()
        .expect("the first window");
    let (work, work_window) = open_second_profile_window(&host, cx);
    for profile in [opener.clone(), work.clone()] {
        host.set_settings_value(
            SettingsQuery::Extensions(profile),
            json!({"extensions": [{"id": "abc", "name": "Dark Reader", "version": "4.9", "enabled": true,
                "fromWebStore": true, "mayModify": true, "permissions": ["storage"],
                "siteAccess": "ON_SPECIFIC_SITES", "sites": []}]}),
        );
    }
    focus(&host, cx, &first_window);
    assert_eq!(shown_profile(cx, handle), Some(opener.clone()));
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:open:extension:abc");
    host.refuse_settings(
        "ConfigureExtension",
        ardia_state::extension_rules::NOT_ASKED,
    );
    send(cx, handle, "settings:sub:ext:addSite");
    click(cx, handle.into(), "add-site-field");
    cx.simulate_input(handle.into(), "facebook.com");
    click(cx, handle.into(), "sub-sheet-save");
    assert!(shown(cx, handle.into(), "add-site-subdomains"));

    focus(&host, cx, &work_window);
    assert_eq!(shown_profile(cx, handle), Some(work));
    click(cx, handle.into(), "add-site-subdomains");
    let granted_to: Vec<_> = host
        .settings_calls()
        .into_iter()
        .filter_map(|call| match call {
            SettingsCall::ConfigureExtension {
                profile,
                id,
                options,
            } if id == "abc" && options["grantSite"] == "*://*.facebook.com/*" => Some(profile),
            _ => None,
        })
        .collect();
    assert_eq!(granted_to, [opener]);
}

#[gpui::test]
fn focusing_another_profiles_window_moves_settings_to_that_profile(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let first = profile(&host);
    let first_window = host
        .store()
        .snapshot()
        .main_window_for(None)
        .cloned()
        .expect("the first window");
    let (work, work_window) = open_second_profile_window(&host, cx);
    focus(&host, cx, &first_window);
    assert_eq!(shown_profile(cx, handle), Some(first));
    focus(&host, cx, &work_window);
    assert_eq!(shown_profile(cx, handle), Some(work));
}

fn revealed_sheet_then_focus_work(
    cx: &mut TestAppContext,
) -> (
    Arc<MockUiHost>,
    WindowHandle<SettingsWindowView>,
    ardia_state::ProfileId,
) {
    let (host, handle, opener) = open_unlocked_password_sheet(cx);
    let first_window = host
        .store()
        .snapshot()
        .main_window_for(None)
        .cloned()
        .expect("the first window");
    let (work, work_window) = open_second_profile_window(&host, cx);
    focus(&host, cx, &first_window);
    host.set_settings_value(SettingsQuery::PasswordsUnlocked(work.clone()), json!(true));
    host.set_settings_value(
        SettingsQuery::Passwords(work.clone()),
        json!({"passwords": [{"origin": "https://github.com", "username": "ada"}]}),
    );
    host.reply_to_settings("RevealPassword", json!({"password": "hunter2"}));
    click(cx, handle.into(), "password:0");
    focus(&host, cx, &work_window);
    assert_eq!(shown_profile(cx, handle), Some(work));
    let revealed = handle.read_view(cx, |view, _| match &view.sub.sheet {
        Some(Sheet::Password { revealed, .. }) => revealed.clone(),
        _ => None,
    });
    assert_eq!(revealed.as_deref(), Some("hunter2"));
    (host, handle, opener)
}

#[gpui::test]
fn relocking_the_opening_profile_closes_its_sheet_after_settings_moves_on(cx: &mut TestAppContext) {
    let (host, handle, opener) = revealed_sheet_then_focus_work(cx);
    host.set_settings_value(SettingsQuery::PasswordsUnlocked(opener), json!(false));
    host.signal().emit(crate::host_data::HostTopics::SYNC);
    cx.run_until_parked();
    assert!(
        handle
            .read_with(cx, |view, _| view.sub.sheet.is_none())
            .expect("open")
    );
}

#[gpui::test]
fn deleting_from_a_sheet_removes_the_opening_profiles_password(cx: &mut TestAppContext) {
    let (host, handle, opener) = revealed_sheet_then_focus_work(cx);
    host.set_confirm_answer(true);
    send(cx, handle, "settings:sub:pwDelete");
    let removed: Vec<_> = host
        .settings_calls()
        .into_iter()
        .filter_map(|call| match call {
            SettingsCall::RemovePassword { profile, .. } => Some(profile),
            _ => None,
        })
        .collect();
    assert_eq!(removed, vec![opener]);
}

#[gpui::test]
fn saving_an_edit_updates_the_opening_profiles_password(cx: &mut TestAppContext) {
    let (host, handle, opener) = revealed_sheet_then_focus_work(cx);
    send(cx, handle, "settings:sub:pwEdit");
    send(cx, handle, "settings:sub:sheetSave");
    let updated: Vec<_> = host
        .settings_calls()
        .into_iter()
        .filter_map(|call| match call {
            SettingsCall::UpdatePassword { profile, .. } => Some(profile),
            _ => None,
        })
        .collect();
    assert_eq!(updated, vec![opener]);
}

#[gpui::test]
fn a_password_edit_that_fails_keeps_the_editor_open_and_says_so(cx: &mut TestAppContext) {
    let (host, handle, _) = revealed_sheet_then_focus_work(cx);
    let editor = |cx: &mut TestAppContext| {
        handle.read_view(cx, |view, _| match &view.sub.sheet {
            Some(Sheet::Password {
                editing,
                busy,
                error,
                ..
            }) => Some((*editing, *busy, error.is_some())),
            _ => None,
        })
    };
    send(cx, handle, "settings:sub:pwEdit");
    host.refuse_settings("UpdatePassword", "the store didn't take the change");
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(editor(cx), Some((true, false, true)));
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(editor(cx), None, "a save that works closes the editor");
}

#[gpui::test]
fn bundled_content_blocker_detail_options_open_filter_lists(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let first = profile(&host);
    let blocker = crate::settings::destination::BUNDLED_CONTENT_BLOCKER_ID;
    host.set_settings_value(
        SettingsQuery::Extensions(first.clone()),
        json!({"extensions": [{
            "id": blocker,
            "name": "uBlock Origin",
            "version": "1.77.4.43",
            "enabled": true,
            "location": "HELIUM_COMPONENT",
            "optionsUrl": format!("chrome-extension://{blocker}/dashboard.html"),
            "mayModify": true
        }]}),
    );
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, &format!("settings:profile:{first}"));
    send(
        cx,
        handle,
        &format!("settings:sub:open:extension:{blocker}"),
    );
    let tabs_before = host.store().snapshot().tabs.len();
    click(cx, handle.into(), "ext-options-open");
    cx.run_until_parked();
    assert_eq!(host.store().snapshot().tabs.len(), tabs_before);
    assert_eq!(
        handle.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::General
    );
    assert_eq!(detail(cx, handle), Some(Detail::FilterLists));
}

#[gpui::test]
fn extension_links_open_in_settings_profile_and_create_window_when_missing(
    cx: &mut TestAppContext,
) {
    let (host, handle) = settings(cx);
    let first = profile(&host);
    let first_window = host
        .store()
        .snapshot()
        .main_window_for(None)
        .cloned()
        .expect("the first window");
    let (work, work_window) = open_second_profile_window(&host, cx);
    let ext_id = "abcdefghijklmnopabcdefghijklmnop";
    let store_url = ardia_state::extension_rules::web_store_detail_url(ext_id);
    let options_url = format!("chrome-extension://{ext_id}/options.html");
    host.set_settings_value(
        SettingsQuery::Extensions(first.clone()),
        json!({"extensions": [{
            "id": ext_id,
            "name": "Dark Reader",
            "version": "4.9",
            "enabled": true,
            "location": "FROM_STORE",
            "optionsUrl": options_url,
            "mayModify": true
        }]}),
    );

    focus(&host, cx, &work_window);
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, &format!("settings:profile:{first}"));
    assert_eq!(shown_profile(cx, handle), Some(first.clone()));
    send(cx, handle, &format!("settings:sub:open:extension:{ext_id}"));

    let work_tabs_before = host.store().snapshot().windows[&work_window].tab_ids.len();
    let first_tabs_before = host.store().snapshot().windows[&first_window].tab_ids.len();
    click(cx, handle.into(), "ext-store-open");

    let state = host.store().snapshot();
    assert_eq!(state.windows[&work_window].tab_ids.len(), work_tabs_before);
    assert_eq!(
        state.windows[&first_window].tab_ids.len(),
        first_tabs_before + 1
    );
    let opened = state
        .active_tab(first_window.as_str())
        .expect("opened store tab");
    assert_eq!(opened.profile_id, first);
    assert_eq!(opened.url, store_url);

    focus(&host, cx, &work_window);
    send(cx, handle, &format!("settings:profile:{first}"));
    click(cx, handle.into(), "ext-options-open");

    let state = host.store().snapshot();
    assert_eq!(state.windows[&work_window].tab_ids.len(), work_tabs_before);
    let opened_options = state
        .active_tab(first_window.as_str())
        .expect("opened options tab");
    assert_eq!(opened_options.profile_id, first);
    assert_eq!(opened_options.url, options_url);

    host.dispatch(ardia_state::Action::CloseWindow {
        window: first_window,
    });
    cx.run_until_parked();
    focus(&host, cx, &work_window);
    assert_eq!(host.store().snapshot().windows.len(), 1);
    assert_eq!(
        host.store().snapshot().windows[&work_window].profile_id,
        work
    );
    send(cx, handle, &format!("settings:profile:{first}"));
    assert_eq!(shown_profile(cx, handle), Some(first.clone()));

    click(cx, handle.into(), "ext-store-open");

    let state = host.store().snapshot();
    assert_eq!(state.windows[&work_window].tab_ids.len(), work_tabs_before);
    let created = state
        .window_order
        .iter()
        .find(|id| **id != work_window)
        .cloned()
        .expect("created a window for the Settings profile");
    assert_eq!(state.windows[&created].kind, WindowKind::Main);
    assert_eq!(state.windows[&created].profile_id, first);
    let created_tab = state.active_tab(created.as_str()).expect("created tab");
    assert_eq!(created_tab.profile_id, first);
    assert_eq!(created_tab.url, store_url);

    host.dispatch(ardia_state::Action::CloseWindow { window: created });
    cx.run_until_parked();
    focus(&host, cx, &work_window);
    send(cx, handle, "settings:back");
    send(cx, handle, &format!("settings:profile:{first}"));
    handle.with_view(cx, |view, _, cx| view.reveal("profiles.webStore", cx));
    cx.run_until_parked();
    click(cx, handle.into(), "button:profiles.webStore");

    let state = host.store().snapshot();
    assert_eq!(state.windows[&work_window].tab_ids.len(), work_tabs_before);
    let store_window = state
        .window_order
        .iter()
        .find(|id| **id != work_window)
        .cloned()
        .expect("created a window for Open Web Store");
    assert_eq!(state.windows[&store_window].profile_id, first);
    let store_tab = state
        .active_tab(store_window.as_str())
        .expect("web store tab");
    assert_eq!(store_tab.profile_id, first);
    assert!(
        store_tab
            .url
            .starts_with("https://chromewebstore.google.com")
    );
}

#[gpui::test]
fn a_site_zoom_reset_asks_for_the_default_instead_of_sending_a_level(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    host.set_settings_value(
        SettingsQuery::SiteOrigins(profile.clone()),
        json!({"origins": ["https://maps.example"]}),
    );
    host.set_settings_value(
        SettingsQuery::Zooms(profile.clone()),
        json!({"levels": {"maps.example": 2.0}}),
    );
    click(cx, handle.into(), "settings-pane:Profiles");
    click(cx, handle.into(), "setting:profiles.siteSettings");
    click(cx, handle.into(), "site:https://maps.example");
    send(cx, handle, "settings:sub:zoomReset:maps.example");
    assert!(host.settings_calls().contains(&SettingsCall::ResetZoom {
        profile,
        host: "maps.example".into(),
    }));
}

#[gpui::test]
fn a_checkbox_row_caption_lines_up_with_the_checkbox_label(cx: &mut TestAppContext) {
    use crate::site::model::{BlockerList, BlockerStats, ContentBlockerView};
    let (host, handle) = settings(cx);
    host.set_content_blocker(Some(ContentBlockerView {
        enabled: true,
        version: "1.60".into(),
        lists: vec![BlockerList {
            id: "easylist".into(),
            title: "EasyList".into(),
            category: "ads".into(),
            enabled: true,
            default_on: true,
            filters: 70,
            failed: false,
        }],
        stats: BlockerStats {
            ready: true,
            enabled: true,
            ..BlockerStats::default()
        },
        ..ContentBlockerView::default()
    }));
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let check = visual
        .debug_bounds("check:list:easylist")
        .expect("the list's checkbox");
    let caption = visual
        .debug_bounds("list:easylist:detail")
        .expect("the list's caption");
    assert_eq!(
        f32::from(caption.left() - check.left()),
        crate::primitives::controls::check_label_inset()
    );
}
