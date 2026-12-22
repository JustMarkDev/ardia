use std::path::Path;
use std::sync::Arc;

use ardia_browsing_core::adaptive_dark::SiteChoice;
use ardia_mobile_store::hidden_elements::MOST_SELECTORS_PER_HOST;
use ardia_mobile_store::{
    OpenRequest, SettingKey, SettingValue, Store, StoreError, StoreEvent, TabAction, TabOrigin,
};
use ardia_omnibox::site_search::CustomSiteSearch;
use parking_lot::Mutex;

fn watched_store(dir: &Path) -> (Store, Arc<Mutex<Vec<StoreEvent>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let store = Store::open(dir, false, Arc::new(move |event| sink.lock().push(event))).unwrap();
    (store, seen)
}

fn open_tab(store: &Store, url: &str, now: i64) -> String {
    let request = OpenRequest::new(url, TabOrigin::Typed);
    store
        .apply(TabAction::Open { request }, now)
        .unwrap()
        .opened
        .unwrap()
        .id
}

fn open_private(store: &Store, url: &str, now: i64) -> String {
    let request = OpenRequest {
        is_private: true,
        ..OpenRequest::new(url, TabOrigin::Typed)
    };
    store
        .apply(TabAction::Open { request }, now)
        .unwrap()
        .opened
        .unwrap()
        .id
}

#[test]
fn any_closed_tab_reopens_by_id_and_private_tabs_are_never_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = watched_store(dir.path());
    let a = open_tab(&store, "https://a.example/", 1);
    let b = open_tab(&store, "https://b.example/", 2);
    let c = open_tab(&store, "https://c.example/", 3);
    let secret = open_private(&store, "https://secret.example/", 4);
    store.apply(TabAction::CloseAll, 10).unwrap();
    store
        .apply(TabAction::Close { id: secret.clone() }, 11)
        .unwrap();
    let closed: Vec<String> = store
        .recently_closed(10)
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(closed.len(), 3);
    assert!(!closed.contains(&secret));

    let reopened = store.reopen_closed_tab(&b, 12).unwrap();
    assert_eq!(reopened.reopened, std::slice::from_ref(&b));
    assert_eq!(reopened.selected_id, Some(b.clone()));
    assert!(reopened.can_reopen);
    assert!(store.reopen_closed_tab(&b, 13).unwrap().reopened.is_empty());
    assert!(
        store
            .reopen_closed_tab(&secret, 13)
            .unwrap()
            .reopened
            .is_empty()
    );
    assert!(store.reopen_closed_tab("", 13).is_err());

    let rest = store.apply(TabAction::ReopenLastClosed, 14).unwrap();
    let mut rest_ids = rest.reopened;
    rest_ids.sort();
    let mut expected = vec![a, c];
    expected.sort();
    assert_eq!(rest_ids, expected);
    assert!(!rest.can_reopen);
    drop(store);
    let (reopened_store, _) = watched_store(dir.path());
    assert!(reopened_store.recently_closed(10).is_empty());
    assert!(reopened_store.snapshot().privates.is_empty());
}

#[test]
fn duplicate_tabs_close_to_one_copy_and_come_back_with_undo() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = watched_store(dir.path());
    let first = open_tab(&store, "https://a.example/", 1);
    let other = open_tab(&store, "https://b.example/", 2);
    let second = open_tab(&store, "https://a.example/#", 3);
    let third = open_tab(&store, "https://a.example", 4);
    open_tab(&store, "https://app.example/#/inbox", 5);
    open_tab(&store, "https://app.example/#/settings", 6);
    open_tab(&store, "https://mail.example/mail/u/0/#inbox", 7);
    open_tab(&store, "https://mail.example/mail/u/0/#spam", 8);
    open_tab(&store, "https://a.example/#top", 9);
    store
        .apply(
            TabAction::Select {
                id: Some(second.clone()),
            },
            10,
        )
        .unwrap();
    assert_eq!(store.duplicate_tab_ids(&[]), [first.clone(), third.clone()]);
    let closed = store.close_duplicate_tabs(&[], 11).unwrap();
    assert_eq!(closed.delta.ended_pages, [first, third]);
    assert_eq!(closed.selected_id, Some(second));
    assert!(store.duplicate_tab_ids(&[]).is_empty());
    assert_eq!(store.snapshot().open.len(), 7);
    assert!(store.snapshot().open.iter().any(|t| t.id == other));
    let undone = store.apply(TabAction::ReopenLastClosed, 12).unwrap();
    assert_eq!(undone.reopened.len(), 2);
    assert_eq!(store.snapshot().open.len(), 9);
    let nothing = store.close_duplicate_tabs(&[], 13);
    assert!(nothing.is_ok());
}

