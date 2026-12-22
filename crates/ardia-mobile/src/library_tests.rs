use std::time::Duration;

use ardia_mobile_store::history::{HistoryChange, Transition, VisitInput};
use ardia_mobile_store::{OpenRequest, TabAction, TabOrigin, TabSpaces};
use ardia_mobile_sync::companion::view::ViewProfile;

use super::*;
use crate::delivery_tests::{Rig, count_ops};
use crate::tests::{config, phone_browsing};

async fn next_matching(events: &EventStream, wanted: fn(&CoreEvent) -> bool) -> Option<CoreEvent> {
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(500), events.next()).await
    {
        if wanted(&event) {
            return Some(event);
        }
    }
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spaces_take_their_names_from_sync_and_count_open_tabs() {
    let rig = Rig::new().await;
    let tabs = rig.core.tabs();
    assert_eq!(tabs.spaces(), Vec::new());
    let unnamed = tabs.spaces_revision();
    let events = rig.core.events();
    let (_session, profile) = rig.paired().await;
    assert_eq!(
        next_matching(&events, |e| matches!(e, CoreEvent::SpacesChanged)).await,
        Some(CoreEvent::SpacesChanged)
    );
    assert!(tabs.spaces_revision() > unnamed);
    tabs.set_spaces(TabSpaces {
        current: Some(profile.clone()),
        default_id: Some(profile.clone()),
        known: vec![profile.clone()],
    })
    .unwrap();
    tabs.apply(
        TabAction::Open {
            request: OpenRequest::new("https://counted.example/", TabOrigin::Typed),
        },
        1,
    )
    .unwrap();
    let spaces = tabs.spaces();
    let space = spaces.iter().find(|s| s.id == profile).unwrap();
    assert_ne!(space.name, "");
    assert!(space.is_current);
    assert!(space.is_default);
    assert_eq!(space.open_tabs, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bookmark_added_on_the_phone_reaches_the_mac_once() {
    let rig = Rig::new().await;
    let (session, profile) = rig.paired().await;
    let added = rig
        .core
        .bookmarks()
        .add(
            "https://added.example/".to_owned(),
            "Added".to_owned(),
            None,
        )
        .await
        .unwrap();
    assert_ne!(added.item_id, "");
    assert_eq!(added.report.map(|r| r.delivered), Some(1));
    session.cycle(phone_browsing(), false, None).await.unwrap();
    let ops = rig.published(&profile);
    assert_eq!(count_ops(&ops, "bm:", "https://added.example/"), 1);
    let refused = rig
        .core
        .bookmarks()
        .add("javascript:alert(1)".to_owned(), "Bad".to_owned(), None)
        .await;
    assert!(refused.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adding_a_bookmark_needs_the_app_group() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let result = core
        .bookmarks()
        .add("https://a.example/".to_owned(), "A".to_owned(), None)
        .await;
    assert!(matches!(result, Err(CoreError::InvalidInput { .. })));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn library_lists_page_through_the_core_and_changes_arrive_as_events() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let events = core.events();
    let history = core.history();
    let visit = history
        .record_visit(VisitInput {
            url: "https://day.example/".to_owned(),
            title: "Day".to_owned(),
            transition: Transition::Typed,
            space_id: None,
            visited_ms: 3 * 86_400_000,
            is_private: false,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        next_matching(&events, |e| matches!(e, CoreEvent::HistoryChanged { .. })).await,
        Some(CoreEvent::HistoryChanged {
            change: HistoryChange::Added {
                visit: visit.clone()
            }
        })
    );
    let days = history.days(None, String::new(), 50, 3600).await.unwrap();
    assert_eq!(days.days.len(), 1);
    assert_eq!(days.days[0].day_start_ms, 3 * 86_400_000 - 3_600_000);
    assert!(
        history
            .days(None, String::new(), 50, 19 * 3600)
            .await
            .is_err()
    );
    assert_eq!(history.delete_visits(vec![visit.id]).await.unwrap(), 1);

    let tabs = core.tabs();
    let opened = tabs
        .apply(
            TabAction::Open {
                request: OpenRequest::new("https://closed.example/", TabOrigin::Typed),
            },
            1,
        )
        .unwrap()
        .opened
        .unwrap();
    tabs.apply(
        TabAction::Close {
            id: opened.id.clone(),
        },
        2,
    )
    .unwrap();
    assert_eq!(tabs.recently_closed(5)[0].id, opened.id);
    let archived = tabs
        .archive_page(None, String::new(), None, 10)
        .await
        .unwrap();
    assert_eq!(archived.len(), 1);

    let downloads = core.downloads();
    assert_eq!(downloads.page(None, 10).await.unwrap(), Vec::new());
}

fn visit_to(url: &str) -> VisitInput {
    VisitInput {
        url: url.to_owned(),
        title: String::new(),
        transition: Transition::Typed,
        space_id: None,
        visited_ms: 1,
        is_private: false,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_history_delete_says_icons_may_be_unlisted_and_a_visit_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let history = core.history();
    let page = "https://gone.example/";
    for delete in 0..6 {
        let events = core.events();
        let visit = history.record_visit(visit_to(page)).await.unwrap().unwrap();
        history
            .amend_visit(visit.id, None, Some("Gone".to_owned()))
            .await
            .unwrap();
        let pages = vec![page.to_owned()];
        match delete {
            0 => {
                history.delete_visits(vec![visit.id]).await.unwrap();
            }
            1 => {
                let scope = HistoryScope::NoSpace;
                history.delete_urls(pages, scope).await.unwrap();
            }
            2 => {
                history.delete_range(0, 2).await.unwrap();
            }
            3 => {
                history.clear().await.unwrap();
            }
            4 => core.prune().await.unwrap(),
            _ => {
                let receipt = "a".repeat(64);
                let removal = history.apply_legacy_removal(pages, None, false, receipt);
                removal.await.unwrap();
            }
        }
        let mut kinds = Vec::new();
        while kinds.last() != Some(&true) {
            let next = tokio::time::timeout(Duration::from_secs(5), events.next()).await;
            kinds.push(next.expect("a delete unlists icons") == Some(CoreEvent::IconsUnlisted));
        }
        assert_eq!(kinds, [false, false, false, true], "{delete}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_synced_row_the_phones_show_lists_its_icon() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let pin = |name: &str| {
        serde_json::json!({
            "key": name, "title": "", "url": format!("https://{name}.example/a"),
            "icon": format!("https://{name}.example/icon.png"), "folder": null,
        })
    };
    let mut tile = pin("tile");
    tile["folder"] = serde_json::json!([pin("tile-folder")]);
    let bookmark = |url: Option<&str>, children: serde_json::Value| {
        serde_json::json!({
            "key": "", "title": "", "url": url, "added": 0.0, "root": null, "children": children,
        })
    };
    let folder = bookmark(
        None,
        serde_json::json!([bookmark(
            Some("https://bookmark.example/a"),
            serde_json::Value::Null
        )]),
    );
    let profile: ViewProfile = serde_json::from_value(serde_json::json!({
        "syncId": "home", "name": "Home", "color": null, "icon": null, "isDefault": true,
        "theme": null, "sendTargets": [], "loginsOwner": "",
        "deviceTabs": [{
            "deviceId": "mac", "deviceName": "Mac", "kind": "mac", "lastSeen": null,
            "tabs": [{ "url": "https://mac-tab.example/a", "title": "" }],
        }],
        "pinned": {
            "tiles": [tile],
            "sections": [{ "group": {
                "key": "", "name": "", "icon": null, "color": null,
                "items": [{ "tab": pin("nested-pin") }],
            }}],
        },
        "bookmarks": [folder],
        "history": [{
            "url": "https://not-shown.example/", "title": "", "visits": 1.0, "lastVisit": 1.0,
        }],
    }))
    .unwrap();
    let mut listed = core
        .history()
        .listed_icons(
            vec![profile],
            vec!["https://allowed.example?a://b".to_owned()],
        )
        .await
        .unwrap();
    listed.sites.sort();
    listed.icons.sort();
    let of = |names: &[&str], path: &str| -> Vec<String> {
        names
            .iter()
            .map(|name| format!("https://{name}.example{path}"))
            .collect()
    };
    let pins = ["nested-pin", "tile-folder", "tile"];
    let pages = [&["allowed", "bookmark", "mac-tab"][..], &pins].concat();
    assert_eq!(listed.sites, of(&pages, ""));
    assert_eq!(listed.icons, of(&pins, "/icon.png"));
}
