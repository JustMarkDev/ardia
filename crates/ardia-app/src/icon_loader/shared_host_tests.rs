use std::collections::BTreeMap;
use std::sync::Arc;

use ardia_engine::EngineEvent;
use ardia_state::TabId;
use ardia_state::actions::{Action, NewTab, PageUpdate};
use ardia_ui::primitives::favicon::{
    Favicon, favicon_of, resolve_history_favicon, resolve_listed_favicon, resolve_page_favicon,
    tab_favicon_of,
};
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::tests::StoredIcons;
use crate::favicons::{self, tests::png};

const HOST: &str = "https://office.example/";
const APPS: [&str; 4] = ["document", "sheet", "slides", "form"];

fn page_of(app: &str) -> String {
    format!("{HOST}{app}/1")
}

fn icon_of(app: &str) -> String {
    format!("https://static.example/{app}.png")
}

fn picture(app: &str) -> Vec<u8> {
    let shade = 40 + 50 * APPS.iter().position(|known| *known == app).unwrap() as u8;
    png(32, 32, move |x, _| {
        if x < 16 {
            [255, shade, 0, 255]
        } else {
            [0, shade, 255, 255]
        }
    })
}

fn shows(favicon: Favicon, app: &str) -> bool {
    let wanted = favicons::prepare(&picture(app)).unwrap().image;
    match favicon {
        Favicon::Image(image) | Favicon::Template { image, .. } => {
            image.as_bytes(0) == wanted.as_bytes(0)
        }
        _ => false,
    }
}

#[derive(Clone, Default)]
struct GuessingStore {
    pages: Arc<Mutex<BTreeMap<String, String>>>,
}

impl GuessingStore {
    fn knowing(world: &StoredIcons, apps: &[&str]) -> Self {
        let store = Self::default();
        for app in apps {
            store.learn(app);
        }
        let answers = store.clone();
        world
            .engine
            .set_service_handler("ac_favicons_get", move |_, asked| {
                let pages = asked["pages"].as_array().cloned().unwrap_or_default();
                let found = pages.into_iter().filter_map(|page| {
                    let page = page.as_str()?.to_owned();
                    let app = answers.page_or_guess(&page)?;
                    let png = base64::engine::general_purpose::STANDARD.encode(picture(&app));
                    Some((page, json!({ "png": png, "icon": icon_of(&app) })))
                });
                Ok(json!({ "pages": Value::Object(found.collect::<Map<_, _>>()) }))
            });
        store
    }

    fn learn(&self, app: &str) {
        self.pages.lock().insert(page_of(app), app.to_owned());
    }

    fn page_or_guess(&self, page: &str) -> Option<String> {
        let pages = self.pages.lock();
        let guess = || pages.values().next().filter(|_| page.starts_with(HOST));
        pages.get(page).or_else(guess).cloned()
    }
}

impl StoredIcons {
    fn serve_every_app(&self) {
        for app in APPS {
            self.engine.set_icon(&icon_of(app), picture(app));
        }
    }

    fn requests(&self, app: &str) -> usize {
        let asked = self.engine.icon_fetches();
        asked.iter().filter(|(_, url)| *url == icon_of(app)).count()
    }

    fn wait_for_chromiums_answer(&self, app: &str) {
        self.wait_for("Chromium answers for the page", || {
            self.app.page_favicon(&self.profile, &page_of(app))
        });
    }

    fn some_frames(&self, draw: impl Fn()) {
        for _ in 0..5 {
            draw();
            self.app.pump();
            self.app.poll_parked();
        }
    }

    fn history_row(&self, app: &str) -> Favicon {
        let icon = icon_of(app);
        resolve_history_favicon(
            &page_of(app),
            Some(&icon),
            "",
            self.app.as_ref(),
            &self.profile,
        )
    }

    fn sleeping_tab(&self, app: &str) -> TabId {
        let window = self.app.store.snapshot().window_order[0].clone();
        let tab = NewTab {
            url: Some(page_of(app)),
            background: true,
            ..NewTab::default()
        };
        let made = self.app.store.dispatch(Action::NewTab { window, tab });
        let tab = made.unwrap().tab.unwrap();
        let update = PageUpdate {
            favicon: Some(Some(icon_of(app))),
            ..PageUpdate::default()
        };
        let listed = Action::UpdatePage {
            tab: tab.clone(),
            update,
        };
        self.app.store.dispatch(listed).unwrap();
        let tabs = vec![tab.clone()];
        self.app
            .dispatch_action(Action::SleepTabs { tabs })
            .unwrap();
        tab
    }

