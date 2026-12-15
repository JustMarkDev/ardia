use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Transaction, params};

use ardia_browsing_core::adaptive_dark::site_of;
use ardia_omnibox::safety::clamp_text;

use crate::error::StoreResult;

pub const LONGEST_GROUP_NAME: usize = 64;
pub const MOST_GROUPS: usize = 512;
pub const MOST_GROUP_TABS: usize = 2000;
pub const FALLBACK_GROUP_NAME: &str = "Group";
pub const TIDY_GROUP_AT: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredGroup {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
    pub is_private: bool,
    pub site: Option<String>,
    pub created_ms: i64,
    pub members: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabGroup {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
    pub is_private: bool,
    pub tab_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TidyOutcome {
    pub group_ids: Vec<String>,
    pub created: u32,
    pub tabs: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupsData {
    pub groups: Vec<StoredGroup>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TidyTab<'a> {
    pub id: &'a str,
    pub url: &'a str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TidyPlan {
    pub files: Vec<(String, String)>,
    pub new_groups: Vec<(String, String, Vec<String>)>,
}

#[must_use]
pub fn clean_name(name: &str) -> String {
    let single: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clamp_text(single.trim(), LONGEST_GROUP_NAME)
        .trim()
        .to_owned()
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| (1..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()))
}

fn host_label(host: &str) -> String {
    if host.starts_with('[') || is_ipv4(host) {
        return host.to_owned();
    }
    let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
    let count = parts.len();
    let at = |index: usize| parts.get(index).copied().unwrap_or_default();
    match count {
        0 => String::new(),
        1 => at(0).to_owned(),
        _ => {
            let second = at(count - 2);
            if count > 2 && second.chars().count() <= 3 && at(count - 1).chars().count() <= 2 {
                at(count - 3).to_owned()
            } else {
                second.to_owned()
            }
        }
    }
}

#[must_use]
pub fn site_key(url: &str) -> Option<String> {
    let host = site_of(url)?;
    Some(host.strip_prefix("www.").unwrap_or(&host).to_owned())
}

#[must_use]
pub fn site_name(key: &str) -> String {
    let label = host_label(key);
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => FALLBACK_GROUP_NAME.to_owned(),
    }
}

#[must_use]
pub fn default_name(url: Option<&str>) -> String {
    url.and_then(site_key)
        .map_or_else(|| FALLBACK_GROUP_NAME.to_owned(), |key| site_name(&key))
}

#[must_use]
pub fn plan_tidy(loose: &[TidyTab<'_>], tidy_groups: &[(String, String)]) -> TidyPlan {
    let existing: HashMap<&str, &str> = tidy_groups
        .iter()
        .map(|(id, site)| (site.as_str(), id.as_str()))
        .collect();
    let mut plan = TidyPlan::default();
    let mut fresh: Vec<(String, Vec<String>)> = Vec::new();
    for tab in loose {
        let Some(key) = site_key(tab.url) else {
            continue;
        };
        if let Some(group) = existing.get(key.as_str()) {
            plan.files.push((tab.id.to_owned(), (*group).to_owned()));
            continue;
        }
        match fresh.iter_mut().find(|(site, _)| *site == key) {
            Some((_, ids)) => ids.push(tab.id.to_owned()),
            None => fresh.push((key, vec![tab.id.to_owned()])),
        }
    }
    plan.new_groups = fresh
        .into_iter()
        .filter(|(_, ids)| ids.len() >= TIDY_GROUP_AT)
        .map(|(site, ids)| {
            let name = site_name(&site);
            (site, name, ids)
        })
        .collect();
    plan
}

impl GroupsData {
    #[must_use]
    pub fn live_count(&self, live: &HashSet<&str>) -> usize {
        self.groups
            .iter()
            .filter(|g| g.members.iter().any(|m| live.contains(m.as_str())))
            .count()
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&StoredGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut StoredGroup> {
        self.groups.iter_mut().find(|g| g.id == id)
    }

    pub fn detach(&mut self, tab_ids: &HashSet<&str>) -> Vec<String> {
        let mut touched = Vec::new();
        for group in &mut self.groups {
            let before = group.members.len();
            group.members.retain(|m| !tab_ids.contains(m.as_str()));
            if group.members.len() != before {
                touched.push(group.id.clone());
            }
        }
        touched
    }

    pub fn prune(&mut self, live: &HashSet<&str>, touched: &mut HashSet<String>) -> Vec<String> {
        for group in &mut self.groups {
            let before = group.members.len();
            group.members.retain(|m| live.contains(m.as_str()));
            if group.members.len() != before {
                touched.insert(group.id.clone());
            }
        }
        let gone: Vec<String> = self
            .groups
            .iter()
            .filter(|g| g.members.is_empty())
            .map(|g| g.id.clone())
            .collect();
        self.groups.retain(|g| !g.members.is_empty());
        gone
    }

    #[must_use]
    pub fn view(&self, order: &[(&str, bool)]) -> Vec<TabGroup> {
        let at: HashMap<&str, usize> = order
            .iter()
            .enumerate()
            .map(|(index, (id, _))| (*id, index))
            .collect();
        let mut out: Vec<(usize, i64, TabGroup)> = self
            .groups
            .iter()
            .filter_map(|group| {
                let mut ids: Vec<(usize, &str)> = group
                    .members
                    .iter()
                    .filter_map(|m| at.get(m.as_str()).map(|index| (*index, m.as_str())))
                    .filter(|(index, _)| {
                        order
                            .get(*index)
                            .is_some_and(|(_, private)| *private == group.is_private)
                    })
                    .collect();
                ids.sort_unstable();
                let first = ids.first()?.0;
                Some((
                    first,
                    group.created_ms,
                    TabGroup {
                        id: group.id.clone(),
                        name: group.name.clone(),
                        collapsed: group.collapsed,
                        is_private: group.is_private,
                        tab_ids: ids.into_iter().map(|(_, id)| id.to_owned()).collect(),
                    },
                ))
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.id.cmp(&b.2.id)));
        out.into_iter().map(|(_, _, group)| group).collect()
    }
}

pub fn load(conn: &Connection) -> StoreResult<GroupsData> {
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    let mut statement = conn.prepare(
        "SELECT m.group_id, m.tab_id FROM tab_group_members m \
         JOIN tabs t ON t.id = m.tab_id WHERE t.archived_at_ms IS NULL ORDER BY t.position",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (group, tab) = row?;
        members.entry(group).or_default().push(tab);
    }
    let mut statement = conn.prepare(
        "SELECT id, name, collapsed, site, created_ms FROM tab_groups ORDER BY created_ms, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(StoredGroup {
            id: row.get(0)?,
            name: row.get(1)?,
            collapsed: row.get::<_, i64>(2)? != 0,
            is_private: false,
            site: row.get(3)?,
            created_ms: row.get(4)?,
            members: Vec::new(),
        })
    })?;
    let mut groups = Vec::new();
    for row in rows {
        let mut group = row?;
        group.members = members.remove(&group.id).unwrap_or_default();
        if !group.members.is_empty() {
            groups.push(group);
        }
    }
    Ok(GroupsData { groups })
}

