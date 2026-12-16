use std::collections::HashMap;
use std::time::Duration;

use ardia_engine::{EngineError, EngineTabId, ServiceEvent, TabInfo};
use ardia_state::groups::GroupColor;
use ardia_state::{Action, BrowserState, GroupId, GroupPatch, ProfileId, TabId, WindowId};
use serde::Deserialize;

use crate::coordinator::AppCoordinator;
use crate::maps::BiMap;
use crate::reconcile::{canonical_profile_folder, chromium_profile_folder};

#[derive(Default)]
pub(crate) struct ChromiumGroups {
    pub(crate) sessions: BiMap<TabId, i32>,
    watching: bool,
    strips: HashMap<StripKey, Seen>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct StripKey {
    window: i32,
    folder: String,
    private: bool,
}

#[derive(Deserialize)]
struct Strip {
    tabs: Vec<StripTab>,
    groups: Vec<Visuals>,
}

#[derive(Deserialize)]
struct StripTab {
    tab: i32,
    group: Option<String>,
    pinned: bool,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Visuals {
    id: String,
    title: String,
    color: GroupColor,
    collapsed: bool,
}

#[derive(Default)]
struct Seen {
    groups: Vec<Group>,
    pending: Option<Strip>,
}

struct Group {
    window: WindowId,
    profile: ProfileId,
    visuals: Visuals,
    members: Vec<TabId>,
    split_retained: Vec<TabId>,
    before: Option<TabId>,
    whole_strip: bool,
}

impl Group {
    fn matches(&self, other: &Self) -> bool {
        self.window == other.window
            && self.profile == other.profile
            && self.visuals.id == other.visuals.id
    }

    fn synced_as(&self, other: &Self) -> bool {
        self.matches(other)
            && self.visuals == other.visuals
            && self.members == other.members
            && self.before == other.before
            && self.whole_strip == other.whole_strip
    }
}

impl Strip {
    fn resolve(
        &self,
        key: &StripKey,
        state: &BrowserState,
        sessions: &BiMap<TabId, i32>,
    ) -> (Vec<Group>, bool) {
        let mut pending = false;
        let mut groups = Vec::<Group>::new();
        let mut next = HashMap::new();
        let mut positions = HashMap::new();
        let visuals: HashMap<_, _> = self.groups.iter().map(|g| (g.id.as_str(), g)).collect();
        for row in self.tabs.iter().rev().filter(|row| !row.pinned) {
            let Some(id) = sessions.by_right(&row.tab) else {
                pending |= row.group.is_some() && row.tab > 0;
                continue;
            };
            let Some(tab) = state.tab(id.as_str()) else {
                continue;
            };
            let profile = &tab.profile_id;
            if tab.live.peek
                || tab.pin.is_some()
                || profile.is_incognito() != key.private
                || canonical_profile_folder(state, &profile.suggestion_source()) != key.folder
                || state.group_of(id.as_str()).is_some_and(|g| g.pinned)
            {
                continue;
            }
            let owner = (&tab.window_id, profile);
            let before = next.insert(owner, id.clone());
            let Some(token) = row.group.as_deref().filter(|token| !token.is_empty()) else {
                continue;
            };
            let Some(&visuals) = visuals.get(token) else {
                continue;
            };
            let index = positions.entry((owner, token)).or_insert_with(|| {
                groups.push(Group {
                    window: tab.window_id.clone(),
                    profile: profile.clone(),
                    visuals: visuals.clone(),
                    members: Vec::new(),
                    split_retained: Vec::new(),
                    before,
                    whole_strip: false,
                });
                groups.len() - 1
            });
            groups[*index].members.push(id.clone());
        }
        for group in &mut groups {
            group.members.reverse();
            group.whole_strip = group.before.is_none()
                && next.get(&(&group.window, &group.profile)) == group.members.first();
        }
        (groups, pending)
    }
}

impl AppCoordinator {
    pub(crate) fn watch_chromium_groups(&self, profile: &ProfileId) {
        self.start_chromium_group_watch(profile.clone(), 0);
    }

    fn start_chromium_group_watch(&self, profile: ProfileId, attempt: usize) {
        if profile.is_incognito() || self.bridge.lock().chromium_groups.watching {
            return;
        }
        let Some(engine) = self.engine() else { return };
        let path = self.service_profile_dir(&profile);
        let reply = match path {
            Some(path) => {
                if std::mem::replace(&mut self.bridge.lock().chromium_groups.watching, true) {
                    return;
                }
                Some(engine.call_service("ac_tabs_watch", &path, "{}"))
            }
            None => None,
        };
        let weak = self.weak();
        let clock = self.clock();
        self.spawn(async move {
            if let Some(reply) = reply {
                let problem = match reply.await {
                    Ok(_) => return,
                    Err(problem) => problem,
                };
                if let Some(app) = weak.upgrade() {
                    app.bridge.lock().chromium_groups.watching = false;
                }
                log::debug!("couldn't watch Chromium tab groups: {problem}");
                if engine_lacks_service(&problem) {
                    return;
                }
            }
            let Some(&delay) = WATCH_RETRIES.get(attempt) else {
                return;
            };
            if clock.sleep("chromium-group-watch", delay).await.is_err() {
                return;
            }
            if let Some(app) = weak.upgrade() {
                app.start_chromium_group_watch(profile, attempt + 1);
            }
        });
    }

