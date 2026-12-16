use std::collections::HashSet;
use std::sync::Arc;

use ardia_state::bookmarks::{BookmarkNode, BookmarkTree};
use ardia_state::sync_engine::canon::utf16_order;
use ardia_state::sync_engine::scope::{Adapter, ApplyRecords, ExtractContext, Extraction};
use ardia_state::sync_engine::{IndexMap, IndexSet, assign_positions, folder_children};
use ardia_state::{BookmarkId, BrowserState, ProfileId};
use serde_json::{Map, Value};

use super::{BOOKMARK, CycleContext, InTodaysNames, data_engine, record_id};

pub use ardia_state::bookmarks::{LEGACY_BOOKMARK_SEED, bookmark_uuid_for, is_bookmark_uuid};
pub const BAR_KEY: &str = "bar";
pub const OTHER_KEY: &str = "other";

#[derive(Clone, Debug, PartialEq)]
pub struct BookmarkValue {
    pub k: String,
    pub p: String,
    pub t: String,
    pub u: Option<String>,
    pub a: Value,
    pub pos: String,
}

pub fn bookmark_value(value: Option<&Value>) -> Option<BookmarkValue> {
    let v = value?.as_object()?;
    let k = v
        .get("k")?
        .as_str()
        .filter(|k| *k == "u" || *k == "f")?
        .to_owned();
    let u = match v.get("u") {
        None => None,
        Some(Value::String(u)) => Some(u.clone()),
        Some(_) => return None,
    };
    let a = v.get("a").filter(|a| a.is_number())?.clone();
    Some(BookmarkValue {
        k,
        p: v.get("p")?.as_str()?.to_owned(),
        t: v.get("t")?.as_str()?.to_owned(),
        u,
        a,
        pos: v.get("pos")?.as_str()?.to_owned(),
    })
}

fn node_value(node: &BookmarkNode, parent: &str, pos: &str) -> Value {
    let mut out = Map::new();
    match node {
        BookmarkNode::Url {
            title,
            url,
            added_at,
            ..
        } => {
            out.insert("k".into(), "u".into());
            out.insert("p".into(), parent.into());
            out.insert("t".into(), title.clone().into());
            out.insert("u".into(), url.clone().into());
            out.insert("a".into(), (*added_at).into());
        }
        BookmarkNode::Folder {
            title, added_at, ..
        } => {
            out.insert("k".into(), "f".into());
            out.insert("p".into(), parent.into());
            out.insert("t".into(), title.clone().into());
            out.insert("a".into(), (*added_at).into());
        }
    }
    out.insert("pos".into(), pos.into());
    Value::Object(out)
}

fn sync_key(node: &BookmarkNode) -> Option<&String> {
    match node {
        BookmarkNode::Url { sync_key, .. } | BookmarkNode::Folder { sync_key, .. } => {
            sync_key.as_ref()
        }
    }
}

pub fn extract_values(
    tree: &BookmarkTree,
    base: &dyn Fn(&str) -> Option<Value>,
) -> IndexMap<String, Value> {
    let (bar, other) = (tree.bar(), tree.other());
    let mut key_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for node in tree.nodes() {
        let id = node.id();
        if *id == bar || *id == other {
            continue;
        }
        let candidate = match sync_key(node) {
            Some(key) if !key.is_empty() && key != BAR_KEY && key != OTHER_KEY => key.as_str(),
            _ => id.as_str(),
        };
        *key_counts.entry(candidate.to_owned()).or_default() += 1;
    }
    let key_of = |id: &BookmarkId| -> String {
        if *id == bar {
            return BAR_KEY.to_owned();
        }
        if *id == other {
            return OTHER_KEY.to_owned();
        }
        match tree.get(id.as_str()).and_then(sync_key) {
            Some(key)
                if !key.is_empty()
                    && key != BAR_KEY
                    && key != OTHER_KEY
                    && (key_counts.get(key.as_str()).copied().unwrap_or(0) == 1
                        || bookmark_uuid_for(key) == id.as_str()) =>
            {
                key.clone()
            }
            _ => id.as_str().to_owned(),
        }
    };
    let mut values = IndexMap::new();
    let mut seen: HashSet<BookmarkId> = HashSet::new();
    let open = |folder: &BookmarkId,
                seen: &mut HashSet<BookmarkId>|
     -> Option<(String, Vec<BookmarkId>, Vec<String>, usize)> {
        if !matches!(tree.get(folder.as_str()), Some(BookmarkNode::Folder { .. }))
            || !seen.insert(folder.clone())
        {
            return None;
        }
        let parent = key_of(folder);
        let children: Vec<BookmarkId> = tree
            .children(folder.as_str())
            .iter()
            .filter(|id| tree.get(id.as_str()).is_some())
            .cloned()
            .collect();
        let known: Vec<Option<String>> = children
            .iter()
            .map(|id| {
                bookmark_value(base(&format!("{BOOKMARK}{}", key_of(id))).as_ref())
                    .filter(|v| v.p == parent)
                    .map(|v| v.pos)
            })
            .collect();
        let refs: Vec<Option<&str>> = known.iter().map(Option::as_deref).collect();
        let positions = assign_positions(&refs);
        Some((parent, children, positions, 0))
    };
    for root in [&bar, &other] {
        let mut stack: Vec<(String, Vec<BookmarkId>, Vec<String>, usize)> =
            open(root, &mut seen).into_iter().collect();
        while let Some(top) = stack.last_mut() {
            if top.3 == top.1.len() {
                stack.pop();
                continue;
            }
            let i = top.3;
            top.3 += 1;
            let id = top.1[i].clone();
            let parent = top.0.clone();
            let pos = top.2[i].clone();
            let Some(node) = tree.get(id.as_str()) else {
                continue;
            };
            values.insert(
                format!("{BOOKMARK}{}", key_of(&id)),
                node_value(node, &parent, &pos),
            );
            if matches!(node, BookmarkNode::Folder { .. })
                && let Some(inner) = open(&id, &mut seen)
            {
                stack.push(inner);
            }
        }
    }
    values
}

