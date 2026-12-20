use std::collections::HashMap;
use std::sync::atomic::Ordering;

use ardia_engine::{EngineEvent, TabCommand};
use ardia_state::{TabId, WindowId};
use ardia_ui::host_data::HostTopics;
use ardia_ui::window::page_overlays::{
    NavigationStep, PageGone, PageOverlay, hover_status, status_at_top,
};

use crate::coordinator::AppCoordinator;

#[derive(Debug, Default)]
pub struct PageOverlayBook {
    pages: HashMap<TabId, PageOverlay>,
}

fn clear_crash(page: &mut PageOverlay) {
    page.gone = None;
}

impl PageOverlayBook {
    pub fn overlay(&self, tab: &TabId) -> PageOverlay {
        self.pages.get(tab).cloned().unwrap_or_default()
    }

    fn edit(&mut self, tab: &TabId, change: impl FnOnce(&mut PageOverlay)) -> bool {
        let before = self.overlay(tab);
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return false;
        }
        if after == PageOverlay::default() {
            self.pages.remove(tab);
        } else {
            self.pages.insert(tab.clone(), after);
        }
        true
    }

    pub fn apply(
        &mut self,
        tab: &TabId,
        event: &EngineEvent,
        quitting: bool,
        from_bottom: Option<f64>,
    ) -> bool {
        match event {
            EngineEvent::StatusText { text, .. } => self.edit(tab, |page| {
                page.status = (!text.is_empty()).then(|| hover_status(text));
                page.status_at_top = page.status.is_some() && status_at_top(from_bottom);
            }),
            EngineEvent::RendererGone { status, .. } if !quitting => self.edit(tab, |page| {
                page.gone = Some(if status == "launchFailed" {
                    PageGone::LaunchFailed { can_restart: false }
                } else {
                    PageGone::Crashed
                });
                page.unresponsive = false;
                page.status = None;
            }),
            EngineEvent::Unresponsive { .. } => self.edit(tab, |page| page.unresponsive = true),
            EngineEvent::Responsive { .. } => self.edit(tab, |page| page.unresponsive = false),
            EngineEvent::UrlChanged { .. } => self.edit(tab, |page| {
                page.status = None;
            }),
            EngineEvent::DocumentCommitted { .. } => self.edit(tab, clear_crash),
            EngineEvent::TabWillClose { .. } => self.pages.remove(tab).is_some(),
            _ => false,
        }
    }

    pub fn clear(&mut self, tab: &TabId, change: impl FnOnce(&mut PageOverlay)) -> bool {
        self.edit(tab, change)
    }
}

pub fn distance_from_bottom(
    point: (f64, f64),
    bounds: (f64, f64, f64, f64),
    flipped: bool,
) -> Option<f64> {
    let (x, y) = point;
    let (left, top, width, height) = bounds;
    if x < left || x > left + width || y < top || y > top + height {
        return None;
    }
    Some(if flipped { top + height - y } else { y - top })
}

pub fn opened_behind(disposition: &str) -> bool {
    matches!(disposition, "background_tab" | "background")
}

