use std::sync::Arc;

use ardia_state::windows::{Popover, Toast, ToastKind, WindowKind};
use ardia_state::{Action, ProfileId};
use gpui::{TestAppContext, WindowHandle};
use serde_json::json;

use super::support::send_and_park as send;
use super::support::{OpenWindow, settings_window};
use crate::host::{UiHost, UtilityWindowKind};
use crate::host_data::ExtensionItem;
use crate::live::feed;
use crate::live::menus::live_folder_menu;
use crate::mock::{HostCall, MockUiHost};
use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, MenuItem};
use crate::popovers::extension_menus::{extension_entries, overflow_entries};
use crate::popovers::toast::{ENGINE_VIDEO_SETTINGS_ACTION, open_settings_action};
use crate::settings::data::SettingsQuery;
use crate::settings::destination::{
    ADDRESS_BAR_ACTION_ROW, CONTENT_BLOCKING_ROW, EXTENSIONS_ROW, UPDATES_ROW, WHATS_SENT_ROW,
};
use crate::settings::rows::Pane;
use crate::settings::subpages::Detail;
use crate::settings::{SettingsDestination, SettingsWindowView};
use crate::sidebar::live_folders::LiveCommand;
use crate::site::SitePanel;
use crate::tests::support::Browser;
use crate::window::chrome::Chrome;
use crate::{OpenWindowTarget, open_browser_window};

fn open_settings_for(
    host: &Arc<MockUiHost>,
    cx: &mut TestAppContext,
) -> WindowHandle<SettingsWindowView> {
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    handle
}

fn shown_profile(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
) -> Option<ProfileId> {
    handle.read_view(cx, |view, _| crate::settings::panes::selected_profile(view))
}

fn second_profile_browser(cx: &mut TestAppContext) -> (Browser, ProfileId) {
    let browser = Browser::open(cx);
    let work = browser
        .host
        .store()
        .dispatch(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("profile created")
        .profile
        .expect("profile id");
    browser.switch_profile(cx, &work);
    (browser, work)
}

fn find_menu_item<'a>(entries: &'a [MenuEntry], id: &str) -> &'a MenuItem {
    fn search<'a>(entries: &'a [MenuEntry], id: &str) -> Option<&'a MenuItem> {
        for entry in entries {
            match entry {
                MenuEntry::Item(item) if item.key.as_ref() == id => return Some(item),
                MenuEntry::Submenu(submenu) => {
                    if let Some(found) = search(&submenu.children, id) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }
    search(entries, id).expect("menu item exists")
}

#[gpui::test]
fn clicking_site_settings_in_site_controls_opens_that_sites_page_on_its_profile(
    cx: &mut TestAppContext,
) {
    let (browser, work) = second_profile_browser(cx);
    let tab = browser.new_tab(cx, "https://docs.example/guide?x=1");
    browser.host.set_site_panel(tab, SitePanel::default());
    browser.host.set_settings_value(
        SettingsQuery::Site(work.clone(), "https://docs.example".into()),
        json!({"location": {"value": "ask", "isDefault": true}}),
    );
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.pick_from_menu(cx, "site-more", Some("site-settings"));
    assert!(
        browser
            .host
            .calls()
            .contains(&HostCall::Utility(UtilityWindowKind::Settings))
    );
    let settings = open_settings_for(&browser.host, cx);
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Profiles
    );
    assert_eq!(shown_profile(cx, settings), Some(work.clone()));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://docs.example".into()))
    );
    assert!(
        settings
            .read_with(cx, |v, _| v.can_go_back())
            .expect("open")
    );

    let other_tab = browser.new_tab(cx, "https://other.example/page");
    browser.host.set_site_panel(other_tab, SitePanel::default());
    browser.host.set_settings_value(
        SettingsQuery::Site(work, "https://other.example".into()),
        json!({"camera": {"value": "ask", "isDefault": true}}),
    );
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    browser.pick_from_menu(cx, "site-more", Some("site-settings"));
    cx.run_until_parked();
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://other.example".into()))
    );
    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("settings:back"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://docs.example".into()))
    );
}

