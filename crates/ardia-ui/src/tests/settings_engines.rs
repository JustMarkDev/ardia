use std::sync::Arc;

use ardia_state::Action;
use ardia_state::model::PageEngine;
use ardia_state::settings::{EngineMode, SettingsPatch};
use ardia_state::windows::WindowKind;
use gpui::{TestAppContext, WindowHandle};
use serde_json::json;

use super::support::settings_window;
use super::support::{
    Browser, OpenWindow, click_selector as click, send_settings_command as send, sheet, shown,
};
use crate::mock::{HostCall, MockUiHost};
use crate::settings::SettingsWindowView;
use crate::settings::engines::{RULE_ERROR, blocking_off};
use crate::settings::rows::Pane;
use crate::settings::subpages::Sheet;
use crate::site::model::ContentBlockerView;
use crate::{UiHost, bind_global_keybindings};

fn settings_with(
    cx: &mut TestAppContext,
    webkit: bool,
) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.set_webkit(webkit, false, false);
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    (host, handle)
}

fn set(host: &MockUiHost, cx: &mut TestAppContext, key: &str, value: serde_json::Value) {
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set(key, value),
        from_sync: false,
    });
    cx.run_until_parked();
}

fn type_into_sheet(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, text: &str) {
    let text = text.to_owned();
    handle.with_view(cx, |view, _, cx| {
        if let Some(field) = view.sub.fields.first().cloned() {
            field.update(cx, |input, cx| input.set_text(text, false, cx));
        }
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_engine_row_only_shows_where_webkit_is_offered(cx: &mut TestAppContext) {
    let (_, without) = settings_with(cx, false);
    assert!(!shown(cx, without.into(), "setting:general.engineMode"));
    let (_, with) = settings_with(cx, true);
    assert!(shown(cx, with.into(), "setting:general.engineMode"));
    assert!(shown(cx, with.into(), "engine-mode-about"));
}

#[gpui::test]
fn the_engine_tooltip_wraps_inside_the_settings_window(cx: &mut TestAppContext) {
    use crate::primitives::controls::{
        NATIVE_TOOLTIP_DELAY, NATIVE_TOOLTIP_HEIGHT, NATIVE_TOOLTIP_MAX_WIDTH,
    };
    let (_host, handle) = settings_with(cx, true);
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    let icon = visual
        .debug_bounds("engine-mode-about")
        .expect("info button");
    visual.simulate_mouse_move(icon.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    visual.executor().advance_clock(NATIVE_TOOLTIP_DELAY);
    visual.run_until_parked();
    let tip = visual
        .debug_bounds("tooltip-text")
        .expect("engine explanation");
    assert!(tip.size.height > crate::scale::px(NATIVE_TOOLTIP_HEIGHT));
    assert!(tip.size.width <= crate::scale::px(NATIVE_TOOLTIP_MAX_WIDTH));
    assert!(tip.left() >= gpui::px(0.));
    assert!(tip.right() <= visual.update(|window, _| window.viewport_size().width));
}

#[gpui::test]
fn the_engine_tooltip_tracks_the_mode_and_only_switching_is_inline(cx: &mut TestAppContext) {
    let (host, handle) = settings_with(cx, true);
    let row = crate::settings::rows::find("general.engineMode").expect("engine row");
    let inline = |cx: &mut TestAppContext| {
        handle
            .read_with(cx, |view, _| crate::settings::panes::description(view, row))
            .expect("open")
    };
    assert_eq!(inline(cx), None);
    let footer = |cx: &mut TestAppContext| {
        handle.read_view(cx, |view, _| crate::settings::engines::mode_footer(view))
    };
    assert_eq!(
        footer(cx),
        "Most pages open in Chromium. Streaming sites open in WebKit to play protected video."
    );
    handle
        .update(cx, |_, window, _| window.activate_a11y_for_tests())
        .expect("open");
    cx.run_until_parked();
    let tree = handle
        .update(cx, |_, window, _| window.a11y_tree_for_tests())
        .expect("open")
        .expect("tree");
    let info = tree
        .nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| node.label() == Some("About Engines"))
        .expect("info button");
    assert_eq!(info.description(), Some(footer(cx).as_str()));
    set(&host, cx, "protectedVideoInWebKit", json!(false));
    assert_eq!(footer(cx), "Most pages open in Chromium.");
    set(&host, cx, "engineMode", json!("chromium"));
    assert_eq!(
        footer(cx),
        "Opens every page in Chromium (no FairPlay video)."
    );
    send(cx, handle, "settings:sub:engines:mode:webkit");
    assert!(host.calls().contains(&HostCall::PageEngine(
        crate::host::PageEngineCommand::SetMode(EngineMode::Webkit)
    )));
    host.set_webkit(true, true, false);
    assert_eq!(footer(cx), "Switching…");
    assert_eq!(inline(cx).as_deref(), Some("Switching…"));
    host.take_calls();
    send(cx, handle, "settings:sub:engines:mode:automatic");
    assert!(!host.calls().iter().any(|call| matches!(
        call,
        HostCall::PageEngine(crate::host::PageEngineCommand::SetMode(_))
    )));
}

#[gpui::test]
fn the_advanced_pane_gates_engine_rows_by_mode(cx: &mut TestAppContext) {
    let (host, handle) = settings_with(cx, true);
    handle.with_view(cx, |view, _, cx| view.select(Pane::Advanced, cx));
    cx.run_until_parked();
    assert!(!shown(cx, handle.into(), "setting:advanced.pageEngine"));
    click(cx, handle.into(), "settings-open:webEngine");
    for id in [
        "setting:advanced.pageEngine",
        "setting:advanced.websiteEngines",
        "setting:advanced.engineSwitchKeepsPage",
        "setting:advanced.webKitFraudWarnings",
        "setting:advanced.enginesDiffer",
        "engine-add-rule",
    ] {
        assert!(shown(cx, handle.into(), id), "{id}");
    }
    assert!(!shown(cx, handle.into(), "engine-add-streaming"));
    set(
        &host,
        cx,
        "websiteEngines",
        json!({"https://example.com": "webkit"}),
    );
    assert!(shown(
        cx,
        handle.into(),
        "engine-rule-remove:https://example.com"
    ));
    assert!(shown(cx, handle.into(), "engine-streaming-remove"));
    handle.with_view(cx, |view, window, cx| {
        view.handle(
            crate::settings::panes::set("protectedVideoInWebKit", false),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    assert!(!host.store().snapshot().settings.protected_video_in_webkit);
    assert!(shown(cx, handle.into(), "engine-add-streaming"));
    set(&host, cx, "engineMode", json!("chromium"));
    assert!(!shown(cx, handle.into(), "setting:advanced.pageEngine"));
    assert!(!shown(cx, handle.into(), "setting:advanced.enginesDiffer"));
    assert!(shown(
        cx,
        handle.into(),
        "setting:advanced.engineSwitchKeepsPage"
    ));
    assert!(!shown(
        cx,
        handle.into(),
        "engine-rule-remove:https://example.com"
    ));
    set(&host, cx, "engineMode", json!("webkit"));
    assert!(!shown(cx, handle.into(), "setting:advanced.websiteEngines"));
    assert!(shown(
        cx,
        handle.into(),
        "setting:advanced.webKitFraudWarnings"
    ));
}

#[gpui::test]
fn the_rule_sheet_validates_saves_and_renames(cx: &mut TestAppContext) {
    let (host, handle) = settings_with(cx, true);
    send(cx, handle, "settings:sub:engines:ruleNew");
    assert_eq!(
        sheet(cx, handle),
        Some(Sheet::EngineRule {
            site: None,
            engine: PageEngine::Webkit,
            error: None
        })
    );
    type_into_sheet(cx, handle, "not a site");
    send(cx, handle, "settings:sub:engines:ruleSave");
    assert!(matches!(
        sheet(cx, handle),
        Some(Sheet::EngineRule {
            error: Some(RULE_ERROR),
            ..
        })
    ));
    assert!(shown(cx, handle.into(), "engine-rule-error"));
    type_into_sheet(cx, handle, "netflix.com");
    send(cx, handle, "settings:sub:engines:ruleEngine:chromium");
    send(cx, handle, "settings:sub:engines:ruleSave");
    assert_eq!(sheet(cx, handle), None);
    let rules = host.store().snapshot().settings.website_engines.clone();
    assert_eq!(
        rules.get("https://netflix.com"),
        Some(&PageEngine::Chromium)
    );
    send(
        cx,
        handle,
        "settings:sub:engines:ruleEdit:https://netflix.com",
    );
    type_into_sheet(cx, handle, "hulu.com");
    send(cx, handle, "settings:sub:engines:ruleSave");
    let rules = host.store().snapshot().settings.website_engines.clone();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules.get("https://hulu.com"), Some(&PageEngine::Chromium));
    send(cx, handle, "settings:sub:engines:ruleEdit:https://hulu.com");
    send(cx, handle, "settings:sub:engines:ruleRemove");
    assert!(host.store().snapshot().settings.website_engines.is_empty());
    assert_eq!(sheet(cx, handle), None);
}

#[gpui::test]
fn the_limits_sheet_hides_ad_blocking_when_blocking_is_off(cx: &mut TestAppContext) {
    let (host, handle) = settings_with(cx, true);
    click(cx, handle.into(), "engine-mode-about");
    assert_eq!(sheet(cx, handle), Some(Sheet::WebKitLimits));
    assert!(shown(cx, handle.into(), "webkit-limits:WebKit Ad Blocking"));
    host.set_content_blocker(Some(ContentBlockerView {
        enabled: false,
        ..ContentBlockerView::default()
    }));
    send(cx, handle, "settings:sub:engines:differ");
    send(cx, handle, "settings:sub:engines:limits");
    assert!(
        handle
            .read_with(cx, |view, _| blocking_off(view))
            .expect("open")
    );
    assert!(!shown(
        cx,
        handle.into(),
        "webkit-limits:WebKit Ad Blocking"
    ));
    assert!(shown(cx, handle.into(), "webkit-limits:WebKit Pages"));
    click(cx, handle.into(), "webkit-limits-done");
    assert_eq!(sheet(cx, handle), None);
}

#[gpui::test]
fn the_tab_menu_and_command_toggle_the_page_engine(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let state = browser.state();
    let listed = state.tab(tab.as_str()).expect("tab").clone();
    assert_eq!(
        ardia_state::engines::tab_menu_engine_item(&state, &listed).as_deref(),
        Some("Open in WebKit")
    );
    browser.update(cx, |view, window, cx| {
        crate::platform::set(crate::platform::Platform::Mac, cx);
        view.run_command(&format!("togglePageEngine:{tab}"), window, cx)
    });
    cx.run_until_parked();
    assert!(browser.host.calls().contains(&HostCall::PageEngine(
        crate::host::PageEngineCommand::Toggle(tab.clone())
    )));
}

fn typed_search_hits(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    query: &str,
) -> Vec<&'static str> {
    click(cx, handle.into(), "settings-search");
    cx.simulate_input(handle.into(), query);
    cx.run_until_parked();
    handle.read_view(cx, |view, _| {
        crate::settings::panes::result_rows(view)
            .iter()
            .map(|row| row.id)
            .collect()
    })
}

#[gpui::test]
fn settings_search_only_offers_webkit_rows_where_webkit_is_offered(cx: &mut TestAppContext) {
    let webkit_rows = [
        "general.engineMode",
        "advanced.pageEngine",
        "advanced.websiteEngines",
        "advanced.offerWebKitForProtectedVideo",
        "advanced.webKitFraudWarnings",
        "advanced.enginesDiffer",
    ];
    let (_, without) = settings_with(cx, false);
    let hits = typed_search_hits(cx, without, "webkit");
    for id in webkit_rows {
        assert!(!hits.contains(&id), "{id} leaked into {hits:?}");
    }
    let (_, with) = settings_with(cx, true);
    let hits = typed_search_hits(cx, with, "webkit");
    for id in webkit_rows {
        assert!(hits.contains(&id), "{id} missing from {hits:?}");
    }
}

#[gpui::test]
fn every_settings_search_hit_is_a_row_this_machine_can_show(cx: &mut TestAppContext) {
    for webkit in [false, true] {
        let (_, handle) = settings_with(cx, webkit);
        handle.read_view(cx, |view, _| {
            for row in crate::settings::rows::ROWS {
                let hits =
                    crate::settings::rows::search_in(row.title, &view.state.settings, &view.system);
                let found = hits.iter().any(|hit| hit.id == row.id);
                assert_eq!(
                    found,
                    row.searchable_in(&view.state.settings, &view.system),
                    "{}",
                    row.id
                );
                if found {
                    assert!(row.available_in(&view.system), "{} webkit={webkit}", row.id);
                }
                if row.shown_in(&view.state.settings, &view.system) && row.pane != Pane::Automations
                {
                    assert!(
                        crate::settings::panes::block_index(
                            &view.state.settings,
                            &view.system,
                            row.pane,
                            row.id,
                        )
                        .is_some(),
                        "{} webkit={webkit}",
                        row.id
                    );
                }
            }
        });
    }
}