impl AppCoordinator {
    pub(crate) fn note_page_overlay(&self, event: &EngineEvent) {
        let Some(tab) = event.tab().and_then(|tab| self.state_tab(tab)) else {
            return;
        };
        let quitting = self.shutting_down.load(Ordering::Relaxed);
        let from_bottom = match event {
            EngineEvent::StatusText { text, .. } if !text.is_empty() => {
                crate::popup_host::with_bridge(|host| host.pointer_from_bottom(self, &tab))
            }
            _ => None,
        };
        let changed = self
            .bridge
            .lock()
            .page_overlays
            .apply(&tab, event, quitting, from_bottom);
        if changed {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn note_background_tab(&self, window: &WindowId, tab: &TabId, source: TabId) {
        let opened_as_pane = self
            .store
            .snapshot()
            .split_of(tab.as_str())
            .is_some_and(|split| split.contains(source.as_str()));
        if opened_as_pane {
            return;
        }
        let toast = ardia_ui::popovers::toast::new_tab_toast(tab, ardia_state::store::now_ms());
        if self
            .dispatch_quietly(ardia_state::Action::PushToast {
                window: window.clone(),
                toast,
            })
            .is_some()
        {
            ardia_telemetry::counts::count("new_tab_notices_shown");
        }
    }

    pub(crate) fn page_overlay_of(&self, tab: &TabId) -> PageOverlay {
        let (mut overlay, handoff) = {
            let bridge = self.bridge.lock();
            let mut overlay = bridge.page_overlays.overlay(tab);
            if let Some(PageGone::LaunchFailed { can_restart }) = overlay.gone.as_mut() {
                *can_restart = bridge.relaunch.is_some();
            }
            (overlay, bridge.handoffs.card(tab))
        };
        overlay.handoff = handoff.map(|mut card| {
            if let Some(shown) = self.store().snapshot().tab(tab.as_str()) {
                card.site = crate::handoff::site_of(&shown.url);
            }
            card
        });
        overlay.agent = self.agent_marks(tab);
        overlay.cursor = overlay.agent.then(|| self.agent_cursor(tab)).flatten();
        overlay
    }

    pub(crate) fn agent_marks(&self, tab: &TabId) -> bool {
        ardia_ui::UiHost::agent_holds_in(self, &self.store().snapshot(), tab)
    }

    pub(crate) fn navigation_steps_of(&self, tab: &TabId) -> Vec<NavigationStep> {
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return Vec::new();
        };
        match engine.navigation_entries(engine_tab) {
            Ok(entries) => navigation_steps(entries),
            Err(problem) => {
                log::debug!("{tab} has no navigation list: {problem}");
                Vec::new()
            }
        }
    }

    pub(crate) fn go_to_offset_in(&self, tab: &TabId, offset: i32) {
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return;
        };
        if let Err(problem) = engine.go_to_offset(engine_tab, offset) {
            log::warn!("{tab} couldn't go {offset} in its history: {problem}");
        }
    }

    pub(crate) fn resolve_unresponsive_in(&self, tab: &TabId, exit: bool) {
        if self
            .bridge
            .lock()
            .page_overlays
            .clear(tab, |page| page.unresponsive = false)
        {
            self.signal.emit(HostTopics::PAGE);
        }
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return;
        };
        if let Err(problem) = engine.tab_command(
            engine_tab,
            TabCommand::ResolveUnresponsive { terminate: exit },
        ) {
            log::warn!("{tab} couldn't resolve its hang: {problem}");
        }
    }
}

