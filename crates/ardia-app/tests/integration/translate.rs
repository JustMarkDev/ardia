use std::sync::Arc;

use ardia_app::translate::native::{Answer, Blocks, LanguageStatus, Translator};
use ardia_app::translate::page::{PageOp, args_of, op_of};
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, ContextMenuTarget, EngineEvent, MockBrowserEngine};
use ardia_state::TabId;
use ardia_state::actions::{Action, NewTab};
use ardia_state::windows::WindowKind;
use ardia_ui::site::SiteAnswer;
use ardia_ui::{HostCommand, UiHost};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::fresh_store;

#[derive(Default)]
struct Model {
    opened: Mutex<Vec<String>>,
    cancelled: Mutex<Vec<String>>,
    broken: bool,
    slow: bool,
}

struct FakeTranslator(Arc<Model>);

impl Translator for FakeTranslator {
    fn available(&self) -> bool {
        true
    }

    fn user_languages(&self) -> Vec<String> {
        vec!["en-US".to_owned()]
    }

    fn language_name(&self, language: &str) -> String {
        match language {
            "fr" => "French",
            "en" => "English",
            "de" => "German",
            other => other,
        }
        .to_owned()
    }

    fn detect(&self, text: &str) -> Option<String> {
        if text.contains("Bonjour") {
            Some("fr".to_owned())
        } else {
            text.contains("Hello").then(|| "en".to_owned())
        }
    }

    fn status(&self, _source: &str, _target: &str) -> Answer<LanguageStatus> {
        Box::pin(async { Ok(LanguageStatus::Installed) })
    }

    fn supported_languages(&self) -> Answer<Vec<String>> {
        Box::pin(async { Ok(vec!["fr".to_owned(), "de".to_owned(), "en".to_owned()]) })
    }

    fn prepare(&self, _source: &str, _target: &str) -> Answer<()> {
        Box::pin(async { Ok(()) })
    }

    fn translate_blocks(
        &self,
        _source: &str,
        target: &str,
        blocks: Vec<Vec<String>>,
        _owner: &str,
    ) -> Answer<Blocks> {
        let broken = self.0.broken;
        let slow = self.0.slow;
        let target = target.to_owned();
        Box::pin(async move {
            if slow {
                std::thread::sleep(std::time::Duration::from_millis(
                    ardia_app::translate::PROGRESS_AFTER_MS + 100,
                ));
            }
            if broken {
                return Err("model down".to_owned());
            }
            Ok(blocks
                .into_iter()
                .map(|pieces| {
                    Some(
                        pieces
                            .into_iter()
                            .map(|piece| format!("[{target}]{piece}"))
                            .collect(),
                    )
                })
                .collect())
        })
    }

    fn open(&self, owner: &str) -> Answer<()> {
        self.0.opened.lock().push(owner.to_owned());
        Box::pin(async { Ok(()) })
    }

    fn cancel(&self, owner: &str) {
        self.0.cancelled.lock().push(owner.to_owned());
    }
}

#[derive(Default)]
struct Page {
    active: bool,
    next_fails: bool,
    served: bool,
    applied: Vec<(i64, Option<String>)>,
    reverted: usize,
    asked: Vec<Vec<Value>>,
}

struct Harness {
    engine: Arc<MockBrowserEngine>,
    app: Arc<AppCoordinator>,
    model: Arc<Model>,
    page: Arc<Mutex<Page>>,
}

impl Harness {
    fn new(broken: bool) -> Self {
        Self::with(broken, false)
    }

