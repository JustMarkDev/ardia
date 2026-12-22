use ardia_engine::EngineTabId;
use ardia_state::TabId;
use ardia_ui::host::UiHost;

use crate::coordinator::AppCoordinator;

pub const HANDLER: &str = "scrollDirection";

pub fn payload(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

pub fn tells_every_page(told: Option<bool>, wanted: bool) -> bool {
    told != Some(wanted)
}

pub const ASK: &str = "scrollDirectionAsk";

fn runs_page_script(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "file"]
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
    })
}

impl AppCoordinator {
    pub(crate) fn show_toolbar_unless_page_answers(&self, page: EngineTabId, tab: &TabId) {
        let answers = self
            .engine()
            .and_then(|engine| engine.tab_info(page).ok())
            .is_some_and(|info| runs_page_script(&info.committed_url));
        if !answers {
            self.reveal_toolbar(tab);
        }
    }

    pub(crate) fn show_toolbar_over_load_error(&self, page: EngineTabId) {
        if let Some(tab) = self.state_tab(page) {
            self.reveal_toolbar(&tab);
        }
    }

    fn hides_toolbar_while_scrolling(&self) -> bool {
        self.store()
            .snapshot()
            .settings
            .hide_toolbar_while_scrolling
    }

    fn switch_page_scroll_direction(&self, tab: EngineTabId, on: bool) {
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.call_page(tab, HANDLER, payload(on))
        {
            log::debug!("{tab} didn't take the scroll direction switch: {problem}");
        }
    }

    pub(crate) fn tell_page_scroll_direction(&self, tab: EngineTabId) {
        if self.hides_toolbar_while_scrolling() {
            self.switch_page_scroll_direction(tab, true);
        }
    }

    pub(crate) fn answer_page_scroll_direction(&self, tab: EngineTabId) {
        self.switch_page_scroll_direction(tab, self.hides_toolbar_while_scrolling());
    }

    pub(crate) fn sync_page_scroll_direction(&self, wanted: bool) {
        let (tabs, shown) = {
            let mut bridge = self.bridge.lock();
            let told = bridge.page_scroll_direction.replace(wanted);
            if !tells_every_page(told, wanted) {
                return;
            }
            let mut shown = false;
            if !wanted {
                for runtime in bridge.tab_runtime.values_mut() {
                    shown |= std::mem::take(&mut runtime.scrolled_down);
                }
            }
            let tabs: Vec<EngineTabId> = bridge.tabs.iter().map(|(_, tab)| *tab).collect();
            (tabs, shown)
        };
        if shown {
            self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
        }
        for tab in tabs {
            self.switch_page_scroll_direction(tab, wanted);
        }
    }
}

#[cfg(test)]
mod tests {
    use ardia_engine::{BrowserEngine, EngineEvent, PageMessage};
    use ardia_state::actions::Action;
    use ardia_state::settings::SettingsPatch;

    use super::*;
    use crate::tab_lifecycle::tests::World;

    fn switches(world: &World, tab: EngineTabId) -> Vec<String> {
        world
            .engine
            .page_calls(tab)
            .into_iter()
            .filter(|(kind, _, _)| kind == HANDLER)
            .map(|(_, _, json)| json)
            .collect()
    }

    fn hello(world: &World, tab: EngineTabId, main_frame: bool) {
        page_says(world, tab, "hello", "{\"top\":true}", main_frame);
    }

    fn page_says(world: &World, tab: EngineTabId, kind: &str, json: &str, main_frame: bool) {
        world.engine.emit(EngineEvent::PageMessage {
            tab,
            message: PageMessage {
                kind: kind.into(),
                json: json.into(),
                frame_id: if main_frame {
                    String::new()
                } else {
                    "child".into()
                },
                main_frame,
                origin: None,
            },
        });
        world.pump();
    }

