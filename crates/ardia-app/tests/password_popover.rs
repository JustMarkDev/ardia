#[cfg(target_os = "macos")]
mod common;

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::Arc;
    use std::time::Duration;

    use ardia_app::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::{BrowserEngine, MockBrowserEngine, PasswordPrompt};
    use ardia_state::actions::{Action, NewTab, ProfilePatch};
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{BrowserState, BrowserStore, TabId};
    use ardia_ui::{OpenWindowTarget, UiHost};
    use gpui::{AnyWindowHandle, Bounds, HeadlessAppContext, Pixels};

    const ORIGIN: &str = "https://x.example";

    struct Stage {
        cx: HeadlessAppContext,
        handle: AnyWindowHandle,
        app: Arc<AppCoordinator>,
        engine: Arc<MockBrowserEngine>,
        tab: TabId,
    }

    fn pump(app: &AppCoordinator) {
        for _ in 0..24 {
            if app.pump().rounds == 0 {
                break;
            }
        }
    }

    impl Stage {
        fn open(manager: &str) -> Stage {
            let store = Arc::new(BrowserStore::in_memory(
                BrowserState::from_session(
                    SessionData::fresh(LoadOptions::default()),
                    1_795_000_000_000,
                ),
                IdGen::with_launch(format!("pwpop-{manager}")),
            ));
            let engine = Arc::new(MockBrowserEngine::started());
            let dyn_engine: Arc<dyn BrowserEngine> = engine.clone();
            let app = AppCoordinator::new(
                store,
                dyn_engine,
                CoordinatorConfig {
                    background: true,
                    scratch: true,
                    ..CoordinatorConfig::default()
                },
            );
            app.set_waker(|| {});
            app.start();
            pump(&app);
            let window = app.store().snapshot().window_order[0].clone();
            let tab = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(format!("{ORIGIN}/login")),
                        ..NewTab::default()
                    },
                })
                .expect("opened")
                .tab
                .expect("tab");
            pump(&app);
            let profile = app
                .store()
                .snapshot()
                .tab(tab.as_str())
                .expect("listed")
                .profile_id
                .clone();
            let _ = app.dispatch_action(Action::UpdateProfile {
                profile,
                patch: ProfilePatch {
                    password_manager: Some(Some(manager.to_owned())),
                    ..ProfilePatch::default()
                },
            });
            pump(&app);
            let platform = gpui_platform::current_platform(true);
            let mut cx = HeadlessAppContext::with_platform(
                platform.text_system(),
                Arc::new(()),
                gpui_platform::current_headless_renderer,
            );
            cx.update(ardia_ui::bind_global_keybindings);
            let host: Arc<dyn UiHost> = app.clone();
            let handle = cx
                .update(|cx| {
                    ardia_ui::open_browser_window(
                        host,
                        OpenWindowTarget {
                            window_id: window,
                            ..OpenWindowTarget::default()
                        },
                        cx,
                    )
                })
                .expect("the window opens");
            let mut stage = Stage {
                cx,
                handle,
                app,
                engine,
                tab,
            };
            stage.settle();
            stage
        }

        fn log_in(&mut self) {
            let live = self.app.engine_tab(&self.tab).expect("engine tab");
            self.engine
                .simulate_password_prompt(
                    live,
                    PasswordPrompt {
                        state: "save".into(),
                        origin: ORIGIN.into(),
                        username: "ann@x.example".into(),
                        usernames: vec!["ann@x.example".into()],
                        password_length: Some(12),
                        ..PasswordPrompt::default()
                    },
                )
                .expect("prompt");
        }

        fn frame(&mut self) {
            pump(&self.app);
            self.cx.advance_clock(Duration::from_millis(16));
            self.cx
                .update_window(self.handle, |_, window, _| window.refresh())
                .expect("the window is open");
            self.cx.run_until_parked();
        }

        fn settle(&mut self) {
            for _ in 0..30 {
                self.frame();
            }
        }

        fn popover(&mut self) -> Option<Bounds<Pixels>> {
            self.cx
                .update_window(self.handle, |_, window, _| {
                    window.debug_bounds("site-password-prompt")
                })
                .expect("the window is open")
        }

        fn keep(&mut self, name: &str, popover: Option<Bounds<Pixels>>) {
            let Some(dir) = std::env::var_os("ARDIA_PASSWORD_POPOVER_SHOTS") else {
                return;
            };
            let mut image = self
                .cx
                .capture_screenshot(self.handle)
                .expect("an offscreen render");
            let scale = image.width() as f32
                / self
                    .cx
                    .update_window(self.handle, |_, window, _| {
                        f32::from(window.viewport_size().width)
                    })
                    .expect("the window is open");
            if let Some(bounds) = popover {
                outline(&mut image, bounds, scale);
            }
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).expect("the shots folder");
            let label = std::env::var("ARDIA_SHOT_LABEL").unwrap_or_else(|_| "now".into());
            image
                .save(dir.join(format!("password-popover-{name}-{label}.png")))
                .expect("the png is written");
        }
    }

    fn outline(image: &mut image::RgbaImage, bounds: Bounds<Pixels>, scale: f32) {
        let ink = image::Rgba([229, 72, 77, 255]);
        let left = (f32::from(bounds.origin.x) * scale) as u32;
        let top = (f32::from(bounds.origin.y) * scale) as u32;
        let right = ((f32::from(bounds.origin.x + bounds.size.width) * scale) as u32)
            .min(image.width().saturating_sub(1));
        let bottom = ((f32::from(bounds.origin.y + bounds.size.height) * scale) as u32)
            .min(image.height().saturating_sub(1));
        let stroke = (3.0 * scale) as u32;
        for y in top..=bottom {
            for x in left..=right {
                let edge = x < left + stroke
                    || x + stroke > right
                    || y < top + stroke
                    || y + stroke > bottom;
                if edge {
                    image.put_pixel(x, y, ink);
                }
            }
        }
    }

    pub fn main() {
        for (manager, shows) in [("ardia", true), ("none", false)] {
            let mut stage = Stage::open(manager);
            stage.log_in();
            if shows {
                assert!(
                    crate::common::poll_until(|| {
                        stage.frame();
                        stage.popover().is_some()
                    }),
                    "the save password popover never opened"
                );
            }
            stage.settle();
            let popover = stage.popover();
            let shown = stage
                .app
                .site_page(&stage.tab)
                .is_some_and(|page| page.password.is_some());
            stage.keep(manager, popover);
            assert_eq!(shown, shows, "password manager {manager}: prompt state");
            assert_eq!(
                popover.is_some(),
                shows,
                "password manager {manager}: popover laid out"
            );
        }
        eprintln!(
            "password_popover: the save password popover opens only when Ardia keeps passwords"
        );
    }
}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
