use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

use super::support::OpenWindow;
use crate::host_data::{ImportBrowser, ImportBrowserProfile};
use crate::import::{ImportWindowView, PreferredSource, Stage, starting_source};
use crate::mock::{HostCall, MockUiHost};
use crate::{UiHost, bind_global_keybindings, open_import_window};

fn open(
    cx: &mut TestAppContext,
    browser: ImportBrowser,
) -> (Arc<MockUiHost>, WindowHandle<ImportWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    host.set_import_browsers(Some(vec![browser]));
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens")
        .downcast::<ImportWindowView>()
        .expect("an import window");
    cx.run_until_parked();
    (host, handle)
}

fn click(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>, selector: &'static str) {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is shown"));
    visual.simulate_click(at.center(), gpui::Modifiers::none());
    visual.run_until_parked();
}

fn stage(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>) -> Stage {
    handle.read_view(cx, |view, _| view.stage().clone())
}

#[gpui::test]
fn scrolling_import_keeps_the_viewport_below_the_traffic_lights(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent, point, px};

    let (host, handle) = open(cx, chrome());
    let browsers = (0..12)
        .map(|i| ImportBrowser {
            id: format!("source-{i}"),
            ..chrome()
        })
        .collect();
    host.set_import_browsers(Some(browsers));
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let body = visual.debug_bounds("import-body").unwrap();
    let first = visual.debug_bounds("import-source:source-0").unwrap();
    let footer = visual.debug_bounds("import-start").unwrap();
    assert!(body.top() >= px(crate::primitives::sheets::WINDOW_DRAG_HEIGHT));
    assert!(body.bottom() <= footer.top());
    let edge = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let viewport = body.scale(window.scale_factor());
            window
                .rendered_scene()
                .groups
                .iter()
                .filter_map(|group| group.scroll_blur)
                .find(|blur| blur.bounds == viewport)
                .expect("scrolled edges stay inside the body")
        })
    };
    let rest = edge(&mut visual);
    assert_eq!(rest.top.0, 0.);
    assert!(rest.bottom.0 > 0.);
    visual.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-72.))),
        ..Default::default()
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("import-source:source-0").unwrap().top() < first.top());
    assert_eq!(visual.debug_bounds("import-body"), Some(body));
    assert_eq!(visual.debug_bounds("import-start"), Some(footer));
    let scrolled = edge(&mut visual);
    assert!(scrolled.top.0 > 0. && scrolled.bottom.0 > 0.);
}

fn chrome() -> ImportBrowser {
    ImportBrowser {
        id: "chrome".into(),
        name: "Chrome".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Personal".into(),
            path: "/browsers/chrome".into(),
            email: None,
            is_default: true,
            ..Default::default()
        }],
        kinds: vec!["bookmarks".into(), "passwords".into(), "cookies".into()],
        needs_keychain: true,
        ..Default::default()
    }
}

#[gpui::test]
fn import_target_keeps_profile_colors_beside_the_check_in_both_menus(cx: &mut TestAppContext) {
    use super::support::bounds;

    let (host, handle) = open(cx, chrome());
    host.dispatch(ardia_state::Action::CreateProfile {
        name: "Work".into(),
        color: Some(ardia_theme::ProfileColor::Green),
        icon: None,
    });
    cx.run_until_parked();
    let state = host.store().snapshot();
    let selected = handle.read_view(cx, |view, _| view.target.clone()).unwrap();
    host.set_menu_pick(Some(None));
    click(cx, handle, "import-target");
    let native = host
        .take_calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::ShowMenu(items) => Some(items),
            _ => None,
        })
        .expect("native profile picker");
    assert_eq!(native.len(), 2);
    host.set_menu_pick(None);
    click(cx, handle, "import-target");
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let check = bounds(&mut visual, &format!("import-target:{selected}:check"));
    for (item, id) in native.iter().zip(state.profile_order.iter()) {
        let profile = state.profile(id.as_str()).unwrap();
        let accent = ardia_theme::profile_accent(profile.look());
        assert_eq!(item.id, id.as_str());
        assert_eq!(item.title, profile.name);
        assert_eq!(item.checked, *id == selected);
        assert_eq!(item.swatch, Some(accent.to_u32() >> 8));
        let dot = bounds(&mut visual, &format!("import-target:{id}:swatch"));
        let title = bounds(&mut visual, &format!("import-target:{id}:title"));
        assert!(check.right() <= dot.left() && dot.right() < title.left());
    }
}