#[gpui::test]
fn clicking_site_settings_from_incognito_opens_the_original_profiles_site_page(
    cx: &mut TestAppContext,
) {
    let (browser, work) = second_profile_browser(cx);
    let incognito_window = browser
        .host
        .store()
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: Some(work.clone()),
            url: Some("https://private.example/secret".into()),
            frame: None,
        })
        .expect("incognito opens")
        .window
        .expect("incognito id");
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: incognito_window.clone(),
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("window opens")
        .downcast::<crate::window::browser_window::BrowserWindowView>()
        .expect("browser view");
    cx.run_until_parked();
    let incognito = Browser {
        host: browser.host,
        window: incognito_window,
        handle,
    };
    let tab = incognito
        .state()
        .active_tab(incognito.window.as_str())
        .expect("tab")
        .id
        .clone();
    incognito.host.set_site_panel(tab, SitePanel::default());
    send(&incognito, cx, Msg::TogglePopover(Popover::SiteControls));
    incognito.pick_from_menu(cx, "site-more", Some("site-settings"));
    let settings = open_settings_for(&incognito.host, cx);
    assert_eq!(shown_profile(cx, settings), Some(work));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://private.example".into()))
    );
}

#[gpui::test]
fn clicking_manage_extensions_in_site_controls_reveals_that_profiles_extensions(
    cx: &mut TestAppContext,
) {
    let (browser, work) = second_profile_browser(cx);
    let tab = browser.new_tab(cx, "https://docs.example/guide");
    browser.host.set_site_panel(tab, SitePanel::default());
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    assert!(browser.bounds(cx, "site-extensions-manage").is_some());
    browser.click(cx, "site-extensions-manage");
    let settings = open_settings_for(&browser.host, cx);
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Profiles
    );
    assert_eq!(shown_profile(cx, settings), Some(work));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        None
    );
    assert_eq!(
        settings.read_with(cx, |v, _| v.flashed()).expect("open"),
        Some(EXTENSIONS_ROW)
    );
}

#[gpui::test]
fn clicking_the_pencil_in_site_controls_reveals_the_address_bar_action_row(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://docs.example/guide");
    browser.host.set_site_panel(tab, SitePanel::default());
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    assert!(browser.bounds(cx, "site-customize-address-bar").is_some());
    browser.click(cx, "site-customize-address-bar");
    let settings = open_settings_for(&browser.host, cx);
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Appearance
    );
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Preferences(
            crate::settings::subpages::Preferences::Toolbar
        ))
    );
    assert_eq!(
        settings.read_with(cx, |v, _| v.flashed()).expect("open"),
        Some(ADDRESS_BAR_ACTION_ROW)
    );
}

#[gpui::test]
fn the_updates_destination_scrolls_to_the_updates_section(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.host.set_updater(Some(crate::host::UpdaterState {
        configured: true,
        automatic_checks: true,
        automatic_downloads: true,
        can_check: true,
        session_in_progress: false,
        last_check_ms: None,
        version: "0.2.52-nightly.5".into(),
        display_version: "0.2.52 Nightly 5".into(),
        channel: crate::host::UpdateChannel::Nightly,
        switch_check: None,
    }));
    let settings = open_settings_for(&browser.host, cx);
    cx.update(|cx| crate::settings::request(SettingsDestination::updates(), cx));
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::General
    );
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        None
    );
    assert_eq!(
        settings.read_with(cx, |v, _| v.flashed()).expect("open"),
        Some(UPDATES_ROW)
    );
    let scrolls_to = settings
        .read_with(cx, |v, _| {
            crate::settings::panes::block_index(
                &v.state.settings,
                &v.system,
                Pane::General,
                UPDATES_ROW,
            )
        })
        .expect("open");
    assert!(
        scrolls_to.is_some(),
        "the Updates row is in General's list to scroll to"
    );
}

fn telemetry_ask(cx: &mut TestAppContext) -> Browser {
    super::a11y_scenes_browser::ntp_with(
        cx,
        ardia_state::ntp_extras::NtpExtras {
            check_in: false,
            telemetry: ardia_state::ntp_extras::TelemetryChoice {
                sharing: false,
                decided: false,
                ask_done: false,
            },
            existing_user: true,
            release_notes: None,
        },
    )
}

