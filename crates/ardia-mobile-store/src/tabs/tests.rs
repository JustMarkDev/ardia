use super::*;
use proptest::prelude::*;
use std::cell::Cell;
use std::collections::HashSet;

thread_local! {
    static NEXT: Cell<u32> = const { Cell::new(0) };
}

fn next_id() -> String {
    NEXT.with(|n| {
        n.set(n.get() + 1);
        format!("T{}", n.get())
    })
}

fn open(
    data: &mut TabsData,
    url: &str,
    at: i64,
    private: bool,
    after: Option<&str>,
) -> (Tab, Delta) {
    let mut delta = Delta::default();
    let request = OpenRequest {
        is_private: private,
        after: after.map(str::to_owned),
        ..OpenRequest::new(url, TabOrigin::Typed)
    };
    let tab = data.open_tab(&request, at, next_id(), &mut delta);
    (tab, delta)
}

fn three() -> (TabsData, Tab, Tab, Tab) {
    let mut data = TabsData::default();
    let (a, _) = open(&mut data, "https://a.example/", 1, false, None);
    let (b, _) = open(&mut data, "https://b.example/", 2, false, None);
    let (c, _) = open(&mut data, "https://c.example/", 3, false, None);
    (data, a, b, c)
}

fn select(data: &mut TabsData, id: &str, at: i64) -> Delta {
    let mut delta = Delta::default();
    data.select(Some(id), at, &mut delta);
    delta
}

#[test]
fn opening_appends_selects_and_writes() {
    let mut data = TabsData::default();
    let (tab, delta) = open(&mut data, "https://a.example/", 10, false, None);
    assert_eq!(data.selected_id.as_deref(), Some(tab.id.as_str()));
    assert!(tab.position.abs() < f64::EPSILON);
    assert!(delta.put.iter().any(|t| t.id == tab.id));
    let (second, _) = open(&mut data, "https://b.example/", 11, false, None);
    assert!((second.position - POSITION_STEP).abs() < f64::EPSILON);
}

#[test]
fn opening_after_a_tab_goes_between_it_and_the_next() {
    let (mut data, a, b, _) = three();
    let (tab, _) = open(&mut data, "https://after.example/", 4, false, Some(&a.id));
    assert!(tab.position > a.position && tab.position < b.position);
    assert_eq!(data.open[1].id, tab.id);
}

#[test]
fn selecting_touches_both_tabs() {
    let (mut data, a, _, c) = three();
    let delta = select(&mut data, &a.id, 50);
    assert_eq!(data.find(&a.id).unwrap().last_active_ms, 50);
    assert_eq!(data.find(&c.id).unwrap().last_active_ms, 49);
    assert_eq!(delta.put.len(), 2);
}

#[test]
fn closing_the_selected_tab_archives_it_and_selects_its_neighbour() {
    let (mut data, _, b, c) = three();
    select(&mut data, &b.id, 4);
    let mut delta = Delta::default();
    data.close_tab(&b.id, 5, &mut delta);
    assert_eq!(delta.ended_pages, vec![b.id.clone()]);
    assert_eq!(data.selected_id.as_deref(), Some(c.id.as_str()));
    assert_eq!(data.archived_count, 1);
    assert_eq!(
        delta
            .put
            .iter()
            .find(|t| t.id == b.id)
            .unwrap()
            .archived_at_ms,
        Some(5)
    );
    assert_eq!(data.undo.len(), 1);
}

#[test]
fn tab_before_prefers_the_same_kind_in_use_order() {
    let (mut data, a, b, c) = three();
    select(&mut data, &a.id, 4);
    select(&mut data, &c.id, 5);
    assert_eq!(data.tab_before(&c.id).unwrap().id, a.id);
    let (private, _) = open(&mut data, "https://p.example/", 6, true, None);
    assert_eq!(data.tab_before(&private.id).unwrap().id, c.id);
    select(&mut data, &c.id, 7);
    assert_eq!(data.tab_before(&c.id).unwrap().id, a.id);
    assert_ne!(data.tab_before(&c.id).unwrap().id, b.id);
}

