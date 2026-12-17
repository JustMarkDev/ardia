use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::actions::PageUpdate;
use ardia_state::model::PageEngine;
use ardia_state::{Action, BrowserState, TabId};
use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use parking_lot::Mutex;
use serde_json::Value;

use super::page;
use super::telemetry::{self, EngineSwap};
use crate::coordinator::AppCoordinator;

pub const SWAP_DEADLINE: Duration = Duration::from_millis(3000);
pub const POLL: Duration = Duration::from_millis(50);
pub const HIDDEN_POLL: Duration = Duration::from_millis(250);

pub const SCROLL_POSITION: &str = r#"post("result", JSON.stringify({ x: scrollX, y: scrollY }))"#;

pub fn first_paint_script(scroll: Option<(i64, i64)>, on_screen: bool) -> String {
    let target = scroll.map_or_else(
        || "null".to_owned(),
        |(x, y)| format!("{{\"x\":{x},\"y\":{y}}}"),
    );
    let done = if on_screen {
        r#"requestAnimationFrame(() => requestAnimationFrame(() => post("result", "true")));"#
    } else {
        r#"post("result", "true");"#
    };
    format!(
        r#"(() => {{
  const shown = /^(https?|file):$/.test(location.protocol) && location.href !== "about:blank";
  const painted = shown && (performance.getEntriesByName("first-contentful-paint").length > 0 || document.readyState === "complete");
  if (!painted) return post("result", "false");
  const target = {target};
  if (target && target.y > 0) {{
    const room = Math.max(0, (document.scrollingElement || document.documentElement).scrollHeight - innerHeight);
    if (room + 1 < target.y && document.readyState !== "complete") return post("result", "false");
    if (Math.abs(scrollY - Math.min(target.y, room)) > 1 || Math.abs(scrollX - target.x) > 1) scrollTo(target.x, Math.min(target.y, room));
  }}
  {done}
}})()"#
    )
}

pub fn scroll_from(value: &Value) -> Option<(i64, i64)> {
    let x = value.get("x")?.as_f64()?;
    let y = value.get("y")?.as_f64()?;
    (x.is_finite() && y.is_finite() && (x > 0.0 || y > 0.0))
        .then(|| (x.round() as i64, y.round() as i64))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    pub loading: Option<bool>,
    pub progress: Option<f32>,
}

#[derive(Clone, Debug)]
struct Swap {
    id: u64,
    owner: u64,
    to: PageEngine,
    scroll: Option<(i64, i64)>,
    zoom: bool,
    started: Instant,
    watching: bool,
    visible: bool,
    held: Held,
    consent: Option<ardia_telemetry::Consent>,
}

#[derive(Default)]
struct Swaps {
    next: u64,
    live: HashMap<TabId, Swap>,
}

static SWAPS: Mutex<Option<Swaps>> = Mutex::new(None);

fn with_swaps<T>(run: impl FnOnce(&mut Swaps) -> T) -> T {
    let mut guard = SWAPS.lock();
    run(guard.get_or_insert_with(Swaps::default))
}

pub(crate) fn drain_swaps(owner: u64) {
    with_swaps(|swaps| swaps.live.retain(|_, swap| swap.owner != owner));
}

pub fn swapping(tab: &TabId) -> bool {
    with_swaps(|swaps| swaps.live.contains_key(tab))
}

pub fn hold(tab: &TabId, update: &mut PageUpdate) -> bool {
    with_swaps(|swaps| {
        let Some(swap) = swaps.live.get_mut(tab) else {
            return false;
        };
        if let Some(loading) = update.loading.take() {
            swap.held.loading = Some(loading);
        }
        if let Some(progress) = update.progress.take() {
            swap.held.progress = Some(progress);
        }
        true
    })
}

