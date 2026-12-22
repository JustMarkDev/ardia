use std::collections::HashMap;
use std::time::Duration;

use crate::ids::{TabId, WindowId};
use crate::pin_share::{holder_of, holder_of_page};
use crate::state::BrowserState;

pub const CAPTURE_DEADLINE: Duration = Duration::from_millis(250);
pub const PAINT_DEADLINE: Duration = Duration::from_millis(120);

#[derive(Clone, Debug, PartialEq)]
pub struct HandoffRequest {
    pub token: u64,
    pub family: String,
    pub copy: TabId,
    pub target: WindowId,
    pub source: WindowId,
    pub holder: TabId,
    pub on_screen: bool,
    before: std::sync::Arc<crate::windows::BrowserWindow>,
}

impl HandoffRequest {
    fn selection_matches(&self, s: &BrowserState) -> bool {
        let Some(window) = s.windows.get(&self.target) else {
            return false;
        };
        let before = &self.before;
        before.chrome.popover == window.chrome.popover
            && before.chrome.command_bar == window.chrome.command_bar
            && before.profile_id == window.profile_id
            && (before.active_tab_ids == window.active_tab_ids
                || (self.returned(s)
                    && before.active_tab() == Some(&self.copy)
                    && window.active_tab() == Some(&self.holder)))
    }

    fn returned(&self, s: &BrowserState) -> bool {
        !s.windows.contains_key(&self.source)
            && !s.tabs.contains_key(&self.copy)
            && s.tabs
                .get(&self.holder)
                .is_some_and(|t| t.window_id == self.target && t.page.has_page())
    }
}

#[derive(Clone, Debug)]
struct PendingSelection {
    request: HandoffRequest,
    revision: u64,
    moved_on: bool,
}

#[derive(Clone, Debug)]
pub struct PinHandoffs<P> {
    requests: u64,
    pending: HashMap<String, u64>,
    latest_in: HashMap<WindowId, PendingSelection>,
    frames: HashMap<TabId, P>,
    bridges: HashMap<WindowId, (u64, TabId, P)>,
    committing: Option<TabId>,
}

impl<P> Default for PinHandoffs<P> {
    fn default() -> Self {
        PinHandoffs {
            requests: 0,
            pending: HashMap::new(),
            latest_in: HashMap::new(),
            frames: HashMap::new(),
            bridges: HashMap::new(),
            committing: None,
        }
    }
}

pub fn family_key(s: &BrowserState, tab: &TabId) -> Option<String> {
    let t = s.tabs.get(tab)?;
    Some(format!("{}\u{1}{}", t.profile_id, t.pin_key()))
}

fn active_in(s: &BrowserState, window: &WindowId) -> Option<TabId> {
    s.windows.get(window)?.active_tab().cloned()
}

impl<P: Clone> PinHandoffs<P> {
    pub fn needs_handoff(s: &BrowserState, copy: &TabId) -> bool {
        s.tabs.get(copy).is_some_and(|t| !t.page.has_page()) && holder_of(s, copy).is_some()
    }

    pub fn is_moving(&self, s: &BrowserState, tab: &TabId) -> bool {
        family_key(s, tab).is_some_and(|family| self.pending.contains_key(&family))
    }

    pub fn pending_for(&self, window: &WindowId, s: &BrowserState) -> Option<u64> {
        let request = &self.latest_in.get(window)?.request;
        self.still_wanted(request, s).then_some(request.token)
    }

    pub fn note_selections(&mut self, revision: u64, s: &BrowserState) {
        for selection in self.latest_in.values_mut() {
            if revision > selection.revision {
                selection.moved_on |= !selection.request.selection_matches(s);
            }
        }
    }

    pub fn is_committing(&self, copy: &TabId) -> bool {
        self.committing.as_ref() == Some(copy)
    }

    pub fn committing(&mut self, copy: Option<TabId>) {
        self.committing = copy;
    }

