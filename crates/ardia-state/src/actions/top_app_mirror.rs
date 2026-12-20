use super::pin_mirror::{
    GroupSpec, Item, Section, TileReentry, is_top_app_item, section_of, tiles_sig, top_app_items,
    union, with_tile_changes,
};
use super::*;
use crate::closed::{ParkedPins, ParkedTab};

#[derive(Clone, Copy)]
pub(super) enum WindowRestore {
    Session,
    History,
}

#[derive(Clone)]
struct Member {
    window: Option<WindowId>,
    profile: ProfileId,
}

pub(crate) fn top_app_circles(s: &BrowserState) -> Vec<Vec<ProfileId>> {
    let mut groups: Vec<(String, Vec<ProfileId>)> = Vec::new();
    for id in s.profile_order.iter() {
        let Some(p) = s.profiles.get(id) else {
            continue;
        };
        let data = p.data_id.clone().unwrap_or_else(|| p.id.to_string());
        let at = match groups.iter().position(|(d, _)| *d == data) {
            Some(at) => at,
            None => {
                groups.push((data, Vec::new()));
                groups.len() - 1
            }
        };
        if p.share_top_apps {
            groups[at].1.push(p.id.clone());
        }
    }
    groups
        .into_iter()
        .map(|(_, ids)| ids)
        .filter(|ids| ids.len() > 1)
        .collect()
}

fn circle_key(ids: &[ProfileId]) -> String {
    let mut keys: Vec<&str> = ids.iter().map(ProfileId::as_str).collect();
    keys.sort_unstable();
    keys.join(",")
}

pub(crate) fn circles_key(s: &BrowserState) -> String {
    let mut keys: Vec<String> = top_app_circles(s).iter().map(|c| circle_key(c)).collect();
    keys.sort();
    keys.join("|")
}

fn top_app_sig(x: &Section) -> String {
    tiles_sig(&top_app_items(x))
}

pub(super) fn is_parked_tile(p: &ParkedTab) -> bool {
    p.group_id.is_none() && p.snapshot.pin != Some(TabPin::Row)
}

fn parked_tile_tab(p: &ParkedTab, profile: &ProfileId) -> Tab {
    let snap = &p.snapshot;
    let mut tab = Tab::new(
        TabId::from(p.id.as_str()),
        WindowId::from(""),
        profile.clone(),
        snap.url.clone(),
        snap.last_active_at.unwrap_or(0),
    );
    tab.title = snap.title.clone();
    tab.favicon = snap.favicon.clone();
    tab.pinned_favicon = snap.pinned_favicon.clone();
    tab.pin = Some(snap.pin.clone().unwrap_or(TabPin::TILE));
    tab.custom_title = snap.custom_title.clone();
    tab.custom_icon = snap.custom_icon.clone();
    tab.tile_letters = snap.tile_letters.clone();
    tab.reopen_at_pinned_url = snap.reopen_at_pinned_url;
    tab.pinned_url = crate::tabs::pins::pin_home_address(snap.pinned_url.as_deref(), &snap.url);
    tab.pin_key = Some(p.id.clone());
    tab
}

fn parked_section(s: &BrowserState, profile: &ProfileId) -> Section {
    let items = s
        .persisted
        .parked_pins
        .get(profile)
        .map(|park| {
            park.tabs
                .iter()
                .filter(|p| is_parked_tile(p))
                .map(|p| Item {
                    tab: Arc::new(parked_tile_tab(p, profile)),
                    group: None,
                })
                .collect()
        })
        .unwrap_or_default();
    Section {
        items,
        ..Section::default()
    }
}

fn profiles_of(s: &BrowserState, w: &BrowserWindow) -> HashSet<ProfileId> {
    w.tab_ids
        .iter()
        .filter_map(|id| s.tabs.get(id))
        .map(|t| t.profile_id.clone())
        .filter(|p| !p.is_incognito())
        .collect()
}

