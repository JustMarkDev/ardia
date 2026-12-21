use std::collections::HashSet;

use crate::actions::{Action, ActionError};
use crate::pin_share::{holder_of_page, with_shared_family};
use crate::state::BrowserState;
use crate::store::BrowserStore;
use crate::tabs::Tab;
use crate::windows::BrowserWindow;
use crate::{GroupId, TabId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabUse(u8);

impl TabUse {
    pub const NONE: TabUse = TabUse(0);
    pub const PICTURE_IN_PICTURE: TabUse = TabUse(1);
    pub const PLAYING: TabUse = TabUse(1 << 1);
    pub const CAPTURING: TabUse = TabUse(1 << 2);
    pub const SHARING: TabUse = TabUse(1 << 3);

    pub const fn contains(self, other: TabUse) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOrAssign for TabUse {
    fn bitor_assign(&mut self, other: TabUse) {
        self.0 |= other.0;
    }
}

pub fn shown_in(state: &BrowserState, window: &BrowserWindow) -> Vec<TabId> {
    let Some(active) = window.active_tab().filter(|tab| {
        state
            .tab(tab.as_str())
            .is_some_and(|t| t.window_id == window.id && !t.live.peek)
    }) else {
        return Vec::new();
    };
    let mut shown = vec![active.clone()];
    if let Some(split) = state.split_of(active.as_str()) {
        for pane in split.tab_ids() {
            if !shown.contains(&pane) && state.tab(pane.as_str()).is_some() {
                shown.push(pane);
            }
        }
    }
    if let Some(peek) = state.shown_peek(window.id.as_str())
        && !shown.contains(&peek.tab_id)
    {
        shown.push(peek.tab_id.clone());
    }
    shown
}

pub fn page_in_use(state: &BrowserState, tab: &Tab) -> bool {
    let page = holder_of_page(Some(tab))
        .and_then(|holder| state.tab(holder.as_str()))
        .map_or(tab, |holder| holder);
    page.live.audible || page.live.in_use != TabUse::NONE
}

pub struct KeptOpen<'a> {
    state: &'a BrowserState,
    shown: HashSet<TabId>,
}

impl<'a> KeptOpen<'a> {
    pub fn of(state: &'a BrowserState) -> Self {
        let shown: Vec<TabId> = state
            .windows
            .values()
            .flat_map(|window| shown_in(state, window))
            .collect();
        Self {
            state,
            shown: with_shared_family(state, &shown).into_iter().collect(),
        }
    }

    pub fn in_use(&self, tab: &TabId) -> bool {
        self.state
            .tab(tab.as_str())
            .is_some_and(|listed| page_in_use(self.state, listed))
    }

    pub fn keeps(&self, tab: &TabId) -> bool {
        self.shown.contains(tab) || self.in_use(tab)
    }
}

impl BrowserStore {
    pub fn close_unless_in_use(&self, tabs: &[TabId]) -> Result<Vec<TabId>, ActionError> {
        let mut closing = Vec::new();
        self.dispatch_batch_with(|tx| {
            let open = KeptOpen::of(tx.s);
            closing = tabs
                .iter()
                .filter(|tab| {
                    tx.s.tab(tab.as_str()).is_some()
                        && !tx.s.in_pinned_container(tab.as_str())
                        && !open.keeps(tab)
                })
                .cloned()
                .collect();
            if closing.is_empty() {
                return Ok(());
            }
            tx.run_batch_action(Action::CloseTabs {
                tabs: closing.clone(),
                last_closes_window: false,
            })
            .map(|_| ())
        })?;
        Ok(closing)
    }

    pub fn close_group_unless_in_use(&self, group: &GroupId) -> Result<bool, ActionError> {
        let close = Action::CloseGroup {
            group: group.clone(),
        };
        let closed = self.dispatch_if(close, |state| {
            let open = KeptOpen::of(state);
            state.group(group.as_str()).is_some_and(|listed| {
                !listed
                    .tab_ids
                    .iter()
                    .any(|tab| open.keeps(tab) || state.in_pinned_container(tab.as_str()))
            })
        })?;
        Ok(closed.is_some())
    }
}
