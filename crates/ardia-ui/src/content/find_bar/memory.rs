use ardia_state::TabId;
use ardia_state::tabs::FindState;
use gpui::Entity;

use super::FindPane;
use crate::primitives::text_input::TextInput;
use crate::primitives::tokens::{Curve, Tween, duration};
use crate::sidebar::motion_clock;
use crate::window::layout::Rect;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplaceDrafts {
    live: Option<TabId>,
    kept: std::collections::HashMap<TabId, String>,
}

impl ReplaceDrafts {
    pub fn sync(
        &mut self,
        live_text: &str,
        live: Option<&TabId>,
        shown: &[TabId],
    ) -> Option<String> {
        if self.live.as_ref() == live {
            self.kept.retain(|tab, _| shown.contains(tab));
            return None;
        }
        if let Some(left) = self.live.take()
            && shown.contains(&left)
            && !live_text.is_empty()
        {
            ardia_telemetry::counts::count("find_replace_drafts_kept");
            self.kept.insert(left, live_text.to_owned());
        }
        self.kept.retain(|tab, _| shown.contains(tab));
        self.live = live.cloned();
        Some(
            live.and_then(|tab| self.kept.remove(tab))
                .unwrap_or_default(),
        )
    }

    pub fn draft(&self, tab: &TabId) -> Option<&str> {
        self.kept.get(tab).map(String::as_str)
    }
}

struct Presence {
    shown: Tween,
    seen: bool,
    kept: FindState,
}

impl Presence {
    fn leaving(&self) -> bool {
        self.shown.to < 1.0
    }
}

#[derive(Default)]
pub struct FindMemory {
    drafts: ReplaceDrafts,
    scrolls: std::collections::HashMap<TabId, gpui::ScrollHandle>,
    presence: std::collections::HashMap<TabId, Presence>,
}

impl FindMemory {
    pub fn sync(
        &mut self,
        state: &ardia_state::BrowserState,
        live_text: &str,
        live: Option<TabId>,
        shown: &[TabId],
    ) -> Option<String> {
        let open = |tab: &TabId| {
            state
                .tab(tab.as_str())
                .is_some_and(|tab| tab.live.find.open)
        };
        self.settle_presence(state, shown, motion_clock::now());
        let shown: Vec<TabId> = shown.iter().filter(|tab| open(tab)).cloned().collect();
        self.scrolls.retain(|tab, _| open(tab));
        for tab in shown.iter().chain(live.as_ref().filter(|tab| open(tab))) {
            self.scrolls.entry(tab.clone()).or_default();
        }
        self.drafts.sync(live_text, live.as_ref(), &shown)
    }

    fn settle_presence(
        &mut self,
        state: &ardia_state::BrowserState,
        shown: &[TabId],
        now: std::time::Instant,
    ) {
        let find_of = |tab: &TabId| {
            state
                .tab(tab.as_str())
                .map(|tab| &tab.live.find)
                .filter(|find| find.open)
        };
        for tab in shown {
            let Some(find) = find_of(tab) else {
                continue;
            };
            let presence = self
                .presence
                .entry(tab.clone())
                .or_insert_with(|| Presence {
                    shown: Tween::at(0.0),
                    seen: true,
                    kept: find.clone(),
                });
            presence
                .shown
                .retarget(1.0, duration::base(), Curve::Enter, now);
            presence.seen = true;
            presence.kept = find.clone();
        }
        self.presence.retain(|tab, presence| {
            if find_of(tab).is_some() {
                if !shown.contains(tab) {
                    presence.shown.jump(1.0);
                    presence.seen = false;
                }
                return true;
            }
            if !presence.seen {
                return false;
            }
            presence
                .shown
                .retarget(0.0, duration::fast(), Curve::Exit, now);
            presence.shown.running(now)
        });
        if motion_clock::still() {
            self.presence.retain(|_, presence| {
                presence.shown.jump(presence.shown.to);
                !presence.leaving()
            });
        }
    }

    pub fn leaving(&self, tab: &TabId) -> bool {
        self.presence.get(tab).is_some_and(|presence| {
            presence.leaving() && presence.shown.running(motion_clock::now())
        })
    }

    pub fn reveal_query(&mut self, tab: &TabId) {
        self.scrolls
            .entry(tab.clone())
            .or_default()
            .set_offset(Default::default());
    }

    pub fn draft(&self, tab: &TabId) -> Option<&str> {
        self.drafts.draft(tab)
    }

    pub fn pane<'a>(
        &'a self,
        tab: &'a TabId,
        rect: Rect,
        corner_plate: Option<Rect>,
        input: Option<&'a Entity<TextInput>>,
    ) -> FindPane<'a> {
        let now = motion_clock::now();
        let presence = self.presence.get(tab);
        let kept = presence
            .filter(|presence| presence.leaving())
            .map(|presence| &presence.kept);
        FindPane {
            tab,
            rect,
            corner_plate,
            input: input.filter(|_| kept.is_none()),
            scroll: self.scrolls.get(tab),
            in_flow: false,
            shown: presence.map_or(1.0, |presence| presence.shown.value(now)),
            moving: presence.is_some_and(|presence| presence.shown.running(now)),
            kept,
            shift: None,
        }
    }
}