    pub fn begin(
        &mut self,
        s: &BrowserState,
        copy: &TabId,
        revision: u64,
    ) -> Option<HandoffRequest> {
        let tab = s.tabs.get(copy)?;
        let holder = holder_of(s, copy)?;
        let family = family_key(s, copy)?;
        let before = s.windows.get(&tab.window_id)?.clone();
        self.requests += 1;
        let token = self.requests;
        self.pending.insert(family.clone(), token);
        let target = tab.window_id.clone();
        let source = holder.window_id.clone();
        let request = HandoffRequest {
            token,
            family,
            copy: copy.clone(),
            on_screen: active_in(s, &source).as_ref() == Some(&holder.id),
            holder: holder.id.clone(),
            source,
            before,
            target,
        };
        self.latest_in.insert(
            request.target.clone(),
            PendingSelection {
                request: request.clone(),
                revision,
                moved_on: false,
            },
        );
        Some(request)
    }

    pub fn still_wanted(&self, request: &HandoffRequest, s: &BrowserState) -> bool {
        self.pending.get(&request.family) == Some(&request.token)
            && self
                .latest_in
                .get(&request.target)
                .is_some_and(|next| next.request.token == request.token && !next.moved_on)
            && request.selection_matches(s)
    }

    pub fn activation_target(&self, request: &HandoffRequest, s: &BrowserState) -> Option<TabId> {
        if !self.still_wanted(request, s) {
            return None;
        }
        if request.returned(s) {
            return Some(request.holder.clone());
        }
        let tab = s.tabs.get(&request.copy)?;
        (tab.window_id == request.target && holder_of(s, &request.copy).is_some())
            .then(|| request.copy.clone())
    }

    pub fn settle(&mut self, request: &HandoffRequest) {
        if self.pending.get(&request.family) == Some(&request.token) {
            self.pending.remove(&request.family);
        }
        if self
            .latest_in
            .get(&request.target)
            .map(|entry| entry.request.token)
            == Some(request.token)
        {
            self.latest_in.remove(&request.target);
        }
    }

    pub fn keep_frame(&mut self, copy: &TabId, picture: P) {
        self.frames.insert(copy.clone(), picture);
    }

    pub fn bridge(&mut self, request: &HandoffRequest, picture: P) {
        self.bridges.insert(
            request.source.clone(),
            (request.token, request.copy.clone(), picture),
        );
    }

    pub fn unbridge(&mut self, request: &HandoffRequest) -> bool {
        if self
            .bridges
            .get(&request.source)
            .is_some_and(|(token, _, _)| *token == request.token)
        {
            self.bridges.remove(&request.source);
            return true;
        }
        false
    }

    pub fn bridged(&self, window: &WindowId) -> bool {
        self.bridges.contains_key(window)
    }

    pub fn picture_in(&self, s: &BrowserState, window: &WindowId) -> Option<P> {
        let active = active_in(s, window);
        let frozen = active
            .as_ref()
            .filter(|t| holder_of_page(s.tabs.get(*t).map(|t| &**t)).is_some());
        match frozen {
            Some(tab) => self
                .frames
                .get(tab)
                .cloned()
                .or_else(|| self.bridges.get(window).map(|(_, _, p)| p.clone())),
            None => self
                .bridges
                .get(window)
                .map(|(_, copy, p)| self.frames.get(copy).cloned().unwrap_or_else(|| p.clone())),
        }
    }

    pub fn picture_of(&self, s: &BrowserState, tab: &TabId) -> Option<P> {
        holder_of_page(s.tabs.get(tab).map(|t| &**t))?;
        self.frames.get(tab).cloned()
    }

