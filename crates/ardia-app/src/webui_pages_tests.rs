use std::sync::Arc;

use ardia_engine::MockBrowserEngine;
use ardia_state::Action;
use ardia_state::ids::IdGen;
use ardia_state::windows::WindowKind;
use ardia_ui::UiHost;
use ardia_ui::settings::SettingsWindowView;
use ardia_ui::settings::rows::Pane;
use gpui::{Render, TestAppContext};

use crate::{AppCoordinator, CoordinatorConfig, telemetry_events, webui_pages};

#[gpui::test]
fn the_active_settings_window_pane_reaches_native_crash_context(cx: &mut TestAppContext) {
    let started = crate::telemetry::test_client::start_isolated(true);
    let _counting = ardia_telemetry::counts::counting_scope(ardia_telemetry::consent_now());
    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "settings-crash-context",
    )));
    let app = AppCoordinator::new(
        Arc::clone(&store),
        Arc::new(MockBrowserEngine::started()),
        CoordinatorConfig {
            background: true,
            scratch: true,
            ..CoordinatorConfig::default()
        },
    );
    app.dispatch_action(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: None,
        url: Some("ardia://history".into()),
        frame: None,
    })
    .expect("History opens");
    app.set_waker(|| {});
    app.start();
    app.pump();
    assert_eq!(
        webui_pages::active_page(&store.snapshot()).as_deref(),
        Some("history")
    );
    webui_pages::start(&store, ardia_state::store::now_ms());
    webui_pages::record();

    cx.update(ardia_ui::bind_global_keybindings);
    let host: Arc<dyn UiHost> = app;
    let settings = cx
        .update(|cx| {
            ardia_ui::settings::destination::request(
                ardia_ui::settings::SettingsDestination::pane(Pane::Appearance),
                cx,
            );
            ardia_ui::open_settings_window(host, cx)
        })
        .expect("Settings opens")
        .downcast::<SettingsWindowView>()
        .expect("the real Settings view");
    settings
        .update(cx, |_, window, _| window.activate_window())
        .expect("Settings is open");
    for _ in 0..1_000 {
        if settings
            .update(cx, |_, window, _| window.is_window_active())
            .expect("Settings is open")
        {
            break;
        }
        cx.executor().tick();
    }
    settings
        .update(cx, |view, window, cx| {
            assert!(
                window.is_window_active(),
                "Settings must be the active window"
            );
            assert_eq!(view.pane(), Pane::Appearance);
            let _ = view.render(window, cx);
        })
        .expect("Settings is open");

    webui_pages::record();
    let report = ardia_telemetry::native_crash::Report {
        time: ardia_state::store::now_ms() as f64,
        ..Default::default()
    };
    let context =
        ardia_telemetry::sanitize::clean_properties(&telemetry_events::crash_context(&report));
    assert_eq!(
        context[webui_pages::CRASH_FIELD]
            .as_str()
            .and_then(|pages| pages.split(',').next()),
        Some("settings/appearance:0"),
        "ctx_webui_pages must prefer the active Settings pane over the History tab"
    );
    settings
        .update(cx, |_, window, _| window.remove_window())
        .expect("Settings closes");
    drop(started);
}
