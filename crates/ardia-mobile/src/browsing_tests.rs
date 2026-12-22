use ardia_mobile_store::{OpenRequest, SettingKey, SettingValue, TabAction, TabOrigin, TabSpaces};

use super::*;
use crate::tests::config;

fn open(tabs: &Tabs, url: &str, now: i64) -> String {
    tabs.apply(
        TabAction::Open {
            request: OpenRequest::new(url, TabOrigin::Typed),
        },
        now,
    )
    .unwrap()
    .opened
    .unwrap()
    .id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phones_close_duplicates_and_reopen_any_closed_tab() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let tabs = core.tabs();
    let first = open(&tabs, "https://dup.example/", 1);
    let screen = open(&tabs, "https://dup.example/#spam", 2);
    let kept = open(&tabs, "https://dup.example/#", 3);
    assert_eq!(
        tabs.duplicate_tab_ids(Vec::new()),
        std::slice::from_ref(&first)
    );
    let closed = tabs.close_duplicate_tabs(Vec::new(), 4).unwrap();
    assert_eq!(closed.ended_page_ids, std::slice::from_ref(&first));
    assert!(closed.can_reopen);
    assert_eq!(closed.selected_id, Some(kept));
    assert!(tabs.snapshot().open.iter().any(|tab| tab.id == screen));
    let reopened = tabs.reopen_closed_tab(first.clone(), 5).unwrap();
    assert_eq!(reopened.reopened_ids, std::slice::from_ref(&first));
    assert_eq!(reopened.selected_id, Some(first));
    assert_eq!(tabs.recently_closed(10), Vec::new());
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adaptive_dark_toggles_per_site_with_the_mac_rules() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let settings = core.settings();
    let page = "https://read.example/article".to_owned();
    assert_eq!(
        settings.adaptive_dark_choice(page.clone()),
        AdaptiveDarkChoice::Default
    );
    settings
        .set(
            SettingKey::NightShade,
            SettingValue::Text("automatic".into()),
        )
        .unwrap();
    assert!(settings.adaptive_dark_applies(page.clone(), true));
    assert!(!settings.adaptive_dark_applies(page.clone(), false));
    let toggled = settings.toggle_adaptive_dark_site(page.clone()).unwrap();
    assert_eq!(
        toggled,
        AdaptiveDarkSite {
            site: "read.example".into(),
            on: false,
        }
    );
    assert_eq!(
        settings.adaptive_dark_choice(page.clone()),
        AdaptiveDarkChoice::Off
    );
    assert!(!settings.adaptive_dark_applies(page.clone(), true));
    assert_eq!(settings.adaptive_dark_sites(), [toggled]);
    assert!(
        settings
            .toggle_adaptive_dark_site("javascript:alert(1)".into())
            .is_err()
    );
    assert!(!settings.adaptive_dark_applies("x\u{202e}".repeat(20_000), true));
    assert_eq!(
        settings.adaptive_dark_choice("https://me:pw@READ.example/other".into()),
        AdaptiveDarkChoice::Off
    );
    assert_eq!(
        settings.adaptive_dark_choice("javascript://read.example/%0aalert(1)".into()),
        AdaptiveDarkChoice::Default
    );
    assert!(
        settings
            .toggle_adaptive_dark_site("https://".into())
            .is_err()
    );
    assert!(
        settings
            .reset_adaptive_dark_site("read.example".into())
            .unwrap()
    );
    assert!(settings.adaptive_dark_applies(page, true));
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_site_searches_scope_tab_to_search_and_refuse_bad_input() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let omnibox = core.omnibox();
    let saved = omnibox
        .save_site_search(
            None,
            "Team Docs".into(),
            "td".into(),
            "https://docs.team.example/search?q=%s".into(),
            String::new(),
        )
        .unwrap();
    let SiteSearchSave::Saved { search } = saved else {
        panic!("not saved: {saved:?}");
    };
    assert_eq!(search.host, "docs.team.example");
    assert_eq!(omnibox.site_searches(), std::slice::from_ref(&search));
    let clash = omnibox
        .save_site_search(
            None,
            "Other".into(),
            "TD".into(),
            "https://other.example/?q=%s".into(),
            String::new(),
        )
        .unwrap();
    assert!(matches!(clash, SiteSearchSave::Refused { .. }));
    let script = omnibox
        .save_site_search(
            None,
            "Script".into(),
            "js".into(),
            "javascript:alert(%s)".into(),
            String::new(),
        )
        .unwrap();
    assert!(matches!(script, SiteSearchSave::Refused { .. }));

    let scope = omnibox.keyword_search_scope("td".into()).unwrap();
    assert_eq!(scope.kind, SearchScopeKind::Site);
    assert_eq!(scope.custom_site_id.as_deref(), Some(search.id.as_str()));
    assert_eq!(
        omnibox.offered_search_scope("td".into(), String::new()),
        Some(scope.clone())
    );
    assert_eq!(
        omnibox.scoped_search_url(scope.clone(), "rust core".into()),
        Some("https://docs.team.example/search?q=rust%20core".into())
    );
    let forged = SearchScopeInfo {
        url: "https://evil.example/?q=%s".into(),
        ..scope.clone()
    };
    assert_eq!(omnibox.scoped_search_url(forged, "x".into()), None);

    let renamed = omnibox
        .save_site_search(
            Some(search.id.clone()),
            "Team Docs 2".into(),
            "td".into(),
            "https://docs.team.example/search?q=%s".into(),
            "#D97757".into(),
        )
        .unwrap();
    assert!(matches!(renamed, SiteSearchSave::Saved { .. }));
    assert_eq!(omnibox.site_searches()[0].name, "Team Docs 2");
    assert!(omnibox.remove_site_search(search.id.clone()).unwrap());
    assert!(!omnibox.remove_site_search(search.id).unwrap());
    assert!(omnibox.keyword_search_scope("td".into()).is_none());
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scoped_search_urls_need_a_template_and_a_valid_expansion() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let omnibox = core.omnibox();
    let saved = omnibox
        .save_site_search(
            None,
            "Team Docs".into(),
            "td".into(),
            "https://docs.team.example/search?q=%s".into(),
            String::new(),
        )
        .unwrap();
    assert!(matches!(saved, SiteSearchSave::Saved { .. }));
    let scope = omnibox.keyword_search_scope("td".into()).unwrap();
    for kind in [SearchScopeKind::Site, SearchScopeKind::Engine] {
        let empty = SearchScopeInfo {
            kind,
            url: String::new(),
            ..scope.clone()
        };
        assert_eq!(omnibox.scoped_search_url(empty, "x".into()), None);
    }
    let history = SearchScopeInfo {
        kind: SearchScopeKind::History,
        url: String::new(),
        ..scope.clone()
    };
    assert!(omnibox.scoped_search_url(history, "x".into()).is_some());
    let twice = omnibox
        .save_site_search(
            None,
            "Twice".into(),
            "tw".into(),
            "https://twice.example/?a=%s&b=%s".into(),
            String::new(),
        )
        .unwrap();
    let SiteSearchSave::Saved { search: twice } = twice else {
        panic!("not saved: {twice:?}");
    };
    let twice_scope = omnibox.keyword_search_scope("tw".into()).unwrap();
    assert_eq!(
        twice_scope.custom_site_id.as_deref(),
        Some(twice.id.as_str())
    );
    assert_eq!(
        omnibox.scoped_search_url(twice_scope.clone(), "\u{4e2d}".repeat(2048)),
        None
    );
    assert_eq!(
        omnibox.scoped_search_url(twice_scope, "a b".into()),
        Some("https://twice.example/?a=a%20b&b=a%20b".into())
    );
    assert!(omnibox.remove_site_search(twice.id).unwrap());
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_list_and_hidden_elements_round_trip_through_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let reading = core.reading_list();
    let item = reading
        .add("https://later.example/".into(), "Later".into())
        .await
        .unwrap();
    assert_eq!(item.read_ms, None);
    assert!(
        reading
            .add("data:text/html,hi".into(), "x".into())
            .await
            .is_err()
    );
    for bad in ["https://", "javascript:alert(1)", "about:blank"] {
        assert!(reading.add(bad.into(), "x".into()).await.is_err(), "{bad}");
    }
    let normalized = reading
        .add("https://u:p@LATER.example".into(), "Later".into())
        .await
        .unwrap();
    assert_eq!(normalized.url, "https://later.example/");
    assert!(reading.mark_read(item.url.clone(), true).await.unwrap());
    assert_eq!(reading.list(true, 10).await.unwrap(), Vec::new());
    assert_eq!(reading.list(false, 10).await.unwrap().len(), 1);
    assert_eq!(reading.remove(vec![item.url]).await.unwrap(), 1);

    let hidden = core.hidden_elements();
    hidden
        .add("Site.Example".into(), "div.cookie-wall".into())
        .await
        .unwrap();
    assert!(
        hidden
            .add("site.example".into(), "</style><script>".into())
            .await
            .is_err()
    );
    assert_eq!(hidden.list("site.example".into()).await.unwrap().len(), 1);
    assert_eq!(hidden.hosts().await.unwrap(), ["site.example"]);
    assert_eq!(
        hidden.clear_for_host("site.example".into()).await.unwrap(),
        1
    );
    core.close().await.unwrap();
}