#[test]
fn closing_the_last_tab_leaves_nothing_selected() {
    let mut data = TabsData::default();
    let (only, _) = open(&mut data, "https://a.example/", 1, false, None);
    data.close_tab(&only.id, 2, &mut Delta::default());
    assert_eq!(data.selected_id, None);
    assert_eq!(data.open.len(), 0);
}

#[test]
fn reopening_puts_the_tab_back_and_selects_it() {
    let (mut data, _, b, _) = three();
    select(&mut data, &b.id, 4);
    data.close_tab(&b.id, 5, &mut Delta::default());
    let reopened = data.reopen_last_closed(6, &mut Delta::default());
    assert_eq!(reopened, vec![b.id.clone()]);
    assert_eq!(data.selected_id.as_deref(), Some(b.id.as_str()));
    assert_eq!(data.open[1].id, b.id);
    assert_eq!(data.open[1].archived_at_ms, None);
    assert_eq!(data.archived_count, 0);
    assert_eq!(data.undo.len(), 0);
}

#[test]
fn selecting_keeps_the_deck_in_tab_order() {
    let (mut data, a, b, c) = three();
    let (private, _) = open(&mut data, "https://p.example/", 4, true, None);
    let ids =
        |data: &TabsData| -> Vec<String> { data.deck_order().into_iter().map(|t| t.id).collect() };
    let before = ids(&data);
    assert_eq!(
        before,
        vec![a.id.clone(), b.id.clone(), c.id, private.id.clone()]
    );
    select(&mut data, &a.id, 5);
    select(&mut data, &b.id, 6);
    select(&mut data, &private.id, 7);
    select(&mut data, &a.id, 8);
    assert_eq!(ids(&data), before);
    let stack: Vec<String> = data.stack_order().into_iter().map(|t| t.id).collect();
    assert_eq!(
        stack,
        vec![
            before[2].clone(),
            b.id.clone(),
            private.id.clone(),
            a.id.clone()
        ]
    );
}

#[test]
fn reopening_after_close_all_restores_order_and_front_tab() {
    let (mut data, a, b, c) = three();
    select(&mut data, &c.id, 3);
    select(&mut data, &a.id, 4);
    select(&mut data, &b.id, 5);
    let order_before: Vec<String> = data.deck_order().into_iter().map(|t| t.id).collect();
    data.close_all(6, &mut Delta::default());
    assert_eq!(data.open.len(), 0);
    let reopened = data.reopen_last_closed(7, &mut Delta::default());
    assert_eq!(reopened.len(), 3);
    assert_eq!(data.selected_id.as_deref(), Some(b.id.as_str()));
    let ids: Vec<&str> = data.open.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec![a.id.as_str(), b.id.as_str(), c.id.as_str()]);
    let order_after: Vec<String> = data.deck_order().into_iter().map(|t| t.id).collect();
    assert_eq!(order_after, order_before);
}

#[test]
fn private_tabs_never_reach_the_delta() {
    let (mut data, _, b, _) = three();
    let (private, delta) = open(&mut data, "https://p.example/", 4, true, None);
    assert!(private.is_private);
    assert!(delta.put.iter().all(|t| !t.is_private));
    let (after_private, _) = open(&mut data, "https://q.example/", 5, false, Some(&private.id));
    assert!(after_private.is_private);
    let mut patch_delta = Delta::default();
    data.update(
        &private.id,
        &TabPatch {
            title: Some("x".into()),
            ..TabPatch::default()
        },
        &mut patch_delta,
    );
    assert_eq!(patch_delta.put.len(), 0);
    let mut close = Delta::default();
    data.close_all(6, &mut close);
    assert_eq!(data.privates.len(), 0);
    assert!(close.ended_pages.contains(&private.id));
    assert!(close.put.iter().any(|t| t.id == b.id));
}