#[gpui::test]
fn encrypted_data_asks_to_unlock_and_skipping_leaves_it_out(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Unlock { error: None });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-unlock").is_some());
    click(cx, handle, "import-skip-encrypted");
    let plan = host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::RunImport(plan) => Some(plan),
            _ => None,
        })
        .expect("an import ran");
    assert_eq!(plan.kinds, vec!["bookmarks".to_owned()]);
}

#[gpui::test]
fn unlocking_imports_the_encrypted_kinds_too(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    click(cx, handle, "import-start");
    click(cx, handle, "import-unlock");
    let plan = host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::RunImport(plan) => Some(plan),
            _ => None,
        })
        .expect("an import ran");
    assert!(
        plan.kinds.contains(&"passwords".to_owned()) && plan.kinds.contains(&"cookies".to_owned())
    );
}

#[gpui::test]
fn safari_asks_for_full_disk_access_and_offers_the_export_file(cx: &mut TestAppContext) {
    let (_host, handle) = open(
        cx,
        ImportBrowser {
            id: "safari".into(),
            name: "Safari".into(),
            profiles: Vec::new(),
            kinds: vec!["bookmarks".into(), "history".into()],
            ..Default::default()
        },
    );
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Safari { error: None });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-safari-access").is_some());
    assert!(visual.debug_bounds("import-open-fda").is_some());
    assert!(visual.debug_bounds("import-drop").is_some());
    click(cx, handle, "import-back");
    assert_eq!(stage(cx, handle), Stage::Choosing);
}

fn safari() -> ImportBrowser {
    ImportBrowser {
        id: "safari".into(),
        name: "Safari".into(),
        profiles: Vec::new(),
        kinds: vec!["bookmarks".into(), "history".into()],
        ..Default::default()
    }
}

fn send(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>, command: &str) {
    let command = command.to_owned();
    handle.with_view(cx, |view, window, cx| {
        view.handle_command(&command, window, cx);
    });
    cx.run_until_parked();
}

fn last_plan(host: &MockUiHost) -> crate::host_data::ImportPlan {
    host.calls()
        .into_iter()
        .rev()
        .find_map(|call| match call {
            HostCall::RunImport(plan) => Some(plan),
            _ => None,
        })
        .expect("an import ran")
}

#[gpui::test]
fn a_dropped_safari_export_imports_bookmarks_history_passwords_and_cards(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, safari());
    click(cx, handle, "import-start");
    send(cx, handle, "import:safariFile:/tmp/Safari Export.zip");
    let plan = last_plan(&host);
    assert_eq!(plan.source_id, "safari-export");
    assert_eq!(plan.file.as_deref(), Some("/tmp/Safari Export.zip"));
    assert_eq!(
        plan.kinds,
        vec!["bookmarks", "history", "passwords", "cards"]
    );
}

#[gpui::test]
fn safari_direct_brings_cookies_unless_unticked(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, safari());
    click(cx, handle, "import-start");
    send(cx, handle, "import:safariDirect");
    assert!(last_plan(&host).kinds.contains(&"cookies".to_owned()));
    let (host, handle) = open(cx, safari());
    click(cx, handle, "import-start");
    send(cx, handle, "import:safariCookies");
    send(cx, handle, "import:safariDirect");
    assert!(!last_plan(&host).kinds.contains(&"cookies".to_owned()));
}

#[gpui::test]
fn a_refused_keychain_keeps_the_unlock_step_with_the_old_message(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    host.refuse_unlock(true);
    click(cx, handle, "import-start");
    click(cx, handle, "import-unlock");
    match stage(cx, handle) {
        Stage::Unlock { error: Some(error) } => assert!(error.contains("Chrome's keychain item")),
        other => panic!("{other:?}"),
    }
    assert!(
        !host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::RunImport(_)))
    );
}

fn two_profiles() -> ImportBrowser {
    let profile = |id: &str, default: bool| ImportBrowserProfile {
        id: id.into(),
        name: id.into(),
        path: format!("/browsers/{id}"),
        is_default: default,
        ..Default::default()
    };
    ImportBrowser {
        id: "chrome".into(),
        name: "Chrome".into(),
        profiles: vec![profile("Default", true), profile("Profile 1", false)],
        kinds: vec!["bookmarks".into()],
        ..Default::default()
    }
}