#[test]
fn air_traffic_rules_match_like_the_mac_and_skip_bad_rules() {
    let rules = vec![
        LinkRule {
            id: "off".into(),
            enabled: false,
            condition: LinkRuleCondition::Any,
        },
        LinkRule {
            id: "bad".into(),
            enabled: true,
            condition: LinkRuleCondition::Contains { text: "/".into() },
        },
        LinkRule {
            id: "github".into(),
            enabled: true,
            condition: LinkRuleCondition::Site {
                host: "github.com".into(),
            },
        },
        LinkRule {
            id: "docs".into(),
            enabled: true,
            condition: LinkRuleCondition::Pattern {
                pattern: "https://*.example.com/docs/*".into(),
            },
        },
    ];
    assert_eq!(
        match_air_traffic_rule(rules.clone(), "https://gist.github.com/x".into()).as_deref(),
        Some("github")
    );
    assert_eq!(
        match_air_traffic_rule(
            rules.clone(),
            "https://slack-redir.net/link?url=https%3A%2F%2Fgithub.com%2Fa".into()
        )
        .as_deref(),
        Some("github")
    );
    assert_eq!(
        match_air_traffic_rule(rules.clone(), "https://api.example.com/docs/v1".into()).as_deref(),
        Some("docs")
    );
    assert_eq!(
        match_air_traffic_rule(rules.clone(), "https://evilgithub.com/".into()),
        None
    );
    assert_eq!(
        match_air_traffic_rule(rules.clone(), "https://github.com/\u{202e}".into()),
        None
    );
    assert_eq!(
        match_air_traffic_rule(rules, "https://me:pw@GitHub.com/a".into()).as_deref(),
        Some("github")
    );
    let any = vec![LinkRule {
        id: "any".into(),
        enabled: true,
        condition: LinkRuleCondition::Any,
    }];
    for bad in [
        "javascript:alert(1)",
        "javascript://github.com/%0aalert(1)",
        "data:text/html,hi",
        "https://",
        "not a url",
        "ardia://settings",
    ] {
        assert_eq!(
            match_air_traffic_rule(any.clone(), bad.into()),
            None,
            "{bad}"
        );
    }
    assert_eq!(
        match_air_traffic_rule(any, "https://x.example/".into()).as_deref(),
        Some("any")
    );
    assert!(
        link_rule_problem(LinkRuleCondition::Pattern {
            pattern: " ".into()
        })
        .is_some()
    );
    assert_eq!(
        link_rule_problem(LinkRuleCondition::Site {
            host: "github.com".into()
        }),
        None
    );
}