#[test]
fn live_updates_patch_open_and_private_tabs_but_never_the_archive() {
    let (mut data, a, b, _) = three();
    let (private, _) = open(&mut data, "https://p.example/", 4, true, None);
    let mut close = Delta::default();
    data.archive = Some(Vec::new());
    data.archive_tabs(std::slice::from_ref(&b.id), false, 5, &mut close);
    let archived = data
        .archive
        .iter()
        .flatten()
        .find(|t| t.id == b.id)
        .cloned();
    assert!(archived.is_some());
    let patch = TabPatch {
        title: Some("Live".into()),
        ..TabPatch::default()
    };
    let mut delta = Delta::default();
    assert!(data.update_live(&b.id, &patch, &mut delta).is_none());
    assert!(delta.is_empty());
    assert_eq!(
        data.archive
            .iter()
            .flatten()
            .find(|t| t.id == b.id)
            .cloned(),
        archived
    );
    let (changed, tab) = data.update_live(&a.id, &patch, &mut delta).unwrap();
    assert!(changed);
    assert_eq!(tab.title, "Live");
    assert_eq!(
        delta.put.iter().map(|t| &t.title).collect::<Vec<_>>(),
        ["Live"]
    );
    let (changed, tab) = data.update_live(&private.id, &patch, &mut delta).unwrap();
    assert!(changed && tab.is_private);
    assert_eq!(delta.put.len(), 1);
    let (changed, _) = data.update_live(&a.id, &patch, &mut delta).unwrap();
    assert!(!changed);
}

#[test]
fn same_values_change_nothing() {
    let (mut data, a, _, _) = three();
    let mut delta = Delta::default();
    assert!(!data.update(
        &a.id,
        &TabPatch {
            url: Some(a.url.clone()),
            ..TabPatch::default()
        },
        &mut delta
    ));
    assert!(delta.is_empty());
}

#[test]
fn auto_archive_spares_the_viewed_and_fresh_tabs() {
    let (mut data, a, b, c) = three();
    select(&mut data, &c.id, 3);
    let day = AutoArchiveInterval::Day.duration_ms().unwrap();
    let mut delta = Delta::default();
    data.run_auto_archive(AutoArchiveInterval::Day, Vec::new(), day + 2, &mut delta);
    let archived: Vec<&str> = delta
        .put
        .iter()
        .filter(|t| t.archived_at_ms.is_some())
        .map(|t| t.id.as_str())
        .collect();
    assert!(archived.contains(&a.id.as_str()));
    assert!(!archived.contains(&c.id.as_str()));
    assert!(!archived.contains(&b.id.as_str()) || b.last_active_ms + day <= day + 2);
    assert_eq!(data.undo.len(), 0);
    let mut never = Delta::default();
    data.run_auto_archive(AutoArchiveInterval::Never, Vec::new(), i64::MAX, &mut never);
    assert!(never.is_empty());
}

#[test]
fn automatic_closes_spare_a_tab_in_use() {
    let (mut data, a, b, c) = three();
    select(&mut data, &c.id, 3);
    let in_use = vec![a.id.clone()];
    let mut archiving = Delta::default();
    data.clone().run_auto_archive(
        AutoArchiveInterval::Day,
        in_use.clone(),
        i64::MAX,
        &mut archiving,
    );
    assert_eq!(archiving.ended_pages, std::slice::from_ref(&b.id));
    for tab in &mut data.open {
        tab.url = "https://same.example/".to_owned();
    }
    assert_eq!(data.duplicate_ids(&[]), [a.id, b.id.clone()]);
    assert_eq!(data.duplicate_ids(&in_use), [b.id]);
}

#[test]
fn restoring_an_archived_tab_appends_and_selects_it() {
    let (mut data, a, _, c) = three();
    data.archive_tabs(
        std::slice::from_ref(&a.id),
        false,
        10,
        &mut Delta::default(),
    );
    let archived = Tab {
        archived_at_ms: Some(10),
        ..a.clone()
    };
    let mut delta = Delta::default();
    assert!(data.restore_archived(archived, 11, &mut delta));
    assert_eq!(data.open.last().unwrap().id, a.id);
    assert!(data.open.last().unwrap().position > c.position);
    assert_eq!(data.selected_id.as_deref(), Some(a.id.as_str()));
    assert_eq!(data.archived_count, 0);
}

