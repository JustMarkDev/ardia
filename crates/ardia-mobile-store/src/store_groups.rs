use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

use crate::tab_groups::{
    self, GroupsData, MOST_GROUP_TABS, MOST_GROUPS, StoredGroup, TabGroup, TidyOutcome, TidyTab,
    clean_name, default_name, plan_tidy,
};
use crate::{Store, StoreError, StoreResult, TabAction, check_id, ids};

struct LiveTab {
    id: String,
    url: String,
    is_private: bool,
}

fn checked_ids(tab_ids: &[String], live: usize) -> StoreResult<()> {
    if tab_ids.len() > MOST_GROUP_TABS.max(live) {
        return Err(StoreError::Invalid("tab ids"));
    }
    tab_ids.iter().try_for_each(|id| check_id(id))
}

impl Store {
    fn live_tabs(&self) -> Vec<LiveTab> {
        let data = self.tabs.read();
        data.open
            .iter()
            .chain(data.privates.iter())
            .map(|tab| LiveTab {
                id: tab.id.clone(),
                url: tab.url.clone(),
                is_private: tab.is_private,
            })
            .collect()
    }

    fn chosen<'a>(live: &'a [LiveTab], tab_ids: &[String]) -> Vec<&'a LiveTab> {
        let by_id: HashMap<&str, &LiveTab> =
            live.iter().map(|tab| (tab.id.as_str(), tab)).collect();
        let mut seen = HashSet::new();
        tab_ids
            .iter()
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|id| by_id.get(id.as_str()).copied())
            .collect()
    }

    fn live_ids(live: &[LiveTab]) -> HashSet<&str> {
        live.iter().map(|tab| tab.id.as_str()).collect()
    }

    fn view_of(live: &[LiveTab], groups: &GroupsData) -> Vec<TabGroup> {
        let order: Vec<(&str, bool)> = live
            .iter()
            .map(|tab| (tab.id.as_str(), tab.is_private))
            .collect();
        groups.view(&order)
    }

    fn save_groups(
        &self,
        groups: &mut GroupsData,
        live: &[LiveTab],
        touched: &[String],
    ) -> StoreResult<()> {
        let live_ids = Self::live_ids(live);
        let mut touched: HashSet<String> = touched.iter().cloned().collect();
        let removed = groups.prune(&live_ids, &mut touched);
        let kept: Vec<StoredGroup> = groups
            .groups
            .iter()
            .filter(|g| !g.is_private && touched.contains(&g.id))
            .cloned()
            .collect();
        self.groups_revision.fetch_add(1, Ordering::AcqRel);
        if kept.is_empty() && removed.is_empty() {
            return Ok(());
        }
        self.db.writer().enqueue(move |tx| {
            for id in &removed {
                tab_groups::delete_group(tx, id)?;
            }
            for group in &kept {
                tab_groups::write_group(tx, group)?;
            }
            Ok(())
        })
    }

    pub fn forget_session(&self, now: i64) -> StoreResult<()> {
        let tabs = self.apply(TabAction::ForgetAll, now).map(|_| ());
        let groups = {
            let mut groups = self.groups.write();
            let live = self.live_tabs();
            self.save_groups(&mut groups, &live, &[])
        };
        let history = self.clear_history().map(|_| ());
        let saved = self.flush();
        tabs.and(groups).and(history).and(saved)
    }

    #[must_use]
    pub fn groups_revision(&self) -> u64 {
        self.groups_revision.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn tab_groups(&self) -> Vec<TabGroup> {
        let groups = self.groups.read();
        let live = self.live_tabs();
        Self::view_of(&live, &groups)
    }

    fn group_view(live: &[LiveTab], groups: &GroupsData, id: &str) -> StoreResult<TabGroup> {
        Self::view_of(live, groups)
            .into_iter()
            .find(|g| g.id == id)
            .ok_or(StoreError::Invalid("group"))
    }

    pub fn create_tab_group(
        &self,
        name: &str,
        tab_ids: &[String],
        now: i64,
    ) -> StoreResult<TabGroup> {
        let mut groups = self.groups.write();
        let live = self.live_tabs();
        checked_ids(tab_ids, live.len())?;
        let chosen = Self::chosen(&live, tab_ids);
        let first = chosen.first().ok_or(StoreError::Invalid("tab ids"))?;
        let is_private = first.is_private;
        let members: Vec<String> = chosen
            .iter()
            .filter(|tab| tab.is_private == is_private)
            .map(|tab| tab.id.clone())
            .collect();
        let cleaned = clean_name(name);
        let name = if cleaned.is_empty() {
            default_name(Some(&first.url))
        } else {
            cleaned
        };
        if groups.live_count(&Self::live_ids(&live)) >= MOST_GROUPS {
            return Err(StoreError::Invalid("groups"));
        }
        let leaving: HashSet<&str> = members.iter().map(String::as_str).collect();
        let mut touched = groups.detach(&leaving);
        let id = ids::new_id();
        groups.groups.push(StoredGroup {
            id: id.clone(),
            name,
            collapsed: false,
            is_private,
            site: None,
            created_ms: now,
            members,
        });
        touched.push(id.clone());
        self.save_groups(&mut groups, &live, &touched)?;
        Self::group_view(&live, &groups, &id)
    }

    pub fn rename_tab_group(&self, id: &str, name: &str) -> StoreResult<bool> {
        check_id(id)?;
        let name = clean_name(name);
        if name.is_empty() {
            return Err(StoreError::Invalid("name"));
        }
        let mut groups = self.groups.write();
        let live = self.live_tabs();
        let Some(group) = groups.find_mut(id) else {
            return Ok(false);
        };
        if group.name == name {
            return Ok(false);
        }
        group.name = name;
        group.site = None;
        self.save_groups(&mut groups, &live, &[id.to_owned()])?;
        Ok(true)
    }

    pub fn set_tab_group_collapsed(&self, id: &str, collapsed: bool) -> StoreResult<bool> {
        check_id(id)?;
        let mut groups = self.groups.write();
        let live = self.live_tabs();
        let Some(group) = groups.find_mut(id) else {
            return Ok(false);
        };
        if group.collapsed == collapsed {
            return Ok(false);
        }
        group.collapsed = collapsed;
        self.save_groups(&mut groups, &live, &[id.to_owned()])?;
        Ok(true)
    }

    pub fn add_to_tab_group(&self, id: &str, tab_ids: &[String]) -> StoreResult<bool> {
        check_id(id)?;
        let mut groups = self.groups.write();
        let live = self.live_tabs();
        checked_ids(tab_ids, live.len())?;
        let Some(group) = groups.find(id) else {
            return Ok(false);
        };
        let is_private = group.is_private;
        let joining: Vec<String> = Self::chosen(&live, tab_ids)
            .into_iter()
            .filter(|tab| tab.is_private == is_private && !group.members.contains(&tab.id))
            .map(|tab| tab.id.clone())
            .collect();
        if joining.is_empty() {
            return Ok(false);
        }
        let leaving: HashSet<&str> = joining.iter().map(String::as_str).collect();
        let mut touched = groups.detach(&leaving);
        if let Some(group) = groups.find_mut(id) {
            group.members.extend(joining.iter().cloned());
        }
        touched.push(id.to_owned());
        self.save_groups(&mut groups, &live, &touched)?;
        Ok(true)
    }

    pub fn remove_from_tab_groups(&self, tab_ids: &[String]) -> StoreResult<bool> {
        let mut groups = self.groups.write();
        let live = self.live_tabs();
        checked_ids(tab_ids, live.len())?;
        let leaving: HashSet<&str> = tab_ids.iter().map(String::as_str).collect();
        let touched = groups.detach(&leaving);
        if touched.is_empty() {
            return Ok(false);
        }
        self.save_groups(&mut groups, &live, &touched)?;
        Ok(true)
    }

    pub fn ungroup_tab_group(&self, id: &str) -> StoreResult<bool> {
        check_id(id)?;
        let mut groups = self.groups.write();
        let live = self.live_tabs();
        let Some(group) = groups.find_mut(id) else {
            return Ok(false);
        };
        group.members.clear();
        self.save_groups(&mut groups, &live, &[])?;
        Ok(true)
    }

    pub fn tidy_tabs(&self, tab_ids: &[String], now: i64) -> StoreResult<TidyOutcome> {
        let mut groups = self.groups.write();
        let live = self.live_tabs();
        checked_ids(tab_ids, live.len())?;
        let chosen = Self::chosen(&live, tab_ids);
        let live_ids = Self::live_ids(&live);
        let mut live_groups = groups.live_count(&live_ids);
        let mut outcome = TidyOutcome::default();
        let mut touched: Vec<String> = Vec::new();
        for is_private in [false, true] {
            let side: Vec<&LiveTab> = chosen
                .iter()
                .copied()
                .filter(|tab| tab.is_private == is_private)
                .collect();
            if side.is_empty() {
                continue;
            }
            let shown: HashSet<&str> = side.iter().map(|tab| tab.id.as_str()).collect();
            let tidy_groups: Vec<(String, String)> = groups
                .groups
                .iter()
                .filter(|g| g.is_private == is_private)
                .filter(|g| g.members.iter().any(|m| shown.contains(m.as_str())))
                .filter_map(|g| g.site.clone().map(|site| (g.id.clone(), site)))
                .collect();
            let grouped: HashSet<&str> = groups
                .groups
                .iter()
                .flat_map(|g| g.members.iter().map(String::as_str))
                .collect();
            let loose: Vec<TidyTab<'_>> = side
                .iter()
                .filter(|tab| !grouped.contains(tab.id.as_str()))
                .map(|tab| TidyTab {
                    id: &tab.id,
                    url: &tab.url,
                })
                .collect();
            let plan = plan_tidy(&loose, &tidy_groups);
            for (tab_id, group_id) in plan.files {
                if let Some(group) = groups.find_mut(&group_id) {
                    group.members.push(tab_id);
                    outcome.tabs = outcome.tabs.saturating_add(1);
                    if !touched.contains(&group_id) {
                        touched.push(group_id);
                    }
                }
            }
            for (site, name, members) in plan.new_groups {
                if live_groups >= MOST_GROUPS {
                    break;
                }
                live_groups += 1;
                let id = ids::new_id();
                outcome.tabs = outcome
                    .tabs
                    .saturating_add(u32::try_from(members.len()).unwrap_or(u32::MAX));
                outcome.created = outcome.created.saturating_add(1);
                groups.groups.push(StoredGroup {
                    id: id.clone(),
                    name,
                    collapsed: false,
                    is_private,
                    site: Some(site),
                    created_ms: now,
                    members,
                });
                touched.push(id);
            }
        }
        if touched.is_empty() {
            if live_groups < groups.groups.len() {
                self.save_groups(&mut groups, &live, &[])?;
            }
            return Ok(outcome);
        }
        self.save_groups(&mut groups, &live, &touched)?;
        outcome.group_ids = touched;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::tab_groups::{MOST_GROUP_TABS, MOST_GROUPS};
    use crate::{OpenRequest, Store, TabAction, TabOrigin};

    fn open_store(dir: &std::path::Path) -> Store {
        Store::open(dir, false, Arc::new(|_| {})).unwrap()
    }

    fn open_tab(store: &Store, url: &str, private: bool, now: i64) -> String {
        let mut request = OpenRequest::new(url, TabOrigin::Typed);
        request.is_private = private;
        store
            .apply(TabAction::Open { request }, now)
            .unwrap()
            .opened
            .unwrap()
            .id
    }

    #[test]
    fn groups_persist_without_closing_tabs_and_private_groups_stay_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = {
            let store = open_store(dir.path());
            let a = open_tab(&store, "https://github.com/a", false, 1);
            let b = open_tab(&store, "https://github.com/b", false, 2);
            let c = open_tab(&store, "https://news.example/", false, 3);
            let p = open_tab(&store, "https://secret.example/", true, 4);
            let group = store
                .create_tab_group("  ", &[a.clone(), b.clone()], 5)
                .unwrap();
            assert_eq!(group.name, "Github");
            assert!(store.rename_tab_group(&group.id, "Code").unwrap());
            assert!(store.set_tab_group_collapsed(&group.id, true).unwrap());
            store.create_tab_group("Hidden", &[p], 6).unwrap();
            assert_eq!(store.tab_groups().len(), 2);
            store.flush().unwrap();
            store.close().unwrap();
            (a, b, c)
        };
        let store = open_store(dir.path());
        let groups = store.tab_groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Code");
        assert!(groups[0].collapsed);
        assert_eq!(groups[0].tab_ids, vec![a.clone(), b.clone()]);
        assert!(
            store
                .add_to_tab_group(&groups[0].id, std::slice::from_ref(&c))
                .unwrap()
        );
        assert!(
            store
                .remove_from_tab_groups(std::slice::from_ref(&a))
                .unwrap()
        );
        assert_eq!(store.tab_groups()[0].tab_ids, [b, c]);
        assert!(store.ungroup_tab_group(&groups[0].id).unwrap());
        assert_eq!(store.tab_groups(), []);
        assert_eq!(store.snapshot().open.len(), 3);
    }

    #[test]
    fn tidy_groups_loose_tabs_by_site_and_leaves_manual_groups_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store(dir.path());
        let urls = [
            "https://github.com/a",
            "https://github.com/b",
            "https://docs.example/1",
            "https://docs.example/2",
            "https://github.com/e",
            "https://solo.example.org/",
        ];
        let ids: Vec<String> = (1..)
            .zip(urls)
            .map(|(now, url)| open_tab(&store, url, false, now))
            .collect();
        let manual = store
            .create_tab_group("Mine", &[ids[0].clone(), ids[2].clone()], 7)
            .unwrap();
        let outcome = store.tidy_tabs(&ids, 8).unwrap();
        assert_eq!(outcome.created, 1);
        assert_eq!(outcome.tabs, 2);
        let groups = store.tab_groups();
        let mine = groups.iter().find(|g| g.id == manual.id).unwrap();
        assert_eq!(mine.tab_ids, [ids[0].as_str(), ids[2].as_str()]);
        let tidied = groups.iter().find(|g| g.id != manual.id).unwrap();
        assert_eq!(tidied.name, "Github");
        assert_eq!(tidied.tab_ids, [ids[1].as_str(), ids[4].as_str()]);
        let later = open_tab(&store, "https://github.com/later", false, 9);
        let mut again = ids;
        again.push(later.clone());
        let second = store.tidy_tabs(&again, 10).unwrap();
        assert_eq!(second.created, 0);
        assert_eq!(second.tabs, 1);
        assert!(
            store
                .tab_groups()
                .iter()
                .any(|g| g.id == tidied.id && g.tab_ids.contains(&later))
        );
        assert_eq!(store.snapshot().open.len(), 7);
    }

    #[test]
    fn groups_left_empty_by_closed_tabs_do_not_count_toward_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store(dir.path());
        for now in 0..MOST_GROUPS {
            let now = i64::try_from(now).unwrap();
            let id = open_tab(&store, "https://private.example/", true, now);
            store.create_tab_group("P", &[id], now).unwrap();
        }
        let a = open_tab(&store, "https://github.com/a", false, 600);
        let b = open_tab(&store, "https://github.com/b", false, 601);
        assert!(
            store
                .create_tab_group("Full", std::slice::from_ref(&a), 602)
                .is_err()
        );
        store.apply(TabAction::CloseAllPrivate, 603).unwrap();
        assert_eq!(store.tab_groups(), []);
        let outcome = store.tidy_tabs(&[a.clone(), b.clone()], 604).unwrap();
        assert_eq!((outcome.created, outcome.tabs), (1, 2));
        store.remove_from_tab_groups(&[a.clone(), b]).unwrap();
        store.create_tab_group("Mine", &[a], 605).unwrap();
        assert_eq!(store.tab_groups().len(), 1);
    }

    #[test]
    fn tidy_and_undo_cover_a_deck_larger_than_the_usual_id_cap() {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store(dir.path());
        let ids: Vec<String> = (0..=MOST_GROUP_TABS)
            .map(|now| {
                let now = i64::try_from(now).unwrap();
                open_tab(&store, "https://same.example/", true, now)
            })
            .collect();
        let outcome = store.tidy_tabs(&ids, 9_000).unwrap();
        assert_eq!(outcome.created, 1);
        assert_eq!(usize::try_from(outcome.tabs).unwrap(), ids.len());
        assert!(store.remove_from_tab_groups(&ids).unwrap());
        assert_eq!(store.tab_groups(), []);
        let too_many: Vec<String> = ids.iter().chain(&ids).cloned().collect();
        assert!(store.tidy_tabs(&too_many, 9_001).is_err());
    }
}