    fn with(broken: bool, slow: bool) -> Self {
        let store = Arc::new(fresh_store("translate"));
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
        app.set_waker(|| {});
        engine.set_policy(Arc::new(ardia_app::policy::AppPolicy::new(
            app.weak(),
            Vec::new(),
        )));
        app.start();
        let model = Arc::new(Model {
            broken,
            slow,
            ..Model::default()
        });
        app.set_translator(Arc::new(FakeTranslator(Arc::clone(&model))));
        let page = Arc::new(Mutex::new(Page::default()));
        let fake = Arc::clone(&page);
        engine.set_evaluator(move |_, expression| {
            let Some(op) = op_of(expression) else {
                return Ok(None);
            };
            let args = args_of(expression);
            let mut page = fake.lock();
            let answer = match op {
                PageOp::Sample => json!({
                    "lang": "fr",
                    "text": if page.active {
                        "Hello everyone, here is a page that was translated into English."
                    } else {
                        "Bonjour tout le monde, voici une page en français."
                    },
                    "active": page.active
                }),
                PageOp::Holds => json!(page.active),
                PageOp::Start => {
                    page.active = true;
                    json!(true)
                }
                PageOp::Next if page.next_fails => return Err(ardia_engine::EngineError::Cancelled),
                PageOp::Next => {
                    page.asked.push(args);
                    let first = !page.served;
                    page.served = true;
                    json!({
                        "passages": if first { json!([[1, [[2, "Bonjour"], [3, " le monde"]], 0]]) } else { json!([]) },
                        "more": false, "gone": !page.active, "done": 1, "total": 1
                    })
                }
                PageOp::Apply => {
                    if let Some(Value::Array(results)) = args.get(1) {
                        for result in results {
                            page.applied.push((
                                result[0].as_i64().unwrap_or_default(),
                                result[1].as_str().map(str::to_owned),
                            ));
                        }
                    }
                    json!(true)
                }
                PageOp::Revert => {
                    page.active = false;
                    page.reverted += 1;
                    json!(true)
                }
            };
            Ok(Some(Value::String(answer.to_string())))
        });
        let harness = Harness {
            engine,
            app,
            model,
            page,
        };
        harness.pump();
        harness
    }