fn settings_opened(browser: &Browser) -> bool {
    browser
        .host
        .calls()
        .contains(&HostCall::Utility(UtilityWindowKind::Settings))
}

fn click_whats_sent(browser: &Browser, cx: &mut TestAppContext) {
    let body = browser.drawn(cx, "ntp-telemetry-ask-body");
    let last_line = body.bottom() - gpui::px(6.);
    let mut x = body.right() - gpui::px(1.);
    while x > body.left() && !settings_opened(browser) {
        browser.click_at(cx, gpui::point(x, last_line));
        x -= gpui::px(4.);
    }
    assert!(
        settings_opened(browser),
        "clicking What's Sent in the New Tab ask opens Settings"
    );
}

fn assert_shows_row_in_view(
    settings: WindowHandle<SettingsWindowView>,
    row: &'static str,
    pane: Pane,
    cx: &mut TestAppContext,
) {
    assert_eq!(settings.read_with(cx, |v, _| v.pane()).expect("open"), pane);
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        None
    );
    assert_eq!(
        settings.read_with(cx, |v, _| v.flashed()).expect("open"),
        Some(row)
    );
    let mut visual = gpui::VisualTestContext::from_window(settings.into(), cx);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let height = visual.update(|window, _| window.viewport_size().height);
    let selector: &'static str = Box::leak(format!("setting:{row}").into_boxed_str());
    let shown = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{row} is scrolled into view, not left below the fold"));
    assert!(
        shown.top() >= gpui::px(0.) && shown.bottom() <= height,
        "{row} sits inside the window: {shown:?} in a {height:?} tall window"
    );
}

#[gpui::test]
fn clicking_whats_sent_in_the_new_tab_ask_reveals_the_whats_sent_row(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = telemetry_ask(cx);
    click_whats_sent(&browser, cx);
    let settings = open_settings_for(&browser.host, cx);
    assert_shows_row_in_view(settings, WHATS_SENT_ROW, Pane::General, cx);
}

#[gpui::test]
fn pressing_whats_sent_with_assistive_tech_reveals_the_whats_sent_row(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = telemetry_ask(cx);
    assert!(super::a11y_scenes_browser::press(
        cx,
        browser.handle.into(),
        gpui::accesskit::Role::Link,
        ardia_state::ntp_extras::WHATS_SENT,
    ));
    assert!(settings_opened(&browser));
    let settings = open_settings_for(&browser.host, cx);
    assert_shows_row_in_view(settings, WHATS_SENT_ROW, Pane::General, cx);
}

#[gpui::test]
fn blocking_turned_off_in_settings_opens_to_the_content_blocking_rows(cx: &mut TestAppContext) {
    let item = crate::site::menus::blocking_item(
        &ardia_state::TabId::new("t1"),
        crate::site::model::ReloadBlocker::OffInSettings,
    );
    let MenuEntry::Item(item) = item else {
        panic!("blocking is a menu item");
    };
    assert_eq!(
        item.msgs,
        vec![Msg::SettingsTo(SettingsDestination::content_blocking())]
    );
    let browser = Browser::open(cx);
    let settings = open_settings_for(&browser.host, cx);
    send(&browser, cx, item.msgs[0].clone());
    cx.run_until_parked();
    assert_shows_row_in_view(settings, CONTENT_BLOCKING_ROW, Pane::General, cx);
}

#[gpui::test]
fn the_whats_sent_destination_reveals_its_general_settings_row(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let settings = open_settings_for(&browser.host, cx);
    cx.update(|cx| crate::settings::request(SettingsDestination::whats_sent(), cx));
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::General
    );
    assert_eq!(
        settings.read_with(cx, |v, _| v.flashed()).expect("open"),
        Some(WHATS_SENT_ROW)
    );
    assert!(
        settings
            .read_with(cx, |v, _| crate::settings::panes::block_index(
                &v.state.settings,
                &v.system,
                Pane::General,
                WHATS_SENT_ROW,
            ))
            .expect("open")
            .is_some()
    );
}

