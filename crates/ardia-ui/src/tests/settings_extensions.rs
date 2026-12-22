use gpui::{TestAppContext, WindowHandle};
use serde_json::json;

use super::support::{
    OpenWindow, click_selector as click, default_profile as profile, open_settings as settings,
    send_settings_command as send, sheet, shown,
};
use crate::UiHost;
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::data::{SettingsCall, SettingsQuery};
use crate::settings::subpages::{Detail, Sheet};

fn type_into_first_field(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    text: &str,
) {
    let fields = handle.read_view(cx, |view, _| view.sub.fields.clone());
    let text = text.to_owned();
    cx.update(|cx| fields[0].update(cx, |input, cx| input.set_text(text, false, cx)));
    cx.run_until_parked();
}

fn extension(host: &MockUiHost, site_access: &str, sites: &[&str]) {
    host.set_settings_value(
        SettingsQuery::Extensions(profile(host)),
        json!({"extensions": [{"id": "abc", "name": "Dark Reader", "version": "4.9", "enabled": true,
            "fromWebStore": true, "mayModify": true, "permissions": ["storage"],
            "siteAccess": site_access, "sites": sites}]}),
    );
}

#[gpui::test]
fn the_extensions_more_menu_offers_link_and_unpacked(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    click(cx, handle.into(), "settings-pane:Profiles");
    handle.with_view(cx, |view, _, cx| view.reveal("profiles.extensions", cx));
    cx.run_until_parked();
    assert!(shown(cx, handle.into(), "extensions-more"));
    let titles: Vec<String> = crate::settings::add_extension::more_menu_items()
        .into_iter()
        .map(|item| item.title)
        .collect();
    assert_eq!(titles, ["Add from a Link…", "Load Unpacked Extension…"]);
    let link = "https://chromewebstore.google.com/detail/ublock/abc";
    let asked = |host: &MockUiHost| {
        host.settings_calls()
            .contains(&SettingsCall::AddExtensionFromLink(
                profile(host),
                link.into(),
            ))
    };
    host.set_menu_pick(Some(Some("link".into())));
    for nothing in [None, Some("  ".to_owned())] {
        host.set_prompt_answer(Some(nothing));
        click(cx, handle.into(), "extensions-more");
        assert_eq!(host.settings_calls(), []);
    }
    host.set_prompt_answer(Some(Some(format!(" {link} "))));
    click(cx, handle.into(), "extensions-more");
    assert!(asked(&host));
}

#[gpui::test]
fn a_bad_store_link_shows_the_old_error_dialog(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.reply_to_settings(
        "AddExtensionFromLink",
        json!({"error": ardia_state::extension_rules::NOT_A_STORE_LINK}),
    );
    host.set_prompt_answer(Some(Some("https://example.com".into())));
    host.set_menu_pick(Some(Some("link".into())));
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:ext:more");
    assert!(shown(cx, handle.into(), "extension-install-error"));
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(sheet(cx, handle), None);
}

#[gpui::test]
fn loading_unpacked_asks_then_installs_into_the_profile(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.reply_to_settings(
        "ChooseUnpackedExtension",
        json!({"name": "Tidy", "path": "/tmp/tidy", "warnings": ["Read your browsing history"]}),
    );
    host.set_menu_pick(Some(Some("unpacked".into())));
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:ext:more");
    assert!(shown(cx, handle.into(), "extension-install-path"));
    assert!(matches!(
        sheet(cx, handle),
        Some(Sheet::ExtensionInstall { ref name, ref warnings, .. })
            if name == "Tidy" && warnings == &["Read your browsing history".to_owned()]
    ));
    send(cx, handle, "settings:sub:sheetSave");
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::InstallUnpackedExtension {
                profile: profile(&host),
                path: "/tmp/tidy".into(),
            })
    );
    assert_eq!(sheet(cx, handle), None);
}