pub fn shown_in_its_window(state: &BrowserState, tab: &TabId) -> bool {
    let Some(window) = state
        .tab(tab.as_str())
        .and_then(|listed| state.window(listed.window_id.as_str()))
    else {
        return false;
    };
    if let Some(full) = state.fullscreen_tab(window.id.as_str()) {
        return full.id == *tab;
    }
    window.active_tab() == Some(tab) || crate::reconcile::shown_tabs(state, window).contains(tab)
}

fn fullscreen_beside(state: &BrowserState, tab: &TabId) -> bool {
    state
        .tab(tab.as_str())
        .and_then(|listed| state.fullscreen_tab(listed.window_id.as_str()))
        .is_some()
}

fn timer(delay: Duration) -> oneshot::Receiver<()> {
    crate::counted::sleep_under("ardia-engine-swap-timer", delay)
}

impl AppCoordinator {
    fn carry_zoom(&self, tab: &TabId, to: PageEngine, url: &str) -> bool {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        let host = page::host_of(url);
        if host.is_empty() || !listed.zoom.is_finite() || listed.zoom <= 0.0 {
            return false;
        }
        if to == PageEngine::Webkit {
            #[cfg(target_os = "macos")]
            page::set_host_zoom(
                &state.engine_profile(&listed.profile_id),
                &host,
                listed.zoom,
            );
        }
        (listed.zoom - 1.0).abs() > 0.001
    }

