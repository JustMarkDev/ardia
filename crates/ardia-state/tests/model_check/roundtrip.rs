use super::*;
use ardia_state::WindowId;
use ardia_state::persistence::documents::{load_bookmarks, save_bookmarks};
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use std::collections::HashSet;

fn check_tree(tree: &BookmarkTree) {
    let mut seen = HashSet::new();
    let mut stack = vec![tree.bar(), tree.other()];
    while let Some(id) = stack.pop() {
        assert!(seen.insert(id.clone()), "duplicate bookmark {id}");
        let node = tree.get(id.as_str()).unwrap();
        if id == tree.bar() || id == tree.other() {
            assert!(node.parent().is_none());
        } else {
            assert!(is_bookmark_uuid(id.as_str()));
            assert!(tree.is_pending_engine(id.as_str()));
        }
        if tree.is_folder(id.as_str()) {
            assert!(tree.depth_of(id.as_str()) < MAX_BOOKMARK_DEPTH);
        }
        for child in tree.children(id.as_str()) {
            assert_eq!(tree.get(child.as_str()).unwrap().parent(), Some(&id));
            stack.push(child.clone());
        }
    }
    assert_eq!(seen.len(), tree.len());
    assert!(tree.pending_engine().is_subset(&seen));
    assert!(tree.pending_engine_keys().is_subset(&seen));
}

pub(super) fn reload(s: &BrowserState) -> BrowserState {
    check_invariants(s);
    let serde_json::Value::Object(doc) = s.to_session_value() else {
        panic!("invalid document")
    };
    let (data, dropped) = session_from_doc(doc, LoadOptions::default());
    assert_eq!(dropped, 0, "session reader dropped rows");
    let (mut back, discarded) = BrowserState::hydrate(data, T0 + 100_000);
    assert_eq!(discarded, 0, "hydrate discarded rows");
    check_invariants(&back);
    assert!(
        s.closed
            .tabs
            .iter()
            .filter(|e| !e.tab.profile_id.is_incognito())
            .map(|e| &e.id)
            .eq(back.closed.tabs.iter().map(|e| &e.id))
    );
    assert!(
        s.closed
            .windows
            .iter()
            .filter(|e| e.tabs.iter().all(|t| !t.snapshot.profile_id.is_incognito()))
            .map(|e| &e.id)
            .eq(back.closed.windows.iter().map(|e| &e.id))
    );
    for (before, after) in [
        (&s.closed.groups, &back.closed.groups),
        (&s.closed.deleted_groups, &back.closed.deleted_groups),
    ] {
        assert!(
            before
                .iter()
                .filter(|e| e.tabs.iter().all(|t| !t.profile_id.is_incognito()))
                .map(|e| &e.id)
                .eq(after.iter().map(|e| &e.id))
        );
    }
    assert_eq!(back.profile_order, s.profile_order);
    assert_eq!(
        back.settings.default_profile_id,
        s.settings.default_profile_id
    );
    assert_eq!(
        back.settings.after_closing_tab,
        s.settings.after_closing_tab
    );
    for (id, p) in s.profiles.iter() {
        assert_eq!(back.profiles[id].containers, p.containers);
        assert_eq!(back.engine_profile(id), s.engine_profile(id));
    }
    assert!(
        back.window_order
            .iter()
            .eq(s.saved_windows().map(|w| &w.id))
    );
    let mut tabs = 0;
    for w in s.saved_windows() {
        let restored = &back.windows[&w.id];
        assert_eq!(restored.profile_id, w.profile_id);
        assert_eq!(restored.active_tab_ids, w.active_tab_ids);
        for p in s.profile_order.iter() {
            let in_profile = |t: &&TabId| s.tabs[*t].profile_id == *p;
            assert!(
                restored
                    .tab_ids
                    .iter()
                    .filter(in_profile)
                    .eq(w.tab_ids.iter().filter(in_profile)),
                "strip changed for {p}"
            );
        }
        for id in &w.tab_ids {
            tabs += 1;
            let (a, b) = (&s.tabs[id], &back.tabs[id]);
            assert_eq!(
                (&a.window_id, &a.profile_id, &a.url, &a.pin, &a.container_id),
                (&b.window_id, &b.profile_id, &b.url, &b.pin, &b.container_id)
            );
        }
    }
    assert_eq!(tabs, back.tabs.len());
    let saved = |id: &WindowId| s.windows[id].kind.is_saved();
    let groups = s.groups.values().filter(|g| saved(&g.window_id));
    assert_eq!(groups.clone().count(), back.groups.len());
    for g in groups {
        let b = &back.groups[&g.id];
        assert_eq!(
            (&g.parent_id, &g.tab_ids, g.pinned),
            (&b.parent_id, &b.tab_ids, b.pinned)
        );
    }
    let splits = s.splits.values().filter(|v| saved(&v.window_id));
    assert_eq!(splits.clone().count(), back.splits.len());
    for v in splits {
        let b = &back.splits[&v.id];
        assert_eq!((v.orientation, v.tab_ids()), (b.orientation, b.tab_ids()));
        assert_eq!(v.slots.len(), b.slots.len());
        for (x, y) in v.slots.iter().zip(&b.slots) {
            assert_eq!(x.is_stack(), y.is_stack());
            assert!((x.size() - y.size()).abs() < 1e-6);
            if let (
                SplitSlot::Stack { stack_sizes: a, .. },
                SplitSlot::Stack { stack_sizes: b, .. },
            ) = (x, y)
            {
                assert!((a[0] - b[0]).abs() < 1e-6);
            }
        }
    }
    for (engine, tree) in s.bookmarks.iter() {
        check_tree(tree);
        let nodes =
            serde_json::from_value(serde_json::to_value(tree.nodes().collect::<Vec<_>>()).unwrap())
                .unwrap();
        let restored =
            BookmarkTree::from_nodes_with_pending(engine, nodes, tree.pending_engine().clone(), T0)
                .with_pending_engine_keys(tree.pending_engine_keys().iter().cloned());
        assert_eq!(tree.as_ref(), &restored);
        assert_eq!(tree.pending_engine(), restored.pending_engine());
        assert_eq!(tree.pending_engine_keys(), restored.pending_engine_keys());
        for node in tree.nodes() {
            assert_eq!(s.folder_look(node.id()), back.folder_look(node.id()));
        }
        Arc::make_mut(&mut back.bookmarks).insert(engine.clone(), Arc::new(restored));
        assert_eq!(
            s.orphaned_folder_looks(engine),
            back.orphaned_folder_looks(engine)
        );
    }
    back
}

pub(super) fn reload_with_cache(s: &BrowserState) -> BrowserState {
    let mut back = reload(s);
    if !s.bookmarks.is_empty() {
        let (_scratch, dir) = common::data_dir_with(&[]);
        assert!(save_bookmarks(&dir, s.bookmarks.iter().map(|(k, t)| (k, t.as_ref()))).unwrap());
        let trees = load_bookmarks(&dir, T0);
        assert_eq!(s.bookmarks.len(), trees.len());
        for (engine, tree) in trees {
            let original = &s.bookmarks[&engine];
            assert_eq!(&tree, original.as_ref());
            assert_eq!(tree.pending_engine(), original.pending_engine());
            assert_eq!(tree.pending_engine_keys(), original.pending_engine_keys());
            Arc::make_mut(&mut back.bookmarks).insert(engine, Arc::new(tree));
        }
    }
    back
}
