use super::*;

fn check_tree(t: &BookmarkTree) {
    let mut stack = vec![t.bar(), t.other()];
    let mut seen = HashSet::new();
    for root in &stack {
        assert!(t.get(root.as_str()).unwrap().parent().is_none());
    }
    while let Some(id) = stack.pop() {
        assert!(seen.insert(id.clone()), "cycle or duplicate child {id}");
        for child in t.children(id.as_str()) {
            assert_eq!(t.get(child.as_str()).unwrap().parent(), Some(&id));
            stack.push(child.clone());
        }
    }
    assert_eq!(seen.len(), t.nodes().count(), "orphaned bookmark");
}

pub(super) fn pins(s: &BrowserState, window: &WindowId) -> BTreeMap<String, Value> {
    let mut result = BTreeMap::new();
    for g in s
        .groups
        .values()
        .filter(|g| g.pinned && &g.window_id == window)
    {
        let parent = g.parent_id.as_ref().map(|p| s.groups[p].pin_key());
        assert!(
            result
                .insert(format!("g:{}", g.pin_key()), json!([g.name, parent]))
                .is_none()
        );
    }
    for (index, id) in s.windows[window].tab_ids.iter().enumerate() {
        let t = &s.tabs[id];
        if s.in_pinned_container(id.as_str()) {
            let group = s.group_of(id.as_str()).map(|g| g.pin_key());
            let url = t.pinned_url.as_ref().unwrap_or(&t.url);
            let value = json!([url, t.pin, group, index]);
            assert!(result.insert(format!("t:{}", t.pin_key()), value).is_none());
        }
    }
    result
}

pub(super) fn verify(s: &BrowserState) {
    check_invariants(s);
    if let Some(t) = s.bookmarks_of(&profile()) {
        check_tree(t);
    }
    let Value::Object(doc) = s.to_session_value() else {
        unreachable!()
    };
    let (data, dropped) = session_from_doc(doc, LoadOptions::default());
    let (restored, discarded) = BrowserState::hydrate(data, NOW);
    assert_eq!((dropped, discarded), (0, 0));
    check_invariants(&restored);
    assert_eq!(restored.tabs.len(), s.tabs.len());
    assert_eq!(restored.groups.len(), s.groups.len());
    let expected = pins(s, &s.window_order[0]);
    for window in s.window_order.iter() {
        assert_eq!(pins(s, window), expected, "pin mirrors disagree");
        assert_eq!(pins(&restored, window), expected, "pins changed on reload");
    }
}