    fn hide_toolbar(world: &World, on: bool) {
        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: SettingsPatch::new().set("hideToolbarWhileScrolling", on),
            from_sync: false,
        });
        world.pump();
    }

    #[test]
    fn pages_track_scroll_direction_only_while_the_toolbar_hides_on_scroll() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(2);
        let front = world.engine_tab(&world.front);
        let hidden = world.engine_tab(&world.hidden[0]);
        hello(&world, front, true);
        assert!(switches(&world, front).is_empty());

        hide_toolbar(&world, true);
        assert_eq!(switches(&world, front), ["true"]);
        assert_eq!(switches(&world, hidden), ["true"]);

        hello(&world, front, true);
        hello(&world, front, false);
        assert_eq!(switches(&world, front), ["true", "true"]);

        hide_toolbar(&world, false);
        assert_eq!(switches(&world, front), ["true", "true", "false"]);
        assert_eq!(switches(&world, hidden), ["true", "false"]);

        hello(&world, hidden, true);
        world.app.sync_page_scroll_direction(false);
        assert_eq!(switches(&world, hidden), ["true", "false"]);
    }

    #[test]
    fn a_page_back_from_the_cache_or_a_prerender_gets_the_setting_as_it_is_now() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let front = world.engine_tab(&world.front);
        page_says(&world, front, ASK, "{}", true);
        assert_eq!(switches(&world, front), ["false"]);

        hide_toolbar(&world, true);
        assert_eq!(switches(&world, front), ["false", "true"]);
        page_says(&world, front, ASK, "{}", true);
        assert_eq!(switches(&world, front), ["false", "true", "true"]);

        page_says(&world, front, ASK, "{}", false);
        assert_eq!(switches(&world, front), ["false", "true", "true"]);
    }

    #[test]
    fn turning_the_setting_back_on_at_the_top_of_a_page_keeps_the_toolbar() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let front = world.engine_tab(&world.front);
        let tab = world.front.clone();
        hide_toolbar(&world, true);
        page_says(&world, front, "scroll", "{\"state\":\"down\"}", true);
        assert!(world.app.bridge.lock().runtime(&tab).scrolled_down);

        hide_toolbar(&world, false);
        assert!(!world.app.bridge.lock().runtime(&tab).scrolled_down);
        page_says(&world, front, "scroll", "{\"state\":\"top\"}", true);
        hide_toolbar(&world, true);
        assert!(!world.app.bridge.lock().runtime(&tab).scrolled_down);

        page_says(&world, front, "scroll", "{\"state\":\"down\"}", true);
        assert!(world.app.bridge.lock().runtime(&tab).scrolled_down);
    }

    fn shrink_toolbar(world: &World, page: EngineTabId) {
        page_says(world, page, "scroll", "{\"state\":\"down\"}", true);
    }

    fn open(world: &World, page: EngineTabId, url: &str) {
        world.engine.load_url(page, url, true).unwrap();
        world.pump();
    }

    #[test]
    fn a_page_opened_over_a_shrunk_toolbar_decides_when_it_can_say_where_it_starts() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let front = world.engine_tab(&world.front);
        let hidden = world.engine_tab(&world.hidden[0]);
        let shrunk = |tab| world.app.bridge.lock().runtime(tab).scrolled_down;
        hide_toolbar(&world, true);
        shrink_toolbar(&world, front);
        shrink_toolbar(&world, hidden);

        open(&world, front, "https://next.example/");
        assert!(shrunk(&world.front));
        page_says(&world, front, "scroll", "{\"state\":\"top\"}", true);
        assert!(!shrunk(&world.front));

        shrink_toolbar(&world, front);
        open(&world, front, "data:text/html,plain");
        assert!(!shrunk(&world.front));

        shrink_toolbar(&world, front);
        world.engine.emit(EngineEvent::LoadFailed {
            tab: front,
            url: "https://down.example/".into(),
            code: -105,
            description: "ERR_NAME_NOT_RESOLVED".into(),
        });
        world.pump();
        assert!(!shrunk(&world.front));
        assert!(shrunk(&world.hidden[0]));
    }

    #[test]
    fn only_web_and_file_pages_run_the_page_script() {
        for url in ["https://a.test/", "HTTP://a.test/", "file:///tmp/a.html"] {
            assert!(runs_page_script(url), "{url}");
        }
        for url in [
            "",
            "about:blank",
            "chrome://settings/",
            "data:text/html,a",
            "httpsx://a",
        ] {
            assert!(!runs_page_script(url), "{url}");
        }
    }

    #[test]
    fn turning_the_setting_off_after_a_launch_with_it_on_reaches_every_page() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let front = world.engine_tab(&world.front);
        let hidden = world.engine_tab(&world.hidden[0]);
        hide_toolbar(&world, true);
        world.app.bridge.lock().page_scroll_direction = None;
        let told_front = switches(&world, front).len();
        let told_hidden = switches(&world, hidden).len();
        hello(&world, front, true);
        hello(&world, hidden, true);
        assert_eq!(switches(&world, front)[told_front..], ["true"]);
        assert_eq!(switches(&world, hidden)[told_hidden..], ["true"]);

        hide_toolbar(&world, false);
        assert_eq!(switches(&world, front)[told_front..], ["true", "false"]);
        assert_eq!(switches(&world, hidden)[told_hidden..], ["true", "false"]);
    }

    #[test]
    fn turning_the_setting_off_and_on_before_the_pump_still_shows_the_toolbar() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = World::new(1);
        let front = world.engine_tab(&world.front);
        let tab = world.front.clone();
        hide_toolbar(&world, true);
        page_says(&world, front, "scroll", "{\"state\":\"down\"}", true);
        assert!(world.app.bridge.lock().runtime(&tab).scrolled_down);
        let told = switches(&world, front).len();

        for on in [false, true] {
            world.app.dispatch_quietly(Action::UpdateSettings {
                patch: SettingsPatch::new().set("hideToolbarWhileScrolling", on),
                from_sync: false,
            });
        }
        world.pump();
        assert!(!world.app.bridge.lock().runtime(&tab).scrolled_down);
        assert_eq!(switches(&world, front)[told..], ["false", "true"]);
    }

    #[test]
    fn only_a_change_from_what_the_pages_were_told_reaches_every_page() {
        assert!(tells_every_page(None, false));
        assert!(tells_every_page(None, true));
        assert!(!tells_every_page(Some(true), true));
        assert!(tells_every_page(Some(true), false));
        assert!(!tells_every_page(Some(false), false));
        assert_eq!(payload(true), "true");
        assert_eq!(payload(false), "false");
    }
}
