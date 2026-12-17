#[gpui::test]
fn the_shell_follows_interface_size_before_any_window_draws(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::actions::Action;
    use ardia_state::settings::SettingsPatch;

    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("set-s17"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    ardia_ui::scale::set(1.0);
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("interfaceScale", 1.25),
        from_sync: false,
    })
    .expect("saved");
    cx.update(|cx| shell.follow_interface_scale(cx));
    assert_eq!(shell.interface_scale, 1.25);
    assert_eq!(ardia_ui::scale::current(), 1.25);
    ardia_ui::scale::set(1.0);
}

#[gpui::test]
fn a_focus_effect_activates_ardia_and_selects_its_destination(cx: &mut gpui::TestAppContext) {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_ui::UiHost;
    use std::sync::Arc;

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "explicit-focus",
    )));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let window = ardia_state::WindowId::new("target");
    let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    app.register_gpui_window(window.clone(), handle);
    let other: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    let mut shell = super::Shell::new(app, super::ShellMode::Standalone);
    cx.update(|cx| {
        other
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        assert_eq!(cx.active_window(), Some(other));
        shell.apply(crate::ShellEffect::FocusWindow { window }, cx);
        assert_eq!(cx.active_window(), Some(handle));
    });
    assert_eq!(cx.app_activations(), vec![true]);
}

#[gpui::test]
fn a_dock_click_brings_back_and_activates_the_browser_window_that_is_not_shown(
    cx: &mut gpui::TestAppContext,
) {
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_ui::UiHost;
    use std::sync::Arc;

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "dock-reopened",
    )));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.dispatch_action(ardia_state::actions::Action::OpenWindow {
        kind: ardia_state::windows::WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    })
    .unwrap();
    let main = app
        .store()
        .snapshot()
        .focus_order
        .first()
        .cloned()
        .expect("a main window");
    let browser: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    app.register_gpui_window(main.clone(), browser);
    let other: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    cx.update(|cx| {
        other
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        app.take_effects();
        shell.apply(crate::ShellEffect::DockReopened, cx);
        let effects = app.take_effects();
        assert!(
            effects.contains(&crate::ShellEffect::FocusWindow {
                window: main.clone()
            }),
            "{effects:?}"
        );
        for effect in effects {
            shell.apply(effect, cx);
        }
        assert_eq!(cx.active_window(), Some(browser));
    });
    assert_eq!(cx.app_activations(), vec![true]);
}
