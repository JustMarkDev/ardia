mod common;

use std::collections::HashMap;
use std::sync::Arc;

use ardia_mobile_store::tab_groups::{
    FALLBACK_GROUP_NAME, LONGEST_GROUP_NAME, TIDY_GROUP_AT, TidyTab, clean_name, default_name,
    host_label, plan_tidy, site_key as mobile_site_key, site_label_key,
    site_name as mobile_site_name,
};
use ardia_mobile_store::{OpenRequest, Store, TabAction, TabOrigin};
use ardia_state::actions::{Action, NewTab};
use ardia_state::group_names::{
    Member, auto_group_name, group_label, site_key as desktop_site_key,
    site_name as desktop_site_name,
};
use ardia_state::ids::{TabId, WindowId};
use ardia_state::tidy::{TIDY_TABS_AFTER, tidy_plan};
use common::World;

struct TabGroupsHarness {
    world: World,
    window: WindowId,
    mobile: Store,
    _mobile_dir: tempfile::TempDir,
    now: i64,
    desktop_ids: Vec<TabId>,
    mobile_ids: Vec<String>,
    desktop_urls: HashMap<TabId, String>,
    mobile_urls: HashMap<String, String>,
}

impl TabGroupsHarness {
    fn new(urls: &[&str]) -> Self {
        let mut world = World::new();
        let window = world.open();
        let initial_blank = world.active(&window);
        let dir = tempfile::tempdir().expect("tempdir");
        let mobile = Store::open(dir.path(), false, Arc::new(|_| {})).expect("open mobile store");

        let mut harness = Self {
            world,
            window,
            mobile,
            _mobile_dir: dir,
            now: 1_000,
            desktop_ids: Vec::new(),
            mobile_ids: Vec::new(),
            desktop_urls: HashMap::new(),
            mobile_urls: HashMap::new(),
        };

        for url in urls {
            harness.open_tab(url);
        }
        harness.world.close(&[&initial_blank]);
        harness
    }