    fn pump(&self) {
        for _ in 0..40 {
            self.app.poll_parked();
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn open(&self, url: &str) -> TabId {
        let state = self.app.store().snapshot();
        let window = state
            .window_order
            .iter()
            .find(|id| {
                state
                    .window(id.as_str())
                    .is_some_and(|w| w.kind == WindowKind::Main)
            })
            .cloned()
            .expect("a window");
        let tab = self
            .app
            .dispatch_action(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        self.pump();
        tab
    }

    fn loaded(&self, tab: &TabId) {
        let engine_tab = self.app.engine_tab(tab).expect("an engine tab");
        self.engine.emit(EngineEvent::LoadingChanged {
            tab: engine_tab,
            loading: false,
        });
        self.pump();
    }

    fn toasts(&self) -> Vec<String> {
        let state = self.app.store().snapshot();
        state
            .window_order
            .iter()
            .filter_map(|id| state.window(id.as_str()))
            .flat_map(|w| w.chrome.toasts.iter().map(|t| t.message.clone()))
            .collect()
    }
}

#[test]
fn a_foreign_page_is_detected_translated_and_reverted() {
    let h = Harness::new(false);
    let tab = h.open("https://lemonde.fr/");
    h.loaded(&tab);
    let view = h.app.translate_view(&tab);
    assert!(view.available);
    assert_eq!(view.source.as_deref(), Some("fr"));
    assert_eq!(view.target_name, "English");
    assert!(!view.translated);

    h.app
        .send(HostCommand::SiteAnswer(tab.clone(), SiteAnswer::Translate));
    h.pump();
    let view = h.app.translate_view(&tab);
    assert!(view.translated);
    assert_eq!(view.source_name, "French");
    assert_eq!(h.model.opened.lock().len(), 1);
    {
        let page = h.page.lock();
        assert!(page.applied.contains(&(2, Some("[en]Bonjour".to_owned()))));
        assert!(
            page.applied
                .contains(&(3, Some("[en] le monde".to_owned())))
        );
    }
    assert!(h.toasts().iter().any(|t| t == "Translated to English"));

    h.app.send(HostCommand::SiteAnswer(
        tab.clone(),
        SiteAnswer::ShowOriginal,
    ));
    h.pump();
    assert!(!h.app.translate_view(&tab).translated);
    assert_eq!(h.page.lock().reverted, 2);
    let token = h.model.opened.lock()[0].clone();
    assert!(!token.is_empty());
    let mut reverts = Vec::new();
    for call in h.engine.calls() {
        if let MockCall::DevTools(_, _, Some(params)) = call
            && let Some(expression) = params["expression"].as_str()
            && op_of(expression) == Some(PageOp::Revert)
        {
            reverts.push(args_of(expression));
        }
    }
    assert_eq!(reverts, [vec![Value::Null], vec![json!(token)]]);
    assert_eq!(h.model.cancelled.lock().len(), 1);
    assert!(h.toasts().iter().any(|t| t == "Translated back to French"));
}

#[test]
fn the_first_pass_asks_the_page_only_for_what_is_on_screen() {
    let h = Harness::new(false);
    let tab = h.open("https://lemonde.fr/");
    h.loaded(&tab);
    h.app
        .send(HostCommand::SiteAnswer(tab.clone(), SiteAnswer::Translate));
    h.pump();
    assert!(h.app.translate_view(&tab).translated);
    let asked = h.page.lock().asked.clone();
    assert!(!asked.is_empty());
    assert!(
        asked.iter().all(|args| args.get(3) == Some(&json!(true))),
        "the first pass finishes with the screen, and the follow pass translates the rest of the page: {asked:?}"
    );
}

#[test]
fn a_finished_translation_takes_its_progress_toast_away() {
    let h = Harness::with(false, true);
    let tab = h.open("https://lemonde.fr/");
    h.loaded(&tab);
    let shown = Arc::new(Mutex::new(false));
    let seen = Arc::clone(&shown);
    h.app.store().on_commit(move |state| {
        let progress = state.window_order.iter().any(|id| {
            state.window(id.as_str()).is_some_and(|w| {
                w.chrome
                    .toasts
                    .iter()
                    .any(|t| t.id == ardia_app::translate::PROGRESS_TOAST_ID)
            })
        });
        if progress {
            *seen.lock() = true;
        }
    });
    h.app
        .send(HostCommand::SiteAnswer(tab.clone(), SiteAnswer::Translate));
    h.pump();
    assert!(h.app.translate_view(&tab).translated);
    assert!(*shown.lock(), "a slow model shows the progress toast");
    assert_eq!(h.toasts(), vec!["Translated to English".to_owned()]);
}

#[test]
fn a_first_pass_that_loses_the_page_reverts_it_and_can_translate_again() {
    let h = Harness::new(false);
    let tab = h.open("https://lemonde.fr/");
    h.loaded(&tab);
    h.page.lock().next_fails = true;
    h.app
        .send(HostCommand::SiteAnswer(tab.clone(), SiteAnswer::Translate));
    h.pump();
    assert!(!h.app.translate_view(&tab).translated);
    assert!(!h.page.lock().active);
    assert_eq!(h.page.lock().reverted, 2);
    let token = h.model.opened.lock()[0].clone();
    assert!(h.model.cancelled.lock().contains(&token));
    assert!(
        !h.toasts()
            .iter()
            .any(|t| t.starts_with("Translation error"))
    );

    h.page.lock().next_fails = false;
    h.app
        .send(HostCommand::SiteAnswer(tab.clone(), SiteAnswer::Translate));
    h.pump();
    assert!(h.app.translate_view(&tab).translated);
}

#[test]
fn a_dead_model_reverts_and_says_why() {
    let h = Harness::new(true);
    let tab = h.open("https://lemonde.fr/");
    h.loaded(&tab);
    h.app
        .send(HostCommand::SiteAnswer(tab.clone(), SiteAnswer::Translate));
    h.pump();
    assert!(!h.app.translate_view(&tab).translated);
    assert!(
        h.toasts()
            .iter()
            .any(|t| t == "Translation error (model down)")
    );
}

#[test]
fn never_translating_a_site_hides_the_offer_and_languages_list_loads() {
    let h = Harness::new(false);
    let tab = h.open("https://lemonde.fr/");
    h.loaded(&tab);
    h.app.send(HostCommand::SiteAnswer(
        tab.clone(),
        SiteAnswer::NeverTranslate(true),
    ));
    h.pump();
    let view = h.app.translate_view(&tab);
    assert!(view.never);
    assert_eq!(view.source, None);
    let sites = h
        .app
        .store()
        .snapshot()
        .settings
        .never_translate_sites
        .clone();
    assert!(
        sites
            .values()
            .any(|list| list.contains(&"lemonde.fr".to_owned()))
    );
    assert!(h.app.translate_languages(&tab).is_empty());
    h.pump();
    let languages = h.app.translate_languages(&tab);
    assert_eq!(
        languages
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        vec!["English", "French", "German"]
    );
}

#[test]
fn the_page_menu_offers_translate_then_show_original() {
    let h = Harness::new(false);
    let tab = h.open("https://lemonde.fr/");
    let engine_tab = h.app.engine_tab(&tab).expect("an engine tab");
    let titles = |engine_tab| {
        h.engine
            .simulate_context_menu(
                engine_tab,
                ContextMenuTarget::Page("https://lemonde.fr/".into()),
            )
            .into_iter()
            .map(|item| (item.id, item.title))
            .collect::<Vec<_>>()
    };
    let offer = vec![(
        "translatePage".to_owned(),
        "Translate to English".to_owned(),
    )];
    let pick = |item: &str| {
        h.engine.emit(EngineEvent::ContextMenuCommand {
            tab: engine_tab,
            item: item.into(),
            text: String::new(),
            modifiers: json!({}),
        });
        h.pump();
    };

    h.loaded(&tab);
    assert_eq!(titles(engine_tab), offer);

    pick("translatePage");
    assert!(h.app.translate_view(&tab).translated);
    assert_eq!(
        titles(engine_tab),
        vec![("showOriginal".to_owned(), "Show Original".to_owned())]
    );

    pick("showOriginal");
    assert!(!h.app.translate_view(&tab).translated);
    assert!(h.toasts().iter().any(|t| t == "Translated back to French"));
    assert_eq!(titles(engine_tab), offer);

    h.engine.emit(EngineEvent::LoadingChanged {
        tab: engine_tab,
        loading: true,
    });
    h.pump();
    assert!(
        titles(engine_tab).is_empty(),
        "a new document drops the last page's language"
    );
    h.loaded(&tab);
    assert_eq!(titles(engine_tab), offer);

    let other = h.open("https://lemonde.fr/monde/");
    h.loaded(&other);
    let other_engine = h.app.engine_tab(&other).expect("an engine tab");
    assert_eq!(titles(other_engine), offer);
    h.app.send(HostCommand::SiteAnswer(
        tab.clone(),
        SiteAnswer::NeverTranslate(true),
    ));
    h.pump();
    assert!(
        titles(other_engine).is_empty(),
        "never translating the site reaches its other tabs"
    );
    h.app.send(HostCommand::SiteAnswer(
        tab.clone(),
        SiteAnswer::NeverTranslate(false),
    ));
    h.pump();
    assert_eq!(
        titles(other_engine),
        offer,
        "translating the site again reaches its other tabs"
    );

    pick("translatePage");
    h.engine.emit(EngineEvent::LoadingChanged {
        tab: engine_tab,
        loading: true,
    });
    h.pump();
    pick("showOriginal");
    assert!(
        titles(engine_tab).is_empty(),
        "showing the original during navigation must not restore the previous document's language"
    );
    h.loaded(&tab);
    assert_eq!(titles(engine_tab), offer);
}

#[test]
fn never_translate_refresh_waits_for_navigation_to_finish() {
    let h = Harness::new(false);
    let tab = h.open("https://lemonde.fr/");
    let other = h.open("https://lemonde.fr/monde/");
    h.loaded(&tab);
    h.loaded(&other);
    let engine_tab = h.app.engine_tab(&other).expect("an engine tab");
    let menu = || {
        h.engine.simulate_context_menu(
            engine_tab,
            ContextMenuTarget::Page("https://lemonde.fr/monde/".into()),
        )
    };
    h.app.send(HostCommand::SiteAnswer(
        tab.clone(),
        SiteAnswer::NeverTranslate(true),
    ));
    h.pump();
    h.engine.emit(EngineEvent::LoadingChanged {
        tab: engine_tab,
        loading: true,
    });
    h.pump();
    h.app.send(HostCommand::SiteAnswer(
        tab,
        SiteAnswer::NeverTranslate(false),
    ));
    h.pump();
    assert!(
        menu().is_empty(),
        "preference refresh must not detect the old document while another tab navigates"
    );
    h.loaded(&other);
    assert_eq!(menu()[0].id, "translatePage");
}

#[test]
fn show_original_drops_detection_of_the_translated_document() {
    let h = Harness::new(false);
    let tab = h.open("https://lemonde.fr/");
    let engine_tab = h.app.engine_tab(&tab).expect("an engine tab");
    let pick = |item: &str| {
        h.engine.emit(EngineEvent::ContextMenuCommand {
            tab: engine_tab,
            item: item.into(),
            text: String::new(),
            modifiers: json!({}),
        });
        h.pump();
    };
    h.loaded(&tab);
    pick("translatePage");
    assert!(h.app.translate_view(&tab).translated);
    h.engine.gate().hold(move |kind| {
        matches!(kind, ardia_engine::mock_gate::HeldKind::DevTools { tab, method }
            if *tab == engine_tab && method == "Runtime.evaluate")
    });
    h.loaded(&tab);
    assert_eq!(h.engine.gate().held().len(), 1);
    h.engine.gate().stop_holding();
    pick("showOriginal");
    assert!(!h.app.translate_view(&tab).translated);
    assert_eq!(h.app.translate_view(&tab).source.as_deref(), Some("fr"));
    assert_eq!(h.engine.gate().release_all(), 1);
    h.pump();
    assert_eq!(
        h.app.translate_view(&tab).source.as_deref(),
        Some("fr"),
        "a late sample of translated text must not clear the restored document's language"
    );
    let menu = h.engine.simulate_context_menu(
        engine_tab,
        ContextMenuTarget::Page("https://lemonde.fr/".into()),
    );
    assert_eq!(menu[0].id, "translatePage");
}