pub(crate) fn navigation_steps(entries: Vec<ardia_engine::NavigationEntry>) -> Vec<NavigationStep> {
    entries
        .into_iter()
        .map(|entry| NavigationStep {
            url: entry.url,
            title: entry.title,
            current: entry.current,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_history_entry_is_a_step_not_only_the_last_committed_one() {
        let entry = |url: &str, current: bool, committed: bool| ardia_engine::NavigationEntry {
            url: url.into(),
            title: String::new(),
            committed,
            current,
        };
        let steps = super::navigation_steps(vec![
            entry("https://a.com/", false, false),
            entry("https://b.com/", false, false),
            entry("https://c.com/", true, true),
            entry("https://d.com/", false, false),
        ]);
        assert_eq!(steps.len(), 4);
        assert_eq!(steps.iter().position(|s| s.current), Some(2));
        let back = ardia_ui::window::page_overlays::history_items(
            &steps,
            ardia_ui::window::page_overlays::HistoryDirection::Back,
            15,
        );
        assert_eq!(
            back.iter().map(|i| i.offset).collect::<Vec<_>>(),
            vec![-1, -2]
        );
    }

    use super::*;
    use ardia_engine::EngineTabId;

    fn engine_tab() -> EngineTabId {
        EngineTabId::from_raw(7).expect("a valid tab id")
    }

    #[test]
    fn status_text_follows_the_hovered_link_and_hides_secrets() {
        let mut book = PageOverlayBook::default();
        let tab = TabId::new("t");
        let hover = EngineEvent::StatusText {
            tab: engine_tab(),
            text: "otpauth://totp/x?secret=A".into(),
        };
        assert!(book.apply(&tab, &hover, false, Some(10.0)));
        assert_eq!(book.overlay(&tab).status.as_deref(), Some("otpauth:"));
        assert!(book.overlay(&tab).status_at_top);
        assert_eq!(
            distance_from_bottom((5.0, 590.0), (0.0, 0.0, 800.0, 600.0), true),
            Some(10.0)
        );
        assert_eq!(
            distance_from_bottom((5.0, 10.0), (0.0, 0.0, 800.0, 600.0), false),
            Some(10.0)
        );
        assert_eq!(
            distance_from_bottom((900.0, 10.0), (0.0, 0.0, 800.0, 600.0), false),
            None
        );
        let left = EngineEvent::StatusText {
            tab: engine_tab(),
            text: String::new(),
        };
        assert!(book.apply(&tab, &left, false, None));
        assert_eq!(book.overlay(&tab), PageOverlay::default());
        assert!(!book.apply(&tab, &left, false, None));
    }

    #[test]
    fn failed_crash_reload_preserves_recovery_until_commit() {
        use ardia_ui::{HostCommand, UiHost};

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock, window) = notice_app();
        let tab = open_behind(&app, &window, "https://crashed.example/");
        let live = app.engine_tab(&tab).unwrap();
        mock.simulate_renderer_crash(live).unwrap();
        app.pump();
        mock.remove_tab_losing_its_events(live);
        app.send(HostCommand::RecoverCrashedPage(tab.clone()));
        assert_eq!(app.page_overlay_of(&tab).gone, Some(PageGone::Crashed));
    }

    #[test]
    fn provisional_navigation_does_not_clear_the_crash_card() {
        let mut book = PageOverlayBook::default();
        let tab = TabId::new("crashed");
        let live = engine_tab();
        for status in crate::telemetry_events::engine::GONE_REASONS {
            book.apply(
                &tab,
                &EngineEvent::RendererGone {
                    tab: live,
                    status: status.into(),
                    code: -1,
                },
                false,
                None,
            );
            let card = book.overlay(&tab).gone;
            for event in [
                EngineEvent::LoadingChanged {
                    tab: live,
                    loading: true,
                },
                EngineEvent::UrlChanged {
                    tab: live,
                    url: "https://next.test/".into(),
                },
                EngineEvent::LoadFailed {
                    tab: live,
                    url: String::new(),
                    code: -3,
                    description: "aborted".into(),
                },
                EngineEvent::LoadingChanged {
                    tab: live,
                    loading: false,
                },
            ] {
                book.apply(&tab, &event, false, None);
                assert_eq!(book.overlay(&tab).gone, card);
            }
            assert!(book.apply(
                &tab,
                &EngineEvent::DocumentCommitted { tab: live },
                false,
                None
            ));
            assert_eq!(book.overlay(&tab).gone, None);
        }
    }

    #[test]
    fn a_crash_shows_the_sad_tab_until_the_page_loads_again() {
        let mut book = PageOverlayBook::default();
        let tab = TabId::new("t");
        let gone = EngineEvent::RendererGone {
            tab: engine_tab(),
            status: "crashed".into(),
            code: 1,
        };
        assert!(!book.apply(&tab, &gone, true, None));
        assert!(book.apply(&tab, &gone, false, None));
        assert_eq!(book.overlay(&tab).gone, Some(PageGone::Crashed));
        let reload = EngineEvent::DocumentCommitted { tab: engine_tab() };
        assert!(book.apply(&tab, &reload, false, None));
        assert_eq!(book.overlay(&tab).gone, None);
        let failed = EngineEvent::RendererGone {
            tab: engine_tab(),
            status: "launchFailed".into(),
            code: 1003,
        };
        let launch_failed = Some(PageGone::LaunchFailed { can_restart: false });
        assert!(book.apply(&tab, &failed, false, None));
        assert_eq!(book.overlay(&tab).gone, launch_failed);
        assert!(book.apply(&tab, &gone, false, None));
        assert_eq!(book.overlay(&tab).gone, Some(PageGone::Crashed));
        assert!(book.apply(&tab, &failed, false, None));
        assert!(book.apply(&tab, &reload, false, None));
        assert_eq!(book.overlay(&tab).gone, None);
        for reason in crate::telemetry_events::engine::GONE_REASONS {
            let expected = match reason {
                "launchFailed" => launch_failed,
                "abnormal" | "killed" | "crashed" | "oom" | "integrity" | "unknown" => {
                    Some(PageGone::Crashed)
                }
                other => panic!("choose which sad-tab card a page gone for {other} shows"),
            };
            let event = EngineEvent::RendererGone {
                tab: engine_tab(),
                status: reason.into(),
                code: 0,
            };
            book.apply(&tab, &event, false, None);
            assert_eq!(book.overlay(&tab).gone, expected, "{reason}");
        }
    }

    #[test]
    fn launch_failed_tracks_the_app_target_even_without_gpu_monitoring() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, _, _) = notice_app();
        let tab = TabId::new("failed");
        let failed = EngineEvent::RendererGone {
            tab: engine_tab(),
            status: "launchFailed".into(),
            code: 1003,
        };
        app.bridge
            .lock()
            .page_overlays
            .apply(&tab, &failed, false, None);
        let overlay = |can_restart| Some(PageGone::LaunchFailed { can_restart });
        assert_eq!(app.page_overlay_of(&tab).gone, overlay(false));
        assert!(
            app.run_command(ardia_ui::window::page_overlays::RESTART_ARDIA, None)
                .is_err()
        );
        let folder = tempfile::tempdir().unwrap();
        let program = if ardia_platform::OsKind::current().is_mac() {
            let bundle = folder.path().join("Ardia.app");
            std::fs::create_dir(&bundle).unwrap();
            bundle
        } else {
            std::env::current_exe().unwrap()
        };
        let target = crate::relaunch::RelaunchTarget::new(
            program,
            folder.path(),
            true,
            true,
            &Default::default(),
        );
        app.bridge.lock().relaunch = target;
        assert_eq!(app.page_overlay_of(&tab).gone, overlay(true));
    }

    #[test]
    fn hangs_raise_and_clear_the_unresponsive_dialog() {
        let mut book = PageOverlayBook::default();
        let tab = TabId::new("t");
        assert!(book.apply(
            &tab,
            &EngineEvent::Unresponsive { tab: engine_tab() },
            false,
            None
        ));
        assert!(book.overlay(&tab).unresponsive);
        assert!(book.apply(
            &tab,
            &EngineEvent::Responsive { tab: engine_tab() },
            false,
            None
        ));
        assert!(!book.overlay(&tab).unresponsive);
    }

    #[test]
    fn only_background_dispositions_count_as_opened_behind() {
        assert!(opened_behind("background_tab"));
        assert!(opened_behind("background"));
        assert!(!opened_behind("foreground_tab"));
    }

    fn notice_app() -> (
        std::sync::Arc<crate::AppCoordinator>,
        std::sync::Arc<ardia_engine::MockBrowserEngine>,
        WindowId,
    ) {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("notice"),
        ));
        let mock = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> = mock.clone();
        let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let window = app.focused_window().expect("a window");
        (app, mock, window)
    }

    fn open_behind(app: &crate::AppCoordinator, window: &WindowId, url: &str) -> TabId {
        let tab = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some(url.into()),
                    background: true,
                    ..ardia_state::NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("a tab id");
        app.pump();
        tab
    }

    #[test]
    fn a_tab_the_app_opens_behind_never_shows_the_new_tab_notice() {
        let (app, mock, window) = notice_app();
        let active = app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|t| t.id.clone())
            .expect("an active tab");
        let restored = open_behind(&app, &window, "https://restored.example/");
        let engine_window = app.engine_window(&window).expect("an engine window");
        mock.emit(EngineEvent::TabInserted {
            window: engine_window,
            tab: app
                .engine_tab(&restored)
                .expect("the restored tab has a page"),
            opener: app.engine_tab(&active),
            disposition: "background_tab".into(),
        });
        app.pump();
        assert!(
            new_tab_toast_of(&app, &window).is_none(),
            "Chromium names an opener for tabs the app restores behind the active one, but no page opened them"
        );
        let link = mock
            .simulate_link_tab(
                engine_window,
                app.engine_tab(&active).expect("the active tab has a page"),
                "background_tab",
            )
            .expect("a link tab");
        mock.set_page(link, "https://linked.example/", false)
            .expect("the link tab loads");
        mock.emit(EngineEvent::UrlChanged {
            tab: link,
            url: "https://linked.example/".into(),
        });
        app.pump();
        let toast = new_tab_toast_of(&app, &window).expect("a page opened a tab behind");
        assert_eq!(
            ardia_ui::popovers::toast::opened_tab(&toast),
            app.state_tab(link).as_ref().map(TabId::as_str)
        );
        assert_eq!(toast.message, ardia_ui::popovers::toast::NEW_TAB_TITLE);
        assert_eq!(
            toast.icon.as_deref(),
            Some(ardia_ui::popovers::toast::NEW_TAB_ICON)
        );
    }

    fn new_tab_toast_of(
        app: &crate::AppCoordinator,
        window: &WindowId,
    ) -> Option<ardia_state::windows::Toast> {
        app.store()
            .snapshot()
            .window(window.as_str())?
            .chrome
            .toasts
            .iter()
            .find(|toast| ardia_ui::popovers::toast::opened_tab(toast).is_some())
            .cloned()
    }
}