#[gpui::test]
fn add_site_validates_then_grants_the_site(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    extension(&host, "ON_SPECIFIC_SITES", &["*://a.com/*"]);
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:open:extension:abc");
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.detail().cloned())
            .expect("open"),
        Some(Detail::Extension("abc".into()))
    );
    send(cx, handle, "settings:sub:ext:addSite");
    assert!(shown(cx, handle.into(), "add-site-field"));
    type_into_first_field(cx, handle, "example.com:8080");
    send(cx, handle, "settings:sub:sheetSave");
    assert!(shown(cx, handle.into(), "add-site-error"));
    type_into_first_field(cx, handle, "https://*.example.com");
    send(cx, handle, "settings:sub:sheetSave");
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::ConfigureExtension {
                profile: profile(&host),
                id: "abc".into(),
                options: json!({"siteAccess": "specificSites", "grantSite": "https://*.example.com/*"}),
            })
    );
    assert_eq!(sheet(cx, handle), None);
}

fn grants(host: &MockUiHost) -> Vec<serde_json::Value> {
    host.settings_calls()
        .into_iter()
        .filter_map(|call| match call {
            SettingsCall::ConfigureExtension { options, .. } => options.get("grantSite").cloned(),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_site_the_extension_asks_for_only_under_subdomains_is_offered_with_them(
    cx: &mut TestAppContext,
) {
    let sharing = super::usage_sharing::sharing_on("site-subdomain-offer");
    let (host, handle) = settings(cx);
    extension(&host, "ON_SPECIFIC_SITES", &[]);
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:open:extension:abc");
    let _ = sharing.taken();
    host.refuse_settings(
        "ConfigureExtension",
        "This extension doesn't ask for that site",
    );
    send(cx, handle, "settings:sub:ext:addSite");
    type_into_first_field(cx, handle, "facebook.com");
    send(cx, handle, "settings:sub:sheetSave");
    assert!(matches!(
        sheet(cx, handle),
        Some(Sheet::AddSite { offer: Some(ref wide), saving: false, .. }) if wide == "*://*.facebook.com/*"
    ));
    assert!(shown(cx, handle.into(), "add-site-subdomains"));
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(grants(&host), [json!("*://facebook.com/*")]);
    click(cx, handle.into(), "add-site-subdomains");
    assert_eq!(
        grants(&host),
        [json!("*://facebook.com/*"), json!("*://*.facebook.com/*")]
    );
    assert_eq!(sheet(cx, handle), None);
    let counted = sharing.taken();
    let count = |field| super::usage_sharing::Sharing::count_of(&counted, field);
    assert_eq!(count("extension_site_subdomain_offers"), 1);
    assert_eq!(count("extension_sites_added_with_subdomains"), 1);
    assert_eq!(count("extension_sites_added"), 1);
    assert_eq!(count("extension_site_change_failures"), 0);
}

#[gpui::test]
fn editing_the_site_takes_the_subdomain_offer_away(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    extension(&host, "ON_SPECIFIC_SITES", &[]);
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:open:extension:abc");
    host.refuse_settings(
        "ConfigureExtension",
        "This extension doesn't ask for that site.",
    );
    send(cx, handle, "settings:sub:ext:addSite");
    type_into_first_field(cx, handle, "facebook.com");
    send(cx, handle, "settings:sub:sheetSave");
    assert!(shown(cx, handle.into(), "add-site-subdomains"));
    click(cx, handle.into(), "add-site-field");
    cx.simulate_input(handle.into(), "x");
    assert!(!shown(cx, handle.into(), "add-site-subdomains"));
    assert!(matches!(
        sheet(cx, handle),
        Some(Sheet::AddSite {
            offer: None,
            error: None,
            ..
        })
    ));
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(
        grants(&host),
        [json!("*://facebook.com/*"), json!("*://facebook.comx/*")]
    );
    assert_eq!(sheet(cx, handle), None);
}

#[gpui::test]
fn cancelling_the_add_site_sheet_counts_a_picker_cancel(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("site-picker-cancel");
    let (host, handle) = settings(cx);
    extension(&host, "ON_SPECIFIC_SITES", &["*://a.com/*"]);
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:open:extension:abc");
    let _ = sharing.taken();
    send(cx, handle, "settings:sub:ext:addSite");
    assert!(shown(cx, handle.into(), "add-site-field"));
    send(cx, handle, "settings:sub:sheetClose");
    assert_eq!(sheet(cx, handle), None);
    assert_eq!(sharing.take_one("extension_site_picker_cancels"), 1);
    send(cx, handle, "settings:sub:ext:addSite");
    type_into_first_field(cx, handle, "https://example.com");
    send(cx, handle, "settings:sub:sheetSave");
    assert_eq!(sheet(cx, handle), None);
    assert_eq!(sharing.take_one("extension_site_picker_cancels"), 0);
}

#[gpui::test]
fn removing_a_site_revokes_it_like_the_engine_expects(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    extension(&host, "ON_SPECIFIC_SITES", &["*://a.com/*"]);
    click(cx, handle.into(), "settings-pane:Profiles");
    send(cx, handle, "settings:sub:open:extension:abc");
    send(cx, handle, "settings:sub:ext:removeSite:*://a.com/*");
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::ConfigureExtension {
                profile: profile(&host),
                id: "abc".into(),
                options: json!({"revokeSite": "*://a.com/*"}),
            })
    );
}

#[gpui::test]
fn hidden_elements_list_by_host_and_show_again_restores_them(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    host.set_settings_value(
        SettingsQuery::HiddenElements(profile.clone()),
        json!([
            "news.com##div.ad",
            "news.com##aside > p:nth-of-type(2)",
            "blog.org##.banner"
        ]),
    );
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    assert!(shown(cx, handle.into(), "hidden-show:news.com"));
    send(cx, handle, "settings:sub:hidden:restore:news.com");
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::RestoreHiddenElements {
                profile,
                filters: vec![
                    "news.com##div.ad".into(),
                    "news.com##aside > p:nth-of-type(2)".into()
                ],
            })
    );
}

