use std::time::Duration;

use ardia_engine::EngineTabId;
use ardia_state::actions::Action;
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::store::now_ms;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, TabId};

use crate::coordinator::AppCoordinator;
use crate::counted::Counted;
use crate::download_watch::closes_little_on_download;

const UNLISTED_WAIT: Duration = Duration::from_secs(30);
const LAST_LOOK: Duration = Duration::from_secs(5);
const LATEST_NEWS_MS: f64 = 600_000.0;

pub(crate) struct LittleDownload {
    urls: [String; 2],
    since: f64,
    private: bool,
    overdue: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Unlisted,
    Asking,
    Decided(Box<Download>),
}

fn could_have_started(opened_at: f64, noted_at: f64) -> f64 {
    opened_at.max(noted_at - LATEST_NEWS_MS)
}

impl LittleDownload {
    fn is(&self, download: &Download) -> bool {
        self.urls
            .iter()
            .any(|url| !url.is_empty() && *url == download.url)
            && download.start_time.is_some_and(|at| at >= self.since)
    }

    fn place(&self, state: &BrowserState) -> Place {
        let mut place = Place::Unlisted;
        for download in state
            .downloads
            .items()
            .iter()
            .filter(|download| self.is(download))
        {
            if download.state == DownloadState::Downloading && download.path.is_empty() {
                return Place::Asking;
            }
            place = Place::Decided(Box::new(download.clone()));
        }
        place
    }
}

impl AppCoordinator {
    fn little_tab_to_close(&self, engine_tab: EngineTabId) -> Option<TabId> {
        let tab = self.state_tab(engine_tab)?;
        let state = self.store().snapshot();
        let window = state.tab(tab.as_str())?.window_id.clone();
        let kind = state.window(window.as_str())?.kind;
        let tabs = state
            .tabs
            .values()
            .filter(|other| other.window_id == window)
            .count();
        let others = state
            .windows
            .values()
            .filter(|other| other.kind != WindowKind::LittleArdia)
            .count();
        let info = self.engine()?.tab_info(engine_tab).ok()?;
        closes_little_on_download(kind, tabs, others, &info).then_some(tab)
    }

    pub(crate) fn little_page_became_download(&self, engine_tab: EngineTabId, url: String) {
        let Some(tab) = self.little_tab_to_close(engine_tab) else {
            return;
        };
        let state = self.store().snapshot();
        let Some(page) = state.tab(tab.as_str()) else {
            return;
        };
        let download = LittleDownload {
            urls: [url, page.url.clone()],
            since: could_have_started(page.created_at as f64, now_ms() as f64),
            private: page.profile_id.is_incognito(),
            overdue: false,
        };
        self.bridge
            .lock()
            .little_downloads
            .insert(engine_tab, Counted::new(download));
        self.later_under(
            "ardia-little-download",
            crate::counted::token(),
            UNLISTED_WAIT,
            move |me| me.look_again_for_little_download(engine_tab),
        );
        self.settle_little_download(engine_tab);
    }

    pub(crate) fn settle_little_downloads(&self) {
        let waiting: Vec<EngineTabId> = self
            .bridge
            .lock()
            .little_downloads
            .keys()
            .copied()
            .collect();
        for engine_tab in waiting {
            self.settle_little_download(engine_tab);
        }
    }

    fn look_again_for_little_download(&self, engine_tab: EngineTabId) {
        if !self
            .bridge
            .lock()
            .little_downloads
            .contains_key(&engine_tab)
        {
            return;
        }
        self.relist_engine_downloads();
        self.watch_engine_downloads();
        self.later_under(
            "ardia-little-download",
            crate::counted::token(),
            LAST_LOOK,
            move |me| me.little_download_is_overdue(engine_tab),
        );
    }

    fn little_download_is_overdue(&self, engine_tab: EngineTabId) {
        if let Some(waiting) = self.bridge.lock().little_downloads.get_mut(&engine_tab) {
            waiting.get_mut().overdue = true;
        }
        self.settle_little_download(engine_tab);
    }