#[gpui::test]
fn extension_menus_open_the_extension_detail_and_profile_extensions_section(
    cx: &mut TestAppContext,
) {
    let (browser, work) = second_profile_browser(cx);
    browser.host.set_extensions(vec![ExtensionItem {
        id: "ext-42".into(),
        name: "Reader".into(),
        enabled: true,
        may_modify: true,
        side_panel: true,
        ..ExtensionItem::default()
    }]);
    browser.redraw(cx);
    let settings = open_settings_for(&browser.host, cx);
    let (manage_ext_msgs, manage_all_msgs) = browser.view(cx, |view| {
        let state = browser.state();
        let window = state.window(browser.window.as_str()).expect("window");
        let layout = view.layout.as_ref().expect("layout");
        let sections = std::rc::Rc::new(crate::sidebar::model::Sections::default());
        let mut little = window.clone();
        Arc::make_mut(&mut little).kind = WindowKind::LittleArdia;
        let mut c = Chrome {
            drag_source: Default::default(),
            memo: Default::default(),
            state: &state,
            window,
            active: None,
            look: &view.look,
            p: &view.look.p,
            layout,
            emit: &view.emit,
            host: &view.host,
            ui: &view.ui,
            rename_input: &view.rename_input,
            sections: &sections,
            toast_focus: None,
        };
        let ext_entries = extension_entries(&c, "ext-42");
        let offers_side_panel = |entries: &[MenuEntry]| {
            entries.iter().any(
                |entry| matches!(entry, MenuEntry::Item(item) if item.key.as_ref() == "sidePanel"),
            )
        };
        assert!(offers_side_panel(&ext_entries));
        let ext_item = find_menu_item(&ext_entries, "manage");
        let overflow = overflow_entries(&c);
        let overflow_item = find_menu_item(&overflow, "manage");
        c.window = &little;
        assert!(!offers_side_panel(&extension_entries(&c, "ext-42")));
        (ext_item.msgs.clone(), overflow_item.msgs.clone())
    });
    for msg in manage_ext_msgs {
        send(&browser, cx, msg);
    }
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Profiles
    );
    assert_eq!(shown_profile(cx, settings), Some(work.clone()));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Extension("ext-42".into()))
    );
    for msg in manage_all_msgs {
        send(&browser, cx, msg);
    }
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Profiles
    );
    assert_eq!(shown_profile(cx, settings), Some(work));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        None
    );
    assert_eq!(
        settings.read_with(cx, |v, _| v.flashed()).expect("open"),
        Some(EXTENSIONS_ROW)
    );
}

#[gpui::test]
fn bundled_content_blocker_options_open_ardia_filter_lists_not_its_dashboard(
    cx: &mut TestAppContext,
) {
    let (browser, _) = second_profile_browser(cx);
    let blocker = crate::settings::destination::BUNDLED_CONTENT_BLOCKER_ID;
    browser.host.set_extensions(vec![ExtensionItem {
        id: blocker.into(),
        name: "uBlock Origin".into(),
        enabled: true,
        options_url: Some(format!("chrome-extension://{blocker}/dashboard.html")),
        ..ExtensionItem::default()
    }]);
    browser.redraw(cx);
    let settings = open_settings_for(&browser.host, cx);
    let tabs_before = browser.state().tabs.len();
    let options_msgs = browser.view(cx, |view| {
        let state = browser.state();
        let window = state.window(browser.window.as_str()).expect("window");
        let layout = view.layout.as_ref().expect("layout");
        let sections = std::rc::Rc::new(crate::sidebar::model::Sections::default());
        let c = Chrome {
            drag_source: Default::default(),
            memo: Default::default(),
            state: &state,
            window,
            active: None,
            look: &view.look,
            p: &view.look.p,
            layout,
            emit: &view.emit,
            host: &view.host,
            ui: &view.ui,
            rename_input: &view.rename_input,
            sections: &sections,
            toast_focus: None,
        };
        find_menu_item(&extension_entries(&c, blocker), "options")
            .msgs
            .clone()
    });
    for msg in options_msgs {
        send(&browser, cx, msg);
    }
    cx.run_until_parked();
    assert_eq!(browser.state().tabs.len(), tabs_before);
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::General
    );
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::FilterLists)
    );
}