#[test]
fn hidden_host_descriptions_read_like_the_old_rows() {
    use crate::settings::general_subpages::{hidden_by_host, hidden_host_description};
    let filters: Vec<String> = [
        "a.com##.x",
        "a.com##.y",
        "a.com##div > .z",
        "a.com##p:nth-of-type(3)",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let hosts = hidden_by_host(&filters);
    assert_eq!(hosts.len(), 1);
    assert_eq!(
        hidden_host_description(&hosts[0].1),
        "4 elements: .x, .y, .z and 1 more"
    );
    let one = hidden_by_host(&["b.com##.solo".to_owned()]);
    assert_eq!(hidden_host_description(&one[0].1), "1 element: .solo");
}

#[test]
fn install_sheets_come_from_the_inspect_answer() {
    use crate::settings::add_extension::install_sheet_for;
    assert_eq!(install_sheet_for(&Ok(json!({}))), None);
    assert!(matches!(
        install_sheet_for(&Ok(
            json!({"error": "Manifest file is missing or unreadable"})
        )),
        Some(Sheet::ExtensionInstall { error: Some(_), .. })
    ));
    assert!(matches!(
        install_sheet_for(&Ok(json!({"name": "", "path": "/x"}))),
        Some(Sheet::ExtensionInstall { ref name, error: None, .. }) if name == "Extension"
    ));
    assert_eq!(
        crate::settings::subpages::site_change_reason(" Not allowed. ", "x"),
        "Not allowed."
    );
    assert_eq!(
        crate::settings::subpages::site_change_reason("", "fallback"),
        "fallback"
    );
}

fn my_filters(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> (Option<String>, String, Option<(String, bool)>) {
    handle.read_view(cx, |view, _| {
        (
            view.sub
                .filters_loaded
                .as_ref()
                .map(|(_, text)| text.clone()),
            view.sub.filters_typed.clone(),
            view.sub.filters_note.clone(),
        )
    })
}

fn type_my_filters(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, text: &str) {
    let input = handle
        .read_view(cx, |view, _| view.sub.filters_input.clone())
        .expect("the My filters editor");
    let text = text.to_owned();
    cx.update(|cx| input.update(cx, |input, cx| input.set_text(text, false, cx)));
    cx.run_until_parked();
}

fn saves(host: &MockUiHost) -> Vec<SettingsCall> {
    host.settings_calls()
        .into_iter()
        .filter(|call| matches!(call, SettingsCall::SaveUserFilters { .. }))
        .collect()
}

#[gpui::test]
fn my_filters_open_in_settings_and_save_over_what_was_read(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let profile = profile(&host);
    let stored = "news.com##div.ad\n||ads.example^";
    host.reply_to_settings("ReadUserFilters", json!(stored));
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    assert!(shown(cx, handle.into(), "my-filters-field"));
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::ReadUserFilters(profile.clone()))
    );
    assert_eq!(
        my_filters(cx, handle),
        (Some(stored.to_owned()), stored.to_owned(), None)
    );
    send(cx, handle, "settings:sub:blocker:saveFilters");
    assert!(
        saves(&host).is_empty(),
        "nothing changed, so nothing is saved"
    );

    let edited = format!(
        "{stored}\ngumtree.com##html > ins[style*=\"left:-9999px\"]:style(display: block !important;)"
    );
    type_my_filters(cx, handle, &edited);
    send(cx, handle, "settings:sub:blocker:saveFilters");
    assert_eq!(
        saves(&host),
        vec![SettingsCall::SaveUserFilters {
            profile,
            expected: stored.to_owned(),
            text: edited.clone(),
        }]
    );
    assert_eq!(
        my_filters(cx, handle),
        (
            Some(edited.clone()),
            edited,
            Some((
                crate::settings::general_subpages::MY_FILTERS_SAVED.to_owned(),
                false
            ))
        )
    );
}