#[test]
fn clearing_the_archive_keeps_undo_only_for_open_tabs() {
    let (mut data, a, b, _) = three();
    data.close_tab(&a.id, 4, &mut Delta::default());
    data.close_tab(&b.id, 5, &mut Delta::default());
    let mut delta = Delta::default();
    data.clear_archive(&mut delta);
    assert!(delta.clear_archived);
    assert_eq!(data.undo.len(), 0);
    assert_eq!(data.archived_count, 0);
}

#[test]
fn launch_selects_the_most_recent_tab() {
    let (data, _, _, c) = three();
    let launched = TabsData::launch(data.open, 0);
    assert_eq!(launched.selected_id.as_deref(), Some(c.id.as_str()));
}

#[test]
fn forgetting_everything_clears_every_list() {
    let (mut data, _, _, _) = three();
    open(&mut data, "https://p.example/", 4, true, None);
    let mut delta = Delta::default();
    data.forget_all(&mut delta);
    assert_eq!(delta.remove.len(), 3);
    assert_eq!(delta.ended_pages.len(), 4);
    assert!(delta.clear_archived);
    assert!(data.open.is_empty() && data.privates.is_empty() && data.undo.is_empty());
}

#[test]
fn moving_before_another_writes_only_that_tab() {
    let (mut data, a, b, c) = three();
    let mut delta = Delta::default();
    data.move_tab(&c.id, Some(&a.id), &mut delta);
    let ids: Vec<&str> = data.open.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec![c.id.as_str(), a.id.as_str(), b.id.as_str()]);
    assert_eq!(delta.put.len(), 1);
}

#[test]
fn moving_with_no_room_renumbers_and_keeps_order() {
    let (mut data, a, b, c) = three();
    data.open[0].position = 0.0;
    data.open[1].position = 1e-7;
    data.open[2].position = 2e-7;
    let mut delta = Delta::default();
    data.move_tab(&c.id, Some(&b.id), &mut delta);
    let ids: Vec<&str> = data.open.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec![a.id.as_str(), c.id.as_str(), b.id.as_str()]);
    assert_eq!(delta.put.len(), 3);
    assert!(data.open.windows(2).all(|w| w[0].position < w[1].position));
}

#[test]
fn spaces_filter_the_deck_and_reselect() {
    let (mut data, a, b, _) = three();
    data.move_to_space(&a.id, Some("work".into()), &mut Delta::default());
    data.set_spaces(TabSpaces {
        current: Some("work".into()),
        default_id: Some("home".into()),
        known: vec!["home".into(), "work".into()],
    });
    let shown: Vec<String> = data.space_tabs().map(|t| t.id.clone()).collect();
    assert_eq!(shown, vec![a.id.clone()]);
    assert_eq!(data.selected_id.as_deref(), Some(a.id.as_str()));
    assert!(!shown.contains(&b.id));
}

#[test]
fn received_tabs_open_once_in_send_order() {
    let mut data = TabsData::default();
    let incoming = vec![
        IncomingTab {
            key: "k2".into(),
            url: "https://two.example/".into(),
            title: "Two".into(),
            from_device: Some("mac".into()),
            sent_ms: 2,
            space_id: None,
        },
        IncomingTab {
            key: "k1".into(),
            url: "https://one.example/".into(),
            title: "One".into(),
            from_device: Some("mac".into()),
            sent_ms: 1,
            space_id: None,
        },
        IncomingTab {
            key: "k3".into(),
            url: "javascript:alert(1)".into(),
            title: "Bad".into(),
            from_device: None,
            sent_ms: 3,
            space_id: None,
        },
    ];
    let mut id = next_id;
    let opened = data.receive_tabs(
        &incoming,
        &HashSet::new(),
        10,
        &mut id,
        &mut Delta::default(),
    );
    assert_eq!(
        opened.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        vec!["One", "Two"]
    );
    assert_eq!(data.selected_id, None);
    let again = data.receive_tabs(
        &incoming,
        &HashSet::new(),
        11,
        &mut id,
        &mut Delta::default(),
    );
    assert_eq!(again.len(), 0);
}