#[gpui::test]
fn autofill_and_settings_commands_open_their_target_subpages(cx: &mut TestAppContext) {
    let (browser, work) = second_profile_browser(cx);
    let settings = open_settings_for(&browser.host, cx);

    for (command, expected_pane, expected_detail) in [
        (
            "autofill:passwords",
            Pane::Profiles,
            Some(Detail::Passwords),
        ),
        ("autofill:contact", Pane::Profiles, Some(Detail::Addresses)),
        ("autofill:creditCard", Pane::Profiles, Some(Detail::Cards)),
        ("keyboardShortcuts", Pane::Shortcuts, None),
        ("managePlugins", Pane::Plugins, None),
        (
            "openSettings:engines",
            Pane::Advanced,
            Some(Detail::Preferences(
                crate::settings::subpages::Preferences::WebEngine,
            )),
        ),
    ] {
        send(&browser, cx, Msg::command(command));
        cx.run_until_parked();
        assert_eq!(
            settings.read_with(cx, |v, _| v.pane()).expect("open"),
            expected_pane,
            "{command}"
        );
        assert_eq!(
            settings
                .read_with(cx, |v, _| v.detail().cloned())
                .expect("open"),
            expected_detail,
            "{command}"
        );
        if expected_pane == Pane::Profiles {
            assert_eq!(shown_profile(cx, settings), Some(work.clone()), "{command}");
        }
    }
}

#[gpui::test]
fn clicking_settings_toasts_routes_to_their_panes(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let settings = open_settings_for(&browser.host, cx);
    let now = crate::sidebar::motion_clock::now_ms();

    let battery = Toast {
        id: 101,
        kind: ToastKind::Info,
        message: "Battery Saver Mode Activated\nBusy background tabs are paused.".into(),
        action: Some(open_settings_action("advanced")),
        icon: Some("battery.25".into()),
        created_at: now,
        expires_at: Some(now + 6_000),
    };
    browser.act(
        cx,
        Action::PushToast {
            window: browser.window.clone(),
            toast: battery,
        },
    );
    browser.redraw(cx);
    browser.click(cx, "toast-action");
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Advanced
    );

    let telemetry = Toast {
        id: 102,
        kind: ToastKind::Info,
        message: "Sharing is off again".into(),
        action: Some(open_settings_action("general")),
        icon: Some("checkmark.shield".into()),
        created_at: now,
        expires_at: Some(now + 6_000),
    };
    browser.act(
        cx,
        Action::PushToast {
            window: browser.window.clone(),
            toast: telemetry,
        },
    );
    browser.redraw(cx);
    browser.click(cx, "toast-action");
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::General
    );

    let video = Toast {
        id: 999,
        kind: ToastKind::Info,
        message: "Protected video won't play in Chromium".into(),
        action: Some(ENGINE_VIDEO_SETTINGS_ACTION.into()),
        icon: Some("play.rectangle".into()),
        created_at: now,
        expires_at: None,
    };
    browser.act(
        cx,
        Action::PushToast {
            window: browser.window.clone(),
            toast: video,
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "toast-action").is_some());
}