    pub fn hold_page_for_swap(
        self: &Arc<Self>,
        tab: &TabId,
        to: PageEngine,
        url: &str,
        keep_scroll: bool,
    ) -> LocalBoxFuture<'static, Option<u64>> {
        if !self.store().snapshot().settings.engine_switch_keeps_page {
            self.carry_zoom(tab, to, url);
            return futures::future::ready(None).boxed_local();
        }
        let read = keep_scroll.then(|| self.evaluate_page(tab, SCROLL_POSITION));
        let consent = ardia_telemetry::counts::consent_in_scope();
        let me = Arc::clone(self);
        let tab = tab.clone();
        let url = url.to_owned();
        async move {
            let scroll = match read {
                Some(read) => read.await.as_ref().and_then(scroll_from),
                None => None,
            };
            me.store().snapshot().tab(tab.as_str())?;
            let zoom = me.carry_zoom(&tab, to, &url);
            let id = with_swaps(|swaps| {
                swaps.next += 1;
                let id = swaps.next;
                let held = swaps
                    .live
                    .get(&tab)
                    .map(|s| s.held.clone())
                    .unwrap_or_default();
                swaps.live.insert(
                    tab.clone(),
                    Swap {
                        id,
                        owner: me.retiring_owner,
                        to,
                        scroll,
                        zoom,
                        started: Instant::now(),
                        watching: false,
                        visible: false,
                        held,
                        consent: consent.clone(),
                    },
                );
                id
            });
            let weak = Arc::downgrade(&me);
            let watched = tab.clone();
            me.spawn_under(consent, async move {
                let _ = timer(SWAP_DEADLINE).await;
                if let Some(me) = weak.upgrade() {
                    me.finish_swap(&watched, id, true);
                }
            });
            Some(id)
        }
        .boxed_local()
    }

    pub fn drop_swap(&self, tab: &TabId, only: Option<u64>) {
        let taken = with_swaps(|swaps| {
            let matches = swaps
                .live
                .get(tab)
                .is_some_and(|s| only.is_none_or(|id| s.id == id));
            if matches {
                swaps.live.remove(tab)
            } else {
                None
            }
        });
        if let Some(swap) = taken {
            self.release_held(tab, swap.held);
            self.release_retiring(tab);
        }
    }

    pub(super) fn release_held(&self, tab: &TabId, held: Held) {
        let keep_opening = {
            let state = self.store().snapshot();
            let Some(listed) = state.tab(tab.as_str()) else {
                return;
            };
            held.loading == Some(false)
                && listed.live.new_tab_home == Some(ardia_state::new_tab_home::NewTabHome::Opening)
        };
        if held.loading.is_none() && held.progress.is_none() {
            return;
        }
        let progress = match (held.loading, held.progress) {
            (Some(false), _) => Some(0.0),
            (_, progress) => progress,
        };
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                loading: held.loading,
                progress,
                new_tab_home: keep_opening
                    .then_some(Some(ardia_state::new_tab_home::NewTabHome::Opening)),
                ..PageUpdate::default()
            },
        });
    }

    pub(crate) fn finish_swap(&self, tab: &TabId, id: u64, timed_out: bool) {
        let taken = with_swaps(|swaps| {
            if swaps.live.get(tab).is_some_and(|s| s.id == id) {
                swaps.live.remove(tab)
            } else {
                None
            }
        });
        let Some(swap) = taken else {
            return;
        };
        self.release_held(tab, swap.held.clone());
        self.release_retiring(tab);
        if self.store().snapshot().tab(tab.as_str()).is_none() {
            return;
        }
        let consent = swap.consent.clone();
        ardia_telemetry::counts::counting_under(consent, || {
            telemetry::note_engine_swap(
                swap.to,
                EngineSwap {
                    ms: swap.started.elapsed().as_secs_f64() * 1000.0,
                    timed_out,
                    hidden: !swap.watching || !swap.visible,
                    scroll: swap.scroll.is_some(),
                    zoom: swap.zoom,
                },
            );
        });
    }

    pub(crate) fn tab_on_screen(&self, tab: &TabId) -> bool {
        let state = self.store().snapshot();
        if fullscreen_beside(&state, tab) {
            return shown_in_its_window(&state, tab);
        }
        let shown = self
            .bridge
            .lock()
            .shown
            .values()
            .any(|shown| shown.contains(tab));
        shown || shown_in_its_window(&state, tab)
    }

    pub fn watch_first_paint(self: &Arc<Self>, tab: &TabId) {
        let visible = self.tab_on_screen(tab);
        let started = with_swaps(|swaps| {
            let swap = swaps.live.get_mut(tab)?;
            if swap.watching {
                return None;
            }
            swap.watching = true;
            swap.visible = visible;
            Some((swap.id, swap.scroll, swap.consent.clone()))
        });
        let Some((id, scroll, consent)) = started else {
            return;
        };
        if !visible && scroll.is_none() {
            self.finish_swap(tab, id, false);
            return;
        }
        let script = first_paint_script(scroll, visible);
        let weak = Arc::downgrade(self);
        let tab = tab.clone();
        self.spawn_under(consent, async move {
            loop {
                let still = with_swaps(|swaps| swaps.live.get(&tab).is_some_and(|s| s.id == id));
                if !still {
                    return;
                }
                let Some(me) = weak.upgrade() else {
                    return;
                };
                let painted = me.evaluate_page(&tab, &script);
                drop(me);
                let painted = painted.await;
                let Some(me) = weak.upgrade() else {
                    return;
                };
                if painted == Some(Value::Bool(true)) {
                    me.finish_swap(&tab, id, false);
                    return;
                }
                drop(me);
                if timer(if visible { POLL } else { HIDDEN_POLL })
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_paint_script_carries_the_scroll_target() {
        let script = first_paint_script(Some((0, 640)), true);
        assert!(script.contains(r#"const target = {"x":0,"y":640};"#));
        assert!(script.contains("requestAnimationFrame(() => requestAnimationFrame"));
        let hidden = first_paint_script(None, false);
        assert!(hidden.contains("const target = null;"));
        assert!(!hidden.contains("requestAnimationFrame"));
        assert_eq!(
            scroll_from(&serde_json::json!({ "x": 0, "y": 120.6 })),
            Some((0, 121))
        );
        assert_eq!(scroll_from(&serde_json::json!({ "x": 0, "y": 0 })), None);
    }

    fn started(launch: &str) -> Arc<AppCoordinator> {
        started_with_engine(launch).0
    }

    fn started_with_engine(
        launch: &str,
    ) -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch(launch),
        ));
        let app = AppCoordinator::new(
            store,
            engine.clone(),
            crate::coordinator::CoordinatorConfig {
                scratch: true,
                ..Default::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        settle(&app);
        (app, engine)
    }

    fn settle(app: &AppCoordinator) {
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
    }

    fn opened(app: &AppCoordinator, url: &str) -> TabId {
        let window = app.store().snapshot().window_order[0].clone();
        let tab = app
            .dispatch_action(Action::NewTab {
                window,
                tab: ardia_state::NewTab {
                    url: Some(url.into()),
                    ..ardia_state::NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("a tab id");
        settle(app);
        tab
    }

    fn start_swap(app: &AppCoordinator, tab: &TabId, id: u64) {
        with_swaps(|swaps| {
            swaps.live.insert(
                tab.clone(),
                Swap {
                    id,
                    owner: app.retiring_owner,
                    to: PageEngine::Webkit,
                    scroll: None,
                    zoom: false,
                    started: Instant::now(),
                    watching: false,
                    visible: false,
                    held: Held::default(),
                    consent: None,
                },
            )
        });
    }

    fn holds_old_page(tab: &TabId) -> bool {
        super::super::retiring::retired_of(tab).is_some()
    }

    fn hold_old_page(app: &AppCoordinator, tab: &TabId, id: u64) -> bool {
        assert!(app.engine_tab(tab).is_some(), "{tab} has a Chromium page");
        start_swap(app, tab, id);
        app.retire_for_swap(tab);
        app.settle_retiring();
        holds_old_page(tab)
    }

    fn swap_keeps_its_old_page(app: &AppCoordinator, tab: &TabId) -> bool {
        let kept = hold_old_page(app, tab, 1);
        app.drop_swap(tab, None);
        kept
    }

    fn with_peek(launch: &str) -> (Arc<AppCoordinator>, TabId, TabId) {
        peek_in(started(launch))
    }

    fn peek_in(app: Arc<AppCoordinator>) -> (Arc<AppCoordinator>, TabId, TabId) {
        let source = opened(&app, "https://source.example/");
        let window = app.store().snapshot().window_order[0].clone();
        app.dispatch_action(Action::OpenPeek {
            window,
            url: "https://t.co/redirect".into(),
            source: Some(source.clone()),
        })
        .expect("a peek");
        settle(&app);
        let peek = app
            .store()
            .snapshot()
            .tabs
            .values()
            .find(|t| t.live.peek)
            .map(|t| t.id.clone())
            .expect("the peek's tab");
        (app, source, peek)
    }

    fn with_split(launch: &str) -> (Arc<AppCoordinator>, TabId, TabId) {
        let app = started(launch);
        let left = opened(&app, "https://left.example/");
        let right = opened(&app, "https://right.example/");
        app.dispatch_action(Action::SplitTabs {
            tabs: vec![left.clone(), right.clone()],
            orientation: ardia_state::model::Orientation::Horizontal,
        })
        .expect("a split");
        app.dispatch_action(Action::ActivateTab { tab: left.clone() })
            .expect("left is active");
        settle(&app);
        (app, left, right)
    }

    fn go_fullscreen(app: &AppCoordinator, tab: &TabId) {
        app.dispatch_action(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                fullscreen: Some(true),
                ..PageUpdate::default()
            },
        })
        .expect("fullscreen");
        settle(app);
    }

    fn window_of(app: &AppCoordinator) -> ardia_state::WindowId {
        app.store().snapshot().window_order[0].clone()
    }

    #[test]
    fn a_peek_keeps_its_old_chromium_page_until_webkit_paints() {
        let (app, _, peek) = with_peek("swap-peek");
        assert!(shown_in_its_window(&app.store().snapshot(), &peek));
        assert!(swap_keeps_its_old_page(&app, &peek));
    }

    #[test]
    fn a_split_pane_behind_the_active_tab_keeps_its_old_chromium_page() {
        let (app, _, right) = with_split("swap-split");
        assert!(shown_in_its_window(&app.store().snapshot(), &right));
        assert!(swap_keeps_its_old_page(&app, &right));
    }

    #[test]
    fn a_background_tab_lets_its_old_page_go() {
        let app = started("swap-background");
        let hidden = opened(&app, "https://hidden.example/");
        opened(&app, "https://front.example/");
        assert!(!shown_in_its_window(&app.store().snapshot(), &hidden));
        assert!(!swap_keeps_its_old_page(&app, &hidden));
    }

    #[test]
    fn a_fullscreen_page_hides_the_other_split_pane() {
        let (app, left, right) = with_split("swap-full-split");
        go_fullscreen(&app, &left);
        let state = app.store().snapshot();
        assert!(shown_in_its_window(&state, &left));
        assert!(!shown_in_its_window(&state, &right));
        assert!(!app.tab_on_screen(&right));
        assert!(!swap_keeps_its_old_page(&app, &right));
        assert!(swap_keeps_its_old_page(&app, &left));
    }

    #[test]
    fn a_fullscreen_source_hides_its_peek() {
        let (app, source, peek) = with_peek("swap-full-peek");
        go_fullscreen(&app, &source);
        assert!(!shown_in_its_window(&app.store().snapshot(), &peek));
        assert!(!app.tab_on_screen(&peek));
        assert!(!swap_keeps_its_old_page(&app, &peek));
    }

    #[test]
    fn the_first_paint_ends_the_hold() {
        let (app, _, peek) = with_peek("swap-painted");
        assert!(hold_old_page(&app, &peek, 7));
        app.finish_swap(&peek, 7, false);
        assert!(!holds_old_page(&peek));
        assert!(!swapping(&peek));
    }

    #[test]
    fn the_deadline_ends_the_hold() {
        let (app, _, peek) = with_peek("swap-deadline");
        assert!(hold_old_page(&app, &peek, 9));
        app.finish_swap(&peek, 9, true);
        assert!(!holds_old_page(&peek));
        assert!(!swapping(&peek));
    }

    #[test]
    fn an_older_swap_ending_leaves_the_newer_hold() {
        let (app, _, peek) = with_peek("swap-repeat");
        assert!(hold_old_page(&app, &peek, 1));
        start_swap(&app, &peek, 2);
        app.finish_swap(&peek, 1, false);
        app.settle_retiring();
        assert!(holds_old_page(&peek));
        assert!(swapping(&peek));
        app.finish_swap(&peek, 2, false);
        assert!(!holds_old_page(&peek));
    }

    #[test]
    fn a_promoted_peek_keeps_its_old_page() {
        let (app, _, peek) = with_peek("swap-promote");
        assert!(hold_old_page(&app, &peek, 3));
        app.dispatch_action(Action::PromotePeek {
            window: window_of(&app),
        })
        .expect("promoted");
        settle(&app);
        app.settle_retiring();
        assert!(holds_old_page(&peek));
        app.drop_swap(&peek, None);
        assert!(!holds_old_page(&peek));
    }

    #[test]
    fn a_dismissed_peek_lets_its_old_page_go() {
        let (app, _, peek) = with_peek("swap-dismiss");
        assert!(hold_old_page(&app, &peek, 4));
        app.dispatch_action(Action::ClosePeek {
            window: window_of(&app),
        })
        .expect("closed");
        settle(&app);
        app.settle_retiring();
        assert!(!holds_old_page(&peek));
        app.drop_swap(&peek, None);
    }

    #[test]
    fn a_dropped_coordinator_drains_its_holds_and_swaps() {
        let (app, _, peek) = with_peek("swap-dropped");
        let survivor = started("swap-survivor");
        assert!(hold_old_page(&app, &peek, 6));
        let left = Arc::downgrade(&app);
        drop(app);
        assert!(left.upgrade().is_none(), "the coordinator is gone");
        assert!(!holds_old_page(&peek));
        assert!(!swapping(&peek));
        survivor.settle_retiring();
        assert!(!holds_old_page(&peek));
    }

    #[test]
    fn a_coordinator_dropped_on_another_thread_releases_its_view_on_this_one() {
        use super::super::retiring::{Retired, holds_view, release_orphans_here, retired_of};
        let (app, engine) = started_with_engine("swap-off-thread");
        let (app, _, peek) = peek_in(app);
        assert!(hold_old_page(&app, &peek, 12));
        let Some(Retired::Chromium(engine_tab)) = retired_of(&peek) else {
            panic!("the old Chromium page is held");
        };
        assert!(holds_view(&peek));
        let left = Arc::downgrade(&app);
        std::thread::spawn(move || drop(app))
            .join()
            .expect("dropped elsewhere");
        assert!(left.upgrade().is_none(), "the coordinator is gone");
        assert!(!holds_old_page(&peek));
        assert!(!swapping(&peek));
        assert!(
            holds_view(&peek),
            "the view waits for the thread that owns it"
        );
        release_orphans_here();
        assert!(!holds_view(&peek));
        assert!(
            ardia_engine::BrowserEngine::native_view_handle(engine.as_ref(), engine_tab).is_ok(),
            "the engine tab stays open"
        );
    }

    #[test]
    fn a_held_webkit_page_takes_its_windows_new_backdrop_color() {
        use super::super::retiring::Retired;
        use ardia_state::settings::SettingsPatch;
        let (app, _, peek) = with_peek("swap-held-color");
        let appearance = |appearance: &str| {
            app.dispatch_action(Action::UpdateSettings {
                patch: SettingsPatch::new().set("appearance", appearance),
                from_sync: false,
            })
            .expect("appearance");
            settle(&app);
        };
        let color = || {
            app.backdrop_targets(&app.store().snapshot(), &[])
                .into_iter()
                .find(|(tab, _)| *tab == peek)
                .map(|(_, color)| color)
        };
        appearance("light");
        assert_eq!(color(), None);
        app.keep_retired(&peek, Retired::Webkit);
        let light = color().expect("a held WebKit page is recolored");
        appearance("dark");
        let dark = color().expect("a held WebKit page is still recolored");
        assert_ne!(light, dark);
        let state = app.store().snapshot();
        let wanted =
            crate::reconcile::contents_background(&state, &window_of(&app), app.system_dark());
        assert_eq!(dark, wanted);
        app.release_retiring(&peek);
        assert_eq!(color(), None);
    }

    #[test]
    fn owners_are_never_reused() {
        let first = started("swap-owner-first").retiring_owner;
        let second = started("swap-owner-second").retiring_owner;
        assert_ne!(first, second);
        assert!(second > first);
    }

    #[test]
    fn another_window_settling_leaves_this_hold() {
        let (app, _, peek) = with_peek("swap-mine");
        let other = started("swap-theirs");
        assert!(hold_old_page(&app, &peek, 5));
        other.settle_retiring();
        assert!(holds_old_page(&peek));
        app.drop_swap(&peek, None);
        assert!(!holds_old_page(&peek));
    }

    #[test]
    fn held_loading_waits_for_the_swap() {
        let tab = TabId::from("swap-test-tab");
        with_swaps(|swaps| {
            swaps.live.insert(
                tab.clone(),
                Swap {
                    id: 99,
                    owner: 0,
                    to: PageEngine::Webkit,
                    scroll: None,
                    zoom: false,
                    started: Instant::now(),
                    watching: false,
                    visible: false,
                    held: Held::default(),
                    consent: None,
                },
            )
        });
        let mut update = PageUpdate {
            loading: Some(true),
            progress: Some(0.4),
            title: Some("t".into()),
            ..PageUpdate::default()
        };
        assert!(hold(&tab, &mut update));
        assert_eq!(update.loading, None);
        assert_eq!(update.progress, None);
        assert_eq!(update.title.as_deref(), Some("t"));
        assert!(swapping(&tab));
        with_swaps(|swaps| swaps.live.remove(&tab));
        assert!(!hold(&TabId::from("other"), &mut update));
    }
}
