use std::collections::{HashMap, HashSet};

use ardia_omnibox::safety::clean_label;
use ardia_omnibox::url::host_of;

use crate::adaptive_dark::site_of;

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
    clean_label(name, LONGEST_GROUP_NAME)
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| (1..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()))
}

#[must_use]
pub fn host_label(host: &str) -> String {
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
pub fn site_label_key(url: &str) -> String {
    host_label(&host_of(url)).to_lowercase()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tab<'a>(id: &'a str, url: &'a str) -> TidyTab<'a> {
        TidyTab { id, url }
    }

    fn stored(
        id: &str,
        name: &str,
        is_private: bool,
        created_ms: i64,
        members: &[&str],
    ) -> StoredGroup {
        StoredGroup {
            id: id.to_owned(),
            name: name.to_owned(),
            collapsed: false,
            is_private,
            site: None,
            created_ms,
            members: members.iter().map(|m| (*m).to_owned()).collect(),
        }
    }

    #[test]
    fn clean_name_trims_flattens_control_chars_and_clamps() {
        assert_eq!(clean_name("  Work\nStuff\tNow\r "), "Work Stuff Now");
        assert_eq!(clean_name("   \n\t  "), "");
        assert_eq!(
            clean_name("Work\u{2028}\u{202E}Stuff\u{2029}"),
            "Work Stuff"
        );
        assert_eq!(clean_name("\u{2067}\u{202E}"), "");
        assert_eq!(clean_name("עבודה (2)\u{200F}"), "עבודה (2)\u{200F}");
        let long = "x".repeat(500);
        assert_eq!(clean_name(&long).chars().count(), LONGEST_GROUP_NAME);
    }

    #[test]
    fn host_label_handles_domains_country_tlds_and_ip_addresses() {
        assert_eq!(host_label(""), "");
        assert_eq!(host_label("localhost"), "localhost");
        assert_eq!(host_label("github.com"), "github");
        assert_eq!(host_label("www.github.com"), "github");
        assert_eq!(host_label("news.bbc.co.uk"), "bbc");
        assert_eq!(host_label("10.0.0.1"), "10.0.0.1");
        assert_eq!(host_label("[::1]"), "[::1]");
    }

    #[test]
    fn site_key_and_site_label_key_extract_expected_keys() {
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

        assert_eq!(site_label_key("https://www.GitHub.com/a"), "github");
        assert_eq!(site_label_key("https://news.bbc.co.uk/x"), "bbc");
        assert_eq!(site_label_key("http://127.0.0.1:9471/d"), "127.0.0.1");
        assert_eq!(site_label_key("http://[::1]:8080/"), "[::1]");
        assert_eq!(site_label_key("about:blank"), "");
    }

    #[test]
    fn site_name_and_default_name_capitalize_or_fallback() {
        assert_eq!(site_name("github.com"), "Github");
        assert_eq!(site_name("news.bbc.co.uk"), "Bbc");
        assert_eq!(site_name("10.0.0.1"), "10.0.0.1");
        assert_eq!(site_name(""), FALLBACK_GROUP_NAME);
        assert_eq!(
            default_name(Some("https://www.rust-lang.org/")),
            "Rust-lang"
        );
        assert_eq!(default_name(Some("about:blank")), FALLBACK_GROUP_NAME);
        assert_eq!(default_name(None), FALLBACK_GROUP_NAME);
    }

    #[test]
    fn plan_tidy_groups_in_deck_order_and_files_into_existing() {
        let loose = [
            tab("1", "https://github.com/a"),
            tab("2", "https://news.example/x"),
            tab("3", "https://www.github.com/b"),
            tab("4", "about:blank"),
            tab("5", "https://github.org/"),
            tab("6", "https://news.example/y"),
            tab("7", "https://docs.rs/a"),
            tab("8", "https://docs.rs/b"),
        ];
        let existing = [("g-docs".to_owned(), "docs.rs".to_owned())];
        let plan = plan_tidy(&loose, &existing);

        assert_eq!(
            plan.files,
            vec![
                ("7".to_owned(), "g-docs".to_owned()),
                ("8".to_owned(), "g-docs".to_owned()),
            ]
        );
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
        assert_eq!(plan, plan_tidy(&loose, &existing));

        let mut assigned = HashSet::new();
        for (tab_id, _) in &plan.files {
            assert!(assigned.insert(tab_id.as_str()));
        }
        for (site, _, tab_ids) in &plan.new_groups {
            assert!(tab_ids.len() >= TIDY_GROUP_AT);
            assert!(existing.iter().all(|(_, s)| s != site));
            for tab_id in tab_ids {
                assert!(assigned.insert(tab_id.as_str()));
            }
        }
    }

    #[test]
    fn groups_data_find_live_count_detach_and_prune_invariants() {
        let mut data = GroupsData {
            groups: vec![
                stored("g1", "One", false, 1, &["t1", "t2"]),
                stored("g2", "Two", false, 2, &["t3"]),
                stored("g3", "Dead", false, 3, &["t9"]),
            ],
        };

        assert_eq!(data.find("g1").map(|g| g.name.as_str()), Some("One"));
        assert!(data.find("missing").is_none());
        if let Some(group) = data.find_mut("g2") {
            group.name = "Renamed".to_owned();
        }
        assert_eq!(data.find("g2").map(|g| g.name.as_str()), Some("Renamed"));

        let live: HashSet<&str> = ["t1", "t2", "t3"].into_iter().collect();
        assert_eq!(data.live_count(&live), 2);

        let detach_ids: HashSet<&str> = ["t2", "t404"].into_iter().collect();
        assert_eq!(data.detach(&detach_ids), vec!["g1".to_owned()]);
        assert_eq!(data.find("g1").unwrap().members, vec!["t1".to_owned()]);

        let mut touched = HashSet::new();
        let gone = data.prune(&live, &mut touched);
        assert_eq!(gone, vec!["g3".to_owned()]);
        assert!(touched.contains("g3"));
        assert!(!touched.contains("g1"));
        assert!(data.find("g3").is_none());
        assert!(data.groups.iter().all(|g| !g.members.is_empty()));
        assert_eq!(data.live_count(&live), data.groups.len());
    }

    #[test]
    fn view_respects_order_privacy_and_tie_breakers() {
        let data = GroupsData {
            groups: vec![
                stored("g-later", "Later", false, 20, &["t3", "t1"]),
                stored("g-earlier", "Earlier", false, 10, &["t1"]),
                stored("g-private", "Private", true, 5, &["t1", "p1"]),
                stored("g-empty", "Empty", false, 1, &["gone"]),
            ],
        };
        let order = [("t1", false), ("t2", false), ("t3", false), ("p1", true)];
        let view = data.view(&order);

        let ids: Vec<&str> = view.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, vec!["g-earlier", "g-later", "g-private"]);
        assert_eq!(view[1].tab_ids, vec!["t1".to_owned(), "t3".to_owned()]);
        assert_eq!(view[2].tab_ids, vec!["p1".to_owned()]);
        assert!(view.iter().all(|g| !g.tab_ids.is_empty()));
    }
}