#[gpui::test]
fn my_filters_that_could_not_be_read_are_never_overwritten(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.refuse_settings("ReadUserFilters", "uBlock Origin isn't answering");
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    let (loaded, _, note) = my_filters(cx, handle);
    assert_eq!(loaded, None);
    assert!(!shown(cx, handle.into(), "my-filters-field"));
    assert_eq!(
        note,
        Some((
            crate::settings::general_subpages::MY_FILTERS_UNREAD.to_owned(),
            true
        ))
    );
    type_my_filters(cx, handle, "example.com##.banner");
    send(cx, handle, "settings:sub:blocker:saveFilters");
    assert!(saves(&host).is_empty());

    host.reply_to_settings("ReadUserFilters", json!("example.org##.promo"));
    send(cx, handle, "settings:sub:blocker:revertFilters");
    assert_eq!(
        my_filters(cx, handle),
        (
            Some("example.org##.promo".to_owned()),
            "example.org##.promo".to_owned(),
            None
        )
    );
}

#[gpui::test]
fn my_filters_changed_elsewhere_are_not_saved_over(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.reply_to_settings("ReadUserFilters", json!("news.com##div.ad"));
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    type_my_filters(cx, handle, "news.com##div.ad\nexample.com##.banner");
    host.refuse_settings(
        "SaveUserFilters",
        crate::settings::data::USER_FILTERS_CHANGED,
    );
    send(cx, handle, "settings:sub:blocker:saveFilters");
    assert_eq!(saves(&host).len(), 1);
    assert_eq!(
        my_filters(cx, handle),
        (
            Some("news.com##div.ad".to_owned()),
            "news.com##div.ad\nexample.com##.banner".to_owned(),
            Some((
                crate::settings::general_subpages::MY_FILTERS_CHANGED.to_owned(),
                true
            ))
        )
    );
    assert!(
        handle
            .read_with(cx, |view, _| view.sub.filters_conflict)
            .expect("open")
    );
    type_my_filters(cx, handle, "news.com##div.ad");
    assert!(crate::settings::general_subpages::filters_revertable(
        Some("news.com##div.ad"),
        "news.com##div.ad",
        false,
        true
    ));
    host.reply_to_settings("ReadUserFilters", json!("news.com##div.ad\nother.com##.x"));
    send(cx, handle, "settings:sub:blocker:revertFilters");
    assert!(
        !handle
            .read_with(cx, |view, _| view.sub.filters_conflict)
            .expect("open")
    );
    assert_eq!(
        my_filters(cx, handle).0.as_deref(),
        Some("news.com##div.ad\nother.com##.x")
    );
}