fn picked_profiles(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>) -> Vec<String> {
    handle.read_view(cx, |view, _| view.source_profiles.clone())
}

#[gpui::test]
fn clicking_a_profiles_checkbox_toggles_it_once(cx: &mut TestAppContext) {
    let (_host, handle) = open(cx, two_profiles());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Profiles);
    click(cx, handle, "import-profile:Profile 1-box");
    assert_eq!(picked_profiles(cx, handle), vec!["Default", "Profile 1"]);
    click(cx, handle, "import-profile:Profile 1-box");
    assert_eq!(picked_profiles(cx, handle), vec!["Default"]);
}

fn arc() -> ImportBrowser {
    let space = |id: &str, name: &str| crate::host_data::ImportSpace {
        id: id.into(),
        name: name.into(),
        pinned_count: 2,
        tab_count: 1,
        ..Default::default()
    };
    ImportBrowser {
        id: "arc".into(),
        name: "Arc".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Default".into(),
            path: "/browsers/arc".into(),
            is_default: true,
            kinds: vec![
                "bookmarks".into(),
                "tabs".into(),
                "spaces".into(),
                "pinnedTabs".into(),
            ],
            spaces: vec![space("home", "Home"), space("work", "Work")],
            ..Default::default()
        }],
        kinds: vec![
            "bookmarks".into(),
            "tabs".into(),
            "spaces".into(),
            "pinnedTabs".into(),
        ],
        sidebar: crate::host_data::ImportSidebar::Arc,
        needs_keychain: true,
        ..Default::default()
    }
}

#[gpui::test]
fn arc_spaces_are_picked_and_carried_in_the_plan(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, arc());
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-data:spaces").is_none());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Profiles);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-space:home").is_some());
    click(cx, handle, "import-space:work");
    click(cx, handle, "import-start");
    let plan = last_plan(&host);
    assert_eq!(plan.spaces, vec!["home"]);
    assert_eq!(
        plan.kinds,
        vec!["bookmarks", "tabs", "spaces", "pinnedTabs"]
    );
    assert_eq!(plan.profiles.len(), 1);
}

#[gpui::test]
fn arc_without_readable_spaces_still_imports_its_profiles(cx: &mut TestAppContext) {
    let mut browser = arc();
    browser.kinds = vec!["bookmarks".into(), "tabs".into()];
    browser.profiles[0].spaces.clear();
    browser.profiles.push(ImportBrowserProfile {
        id: "Profile 1".into(),
        name: "Work".into(),
        path: "/browsers/arc-work".into(),
        ..Default::default()
    });
    let (host, handle) = open(cx, browser);
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Profiles);
    click(cx, handle, "import-profile:Profile 1");
    click(cx, handle, "import-start");
    let plan = last_plan(&host);
    let picked: Vec<&str> = plan.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(picked, ["Default", "Profile 1"]);
    assert!(plan.kinds.contains(&"bookmarks".to_owned()));
}

#[gpui::test]
fn an_arc_profile_without_spaces_is_listed_beside_the_spaces(cx: &mut TestAppContext) {
    let mut browser = arc();
    browser.profiles.push(ImportBrowserProfile {
        id: "Profile 1".into(),
        name: "Work".into(),
        path: "/browsers/arc-work".into(),
        ..Default::default()
    });
    let (host, handle) = open(cx, browser);
    click(cx, handle, "import-start");
    click(cx, handle, "import-space:work");
    click(cx, handle, "import-profile:Profile 1");
    click(cx, handle, "import-start");
    let plan = last_plan(&host);
    assert_eq!(plan.spaces, ["home"]);
    assert_eq!(plan.profiles.len(), 2);
}

#[gpui::test]
fn closing_the_window_mid_import_cancels_it_and_forgets_the_key(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    click(cx, handle, "import-start");
    click(cx, handle, "import-unlock");
    assert!(matches!(stage(cx, handle), Stage::Started { .. }));
    handle.with_view(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();
    let calls = host.calls();
    assert!(calls.contains(&HostCall::CancelImport));
    assert!(calls.contains(&HostCall::ForgetImportKeys));
}

#[gpui::test]
fn a_requested_source_is_chosen_when_the_window_opens(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    host.set_import_browsers(Some(vec![chrome(), safari()]));
    cx.update(|cx| crate::import::request_source("safari", "Safari", cx));
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens")
        .downcast::<ImportWindowView>()
        .expect("an import window");
    cx.run_until_parked();
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.chosen().map(|b| b.id.clone()))
            .expect("open"),
        Some("safari".to_owned())
    );
}