#[test]
fn equivalent_ipv6_spellings_match_the_same_air_traffic_rule() {
    let rule = LinkRule {
        id: "docs".into(),
        enabled: true,
        condition: LinkRuleCondition::Pattern {
            pattern: "https://[2001:0db8:0:0:0:0:0:1]:8443/docs/*".into(),
        },
    };
    assert_eq!(link_rule_problem(rule.condition.clone()), None);
    assert_eq!(
        match_air_traffic_rule(
            vec![rule.clone()],
            "https://[2001:db8::1]:8443/docs/a".into()
        ),
        Some("docs".into())
    );
    assert_eq!(
        match_air_traffic_rule(vec![rule], "https://[2001:db8::1]/docs/a".into()),
        None
    );
}

#[test]
fn malformed_air_traffic_pattern_hosts_are_rejected() {
    for pattern in [
        "https://[oops]/*",
        "https://docs.example?query/*",
        "https://docs.example#part/*",
        "https://*../*",
    ] {
        assert!(
            link_rule_problem(LinkRuleCondition::Pattern {
                pattern: pattern.into()
            })
            .is_some(),
            "{pattern}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reopening_across_spaces_reports_the_space_it_switched_to() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let tabs = core.tabs();
    let spaces = |current: &str| TabSpaces {
        current: Some(current.into()),
        default_id: Some("home".into()),
        known: vec!["home".into(), "work".into()],
    };
    tabs.set_spaces(spaces("home")).unwrap();
    let home = open(&tabs, "https://home.example/", 1);
    tabs.apply(TabAction::Close { id: home.clone() }, 2)
        .unwrap();
    tabs.set_spaces(spaces("work")).unwrap();
    let change = tabs.apply(TabAction::ReopenLastClosed, 3).unwrap();
    assert_eq!(change.selected_id.as_deref(), Some(home.as_str()));
    assert_eq!(change.spaces, Some(spaces("home")));
    assert_eq!(change.spaces.as_ref(), Some(&tabs.snapshot().spaces));
    let unchanged = tabs.apply(TabAction::Select { id: Some(home) }, 4).unwrap();
    assert_eq!(unchanged.spaces, None);
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tab_groups_round_trip_through_the_core_and_tidy_keeps_every_tab() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let tabs = core.tabs();
    let groups = core.tab_groups();
    let a = open(&tabs, "https://github.com/a", 1);
    let b = open(&tabs, "https://github.com/b", 2);
    let c = open(&tabs, "https://other.example/", 3);
    let before = groups.revision();
    let tidied = groups
        .tidy(vec![a.clone(), b.clone(), c.clone()], 4)
        .unwrap();
    assert_eq!((tidied.created, tidied.tabs), (1, 2));
    assert!(groups.revision() > before);
    let listed = groups.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].tab_ids, vec![a.clone(), b.clone()]);
    assert!(groups.rename(listed[0].id.clone(), "Code".into()).unwrap());
    assert!(groups.rename(listed[0].id.clone(), " ".into()).is_err());
    assert!(groups.set_collapsed(listed[0].id.clone(), true).unwrap());
    assert!(
        groups
            .add_tabs(listed[0].id.clone(), vec![c.clone()])
            .unwrap()
    );
    assert!(groups.remove_tabs(vec![a.clone()]).unwrap());
    assert!(groups.ungroup(listed[0].id.clone()).unwrap());
    assert_eq!(groups.list(), []);
    assert_eq!(tabs.snapshot().open.len(), 3);
    assert!(
        groups
            .create(String::new(), vec!["missing".into()], 5)
            .is_err()
    );
    core.close().await.unwrap();
}
