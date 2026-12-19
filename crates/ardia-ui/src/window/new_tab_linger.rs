use std::time::{Duration, Instant};

use ardia_state::model::PageEngine;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, TabId, WindowId};

pub const LINGER: Duration = crate::primitives::tokens::duration::LONG;
pub const LATE_WINDOW: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    Lingers,
    ForWebKit,
    Plain,
}

impl Leave {
    pub fn field(self) -> Option<&'static str> {
        match self {
            Leave::Lingers => Some("new_tab_lingers"),
            Leave::ForWebKit => Some("new_tab_leaves_for_webkit"),
            Leave::Plain => None,
        }
    }
}

fn web_page(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("file:")
}

pub fn leaving_new_tab(
    state: &BrowserState,
    window: &WindowId,
    from: &TabId,
    to: &TabId,
    page_ready: bool,
) -> Leave {
    if from == to || !page_ready || state.fullscreen_tab(window.as_str()).is_some() {
        return Leave::Plain;
    }
    let (Some(was), Some(next)) = (state.tab(from.as_str()), state.tab(to.as_str())) else {
        return Leave::Plain;
    };
    if !was.shows_new_tab()
        || was.window_id != *window
        || next.window_id != *window
        || !web_page(&next.url)
    {
        return Leave::Plain;
    }
    let small = state
        .window(window.as_str())
        .is_none_or(|w| w.kind == WindowKind::LittleArdia);
    if small || state.split_of(from.as_str()).is_some() || state.split_of(to.as_str()).is_some() {
        return Leave::Plain;
    }
    if ardia_state::engines::tab_engine(state, to.as_str()) != PageEngine::Chromium {
        return Leave::ForWebKit;
    }
    Leave::Lingers
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lingering {
    pub from: TabId,
    pub to: TabId,
    pub due: Instant,
}

#[derive(Default)]
pub struct NewTabLinger {
    shown_before: Option<TabId>,
    lingering: Option<Lingering>,
    task: Option<gpui::Task<()>>,
}

impl NewTabLinger {
    pub fn shown(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        active: Option<&TabId>,
        page_ready: impl FnOnce(&TabId) -> bool,
        now: Instant,
    ) -> Option<Lingering> {
        if self.shown_before.as_ref() == active {
            return None;
        }
        let from = std::mem::replace(&mut self.shown_before, active.cloned());
        self.lingering = None;
        let (Some(from), Some(to)) = (from, active) else {
            return None;
        };
        let leave = leaving_new_tab(state, window, &from, to, page_ready(to));
        if let Some(field) = leave.field() {
            ardia_telemetry::counts::count(field);
        }
        if leave != Leave::Lingers {
            return None;
        }
        let lingering = Lingering {
            from,
            to: to.clone(),
            due: now + LINGER,
        };
        self.lingering = Some(lingering.clone());
        Some(lingering)
    }

    pub fn over(&self, active: Option<&TabId>) -> Option<&TabId> {
        self.lingering
            .as_ref()
            .filter(|l| Some(&l.to) == active)
            .map(|l| &l.from)
    }

    pub fn expire(&mut self, lingering: &Lingering, now: Instant) -> bool {
        if self.lingering.as_ref() != Some(lingering) {
            return false;
        }
        self.lingering = None;
        if now.saturating_duration_since(lingering.due) > LATE_WINDOW {
            ardia_telemetry::counts::count("new_tab_lingers_late");
        }
        true
    }

    pub fn follow<V: 'static>(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        active: Option<&TabId>,
        host: &std::sync::Arc<dyn crate::UiHost>,
        field: fn(&mut V) -> &mut Self,
        cx: &mut gpui::Context<V>,
    ) {
        let started = self.shown(
            state,
            window,
            active,
            |tab| {
                host.tab_native_views(tab.clone())
                    .is_some_and(|views| views.page_view.is_some())
            },
            crate::sidebar::motion_clock::now(),
        );
        if self.over(active).is_none() {
            self.task = None;
        }
        if let Some(lingering) = started {
            let consent = ardia_telemetry::consent_now();
            self.task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LINGER).await;
                let _ = this.update(cx, |view, cx| {
                    let ended = ardia_telemetry::counts::counting_under(consent, || {
                        field(view).expire(&lingering, crate::sidebar::motion_clock::now())
                    });
                    if ended {
                        cx.notify();
                    }
                });
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::NewTab;
    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};

    struct Scene {
        state: BrowserState,
        window: WindowId,
        empty: TabId,
        page: TabId,
    }

    fn scene() -> Scene {
        scene_with_new_tab(None)
    }

    fn scene_with_new_tab(url: Option<String>) -> Scene {
        let ids = IdGen::with_launch("linger");
        let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1);
        let opened = |state: &mut BrowserState, action: Action| {
            state.apply(action, 2, &ids).expect("applied")
        };
        let window = opened(
            &mut state,
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example/".into()),
                frame: None,
            },
        )
        .window
        .expect("window");
        let page = state.window(window.as_str()).expect("w").tab_ids[0].clone();
        let empty = opened(
            &mut state,
            Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url,
                    ..NewTab::default()
                },
            },
        )
        .tab
        .expect("tab");
        Scene {
            state,
            window,
            empty,
            page,
        }
    }

    #[test]
    fn every_new_tab_card_stays_until_the_incoming_web_page_can_cover_it() {
        for url in [None, Some("ardia://newtab"), Some("chrome://newtab/")] {
            let s = scene_with_new_tab(url.map(str::to_owned));
            assert_eq!(
                leaving_new_tab(&s.state, &s.window, &s.empty, &s.page, true),
                Leave::Lingers,
                "{url:?}"
            );
        }
    }

    #[test]
    fn nothing_lingers_without_a_page_view_back_to_a_new_tab_or_onto_itself() {
        let s = scene();
        assert_eq!(
            leaving_new_tab(&s.state, &s.window, &s.empty, &s.page, false),
            Leave::Plain
        );
        assert_eq!(
            leaving_new_tab(&s.state, &s.window, &s.page, &s.empty, true),
            Leave::Plain
        );
        assert_eq!(
            leaving_new_tab(&s.state, &s.window, &s.empty, &s.empty, true),
            Leave::Plain
        );
    }

    #[test]
    fn the_shown_tab_change_starts_and_ends_one_linger() {
        let s = scene();
        let mut linger = NewTabLinger::default();
        let now = Instant::now();
        assert_eq!(
            linger.shown(&s.state, &s.window, Some(&s.empty), |_| true, now),
            None
        );
        let started = linger
            .shown(&s.state, &s.window, Some(&s.page), |_| true, now)
            .expect("lingers");
        assert_eq!(started.from, s.empty);
        assert_eq!(started.due, now + LINGER);
        assert_eq!(linger.over(Some(&s.page)), Some(&s.empty));
        assert_eq!(linger.over(Some(&s.empty)), None);
        assert_eq!(
            linger.shown(&s.state, &s.window, Some(&s.page), |_| true, now),
            None
        );
        assert_eq!(
            linger.over(Some(&s.page)),
            Some(&s.empty),
            "a repeat render keeps it"
        );
        assert!(linger.expire(&started, started.due));
        assert_eq!(linger.over(Some(&s.page)), None);
        assert!(!linger.expire(&started, started.due), "it ends once");
    }

    #[test]
    fn switching_on_ends_the_linger_at_once() {
        let s = scene();
        let mut linger = NewTabLinger::default();
        let now = Instant::now();
        linger.shown(&s.state, &s.window, Some(&s.empty), |_| true, now);
        let started = linger
            .shown(&s.state, &s.window, Some(&s.page), |_| true, now)
            .expect("lingers");
        assert_eq!(
            linger.shown(&s.state, &s.window, Some(&s.empty), |_| true, now),
            None
        );
        assert_eq!(linger.over(Some(&s.page)), None);
        assert!(!linger.expire(&started, now + LINGER));
    }

    #[test]
    fn only_web_addresses_count_as_pages() {
        assert!(web_page("https://a.example/"));
        assert!(web_page("HTTP://a.example/"));
        assert!(web_page("file:///tmp/a.html"));
        assert!(!web_page("ardia://history"));
        assert!(!web_page(""));
    }
}
