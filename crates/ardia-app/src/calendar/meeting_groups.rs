use ardia_state::Action;

use super::{CLEANUP_IDLE_MS, CalendarEvent, CalendarHub, MEETING_FALLBACK_TITLE};
use crate::live::now_ms;

impl CalendarHub {
    pub(super) fn group_call(
        &self,
        tab_id: &ardia_state::TabId,
        event: Option<&CalendarEvent>,
        companions: &[ardia_state::TabId],
    ) -> Option<ardia_state::GroupId> {
        let store = self.store.as_ref()?;
        let state = store.snapshot();
        let tab = state.tab(tab_id.as_str())?;
        let (_, key) = ardia_ui::live::meeting_of(&tab.url)?;
        if !state.settings.auto_group_meeting_tabs
            || tab.pin.is_some()
            || tab.live.peek
            || state.split_of(tab.id.as_str()).is_some()
        {
            return None;
        }
        let live = self.live.snapshot();
        if let Some(group) = state.group_of(tab_id.as_str()) {
            return live
                .meeting_groups
                .contains_key(group.id.as_str())
                .then(|| group.id.clone());
        }
        let found = event.cloned().or_else(|| {
            let events = self.view().events.clone();
            ardia_ui::live::event_for_call(&events, &tab.url, now_ms())
        });
        let same = live.meeting_groups.values().find(|m| {
            let Some(group) = state.group(m.group_id.as_str()) else {
                return false;
            };
            let same_call = state
                .tab(m.call_tab_id.as_str())
                .and_then(|t| ardia_ui::live::meeting_of(&t.url))
                .is_some_and(|(_, k)| k == key);
            group.window_id == tab.window_id
                && group.profile_id == tab.profile_id
                && m.ended_at.is_none()
                && (m.occurrence.is_some()
                    && m.occurrence == found.as_ref().map(|e| e.occurrence.clone())
                    || same_call)
        });
        let window = state.window(tab.window_id.as_str())?;
        let mut members = vec![tab_id.clone()];
        members.extend(
            window
                .tab_ids
                .iter()
                .filter(|id| *id != tab_id)
                .filter_map(|id| state.tab(id.as_str()))
                .filter(|other| {
                    other.profile_id == tab.profile_id
                        && other.pin.is_none()
                        && !other.live.peek
                        && (companions.contains(&other.id)
                            || ardia_ui::live::meeting_of(&other.url)
                                .is_some_and(|(_, other_key)| other_key == key))
                        && state.group_of(other.id.as_str()).is_none()
                        && state.split_of(other.id.as_str()).is_none()
                })
                .map(|other| other.id.clone()),
        );
        if let Some(same) = same {
            let group = ardia_state::GroupId::new(&same.group_id);
            store
                .dispatch(Action::AddToGroup {
                    group: group.clone(),
                    tabs: members,
                })
                .ok()?;
            return Some(group);
        }
        if members.len() < 2 {
            return None;
        }
        let title = found
            .as_ref()
            .map(|e| e.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| MEETING_FALLBACK_TITLE.into());
        let group = store
            .dispatch(Action::CreateGroup {
                tabs: members,
                name: title.clone(),
            })
            .ok()?
            .group?;
        let _ = store.dispatch(Action::UpdateGroup {
            group: group.clone(),
            patch: ardia_state::GroupPatch {
                auto_ungroup: Some(true),
                ..ardia_state::GroupPatch::default()
            },
        });
        ardia_telemetry::counts::count("meeting_tab_groups_created");
        self.live.update(true, |s| {
            s.set_meeting_group(
                Some(ardia_state::live::MeetingGroup {
                    group_id: group.as_str().to_owned(),
                    call_tab_id: tab_id.as_str().to_owned(),
                    occurrence: found.as_ref().map(|e| e.occurrence.clone()),
                    title,
                    start: found.as_ref().map(|e| e.start),
                    end: found.as_ref().map(|e| e.end),
                    ended_at: None,
                }),
                None,
            )
        });
        self.wake_loop();
        Some(group)
    }

    pub fn needs_meeting_tick(&self) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        if !self.live.snapshot().meeting_groups.is_empty() {
            return true;
        }
        let state = store.snapshot();
        if !state.settings.auto_group_meeting_tabs {
            return false;
        }
        state.tabs.values().any(|t| {
            t.pin.is_none()
                && state.group_of(t.id.as_str()).is_none()
                && ardia_ui::live::meeting_of(&t.url).is_some()
        })
    }

    pub fn tick_meetings(&self, now: i64) {
        let Some(store) = &self.store else {
            return;
        };
        let state = store.snapshot();
        if state.settings.auto_group_meeting_tabs {
            let calls: Vec<ardia_state::TabId> = state
                .tabs
                .values()
                .filter(|t| {
                    t.pin.is_none()
                        && state.group_of(t.id.as_str()).is_none()
                        && ardia_ui::live::meeting_of(&t.url).is_some()
                })
                .map(|t| t.id.clone())
                .collect();
            for call in calls {
                let known = self
                    .live
                    .snapshot()
                    .meeting_groups
                    .values()
                    .any(|m| m.call_tab_id == call.as_str());
                if !known {
                    self.group_call(&call, None, &[]);
                }
            }
        }
        let state = store.snapshot();
        let live = self.live.snapshot();
        for m in live.meeting_groups.values() {
            let Some(group) = state.group(m.group_id.as_str()) else {
                self.live
                    .update(true, |s| s.set_meeting_group(None, Some(&m.group_id)));
                continue;
            };
            if group.tab_ids.len() < 2 && !group.pinned {
                self.live
                    .update(true, |s| s.set_meeting_group(None, Some(&m.group_id)));
                let _ = store.dispatch(Action::Ungroup {
                    group: group.id.clone(),
                });
                continue;
            }
            if m.ended_at.is_none() {
                let left_call = state
                    .tab(m.call_tab_id.as_str())
                    .is_none_or(|t| ardia_ui::live::meeting_of(&t.url).is_none());
                if m.end.is_some_and(|end| now >= end) || (m.end.is_none() && left_call) {
                    let mut ended = m.clone();
                    ended.ended_at = Some(now);
                    self.live
                        .update(true, |s| s.set_meeting_group(Some(ended), None));
                }
                continue;
            }
            let active = state
                .active_tab(group.window_id.as_str())
                .map(|t| t.id.clone());
            let busy = group.tab_ids.iter().any(|id| {
                Some(id) == active.as_ref()
                    || state.tab(id.as_str()).is_some_and(|t| t.live.audible)
            });
            let last_use = group
                .tab_ids
                .iter()
                .filter_map(|id| state.tab(id.as_str()).map(|t| t.last_active_at))
                .fold(m.ended_at.unwrap_or(0), i64::max);
            if !busy && now - last_use >= CLEANUP_IDLE_MS {
                self.live
                    .update(true, |s| s.set_meeting_group(None, Some(&m.group_id)));
                let _ = store.dispatch(Action::CloseGroup {
                    group: group.id.clone(),
                });
            }
        }
    }
}