pub fn prune_stored(tx: &Transaction<'_>) -> StoreResult<()> {
    tx.execute(
        "DELETE FROM tab_group_members WHERE tab_id IN \
         (SELECT id FROM tabs WHERE archived_at_ms IS NOT NULL)",
        [],
    )?;
    tx.execute(
        "DELETE FROM tab_groups WHERE id NOT IN (SELECT group_id FROM tab_group_members)",
        [],
    )?;
    Ok(())
}

pub fn write_group(tx: &Transaction<'_>, group: &StoredGroup) -> StoreResult<()> {
    tx.prepare_cached(
        "INSERT INTO tab_groups (id, name, collapsed, site, created_ms) VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, collapsed = excluded.collapsed, \
         site = excluded.site",
    )?
    .execute(params![
        group.id,
        group.name,
        i64::from(group.collapsed),
        group.site,
        group.created_ms
    ])?;
    tx.prepare_cached("DELETE FROM tab_group_members WHERE group_id = ?1")?
        .execute(params![group.id])?;
    for member in &group.members {
        tx.prepare_cached(
            "INSERT OR REPLACE INTO tab_group_members (tab_id, group_id) \
             SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM tabs WHERE id = ?1)",
        )?
        .execute(params![member, group.id])?;
    }
    Ok(())
}