    fn settle_little_download(&self, engine_tab: EngineTabId) {
        let state = self.store().snapshot();
        let (place, closes_unlisted) = {
            let bridge = self.bridge.lock();
            let Some(waiting) = bridge.little_downloads.get(&engine_tab) else {
                return;
            };
            let waiting = waiting.get();
            (waiting.place(&state), waiting.overdue && !waiting.private)
        };
        if place == Place::Asking || (place == Place::Unlisted && !closes_unlisted) {
            return;
        }
        let Some(waiting) = self.bridge.lock().little_downloads.remove(&engine_tab) else {
            return;
        };
        waiting.run(|_| {
            if let Some(tab) = self.little_tab_to_close(engine_tab) {
                ardia_telemetry::counts::count("little_ardia_download_closed_window");
                self.dispatch_quietly(Action::CloseTabs {
                    tabs: vec![tab],
                    last_closes_window: true,
                });
            }
            if let Place::Decided(download) = place {
                self.open_downloads_panel_for(None, &download);
            }
        });
    }

    pub(crate) fn little_page_waits_for(&self, download: &Download) -> bool {
        self.bridge
            .lock()
            .little_downloads
            .values()
            .any(|waiting| waiting.get().is(download))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{DownloadEvent, DownloadItem, EngineEvent, MockBrowserEngine};
    use ardia_state::WindowId;
    use ardia_state::windows::Popover;

    use super::*;

    fn now() -> f64 {
        now_ms() as f64
    }

    const LINK: &str = "https://dl.example/file.pdf";

    struct Scene {
        app: Arc<AppCoordinator>,
        engine: Arc<MockBrowserEngine>,
        main: WindowId,
        little: WindowId,
        page: EngineTabId,
    }

    fn scene() -> Scene {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("little-downloads"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let main = app.focused_window().expect("a window");
        let little = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some(LINK.into()),
                frame: None,
            })
            .ok()
            .and_then(|outcome| outcome.window)
            .expect("Little Ardia");
        app.pump();
        let state = app.store().snapshot();
        let tab = state
            .tabs
            .values()
            .find(|tab| tab.window_id == little)
            .expect("its tab")
            .id
            .clone();
        let page = app.engine_tab(&tab).expect("its page");
        engine.set_committed_page(page, "about:blank").unwrap();
        app.pump();
        Scene {
            app,
            engine,
            main,
            little,
            page,
        }
    }

    impl Scene {
        fn became_download(&self) {
            self.engine.emit(EngineEvent::NavigationBecameDownload {
                tab: self.page,
                url: LINK.into(),
            });
            self.app.pump();
        }

        fn download(&self, id: &str, path: &str, state: &str, start_time: f64) {
            self.engine
                .emit(EngineEvent::Download(DownloadEvent::Changed {
                    profile: None,
                    item: Box::new(DownloadItem {
                        id: id.into(),
                        url: LINK.into(),
                        path: path.into(),
                        state: state.into(),
                        start_time,
                        ..DownloadItem::default()
                    }),
                }));
            self.app.pump();
        }

        fn remove(&self, id: &str) {
            self.engine
                .emit(EngineEvent::Download(DownloadEvent::Removed {
                    profile: None,
                    id: id.into(),
                    off_the_record: false,
                }));
            self.app.pump();
        }

        fn little_is_open(&self) -> bool {
            self.app
                .store()
                .snapshot()
                .window(self.little.as_str())
                .is_some()
        }

        fn popover(&self) -> Option<Popover> {
            self.app
                .store()
                .snapshot()
                .window(self.main.as_str())
                .and_then(|window| window.chrome.popover.clone())
        }
    }