pub fn applied_tree(
    tree: &BookmarkTree,
    visible: &IndexMap<String, Value>,
    now: i64,
) -> Option<BookmarkTree> {
    let (bar, other) = (tree.bar(), tree.other());
    let mut parsed: Vec<(String, BookmarkValue)> = Vec::with_capacity(visible.len());
    for (k, v) in visible {
        let value = bookmark_value(Some(v))?;
        let key = record_id(BOOKMARK, k).to_owned();
        parsed.push((key, value));
    }
    let mut values: IndexMap<String, BookmarkValue> = IndexMap::new();
    let mut keys: IndexMap<String, String> = IndexMap::new();
    let mut id_of_key: IndexMap<String, String> = IndexMap::new();
    let mut used: HashSet<String> = [bar.as_str().to_owned(), other.as_str().to_owned()]
        .into_iter()
        .collect();
    let mut deferred: Vec<(String, BookmarkValue)> = Vec::new();
    for (key, value) in parsed {
        if is_bookmark_uuid(&key) && used.insert(key.clone()) {
            id_of_key.insert(key.clone(), key.clone());
            keys.insert(key.clone(), key.clone());
            values.insert(key, value);
        } else {
            deferred.push((key, value));
        }
    }
    let mut existing_key_counts: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    for node in tree.nodes() {
        if *node.id() == bar || *node.id() == other {
            continue;
        }
        if let Some(key) = sync_key(node)
            && !key.is_empty()
            && key != BAR_KEY
            && key != OTHER_KEY
        {
            *existing_key_counts.entry(key.as_str()).or_default() += 1;
        }
    }
    let mut existing_id_for_key: std::collections::HashMap<&str, String> =
        std::collections::HashMap::new();
    for node in tree.nodes() {
        let id = node.id().as_str();
        if id == bar.as_str() || id == other.as_str() || !is_bookmark_uuid(id) {
            continue;
        }
        if let Some(key) = sync_key(node)
            && existing_key_counts.get(key.as_str()).copied().unwrap_or(0) == 1
        {
            existing_id_for_key.insert(key.as_str(), id.to_owned());
        }
    }
    let mut remaining: Vec<(String, BookmarkValue)> = Vec::new();
    for (key, value) in deferred {
        if let Some(established) = existing_id_for_key.get(key.as_str())
            && used.insert(established.clone())
        {
            id_of_key.insert(key.clone(), established.clone());
            keys.insert(established.clone(), key);
            values.insert(established.clone(), value);
        } else {
            remaining.push((key, value));
        }
    }
    for (key, value) in remaining {
        let mut candidate = bookmark_uuid_for(&key);
        let mut salt = 1u64;
        while !used.insert(candidate.clone()) {
            candidate = bookmark_uuid_for(&format!("{key}#{salt}"));
            salt += 1;
        }
        id_of_key.insert(key.clone(), candidate.clone());
        keys.insert(candidate.clone(), key);
        values.insert(candidate, value);
    }
    let root_of = |key: &str| match key {
        BAR_KEY => Some(bar.as_str().to_owned()),
        OTHER_KEY => Some(other.as_str().to_owned()),
        _ => None,
    };
    let mut parent_of: IndexMap<String, String> = IndexMap::new();
    for (id, v) in &values {
        let parent = match root_of(&v.p) {
            Some(root) => root,
            None => id_of_key
                .get(&v.p)
                .filter(|parent| values.get(*parent).is_some_and(|p| p.k == "f"))
                .cloned()
                .unwrap_or_else(|| other.as_str().to_owned()),
        };
        parent_of.insert(id.clone(), parent);
    }
    let mut sorted: Vec<String> = values.keys().cloned().collect();
    sorted.sort_by(|a, b| utf16_order(a, b));
    let mut children = folder_children(&mut parent_of, &sorted, other.as_str());
    for root in [&bar, &other] {
        children.entry(root.as_str().to_owned()).or_default();
    }
    let by_position = |a: &String, z: &String| {
        let (pa, pz) = (&values[a].pos, &values[z].pos);
        pa.cmp(pz).then_with(|| utf16_order(&keys[a], &keys[z]))
    };
    let mut dropped: HashSet<String> = HashSet::new();
    let mut stack: Vec<BookmarkId> = vec![bar.clone(), other.clone()];
    while let Some(id) = stack.pop() {
        if let Some(BookmarkNode::Folder { children, .. }) = tree.get(id.as_str()) {
            stack.extend(children.iter().cloned());
        }
        if id != bar && id != other {
            dropped.insert(id.as_str().to_owned());
        }
    }
    let mut nodes: Vec<BookmarkNode> = tree
        .nodes()
        .filter(|n| !dropped.contains(n.id().as_str()) && !values.contains_key(n.id().as_str()))
        .cloned()
        .collect();
    let added = |a: &Value| ardia_state::json::as_millis(a).unwrap_or(0);
    for (id, v) in &values {
        let key = &keys[id];
        let sync_key = (!is_bookmark_uuid(key)).then(|| key.clone());
        let parent = BookmarkId::new(parent_of[id].as_str());
        let node = if v.k == "u" {
            let favicon = match tree.get(id) {
                Some(BookmarkNode::Url { favicon, .. }) => favicon.clone(),
                _ => None,
            };
            BookmarkNode::Url {
                id: BookmarkId::new(id.as_str()),
                parent_id: parent,
                title: v.t.clone(),
                url: v.u.clone().unwrap_or_default(),
                favicon,
                added_at: added(&v.a),
                sync_key,
            }
        } else {
            BookmarkNode::Folder {
                id: BookmarkId::new(id.as_str()),
                parent_id: Some(parent),
                title: v.t.clone(),
                children: Vec::new(),
                added_at: added(&v.a),
                sync_key,
            }
        };
        nodes.push(node);
    }
    for node in nodes.iter_mut() {
        if let BookmarkNode::Folder {
            id, children: kids, ..
        } = node
            && let Some(list) = children.get(id.as_str())
        {
            let mut list = list.clone();
            list.sort_by(&by_position);
            *kids = list
                .into_iter()
                .map(|c| BookmarkId::new(c.as_str()))
                .collect();
        }
    }
    let mut pending_engine: HashSet<BookmarkId> = HashSet::new();
    for id in tree.pending_engine() {
        if values.contains_key(id.as_str()) {
            pending_engine.insert(id.clone());
        } else if let Some(mapped) = id_of_key.get(id.as_str()) {
            pending_engine.insert(BookmarkId::new(mapped.as_str()));
        } else if !dropped.contains(id.as_str()) {
            pending_engine.insert(id.clone());
        }
    }
    let mut replaced_folders: Vec<String> = Vec::new();
    let mut key_changed_folders = Vec::new();
    let content_changed = |old: &BookmarkNode, new: &BookmarkValue| {
        old.title() != new.t
            || matches!(old, BookmarkNode::Url { url, .. } if Some(url.as_str()) != new.u.as_deref())
    };
    let mut pending_keys = tree.pending_engine_keys().clone();
    for (id, v) in &values {
        let new_sync_key = (!is_bookmark_uuid(&keys[id])).then(|| keys[id].as_str());
        let new_is_folder = v.k != "u";
        if let Some(old) = tree
            .get(id.as_str())
            .filter(|old| matches!(old, BookmarkNode::Folder { .. }) == new_is_folder)
        {
            if sync_key(old)
                .map(String::as_str)
                .filter(|key| !key.is_empty())
                != new_sync_key
            {
                pending_keys.insert(BookmarkId::new(id.as_str()));
                if content_changed(old, v) {
                    pending_engine.insert(BookmarkId::new(id.as_str()));
                    if new_is_folder {
                        replaced_folders.push(id.clone());
                    }
                } else if new_is_folder {
                    key_changed_folders.push(id.clone());
                }
            }
        } else {
            let bookmark_id = BookmarkId::new(id.as_str());
            if new_sync_key.is_some_and(|key| !key.is_empty()) {
                pending_keys.insert(bookmark_id.clone());
            } else {
                pending_keys.remove(&bookmark_id);
            }
            pending_engine.insert(bookmark_id);
            if new_is_folder {
                replaced_folders.push(id.clone());
            }
        }
    }
    for (mut folders, all_children) in [(replaced_folders, true), (key_changed_folders, false)] {
        let mut visited: HashSet<String> = folders.iter().cloned().collect();
        while let Some(folder_id) = folders.pop() {
            if let Some(kids) = children.get(&folder_id) {
                for kid in kids {
                    if all_children
                        || tree
                            .get(kid)
                            .zip(values.get(kid))
                            .is_some_and(|(old, new)| content_changed(old, new))
                    {
                        pending_engine.insert(BookmarkId::new(kid.as_str()));
                    }
                    if values.get(kid).is_some_and(|v| v.k != "u") && visited.insert(kid.clone()) {
                        folders.push(kid.clone());
                    }
                }
            }
        }
    }
    Some(
        BookmarkTree::from_nodes_with_pending(&tree.engine_profile, nodes, pending_engine, now)
            .with_pending_engine_keys(pending_keys),
    )
}

