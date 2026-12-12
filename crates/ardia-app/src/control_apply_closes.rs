use ardia_state::groups::TabGroup;
use ardia_state::{BrowserState, TabId};
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;

pub const CLOSED: &str = "closed";
pub const ASLEEP: &str = "asleep";
pub const ASKING: &str = "asking";

pub fn waits_for_page(c: &AppCoordinator, tab: &TabId) -> bool {
    c.bridge.lock().runtime(tab).closing
}

pub fn unloaded(c: &AppCoordinator, tab: &TabId) -> &'static str {
    if waits_for_page(c, tab) {
        ASKING
    } else {
        ASLEEP
    }
}

pub fn tab_close_outcomes(
    c: &AppCoordinator,
    state: &BrowserState,
    ids: &[TabId],
) -> Result<Option<Map<String, Value>>, TabId> {
    let mut outcomes = Map::new();
    for id in ids {
        let outcome = match state.tab(id.as_str()) {
            None => CLOSED,
            Some(_) if waits_for_page(c, id) => ASKING,
            Some(t) if state.in_pinned_container(id.as_str()) && !t.page.has_page() => ASLEEP,
            Some(_) => return Err(id.clone()),
        };
        outcomes.insert(id.to_string(), json!(outcome));
    }
    Ok(outcomes.values().any(|o| o == ASKING).then_some(outcomes))
}

pub struct GroupClose<'a> {
    c: &'a AppCoordinator,
    op: &'a str,
    group: &'a TabGroup,
    waiting_before: Vec<TabId>,
}

impl<'a> GroupClose<'a> {
    pub fn before(c: &'a AppCoordinator, op: &'a str, group: &'a TabGroup) -> Self {
        let waiting_before = group
            .tab_ids
            .iter()
            .filter(|t| waits_for_page(c, t))
            .cloned()
            .collect();
        GroupClose {
            c,
            op,
            group,
            waiting_before,
        }
    }

    pub fn waits(&self) -> Result<Map<String, Value>, String> {
        let still_there = || format!("group {} is still there.", self.group.id);
        if self.op == "group.ungroup" {
            return Err(still_there());
        }
        let state = self.c.store().snapshot();
        let open: Vec<&TabId> = self
            .group
            .tab_ids
            .iter()
            .filter(|t| state.tab(t.as_str()).is_some())
            .collect();
        let deferred_here = open.iter().any(|t| !self.waiting_before.contains(t));
        if !deferred_here || !open.iter().all(|t| waits_for_page(self.c, t)) {
            return Err(still_there());
        }
        Ok(self
            .group
            .tab_ids
            .iter()
            .map(|t| {
                (
                    t.to_string(),
                    json!(if open.contains(&t) { ASKING } else { CLOSED }),
                )
            })
            .collect())
    }
}