fn regular(w: Option<&Arc<BrowserWindow>>) -> Option<&Arc<BrowserWindow>> {
    w.filter(|w| w.kind == WindowKind::Main)
}

fn shown_anywhere(s: &BrowserState, profile: &ProfileId) -> bool {
    s.windows
        .values()
        .any(|w| w.kind == WindowKind::Main && profiles_of(s, w).contains(profile))
}

fn parked_entries(old: &[ParkedTab], tiles: &[Item], profile: &ProfileId) -> Vec<ParkedTab> {
    tiles
        .iter()
        .map(|item| {
            let tab = &item.tab;
            let id = tab.pin_key().to_owned();
            let home = super::pin_mirror::pin_home(tab).to_owned();
            let was = old.iter().find(|p| p.id == id && is_parked_tile(p));
            match was {
                Some(was)
                    if crate::tabs::pins::pin_home_address(
                        was.snapshot.pinned_url.as_deref(),
                        &was.snapshot.url,
                    )
                    .unwrap_or_default()
                        == home =>
                {
                    let mut kept = was.clone();
                    kept.snapshot.pin = tab.pin.clone();
                    kept.snapshot.custom_title = tab.custom_title.clone();
                    kept.snapshot.custom_icon = tab.custom_icon.clone();
                    kept.snapshot.tile_letters = tab.tile_letters.clone();
                    kept.snapshot.reopen_at_pinned_url = tab.reopen_at_pinned_url;
                    kept.snapshot.pinned_url = tab.pinned_url.clone();
                    kept.snapshot.pinned_favicon = tab.pinned_favicon.clone();
                    kept
                }
                _ => {
                    let mut snapshot = tab.snapshot();
                    snapshot.url = home;
                    snapshot.profile_id = profile.clone();
                    ParkedTab {
                        snapshot,
                        id,
                        group_id: None,
                        restore_from: None,
                    }
                }
            }
        })
        .collect()
}