pub struct BookmarksAdapter {
    cx: CycleContext,
    profile: ProfileId,
}

pub fn adapter(cx: &CycleContext, profile: &ProfileId) -> Box<dyn Adapter> {
    Box::new(InTodaysNames(BookmarksAdapter {
        cx: cx.clone(),
        profile: profile.clone(),
    }))
}

fn replaced(
    state: &BrowserState,
    profile: &ProfileId,
    visible: &IndexMap<String, Value>,
) -> Option<BrowserState> {
    let engine = state.engine_profile(profile);
    let tree = state.bookmarks.get(&engine)?;
    let next_tree = applied_tree(tree, visible, ardia_state::store::now_ms())?;
    if next_tree == **tree {
        return None;
    }
    let mut next = state.clone();
    Arc::make_mut(&mut next.bookmarks).insert(engine, Arc::new(next_tree));
    Some(next)
}

impl BookmarksAdapter {
    fn read_from_chrome(&self, state: &ardia_state::BrowserState) -> bool {
        self.cx
            .host
            .bookmarks_read(&state.engine_profile(&self.profile))
    }
}

impl Adapter for BookmarksAdapter {
    fn prefix(&self) -> &str {
        BOOKMARK
    }

    fn extract_uses_base(&self) -> bool {
        true
    }