    pub(crate) fn note_inserted_group_tab(&self, tab: &TabId, engine_tab: EngineTabId) {
        let known = self
            .bridge
            .lock()
            .chromium_groups
            .sessions
            .by_left(tab)
            .is_some();
        if !known
            && let Some(info) = self
                .engine()
                .and_then(|engine| engine.tab_info(engine_tab).ok())
        {
            self.note_group_tab(tab, &info);
        }
    }

    pub(crate) fn note_group_tab(&self, tab: &TabId, info: &TabInfo) {
        if info.tab_id <= 0 || info.closed {
            return;
        }
        let waiting = {
            let mut bridge = self.bridge.lock();
            let groups = &mut bridge.chromium_groups;
            if groups.sessions.by_left(tab) == Some(&info.tab_id) {
                return;
            }
            groups.sessions.insert(tab.clone(), info.tab_id);
            groups.strips.iter_mut().find_map(|(key, seen)| {
                seen.pending
                    .take_if(|strip| {
                        strip
                            .tabs
                            .iter()
                            .any(|row| row.tab == info.tab_id && row.group.is_some())
                    })
                    .map(|strip| (key.clone(), strip))
            })
        };
        if let Some((key, strip)) = waiting {
            self.apply_strip(key, strip);
        }
    }

    pub(crate) fn chromium_strip_changed(&self, event: ServiceEvent) {
        let Some(window) = event.payload["window"]
            .as_i64()
            .and_then(|id| i32::try_from(id).ok())
        else {
            return;
        };
        let key = StripKey {
            window,
            folder: chromium_profile_folder(crate::history_sync::event_profile_folder(&event)),
            private: event.off_the_record,
        };
        if event.payload["closed"] == true {
            self.bridge.lock().chromium_groups.strips.remove(&key);
            return;
        }
        if event.payload["groups"]
            .as_array()
            .is_some_and(Vec::is_empty)
            && !self.bridge.lock().chromium_groups.strips.contains_key(&key)
        {
            return;
        }
        if let Ok(strip) = serde_json::from_value(event.payload) {
            self.apply_strip(key, strip);
        }
    }

    fn apply_strip(&self, key: StripKey, strip: Strip) {
        let state = self.store().snapshot();
        let (mut groups, pending, previous) = {
            let mut bridge = self.bridge.lock();
            let sync = &mut bridge.chromium_groups;
            let (groups, pending) = strip.resolve(&key, &state, &sync.sessions);
            let mut previous = sync.strips.remove(&key).unwrap_or_default();
            for group in &mut previous.groups {
                let sessions = &sync.sessions;
                group.members.retain(|id| sessions.by_left(id).is_some());
                group
                    .split_retained
                    .retain(|id| sessions.by_left(id).is_some());
            }
            (groups, pending, previous.groups)
        };
        for old in &previous {
            let current = groups.iter().find(|g| g.matches(old));
            if old.split_retained.is_empty() && current.is_some_and(|g| g.members == old.members) {
                continue;
            }
            let leaving: Vec<_> = old
                .members
                .iter()
                .chain(&old.split_retained)
                .filter(|id| {
                    current.is_none_or(|g| !g.members.contains(id))
                        && current.is_none_or(|g| !split_partly_named(&state, id, &g.members))
                        && state.group_of(id.as_str()).is_some_and(|g| {
                            g.window_id == old.window
                                && g.profile_id == old.profile
                                && !g.pinned
                                && g.chromium_group_id() == Some(&old.visuals.id)
                        })
                })
                .cloned()
                .collect();
            if !leaving.is_empty() {
                self.dispatch_quietly(Action::RemoveFromGroups { tabs: leaving });
            }
        }
        for group in &mut groups {
            let old = previous.iter().find(|g| g.matches(group));
            match old {
                Some(old) if old.synced_as(group) => {
                    let now = self.store().snapshot();
                    group.split_retained = old
                        .split_retained
                        .iter()
                        .filter(|id| {
                            now.group_of(id.as_str()).is_some_and(|g| {
                                g.window_id == group.window
                                    && g.chromium_group_id() == Some(&group.visuals.id)
                            })
                        })
                        .cloned()
                        .collect();
                }
                _ => (group.members, group.split_retained) = self.apply_chromium_group(group, old),
            }
        }
        if pending || !groups.is_empty() {
            self.bridge.lock().chromium_groups.strips.insert(
                key,
                Seen {
                    groups,
                    pending: pending.then_some(strip),
                },
            );
        }
    }