#[gpui::test]
fn typing_ardia_settings_urls_opens_settings_without_changing_tabs(cx: &mut TestAppContext) {
    let (browser, work) = second_profile_browser(cx);
    let tab = browser.new_tab(cx, "https://keep.example/article");
    let settings = open_settings_for(&browser.host, cx);
    let before_tabs = browser.state().tabs.len();

    browser.update(cx, |view, window, cx| {
        view.open_input("ardia://settings/passwords".into(), false, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(browser.state().tabs.len(), before_tabs);
    assert_eq!(
        browser.state().tab(tab.as_str()).map(|t| t.url.as_str()),
        Some("https://keep.example/article")
    );
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Profiles
    );
    assert_eq!(shown_profile(cx, settings), Some(work));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Passwords)
    );

    browser.update(cx, |view, window, cx| {
        view.open_input("ARDIA://settings/shortcuts".into(), true, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(browser.state().tabs.len(), before_tabs);
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Shortcuts
    );
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        None
    );

    browser.update(cx, |view, window, cx| {
        view.open_input("chrome://settings/appearance".into(), false, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Shortcuts,
        "chrome://settings stays in the browser tab instead of opening Ardia Settings"
    );
    assert_eq!(
        browser
            .state()
            .active_tab(browser.window.as_str())
            .map(|tab| tab.url.as_str()),
        Some("ardia://settings/appearance")
    );
}

#[gpui::test]
fn submitting_settings_urls_from_the_command_bar_keeps_the_typed_destination(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://keep.example/");
    let settings = open_settings_for(&browser.host, cx);
    let handle = browser.handle.into();
    for (input, expected) in [
        ("chrome://settings", "ardia://settings"),
        (
            "chrome://settings/appearance",
            "ardia://settings/appearance",
        ),
        ("about:settings", "ardia://settings"),
        ("about:settings/appearance", "ardia://settings/appearance"),
        ("chrome://settings/cookies", "ardia://settings/cookies"),
        ("ardia://settings/cookies", "ardia://settings/cookies"),
    ] {
        cx.simulate_keystrokes(handle, &crate::tests::support::chord("cmd-l"));
        cx.simulate_input(handle, input);
        cx.simulate_keystrokes(handle, "enter");
        cx.run_until_parked();
        assert_ne!(
            settings.read_with(cx, |v, _| v.pane()).unwrap(),
            Pane::Appearance,
            "{input}"
        );
        let state = browser.state();
        let tab = state.tab(tab.as_str()).unwrap();
        assert_eq!(
            tab.live.navigation.as_deref().unwrap_or(&tab.url),
            expected,
            "{input}"
        );
    }

    cx.simulate_keystrokes(handle, &crate::tests::support::chord("cmd-l"));
    cx.simulate_input(handle, "ardia://settings/appearance");
    cx.simulate_keystrokes(handle, "enter");
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).unwrap(),
        Pane::Appearance
    );
    let state = browser.state();
    let tab = state.tab(tab.as_str()).unwrap();
    assert_eq!(
        tab.live.navigation.as_deref().unwrap_or(&tab.url),
        "ardia://settings/cookies"
    );
}

#[gpui::test]
fn alternate_command_bar_dispositions_still_route_native_app_urls(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let _tab = browser.new_tab(cx, "https://keep.example/");
    let settings = open_settings_for(&browser.host, cx);
    let handle = browser.handle.into();
    let initial_windows = browser.state().windows.len();
    let initial_tabs = browser.state().tabs.len();

    let split = crate::tests::support::split_enter(ardia_state::platform::Platform::current());
    for key in ["shift-enter", "alt-enter", split] {
        for (input, expected) in [
            ("ardia://welcome", UtilityWindowKind::Onboarding),
            ("ardia://onboarding", UtilityWindowKind::Onboarding),
            ("ardia://settings", UtilityWindowKind::Settings),
        ] {
            let _ = browser.host.take_calls();
            cx.simulate_keystrokes(handle, &crate::tests::support::chord("cmd-l"));
            cx.simulate_input(handle, input);
            cx.simulate_keystrokes(handle, key);
            cx.run_until_parked();
            assert!(
                browser
                    .host
                    .take_calls()
                    .contains(&HostCall::Utility(expected)),
                "{input} with {key}"
            );
            assert_eq!(
                browser.state().windows.len(),
                initial_windows,
                "{input} with {key}"
            );
            assert_eq!(
                browser.state().tabs.len(),
                initial_tabs,
                "{input} with {key}"
            );
            assert!(browser.state().splits.is_empty(), "{input} with {key}");
        }

        let _ = browser.host.take_calls();
        cx.simulate_keystrokes(handle, &crate::tests::support::chord("cmd-l"));
        cx.simulate_input(handle, "ardia://settings/appearance");
        cx.simulate_keystrokes(handle, key);
        cx.run_until_parked();
        assert_eq!(
            settings.read_with(cx, |v, _| v.pane()).unwrap(),
            Pane::Appearance,
            "ardia://settings/appearance with {key}"
        );
        assert_eq!(browser.state().windows.len(), initial_windows, "{key}");
        assert_eq!(browser.state().tabs.len(), initial_tabs, "{key}");
        assert!(browser.state().splits.is_empty(), "{key}");
    }

    cx.simulate_keystrokes(handle, &crate::tests::support::chord("cmd-l"));
    cx.simulate_input(handle, "about:settings");
    cx.simulate_keystrokes(handle, "shift-enter");
    cx.run_until_parked();
    assert_eq!(browser.state().windows.len(), initial_windows + 1);

    cx.simulate_keystrokes(handle, &crate::tests::support::chord("cmd-l"));
    cx.simulate_input(handle, "chrome://settings");
    cx.simulate_keystrokes(handle, split);
    cx.run_until_parked();
    assert_eq!(browser.state().splits.len(), 1);
}

#[gpui::test]
fn settings_buttons_open_chromium_webui_tabs(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let settings = open_settings_for(&browser.host, cx);
    let before = browser.state().tabs.len();
    for (index, (command, url)) in [
        (
            "settings:openUrl:chrome://extensions/shortcuts",
            "ardia://extensions/shortcuts",
        ),
        ("settings:openUrl:chrome://settings", "ardia://settings"),
    ]
    .into_iter()
    .enumerate()
    {
        settings.with_view(cx, |view, window, cx| {
            view.handle(
                Msg::Command(gpui::SharedString::new_static(command)),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        let state = browser.state();
        assert_eq!(state.tabs.len(), before + index + 1);
        assert_eq!(
            state
                .active_tab(browser.window.as_str())
                .map(|tab| tab.url.as_str()),
            Some(url)
        );
    }
}

#[gpui::test]
fn history_back_and_forward_restore_profile_across_deep_links(cx: &mut TestAppContext) {
    let (browser, work) = second_profile_browser(cx);
    let personal = ProfileId::new("default");
    let settings = open_settings_for(&browser.host, cx);

    cx.update(|cx| {
        crate::settings::destination::request(
            SettingsDestination::site(personal.clone(), "https://alpha.example"),
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(shown_profile(cx, settings), Some(personal.clone()));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://alpha.example".into()))
    );

    cx.update(|cx| {
        crate::settings::destination::request(
            SettingsDestination::site(work.clone(), "https://beta.example"),
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(shown_profile(cx, settings), Some(work.clone()));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://beta.example".into()))
    );

    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("settings:back"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(shown_profile(cx, settings), Some(personal));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://alpha.example".into()))
    );

    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("settings:forward"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(shown_profile(cx, settings), Some(work));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Site("https://beta.example".into()))
    );
}

#[gpui::test]
fn destination_arrival_dismisses_clean_up_sheet(cx: &mut TestAppContext) {
    let (browser, _) = second_profile_browser(cx);
    let settings = open_settings_for(&browser.host, cx);
    settings.with_view(cx, |view, window, cx| {
        view.open_clean_up_sheet(window, cx);
    });
    cx.run_until_parked();
    assert!(
        settings
            .read_with(cx, |v, _| v.clean_up_sheet.is_some())
            .expect("open")
    );

    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("openSettings:advanced"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Advanced
    );
    assert!(
        settings
            .read_with(cx, |v, _| v.clean_up_sheet.is_none())
            .expect("open")
    );
}

#[gpui::test]
fn destination_arrival_stops_shortcut_recording(cx: &mut TestAppContext) {
    let (browser, _) = second_profile_browser(cx);
    let settings = open_settings_for(&browser.host, cx);
    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("keyboardShortcuts"), window, cx);
        view.handle(
            Msg::Recording(Some(gpui::SharedString::from("newTab"))),
            window,
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.recording().cloned())
            .expect("open"),
        Some(gpui::SharedString::from("newTab"))
    );

    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("openSettings:advanced"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Advanced
    );
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.recording().cloned())
            .expect("open"),
        None
    );
}

#[gpui::test]
fn settings_window_handles_targeted_commands_in_place(cx: &mut TestAppContext) {
    let (browser, work) = second_profile_browser(cx);
    let settings = open_settings_for(&browser.host, cx);
    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("openSettings:advanced"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Advanced
    );
    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("autofill:passwords"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Profiles
    );
    assert_eq!(shown_profile(cx, settings), Some(work));
    assert_eq!(
        settings
            .read_with(cx, |v, _| v.detail().cloned())
            .expect("open"),
        Some(Detail::Passwords)
    );
    settings.with_view(cx, |view, window, cx| {
        view.handle(Msg::command("keyboardShortcuts"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        settings.read_with(cx, |v, _| v.pane()).expect("open"),
        Pane::Shortcuts
    );
}

#[test]
fn live_folder_settings_and_warnings_open_automations() {
    let mut state = ardia_state::live::LiveState::default();
    let folder = state.create_folder(
        "pr-1".into(),
        "p",
        ardia_state::live::LiveFolderKind::PullRequests,
        None,
        0,
    );
    let entries = live_folder_menu(&state, &folder, &ardia_state::WindowId::new("w1"), false);
    let item = find_menu_item(&entries, "live-settings");
    assert_eq!(item.msgs, vec![Msg::SettingsAt(Pane::Automations)]);
    assert_eq!(
        feed::command(
            &ardia_state::WindowId::new("w1"),
            Some(&state),
            LiveCommand::FixError { folder },
        ),
        Some(Msg::SettingsAt(Pane::Automations))
    );
    assert_eq!(
        SettingsDestination::from_section("livefolders", None),
        Some(SettingsDestination::pane(Pane::Automations))
    );
}

#[test]
fn github_signed_out_warnings_open_the_login_page() {
    let mut state = ardia_state::live::LiveState::default();
    let folder = state.create_folder(
        "pr-1".into(),
        "p",
        ardia_state::live::LiveFolderKind::PullRequests,
        None,
        0,
    );
    state.set_status(&folder, |st| {
        st.state = ardia_state::live::FolderState::Error;
        st.error = Some(ardia_state::live::FolderError {
            kind: ardia_state::live::LiveErrorKind::SignedOut,
            message: "Sign in to github.com in this profile".into(),
            source: ardia_state::live::LiveSourceId::Github,
        });
    });
    let window = ardia_state::WindowId::new("w1");
    let msg = feed::command(
        &window,
        Some(&state),
        LiveCommand::FixError {
            folder: folder.clone(),
        },
    );
    assert!(matches!(
        msg,
        Some(Msg::Store(ardia_state::Action::NewTab { .. }))
    ));
    let entries = live_folder_menu(&state, &folder, &window, false);
    let item = find_menu_item(&entries, "fixError");
    assert!(
        item.msgs
            .iter()
            .any(|m| matches!(m, Msg::Store(ardia_state::Action::NewTab { .. })))
    );
}

#[test]
fn github_session_off_warnings_keep_opening_settings() {
    let mut state = ardia_state::live::LiveState::default();
    let folder = state.create_folder(
        "pr-1".into(),
        "p",
        ardia_state::live::LiveFolderKind::PullRequests,
        None,
        0,
    );
    state.set_status(&folder, |st| {
        st.state = ardia_state::live::FolderState::Error;
        st.error = Some(ardia_state::live::FolderError {
            kind: ardia_state::live::LiveErrorKind::SignedOut,
            message: "Sign in to github.com in this profile".into(),
            source: ardia_state::live::LiveSourceId::Github,
        });
    });
    state.github_session_off = true;
    let msg = feed::command(
        &ardia_state::WindowId::new("w1"),
        Some(&state),
        LiveCommand::FixError { folder },
    );
    assert_eq!(msg, Some(Msg::SettingsAt(Pane::Automations)));
}

#[test]
fn github_network_errors_open_settings_not_the_login_page() {
    let mut state = ardia_state::live::LiveState::default();
    let folder = state.create_folder(
        "pr-1".into(),
        "p",
        ardia_state::live::LiveFolderKind::PullRequests,
        None,
        0,
    );
    state.set_status(&folder, |st| {
        st.state = ardia_state::live::FolderState::Error;
        st.error = Some(ardia_state::live::FolderError {
            kind: ardia_state::live::LiveErrorKind::Network,
            message: "github.com is unreachable".into(),
            source: ardia_state::live::LiveSourceId::Github,
        });
    });
    let window = ardia_state::WindowId::new("w1");
    assert_eq!(
        feed::command(
            &window,
            Some(&state),
            LiveCommand::FixError {
                folder: folder.clone()
            },
        ),
        Some(Msg::SettingsAt(Pane::Automations))
    );
    let entries = live_folder_menu(&state, &folder, &window, false);
    let item = find_menu_item(&entries, "fixError");
    assert_eq!(
        item.msgs,
        vec![
            Msg::Count("live_folder_warning_resolves"),
            Msg::SettingsAt(Pane::Automations)
        ]
    );
}