    fn drawn_tab(&self, tab: &TabId) -> Favicon {
        let state = self.app.store.snapshot();
        let tab = state.tab(tab.as_str()).unwrap();
        resolve_listed_favicon(tab, tab_favicon_of(tab), self.app.as_ref())
    }

    fn without_an_address(&self, app: &str) -> Favicon {
        let page = page_of(app);
        let bare = favicon_of(&page, None, None, "");
        resolve_page_favicon(bare, &page, self.app.as_ref(), &self.profile)
    }
}

#[test]
fn a_guess_never_wins_over_a_rows_own_icon_and_costs_one_request() {
    let world = StoredIcons::new();
    world.serve_every_app();
    GuessingStore::knowing(&world, &APPS[..1]);
    for app in APPS {
        let tab = world.sleeping_tab(app);
        world.wait_for_chromiums_answer(app);
        let rows: [&dyn Fn() -> Favicon; 2] =
            [&|| world.drawn_tab(&tab), &|| world.history_row(app)];
        for row in rows {
            world.wait_for("the row's own icon shows", || {
                shows(row(), app).then_some(())
            });
            world.some_frames(|| assert!(shows(row(), app), "{app}"));
        }
        assert!(world.app.engine_tab(&tab).is_none(), "{app} is asleep");
        assert_eq!(world.requests(app), usize::from(app != "document"), "{app}");
    }
}

#[test]
fn a_page_icon_at_the_rows_own_address_is_drawn_without_a_request() {
    let world = StoredIcons::new();
    world.serve_every_app();
    GuessingStore::knowing(&world, &APPS);
    for app in APPS {
        let tab = world.sleeping_tab(app);
        world.wait_for_chromiums_answer(app);
        world.some_frames(|| {
            assert!(shows(world.drawn_tab(&tab), app), "{app}");
            assert!(shows(world.history_row(app), app), "{app}");
        });
        assert_eq!(world.requests(app), 0, "{app}");
    }
}

#[test]
fn a_guess_stays_until_the_rows_own_icon_has_loaded() {
    let world = StoredIcons::new();
    GuessingStore::knowing(&world, &APPS[..1]);
    world
        .engine
        .set_icon(&icon_of("sheet"), b"<html>404</html>".to_vec());
    world.wait_for_chromiums_answer("sheet");
    world.wait_for("the site is asked", || {
        assert!(shows(world.history_row("sheet"), "document"));
        (world.requests("sheet") == 1).then_some(())
    });
    world.some_frames(|| assert!(shows(world.history_row("sheet"), "document")));
    assert_eq!(world.requests("sheet"), 1, "a failed try isn't repeated");
}

#[test]
fn a_guess_is_dropped_once_the_page_reports_its_own_icon() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let world = StoredIcons::new();
    world.serve_every_app();
    let chromium = GuessingStore::knowing(&world, &APPS[..1]);
    let window = world.app.store.snapshot().window_order[0].clone();
    let tab = NewTab {
        url: Some(page_of("document")),
        ..NewTab::default()
    };
    let opened = world.app.dispatch_action(Action::NewTab { window, tab });
    let tab = opened.unwrap().tab.unwrap();
    let another = Action::OpenWindow {
        kind: ardia_state::windows::WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    };
    let another = world.app.store.dispatch(another).unwrap().window.unwrap();
    let engine_tab = world.wait_for("the page opens", || world.app.engine_tab(&tab));
    for app in APPS {
        world.engine.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: page_of(app),
        });
        world.wait_for("a guess is drawn for the page", || {
            shows(world.without_an_address(app), "document").then_some(())
        });
        chromium.learn(app);
        world.engine.emit(EngineEvent::FaviconChanged {
            tab: engine_tab,
            url: Some(icon_of(app)),
        });
        let repainted = world.app.pump().repaint.contains(&another);
        assert!(
            repainted || app == "document",
            "the other window, for {app}"
        );
        world.wait_for("the tab shows the icon its page reported", || {
            shows(world.drawn_tab(&tab), app).then_some(())
        });
        world.wait_for("the guess kept for the page is replaced", || {
            shows(world.without_an_address(app), app).then_some(())
        });
    }
}