impl Tx<'_> {
    pub(super) fn settle_pins(&mut self, prev: &BrowserState, moved: &HashSet<TabId>) {
        let restored = self.restore_shared_top_apps(prev);
        self.settle_pin_homes(prev);
        let authored = self.s.clone();
        self.mirror_pins(prev, moved);
        self.mirror_top_apps(prev, &authored, &restored);
    }

    fn restore_shared_top_apps(&mut self, prev: &BrowserState) -> Vec<ProfileId> {
        if self.window_restore.is_none() || self.s.persisted.parked_pins.is_empty() {
            return Vec::new();
        }
        let mut restored = Vec::new();
        let sharing = top_app_circles(self.s);
        let order = Arc::clone(&self.s.window_order);
        for window in order.iter().filter(|id| !prev.windows.contains_key(*id)) {
            let Some(w) = regular(self.s.windows.get(window)).cloned() else {
                continue;
            };
            let represented = profiles_of(self.s, &w);
            for profile in sharing
                .iter()
                .flatten()
                .filter(|p| represented.contains(*p))
            {
                let Some(pins) = self.s.persisted.parked_pins.get(profile) else {
                    continue;
                };
                if !pins.tabs.iter().any(is_parked_tile) {
                    continue;
                }
                if order.len() > 1 {
                    let live: HashSet<_> = self
                        .s
                        .windows
                        .values()
                        .filter(|other| other.kind == WindowKind::Main && &other.id != window)
                        .flat_map(|other| other.tab_ids.iter())
                        .filter_map(|id| self.s.tabs.get(id))
                        .filter(|tab| &tab.profile_id == profile && tab.is_pinned())
                        .map(|tab| tab.pin_key())
                        .collect();
                    Arc::make_mut(&mut self.s.persisted).parked_pins[profile]
                        .tabs
                        .retain(|tab| !is_parked_tile(tab) || !live.contains(tab.id.as_str()));
                }
                self.adopt_parked_pins(window, profile);
                if !w.active_tab_ids.contains_key(profile)
                    && let Some(restored_window) = self.window_mut(window)
                {
                    restored_window.active_tab_ids.shift_remove(profile);
                }
                restored.push(profile.clone());
            }
        }
        restored
    }

    fn park_tiles(&mut self, profile: &ProfileId, tiles: &[Item]) {
        let park = self
            .s
            .persisted
            .parked_pins
            .get(profile)
            .cloned()
            .unwrap_or(ParkedPins {
                tabs: Vec::new(),
                groups: Vec::new(),
                splits: None,
            });
        let entries = parked_entries(&park.tabs, tiles, profile);
        let ids: HashSet<String> = entries.iter().map(|p| p.id.clone()).collect();
        let rest: Vec<ParkedTab> = park
            .tabs
            .iter()
            .filter(|p| !is_parked_tile(p) && !ids.contains(&p.id))
            .cloned()
            .collect();
        let next = ParkedPins {
            tabs: entries.into_iter().chain(rest).collect(),
            ..park
        };
        Arc::make_mut(&mut self.s.persisted)
            .parked_pins
            .insert(profile.clone(), next);
        self.out.changes.note(Topics::PINS, false);
    }

    fn record_circles(&mut self, key: &str) {
        if self.s.persisted.top_apps_merged != key {
            Arc::make_mut(&mut self.s.persisted).top_apps_merged = key.to_owned();
            self.out.changes.note(Topics::PINS, false);
        }
    }

    fn mirror_top_apps(
        &mut self,
        prev: &BrowserState,
        authored: &BrowserState,
        restored: &[ProfileId],
    ) {
        let key = circles_key(self.s);
        let merged_before = self.s.persisted.top_apps_merged.clone();
        let recorded = key != merged_before;
        self.record_circles(&key);
        if key.is_empty() {
            return;
        }
        let parks_moved = self.s.persisted.parked_pins != prev.persisted.parked_pins;
        let writing = crate::sync_writes::writing_from_sync();
        let may_differ = super::pin_mirror::pins_may_differ(self.s, prev);
        if !recorded && !parks_moved && (writing || !may_differ) {
            return;
        }
        let circles = top_app_circles(self.s);
        let merged: Vec<HashSet<String>> = merged_before
            .split('|')
            .map(|k| k.split(',').map(str::to_owned).collect())
            .collect();
        let joining: HashSet<String> = circles
            .iter()
            .filter(|c| {
                !merged
                    .iter()
                    .any(|m| c.iter().all(|id| m.contains(id.as_str())))
            })
            .map(|c| circle_key(c))
            .collect();
        let kept = writing && parks_moved && self.keep_emptied_parks(prev, &circles);
        if joining.is_empty() && (kept || writing) {
            return;
        }
        if joining.is_empty() && !may_differ && !parks_moved {
            return;
        }
        let mut tally = MirrorTally::default();
        let mut order: Vec<WindowId> = Vec::new();
        let mut seen_windows: std::collections::HashSet<&WindowId> =
            std::collections::HashSet::new();
        for id in self.s.focus_order.iter().chain(self.s.window_order.iter()) {
            if regular(self.s.windows.get(id)).is_some() && seen_windows.insert(id) {
                order.push(id.clone());
            }
        }
        let had_place = |p: &ProfileId| shown_anywhere(prev, p);
        for circle in &circles {
            let turned_on = joining.contains(&circle_key(circle));
            if !turned_on && writing {
                continue;
            }
            let members: Vec<Member> = circle
                .iter()
                .flat_map(|p| {
                    let windows: Vec<Member> = order
                        .iter()
                        .filter(|w| {
                            self.s
                                .windows
                                .get(*w)
                                .is_some_and(|w| profiles_of(self.s, w).contains(p))
                        })
                        .map(|w| Member {
                            window: Some(w.clone()),
                            profile: p.clone(),
                        })
                        .collect();
                    if windows.is_empty() {
                        vec![Member {
                            window: None,
                            profile: p.clone(),
                        }]
                    } else {
                        windows
                    }
                })
                .collect();
            if members.len() < 2 {
                continue;
            }
            let section_now = |s: &BrowserState, m: &Member| match &m.window {
                Some(w) => s
                    .windows
                    .get(w)
                    .map(|win| section_of(s, win, &m.profile))
                    .unwrap_or_default(),
                None => parked_section(s, &m.profile),
            };
            let sections: Vec<Section> = members.iter().map(|m| section_now(self.s, m)).collect();
            let sigs: Vec<String> = sections.iter().map(top_app_sig).collect();
            if sigs.iter().all(|s| *s == sigs[0]) {
                continue;
            }
            let previous: Vec<Option<Section>> = members
                .iter()
                .map(|member| {
                    if let Some(win) = member
                        .window
                        .as_ref()
                        .and_then(|w| regular(prev.windows.get(w)))
                        .filter(|w| profiles_of(prev, w).contains(&member.profile))
                    {
                        return Some(section_of(prev, win, &member.profile));
                    }
                    (!had_place(&member.profile)
                        && prev.persisted.parked_pins.contains_key(&member.profile))
                    .then(|| parked_section(prev, &member.profile))
                })
                .collect();
            let old: Vec<_> = previous
                .iter()
                .enumerate()
                .filter_map(|(i, section)| section.as_ref().map(|_| i))
                .collect();
            let mut edits = old.iter().copied().filter_map(|i| {
                let before = top_app_items(previous[i].as_ref()?);
                let after = top_app_items(&section_now(authored, &members[i]));
                (tiles_sig(&before) != tiles_sig(&after)).then_some((i, before, after))
            });
            let edit = if turned_on {
                None
            } else {
                edits
                    .clone()
                    .find(|(_, before, after)| {
                        let present: HashSet<_> =
                            after.iter().map(|item| item.tab.pin_key()).collect();
                        before
                            .iter()
                            .any(|item| !present.contains(item.tab.pin_key()))
                    })
                    .or_else(|| edits.next())
            };
            let source = edit.as_ref().map(|(i, _, _)| *i);
            let in_restored_window = |m: &Member| {
                m.window
                    .as_ref()
                    .is_some_and(|w| !prev.windows.contains_key(w))
            };
            let restore = self.window_restore.filter(|mode| {
                circle.iter().any(|p| restored.contains(p))
                    || (matches!(mode, WindowRestore::History)
                        && members.iter().any(in_restored_window))
            });
            let receives = |i: usize| {
                source.is_some()
                    || turned_on
                    || match restore {
                        Some(WindowRestore::Session) => {
                            members[i].window.is_some() && sigs[i].is_empty()
                        }
                        Some(WindowRestore::History) => false,
                        None => !old.is_empty() && !old.contains(&i),
                    }
            };
            let merged_items: Vec<Item> = if source.is_some() {
                Vec::new()
            } else {
                let picked: Vec<usize> = if old.is_empty() {
                    (0..members.len()).collect()
                } else {
                    old.clone()
                };
                let parts: Vec<Section> = picked
                    .iter()
                    .map(|i| Section {
                        items: top_app_items(&sections[*i]),
                        groups: sections[*i].groups.clone(),
                        own: sections[*i].own.clone(),
                        duplicate: false,
                        splits: None,
                    })
                    .collect();
                top_app_items(&union(&parts, true))
            };
            for (i, member) in members.iter().enumerate() {
                if Some(i) == source || !receives(i) {
                    continue;
                }
                let mut blocked: HashSet<String> = sections[i]
                    .items
                    .iter()
                    .filter(|x| !is_top_app_item(x))
                    .map(|x| x.tab.pin_key().to_owned())
                    .collect();
                if member.window.is_none()
                    && let Some(park) = self.s.persisted.parked_pins.get(&member.profile)
                {
                    for e in park.tabs.iter().filter(|e| !is_parked_tile(e)) {
                        blocked.insert(e.id.clone());
                    }
                }
                let own = top_app_items(&sections[i]);
                let tiles: Vec<Item> = if let Some((_, before, after)) = &edit {
                    with_tile_changes(&own, before, after, &blocked, TileReentry::KeepDetails)
                } else {
                    merged_items
                        .iter()
                        .filter(|x| !blocked.contains(x.tab.pin_key()))
                        .cloned()
                        .collect()
                };
                if tiles_sig(&tiles) == sigs[i] {
                    continue;
                }
                let Some(window) = member.window.clone() else {
                    tally.copied(circle, &member.profile, &own, &tiles);
                    self.park_tiles(&member.profile, &tiles);
                    continue;
                };
                let Some(w) = self.s.windows.get(&window).cloned() else {
                    continue;
                };
                let section = section_of(self.s, &w, &member.profile);
                tally.copied(circle, &member.profile, &own, &tiles);
                let items: Vec<Item> = section
                    .items
                    .iter()
                    .filter(|x| !is_top_app_item(x))
                    .cloned()
                    .chain(tiles.into_iter().map(|t| Item {
                        tab: Arc::new(Tab {
                            profile_id: member.profile.clone(),
                            ..(*t.tab).clone()
                        }),
                        group: None,
                    }))
                    .collect();
                let groups: IndexMap<String, GroupSpec> = section.groups;
                let spec = Section {
                    items,
                    groups,
                    own: section.own,
                    duplicate: false,
                    splits: None,
                };
                self.conform(&window, &member.profile, &spec);
            }
        }
        tally.report(circles.len(), joining.len(), writing);
    }

    fn keep_emptied_parks(&mut self, prev: &BrowserState, circles: &[Vec<ProfileId>]) -> bool {
        let emptied: Vec<ProfileId> = circles
            .iter()
            .flatten()
            .filter(|p| {
                prev.persisted.parked_pins.contains_key(*p)
                    && !self.s.persisted.parked_pins.contains_key(*p)
                    && !shown_anywhere(self.s, p)
            })
            .cloned()
            .collect();
        if emptied.is_empty() {
            return false;
        }
        let persisted = Arc::make_mut(&mut self.s.persisted);
        for p in emptied {
            persisted.parked_pins.insert(
                p,
                ParkedPins {
                    tabs: Vec::new(),
                    groups: Vec::new(),
                    splits: None,
                },
            );
        }
        self.out.changes.note(Topics::PINS, false);
        true
    }
}

