use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{OnceLock, Weak};

use ardia_engine::{EngineEvent, PageScrollAck, PageViewQuery};
use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use ardia_ui::host_data::HostTopics;
use ardia_ui::window::swipe_overlay::{PageSwipe, SwipeList};
use ardia_ui::window::swipe_tracker::{
    Availability, Handled, Outcome, ScrollInput, SwipeBegin, SwipeLookup, SwipeTracker,
};
use gpui::ScrollPhase;
use parking_lot::Mutex;

use crate::coordinator::AppCoordinator;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

pub use platform::*;

mod owner;
pub use owner::{Owner, Source};

#[derive(Default)]
pub struct PageSwipes {
    tracker: SwipeTracker,
    owner: Owner,
    queued: HashMap<WindowId, VecDeque<PageSwipe>>,
    lists: HashSet<WindowId>,
}

fn swipes() -> &'static Mutex<PageSwipes> {
    static SWIPES: OnceLock<Mutex<PageSwipes>> = OnceLock::new();
    SWIPES.get_or_init(|| Mutex::new(PageSwipes::default()))
}

fn coordinator() -> &'static OnceLock<Weak<AppCoordinator>> {
    static COORDINATOR: OnceLock<Weak<AppCoordinator>> = OnceLock::new();
    &COORDINATOR
}

pub fn swipe_availability(
    kind: Option<WindowKind>,
    full_screen: bool,
    back: bool,
    forward: bool,
    list_open: bool,
) -> Availability {
    let swipe_closes = kind == Some(WindowKind::LittleArdia) && !full_screen;
    Availability {
        back: back || swipe_closes,
        forward,
        allows_vertical: list_open,
    }
}

pub const MAX_QUEUED: usize = 64;

pub fn outcome_count(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Tracked => "page_swipe_tracks",
        Outcome::Rejected => "page_swipe_rejects",
        Outcome::ReleasedUntracked => "page_swipe_releases_untracked",
        Outcome::TrackedAfterRelease => "page_swipe_tracks_after_release",
    }
}

fn count_outcome(tracker: &mut SwipeTracker) {
    if let Some(outcome) = tracker.take_outcome() {
        ardia_telemetry::counts::count(outcome_count(outcome));
    }
}

fn enqueue(
    queued: &mut HashMap<WindowId, VecDeque<PageSwipe>>,
    window: WindowId,
    swipe: PageSwipe,
) {
    ardia_engine::recent::push_capped::<_, MAX_QUEUED>(queued.entry(window).or_default(), swipe);
}

struct Lookup<'a> {
    me: &'a AppCoordinator,
    lists: &'a HashSet<WindowId>,
    begin: Option<SwipeBegin>,
}

impl SwipeLookup for Lookup<'_> {
    fn begin(&mut self) -> Option<SwipeBegin> {
        let begin = self.begin.take()?;
        let state = self.me.store.snapshot();
        let window = state.window(begin.window.as_str())?;
        let tab = state.tab(begin.tab.as_str())?;
        (window.kind.has_tabs() && tab.window_id == begin.window).then_some(begin)
    }

    fn system_swipe(&self) -> bool {
        platform::system_swipe_enabled()
    }

    fn take_swipes(&mut self, page: u64) -> bool {
        self.me.take_page_swipes_on(page)
    }

    fn availability(&self, window: &WindowId, tab: &TabId) -> Availability {
        let state = self.me.store.snapshot();
        let shown = state.window(window.as_str());
        let history = state
            .tab(tab.as_str())
            .map(|t| ardia_ui::content::nav_buttons::history_of(&state, t, self.me));
        swipe_availability(
            shown.map(|w| w.kind),
            shown.is_some_and(|w| w.is_full_screen()),
            history.is_some_and(|h| h.back),
            history.is_some_and(|h| h.forward),
            self.lists.contains(window),
        )
    }

    fn points_per_window_point(&self) -> f32 {
        1.0 / ardia_ui::scale::current()
    }
}

