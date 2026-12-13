use super::*;
use crate::actions::{HistoryPageLookup, parked_tab_snapshot_with};
use crate::closed::{ParkedGroup, ParkedTab, SplitShape};
use crate::groups::{self, TabGroup};
use crate::ids::TabId;
use crate::model::TabPin;
use crate::tabs::Tab;
use std::collections::HashMap;

pub fn pins_of(state: &BrowserState, profile_ids: &[ProfileId]) -> IndexMap<String, ParkedPins> {
    let mut pins = IndexMap::new();
    for profile in profile_ids {
        let mut tabs: Vec<ParkedTab> = Vec::new();
        let mut tab_ids: HashSet<String> = HashSet::new();
        let mut groups_out: Vec<ParkedGroup> = Vec::new();
        let mut group_ids: HashSet<String> = HashSet::new();
        let mut splits: Vec<SplitShape> = Vec::new();
        let mut history = state.history_of(profile).map(|h| HistoryPageLookup::new(h));

        for w in state.windows.values() {
            if w.kind != WindowKind::Main {
                continue;
            }
            let pinned_groups: Vec<&Arc<TabGroup>> = state
                .groups
                .values()
                .filter(|g| g.window_id == w.id && g.pinned && g.profile_id == *profile)
                .collect();
            let mut innermost: HashMap<&TabId, (usize, &TabGroup)> = HashMap::new();
            for group in &pinned_groups {
                let depth = groups::depth(&state.groups, group.id.as_str());
                for id in &group.tab_ids {
                    if innermost.get(id).is_none_or(|(best, _)| depth >= *best) {
                        innermost.insert(id, (depth, group));
                    }
                }
            }
            let own: Vec<&Arc<Tab>> = w
                .tab_ids
                .iter()
                .filter_map(|id| state.tabs.get(id))
                .filter(|t| t.profile_id == *profile)
                .filter(|t| t.is_pinned() || innermost.contains_key(&t.id))
                .collect();
            for tab in &own {
                let key = tab.pin_key().to_owned();
                if tab_ids.insert(key) {
                    let group_id = if tab.is_pinned() {
                        None
                    } else {
                        innermost.get(&tab.id).map(|(_, g)| g.pin_key().to_owned())
                    };
                    tabs.push(parked_tab_snapshot_with(
                        &state.settings,
                        history.as_mut(),
                        tab,
                        group_id,
                        false,
                    ));
                }
            }
            let pane_keys: HashMap<&TabId, &str> = own
                .iter()
                .filter(|t| t.pin.as_ref().is_none_or(TabPin::is_row))
                .map(|t| (&t.id, t.pin_key()))
                .collect();
            for v in state.splits.values().filter(|v| v.window_id == w.id) {
                let keys: Option<Vec<TabId>> = v
                    .tab_ids()
                    .iter()
                    .map(|t| pane_keys.get(t).map(|k| TabId::new(*k)))
                    .collect();
                if let Some(keys) = keys {
                    let shape = SplitShape::of(&v.with_pane_ids(&keys));
                    if !splits.contains(&shape) {
                        splits.push(shape);
                    }
                }
            }
            for g in &pinned_groups {
                let key = g.pin_key().to_owned();
                if group_ids.insert(key.clone()) {
                    groups_out.push(ParkedGroup {
                        id: key,
                        name: g.name.clone(),
                        icon: g.icon.clone(),
                        color: g.color,
                        collapsed: g.collapsed,
                        parent_id: g
                            .parent_id
                            .as_ref()
                            .and_then(|p| {
                                state.groups.get(p).filter(|x| {
                                    x.window_id == w.id && x.pinned && x.profile_id == *profile
                                })
                            })
                            .map(|p| p.pin_key().to_owned()),
                    });
                }
            }
        }

        if let Some(park) = state.persisted.parked_pins.get(profile) {
            for tab in &park.tabs {
                if tab_ids.insert(tab.id.clone()) {
                    let mut clean = tab.clone();
                    clean.restore_from = None;
                    tabs.push(clean);
                }
            }
            for g in &park.groups {
                if group_ids.insert(g.id.clone()) {
                    groups_out.push(g.clone());
                }
            }
            for shape in park.splits.iter().flatten() {
                if !splits.contains(shape) {
                    splits.push(shape.clone());
                }
            }
        }

        if !tabs.is_empty() || !groups_out.is_empty() {
            pins.insert(
                profile.as_str().to_owned(),
                ParkedPins {
                    tabs,
                    groups: groups_out,
                    splits: (!splits.is_empty()).then_some(splits),
                },
            );
        }
    }
    pins
}
