use std::collections::HashMap;

use rusqlite::{Connection, Transaction, params};

pub use ardia_browsing_core::tab_groups::{
    FALLBACK_GROUP_NAME, GroupsData, LONGEST_GROUP_NAME, MOST_GROUP_TABS, MOST_GROUPS, StoredGroup,
    TIDY_GROUP_AT, TabGroup, TidyOutcome, TidyPlan, TidyTab, clean_name, default_name, host_label,
    plan_tidy, site_key, site_label_key, site_name,
};

use crate::error::StoreResult;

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