    #[test]
    fn little_ardia_stays_until_the_person_said_where_to_save() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for (path, state) in [
            ("/tmp/file.pdf", "downloading"),
            ("", "cancelled"),
            ("", "failed"),
        ] {
            let s = scene();
            s.became_download();
            assert!(s.little_is_open(), "the question may not have been asked");
            s.download("d1", "", "downloading", now());
            assert!(s.little_is_open(), "its page must be there to ask");
            assert_eq!(s.popover(), None, "nothing covers the question");
            s.app.little_download_is_overdue(s.page);
            assert!(s.little_is_open(), "a question has no time limit");
            s.download("d1", path, state, now());
            assert!(!s.little_is_open(), "{state} with path {path:?}");
        }
    }

    #[test]
    fn little_ardia_closes_at_once_when_nothing_is_asked() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.download("d1", "/tmp/file.pdf", "downloading", now());
        s.became_download();
        assert!(!s.little_is_open());
        assert_eq!(s.popover(), Some(Popover::Downloads));
    }

    #[test]
    fn an_older_download_of_the_same_link_answers_nothing() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.download("old", "/tmp/file.pdf", "finished", now() - 60_000.0);
        s.became_download();
        assert!(s.little_is_open());
        s.download("d1", "", "downloading", now());
        assert!(s.little_is_open());
        s.download("d1", "/tmp/file (1).pdf", "downloading", now());
        assert!(!s.little_is_open());
    }

    #[test]
    fn little_ardia_closes_after_a_while_when_no_download_is_listed() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.became_download();
        assert!(s.little_is_open());
        s.app.little_download_is_overdue(s.page);
        assert!(!s.little_is_open());
        assert!(s.app.bridge.lock().little_downloads.is_empty());
    }

    #[test]
    fn little_ardia_closes_when_its_question_is_removed_from_the_list() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for removed_before_the_wait_ends in [false, true] {
            let s = scene();
            s.became_download();
            s.download("d1", "", "downloading", now());
            if !removed_before_the_wait_ends {
                s.app.little_download_is_overdue(s.page);
                assert!(s.little_is_open(), "the question is still open");
            }
            s.remove("d1");
            if removed_before_the_wait_ends {
                s.app.little_download_is_overdue(s.page);
            }
            assert!(!s.little_is_open());
            assert!(s.app.bridge.lock().little_downloads.is_empty());
        }
    }

    #[test]
    fn a_page_that_loads_afterwards_keeps_little_ardia_open() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.became_download();
        s.download("d1", "", "downloading", now());
        s.engine
            .set_committed_page(s.page, "https://dl.example/thanks")
            .unwrap();
        s.app.pump();
        s.app.little_download_is_overdue(s.page);
        s.download("d1", "/tmp/file.pdf", "downloading", now());
        assert!(s.little_is_open());
        assert!(s.app.bridge.lock().little_downloads.is_empty());
    }

    #[test]
    fn a_download_listed_only_after_the_wait_still_asks() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.became_download();
        s.app.look_again_for_little_download(s.page);
        assert!(s.little_is_open(), "the engine is asked once more first");
        s.download("d1", "", "downloading", now());
        s.app.little_download_is_overdue(s.page);
        assert!(s.little_is_open());
        s.download("d1", "/tmp/file.pdf", "downloading", now());
        assert!(!s.little_is_open());
    }

    #[test]
    fn a_download_counts_from_when_its_link_was_opened() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        let state = s.app.store().snapshot();
        let opened = state
            .tabs
            .values()
            .find(|tab| tab.window_id == s.little)
            .expect("its tab")
            .created_at as f64;
        s.became_download();
        let since = s
            .app
            .bridge
            .lock()
            .little_downloads
            .get(&s.page)
            .expect("a waiting download")
            .get()
            .since;
        assert_eq!(since, opened);
        assert_eq!(could_have_started(1_000.0, 20_000.0), 1_000.0);
        assert_eq!(
            could_have_started(1_000.0, LATEST_NEWS_MS * 9.0),
            LATEST_NEWS_MS * 8.0
        );
    }

    #[test]
    fn no_time_limit_closes_a_private_page() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.became_download();
        s.app
            .bridge
            .lock()
            .little_downloads
            .get_mut(&s.page)
            .expect("a waiting download")
            .get_mut()
            .private = true;
        s.app.little_download_is_overdue(s.page);
        assert!(s.little_is_open());
    }
}