#[gpui::test]
fn a_blocked_browser_asks_for_full_disk_access_and_rechecks(cx: &mut TestAppContext) {
    let blocked = ImportBrowser {
        id: "chrome".into(),
        name: "Google Chrome".into(),
        needs_full_disk_access: true,
        needs_keychain: true,
        ..Default::default()
    };
    let (host, handle) = open(cx, blocked);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-data:bookmarks").is_none());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Access);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-access").is_some());
    click(cx, handle, "import-recheck");
    assert!(
        host.calls()
            .iter()
            .filter(|c| matches!(c, HostCall::RefreshImportBrowsers))
            .count()
            >= 2
    );
    let mut granted = chrome();
    granted.name = "Google Chrome".into();
    host.set_import_browsers(Some(vec![granted]));
    send(cx, handle, "import:recheck");
    assert_eq!(stage(cx, handle), Stage::Choosing);
}

#[gpui::test]
fn the_done_step_shows_what_was_left_behind(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, two_profiles());
    click(cx, handle, "import-start");
    click(cx, handle, "import-start");
    let mut progress = host.import_progress().expect("a run");
    for stage in &mut progress.stages {
        stage.state = crate::host_data::StageState::Done;
        stage.done = 1;
    }
    progress.finished = true;
    progress.notes = vec!["2 archived tabs stayed in Arc.".into()];
    host.set_import_progress(Some(progress));
    cx.executor().advance_clock(crate::import::DONE_DELAY * 2);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("import-notes").is_some());
}

#[gpui::test]
fn arcs_extras_show_with_the_old_names(cx: &mut TestAppContext) {
    let mut browser = arc();
    browser
        .kinds
        .extend(["linkRules".to_owned(), "archive".to_owned()]);
    assert_eq!(
        crate::import::kind_title(&browser, "linkRules"),
        "Air Traffic Control"
    );
    assert_eq!(
        crate::import::kind_title(&browser, "archive"),
        "Archived tabs"
    );
    assert_eq!(
        crate::import::kind_title(&browser, "tabs"),
        "Spaces and tabs"
    );
    let (_host, handle) = open(cx, browser);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-data:linkRules").is_some());
    assert!(visual.debug_bounds("import-data:archive").is_some());
    assert!(visual.debug_bounds("import-data:pinnedTabs").is_none());
}

#[gpui::test]
fn unchecking_spaces_and_tabs_leaves_spaces_and_pinned_tabs_out(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, arc());
    send(cx, handle, "import:kind:tabs");
    click(cx, handle, "import-start");
    click(cx, handle, "import-start");
    let plan = last_plan(&host);
    assert_eq!(plan.kinds, vec!["bookmarks"]);
    assert!(plan.spaces_chosen);
}

#[gpui::test]
fn coming_back_to_the_app_rechecks_full_disk_access(cx: &mut TestAppContext) {
    let blocked = ImportBrowser {
        id: "chrome".into(),
        name: "Google Chrome".into(),
        needs_full_disk_access: true,
        needs_keychain: true,
        ..Default::default()
    };
    let (host, handle) = open(cx, blocked);
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Access);
    let rechecks = || {
        host.calls()
            .iter()
            .filter(|c| matches!(c, HostCall::RefreshImportBrowsers))
            .count()
    };
    let before = rechecks();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.deactivate_window();
    handle.with_view(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    assert!(rechecks() > before);
}

#[gpui::test]
fn safaris_access_comes_from_the_listing_not_a_probe_while_drawing(cx: &mut TestAppContext) {
    let mut readable = safari();
    readable.safari_access = true;
    let (_host, handle) = open(cx, readable);
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Safari { error: None });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-safari").is_some());
    assert!(visual.debug_bounds("import-safari-access").is_none());
}

fn listed(id: &str, name: &str) -> ImportBrowser {
    ImportBrowser {
        id: id.into(),
        name: name.into(),
        ..chrome()
    }
}