pub fn delete_group(tx: &Transaction<'_>, id: &str) -> StoreResult<()> {
    tx.prepare_cached("DELETE FROM tab_groups WHERE id = ?1")?
        .execute(params![id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab<'a>(id: &'a str, url: &'a str) -> TidyTab<'a> {
        TidyTab { id, url }
    }

    #[test]
    fn site_keys_keep_the_domain_suffix() {
        assert_eq!(
            site_key("https://www.github.com/a").as_deref(),
            Some("github.com")
        );
        assert_eq!(
            site_key("https://gist.github.com/b").as_deref(),
            Some("gist.github.com")
        );
        assert_eq!(
            site_key("https://news.bbc.co.uk/").as_deref(),
            Some("news.bbc.co.uk")
        );
        assert_eq!(
            site_key("http://10.0.0.1:8080/").as_deref(),
            Some("10.0.0.1")
        );
        assert_eq!(site_key("about:blank"), None);
        assert_eq!(site_key("ardia://newtab"), None);
        assert_eq!(site_name("github"), "Github");
        assert_eq!(default_name(Some("about:blank")), FALLBACK_GROUP_NAME);
    }

    #[test]
    fn names_are_trimmed_single_line_and_bounded() {
        assert_eq!(clean_name("  Work\nStuff  "), "Work Stuff");
        assert_eq!(clean_name("   "), "");
        assert!(clean_name(&"x".repeat(500)).chars().count() <= LONGEST_GROUP_NAME);
    }

    #[test]
    fn tidy_groups_sites_with_two_or_more_tabs_in_deck_order() {
        let loose = [
            tab("1", "https://github.com/a"),
            tab("2", "https://news.example/x"),
            tab("3", "https://www.github.com/b"),
            tab("4", "about:blank"),
            tab("5", "https://github.org/"),
            tab("6", "https://news.example/y"),
        ];
        let plan = plan_tidy(&loose, &[]);
        assert_eq!(plan.files, []);
        assert_eq!(
            plan.new_groups,
            vec![
                (
                    "github.com".to_owned(),
                    "Github".to_owned(),
                    vec!["1".to_owned(), "3".to_owned()]
                ),
                (
                    "news.example".to_owned(),
                    "News".to_owned(),
                    vec!["2".to_owned(), "6".to_owned()]
                ),
            ]
        );
        assert_eq!(plan, plan_tidy(&loose, &[]));
    }

    #[test]
    fn tidy_files_loose_tabs_into_groups_it_made_before() {
        let loose = [tab("7", "https://github.com/c")];
        let plan = plan_tidy(&loose, &[("g1".to_owned(), "github.com".to_owned())]);
        assert_eq!(plan.files, vec![("7".to_owned(), "g1".to_owned())]);
        assert_eq!(plan.new_groups, []);
    }

    #[test]
    fn view_orders_members_and_groups_by_tab_order_and_drops_empty_ones() {
        let data = GroupsData {
            groups: vec![
                StoredGroup {
                    id: "b".to_owned(),
                    name: "B".to_owned(),
                    collapsed: false,
                    is_private: false,
                    site: None,
                    created_ms: 1,
                    members: vec!["t3".to_owned(), "t1".to_owned()],
                },
                StoredGroup {
                    id: "a".to_owned(),
                    name: "A".to_owned(),
                    collapsed: true,
                    is_private: false,
                    site: None,
                    created_ms: 2,
                    members: vec!["gone".to_owned()],
                },
            ],
        };
        let view = data.view(&[("t1", false), ("t2", false), ("t3", false)]);
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].tab_ids, vec!["t1".to_owned(), "t3".to_owned()]);
    }
}
