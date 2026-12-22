use crate::coordinator::AppCoordinator;
use gpui::App;
use std::sync::Arc;

pub fn install(cx: &mut App, coordinator: Arc<AppCoordinator>) {
    crate::text_services::install_commands(cx);
    if coordinator.hidden_instance() {
        cx.isolate_clipboard();
        return;
    }
    if coordinator.backend() == ardia_engine::EngineBackend::Linux {
        cx.set_global(ardia_ui::primitives::text_input::EngineClipboard(
            std::rc::Rc::new(move || {
                let reply = coordinator
                    .engine()
                    .map(|engine| engine.read_clipboard_text());
                futures::FutureExt::boxed_local(async move { reply?.await.ok() })
            }),
        ));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use ardia_engine::{EngineBackend, MockBrowserEngine};
    use ardia_ui::primitives::text_input::{EngineClipboard, read_clipboard_text};
    use gpui::{ClipboardItem, TestAppContext};

    use crate::coordinator::AppCoordinator;

    const PERSONS: &str = "the person's own copy";

    fn coordinator(background: bool, backend: EngineBackend) -> Arc<AppCoordinator> {
        AppCoordinator::new(
            Arc::new(crate::test_fixtures::fresh_store(
                ardia_state::ids::IdGen::with_launch("hidden-clipboard"),
            )),
            Arc::new(MockBrowserEngine::started().reporting(backend)),
            crate::CoordinatorConfig {
                background,
                scratch: true,
                ..crate::CoordinatorConfig::default()
            },
        )
    }

    fn system_text(cx: &TestAppContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn pasted(cx: &mut TestAppContext) -> Option<String> {
        let seen = Rc::new(RefCell::new(None));
        let record = seen.clone();
        cx.update(|cx| read_clipboard_text(cx, move |text, _| *record.borrow_mut() = text));
        cx.run_until_parked();
        seen.take()
    }

    #[gpui::test]
    fn a_hidden_instance_copies_and_pastes_without_the_system_clipboard(cx: &mut TestAppContext) {
        let _commands = crate::text_services::CommandsForTest::hold();
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let cx = &mut cx.new_app();
            cx.write_to_clipboard(ClipboardItem::new_string(PERSONS.into()));
            cx.update(|cx| super::install(cx, coordinator(true, backend)));
            assert!(!cx.update(|cx| cx.has_global::<EngineClipboard>()));
            assert_eq!(pasted(cx), None);
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("a link".into())));
            assert_eq!(pasted(cx).as_deref(), Some("a link"));
            assert_eq!(system_text(cx).as_deref(), Some(PERSONS));
        }
    }

    #[gpui::test]
    fn a_visible_instance_copies_to_the_system_clipboard(cx: &mut TestAppContext) {
        let _commands = crate::text_services::CommandsForTest::hold();
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            let cx = &mut cx.new_app();
            cx.write_to_clipboard(ClipboardItem::new_string(PERSONS.into()));
            cx.update(|cx| super::install(cx, coordinator(false, backend)));
            assert_eq!(
                cx.update(|cx| cx.has_global::<EngineClipboard>()),
                backend == EngineBackend::Linux
            );
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string("a link".into())));
            assert_eq!(system_text(cx).as_deref(), Some("a link"));
        }
    }
}