#[test]
fn my_filters_save_only_a_real_change_that_fits() {
    use crate::settings::general_subpages::{filters_edited, filters_savable};
    assert!(!filters_savable(None, "a.com##.x", false));
    assert!(!filters_savable(Some("a.com##.x\n"), " a.com##.x", false));
    assert!(filters_savable(Some("a.com##.x"), "a.com##.y", false));
    assert!(!filters_savable(Some("a.com##.x"), "a.com##.y", true));
    let huge = "a".repeat(crate::settings::data::USER_FILTERS_LIMIT + 1);
    assert!(!filters_savable(Some(""), &huge, false));
    assert!(filters_edited(Some(""), "a.com##.x"));
    assert!(!filters_edited(None, "a.com##.x"));
}

#[gpui::test]
fn my_filters_follow_the_default_profile_and_never_save_into_the_old_one(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let first = profile(&host);
    host.dispatch(ardia_state::Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    });
    let second = host
        .store()
        .snapshot()
        .profile_order
        .iter()
        .find(|id| **id != first)
        .cloned()
        .expect("a second profile");
    host.reply_to_settings("ReadUserFilters", json!("first.com##.ad"));
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    assert_eq!(my_filters(cx, handle).0.as_deref(), Some("first.com##.ad"));

    host.reply_to_settings("ReadUserFilters", json!("second.com##.ad"));
    host.dispatch(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("defaultProfileId", second.as_str()),
        from_sync: false,
    });
    cx.run_until_parked();
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::ReadUserFilters(second.clone()))
    );
    assert_eq!(my_filters(cx, handle).0.as_deref(), Some("second.com##.ad"));
    let input = handle
        .read_view(cx, |view, _| view.sub.filters_input.clone())
        .expect("the My filters editor");
    assert!(
        !input.read_with(cx, |input, _| input.can_undo()),
        "Undo can't bring the first profile's rules into the second's"
    );
    type_my_filters(cx, handle, "second.com##.ad\nsecond.com##.banner");
    send(cx, handle, "settings:sub:blocker:saveFilters");
    assert_eq!(
        saves(&host),
        vec![SettingsCall::SaveUserFilters {
            profile: second,
            expected: "second.com##.ad".into(),
            text: "second.com##.ad\nsecond.com##.banner".into(),
        }]
    );
}

