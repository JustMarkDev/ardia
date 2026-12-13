use std::sync::Arc;

use ardia_app::CoordinatorConfig;
use ardia_engine::{BrowserEngine, ContextMenuTarget, EngineEvent, MockBrowserEngine};
use ardia_state::settings::SettingsPatch;
use serde_json::json;

use crate::common::{Harness, fresh_store};

fn harness() -> Harness {
    Harness::prepared(
        fresh_store("selection-search"),
        MockBrowserEngine::started(),
        CoordinatorConfig::default(),
        |h| {
            h.engine
                .set_policy(Arc::new(ardia_app::policy::AppPolicy::new(
                    h.app.weak(),
                    Vec::new(),
                )))
        },
    )
}

impl Harness {
    fn engine_choice(&self, id: &str) {
        self.settings(SettingsPatch::new().set("searchEngine", id));
    }

    fn urls(&self) -> Vec<String> {
        self.state().tabs.values().map(|t| t.url.clone()).collect()
    }
}

#[test]
fn the_page_menu_names_and_searches_with_the_default_engine() {
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = harness();
    let page = h.open_active("https://page.example/");
    let engine_tab = h.app.engine_tab(&page).expect("the page is in the engine");

    h.engine_choice("google");
    let items = h.engine.simulate_context_menu(
        engine_tab,
        ContextMenuTarget::Selection("hello \n  world".into()),
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Search Google for “hello world”");
    assert_eq!(
        items[0].replaces.as_deref(),
        Some("search"),
        "it takes the place of Chromium's own search item"
    );

    h.engine_choice("bing");
    let items = h.engine.simulate_context_menu(
        engine_tab,
        ContextMenuTarget::Selection("hello world".into()),
    );
    assert_eq!(
        items[0].title, "Search Bing for “hello world”",
        "a default changed while the app runs shows at once"
    );
    assert!(
        h.engine
            .simulate_context_menu(engine_tab, ContextMenuTarget::Selection("   ".into()))
            .is_empty()
    );
    assert!(
        h.engine
            .simulate_context_menu(
                engine_tab,
                ContextMenuTarget::Page("https://page.example/".into())
            )
            .is_empty()
    );

    let before = h.state().tabs.len();
    h.engine.emit(EngineEvent::ContextMenuCommand {
        tab: engine_tab,
        item: "search".into(),
        text: "hello world".into(),
        modifiers: json!({}),
    });
    h.pump();
    assert_eq!(h.state().tabs.len(), before + 1, "the search opens a tab");
    assert!(
        h.urls()
            .iter()
            .any(|url| url == "https://www.bing.com/search?q=hello%20world"
                || url == "https://www.bing.com/search?q=hello+world"),
        "the search uses the default engine: {:?}",
        h.urls()
    );
}

#[gpui::test]
fn page_plugin_actions_are_available_only_in_windows_that_can_show_them(
    cx: &mut gpui::TestAppContext,
) {
    use ardia_ui::chrome_slots::{self, Composition, Contribution, SlotId};
    use gpui::IntoElement;

    let _scope = ardia_app::control_scope::ControlScope::isolated();
    let h = harness();
    let url = "https://page.example/";
    let main = h.open_active(url);
    let little = h
        .app
        .dispatch_action(ardia_state::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::LittleArdia,
            profile: None,
            url: Some(url.into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    h.pump();
    let _handle = cx.update(|cx| {
        chrome_slots::register(
            Contribution::new("menu", SlotId::MenusPage, Composition::Append, |_, _| {
                gpui::div().into_any_element()
            }),
            cx,
        )
    });
    let offered = |tab| {
        h.engine
            .simulate_context_menu(h.live(tab), ContextMenuTarget::Page(url.into()))
            .iter()
            .any(|entry| entry.id == "ardia.pluginPageMenu")
    };
    assert!(offered(&main));
    assert!(!offered(&h.active(&little)));
}