#[test]
fn adaptive_dark_sites_follow_the_mac_rules_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let (store, seen) = watched_store(dir.path());
    let page = "https://Docs.Example.com/guide";
    assert_eq!(store.adaptive_dark_choice(page), SiteChoice::Default);
    assert!(!store.adaptive_dark_applies(page, true));

    let on = store.toggle_adaptive_dark_site(page).unwrap();
    assert_eq!(
        (on.site.as_str(), on.on, on.kept),
        ("docs.example.com", true, Some(true))
    );
    assert_eq!(store.adaptive_dark_choice(page), SiteChoice::On);
    assert!(store.adaptive_dark_applies(page, true));
    assert!(!store.adaptive_dark_applies(page, false));
    assert!(!store.adaptive_dark_applies("https://other.example/", true));
    assert!(seen.lock().iter().any(|e| matches!(
        e,
        StoreEvent::SettingsChanged { keys } if keys == &[SettingKey::AdaptiveDarkSites]
    )));

    store
        .set_setting(SettingKey::NightShade, &SettingValue::Text("always".into()))
        .unwrap();
    assert!(store.adaptive_dark_applies("https://other.example/", false));
    let off = store.toggle_adaptive_dark_site(page).unwrap();
    assert_eq!((off.on, off.kept), (false, Some(false)));
    assert!(!store.adaptive_dark_applies(page, true));
    assert!(store.toggle_adaptive_dark_site("ardia://settings").is_err());
    store.flush().unwrap();
    drop(store);

    let (reopened, _) = watched_store(dir.path());
    assert_eq!(reopened.adaptive_dark_choice(page), SiteChoice::Off);
    assert!(
        reopened
            .reset_adaptive_dark_site("DOCS.example.com")
            .unwrap()
    );
    assert!(
        !reopened
            .reset_adaptive_dark_site("docs.example.com")
            .unwrap()
    );
    assert!(reopened.adaptive_dark_sites().is_empty());
    assert!(reopened.reset_adaptive_dark_site("not a host").is_err());
}

#[test]
fn custom_site_searches_are_stored_only_when_clean() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = watched_store(dir.path());
    assert!(store.custom_site_searches().is_empty());
    let docs = CustomSiteSearch {
        id: "s1".into(),
        name: "Docs".into(),
        keyword: "docs".into(),
        url: "https://docs.example/search?q=%s".into(),
        brand_color: None,
    };
    let added = store
        .update_custom_site_searches(|sites| {
            sites.push(docs.clone());
            sites.len()
        })
        .unwrap();
    assert_eq!(added, 1);
    assert_eq!(store.custom_site_searches(), std::slice::from_ref(&docs));
    let refused = store.update_custom_site_searches(|sites| {
        sites.push(CustomSiteSearch {
            id: "s2".into(),
            url: "javascript:alert(%s)".into(),
            keyword: "bad".into(),
            ..docs.clone()
        });
    });
    assert_eq!(refused, Err(StoreError::Invalid("setting value")));
    assert_eq!(store.custom_site_searches(), [docs]);
    store.update_custom_site_searches(Vec::clear).unwrap();
    assert!(store.custom_site_searches().is_empty());
}

#[test]
fn the_reading_list_adds_marks_and_removes_pages() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = watched_store(dir.path());
    let first = store
        .add_to_reading_list("https://a.example/post", "A \u{202e}post", 10)
        .unwrap();
    assert_eq!(first.read_ms, None);
    store
        .add_to_reading_list("https://b.example/", "B", 20)
        .unwrap();
    assert!(
        store
            .add_to_reading_list("javascript:alert(1)", "x", 30)
            .is_err()
    );
    assert!(
        store
            .add_to_reading_list("file:///etc/passwd", "x", 30)
            .is_err()
    );
    let urls: Vec<String> = store
        .reading_list(false, 10)
        .unwrap()
        .into_iter()
        .map(|item| item.url)
        .collect();
    assert_eq!(urls, ["https://b.example/", "https://a.example/post"]);

    assert!(
        store
            .mark_reading_item("https://a.example/post", true, 40)
            .unwrap()
    );
    assert!(
        !store
            .mark_reading_item("https://missing.example/", true, 40)
            .unwrap()
    );
    let unread = store.reading_list(true, 10).unwrap();
    assert_eq!(unread.len(), 1);
    let all = store.reading_list(false, 10).unwrap();
    let read = all
        .iter()
        .find(|i| i.url == "https://a.example/post")
        .unwrap();
    assert_eq!(read.read_ms, Some(40));
    assert!(!read.title.contains('\u{202e}'));

    let again = store
        .add_to_reading_list("https://a.example/post", "A again", 50)
        .unwrap();
    assert_eq!((again.read_ms, again.added_ms), (None, 50));
    assert_eq!(store.reading_list(false, 10).unwrap().len(), 2);
    assert_eq!(
        store
            .remove_from_reading_list(vec!["https://a.example/post".into()])
            .unwrap(),
        1
    );
    assert_eq!(store.reading_list(false, 10).unwrap().len(), 1);
}