    pub fn forget_stale(&mut self, s: &BrowserState) -> bool {
        let before = self.frames.len();
        let bridged: Vec<TabId> = self.bridges.values().map(|(_, c, _)| c.clone()).collect();
        self.frames.retain(|id, _| {
            holder_of_page(s.tabs.get(id).map(|t| &**t)).is_some() || bridged.contains(id)
        });
        self.frames.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin_share::swap_pin_page;
    use std::sync::Arc;

    fn shared() -> BrowserState {
        crate::pin_share::tests::two_windows()
    }

    #[test]
    fn finishing_a_capture_only_clears_its_own_handoff() {
        use crate::windows::{BrowserWindow, WindowKind};
        let target = WindowId::new("t");
        let before = BrowserWindow::new(
            target.clone(),
            WindowKind::Main,
            crate::ProfileId::new("p"),
            0,
        );
        for tokens in 0..3u64.pow(4) {
            for moved_on in [false, true] {
                let [finished, pending, current, bridged] =
                    [1, 3, 9, 27].map(|place| tokens / place % 3);
                let request = HandoffRequest {
                    token: finished,
                    family: "f".into(),
                    copy: TabId::new("b"),
                    target: target.clone(),
                    source: WindowId::new("s"),
                    holder: TabId::new("a"),
                    on_screen: true,
                    before: Arc::new(before.clone()),
                };
                let of = |token| HandoffRequest {
                    token,
                    ..request.clone()
                };
                let mut handoffs = PinHandoffs::<u8>::default();
                handoffs.pending.insert(request.family.clone(), pending);
                handoffs.latest_in.insert(
                    target.clone(),
                    PendingSelection {
                        request: of(current),
                        revision: 0,
                        moved_on,
                    },
                );
                handoffs.bridge(&of(bridged), 1);
                handoffs.settle(&request);
                assert_eq!(handoffs.pending.is_empty(), pending == finished);
                assert_eq!(handoffs.latest_in.is_empty(), current == finished);
                assert_eq!(handoffs.unbridge(&request), bridged == finished);
                assert_eq!(handoffs.bridged(&request.source), bridged != finished);
            }
        }
    }

    #[test]
    fn every_interleaving_of_two_captures_and_a_selection_round_trip() {
        let initial = shared();
        let copy = TabId::new("b");
        let target = WindowId::new("w2");
        let mut moved = initial.clone();
        Arc::make_mut(Arc::make_mut(&mut moved.windows).get_mut(&target).unwrap())
            .active_tab_ids
            .insert(crate::ProfileId::default_profile(), TabId::new("c"));
        let states = [&initial, &moved, &initial];
        let mut checked = 0;
        for mut order in 0..3usize.pow(8) {
            let mut handoffs = PinHandoffs::<u64>::default();
            let mut requests = [None, None];
            let mut steps = [0; 3];
            let mut wanted = None;
            let mut bridge = None;
            for revision in 1..=8 {
                let actor = order % 3;
                order /= 3;
                let step = steps[actor];
                if step == [3, 3, 2][actor] {
                    break;
                }
                steps[actor] += 1;
                let state = states[steps[2]];
                if actor == 2 {
                    handoffs.note_selections(revision, state);
                    wanted = None;
                } else if step == 0 {
                    let request = handoffs.begin(state, &copy, revision).unwrap();
                    wanted = Some(request.token);
                    requests[actor] = Some(request);
                    let stale = if steps[2] == 1 { &initial } else { &moved };
                    handoffs.note_selections(revision - 1, stale);
                } else {
                    let request = requests[actor].as_ref().unwrap();
                    let current = wanted == Some(request.token);
                    assert_eq!(
                        handoffs.activation_target(request, state),
                        current.then(|| copy.clone())
                    );
                    if step == 1 && current {
                        handoffs.bridge(request, request.token);
                        bridge = Some(request.token);
                    } else if step == 2 {
                        handoffs.settle(request);
                        if current {
                            wanted = None;
                        }
                        let owns_bridge = bridge == Some(request.token);
                        assert_eq!(handoffs.unbridge(request), owns_bridge);
                        if owns_bridge {
                            bridge = None;
                        }
                    }
                }
                assert_eq!(handoffs.pending_for(&target, state), wanted);
                assert_eq!(handoffs.picture_in(state, &WindowId::new("w1")), bridge);
            }
            if steps == [3, 3, 2] {
                assert!(handoffs.pending.is_empty());
                assert!(handoffs.latest_in.is_empty());
                assert!(handoffs.bridges.is_empty());
                checked += 1;
            }
        }
        assert_eq!(checked, 560);
    }

    #[test]
    fn closing_the_source_during_capture_keeps_the_surviving_page_available() {
        let mut state = shared();
        let copy = TabId::new("b");
        for tab in Arc::make_mut(&mut state.tabs)
            .values_mut()
            .filter(|t| t.pin.is_some())
        {
            Arc::make_mut(tab).pin = Some(crate::model::TabPin::Row);
        }
        let swapped = swap_pin_page(&state, &copy).unwrap();
        let frozen = swap_pin_page(&swapped.state, &copy).unwrap().state;
        let store =
            crate::BrowserStore::in_memory(frozen, crate::ids::IdGen::with_launch("handoff"));
        store
            .dispatch(crate::Action::ActivateTab {
                tab: TabId::new("c"),
            })
            .unwrap();
        let before = store.snapshot();
        let mut handoffs = PinHandoffs::<u8>::default();
        let request = handoffs.begin(&before, &copy, 1).unwrap();
        store
            .dispatch(crate::Action::CloseWindow {
                window: request.source.clone(),
            })
            .unwrap();
        let now = store.snapshot();
        assert!(!now.tabs.contains_key(&copy));
        assert_eq!(now.tabs[&request.holder].window_id, request.target);
        let tab = handoffs.activation_target(&request, &now).unwrap();
        assert_eq!(tab, request.holder);
        let mut typing = (*now).clone();
        let window = Arc::make_mut(
            Arc::make_mut(&mut typing.windows)
                .get_mut(&request.target)
                .unwrap(),
        );
        window.chrome.command_bar.open = true;
        assert!(handoffs.activation_target(&request, &typing).is_none());
        store.dispatch(crate::Action::ActivateTab { tab }).unwrap();
        assert_eq!(
            active_in(&store.snapshot(), &request.target),
            Some(request.holder)
        );
    }

    #[test]
    fn a_handoff_stays_current_until_the_window_moves_on() {
        let s = shared();
        let copy = TabId::new("b");
        assert!(PinHandoffs::<u8>::needs_handoff(&s, &copy));
        let mut handoffs = PinHandoffs::<u8>::default();
        let request = handoffs.begin(&s, &copy, 1).unwrap();
        assert!(request.on_screen);
        assert_eq!(request.source.as_str(), "w1");
        assert!(handoffs.activation_target(&request, &s).is_some());
        let mut moved = s.clone();
        let mut w = (*moved.windows[&WindowId::new("w2")]).clone();
        w.active_tab_ids
            .insert(crate::ProfileId::default_profile(), TabId::new("c"));
        w.chrome.popover = Some(crate::windows::Popover::Custom("x".into()));
        Arc::make_mut(&mut moved.windows).insert(w.id.clone(), Arc::new(w));
        assert!(handoffs.activation_target(&request, &moved).is_none());
        handoffs.note_selections(2, &moved);
        handoffs.note_selections(3, &s);
        assert!(handoffs.activation_target(&request, &s).is_none());
        let newer = handoffs.begin(&moved, &copy, 4).unwrap();
        handoffs.note_selections(3, &s);
        assert_eq!(
            handoffs.pending_for(&newer.target, &moved),
            Some(newer.token)
        );
        assert!(handoffs.activation_target(&request, &s).is_none());
        assert!(handoffs.activation_target(&newer, &moved).is_some());
        handoffs.settle(&newer);
        assert!(handoffs.activation_target(&newer, &moved).is_none());
    }

    #[test]
    fn the_source_window_shows_the_bridge_then_the_kept_frame() {
        let s = shared();
        let copy = TabId::new("b");
        let mut handoffs = PinHandoffs::<u8>::default();
        handoffs.keep_frame(&copy, 7);
        let first = handoffs.begin(&s, &copy, 1).unwrap();
        let next = handoffs.begin(&s, &copy, 1).unwrap();
        handoffs.bridge(&next, 7);
        assert!(!handoffs.unbridge(&first));
        assert_eq!(handoffs.picture_in(&s, &WindowId::new("w1")), Some(7));
        let swapped = swap_pin_page(&s, &copy).unwrap().state;
        assert!(handoffs.unbridge(&next));
        assert_eq!(handoffs.picture_in(&swapped, &WindowId::new("w1")), Some(7));
        assert_eq!(handoffs.picture_in(&swapped, &WindowId::new("w2")), None);
        assert!(!handoffs.forget_stale(&swapped));
        assert!(handoffs.forget_stale(&s));
        assert_eq!(handoffs.picture_in(&swapped, &WindowId::new("w1")), None);
    }
}