#[test]
fn shared_tabs_are_idempotent_by_key() {
    let mut data = TabsData::default();
    let shared = SharedTab {
        key: "share-1".into(),
        url: "https://s.example/".into(),
        title: "S".into(),
        space_id: None,
        selecting: false,
    };
    assert!(
        data.add_shared_tab(
            &shared,
            &HashSet::new(),
            1,
            next_id(),
            &mut Delta::default()
        )
        .is_some()
    );
    assert!(
        data.add_shared_tab(
            &shared,
            &HashSet::new(),
            2,
            next_id(),
            &mut Delta::default()
        )
        .is_none()
    );
}

#[test]
fn search_tabs_ignores_case_and_accents_and_finds_incognito() {
    let tab = Tab {
        id: "x".into(),
        url: "https://cafe.example/".into(),
        title: "Café Crème".into(),
        created_ms: 0,
        last_active_ms: 0,
        archived_at_ms: None,
        position: 0.0,
        space_id: None,
        favicon_url: None,
        theme_color: None,
        snapshot_file: None,
        origin: TabOrigin::Typed,
        received_key: None,
        received_from_device: None,
        pinned_key: None,
        is_private: true,
    };
    assert!(tab_matches_query(&tab, "creme"));
    assert!(tab_matches_query(&tab, "CAFÉ"));
    assert!(tab_matches_query(&tab, "incognito"));
    assert!(!tab_matches_query(&tab, "tea"));
}

#[test]
fn pinned_tabs_match_by_key_then_address() {
    let (data, a, _, _) = three();
    let mut open_tabs = data.open;
    open_tabs[0].pinned_key = Some("pin".into());
    let (found, kind) =
        tab_for_remote(&open_tabs, "https://elsewhere.example/", None, Some("pin")).unwrap();
    assert_eq!(found.id, a.id);
    assert_eq!(kind, PinnedMatchKind::MovedOn);
    let (_, kind) = tab_for_remote(&open_tabs, "https://b.example/", None, None).unwrap();
    assert_eq!(kind, PinnedMatchKind::SameAddress);
}

#[derive(Clone, Debug)]
enum Step {
    Open { private: bool, after: usize },
    Select(usize),
    Close(usize),
    Move(usize, usize),
    Reopen,
    CloseAll,
    AutoArchive(i64),
    Restore,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (any::<bool>(), 0usize..12).prop_map(|(private, after)| Step::Open { private, after }),
        (0usize..12).prop_map(Step::Select),
        (0usize..12).prop_map(Step::Close),
        (0usize..12, 0usize..12).prop_map(|(a, b)| Step::Move(a, b)),
        Just(Step::Reopen),
        Just(Step::CloseAll),
        (0i64..200_000_000).prop_map(Step::AutoArchive),
        Just(Step::Restore),
    ]
}