impl AppCoordinator {
    fn take_page_swipes_on(&self, page: u64) -> bool {
        let (Some(side), Some(engine)) = (self.side(), self.engine()) else {
            return false;
        };
        let side = side.borrow();
        let Some(view) = side
            .views
            .values()
            .find(|view| view.handle().as_ptr() as usize as u64 == page)
        else {
            return false;
        };
        let taken = engine
            .page_view(view, PageViewQuery::TakeSwipes)
            .unwrap_or(false);
        ardia_telemetry::counts::count(if taken {
            "page_swipe_takes"
        } else {
            "page_swipe_takes_refused"
        });
        taken
    }

    pub(crate) fn page_tab_of(&self, candidates: &[u64]) -> Option<(u64, TabId)> {
        let side = self.side()?.borrow();
        let found = candidates.iter().find_map(|candidate| {
            side.views
                .iter()
                .find(|(_, view)| view.handle().as_ptr() as usize as u64 == *candidate)
                .map(|(engine_tab, _)| (*candidate, *engine_tab))
        });
        drop(side);
        let (page, engine_tab) = found?;
        Some((page, self.state_tab(engine_tab)?))
    }

    fn feed_swipe(&self, source: Source, input: ScrollInput, begin: Option<SwipeBegin>) -> bool {
        let mut guard = swipes().lock();
        let PageSwipes {
            tracker,
            owner,
            queued,
            lists,
        } = &mut *guard;
        let phase = if input.phase == ScrollPhase::None {
            input.momentum
        } else {
            input.phase
        };
        if !owner.takes(source, phase) {
            return false;
        }
        let mut lookup = Lookup {
            me: self,
            lists,
            begin,
        };
        let Handled { swallow, emitted } = tracker.scroll(input, &mut lookup);
        let dropped = tracker.take_dropped();
        count_outcome(tracker);
        let settled = tracker.settle(&mut lookup);
        count_outcome(tracker);
        log::debug!(
            "page swipe {source:?} {:?}/{:?} dx {} tracking {} swallow {swallow} emitted {:?}",
            input.phase,
            input.momentum,
            input.dx,
            tracker.tracking(),
            emitted
                .as_ref()
                .map(|(_, swipe)| (swipe.phase, swipe.distance))
        );
        let dropped = dropped.map(|(window, swipe)| enqueue(queued, window, swipe));
        let emitted = emitted.map(|(window, swipe)| enqueue(queued, window, swipe));
        let settled = settled.into_iter().fold(false, |_, (window, swipe)| {
            enqueue(queued, window, swipe);
            true
        });
        drop(guard);
        if dropped.is_some() || emitted.is_some() || settled {
            self.signal.emit(HostTopics::PAGE);
        }
        swallow
    }

    pub(crate) fn page_scroll_from_gpui(
        &self,
        window: &WindowId,
        tab: Option<&TabId>,
        input: ScrollInput,
    ) -> bool {
        let begin = tab.map(|tab| SwipeBegin {
            window: window.clone(),
            tab: tab.clone(),
            page: None,
        });
        self.feed_swipe(Source::Gpui, input, begin)
    }

    pub(crate) fn page_scroll_from_page(&self, candidates: &[u64], input: ScrollInput) -> bool {
        let hit = if input.phase == ScrollPhase::Began {
            self.page_tab_of(candidates)
        } else {
            None
        };
        let begin = hit.as_ref().and_then(|(page, tab)| {
            Some(SwipeBegin {
                window: self.window_of(tab)?,
                tab: tab.clone(),
                page: Some(*page),
            })
        });
        let hit_page = begin.is_some();
        if input.phase == ScrollPhase::Began {
            log::debug!(
                "page swipe began over {} views, page {:?}, system swipes {}",
                candidates.len(),
                begin.as_ref().map(|b| &b.tab),
                platform::system_swipe_enabled()
            );
        }
        self.feed_swipe(Source::Page { hit_page }, input, begin)
    }