#[gpui::test]
fn my_filters_too_big_to_edit_are_left_alone_and_never_put_in_the_field(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    let huge = "a.com##.x\n".repeat(crate::settings::data::USER_FILTERS_LIMIT / 10 + 1);
    host.reply_to_settings("ReadUserFilters", json!(huge));
    send(
        cx,
        handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    assert!(!shown(cx, handle.into(), "my-filters-field"));
    let (loaded, typed, note) = my_filters(cx, handle);
    assert_eq!(loaded, None);
    assert!(typed.is_empty());
    assert_eq!(
        note,
        Some((
            crate::settings::general_subpages::my_filters_oversized(huge.len()),
            true
        ))
    );
    send(cx, handle, "settings:sub:blocker:saveFilters");
    assert!(saves(&host).is_empty());
}

#[test]
fn my_filters_size_notes_name_the_limit() {
    use crate::settings::general_subpages::{my_filters_oversized, my_filters_too_long};
    assert!(my_filters_too_long().contains("256 KB"));
    assert!(
        my_filters_oversized(300 * 1024)
            .starts_with("Your filters are 300 KB, more than the 256 KB")
    );
}

#[test]
fn revert_stays_available_after_a_conflict_even_when_the_draft_matches() {
    use crate::settings::general_subpages::filters_revertable;
    assert!(!filters_revertable(
        Some("a.com##.x"),
        "a.com##.x",
        false,
        false
    ));
    assert!(filters_revertable(
        Some("a.com##.x"),
        "a.com##.x",
        false,
        true
    ));
    assert!(filters_revertable(
        Some("a.com##.x"),
        "a.com##.y",
        false,
        false
    ));
    assert!(filters_revertable(None, "", false, false));
    assert!(!filters_revertable(
        Some("a.com##.x"),
        "a.com##.y",
        true,
        true
    ));
}

fn save_passwords_description(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> Option<String> {
    let row = crate::settings::rows::ROWS
        .iter()
        .find(|row| row.id == "profiles.offerToSavePasswords")
        .expect("the Save and fill passwords row");
    handle.read_view(cx, |view, _| {
        crate::settings::panes::description(view, row).map(|text| text.to_string())
    })
}

fn passwords_offered(host: &MockUiHost, offered: bool) {
    host.set_profile_flags(
        profile(host),
        crate::host::ProfileFlags {
            passwords_offered: offered,
            ..crate::host::ProfileFlags::default()
        },
    );
}

const ICLOUD_NOTE: &str = "iCloud Passwords can change this setting. If it won't stay on, turn off iCloud Passwords in Extensions.";

#[gpui::test]
fn save_passwords_names_the_extension_that_can_keep_it_off(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    host.set_settings_value(
        SettingsQuery::Extensions(profile(&host)),
        json!({"extensions": [
            {"id": "icloud", "name": "iCloud Passwords", "enabled": true,
                "permissions": ["Communicate with cooperating native applications",
                    ardia_state::extension_rules::PRIVACY_WARNING],
                "apis": ["nativeMessaging", "privacy"]},
            {"id": "paused", "name": "Paused Manager", "enabled": false,
                "permissions": [ardia_state::extension_rules::PRIVACY_WARNING],
                "apis": ["privacy"]},
            {"id": "reader", "name": "Dark Reader", "enabled": true, "permissions": ["storage"],
                "apis": ["storage"]}
        ]}),
    );
    assert_eq!(save_passwords_description(cx, handle), None);
    passwords_offered(&host, false);
    assert_eq!(
        save_passwords_description(cx, handle).as_deref(),
        Some(ICLOUD_NOTE)
    );
    passwords_offered(&host, true);
    assert_eq!(save_passwords_description(cx, handle), None);
}

#[gpui::test]
fn save_passwords_names_the_extension_whatever_language_chromium_speaks(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    passwords_offered(&host, false);
    host.set_settings_value(
        SettingsQuery::Extensions(profile(&host)),
        json!({"extensions": [
            {"id": "icloud", "name": "iCloud Passwords", "enabled": true,
                "permissions": ["更改您的隐私相关设置"], "apis": ["privacy"]}
        ]}),
    );
    assert_eq!(
        save_passwords_description(cx, handle).as_deref(),
        Some(ICLOUD_NOTE)
    );
}

#[gpui::test]
fn save_passwords_drops_the_note_once_the_extension_is_turned_off(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    passwords_offered(&host, false);
    let listed = |enabled: bool| {
        json!({"extensions": [
            {"id": "icloud", "name": "iCloud Passwords", "enabled": enabled,
                "permissions": [ardia_state::extension_rules::PRIVACY_WARNING]}
        ]})
    };
    host.set_settings_value(SettingsQuery::Extensions(profile(&host)), listed(true));
    assert_eq!(
        save_passwords_description(cx, handle).as_deref(),
        Some(ICLOUD_NOTE)
    );
    host.set_settings_value(SettingsQuery::Extensions(profile(&host)), listed(false));
    assert_eq!(save_passwords_description(cx, handle), None);
}

#[gpui::test]
fn save_passwords_has_no_note_without_a_privacy_extension(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    passwords_offered(&host, false);
    assert_eq!(save_passwords_description(cx, handle), None);
    extension(&host, "on_click", &[]);
    assert_eq!(save_passwords_description(cx, handle), None);
}

#[gpui::test]
fn fitted_popup_extensions_more_supports_keyboard_selection(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx);
    assert!(!host.native_menus());
    click(cx, handle.into(), "settings-pane:Profiles");
    handle.with_view(cx, |view, _, cx| view.reveal("profiles.extensions", cx));
    cx.run_until_parked();
    click(cx, handle.into(), "extensions-more");
    assert!(shown(cx, handle.into(), "menu-item:link"));
    cx.simulate_keystrokes(handle.into(), "down enter");
    cx.run_until_parked();
    assert!(
        host.settings_calls()
            .contains(&SettingsCall::ChooseUnpackedExtension(profile(&host)))
    );
    assert!(!shown(cx, handle.into(), "menu-item:link"));
}