fn pick(data: &TabsData, index: usize) -> Option<String> {
    let all: Vec<&Tab> = data.open.iter().chain(data.privates.iter()).collect();
    if all.is_empty() {
        return None;
    }
    all.get(index % all.len()).map(|t| t.id.clone())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn random_sequences_keep_the_tab_invariants(steps in prop::collection::vec(step(), 1..60)) {
        let mut data = TabsData::default();
        let mut archived: Vec<Tab> = Vec::new();
        let mut now = 1_000i64;
        for step in steps {
            now += 7;
            let mut delta = Delta::default();
            match step {
                Step::Open { private, after } => {
                    let after = if after % 3 == 0 { pick(&data, after) } else { None };
                    let request = OpenRequest { is_private: private, after, ..OpenRequest::new("https://x.example/", TabOrigin::Link) };
                    data.open_tab(&request, now, next_id(), &mut delta);
                }
                Step::Select(i) => {
                    let id = pick(&data, i);
                    data.select(id.as_deref(), now, &mut delta);
                }
                Step::Close(i) => {
                    if let Some(id) = pick(&data, i) {
                        data.close_tab(&id, now, &mut delta);
                    }
                }
                Step::Move(a, b) => {
                    if let Some(id) = pick(&data, a) {
                        let before = pick(&data, b);
                        data.move_tab(&id, before.as_deref(), &mut delta);
                    }
                }
                Step::Reopen => {
                    data.reopen_last_closed(now, &mut delta);
                }
                Step::CloseAll => data.close_all(now, &mut delta),
                Step::AutoArchive(offset) => data.run_auto_archive(AutoArchiveInterval::OneHour, Vec::new(), now + offset, &mut delta),
                Step::Restore => {
                    if let Some(tab) = archived.pop() {
                        data.restore_archived(tab, now, &mut delta);
                    }
                }
            }
            archived.extend(delta.put.iter().filter(|t| t.archived_at_ms.is_some()).cloned());
            prop_assert!(delta.put.iter().all(|t| !t.is_private), "private tab persisted");
            let mut seen = HashSet::new();
            for tab in data.open.iter().chain(data.privates.iter()) {
                prop_assert!(seen.insert(tab.id.clone()), "duplicate id {}", tab.id);
            }
            prop_assert!(data.open.iter().all(|t| !t.is_private && t.archived_at_ms.is_none()));
            prop_assert!(data.privates.iter().all(|t| t.is_private && t.space_id.is_none()));
            prop_assert!(data.open.windows(2).all(|w| w[0].position <= w[1].position), "open out of order");
            prop_assert!(data.privates.windows(2).all(|w| w[0].position <= w[1].position));
            if let Some(selected) = &data.selected_id {
                prop_assert!(seen.contains(selected), "selection points nowhere");
            }
            prop_assert!(data.undo.len() <= UNDO_LIMIT);
        }
    }
}

#[test]
fn opening_after_a_loaded_archived_tab_inherits_its_space() {
    let mut data = TabsData::default();
    let mut delta = Delta::default();
    let opener = data.open_tab(
        &OpenRequest {
            space_id: Some("work".into()),
            ..OpenRequest::new("https://opener.example/", TabOrigin::Typed)
        },
        10,
        "A".into(),
        &mut delta,
    );
    data.archive = Some(Vec::new());
    data.archive_tabs(std::slice::from_ref(&opener.id), true, 20, &mut delta);
    let child = data.open_tab(
        &OpenRequest {
            after: Some(opener.id),
            space_id: None,
            ..OpenRequest::new("https://child.example/", TabOrigin::Link)
        },
        30,
        "B".into(),
        &mut delta,
    );
    assert_eq!(child.space_id.as_deref(), Some("work"));
}

#[test]
fn moving_onto_a_hidden_tab_position_tie_keeps_core_order() {
    let mut data = TabsData::default();
    let mut delta = Delta::default();
    for (id, pos, space) in [
        ("A", 0.0, "s1"),
        ("C", 1024.0, "s1"),
        ("B", 1536.0, "s2"),
        ("D", 2048.0, "s1"),
    ] {
        data.open.push(Tab {
            id: id.into(),
            url: format!("https://{id}.example/"),
            title: id.into(),
            created_ms: 1,
            last_active_ms: 1,
            archived_at_ms: None,
            position: pos,
            space_id: Some(space.into()),
            favicon_url: None,
            theme_color: None,
            snapshot_file: None,
            origin: TabOrigin::Typed,
            received_key: None,
            received_from_device: None,
            pinned_key: None,
            is_private: false,
        });
    }
    data.spaces = TabSpaces {
        current: Some("s1".into()),
        default_id: Some("s1".into()),
        known: vec!["s1".into(), "s2".into()],
    };
    data.move_tab("A", Some("D"), &mut delta);
    let ids: Vec<&str> = data.open.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec!["C", "B", "A", "D"]);
}