#[derive(Default)]
struct MirrorTally {
    profiles: HashSet<ProfileId>,
    circles: HashSet<String>,
    tiles: usize,
    removed: usize,
}

impl MirrorTally {
    fn copied(&mut self, circle: &[ProfileId], profile: &ProfileId, own: &[Item], tiles: &[Item]) {
        self.circles.insert(circle_key(circle));
        if !self.profiles.insert(profile.clone()) {
            return;
        }
        let had: HashSet<&str> = own.iter().map(|x| x.tab.pin_key()).collect();
        let has: HashSet<&str> = tiles.iter().map(|x| x.tab.pin_key()).collect();
        self.tiles += has.difference(&had).count();
        self.removed += had.difference(&has).count();
    }

    fn report(&self, circles: usize, joining: usize, writing: bool) {
        if self.profiles.is_empty() {
            return;
        }
        let mut props = serde_json::Map::new();
        props.insert("circles".into(), serde_json::json!(circles));
        props.insert("joining_circles".into(), serde_json::json!(joining));
        props.insert(
            "circles_changed".into(),
            serde_json::json!(self.circles.len()),
        );
        props.insert(
            "profiles_changed".into(),
            serde_json::json!(self.profiles.len()),
        );
        props.insert("tiles".into(), serde_json::json!(self.tiles));
        props.insert("tiles_removed".into(), serde_json::json!(self.removed));
        props.insert(
            "from_sync".into(),
            serde_json::json!(writing || crate::sync_writes::sharing_started_by_sync()),
        );
        crate::telemetry_hooks::note_top_apps_sharing("top_apps_mirrored", props);
    }
}