fn open_requesting(
    cx: &mut TestAppContext,
    id: &str,
    name: &str,
    browsers: Option<Vec<ImportBrowser>>,
) -> (Arc<MockUiHost>, WindowHandle<ImportWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    host.set_import_browsers(browsers);
    cx.update(|cx| crate::import::request_source(id, name, cx));
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens")
        .downcast::<ImportWindowView>()
        .expect("an import window");
    cx.run_until_parked();
    (host, handle)
}

fn picked(
    cx: &mut TestAppContext,
    handle: WindowHandle<ImportWindowView>,
) -> (Option<String>, Option<String>) {
    handle.read_view(cx, |view, _| {
        (
            view.chosen().map(|b| b.id.clone()),
            view.missing_source().map(str::to_owned),
        )
    })
}

fn shows(
    cx: &mut TestAppContext,
    handle: WindowHandle<ImportWindowView>,
    selector: &'static str,
) -> bool {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds(selector).is_some()
}

#[gpui::test]
fn every_found_by_app_browser_without_data_says_so_instead_of_picking_another(
    cx: &mut TestAppContext,
) {
    for (source, name, id) in crate::onboarding::source::found_by_app() {
        let (_, handle) =
            open_requesting(cx, id, name, Some(vec![safari(), listed("other", "Other")]));
        assert_eq!(
            picked(cx, handle),
            (None, Some(name.to_owned())),
            "{source:?} ({id}) must not fall back to another browser"
        );
        assert!(shows(cx, handle, "import-missing-source"), "{id}");
        assert!(!shows(cx, handle, "import-data:bookmarks"), "{id}");
        assert_eq!(
            crate::import::missing_note(name),
            format!("{name} has no data to import yet: open it once, or pick another browser.")
        );
        click(cx, handle, "import-start");
        assert_eq!(stage(cx, handle), Stage::Choosing, "{id}");
        click(cx, handle, "import-source:other");
        assert_eq!(picked(cx, handle), (Some("other".to_owned()), None), "{id}");
        assert!(!shows(cx, handle, "import-missing-source"), "{id}");
        assert!(shows(cx, handle, "import-data:bookmarks"), "{id}");
        handle.with_view(cx, |_, window, _| window.remove_window());
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_requested_browser_is_picked_once_its_data_shows_up(cx: &mut TestAppContext) {
    let (host, handle) = open_requesting(cx, "helium", "Helium", None);
    assert_eq!(picked(cx, handle), (None, None));
    assert!(!shows(cx, handle, "import-missing-source"));
    host.set_import_browsers(Some(vec![chrome()]));
    cx.run_until_parked();
    assert_eq!(picked(cx, handle), (None, Some("Helium".to_owned())));
    host.set_import_browsers(Some(vec![chrome(), listed("helium", "Helium")]));
    cx.run_until_parked();
    assert_eq!(picked(cx, handle), (Some("helium".to_owned()), None));
    assert!(!shows(cx, handle, "import-missing-source"));
}

#[gpui::test]
fn a_request_while_open_clears_the_old_pick_when_it_has_no_data(cx: &mut TestAppContext) {
    let (_, handle) = open(cx, chrome());
    assert_eq!(picked(cx, handle), (Some("chrome".to_owned()), None));
    cx.update(|cx| crate::import::request_source("aside", "Aside", cx));
    cx.run_until_parked();
    assert_eq!(picked(cx, handle), (None, Some("Aside".to_owned())));
    assert!(shows(cx, handle, "import-missing-source"));
}

#[test]
fn a_requested_source_never_starts_on_a_different_browser() {
    let ids = [
        "arc", "dia", "chrome", "safari", "firefox", "zen", "brave", "edge", "helium", "aside",
    ];
    let pool: Vec<ImportBrowser> = ids.iter().map(|id| listed(id, id)).collect();
    for mask in 0u32..(1 << ids.len()) {
        let list: Vec<ImportBrowser> = pool
            .iter()
            .enumerate()
            .filter(|(at, _)| mask & (1 << at) != 0)
            .map(|(_, b)| b.clone())
            .collect();
        for id in ids {
            let wanted = PreferredSource {
                id: id.to_owned(),
                name: id.to_owned(),
            };
            let start = starting_source(&list, Some(&wanted)).map(|b| b.id.as_str());
            let listed = list.iter().any(|b| b.id == id);
            assert_eq!(start, listed.then_some(id), "{id} in {mask:#b}");
        }
    }
}

#[gpui::test]
fn importing_from_a_file_instead_ends_the_pending_request(cx: &mut TestAppContext) {
    let (host, handle) = open_requesting(cx, "helium", "Helium", Some(vec![chrome()]));
    assert_eq!(picked(cx, handle), (None, Some("Helium".to_owned())));
    send(cx, handle, "import:safariFile:/exports/Safari Export.zip");
    assert!(matches!(stage(cx, handle), Stage::Started { .. }));
    assert_eq!(last_plan(&host).source_id, "safari-export");
    host.set_import_browsers(Some(vec![chrome(), listed("helium", "Helium")]));
    cx.run_until_parked();
    assert_eq!(picked(cx, handle), (Some("chrome".to_owned()), None));
    send(cx, handle, "import:again");
    assert_eq!(stage(cx, handle), Stage::Choosing);
    assert_eq!(picked(cx, handle).1, None);
    assert!(!shows(cx, handle, "import-missing-source"));
}

#[gpui::test]
fn coming_back_to_the_window_rechecks_a_missing_requested_browser(cx: &mut TestAppContext) {
    let (host, handle) = open_requesting(cx, "aside", "Aside", Some(vec![chrome()]));
    assert_eq!(picked(cx, handle), (None, Some("Aside".to_owned())));
    let rechecks = || {
        host.calls()
            .iter()
            .filter(|c| matches!(c, HostCall::RefreshImportBrowsers))
            .count()
    };
    let before = rechecks();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.deactivate_window();
    handle.with_view(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    assert!(rechecks() > before);
    host.set_import_browsers(Some(vec![chrome(), listed("aside", "Aside")]));
    cx.run_until_parked();
    assert_eq!(picked(cx, handle), (Some("aside".to_owned()), None));
    assert!(!shows(cx, handle, "import-missing-source"));
}

#[gpui::test]
fn screen_readers_hear_why_the_requested_browser_is_not_picked(cx: &mut TestAppContext) {
    let (_, handle) = open_requesting(cx, "helium", "Helium", Some(vec![chrome()]));
    let note = crate::import::missing_note("Helium");
    let nodes = super::a11y_scenes::tree(cx, handle.into());
    let notice = nodes
        .iter()
        .find(|node| node.label == note)
        .unwrap_or_else(|| {
            panic!(
                "the notice in the tree: {:?}",
                nodes.iter().map(|n| &n.label).collect::<Vec<_>>()
            )
        });
    assert_eq!(notice.role, gpui::accesskit::Role::Status);
    assert!(!notice.presses);
}

#[gpui::test]
fn a_refused_engine_offer_stays_answered_when_the_run_reports_more_progress(
    cx: &mut TestAppContext,
) {
    let (host, handle) = open(cx, two_profiles());
    click(cx, handle, "import-start");
    click(cx, handle, "import-start");
    let mut progress = host.import_progress().expect("a run");
    progress.search_engine = Some(crate::host_data::EngineNotice {
        name: "Bad".into(),
        offered: true,
        failure: None,
        choice: crate::host_data::EngineChoice::Custom {
            name: "Bad".into(),
            keyword: "bad".into(),
            url: "ftp://bad.example/%s".into(),
        },
    });
    host.set_import_progress(Some(progress.clone()));
    cx.run_until_parked();
    let line = |cx: &mut TestAppContext| {
        handle.read_view(cx, |view, _| {
            view.progress().and_then(crate::import::engine_line)
        })
    };
    let failure = Some("Ardia couldn't switch to Bad. Enter a URL that starts with http:// or https://. Check Settings › Profiles.".to_owned());

    send(cx, handle, "import:useEngine");
    assert_eq!(line(cx), failure);

    progress.notes = vec!["2 archived tabs stayed in Arc.".into()];
    host.set_import_progress(Some(progress));
    cx.run_until_parked();
    assert_eq!(line(cx), failure, "later progress keeps the answer");

    let offered = handle.read_view(cx, |view, _| {
        view.progress()
            .and_then(|p| p.search_engine.as_ref())
            .is_some_and(|n| n.offered)
    });
    assert!(
        !offered,
        "the offer button stays gone, so the failure counts once"
    );
}