    fn saves_whole(&self) -> bool {
        true
    }

    fn extracts_only_from(&self) -> Option<u64> {
        self.cx
            .view
            .profile_view(&self.profile)?
            .bookmarks_of(&self.profile)
            .map(|t| Arc::as_ptr(t) as u64)
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let state = self.cx.view.profile_view(&self.profile)?;
        if !self.read_from_chrome(&state) {
            return None;
        }
        let tree = state.bookmarks_of(&self.profile)?.clone();
        Some(Extraction::of(extract_values(&tree, &|key| cx.base(key))))
    }

    fn apply_waits(&self) -> bool {
        !data_engine::profile_open(&self.cx, &self.profile)
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _records: &ApplyRecords,
    ) -> bool {
        let state = self.cx.host.state();
        if !self.read_from_chrome(&state) {
            return false;
        }
        let Some(tree) = state.bookmarks_of(&self.profile) else {
            return false;
        };
        if applied_tree(tree, visible, 0).is_none() {
            return false;
        }
        let profile = self.profile.clone();
        let visible = visible.clone();
        data_engine::edit_state(&self.cx, move |state| replaced(state, &profile, &visible));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::data_engine::fake;
    use crate::adapters::tests_support::{MemoryTransport, run_cycle};
    use ardia_state::sync_engine::scope::ScopeState;
    use serde_json::json;

    fn state_with(tree: BookmarkTree) -> BrowserState {
        let mut state = BrowserState::default();
        let engine = state.engine_profile(&ProfileId::default_profile());
        Arc::make_mut(&mut state.bookmarks).insert(engine, Arc::new(tree));
        state
    }

    fn cycle(transport: &MemoryTransport, cx: &CycleContext, scope: &mut ScopeState, device: &str) {
        run_cycle(
            transport,
            "p:x",
            scope,
            device,
            vec![adapter(cx, &ProfileId::default_profile())],
        );
    }

    fn tree(nodes: Vec<(&str, &str, Option<&str>, &str)>) -> BookmarkTree {
        let mut list = Vec::new();
        let mut kids: IndexMap<String, Vec<BookmarkId>> = IndexMap::new();
        for (id, parent, url, title) in &nodes {
            kids.entry((*parent).to_owned())
                .or_default()
                .push(BookmarkId::new(*id));
            list.push(match url {
                Some(url) => BookmarkNode::Url {
                    id: BookmarkId::new(*id),
                    parent_id: BookmarkId::new(*parent),
                    title: (*title).into(),
                    url: (*url).into(),
                    favicon: None,
                    added_at: 7,
                    sync_key: None,
                },
                None => BookmarkNode::Folder {
                    id: BookmarkId::new(*id),
                    parent_id: Some(BookmarkId::new(*parent)),
                    title: (*title).into(),
                    children: Vec::new(),
                    added_at: 7,
                    sync_key: None,
                },
            });
        }
        for root in ["bar@default", "other@default"] {
            list.push(BookmarkNode::Folder {
                id: BookmarkId::new(root),
                parent_id: None,
                title: root.into(),
                children: Vec::new(),
                added_at: 0,
                sync_key: None,
            });
        }
        for node in list.iter_mut() {
            if let BookmarkNode::Folder { id, children, .. } = node {
                *children = kids.get(id.as_str()).cloned().unwrap_or_default();
            }
        }
        BookmarkTree::from_nodes("", list, 0)
    }

    const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const F: &str = "ffffffff-ffff-4fff-8fff-ffffffffffff";
    const C: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

    #[test]
    fn legacy_ids_map_to_the_same_uuid_as_the_old_app() {
        assert_eq!(
            bookmark_uuid_for("bm-b"),
            "e8085a08-2431-4049-b984-ba2bc415c202"
        );
        assert_eq!(
            bookmark_uuid_for("bm-1700000000000-abc"),
            "0e40fc91-44fb-47eb-826c-39814ef50957"
        );
        assert_eq!(
            bookmark_uuid_for("é😀x"),
            "8be08075-7c2c-4f0c-8ce1-df7804725a16"
        );
        assert_eq!(bookmark_uuid_for(A), A);
    }

    #[test]
    fn values_have_the_old_shape_and_order() {
        let t = tree(vec![
            (A, "bar@default", Some("https://a.com"), "A"),
            (F, "bar@default", None, "Folder"),
            (C, F, Some("https://c.com"), "C"),
        ]);
        let values = extract_values(&t, &|_| None);
        let keys: Vec<&String> = values.keys().collect();
        assert_eq!(
            keys,
            vec![&format!("bm:{A}"), &format!("bm:{F}"), &format!("bm:{C}")]
        );
        assert_eq!(
            serde_json::to_string(&values[&format!("bm:{A}")]).unwrap(),
            r#"{"k":"u","p":"bar","t":"A","u":"https://a.com","a":7,"pos":"V"}"#
        );
        assert_eq!(
            values[&format!("bm:{F}")],
            json!({ "k": "f", "p": "bar", "t": "Folder", "a": 7, "pos": "l" })
        );
        assert_eq!(values[&format!("bm:{C}")]["p"], json!(F));
    }

    #[test]
    fn cycles_and_orphans_land_in_other_bookmarks() {
        let t = tree(vec![]);
        let visible: IndexMap<String, Value> = [
            (format!("bm:{A}"), json!({ "k": "f", "p": F, "t": "A", "a": 1, "pos": "V" })),
            (format!("bm:{F}"), json!({ "k": "f", "p": A, "t": "F", "a": 1, "pos": "V" })),
            ("bm:bm-legacy".to_owned(), json!({ "k": "u", "p": "gone", "t": "L", "u": "https://l.com", "a": 1, "pos": "k" })),
        ]
        .into_iter()
        .collect();
        let next = applied_tree(&t, &visible, 0).unwrap();
        let other = next.children(next.other().as_str());
        assert!(other.iter().any(|id| id.as_str() == A));
        let legacy = bookmark_uuid_for("bm-legacy");
        assert!(other.iter().any(|id| id.as_str() == legacy));
        assert!(
            matches!(next.get(&legacy), Some(BookmarkNode::Url { sync_key: Some(k), .. }) if k == "bm-legacy")
        );
        assert_eq!(next.children(A), &[BookmarkId::new(F)]);
    }

    #[test]
    fn two_macs_merge_bookmarks_and_deletions() {
        let transport = MemoryTransport::default();
        let (a, _) = fake::context(
            state_with(tree(vec![(A, "bar@default", Some("https://a.com"), "A")])),
            "AAAA",
        );
        let (b, _) = fake::context(
            state_with(tree(vec![(C, "other@default", Some("https://c.com"), "C")])),
            "BBBB",
        );
        let profile = ProfileId::default_profile();
        let mut sa = ScopeState {
            joined: true,
            ..ScopeState::default()
        };
        let mut sb = sa.clone();
        cycle(&transport, &a, &mut sa, "AAAA");
        cycle(&transport, &b, &mut sb, "BBBB");
        cycle(&transport, &a, &mut sa, "AAAA");
        let ta = a.host.state().bookmarks_of(&profile).unwrap().clone();
        let tb = b.host.state().bookmarks_of(&profile).unwrap().clone();
        assert!(ta.get(C).is_some() && tb.get(A).is_some());
        let mut removed = (*tb).clone();
        removed.remove(A).unwrap();
        let mut next = (*b.host.state()).clone();
        Arc::make_mut(&mut next.bookmarks).insert(String::new(), Arc::new(removed));
        b.host.store().replace(next);
        cycle(&transport, &b, &mut sb, "BBBB");
        cycle(&transport, &a, &mut sa, "AAAA");
        assert!(
            a.host
                .state()
                .bookmarks_of(&profile)
                .unwrap()
                .get(A)
                .is_none()
        );
        assert!(
            a.host
                .state()
                .bookmarks_of(&profile)
                .unwrap()
                .get(C)
                .is_some()
        );
    }

    #[test]
    fn colliding_legacy_key_and_uuid_round_trip_without_overwriting_or_tombstoning() {
        let legacy = "bm-collision";
        let hashed = bookmark_uuid_for(legacy);
        let t = tree(vec![]);
        let visible: IndexMap<String, Value> = [
            (
                format!("bm:{hashed}"),
                json!({ "k": "u", "p": "bar", "t": "Native UUID", "u": "https://uuid.example/", "a": 1, "pos": "V" }),
            ),
            (
                format!("bm:{legacy}"),
                json!({ "k": "u", "p": "bar", "t": "Legacy Key", "u": "https://legacy.example/", "a": 2, "pos": "l" }),
            ),
        ]
        .into_iter()
        .collect();
        let next = applied_tree(&t, &visible, 0).unwrap();
        assert_eq!(next.children(next.bar().as_str()).len(), 2);
        assert!(!next.pending_engine_keys().contains(hashed.as_str()));
        assert!(matches!(
            next.get(&hashed),
            Some(BookmarkNode::Url { title, sync_key: None, .. }) if title == "Native UUID"
        ));
        let salted = next
            .nodes()
            .find(|n| n.title() == "Legacy Key")
            .expect("legacy node preserved");
        assert!(is_bookmark_uuid(salted.id().as_str()));
        assert_ne!(salted.id().as_str(), hashed);
        assert!(next.pending_engine_keys().contains(salted.id()));
        assert!(matches!(
            salted,
            BookmarkNode::Url { sync_key: Some(k), .. } if k == legacy
        ));
        let salted_id = salted.id().as_str().to_owned();
        let extracted = extract_values(&next, &|_| None);
        assert_eq!(extracted.len(), 2);
        assert_eq!(
            extracted[&format!("bm:{hashed}")]["t"],
            json!("Native UUID")
        );
        assert_eq!(extracted[&format!("bm:{legacy}")]["t"], json!("Legacy Key"));

        let mut after_local_delete = next.clone();
        after_local_delete.remove(&hashed).unwrap();
        let extracted_after_delete = extract_values(&after_local_delete, &|_| None);
        assert_eq!(extracted_after_delete.len(), 1);
        assert!(extracted_after_delete.contains_key(&format!("bm:{legacy}")));
        assert!(!extracted_after_delete.contains_key(&format!("bm:{salted_id}")));

        let mut remote_without_native = visible;
        remote_without_native.shift_remove(&format!("bm:{hashed}"));
        let after_remote_delete = applied_tree(&next, &remote_without_native, 1).unwrap();
        assert!(after_remote_delete.get(&hashed).is_none());
        assert!(matches!(
            after_remote_delete.get(&salted_id),
            Some(BookmarkNode::Url { title, sync_key: Some(k), .. })
                if title == "Legacy Key" && k == legacy
        ));
        let extracted_after_remote = extract_values(&after_remote_delete, &|_| None);
        assert_eq!(extracted_after_remote.len(), 1);
        assert!(extracted_after_remote.contains_key(&format!("bm:{legacy}")));
    }

    #[test]
    fn missing_parent_key_matching_salted_folder_uuid_lands_in_other_bookmarks() {
        let legacy_folder = "bf-collision-folder";
        let hashed = bookmark_uuid_for(legacy_folder);
        let salted = bookmark_uuid_for(&format!("{legacy_folder}#1"));
        let t = tree(vec![]);
        let visible: IndexMap<String, Value> = [
            (
                format!("bm:{hashed}"),
                json!({ "k": "u", "p": "bar", "t": "Native Collision", "u": "https://native.example/", "a": 1, "pos": "V" }),
            ),
            (
                format!("bm:{legacy_folder}"),
                json!({ "k": "f", "p": "bar", "t": "Legacy Folder", "a": 2, "pos": "l" }),
            ),
            (
                format!("bm:{A}"),
                json!({ "k": "u", "p": salted, "t": "Orphan Naming Salted UUID", "u": "https://orphan.example/", "a": 3, "pos": "V" }),
            ),
            (
                format!("bm:{C}"),
                json!({ "k": "u", "p": legacy_folder, "t": "Real Child", "u": "https://child.example/", "a": 4, "pos": "V" }),
            ),
        ]
        .into_iter()
        .collect();
        let next = applied_tree(&t, &visible, 0).unwrap();
        assert!(matches!(
            next.get(&salted),
            Some(BookmarkNode::Folder { sync_key: Some(k), .. }) if k == legacy_folder
        ));
        assert_eq!(next.children(&salted), &[BookmarkId::new(C)]);
        assert!(
            next.children(next.other().as_str())
                .contains(&BookmarkId::new(A))
        );
    }

    #[test]
    fn applied_tree_preserves_pending_engine_for_surviving_and_new_nodes() {
        let mut t = tree(vec![]);
        let ids = ardia_state::IdGen::with_launch("pending-sync");
        let bar = t.bar();
        let pending_local = t
            .add_url(
                &ids,
                &bar,
                None,
                "Local Pending",
                "https://local.example/",
                1,
            )
            .unwrap();
        assert!(t.is_pending_engine(pending_local.as_str()));
        let visible: IndexMap<String, Value> = [
            (
                format!("bm:{pending_local}"),
                json!({ "k": "u", "p": "bar", "t": "Renamed By Sync", "u": "https://local.example/", "a": 1, "pos": "V" }),
            ),
            (
                format!("bm:{A}"),
                json!({ "k": "u", "p": "bar", "t": "Added By Sync", "u": "https://remote.example/", "a": 2, "pos": "l" }),
            ),
        ]
        .into_iter()
        .collect();
        let next = applied_tree(&t, &visible, 10).unwrap();
        assert!(next.is_pending_engine(pending_local.as_str()));
        assert!(next.is_pending_engine(A));
        assert_eq!(
            next.get(pending_local.as_str()).unwrap().title(),
            "Renamed By Sync"
        );
    }

    #[test]
    fn applied_tree_reserves_established_salted_uuids_before_allocating_new_legacy_keys() {
        let legacy = "bm-salt-order";
        let salted_key = format!("{legacy}#1");
        let hashed = bookmark_uuid_for(legacy);
        let salted_uuid = bookmark_uuid_for(&salted_key);
        let initial = BookmarkTree::from_nodes(
            "",
            vec![
                BookmarkNode::Folder {
                    id: BookmarkId::new("bar@default"),
                    parent_id: None,
                    title: "Bookmarks Bar".into(),
                    children: vec![
                        BookmarkId::new(hashed.as_str()),
                        BookmarkId::new(salted_uuid.as_str()),
                    ],
                    added_at: 1,
                    sync_key: None,
                },
                BookmarkNode::Url {
                    id: BookmarkId::new(hashed.as_str()),
                    parent_id: BookmarkId::new("bar@default"),
                    title: "Native".into(),
                    url: "https://native.example/".into(),
                    favicon: None,
                    added_at: 1,
                    sync_key: None,
                },
                BookmarkNode::Url {
                    id: BookmarkId::new(salted_uuid.as_str()),
                    parent_id: BookmarkId::new("bar@default"),
                    title: "Legacy Established".into(),
                    url: "https://legacy.example/".into(),
                    favicon: None,
                    added_at: 2,
                    sync_key: Some(legacy.to_owned()),
                },
            ],
            1,
        );
        let visible: IndexMap<String, Value> = [
            (
                format!("bm:{salted_key}"),
                json!({ "k": "u", "p": "bar", "t": "Literal Hash One", "u": "https://hash-one.example/", "a": 3, "pos": "V" }),
            ),
            (
                format!("bm:{legacy}"),
                json!({ "k": "u", "p": "bar", "t": "Legacy Established Updated", "u": "https://legacy.example/", "a": 2, "pos": "l" }),
            ),
        ]
        .into_iter()
        .collect();
        let next = applied_tree(&initial, &visible, 20).unwrap();
        assert!(matches!(
            next.get(&salted_uuid),
            Some(BookmarkNode::Url { title, sync_key: Some(k), .. })
                if title == "Legacy Established Updated" && k == legacy
        ));
        let literal = next
            .nodes()
            .find(|n| n.title() == "Literal Hash One")
            .expect("new legacy record preserved");
        assert_ne!(literal.id().as_str(), salted_uuid);
        assert!(matches!(
            literal,
            BookmarkNode::Url { sync_key: Some(k), .. } if k == &salted_key
        ));
    }

    #[test]
    fn applied_tree_marks_replacement_record_taking_over_existing_uuid_as_pending() {
        let legacy = "bm-takeover";
        let uuid = bookmark_uuid_for(legacy);
        let initial = BookmarkTree::from_nodes(
            "",
            vec![
                BookmarkNode::Folder {
                    id: BookmarkId::new("bar@default"),
                    parent_id: None,
                    title: "Bookmarks Bar".into(),
                    children: vec![BookmarkId::new(uuid.as_str())],
                    added_at: 1,
                    sync_key: None,
                },
                BookmarkNode::Url {
                    id: BookmarkId::new(uuid.as_str()),
                    parent_id: BookmarkId::new("bar@default"),
                    title: "Old Legacy".into(),
                    url: "https://old-legacy.example/".into(),
                    favicon: None,
                    added_at: 2,
                    sync_key: Some(legacy.to_owned()),
                },
            ],
            1,
        );
        assert!(!initial.is_pending_engine(&uuid));
        let same_record_edit: IndexMap<String, Value> = [(
            format!("bm:{legacy}"),
            json!({ "k": "u", "p": "bar", "t": "Renamed Legacy", "u": "https://old-legacy.example/", "a": 2, "pos": "V" }),
        )]
        .into_iter()
        .collect();
        let edited = applied_tree(&initial, &same_record_edit, 5).unwrap();
        assert!(!edited.is_pending_engine(&uuid));

        let native_takeover: IndexMap<String, Value> = [(
            format!("bm:{uuid}"),
            json!({ "k": "u", "p": "bar", "t": "Native Replacement", "u": "https://native.example/", "a": 3, "pos": "V" }),
        )]
        .into_iter()
        .collect();
        let replaced_tree = applied_tree(&initial, &native_takeover, 6).unwrap();
        assert!(replaced_tree.is_pending_engine(&uuid));
        let key_only: IndexMap<String, Value> = [(
            format!("bm:{uuid}"),
            json!({ "k": "u", "p": "bar", "t": "Old Legacy", "u": "https://old-legacy.example/", "a": 2, "pos": "V" }),
        )].into_iter().collect();
        let replaced_key = applied_tree(&initial, &key_only, 7).unwrap();
        assert!(!replaced_key.is_pending_engine(&uuid));
        assert!(replaced_key.pending_engine_keys().contains(uuid.as_str()));
    }

    #[test]
    fn applied_tree_marks_children_of_replaced_folder_as_pending() {
        let legacy_folder = "bf-takeover";
        let folder_uuid = bookmark_uuid_for(legacy_folder);
        let initial = BookmarkTree::from_nodes(
            "",
            vec![
                BookmarkNode::Folder {
                    id: BookmarkId::new("bar@default"),
                    parent_id: None,
                    title: "Bookmarks Bar".into(),
                    children: vec![BookmarkId::new(folder_uuid.as_str())],
                    added_at: 1,
                    sync_key: None,
                },
                BookmarkNode::Folder {
                    id: BookmarkId::new(folder_uuid.as_str()),
                    parent_id: Some(BookmarkId::new("bar@default")),
                    title: "Legacy Folder".into(),
                    children: vec![BookmarkId::new(C)],
                    added_at: 2,
                    sync_key: Some(legacy_folder.to_owned()),
                },
                BookmarkNode::Url {
                    id: BookmarkId::new(C),
                    parent_id: BookmarkId::new(folder_uuid.as_str()),
                    title: "Existing Child".into(),
                    url: "https://child.example/".into(),
                    favicon: None,
                    added_at: 3,
                    sync_key: None,
                },
            ],
            1,
        );
        let takeover: IndexMap<String, Value> = [
            (
                format!("bm:{folder_uuid}"),
                json!({ "k": "f", "p": "bar", "t": "Native Folder", "a": 4, "pos": "V" }),
            ),
            (
                format!("bm:{C}"),
                json!({ "k": "u", "p": folder_uuid, "t": "Existing Child", "u": "https://child.example/", "a": 3, "pos": "V" }),
            ),
        ]
        .into_iter()
        .collect();
        let next = applied_tree(&initial, &takeover, 10).unwrap();
        assert!(next.is_pending_engine(&folder_uuid));
        assert!(next.is_pending_engine(C));
    }
}