    fn open_tab(&mut self, url: &str) -> usize {
        self.now += 100;
        let desktop_id = self
            .world
            .act(Action::NewTab {
                window: self.window.clone(),
                tab: NewTab {
                    url: Some((*url).to_owned()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .tab
            .expect("desktop tab");
        let mobile_id = self
            .mobile
            .apply(
                TabAction::Open {
                    request: OpenRequest::new(url, TabOrigin::Typed),
                },
                self.now,
            )
            .expect("mobile open")
            .opened
            .expect("mobile tab")
            .id;

        let idx = self.desktop_ids.len();
        self.desktop_ids.push(desktop_id.clone());
        self.mobile_ids.push(mobile_id.clone());
        self.desktop_urls.insert(desktop_id, (*url).to_owned());
        self.mobile_urls.insert(mobile_id, (*url).to_owned());
        idx
    }

    fn create_manual_group(&mut self, name: &str, indices: &[usize]) {
        self.now += 100;
        let desktop_tabs: Vec<TabId> = indices
            .iter()
            .map(|&i| self.desktop_ids[i].clone())
            .collect();
        self.world.act(Action::CreateGroup {
            tabs: desktop_tabs,
            name: name.to_owned(),
        });
        let mobile_tabs: Vec<String> = indices
            .iter()
            .map(|&i| self.mobile_ids[i].clone())
            .collect();
        self.mobile
            .create_tab_group(name, &mobile_tabs, self.now)
            .expect("mobile group");
    }

    fn tidy_both(&mut self) {
        self.now += 100;
        self.world.act(Action::TidyTabs {
            window: self.window.clone(),
            profile: None,
        });
        self.mobile
            .tidy_tabs(&self.mobile_ids, self.now)
            .expect("mobile tidy");
    }

    fn desktop_groups_snapshot(&self) -> Vec<(String, Vec<String>)> {
        let order = self.world.order(&self.window);
        let pos: HashMap<&TabId, usize> = order.iter().enumerate().map(|(i, id)| (id, i)).collect();
        let mut groups: Vec<(usize, String, Vec<String>)> = self
            .world
            .state
            .groups
            .values()
            .filter(|g| g.window_id == self.window && !g.tab_ids.is_empty())
            .map(|g| {
                let mut members: Vec<(usize, String)> = g
                    .tab_ids
                    .iter()
                    .filter_map(|id| Some((*pos.get(id)?, self.desktop_urls.get(id)?.clone())))
                    .collect();
                members.sort_by_key(|(at, _)| *at);
                let first = members.first().map_or(usize::MAX, |(at, _)| *at);
                let urls = members.into_iter().map(|(_, url)| url).collect();
                (first, g.name.clone(), urls)
            })
            .collect();
        groups.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        groups
            .into_iter()
            .map(|(_, name, urls)| (name, urls))
            .collect()
    }

    fn mobile_groups_snapshot(&self) -> Vec<(String, Vec<String>)> {
        self.mobile
            .tab_groups()
            .into_iter()
            .map(|g| {
                let urls = g
                    .tab_ids
                    .iter()
                    .map(|id| self.mobile_urls[id].clone())
                    .collect();
                (g.name, urls)
            })
            .collect()
    }

    fn assert_groups_parity(&self) {
        assert_eq!(
            self.desktop_groups_snapshot(),
            self.mobile_groups_snapshot()
        );
    }
}

#[test]
fn site_label_keys_and_default_names_match_across_desktop_and_mobile() {
    let cases = [
        ("https://github.com/a", "github", "Github"),
        ("https://www.github.com/b", "github", "Github"),
        ("https://www.rust-lang.org/learn", "rust-lang", "Rust-lang"),
        ("https://news.bbc.co.uk/world", "bbc", "Bbc"),
        ("https://shop.example.com.au/item", "example", "Example"),
        ("http://127.0.0.1:9471/debug", "127.0.0.1", "127.0.0.1"),
        ("http://10.0.0.1:8080/status", "10.0.0.1", "10.0.0.1"),
    ];

    for (url, expected_key, expected_name) in cases {
        assert_eq!(desktop_site_key(url), expected_key, "desktop key for {url}");
        assert_eq!(site_label_key(url), expected_key, "mobile key for {url}");

        let desktop_name = desktop_site_name(&[Member { url, title: "" }]);
        let desktop_auto = auto_group_name(&[Member { url, title: "" }]);
        let mobile_name = default_name(Some(url));

        assert_eq!(desktop_name, expected_name, "desktop site_name for {url}");
        assert_eq!(desktop_auto, expected_name, "desktop auto name for {url}");
        assert_eq!(mobile_name, expected_name, "mobile default_name for {url}");

        let mobile_key = mobile_site_key(url).expect("mobile site_key");
        assert_eq!(host_label(&mobile_key), expected_key);
        assert_eq!(mobile_site_name(&mobile_key), expected_name);
    }

    assert_eq!(desktop_site_key("http://[::1]:8080/"), "[::1]");
    assert_eq!(site_label_key("http://[::1]:8080/"), "[::1]");
    assert_eq!(
        auto_group_name(&[Member {
            url: "http://[::1]:8080/",
            title: ""
        }]),
        "[::1]"
    );

    for non_web in ["about:blank", ""] {
        assert_eq!(desktop_site_key(non_web), "");
        assert_eq!(site_label_key(non_web), "");
        assert_eq!(mobile_site_key(non_web), None);
        assert_eq!(default_name(Some(non_web)), FALLBACK_GROUP_NAME);
    }
    assert_eq!(desktop_site_key("ardia://newtab"), "newtab");
    assert_eq!(site_label_key("ardia://newtab"), "newtab");
    assert_eq!(mobile_site_key("ardia://newtab"), None);
    assert_eq!(default_name(Some("ardia://newtab")), FALLBACK_GROUP_NAME);
}

#[test]
fn tidy_planning_and_execution_match_for_standard_sites_and_www_prefixes() {
    let urls = [
        "https://github.com/a",
        "https://news.example/x",
        "https://www.github.com/b",
        "about:blank",
        "https://solo.example.org/",
        "https://news.example/y",
    ];
    let mut harness = TabGroupsHarness::new(&urls);

    let desktop_plan =
        tidy_plan(&harness.world.state, harness.window.as_str(), None).expect("desktop tidy plan");
    let desktop_planned: Vec<(String, Vec<String>)> = desktop_plan
        .new_groups
        .iter()
        .map(|(ids, name)| {
            let group_urls = ids
                .iter()
                .map(|id| harness.desktop_urls[id].clone())
                .collect();
            (name.clone(), group_urls)
        })
        .collect();

    let mobile_loose: Vec<TidyTab<'_>> = harness
        .mobile_ids
        .iter()
        .map(|id| TidyTab {
            id: id.as_str(),
            url: harness.mobile_urls[id].as_str(),
        })
        .collect();
    let mobile_plan = plan_tidy(&mobile_loose, &[]);
    let mobile_planned: Vec<(String, Vec<String>)> = mobile_plan
        .new_groups
        .iter()
        .map(|(_, name, ids)| {
            let group_urls = ids
                .iter()
                .map(|id| harness.mobile_urls[id].clone())
                .collect();
            (name.clone(), group_urls)
        })
        .collect();

    let expected = vec![
        (
            "Github".to_owned(),
            vec![
                "https://github.com/a".to_owned(),
                "https://www.github.com/b".to_owned(),
            ],
        ),
        (
            "News".to_owned(),
            vec![
                "https://news.example/x".to_owned(),
                "https://news.example/y".to_owned(),
            ],
        ),
    ];
    assert_eq!(desktop_planned, expected);
    assert_eq!(mobile_planned, expected);
    assert!(
        desktop_planned
            .iter()
            .all(|(_, ids)| ids.len() >= TIDY_GROUP_AT)
    );
    const { assert!(TIDY_TABS_AFTER > TIDY_GROUP_AT) };

    harness.tidy_both();
    harness.assert_groups_parity();
    assert_eq!(harness.desktop_groups_snapshot(), expected);
}

#[test]
fn tidy_handles_ipv4_www_and_multi_level_tlds_consistently() {
    let urls = [
        "http://10.0.0.1:8080/a",
        "https://news.bbc.co.uk/1",
        "https://www.docs.rs/crate-a",
        "http://10.0.0.1:9000/b",
        "about:blank",
        "https://news.bbc.co.uk/2",
        "https://docs.rs/crate-b",
        "ardia://newtab",
    ];
    let mut harness = TabGroupsHarness::new(&urls);

    harness.tidy_both();
    harness.assert_groups_parity();

    assert_eq!(
        harness.desktop_groups_snapshot(),
        vec![
            (
                "10.0.0.1".to_owned(),
                vec![
                    "http://10.0.0.1:8080/a".to_owned(),
                    "http://10.0.0.1:9000/b".to_owned(),
                ],
            ),
            (
                "Bbc".to_owned(),
                vec![
                    "https://news.bbc.co.uk/1".to_owned(),
                    "https://news.bbc.co.uk/2".to_owned(),
                ],
            ),
            (
                "Docs".to_owned(),
                vec![
                    "https://www.docs.rs/crate-a".to_owned(),
                    "https://docs.rs/crate-b".to_owned(),
                ],
            ),
        ]
    );
}

#[test]
fn manual_groups_are_preserved_and_second_tidy_files_into_tidied_group() {
    let urls = [
        "https://github.com/a",
        "https://docs.example/1",
        "https://alpha.example/1",
        "https://github.com/b",
        "https://docs.example/2",
        "https://github.com/c",
        "https://solo.example.org/",
    ];
    let mut harness = TabGroupsHarness::new(&urls);
    harness.create_manual_group("Mine", &[0, 1, 2]);

    harness.tidy_both();
    harness.assert_groups_parity();
    assert_eq!(
        harness.desktop_groups_snapshot(),
        vec![
            (
                "Mine".to_owned(),
                vec![
                    "https://github.com/a".to_owned(),
                    "https://docs.example/1".to_owned(),
                    "https://alpha.example/1".to_owned(),
                ],
            ),
            (
                "Github".to_owned(),
                vec![
                    "https://github.com/b".to_owned(),
                    "https://github.com/c".to_owned(),
                ],
            ),
        ]
    );

    harness.open_tab("https://www.github.com/later");
    harness.tidy_both();
    harness.assert_groups_parity();
    assert_eq!(
        harness.desktop_groups_snapshot(),
        vec![
            (
                "Mine".to_owned(),
                vec![
                    "https://github.com/a".to_owned(),
                    "https://docs.example/1".to_owned(),
                    "https://alpha.example/1".to_owned(),
                ],
            ),
            (
                "Github".to_owned(),
                vec![
                    "https://github.com/b".to_owned(),
                    "https://github.com/c".to_owned(),
                    "https://www.github.com/later".to_owned(),
                ],
            ),
        ]
    );
}

#[test]
fn empty_and_control_titles_and_names_behave_consistently() {
    assert_eq!(clean_name("  Work\nStuff\tNow\r "), "Work Stuff Now");
    assert_eq!(clean_name("  \n\t\r  "), "");
    assert_eq!(
        clean_name(&"x".repeat(LONGEST_GROUP_NAME * 4))
            .chars()
            .count(),
        LONGEST_GROUP_NAME
    );

    let harness = TabGroupsHarness::new(&["https://www.github.com/a", "about:blank"]);
    let blank_named = harness
        .mobile
        .create_tab_group("  \n\t  ", &[harness.mobile_ids[0].clone()], 2_000)
        .expect("mobile blank group");
    assert_eq!(blank_named.name, "Github");

    let control_named = harness
        .mobile
        .create_tab_group(
            "  Team\nSync\tQ2\r ",
            &[harness.mobile_ids[1].clone()],
            2_100,
        )
        .expect("mobile control group");
    assert_eq!(control_named.name, "Team Sync Q2");

    let fallback_named = harness
        .mobile
        .create_tab_group("", &[harness.mobile_ids[1].clone()], 2_200)
        .expect("mobile fallback group");
    assert_eq!(fallback_named.name, FALLBACK_GROUP_NAME);

    assert_eq!(
        desktop_site_name(&[Member {
            url: "https://www.github.com/a",
            title: "  \n\t  ",
        }]),
        "Github"
    );
    assert_eq!(
        auto_group_name(&[Member {
            url: "https://www.github.com/a",
            title: "",
        }]),
        "Github"
    );
    assert_eq!(group_label("", &[]), format!("New {FALLBACK_GROUP_NAME}"));
    assert_eq!(
        group_label(
            "",
            &[Member {
                url: "https://news.bbc.co.uk/1",
                title: "",
            }]
        ),
        "Bbc"
    );
}