    fn apply_chromium_group(&self, group: &Group, old: Option<&Group>) -> (Vec<TabId>, Vec<TabId>) {
        let state = self.store().snapshot();
        let visuals = &group.visuals;
        let existing = state.groups.values().find(|g| {
            g.window_id == group.window
                && g.profile_id == group.profile
                && g.chromium_group_id() == Some(&visuals.id)
        });
        let mut members = Vec::with_capacity(group.members.len());
        let mut joining = Vec::new();
        for id in &group.members {
            if !split_named(&state, id, &group.members) {
                continue;
            }
            match state.group_of(id.as_str()) {
                Some(g) if existing.is_none_or(|e| e.id != g.id) => continue,
                None if existing.is_some() => joining.push(id.clone()),
                _ => {}
            }
            members.push(id.clone());
        }
        if members.is_empty() && existing.is_none() {
            return Default::default();
        }
        let group_id = if let Some(existing) = existing {
            if existing.pinned {
                return Default::default();
            }
            if !joining.is_empty() {
                self.dispatch_quietly(Action::AddToGroup {
                    group: existing.id.clone(),
                    tabs: joining,
                });
            }
            existing.id.clone()
        } else {
            let Some(id) = self
                .dispatch_quietly(Action::CreateGroup {
                    tabs: members.clone(),
                    name: visuals.title.clone(),
                })
                .and_then(|out| out.group)
            else {
                return Default::default();
            };
            id
        };
        let last = old.filter(|_| existing.is_some()).map(|g| &g.visuals);
        if last != Some(visuals) {
            self.dispatch_quietly(Action::UpdateGroup {
                group: group_id.clone(),
                patch: GroupPatch {
                    chromium_group_id: existing.is_none().then(|| visuals.id.clone()),
                    name: last
                        .is_none_or(|v| v.title != visuals.title)
                        .then(|| visuals.title.clone()),
                    color: last
                        .is_none_or(|v| v.color != visuals.color)
                        .then_some(Some(visuals.color)),
                    collapsed: last
                        .is_none_or(|v| v.collapsed != visuals.collapsed)
                        .then_some(visuals.collapsed),
                    ..GroupPatch::default()
                },
            });
        }
        if old.is_none_or(|g| g.before != group.before || g.members != group.members)
            && let Some(window) = self.store().snapshot().window(group.window.as_str())
        {
            let before = if group.whole_strip {
                window
                    .tab_ids
                    .iter()
                    .skip_while(|id| !members.contains(id))
                    .find(|id| !members.contains(id))
            } else {
                group.before.as_ref()
            };
            if !in_position(&window.tab_ids, &members, before) {
                self.dispatch_quietly(Action::MoveTabs {
                    tabs: members,
                    window: group.window.clone(),
                    before: before.cloned(),
                });
            }
        }
        let after = self.store().snapshot();
        let synced = in_group(&after, group.members.iter(), &group_id);
        let earlier = old
            .iter()
            .flat_map(|g| g.members.iter().chain(&g.split_retained));
        let mut split_retained = in_group(&after, earlier, &group_id);
        split_retained.retain(|id| !synced.contains(id));
        (synced, split_retained)
    }
}

const WATCH_RETRIES: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(16),
];

fn engine_lacks_service(problem: &EngineError) -> bool {
    match problem {
        EngineError::MissingService(_) => true,
        EngineError::Service { message, .. } => message == "unknown engine service",
        _ => false,
    }
}

fn in_group<'a>(
    state: &BrowserState,
    named: impl Iterator<Item = &'a TabId>,
    group: &GroupId,
) -> Vec<TabId> {
    let mut members = Vec::new();
    for id in named {
        if !members.contains(id) && state.group_of(id.as_str()).is_some_and(|g| &g.id == group) {
            members.push(id.clone());
        }
    }
    members
}

fn split_named(state: &BrowserState, tab: &TabId, named: &[TabId]) -> bool {
    state
        .split_of(tab.as_str())
        .is_none_or(|split| split.tab_ids().iter().all(|pane| named.contains(pane)))
}

fn split_partly_named(state: &BrowserState, tab: &TabId, named: &[TabId]) -> bool {
    state
        .split_of(tab.as_str())
        .is_some_and(|split| split.tab_ids().iter().any(|pane| named.contains(pane)))
}

fn in_position(order: &[TabId], members: &[TabId], before: Option<&TabId>) -> bool {
    let end = before
        .and_then(|id| order.iter().position(|t| t == id))
        .unwrap_or(order.len());
    order[..end].ends_with(members)
}