    pub(crate) fn page_discrete_swipe(&self, candidates: &[u64], dx: f32) -> bool {
        let Some((page, tab)) = self.page_tab_of(candidates) else {
            return false;
        };
        let Some(window) = self.window_of(&tab) else {
            return false;
        };
        let mut guard = swipes().lock();
        let PageSwipes {
            tracker,
            queued,
            lists,
            ..
        } = &mut *guard;
        let mut lookup = Lookup {
            me: self,
            lists,
            begin: Some(SwipeBegin {
                window,
                tab,
                page: Some(page),
            }),
        };
        let Some((window, swipe)) = tracker.discrete(dx, &mut lookup) else {
            return false;
        };
        if let Some((old, cancelled)) = tracker.take_dropped() {
            lists.remove(&old);
            enqueue(queued, old, cancelled);
        }
        enqueue(queued, window, swipe);
        guard.owner = Owner::default();
        drop(guard);
        self.signal.emit(HostTopics::PAGE);
        true
    }

    pub(crate) fn note_page_scroll_ack(&self, event: &EngineEvent) {
        log::debug!("page swipe renderer {event:?}");
        let mut guard = swipes().lock();
        let PageSwipes {
            tracker,
            queued,
            lists,
            ..
        } = &mut *guard;
        match event {
            EngineEvent::PageScroll {
                view,
                ack,
                consumed,
            } => tracker.renderer_acked(view.get(), *ack == PageScrollAck::Begin, *consumed),
            EngineEvent::PageOverscroll {
                view,
                allows_horizontal,
            } => tracker.renderer_overscrolled(view.get(), *allows_horizontal),
            _ => {}
        }
        let mut lookup = Lookup {
            me: self,
            lists,
            begin: None,
        };
        let settled = tracker.settle(&mut lookup);
        count_outcome(tracker);
        let any = !settled.is_empty();
        if any {
            log::debug!("page swipe settled after release {settled:?}");
        }
        for (window, swipe) in settled {
            enqueue(queued, window, swipe);
        }
        drop(guard);
        if any {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn take_page_swipes_of(&self, window: &WindowId) -> Vec<PageSwipe> {
        swipes()
            .lock()
            .queued
            .remove(window)
            .unwrap_or_default()
            .into()
    }

    pub(crate) fn note_swipe_list_of(&self, window: &WindowId, list: SwipeList) {
        let mut guard = swipes().lock();
        match list {
            SwipeList::Open => {
                guard.lists.insert(window.clone());
            }
            SwipeList::Folded => {
                guard.lists.remove(window);
            }
            SwipeList::Abandoned => {
                if guard.tracker.forget(window) {
                    guard.owner = Owner::default();
                    ardia_telemetry::counts::count("page_swipes_forgotten");
                }
                guard.queued.remove(window);
                guard.lists.remove(window);
            }
        }
    }

    pub(crate) fn install_page_swipes(&self) {
        if coordinator().set(self.weak()).is_err() {
            return;
        }
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.set_scroll_observer(true)
        {
            log::debug!("page swipes can't watch page scrolls: {problem}");
        }
        platform::install_monitor();
    }
}

pub fn on_scroll_event(candidates: &[u64], input: ScrollInput) -> bool {
    coordinator()
        .get()
        .and_then(Weak::upgrade)
        .is_some_and(|me| me.page_scroll_from_page(candidates, input))
}

pub fn on_discrete_swipe(candidates: &[u64], dx: f32) -> bool {
    coordinator()
        .get()
        .and_then(Weak::upgrade)
        .is_some_and(|me| me.page_discrete_swipe(candidates, dx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gesture_belongs_to_whichever_side_it_began_on() {
        let mut owner = Owner::default();
        assert!(!owner.takes(Source::Page { hit_page: false }, ScrollPhase::Began));
        assert!(owner.takes(Source::Gpui, ScrollPhase::Began));
        assert!(owner.takes(Source::Gpui, ScrollPhase::Changed));
        assert!(owner.takes(Source::Page { hit_page: true }, ScrollPhase::Began));
        assert!(!owner.takes(Source::Gpui, ScrollPhase::Began));
        assert!(!owner.takes(Source::Gpui, ScrollPhase::Changed));
        assert!(owner.takes(Source::Page { hit_page: false }, ScrollPhase::Changed));
        assert!(owner.takes(Source::Page { hit_page: false }, ScrollPhase::Ended));
        assert_eq!(owner, Owner::Gpui);
        assert!(owner.takes(Source::Gpui, ScrollPhase::Began));
    }

    #[test]
    fn a_page_gesture_that_lost_its_end_gives_way_at_the_next_touch() {
        let mut owner = Owner::default();
        assert!(owner.takes(Source::Page { hit_page: true }, ScrollPhase::Began));
        assert!(owner.takes(Source::Page { hit_page: false }, ScrollPhase::Changed));
        assert_eq!(owner, Owner::Page, "the page's Ended never arrives");
        assert!(
            owner.takes(Source::Page { hit_page: false }, ScrollPhase::MayBegin),
            "the next touch still reaches the tracker, which cancels the stale swipe"
        );
        assert!(!owner.takes(Source::Gpui, ScrollPhase::MayBegin));
        assert!(!owner.takes(Source::Page { hit_page: false }, ScrollPhase::Began));
        assert_eq!(
            owner,
            Owner::Gpui,
            "a touch off the page takes ownership back"
        );
        assert!(owner.takes(Source::Gpui, ScrollPhase::Began));
        assert!(owner.takes(Source::Gpui, ScrollPhase::Changed));
    }

    #[test]
    fn little_ardia_can_always_swipe_back_to_close_outside_full_screen() {
        let little = swipe_availability(Some(WindowKind::LittleArdia), false, false, false, false);
        assert!(little.back && !little.forward);
        let full = swipe_availability(Some(WindowKind::LittleArdia), true, false, false, false);
        assert!(!full.back);
        let main = swipe_availability(Some(WindowKind::Main), false, false, true, true);
        assert!(!main.back && main.forward && main.allows_vertical);
    }

    #[test]
    fn every_outcome_has_its_own_documented_count() {
        let outcomes = [
            Outcome::Tracked,
            Outcome::Rejected,
            Outcome::ReleasedUntracked,
            Outcome::TrackedAfterRelease,
        ];
        let names: HashSet<&str> = outcomes.into_iter().map(outcome_count).collect();
        assert_eq!(names.len(), outcomes.len());
        let fields = include_str!("../../../ardia-telemetry/port-fields.json");
        for name in names {
            assert!(
                fields.contains(&format!("\"usage_counts.{name}\"")),
                "{name} needs a port-fields.json description"
            );
        }
    }

    #[test]
    fn closing_a_window_forgets_its_swipe_list_and_pending_frames() {
        let app = AppCoordinator::new(
            std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
                ardia_ui::mock::fresh_state(),
                ardia_state::ids::IdGen::with_launch("swipe-close"),
            )),
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let window = WindowId::new("swipe-close");
        app.note_swipe_list_of(&window, SwipeList::Open);
        swipes().lock().queued.entry(window.clone()).or_default();
        app.forget_closed_window(&window);
        let guard = swipes().lock();
        assert!(!guard.lists.contains(&window));
        assert!(!guard.queued.contains_key(&window));
    }

    #[test]
    fn queued_swipes_stay_bounded() {
        let mut queued = HashMap::new();
        let window = WindowId::new("w");
        for i in 0..(MAX_QUEUED + 5) {
            enqueue(
                &mut queued,
                window.clone(),
                PageSwipe {
                    tab: TabId::new("t"),
                    phase: ardia_ui::window::swipe_overlay::SwipePhase::Changed,
                    direction: ardia_ui::window::page_overlays::HistoryDirection::Back,
                    distance: i as f32,
                    dy: 0.0,
                    velocity: 0.0,
                },
            );
        }
        let list = &queued[&window];
        assert_eq!(list.len(), MAX_QUEUED);
        assert_eq!(list[0].distance, 5.0);
    }
}