#[test]
fn hidden_elements_are_per_host_validated_and_capped() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = watched_store(dir.path());
    let added = store
        .add_hidden_element("News.Example.com", " .promo ", 1)
        .unwrap();
    assert_eq!(
        (added.host.as_str(), added.selector.as_str()),
        ("news.example.com", ".promo")
    );
    let again = store
        .add_hidden_element("news.example.com", "\t.promo\n", 2)
        .unwrap();
    assert_eq!(again, added);
    assert_eq!(again.added_ms, 1);
    assert!(
        store
            .add_hidden_element("news.example.com", "\u{a0}.promo", 2)
            .is_err()
    );
    store
        .add_hidden_element("other.example", "aside[data-ad=\"1\"]", 3)
        .unwrap();
    assert!(
        store
            .add_hidden_element("news.example.com", ".a{} body{display:none", 4)
            .is_err()
    );
    assert!(store.add_hidden_element("bad host", ".x", 4).is_err());
    let listed = store.hidden_elements("news.example.com").unwrap();
    assert_eq!(listed, [added]);
    assert_eq!(
        store.hidden_element_hosts().unwrap(),
        ["news.example.com", "other.example"]
    );
    for index in 1..MOST_SELECTORS_PER_HOST {
        store
            .add_hidden_element("news.example.com", &format!(".item-{index}"), 5)
            .unwrap();
    }
    assert!(matches!(
        store.add_hidden_element("news.example.com", ".one-too-many", 6),
        Err(StoreError::TooLarge { .. })
    ));
    assert!(
        store
            .add_hidden_element("news.example.com", ".promo", 6)
            .is_ok()
    );
    assert!(
        store
            .remove_hidden_element("news.example.com", "\r\n.promo\x0c")
            .unwrap()
    );
    assert_eq!(
        u32::try_from(store.clear_hidden_elements("NEWS.example.com").unwrap()).unwrap(),
        MOST_SELECTORS_PER_HOST - 1
    );
    assert!(
        store
            .hidden_elements("news.example.com")
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.hidden_elements("other.example").unwrap().len(), 1);
}

#[test]
fn concurrent_setting_updates_persist_what_memory_holds() {
    let dir = tempfile::tempdir().unwrap();
    let (store, seen) = watched_store(dir.path());
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let store = &store;
            scope.spawn(move || {
                let page = format!("https://site-{thread}.example/");
                for _ in 0..25 {
                    store.toggle_adaptive_dark_site(&page).unwrap();
                }
            });
        }
    });
    let in_memory = store.adaptive_dark_sites();
    assert_eq!(in_memory.len(), 8);
    store.update_custom_site_searches(Vec::clear).unwrap();
    seen.lock().clear();
    assert!(!store.reset_adaptive_dark_site("absent.example").unwrap());
    store
        .update_custom_site_searches(|sites| sites.retain(|site| site.id != "absent"))
        .unwrap();
    assert!(seen.lock().is_empty());
    store.flush().unwrap();
    drop(store);
    let (reopened, _) = watched_store(dir.path());
    assert_eq!(reopened.adaptive_dark_sites(), in_memory);
}

#[test]
fn reopening_a_closed_tab_selects_its_space_in_the_deck() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = watched_store(dir.path());
    let spaces = |current: &str| ardia_mobile_store::TabSpaces {
        current: Some(current.into()),
        default_id: Some("home".into()),
        known: vec!["home".into(), "work".into()],
    };
    store.set_spaces(spaces("home")).unwrap();
    let home = open_tab(&store, "https://home.example/", 1);
    store
        .apply(TabAction::Close { id: home.clone() }, 2)
        .unwrap();
    store.set_spaces(spaces("work")).unwrap();
    let request = OpenRequest {
        space_id: Some("work".into()),
        ..OpenRequest::new("https://work.example/", TabOrigin::Typed)
    };
    let work = store
        .apply(TabAction::Open { request }, 3)
        .unwrap()
        .opened
        .unwrap();
    store.reopen_closed_tab(&home, 4).unwrap();
    let deck = store.deck();
    assert_eq!(deck.selected_id.as_deref(), Some(home.as_str()));
    assert!(deck.order.iter().any(|tab| tab.id == home));
    assert_eq!(deck.spaces.current.as_deref(), Some("home"));
    store
        .apply(
            TabAction::Close {
                id: work.id.clone(),
            },
            5,
        )
        .unwrap();
    store.apply(TabAction::ReopenLastClosed, 6).unwrap();
    assert_eq!(store.deck().spaces.current.as_deref(), Some("work"));
    assert!(store.deck().order.iter().any(|tab| tab.id == work.id));
}
