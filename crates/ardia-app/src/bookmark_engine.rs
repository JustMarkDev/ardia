use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ardia_engine::Services;
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree, bookmark_uuid_for, is_bookmark_uuid};
use ardia_state::ids::BookmarkId;
use ardia_state::store::ReplaceBookmarksOutcome;
use ardia_state::sync_engine::IndexMap;
use ardia_state::{Action, BrowserState, ProfileId};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;

const MAX_APPLY_RETRIES: u8 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct FlatNode {
    pub folder: bool,
    pub parent: Option<String>,
    pub title: String,
    pub url: Option<String>,
    pub added_at: i64,
    pub key: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flat {
    pub nodes: IndexMap<String, FlatNode>,
    pub children: HashMap<String, Vec<String>>,
}

pub fn roots_for(engine: &str) -> (String, String) {
    let name = if engine.is_empty() { "default" } else { engine };
    (format!("bar@{name}"), format!("other@{name}"))
}

pub fn flat_from_tree(tree: &BookmarkTree) -> Flat {
    let mut flat = Flat {
        nodes: IndexMap::with_capacity(tree.len()),
        children: HashMap::new(),
    };
    let (bar, other) = roots_for(&tree.engine_profile);
    for root in [bar, other] {
        if tree.get(&root).is_none() || flat.nodes.contains_key(&root) {
            continue;
        }
        let mut stack: Vec<(String, Option<String>)> = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            if flat.nodes.contains_key(&id) {
                continue;
            }
            let Some(node) = tree.get(&id) else { continue };
            if let Some(parent) = &parent {
                flat.children
                    .entry(parent.clone())
                    .or_default()
                    .push(id.clone());
            }
            let (folder, url, added_at, key) = match node {
                BookmarkNode::Url {
                    url,
                    added_at,
                    sync_key,
                    ..
                } => (false, Some(url.clone()), *added_at, sync_key.clone()),
                BookmarkNode::Folder {
                    added_at, sync_key, ..
                } => (true, None, *added_at, sync_key.clone()),
            };
            flat.nodes.insert(
                id.clone(),
                FlatNode {
                    folder,
                    parent,
                    title: node.title().to_owned(),
                    url,
                    added_at,
                    key: key.filter(|key| !key.is_empty()),
                },
            );
            if folder {
                let kids = tree.children(&id);
                flat.children
                    .entry(id.clone())
                    .or_insert_with(|| Vec::with_capacity(kids.len()));
                for child in kids.iter().rev() {
                    if !flat.nodes.contains_key(child.as_str()) {
                        stack.push((child.as_str().to_owned(), Some(id.clone())));
                    }
                }
            }
        }
    }
    flat
}

fn engine_node(value: &Value, id: &str, parent: Option<&str>, flat: &mut Flat, depth: usize) {
    if depth > ardia_state::bookmarks::MAX_BOOKMARK_DEPTH + 1 || flat.nodes.contains_key(id) {
        return;
    }
    let folder = value.get("k").and_then(Value::as_str) != Some("u");
    flat.nodes.insert(
        id.to_owned(),
        FlatNode {
            folder,
            parent: parent.map(str::to_owned),
            title: value
                .get("t")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            url: (!folder).then(|| {
                value
                    .get("u")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            }),
            added_at: value
                .get("a")
                .and_then(Value::as_f64)
                .filter(|a| a.is_finite())
                .map_or(0, |a| a as i64),
            key: value
                .get("key")
                .and_then(Value::as_str)
                .filter(|k| !k.is_empty())
                .map(str::to_owned),
        },
    );
    if !folder {
        return;
    }
    let mut kids = Vec::new();
    if depth <= ardia_state::bookmarks::MAX_BOOKMARK_DEPTH {
        for child in value
            .get("c")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(child_id) = child.get("id").and_then(Value::as_str) else {
                continue;
            };
            if flat.nodes.contains_key(child_id) {
                continue;
            }
            kids.push(child_id.to_owned());
            engine_node(child, child_id, Some(id), flat, depth + 1);
        }
    }
    flat.children.insert(id.to_owned(), kids);
}

pub fn flat_from_engine(tree: &Value, engine: &str) -> Option<Flat> {
    let (bar, other) = roots_for(engine);
    let bar_node = tree.get("bar")?;
    let other_node = tree.get("other")?;
    let mut flat = Flat::default();
    engine_node(bar_node, &bar, None, &mut flat, 0);
    engine_node(other_node, &other, None, &mut flat, 0);
    Some(flat)
}

fn op_parent(engine: &str, id: &str) -> String {
    let (bar, other) = roots_for(engine);
    if id == bar {
        "bar".into()
    } else if id == other {
        "other".into()
    } else {
        id.to_owned()
    }
}

fn flat_parent(engine: &str, id: &str) -> String {
    let (bar, other) = roots_for(engine);
    match id {
        "bar" => bar,
        "other" => other,
        _ => id.to_owned(),
    }
}

fn longest_rising(values: &[i64]) -> Vec<bool> {
    let mut kept = vec![false; values.len()];
    let mut before = vec![usize::MAX; values.len()];
    let mut tails: Vec<usize> = Vec::new();
    for (i, value) in values.iter().enumerate() {
        if *value < 0 {
            continue;
        }
        let (mut low, mut high) = (0, tails.len());
        while low < high {
            let middle = (low + high) >> 1;
            if values[tails[middle]] < *value {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low > 0 {
            before[i] = tails[low - 1];
        }
        if low == tails.len() {
            tails.push(i);
        } else {
            tails[low] = i;
        }
    }
    let mut at = tails.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        kept[at] = true;
        at = before[at];
    }
    kept
}

struct SlotCounts {
    sums: Vec<i64>,
}

impl SlotCounts {
    fn new(filled: &[bool]) -> Self {
        let mut sums = vec![0i64; filled.len() + 1];
        for i in 1..=filled.len() {
            sums[i] += i64::from(filled[i - 1]);
            let up = i + i.isolate_lowest_one();
            if up <= filled.len() {
                sums[up] += sums[i];
            }
        }
        SlotCounts { sums }
    }

    fn add(&mut self, slot: usize, by: i64) {
        let mut i = slot + 1;
        while i < self.sums.len() {
            self.sums[i] += by;
            i += i.isolate_lowest_one();
        }
    }

    fn before(&self, slot: usize) -> i64 {
        let mut count = 0;
        let mut i = slot;
        while i > 0 {
            count += self.sums[i];
            i -= i.isolate_lowest_one();
        }
        count
    }
}

struct Places {
    places: HashMap<String, usize>,
    have_at: HashMap<String, usize>,
    old_slot: Vec<usize>,
    new_slot: Vec<usize>,
    counts: SlotCounts,
}

impl Places {
    fn new(have: &[String], want: &[String]) -> Option<Places> {
        if have == want {
            return None;
        }
        let have_at: HashMap<String, usize> = have
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), i))
            .collect();
        let positions: Vec<i64> = want
            .iter()
            .map(|id| have_at.get(id).map_or(-1, |i| *i as i64))
            .collect();
        let kept = longest_rising(&positions);
        let kept_at: HashMap<&String, usize> = want
            .iter()
            .enumerate()
            .filter(|(i, _)| kept[*i])
            .map(|(i, id)| (id, i))
            .collect();
        let mut new_slot = vec![0usize; want.len()];
        let mut old_slot = vec![0usize; have.len()];
        let mut slots = 0usize;
        let run = |from: usize, slots: &mut usize, new_slot: &mut Vec<usize>| {
            let mut i = from;
            while i < want.len() && !kept[i] {
                new_slot[i] = *slots;
                *slots += 1;
                i += 1;
            }
        };
        run(0, &mut slots, &mut new_slot);
        for (i, id) in have.iter().enumerate() {
            old_slot[i] = slots;
            slots += 1;
            if let Some(at) = kept_at.get(id) {
                run(at + 1, &mut slots, &mut new_slot);
            }
        }
        let mut filled = vec![false; slots];
        for slot in &old_slot {
            filled[*slot] = true;
        }
        let places = want
            .iter()
            .enumerate()
            .filter(|(i, _)| !kept[*i])
            .map(|(i, id)| (id.clone(), i))
            .collect();
        Some(Places {
            places,
            have_at,
            old_slot,
            new_slot,
            counts: SlotCounts::new(&filled),
        })
    }

    fn take(&mut self, id: &str) -> Option<usize> {
        let i = *self.places.get(id)?;
        if let Some(was) = self.have_at.get(id) {
            self.counts.add(self.old_slot[*was], -1);
        }
        let index = self.counts.before(self.new_slot[i]);
        self.counts.add(self.new_slot[i], 1);
        Some(index.max(0) as usize)
    }
}

fn rebase_ops_for_target(
    from: &Flat,
    to: &Flat,
    target: &Flat,
    engine: &str,
    recovering_attempt: bool,
) -> Vec<Value> {
    let mut ops = bookmark_ops(from, to, engine);
    let mut reused = HashSet::new();
    ops.retain(|op| {
        if op.get("op").and_then(Value::as_str) != Some("remove") {
            return true;
        }
        let Some(id) = op.get("id").and_then(Value::as_str) else {
            return true;
        };
        let Some(to_node) = to.nodes.get(id) else {
            return true;
        };
        let kind_swap = from
            .nodes
            .get(id)
            .is_some_and(|from_node| from_node.folder != to_node.folder);
        if !kind_swap {
            return true;
        }
        let reuse = target
            .nodes
            .get(id)
            .is_some_and(|target_node| target_node.folder == to_node.folder);
        if reuse {
            reused.insert(id.to_owned());
        }
        !reuse
    });
    let replaces_target_kind = |id: &str| {
        target
            .nodes
            .get(id)
            .zip(to.nodes.get(id))
            .is_some_and(|(existing, desired)| {
                existing.folder != desired.folder
                    && from
                        .nodes
                        .get(id)
                        .is_some_and(|base| base.folder != desired.folder)
            })
    };
    let removed: HashSet<_> = ops
        .iter()
        .filter_map(|op| {
            let id = op["id"].as_str()?;
            match op["op"].as_str()? {
                "remove" => Some(id),
                "add" if replaces_target_kind(id) => Some(id),
                _ => None,
            }
        })
        .collect();
    let blocked_folder = |id: &str| {
        target
            .nodes
            .get(id)
            .is_some_and(|existing| !existing.folder && !replaces_target_kind(id))
    };
    let under_removed_in_target = |id: &str| {
        let parent = |id: &str| target.nodes.get(id).and_then(|node| node.parent.as_deref());
        std::iter::successors(parent(id), |id| parent(id))
            .take(ardia_state::bookmarks::MAX_BOOKMARK_DEPTH + 2)
            .any(|ancestor| removed.contains(ancestor))
    };
    let mut rebased = Vec::with_capacity(ops.len() + reused.len());
    let (bar, other) = roots_for(engine);
    let mut live_folders: HashSet<String> = target
        .nodes
        .iter()
        .filter(|(id, node)| {
            node.folder
                && !removed.contains(id.as_str())
                && (reused.contains(id.as_str()) || !under_removed_in_target(id))
        })
        .map(|(id, _)| id.clone())
        .collect();
    live_folders.insert(bar.clone());
    live_folders.insert(other.clone());
    for id in ops
        .iter()
        .filter(|op| op["op"] == "add")
        .filter_map(|op| op["id"].as_str())
        .filter(|id| reused.contains(*id))
    {
        if under_removed_in_target(id) {
            rebased.push(json!({ "op": "move", "id": id, "parent": op_parent(engine, &bar) }));
        }
    }
    for mut op in ops {
        if matches!(op["op"].as_str(), Some("add" | "move"))
            && let Some(parent_raw) = op["parent"].as_str()
        {
            let parent_id = flat_parent(engine, parent_raw);
            if blocked_folder(&parent_id) {
                let mut cursor = to
                    .nodes
                    .get(&parent_id)
                    .and_then(|node| node.parent.as_deref());
                let mut fallback = other.as_str();
                let mut hops = 0;
                while let Some(ancestor) =
                    cursor.filter(|_| hops <= ardia_state::bookmarks::MAX_BOOKMARK_DEPTH + 2)
                {
                    if live_folders.contains(ancestor) {
                        fallback = ancestor;
                        break;
                    }
                    cursor = to
                        .nodes
                        .get(ancestor)
                        .and_then(|node| node.parent.as_deref());
                    hops += 1;
                }
                op["parent"] = json!(op_parent(engine, fallback));
                if let Some(obj) = op.as_object_mut() {
                    obj.remove("index");
                }
            }
        }
        if matches!(op["op"].as_str(), Some("add" | "update"))
            && let Some((id, existing, desired)) = op["id"]
                .as_str()
                .and_then(|id| Some((id, target.nodes.get(id)?, to.nodes.get(id)?)))
        {
            let base = from
                .nodes
                .get(id)
                .filter(|base| base.folder == desired.folder);
            let preserve_key = base.is_some_and(|base| {
                base.key == desired.key
                    || (recovering_attempt
                        && existing.key != base.key
                        && existing.key != desired.key)
            });
            if op["op"] == "update" {
                if (existing.folder != desired.folder || preserve_key)
                    && let Some(update) = op.as_object_mut()
                {
                    update.remove("key");
                }
                if op.get("key").is_some() || op.get("t").is_some() || op.get("u").is_some() {
                    rebased.push(op);
                }
                continue;
            }
            if reused.contains(id) {
                let mut moved = json!({ "op": "move", "id": id, "parent": op["parent"] });
                if let Some(index) = op.get("index") {
                    moved["index"] = index.clone();
                }
                rebased.push(moved);
                rebased.extend(bookmark_update(id, existing, desired, true));
                continue;
            }
            if existing.folder != desired.folder {
                if replaces_target_kind(id) {
                    rebased.push(json!({ "op": "remove", "id": id }));
                } else {
                    continue;
                }
            } else if preserve_key {
                op["key"] = json!(existing.key);
            }
        }
        if op["op"] == "add"
            && op["k"] == "f"
            && let Some(id) = op["id"].as_str()
            && op["parent"]
                .as_str()
                .is_some_and(|parent| live_folders.contains(&flat_parent(engine, parent)))
        {
            live_folders.insert(id.to_owned());
        }
        rebased.push(op);
    }
    rebased
}

fn bookmark_update(id: &str, was: &FlatNode, node: &FlatNode, allow_url: bool) -> Option<Value> {
    let title_changed = was.title != node.title;
    let url_changed = allow_url && !node.folder && node.url.is_some() && was.url != node.url;
    let key = node.key.as_deref().filter(|key| !key.is_empty());
    let key_changed = was.key.as_deref().filter(|key| !key.is_empty()) != key;
    if !(title_changed || url_changed || key_changed) {
        return None;
    }
    let mut op = Map::new();
    op.insert("op".into(), "update".into());
    op.insert("id".into(), id.into());
    if title_changed {
        op.insert("t".into(), node.title.clone().into());
    }
    if url_changed && let Some(url) = &node.url {
        op.insert("u".into(), url.clone().into());
    }
    if key_changed {
        op.insert("key".into(), json!(key));
    }
    Some(Value::Object(op))
}

pub fn bookmark_ops(from: &Flat, to: &Flat, engine: &str) -> Vec<Value> {
    let (bar, other) = roots_for(engine);
    let mut parent_of: HashMap<String, Option<String>> = from
        .nodes
        .iter()
        .map(|(id, n)| (id.clone(), n.parent.clone()))
        .collect();
    let mut ops = Vec::new();
    let mut queue = vec![bar, other];
    let mut next = 0;
    while next < queue.len() {
        let folder = queue[next].clone();
        next += 1;
        let want: &[String] = to.children.get(&folder).map_or(&[], Vec::as_slice);
        let mut recreate = Vec::new();
        for id in want {
            let Some(node) = to.nodes.get(id) else {
                continue;
            };
            if parent_of.contains_key(id)
                && let Some(was) = from.nodes.get(id)
                && was.parent.is_some()
                && was.folder != node.folder
            {
                recreate.push(id.clone());
            }
        }
        for id in recreate {
            if !parent_of.contains_key(&id) {
                continue;
            }
            ops.push(json!({ "op": "remove", "id": id }));
            let mut dropping = vec![id];
            while let Some(gone) = dropping.pop() {
                parent_of.remove(&gone);
                if let Some(kids) = from.children.get(&gone) {
                    for kid in kids {
                        if parent_of.get(kid).and_then(|p| p.as_deref()) == Some(gone.as_str()) {
                            dropping.push(kid.clone());
                        }
                    }
                }
            }
        }
        let from_kids: &[String] = from.children.get(&folder).map_or(&[], Vec::as_slice);
        let same_order = from_kids == want
            && from_kids
                .iter()
                .all(|id| parent_of.get(id).and_then(|p| p.as_deref()) == Some(folder.as_str()));
        let mut places = if same_order {
            None
        } else {
            let have: Vec<String> = from_kids
                .iter()
                .filter(|id| parent_of.get(*id).and_then(|p| p.as_deref()) == Some(folder.as_str()))
                .cloned()
                .collect();
            Places::new(&have, want)
        };
        for id in want {
            let Some(node) = to.nodes.get(id) else {
                continue;
            };
            let was = from.nodes.get(id);
            let place = places.as_mut().and_then(|p| p.take(id));
            if !parent_of.contains_key(id) {
                let mut op = Map::new();
                op.insert("op".into(), "add".into());
                op.insert("id".into(), id.clone().into());
                op.insert("k".into(), if node.folder { "f" } else { "u" }.into());
                op.insert("t".into(), node.title.clone().into());
                if let Some(url) = &node.url {
                    op.insert("u".into(), url.clone().into());
                }
                op.insert("a".into(), node.added_at.into());
                if node.key.is_some() || was.is_some() {
                    op.insert(
                        "key".into(),
                        json!(node.key.as_deref().filter(|key| !key.is_empty())),
                    );
                }
                op.insert("parent".into(), op_parent(engine, &folder).into());
                op.insert("index".into(), place.unwrap_or(0).into());
                ops.push(Value::Object(op));
                parent_of.insert(id.clone(), Some(folder.clone()));
            } else {
                if let Some(index) = place {
                    ops.push(json!({ "op": "move", "id": id, "parent": op_parent(engine, &folder), "index": index }));
                    parent_of.insert(id.clone(), Some(folder.clone()));
                }
                if let Some(op) = was.and_then(|was| bookmark_update(id, was, node, true)) {
                    ops.push(op);
                }
            }
            if node.folder {
                queue.push(id.clone());
            }
        }
    }
    for (id, node) in &from.nodes {
        if to.nodes.contains_key(id) || node.parent.is_none() || !parent_of.contains_key(id) {
            continue;
        }
        let mut under = false;
        let mut at = parent_of.get(id).cloned().flatten();
        let mut hops = 0;
        while let Some(parent) = at.filter(|_| !under && hops < 256) {
            under = !to.nodes.contains_key(&parent);
            at = parent_of.get(&parent).cloned().flatten();
            hops += 1;
        }
        if !under {
            ops.push(json!({ "op": "remove", "id": id }));
        }
    }
    ops
}

fn insert_batch_children(list: &mut Vec<String>, batch: Vec<(String, Option<usize>)>) {
    let base_len = list.len();
    let mut clamped = Vec::with_capacity(batch.len());
    let mut all_append = true;
    for (j, (_, index)) in batch.iter().enumerate() {
        let cur_len = base_len + j;
        let at = index.unwrap_or(cur_len).min(cur_len);
        if at != cur_len {
            all_append = false;
        }
        clamped.push(at);
    }
    if all_append {
        list.reserve(batch.len());
        list.extend(batch.into_iter().map(|(id, _)| id));
        return;
    }
    let strictly_increasing = clamped.windows(2).all(|w| w[0] < w[1]);
    if strictly_increasing {
        let existing = std::mem::take(list);
        let mut next = Vec::with_capacity(existing.len() + batch.len());
        let mut src = 0usize;
        for ((id, _), at) in batch.into_iter().zip(clamped) {
            let take = at.saturating_sub(next.len());
            let end = (src + take).min(existing.len());
            next.extend_from_slice(&existing[src..end]);
            src = end;
            next.push(id);
        }
        next.extend_from_slice(&existing[src..]);
        *list = next;
        return;
    }
    if clamped.iter().all(|&at| at == 0) {
        let existing = std::mem::take(list);
        let mut next = Vec::with_capacity(existing.len() + batch.len());
        for (id, _) in batch.into_iter().rev() {
            next.push(id);
        }
        next.extend(existing);
        *list = next;
        return;
    }
    for ((id, _), at) in batch.into_iter().zip(clamped) {
        list.insert(at, id);
    }
}

pub fn apply_ops(tree: &Flat, ops: &[Value], engine: &str) -> Flat {
    let mut flat = tree.clone();
    let text = |op: &Value, key: &str| op.get(key).and_then(Value::as_str).map(str::to_owned);
    let detach = |flat: &mut Flat, id: &str| {
        if let Some(parent) = flat.nodes.get(id).and_then(|n| n.parent.clone())
            && let Some(list) = flat.children.get_mut(&parent)
        {
            list.retain(|c| c != id);
        }
    };
    let attach = |flat: &mut Flat, id: &str, parent: &str, index: Option<usize>| {
        if let Some(list) = flat.children.get_mut(parent) {
            let at = index.unwrap_or(list.len()).min(list.len());
            list.insert(at, id.to_owned());
        }
        if let Some(node) = flat.nodes.get_mut(id) {
            node.parent = Some(parent.to_owned());
        }
    };
    let inside = |flat: &Flat, id: &str, of: &str| {
        let mut at = Some(of.to_owned());
        let mut hops = 0;
        while let Some(current) = at {
            if current == id || hops > 256 {
                return true;
            }
            at = flat.nodes.get(&current).and_then(|n| n.parent.clone());
            hops += 1;
        }
        false
    };
    let mut op_idx = 0usize;
    while op_idx < ops.len() {
        let op = &ops[op_idx];
        op_idx += 1;
        let Some(id) = text(op, "id") else {
            continue;
        };
        let kind = text(op, "op").unwrap_or_default();
        let node = flat.nodes.get(&id).cloned();
        match kind.as_str() {
            "remove" => {
                if node.as_ref().is_none_or(|n| n.parent.is_none()) {
                    continue;
                }
                detach(&mut flat, &id);
                let mut dropping = vec![id.clone()];
                while let Some(gone) = dropping.pop() {
                    if let Some(children) = flat.children.remove(&gone) {
                        dropping.extend(children);
                    }
                    flat.nodes.shift_remove(&gone);
                }
            }
            "update" => {
                let Some(mut node) = node.filter(|n| n.parent.is_some()) else {
                    continue;
                };
                match op.get("key") {
                    None => {}
                    Some(Value::Null) => node.key = None,
                    Some(Value::String(key)) => node.key = (!key.is_empty()).then(|| key.clone()),
                    Some(_) => continue,
                }
                if let Some(t) = text(op, "t") {
                    node.title = t;
                }
                if let Some(u) = text(op, "u").filter(|_| !node.folder) {
                    node.url = Some(u);
                }
                flat.nodes.insert(id, node);
            }
            _ => {
                let parent = flat_parent(engine, &text(op, "parent").unwrap_or_default());
                if !flat.nodes.get(&parent).is_some_and(|n| n.folder) {
                    continue;
                }
                let index = op.get("index").and_then(Value::as_u64).map(|i| i as usize);
                if kind == "add" && node.is_some() && op.get("ifAbsent") == Some(&Value::Bool(true))
                {
                    continue;
                }
                if kind == "move" || node.is_some() {
                    let Some(node) = node.filter(|n| n.parent.is_some()) else {
                        continue;
                    };
                    if inside(&flat, &id, &parent) {
                        continue;
                    }
                    detach(&mut flat, &id);
                    attach(&mut flat, &id, &parent, index);
                    if kind == "add"
                        && let Some(current) = flat.nodes.get_mut(&id)
                    {
                        current.title = text(op, "t").unwrap_or_default();
                        if let Some(u) = text(op, "u").filter(|_| !node.folder) {
                            current.url = Some(u);
                        }
                        if let Some(key) =
                            op.get("key").filter(|key| key.is_null() || key.is_string())
                        {
                            current.key = key
                                .as_str()
                                .filter(|key| !key.is_empty())
                                .map(str::to_owned);
                        }
                    }
                    continue;
                }
                let folder = text(op, "k").as_deref() != Some("u");
                let url = text(op, "u").unwrap_or_default();
                flat.nodes.insert(
                    id.clone(),
                    FlatNode {
                        folder,
                        parent: Some(parent.clone()),
                        title: text(op, "t").unwrap_or_default(),
                        url: (!folder).then_some(url),
                        added_at: op.get("a").and_then(Value::as_f64).map_or(0, |a| a as i64),
                        key: text(op, "key"),
                    },
                );
                if folder {
                    flat.children.insert(id.clone(), Vec::new());
                }
                if kind == "add"
                    && let Some(next_op) = ops.get(op_idx)
                    && next_op.get("op").and_then(Value::as_str) == Some("add")
                    && next_op
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|next_id| !flat.nodes.contains_key(next_id))
                    && flat_parent(
                        engine,
                        next_op
                            .get("parent")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    ) == parent
                {
                    let mut batch = vec![(id, index)];
                    while let Some(cand) = ops.get(op_idx) {
                        if cand.get("op").and_then(Value::as_str) != Some("add") {
                            break;
                        }
                        let Some(cand_id) = text(cand, "id") else {
                            break;
                        };
                        if flat.nodes.contains_key(&cand_id) {
                            break;
                        }
                        let cand_parent =
                            flat_parent(engine, &text(cand, "parent").unwrap_or_default());
                        if cand_parent != parent {
                            break;
                        }
                        op_idx += 1;
                        let cand_index = cand
                            .get("index")
                            .and_then(Value::as_u64)
                            .map(|i| i as usize);
                        let cand_folder = text(cand, "k").as_deref() != Some("u");
                        let cand_url = text(cand, "u").unwrap_or_default();
                        flat.nodes.insert(
                            cand_id.clone(),
                            FlatNode {
                                folder: cand_folder,
                                parent: Some(parent.clone()),
                                title: text(cand, "t").unwrap_or_default(),
                                url: (!cand_folder).then_some(cand_url),
                                added_at: cand
                                    .get("a")
                                    .and_then(Value::as_f64)
                                    .map_or(0, |a| a as i64),
                                key: text(cand, "key"),
                            },
                        );
                        if cand_folder {
                            flat.children.insert(cand_id.clone(), Vec::new());
                        }
                        batch.push((cand_id, cand_index));
                    }
                    if let Some(list) = flat.children.get_mut(&parent) {
                        insert_batch_children(list, batch);
                    }
                } else {
                    attach(&mut flat, &id, &parent, index);
                }
            }
        }
    }
    flat
}

pub fn tree_from_flat(
    flat: &Flat,
    engine: &str,
    previous: Option<&BookmarkTree>,
    now: i64,
) -> BookmarkTree {
    tree_from_flat_with_pending(flat, engine, previous, HashSet::new(), now)
}

fn tree_from_flat_with_pending(
    flat: &Flat,
    engine: &str,
    previous: Option<&BookmarkTree>,
    pending_engine: HashSet<BookmarkId>,
    now: i64,
) -> BookmarkTree {
    let (bar, other) = roots_for(engine);
    let mut nodes = Vec::with_capacity(flat.nodes.len());
    for (id, node) in &flat.nodes {
        let bookmark = BookmarkId::new(id.as_str());
        let title = if *id == bar {
            "Bookmarks Bar".to_owned()
        } else if *id == other {
            "Other Bookmarks".to_owned()
        } else {
            node.title.clone()
        };
        if node.folder {
            nodes.push(BookmarkNode::Folder {
                id: bookmark,
                parent_id: node.parent.as_deref().map(BookmarkId::new),
                title,
                children: flat
                    .children
                    .get(id)
                    .into_iter()
                    .flatten()
                    .map(|c| BookmarkId::new(c.as_str()))
                    .collect(),
                added_at: node.added_at,
                sync_key: node.key.clone(),
            });
        } else {
            let favicon = match previous.and_then(|t| t.get(id)) {
                Some(BookmarkNode::Url { favicon, .. }) => favicon.clone(),
                _ => None,
            };
            nodes.push(BookmarkNode::Url {
                id: bookmark,
                parent_id: BookmarkId::new(node.parent.as_deref().unwrap_or(&other)),
                title,
                url: node.url.clone().unwrap_or_default(),
                favicon,
                added_at: node.added_at,
                sync_key: node.key.clone(),
            });
        }
    }
    BookmarkTree::from_nodes_with_pending(engine, nodes, pending_engine, now)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingUrlUpdate {
    old_url: String,
    confirmed_old_url: Option<String>,
    unverified_old_urls: Vec<String>,
    attempted_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RejectedUrl {
    desired: String,
    chromium_baseline: Option<String>,
}

#[derive(Clone)]
struct UnconfirmedKey {
    folder: bool,
    baseline: Option<String>,
    desired: Option<String>,
    retry_after_add: bool,
}

#[derive(Default)]
struct EngineState {
    shadow: Option<Arc<Flat>>,
    pending_attempt: Option<Arc<Flat>>,
    shown_tree: Option<Arc<BookmarkTree>>,
    synced_tree: Option<Arc<BookmarkTree>>,
    paused_tree: Option<Arc<BookmarkTree>>,
    recovery_tree: Option<Arc<BookmarkTree>>,
    last_failed_tree: Option<Arc<BookmarkTree>>,
    installing_tree: Option<Arc<BookmarkTree>>,
    rejected_urls: HashMap<String, RejectedUrl>,
    verify_url_updates: HashMap<String, PendingUrlUpdate>,
    unconfirmed_keys: HashMap<String, UnconfirmedKey>,
    unverified_urls: HashMap<String, Option<String>>,
    skip_canonical_read: bool,
    apply_failures: u8,
    busy: bool,
    need_read: bool,
    recovery_read: bool,
    need_push: bool,
    started: bool,
}

impl EngineState {
    fn record_failure(&mut self, attempted_tree: Option<&Arc<BookmarkTree>>) -> u8 {
        if !opt_arc_ptr_eq(&self.last_failed_tree, &attempted_tree.cloned()) {
            self.apply_failures = 0;
            self.last_failed_tree = attempted_tree.cloned();
        }
        self.apply_failures = self.apply_failures.saturating_add(1);
        self.apply_failures
    }

    fn clear_failures(&mut self) {
        self.apply_failures = 0;
        self.last_failed_tree = None;
    }

    fn retry_failed_apply(
        &mut self,
        applied_shadow: Arc<Flat>,
        attempted_tree: Arc<BookmarkTree>,
        latest_tree: Option<Arc<BookmarkTree>>,
    ) -> Option<u8> {
        self.pending_attempt = Some(applied_shadow);
        if opt_arc_ptr_eq(&self.synced_tree, &Some(Arc::clone(&attempted_tree))) {
            self.synced_tree = None;
        }
        let failures = self.record_failure(Some(&attempted_tree));
        if failures <= MAX_APPLY_RETRIES {
            self.need_read = true;
            self.recovery_read = true;
            self.recovery_tree = Some(attempted_tree);
        } else if opt_arc_ptr_eq(&latest_tree, &Some(attempted_tree)) {
            self.paused_tree = latest_tree;
            self.recovery_read = false;
            self.recovery_tree = None;
            return Some(failures);
        } else {
            self.paused_tree = None;
            self.clear_failures();
            self.recovery_read = true;
            self.recovery_tree = latest_tree;
            self.need_read = true;
        }
        None
    }

    fn mark_url_updates_unverified(&mut self) {
        for (id, pending) in &self.verify_url_updates {
            let confirmed = pending
                .confirmed_old_url
                .clone()
                .unwrap_or_else(|| pending.old_url.clone());
            self.unverified_urls
                .entry(id.clone())
                .or_insert(Some(confirmed));
        }
    }
}

#[derive(Default)]
pub struct BookmarkSync {
    engines: HashMap<String, EngineState>,
    #[cfg(test)]
    prep_threads: Vec<std::thread::ThreadId>,
    #[cfg(test)]
    prep_count: usize,
    #[cfg(test)]
    before_read_install: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(test)]
    before_push_install: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(test)]
    fail_next_offload: bool,
}

impl BookmarkSync {
    pub(crate) fn forget_engine(&mut self, key: &str) {
        if let Some(entry) = self.engines.get_mut(key) {
            entry.started = false;
            entry.clear_failures();
            entry.paused_tree = None;
            entry.recovery_tree = None;
            entry.recovery_read = false;
            entry.skip_canonical_read = false;
        }
    }
}

static READ: Mutex<Option<HashSet<String>>> = Mutex::new(None);
const LOOK_PROBES_PER_TURN: usize = 64;

pub fn engine_read(engine: &str) -> bool {
    READ.lock()
        .as_ref()
        .is_some_and(|read| read.contains(engine))
}

fn mark_read(engine: &str) {
    READ.lock()
        .get_or_insert_with(HashSet::new)
        .insert(engine.to_owned());
}

fn opt_arc_ptr_eq<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    }
}

fn node_sync_key(node: &BookmarkNode) -> Option<&str> {
    match node {
        BookmarkNode::Url { sync_key, .. } | BookmarkNode::Folder { sync_key, .. } => {
            sync_key.as_deref().filter(|key| !key.is_empty())
        }
    }
}

struct NormalizedTree {
    tree: BookmarkTree,
    newly_allocated: HashSet<String>,
}

fn normalize_non_uuid_ids(
    tree: &BookmarkTree,
    known: Option<&Flat>,
    fetched: Option<&Flat>,
    now: i64,
) -> Option<NormalizedTree> {
    let (bar, other) = roots_for(&tree.engine_profile);
    let is_preserved = |id: &str| {
        id == bar
            || id == other
            || is_bookmark_uuid(id)
            || known.is_some_and(|f| f.nodes.contains_key(id))
            || fetched.is_some_and(|f| f.nodes.contains_key(id))
    };
    let mut needs = false;
    for node in tree.nodes() {
        if !is_preserved(node.id().as_str()) {
            needs = true;
            break;
        }
    }
    if !needs {
        return None;
    }
    let mut existing_by_key: HashMap<&str, &str> = HashMap::new();
    if let Some(flat) = known {
        for (nid, node) in &flat.nodes {
            if let Some(k) = node.key.as_deref().filter(|k| !k.is_empty()) {
                existing_by_key.entry(k).or_insert(nid.as_str());
            }
        }
    }
    if let Some(flat) = fetched {
        for (nid, node) in &flat.nodes {
            if let Some(k) = node.key.as_deref().filter(|k| !k.is_empty()) {
                existing_by_key.insert(k, nid.as_str());
            }
        }
    }
    let mut used: HashSet<String> = tree
        .nodes()
        .filter(|n| is_preserved(n.id().as_str()))
        .map(|n| n.id().as_str().to_owned())
        .collect();
    let tree_preserved = used.clone();
    if let Some(flat) = known {
        used.extend(flat.nodes.keys().cloned());
    }
    if let Some(flat) = fetched {
        used.extend(flat.nodes.keys().cloned());
    }
    let mut remap: HashMap<String, String> = HashMap::new();
    let mut matched_existing: HashSet<String> = HashSet::new();
    let mut newly_allocated: HashSet<String> = HashSet::new();
    for node in tree.nodes() {
        let id = node.id().as_str();
        if is_preserved(id) {
            continue;
        }
        let lookup_key = node_sync_key(node).filter(|k| !k.is_empty()).unwrap_or(id);
        if let Some(&chrome_id) = existing_by_key.get(lookup_key)
            && !tree_preserved.contains(chrome_id)
            && matched_existing.insert(chrome_id.to_owned())
        {
            remap.insert(id.to_owned(), chrome_id.to_owned());
            continue;
        }
        let mut candidate = bookmark_uuid_for(id);
        let mut salt = 1u64;
        while !used.insert(candidate.clone()) {
            candidate = bookmark_uuid_for(&format!("{id}#{salt}"));
            salt += 1;
        }
        newly_allocated.insert(candidate.clone());
        remap.insert(id.to_owned(), candidate);
    }
    let map_id = |id: &BookmarkId| -> BookmarkId {
        remap
            .get(id.as_str())
            .map_or_else(|| id.clone(), |mapped| BookmarkId::new(mapped.as_str()))
    };
    let mut nodes = Vec::with_capacity(tree.len());
    for node in tree.nodes() {
        let old = node.id().as_str();
        let renamed = remap.contains_key(old);
        match node {
            BookmarkNode::Url {
                id,
                parent_id,
                title,
                url,
                favicon,
                added_at,
                sync_key,
            } => {
                nodes.push(BookmarkNode::Url {
                    id: map_id(id),
                    parent_id: map_id(parent_id),
                    title: title.clone(),
                    url: url.clone(),
                    favicon: favicon.clone(),
                    added_at: *added_at,
                    sync_key: sync_key.clone().or_else(|| renamed.then(|| old.to_owned())),
                });
            }
            BookmarkNode::Folder {
                id,
                parent_id,
                title,
                children,
                added_at,
                sync_key,
            } => {
                nodes.push(BookmarkNode::Folder {
                    id: map_id(id),
                    parent_id: parent_id.as_ref().map(&map_id),
                    title: title.clone(),
                    children: children.iter().map(&map_id).collect(),
                    added_at: *added_at,
                    sync_key: sync_key.clone().or_else(|| renamed.then(|| old.to_owned())),
                });
            }
        }
    }
    let mut pending_engine: HashSet<BookmarkId> = tree
        .pending_engine()
        .iter()
        .map(&map_id)
        .filter(|id| !matched_existing.contains(id.as_str()))
        .collect();
    for new_id in &newly_allocated {
        pending_engine.insert(BookmarkId::new(new_id.as_str()));
    }
    Some(NormalizedTree {
        tree: BookmarkTree::from_nodes_with_pending(
            &tree.engine_profile,
            nodes,
            pending_engine,
            now,
        )
        .with_pending_engine_keys(tree.pending_engine_keys().iter().map(&map_id)),
        newly_allocated,
    })
}

fn flat_without_rejected(
    flat: &Flat,
    chrome_base: Option<&Flat>,
    rejected_urls: &HashMap<String, RejectedUrl>,
) -> Flat {
    if rejected_urls.is_empty() {
        return flat.clone();
    }
    let mut dropped: HashSet<&str> = HashSet::new();
    for (id, node) in &flat.nodes {
        if node.folder {
            continue;
        }
        let Some(rejected) = rejected_urls.get(id) else {
            continue;
        };
        if node.url.as_deref() == Some(rejected.desired.as_str())
            && chrome_base.is_none_or(|b| !b.nodes.contains_key(id))
        {
            dropped.insert(id.as_str());
        }
    }
    let mut out = Flat {
        nodes: IndexMap::with_capacity(flat.nodes.len().saturating_sub(dropped.len())),
        children: HashMap::with_capacity(flat.children.len()),
    };
    for (id, node) in &flat.nodes {
        if dropped.contains(id.as_str()) {
            continue;
        }
        let mut copy = node.clone();
        if !copy.folder
            && let Some(rejected) = rejected_urls.get(id)
            && copy.url.as_deref() == Some(rejected.desired.as_str())
            && let Some(base_url) = chrome_base
                .and_then(|b| b.nodes.get(id))
                .and_then(|n| n.url.clone())
        {
            copy.url = Some(base_url);
        }
        out.nodes.insert(id.clone(), copy);
    }
    for (folder, kids) in &flat.children {
        if dropped.contains(folder.as_str()) {
            continue;
        }
        let kept: Vec<String> = kids
            .iter()
            .filter(|kid| !dropped.contains(kid.as_str()))
            .cloned()
            .collect();
        out.children.insert(folder.clone(), kept);
    }
    out
}

fn fetched_matches_tree_node(fetched_node: &FlatNode, tree_node: &BookmarkNode) -> bool {
    if fetched_node.key.as_deref().filter(|key| !key.is_empty()) != node_sync_key(tree_node) {
        return false;
    }
    match tree_node {
        BookmarkNode::Folder { title, .. } => fetched_node.folder && fetched_node.title == *title,
        BookmarkNode::Url { title, url, .. } => {
            !fetched_node.folder
                && fetched_node.title == *title
                && fetched_node.url.as_deref() == Some(url.as_str())
        }
    }
}

fn flat_node_content_eq(a: &FlatNode, b: &FlatNode) -> bool {
    a.folder == b.folder && a.title == b.title && a.url == b.url
}

fn collect_url_updates(base: &Flat, ops: &[Value]) -> HashMap<String, PendingUrlUpdate> {
    let mut out = HashMap::new();
    for op in ops {
        if op.get("op").and_then(Value::as_str) != Some("update") {
            continue;
        }
        let Some(id) = op.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(attempted_url) = op.get("u").and_then(Value::as_str) else {
            continue;
        };
        let old_url = base
            .nodes
            .get(id)
            .and_then(|n| n.url.as_deref())
            .unwrap_or_default()
            .to_owned();
        out.insert(
            id.to_owned(),
            PendingUrlUpdate {
                old_url,
                confirmed_old_url: None,
                unverified_old_urls: Vec::new(),
                attempted_url: attempted_url.to_owned(),
            },
        );
    }
    out
}

fn collect_added_url_ids(ops: &[Value]) -> Vec<String> {
    ops.iter()
        .filter(|op| {
            op.get("op").and_then(Value::as_str) == Some("add")
                && op.get("k").and_then(Value::as_str) == Some("u")
        })
        .filter_map(|op| op.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

fn collect_pending_recreation_descendants<'a>(
    fetched: &'a Flat,
    target: &'a Flat,
    bar: &str,
    other: &str,
) -> HashSet<&'a str> {
    let mut roots: Vec<&'a str> = Vec::new();
    for (id, target_node) in &target.nodes {
        if id.as_str() == bar || id.as_str() == other {
            continue;
        }
        if let Some(fetched_node) = fetched.nodes.get(id)
            && fetched_node.folder != target_node.folder
        {
            roots.push(id.as_str());
        }
    }
    if roots.is_empty() {
        return HashSet::new();
    }
    let mut out: HashSet<&'a str> = HashSet::new();
    let mut stack = roots.clone();
    while let Some(cur) = stack.pop() {
        if !out.insert(cur) {
            continue;
        }
        if let Some(kids) = target.children.get(cur) {
            stack.extend(kids.iter().map(String::as_str));
        }
    }
    let mut fetched_stack = roots;
    let mut seen_fetched: HashSet<&'a str> = HashSet::new();
    while let Some(cur) = fetched_stack.pop() {
        if !seen_fetched.insert(cur) {
            continue;
        }
        if let Some((target_id, _)) = target.nodes.get_key_value(cur) {
            out.insert(target_id.as_str());
        }
        if let Some(kids) = fetched.children.get(cur) {
            fetched_stack.extend(kids.iter().map(String::as_str));
        }
    }
    out
}

fn tree_pending_recreation_descendants<'a>(
    shadow: &Flat,
    tree: &'a BookmarkTree,
) -> HashSet<&'a str> {
    if tree.pending_engine().is_empty() {
        return HashSet::new();
    }
    let (bar, other) = roots_for(&tree.engine_profile);
    if shadow.nodes.len() <= 2
        && shadow
            .nodes
            .keys()
            .all(|k| k.as_str() == bar || k.as_str() == other)
    {
        return HashSet::new();
    }
    let is_kind_swap = |id: &str| {
        if id == bar || id == other {
            return false;
        }
        let Some(shadow_node) = shadow.nodes.get(id) else {
            return false;
        };
        let Some(tree_node) = tree.get(id) else {
            return false;
        };
        shadow_node.folder != matches!(tree_node, BookmarkNode::Folder { .. })
    };
    let mut tree_memo: HashMap<&'a str, bool> = HashMap::new();
    let mut shadow_memo: HashMap<&str, bool> = HashMap::new();
    let mut tree_path: Vec<&'a str> = Vec::new();
    let mut tree_seen: HashSet<&'a str> = HashSet::new();
    let mut shadow_path: Vec<&str> = Vec::new();
    let mut shadow_seen: HashSet<&str> = HashSet::new();
    let mut out: HashSet<&'a str> = HashSet::new();
    for id in tree.pending_engine() {
        let mut blocked = false;
        tree_path.clear();
        tree_seen.clear();
        let mut cur = Some(id.as_str());
        while let Some(node_id) = cur {
            if let Some(&cached) = tree_memo.get(node_id) {
                blocked = cached;
                break;
            }
            if !tree_seen.insert(node_id) {
                break;
            }
            tree_path.push(node_id);
            if is_kind_swap(node_id) {
                blocked = true;
                break;
            }
            cur = match tree.get(node_id) {
                Some(BookmarkNode::Url { parent_id, .. }) => Some(parent_id.as_str()),
                Some(BookmarkNode::Folder { parent_id, .. }) => {
                    parent_id.as_ref().map(BookmarkId::as_str)
                }
                None => None,
            };
        }
        for &node_id in &tree_path {
            tree_memo.insert(node_id, blocked);
        }
        if !blocked {
            shadow_path.clear();
            shadow_seen.clear();
            let mut cur = Some(id.as_str());
            while let Some(node_id) = cur {
                if let Some(&cached) = shadow_memo.get(node_id) {
                    blocked = cached;
                    break;
                }
                if !shadow_seen.insert(node_id) {
                    break;
                }
                shadow_path.push(node_id);
                if is_kind_swap(node_id) {
                    blocked = true;
                    break;
                }
                cur = shadow.nodes.get(node_id).and_then(|n| n.parent.as_deref());
            }
            for &node_id in &shadow_path {
                shadow_memo.insert(node_id, blocked);
            }
        }
        if blocked {
            out.insert(id.as_str());
        }
    }
    out
}

fn confirmed_pending<'a>(
    shadow: &'a Flat,
    tree: &'a BookmarkTree,
) -> impl Fn(&BookmarkId) -> bool + 'a {
    let blocked = tree_pending_recreation_descendants(shadow, tree);
    move |id| {
        !blocked.contains(id.as_str())
            && shadow
                .nodes
                .get(id.as_str())
                .zip(tree.get(id.as_str()))
                .is_some_and(|(s, n)| fetched_matches_tree_node(s, n))
    }
}

fn collect_recreated_subtree_ids<'a>(
    base: &'a Flat,
    attempt: &'a Flat,
    fetched: &Flat,
) -> HashSet<&'a str> {
    let mut roots: Vec<&'a str> = Vec::new();
    for (id, attempt_node) in &attempt.nodes {
        if let Some(base_node) = base.nodes.get(id)
            && base_node.parent.is_some()
            && base_node.folder != attempt_node.folder
        {
            let recreation_ran = match fetched.nodes.get(id) {
                None => true,
                Some(fetched_node) => fetched_node.folder == attempt_node.folder,
            };
            if recreation_ran {
                roots.push(id.as_str());
            }
        }
    }
    if roots.is_empty() {
        return HashSet::new();
    }
    let mut ids: HashSet<&'a str> = HashSet::new();
    let mut stack = roots.clone();
    while let Some(cur) = stack.pop() {
        if !ids.insert(cur) {
            continue;
        }
        if let Some(kids) = attempt.children.get(cur) {
            stack.extend(kids.iter().map(String::as_str));
        }
    }
    let mut base_stack = roots;
    let mut base_seen: HashSet<&'a str> = HashSet::new();
    while let Some(cur) = base_stack.pop() {
        if !base_seen.insert(cur) {
            continue;
        }
        if attempt.nodes.contains_key(cur) {
            ids.insert(cur);
        }
        if let Some(kids) = base.children.get(cur) {
            base_stack.extend(kids.iter().map(String::as_str));
        }
    }
    ids
}

fn merge_siblings_linear(
    existing: &[String],
    desired_kids: &[String],
    insert_set: &HashSet<&str>,
) -> (Vec<String>, Vec<(String, usize)>) {
    if insert_set.is_empty() {
        return (existing.to_vec(), Vec::new());
    }
    if existing.is_empty() {
        let mut merged = Vec::with_capacity(insert_set.len());
        let mut placements = Vec::with_capacity(insert_set.len());
        for id in desired_kids {
            if insert_set.contains(id.as_str()) {
                let idx = merged.len();
                merged.push(id.clone());
                placements.push((id.clone(), idx));
            }
        }
        return (merged, placements);
    }
    let existing_pos: HashMap<&str, usize> = existing
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut before_first: Option<(usize, Vec<&str>)> = None;
    let mut leading: Vec<&str> = Vec::new();
    let mut after: Vec<Vec<&str>> = vec![Vec::new(); existing.len()];
    let mut trailing: Vec<&str> = Vec::new();
    let mut last_anchor: Option<usize> = None;
    for id in desired_kids {
        let s = id.as_str();
        if let Some(&pos) = existing_pos.get(s) {
            if last_anchor.is_none() && !leading.is_empty() {
                before_first = Some((pos, std::mem::take(&mut leading)));
            }
            last_anchor = Some(pos);
        } else if insert_set.contains(s) {
            if let Some(anchor) = last_anchor {
                after[anchor].push(s);
            } else {
                leading.push(s);
            }
        }
    }
    if !leading.is_empty() {
        trailing = leading;
    }
    let mut merged = Vec::with_capacity(existing.len() + insert_set.len());
    let mut placements = Vec::with_capacity(insert_set.len());
    for (i, id) in existing.iter().enumerate() {
        if let Some((first_pos, ref items)) = before_first
            && first_pos == i
        {
            for &item in items {
                let idx = merged.len();
                merged.push(item.to_owned());
                placements.push((item.to_owned(), idx));
            }
        }
        merged.push(id.clone());
        for &item in &after[i] {
            let idx = merged.len();
            merged.push(item.to_owned());
            placements.push((item.to_owned(), idx));
        }
    }
    for item in trailing {
        let idx = merged.len();
        merged.push(item.to_owned());
        placements.push((item.to_owned(), idx));
    }
    (merged, placements)
}

fn rescue_add_op(id: &str, node: &FlatNode, parent: String, index: usize) -> Value {
    let mut op = Map::new();
    op.insert("op".into(), "add".into());
    op.insert("id".into(), id.into());
    op.insert("k".into(), if node.folder { "f" } else { "u" }.into());
    op.insert("t".into(), node.title.clone().into());
    if let Some(url) = &node.url {
        op.insert("u".into(), url.clone().into());
    }
    op.insert("a".into(), node.added_at.into());
    if let Some(key) = &node.key {
        op.insert("key".into(), key.clone().into());
    }
    op.insert("parent".into(), parent.into());
    op.insert("index".into(), index.into());
    Value::Object(op)
}

fn rescue_pending_ops(
    desired: &Flat,
    rescue_ids: &HashSet<&str>,
    target: &Flat,
    rejected_urls: &HashMap<String, RejectedUrl>,
    engine: &str,
) -> Vec<Value> {
    if rescue_ids.is_empty() {
        return Vec::new();
    }
    let (bar, other) = roots_for(engine);
    let mut known_folders: HashSet<String> = target
        .nodes
        .iter()
        .filter(|(_, node)| node.folder)
        .map(|(id, _)| id.clone())
        .collect();
    let mut working_children = target.children.clone();
    let mut removed_from_target: HashSet<String> = HashSet::new();
    let mut replaced_folders: HashSet<String> = HashSet::new();
    let mut ops = Vec::new();
    let mut queue = vec![bar, other.clone()];
    let mut next = 0;
    while next < queue.len() {
        let folder = queue[next].clone();
        next += 1;
        let kids: &[String] = desired.children.get(&folder).map_or(&[], Vec::as_slice);
        let mut removed_in_folder = false;
        let mut add_into_folder: HashSet<&str> = HashSet::new();
        let mut fallback_adds: Vec<&str> = Vec::new();
        for id in kids {
            let Some(node) = desired.nodes.get(id) else {
                continue;
            };
            let in_target = target.nodes.contains_key(id) && !removed_from_target.contains(id);
            if in_target {
                if rescue_ids.contains(id.as_str())
                    && let Some(existing) = target.nodes.get(id)
                {
                    if existing.folder != node.folder {
                        let rejected_add = !node.folder
                            && rejected_urls
                                .get(id)
                                .is_some_and(|r| Some(r.desired.as_str()) == node.url.as_deref());
                        if !rejected_add {
                            ops.push(json!({ "op": "remove", "id": id }));
                            if existing.parent.as_deref() == Some(folder.as_str()) {
                                removed_in_folder = true;
                            } else if let Some(prev_parent) = &existing.parent
                                && let Some(prev_kids) = working_children.get_mut(prev_parent)
                            {
                                prev_kids.retain(|c| c != id);
                            }
                            let mut dropping = vec![id.clone()];
                            while let Some(gone) = dropping.pop() {
                                if !removed_from_target.insert(gone.clone()) {
                                    continue;
                                }
                                known_folders.remove(&gone);
                                if let Some(sub) = working_children.remove(&gone) {
                                    dropping.extend(sub);
                                }
                            }
                            let parent = node
                                .parent
                                .as_deref()
                                .filter(|p| known_folders.contains(*p))
                                .unwrap_or(other.as_str());
                            if parent == folder {
                                add_into_folder.insert(id.as_str());
                            } else {
                                fallback_adds.push(id.as_str());
                            }
                            if node.folder {
                                replaced_folders.insert(id.clone());
                            }
                        }
                    } else {
                        let rejected_url = !node.folder
                            && rejected_urls
                                .get(id)
                                .is_some_and(|r| Some(r.desired.as_str()) == node.url.as_deref());
                        if let Some(op) = bookmark_update(id, existing, node, !rejected_url) {
                            ops.push(op);
                        }
                    }
                }
            } else {
                let eligible = rescue_ids.contains(id.as_str())
                    || removed_from_target.contains(id)
                    || replaced_folders.contains(&folder);
                if eligible {
                    let rejected_add = !node.folder
                        && rejected_urls
                            .get(id)
                            .is_some_and(|r| Some(r.desired.as_str()) == node.url.as_deref());
                    if !rejected_add {
                        let parent = node
                            .parent
                            .as_deref()
                            .filter(|p| known_folders.contains(*p))
                            .unwrap_or(other.as_str());
                        if parent == folder {
                            add_into_folder.insert(id.as_str());
                        } else {
                            fallback_adds.push(id.as_str());
                        }
                        if node.folder && replaced_folders.contains(&folder) {
                            replaced_folders.insert(id.clone());
                        }
                    }
                }
            }
        }
        if removed_in_folder && let Some(existing_kids) = working_children.get_mut(&folder) {
            existing_kids.retain(|c| !removed_from_target.contains(c));
        }
        if !add_into_folder.is_empty() {
            let existing_kids = working_children.get(&folder).map_or(&[][..], Vec::as_slice);
            let (merged, placements) = merge_siblings_linear(existing_kids, kids, &add_into_folder);
            working_children.insert(folder.clone(), merged);
            for (id, index) in placements {
                let Some(node) = desired.nodes.get(&id) else {
                    continue;
                };
                ops.push(rescue_add_op(&id, node, op_parent(engine, &folder), index));
                if node.folder {
                    known_folders.insert(id.clone());
                    working_children.entry(id).or_default();
                }
            }
        }
        for id in fallback_adds {
            let Some(node) = desired.nodes.get(id) else {
                continue;
            };
            let out_kids = working_children.entry(other.clone()).or_default();
            let index = out_kids.len();
            out_kids.push(id.to_owned());
            ops.push(rescue_add_op(id, node, op_parent(engine, &other), index));
            if node.folder {
                known_folders.insert(id.to_owned());
                working_children.entry(id.to_owned()).or_default();
            }
        }
        for id in kids {
            if desired.nodes.get(id).is_some_and(|n| n.folder) {
                queue.push(id.clone());
            }
        }
    }
    ops
}

fn overlay_rejected_nodes(
    chrome_merged: &Flat,
    local: &Flat,
    rejected_urls: &HashMap<String, RejectedUrl>,
    engine: &str,
) -> Flat {
    let mut out = chrome_merged.clone();
    let (bar, other) = roots_for(engine);
    let mut queue = vec![bar, other.clone()];
    let mut next = 0;
    while next < queue.len() {
        let folder = queue[next].clone();
        next += 1;
        let kids: &[String] = local.children.get(&folder).map_or(&[], Vec::as_slice);
        let mut insert_into_folder: HashSet<&str> = HashSet::new();
        let mut fallback_adds: Vec<String> = Vec::new();
        for id in kids {
            let Some(node) = local.nodes.get(id) else {
                continue;
            };
            if node.folder {
                queue.push(id.clone());
                continue;
            }
            let Some(rejected) = rejected_urls.get(id) else {
                continue;
            };
            if node.url.as_deref() != Some(rejected.desired.as_str()) {
                continue;
            }
            if let Some(existing) = out.nodes.get_mut(id) {
                if !existing.folder
                    && rejected
                        .chromium_baseline
                        .as_deref()
                        .is_some_and(|base| existing.url.as_deref() == Some(base))
                {
                    existing.url = Some(rejected.desired.clone());
                }
            } else if rejected.chromium_baseline.is_none() {
                let target_parent = node
                    .parent
                    .as_deref()
                    .filter(|p| out.nodes.get(*p).is_some_and(|n| n.folder))
                    .unwrap_or(other.as_str())
                    .to_owned();
                out.nodes.insert(
                    id.clone(),
                    FlatNode {
                        folder: false,
                        parent: Some(target_parent.clone()),
                        title: node.title.clone(),
                        url: Some(rejected.desired.clone()),
                        added_at: node.added_at,
                        key: node.key.clone(),
                    },
                );
                if target_parent == folder {
                    insert_into_folder.insert(id.as_str());
                } else {
                    fallback_adds.push(id.clone());
                }
            }
        }
        if !insert_into_folder.is_empty() {
            let existing_kids = out.children.get(&folder).map_or(&[][..], Vec::as_slice);
            let (merged, _) = merge_siblings_linear(existing_kids, kids, &insert_into_folder);
            out.children.insert(folder.clone(), merged);
        }
        if !fallback_adds.is_empty() {
            out.children
                .entry(other.clone())
                .or_default()
                .extend(fallback_adds);
        }
    }
    out
}

fn filter_rejected_ops(
    ops: Vec<Value>,
    desired: &Flat,
    rejected_urls: &HashMap<String, RejectedUrl>,
) -> Vec<Value> {
    if rejected_urls.is_empty() {
        return ops;
    }
    let mut out = Vec::with_capacity(ops.len());
    for mut op in ops {
        let kind = op.get("op").and_then(Value::as_str).unwrap_or_default();
        let id = op.get("id").and_then(Value::as_str).unwrap_or_default();
        let Some(rejected) = rejected_urls.get(id) else {
            out.push(op);
            continue;
        };
        let op_url = op
            .get("u")
            .and_then(Value::as_str)
            .or_else(|| desired.nodes.get(id).and_then(|n| n.url.as_deref()));
        if op_url != Some(rejected.desired.as_str()) {
            out.push(op);
            continue;
        }
        if kind == "add" {
            continue;
        }
        if kind == "update"
            && let Some(obj) = op.as_object_mut()
        {
            obj.remove("u");
            if obj.contains_key("t") || obj.contains_key("key") {
                out.push(op);
            }
            continue;
        }
        out.push(op);
    }
    out
}

fn prune_rejected_urls(rejected_urls: &mut HashMap<String, RejectedUrl>, tree: &BookmarkTree) {
    if rejected_urls.is_empty() {
        return;
    }
    rejected_urls.retain(|id, rejected| {
        matches!(
            tree.get(id),
            Some(BookmarkNode::Url { url, .. }) if url == &rejected.desired
        )
    });
}

async fn run_off_main<T: Send + 'static>(
    coordinator: &AppCoordinator,
    job: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    #[cfg(test)]
    {
        let mut bridge = coordinator.bridge.lock();
        if std::mem::take(&mut bridge.bookmark_sync.fail_next_offload) {
            return None;
        }
    }
    if !coordinator.has_spawner() {
        return Some(job());
    }
    let (tx, rx) = futures::channel::oneshot::channel();
    let wake = coordinator.weak();
    let slot = Arc::new(Mutex::new(Some(job)));
    let worker_slot = Arc::clone(&slot);
    let started =
        crate::counted::utility_under("ardia-bookmarks", crate::counted::token(), move || {
            if let Some(work) = worker_slot.lock().take() {
                let out = work();
                let _ = tx.send(out);
                if let Some(coordinator) = wake.upgrade() {
                    coordinator.wake();
                }
            }
        });
    if started.is_err() {
        return slot.lock().take().map(|work| work());
    }
    match rx.await {
        Ok(out) => Some(out),
        Err(_) => {
            if let Some(work) = slot.lock().take() {
                return Some(work());
            }
            log::warn!("[bookmarks] off-main-thread bookmark worker ended without a result");
            None
        }
    }
}

enum SettledBookmarkWrite {
    RejectedUrl(String),
    UnconfirmedKey(String),
}

enum ReadWork {
    Unchanged,
    Apply {
        fetched: Arc<Flat>,
        applied_shadow: Arc<Flat>,
        next_tree: Arc<BookmarkTree>,
        tree_changed: bool,
        to_send: Vec<Value>,
        url_updates: HashMap<String, PendingUrlUpdate>,
        added_url_ids: Vec<String>,
        verified_rejected: HashMap<String, RejectedUrl>,
        settled_writes: Vec<SettledBookmarkWrite>,
    },
}

struct ReadInputs {
    engine: String,
    answer: Value,
    shadow: Option<Arc<Flat>>,
    pending_attempt: Option<Arc<Flat>>,
    shown_tree: Option<Arc<BookmarkTree>>,
    synced_tree: Option<Arc<BookmarkTree>>,
    current_tree: Option<Arc<BookmarkTree>>,
    rejected_urls: HashMap<String, RejectedUrl>,
    verify_url_updates: HashMap<String, PendingUrlUpdate>,
    unconfirmed_keys: HashMap<String, UnconfirmedKey>,
    now: i64,
}

fn prepare_read_work(inputs: ReadInputs) -> Option<ReadWork> {
    let ReadInputs {
        engine,
        answer,
        shadow,
        pending_attempt,
        shown_tree,
        synced_tree,
        current_tree,
        mut rejected_urls,
        verify_url_updates,
        mut unconfirmed_keys,
        now,
    } = inputs;
    let mut fetched = flat_from_engine(&answer, &engine)?;
    let had_unconfirmed_keys = !unconfirmed_keys.is_empty();
    let mut settled_writes = Vec::new();
    let mut retry_keys = Vec::new();
    unconfirmed_keys.retain(|id, key| {
        if key.retry_after_add
            && fetched
                .nodes
                .get(id)
                .is_some_and(|node| node.folder == key.folder && node.key != key.desired)
            && current_tree
                .as_ref()
                .and_then(|tree| tree.get(id))
                .is_some_and(|node| {
                    matches!(node, BookmarkNode::Folder { .. }) == key.folder
                        && node_sync_key(node) == key.desired.as_deref()
                })
        {
            retry_keys.push((id.clone(), key.desired.clone()));
        }
        if let Some(node) = fetched.nodes.get_mut(id).filter(|node| {
            !key.retry_after_add
                && node.folder == key.folder
                && node.key == key.baseline
                && node.key != key.desired
        }) {
            node.key.clone_from(&key.desired);
            true
        } else {
            settled_writes.push(SettledBookmarkWrite::UnconfirmedKey(id.clone()));
            false
        }
    });
    let fetched = Arc::new(fetched);
    let mut superseded_rejected: HashMap<String, String> = HashMap::new();
    rejected_urls.retain(|id, rejected| {
        let keep = match &rejected.chromium_baseline {
            Some(baseline) => fetched
                .nodes
                .get(id)
                .is_some_and(|n| !n.folder && n.url.as_deref() == Some(baseline.as_str())),
            None => !fetched.nodes.contains_key(id),
        };
        if !keep {
            settled_writes.push(SettledBookmarkWrite::RejectedUrl(id.clone()));
            if rejected.chromium_baseline.is_some() {
                superseded_rejected.insert(id.clone(), rejected.desired.clone());
            }
        }
        keep
    });
    let mut verified_rejected: HashMap<String, RejectedUrl> = HashMap::new();
    let mut accepted_url_updates: HashMap<String, String> = HashMap::new();
    for (id, pending) in &verify_url_updates {
        let fetched_url = fetched
            .nodes
            .get(id)
            .filter(|n| !n.folder)
            .and_then(|n| n.url.as_deref());
        let chrome_unchanged = fetched_url.is_some_and(|u| {
            if u == pending.attempted_url.as_str() {
                return false;
            }
            if u == pending.old_url.as_str() || pending.confirmed_old_url.as_deref() == Some(u) {
                return true;
            }
            !pending.unverified_old_urls.is_empty()
                && pending.unverified_old_urls.iter().any(|old| {
                    url::Url::parse(old)
                        .ok()
                        .is_some_and(|parsed| parsed.as_str() == u)
                })
                && !url::Url::parse(&pending.attempted_url)
                    .ok()
                    .is_some_and(|parsed| parsed.as_str() == u)
        });
        if chrome_unchanged {
            let still_attempted = current_tree.as_deref().is_some_and(|t| {
                matches!(
                    t.get(id),
                    Some(BookmarkNode::Url { url, .. }) if url == &pending.attempted_url
                )
            });
            if still_attempted {
                let baseline = fetched_url
                    .map(str::to_owned)
                    .unwrap_or_else(|| pending.old_url.clone());
                let rejected = RejectedUrl {
                    desired: pending.attempted_url.clone(),
                    chromium_baseline: Some(baseline),
                };
                verified_rejected.insert(id.clone(), rejected.clone());
                rejected_urls.insert(id.clone(), rejected);
            }
        } else {
            accepted_url_updates.insert(id.clone(), pending.attempted_url.clone());
            settled_writes.push(SettledBookmarkWrite::RejectedUrl(id.clone()));
            rejected_urls.remove(id);
        }
    }
    let unchanged_local = if pending_attempt.is_some() {
        false
    } else if shadow.is_some() {
        opt_arc_ptr_eq(&current_tree, &synced_tree)
    } else {
        opt_arc_ptr_eq(&current_tree, &shown_tree)
    };
    let has_fetched_pending = current_tree.as_deref().is_some_and(|t| {
        let blocked = tree_pending_recreation_descendants(&fetched, t);
        t.pending_engine().iter().any(|id| {
            !blocked.contains(id.as_str())
                && fetched
                    .nodes
                    .get(id.as_str())
                    .zip(t.get(id.as_str()))
                    .is_some_and(|(f, n)| fetched_matches_tree_node(f, n))
        })
    });
    if unchanged_local
        && pending_attempt.is_none()
        && !had_unconfirmed_keys
        && verify_url_updates.is_empty()
        && settled_writes.is_empty()
        && !has_fetched_pending
        && shadow.as_deref() == Some(fetched.as_ref())
        && opt_arc_ptr_eq(&current_tree, &synced_tree)
        && current_tree.is_some()
    {
        return Some(ReadWork::Unchanged);
    }

    let normalized = if !unchanged_local || shadow.is_none() {
        current_tree
            .as_deref()
            .and_then(|t| normalize_non_uuid_ids(t, shadow.as_deref(), Some(fetched.as_ref()), now))
    } else {
        None
    };

    let effective_tree = normalized
        .as_ref()
        .map(|n| &n.tree)
        .or(current_tree.as_deref());

    let rescue_ids: HashSet<&str> = if shadow.is_none() {
        let mut ids: HashSet<&str> = HashSet::new();
        if let Some(norm) = &normalized {
            ids.extend(norm.newly_allocated.iter().map(String::as_str));
        }
        if let Some(tree) = effective_tree {
            for id in tree.pending_engine() {
                let matched = fetched
                    .nodes
                    .get(id.as_str())
                    .zip(tree.get(id.as_str()))
                    .is_some_and(|(f, n)| fetched_matches_tree_node(f, n));
                if !matched {
                    ids.insert(id.as_str());
                }
            }
        }
        ids
    } else {
        HashSet::new()
    };

    let cold_key_intent = |tree: &BookmarkTree, id: &str, local: &BookmarkNode| {
        tree.pending_engine_keys().contains(id)
            || shown_tree
                .as_ref()
                .and_then(|shown| shown.get(id))
                .is_some_and(|shown| {
                    matches!(shown, BookmarkNode::Folder { .. })
                        == matches!(local, BookmarkNode::Folder { .. })
                        && node_sync_key(shown) != node_sync_key(local)
                })
    };
    let desired = if !unchanged_local
        || normalized.is_some()
        || !rescue_ids.is_empty()
        || !rejected_urls.is_empty()
    {
        effective_tree.map(|tree| {
            let mut desired = flat_from_tree(tree);
            if shadow.is_none() {
                for (id, node) in &mut desired.nodes {
                    if let Some(prior) = fetched
                        .nodes
                        .get(id)
                        .filter(|prior| prior.folder == node.folder)
                        && let Some(local) = tree.get(id)
                        && !cold_key_intent(tree, id, local)
                    {
                        node.key.clone_from(&prior.key);
                    }
                }
            }
            desired
        })
    } else {
        None
    };

    let mut chrome_flat = if unchanged_local {
        (*fetched).clone()
    } else {
        let shown_flat = if shadow.is_some() {
            None
        } else {
            Some(shown_tree.as_deref().map_or_else(
                || flat_from_tree(&BookmarkTree::new(&engine, 0)),
                |shown| {
                    let normalized_shown =
                        normalize_non_uuid_ids(shown, None, Some(fetched.as_ref()), 0);
                    flat_from_tree(normalized_shown.as_ref().map_or(shown, |n| &n.tree))
                },
            ))
        };
        let adjusted_shadow = if (!accepted_url_updates.is_empty()
            || !superseded_rejected.is_empty())
            && let Some(shadow_flat) = shadow.as_deref()
        {
            let mut copy = shadow_flat.clone();
            for (id, rejected_desired) in &superseded_rejected {
                if let Some(node) = copy.nodes.get_mut(id)
                    && !node.folder
                {
                    node.url = Some(rejected_desired.clone());
                }
            }
            for (id, attempted_url) in &accepted_url_updates {
                if let Some(node) = copy.nodes.get_mut(id)
                    && !node.folder
                {
                    node.url = Some(attempted_url.clone());
                }
            }
            Some(copy)
        } else {
            None
        };
        let base = adjusted_shadow
            .as_ref()
            .or(shadow.as_deref())
            .or(shown_flat.as_ref());
        match (base, desired.as_ref()) {
            (Some(base), Some(desired_flat)) => {
                let desired_clean = flat_without_rejected(desired_flat, Some(base), &rejected_urls);
                if let Some(attempt) = pending_attempt.as_deref() {
                    let mut attempt_clean =
                        flat_without_rejected(attempt, Some(base), &rejected_urls);
                    if !superseded_rejected.is_empty() {
                        for (id, rejected_desired) in &superseded_rejected {
                            if let Some(node) = attempt_clean.nodes.get_mut(id)
                                && !node.folder
                            {
                                node.url = Some(rejected_desired.clone());
                            }
                        }
                    }
                    let recreated_missing: HashSet<&str> =
                        collect_recreated_subtree_ids(base, &attempt_clean, &fetched)
                            .into_iter()
                            .filter(|id| !fetched.nodes.contains_key(*id))
                            .collect();
                    let mut rebased_fetched = (*fetched).clone();
                    if !recreated_missing.is_empty() {
                        let restore_ops = rescue_pending_ops(
                            &attempt_clean,
                            &recreated_missing,
                            &rebased_fetched,
                            &rejected_urls,
                            &engine,
                        );
                        if !restore_ops.is_empty() {
                            rebased_fetched = apply_ops(&rebased_fetched, &restore_ops, &engine);
                        }
                    }
                    let pre_edits = rebase_ops_for_target(
                        base,
                        &attempt_clean,
                        &rebased_fetched,
                        &engine,
                        true,
                    );
                    let after_pre = if pre_edits.is_empty() {
                        rebased_fetched
                    } else {
                        apply_ops(&rebased_fetched, &pre_edits, &engine)
                    };
                    let post_edits = rebase_ops_for_target(
                        &attempt_clean,
                        &desired_clean,
                        &after_pre,
                        &engine,
                        false,
                    );
                    if post_edits.is_empty() {
                        after_pre
                    } else {
                        apply_ops(&after_pre, &post_edits, &engine)
                    }
                } else {
                    let edits =
                        rebase_ops_for_target(base, &desired_clean, &fetched, &engine, false);
                    if edits.is_empty() {
                        (*fetched).clone()
                    } else {
                        apply_ops(&fetched, &edits, &engine)
                    }
                }
            }
            _ => (*fetched).clone(),
        }
    };

    if shadow.is_none()
        && !rescue_ids.is_empty()
        && let Some(desired_flat) = desired.as_ref()
    {
        let rescue_ops = rescue_pending_ops(
            desired_flat,
            &rescue_ids,
            &chrome_flat,
            &rejected_urls,
            &engine,
        );
        if !rescue_ops.is_empty() {
            chrome_flat = apply_ops(&chrome_flat, &rescue_ops, &engine);
        }
    }

    if shadow.is_none()
        && let Some(tree) = effective_tree
    {
        for (id, node) in &mut chrome_flat.nodes {
            if node.parent.is_some()
                && fetched
                    .nodes
                    .get(id)
                    .is_some_and(|prior| prior.folder == node.folder)
                && let Some(local) = tree.get(id)
                && matches!(local, BookmarkNode::Folder { .. }) == node.folder
                && cold_key_intent(tree, id, local)
            {
                node.key = node_sync_key(local).map(str::to_owned);
            }
        }
    }
    for (id, key) in retry_keys {
        if let Some(node) = chrome_flat.nodes.get_mut(&id) {
            node.key = key;
        }
    }
    let chrome_merged = Arc::new(chrome_flat);
    let to_send = if chrome_merged.as_ref() == fetched.as_ref() {
        Vec::new()
    } else {
        filter_rejected_ops(
            bookmark_ops(&fetched, &chrome_merged, &engine),
            &chrome_merged,
            &rejected_urls,
        )
    };
    let url_updates = collect_url_updates(&fetched, &to_send);
    let added_url_ids = collect_added_url_ids(&to_send);
    let applied_shadow = if to_send.is_empty() {
        Arc::clone(&fetched)
    } else {
        Arc::new(apply_ops(&fetched, &to_send, &engine))
    };

    let store_flat = if !rejected_urls.is_empty()
        && let Some(desired_flat) = desired.as_ref()
    {
        Some(overlay_rejected_nodes(
            &chrome_merged,
            desired_flat,
            &rejected_urls,
            &engine,
        ))
    } else {
        None
    };
    let final_flat = store_flat.as_ref().unwrap_or(chrome_merged.as_ref());
    let (bar, other) = roots_for(&engine);
    let recreating_ids = collect_pending_recreation_descendants(&fetched, final_flat, &bar, &other);
    let pending_engine: HashSet<BookmarkId> = final_flat
        .nodes
        .iter()
        .filter(|(id, node)| {
            id.as_str() != bar
                && id.as_str() != other
                && (recreating_ids.contains(id.as_str())
                    || !fetched
                        .nodes
                        .get(id.as_str())
                        .is_some_and(|f| flat_node_content_eq(f, node)))
        })
        .map(|(id, _)| BookmarkId::new(id.as_str()))
        .collect();
    let pending_keys = unconfirmed_keys
        .iter()
        .filter(|(id, key)| {
            final_flat
                .nodes
                .get(id.as_str())
                .is_some_and(|node| node.folder == key.folder && node.key == key.desired)
        })
        .map(|(id, _)| BookmarkId::new(id));
    let next_tree = Arc::new(
        tree_from_flat_with_pending(
            final_flat,
            &engine,
            current_tree.as_deref(),
            pending_engine,
            now,
        )
        .with_pending_engine_keys(
            pending_keys.chain(
                written_key_ids(&to_send)
                    .into_iter()
                    .map(|(id, _)| BookmarkId::new(id)),
            ),
        ),
    );
    let tree_changed = current_tree.as_deref() != Some(next_tree.as_ref())
        || current_tree.as_deref().is_some_and(|t| {
            t.pending_engine() != next_tree.pending_engine()
                || t.pending_engine_keys() != next_tree.pending_engine_keys()
        });
    Some(ReadWork::Apply {
        fetched,
        applied_shadow,
        next_tree,
        tree_changed,
        to_send,
        url_updates,
        added_url_ids,
        verified_rejected,
        settled_writes,
    })
}

struct PushWork {
    normalized: Option<Arc<BookmarkTree>>,
    applied_shadow: Arc<Flat>,
    ops: Vec<Value>,
    url_updates: HashMap<String, PendingUrlUpdate>,
    added_url_ids: Vec<String>,
    diff_ms: u64,
}

fn prepare_push_work(
    shadow: &Flat,
    desired_tree: &BookmarkTree,
    engine: &str,
    rejected_urls: &HashMap<String, RejectedUrl>,
    verify_url_updates: &HashMap<String, PendingUrlUpdate>,
    unverified_urls: &HashMap<String, Option<String>>,
    now: i64,
) -> PushWork {
    let normalized =
        normalize_non_uuid_ids(desired_tree, Some(shadow), None, now).map(|n| Arc::new(n.tree));
    let effective = normalized.as_deref().unwrap_or(desired_tree);
    let desired_flat = flat_from_tree(effective);
    let advanced_shadow = if verify_url_updates.is_empty() {
        None
    } else {
        let mut copy = shadow.clone();
        for (id, pending) in verify_url_updates {
            if let Some(node) = copy.nodes.get_mut(id)
                && !node.folder
            {
                node.url = Some(pending.attempted_url.clone());
            }
        }
        Some(copy)
    };
    let diff_base = advanced_shadow.as_ref().unwrap_or(shadow);
    let chrome_desired = flat_without_rejected(&desired_flat, Some(diff_base), rejected_urls);
    let diff_started = std::time::Instant::now();
    let ops = bookmark_ops(diff_base, &chrome_desired, engine);
    let diff_ms = diff_started.elapsed().as_millis() as u64;
    let mut url_updates = collect_url_updates(diff_base, &ops);
    for (id, pending) in &mut url_updates {
        if let Some(prev) = verify_url_updates.get(id) {
            pending.confirmed_old_url = Some(
                prev.confirmed_old_url
                    .clone()
                    .unwrap_or_else(|| prev.old_url.clone()),
            );
        } else if let Some(Some(confirmed)) = unverified_urls.get(id) {
            pending.confirmed_old_url = Some(confirmed.clone());
        }
    }
    let added_url_ids = collect_added_url_ids(&ops);
    let applied_shadow = if ops.is_empty() {
        Arc::new(shadow.clone())
    } else {
        Arc::new(apply_ops(diff_base, &ops, engine))
    };
    PushWork {
        normalized,
        applied_shadow,
        ops,
        url_updates,
        added_url_ids,
        diff_ms,
    }
}

struct ApplyContext {
    applied_shadow: Arc<Flat>,
    attempted_tree: Arc<BookmarkTree>,
    url_updates: HashMap<String, PendingUrlUpdate>,
    added_url_ids: Vec<String>,
    key_updates: Vec<(String, bool)>,
}

fn written_key_ids(ops: &[Value]) -> Vec<(String, bool)> {
    ops.iter()
        .filter(|op| matches!(op["op"].as_str(), Some("add" | "update")) && op.get("key").is_some())
        .filter_map(|op| Some((op["id"].as_str()?.to_owned(), op["op"] == "add")))
        .collect()
}

struct BookmarkWorkToken {
    profile: ProfileId,
    expected_folder: String,
    expected_gen: u64,
}

struct BusyGuard {
    coordinator: std::sync::Weak<AppCoordinator>,
    engine: String,
    active: bool,
}

impl BusyGuard {
    fn new(coordinator: std::sync::Weak<AppCoordinator>, engine: String) -> Self {
        Self {
            coordinator,
            engine,
            active: true,
        }
    }

    fn finish(mut self) {
        self.active = false;
        if let Some(me) = self.coordinator.upgrade() {
            me.finish_bookmark_work(&self.engine);
        }
    }

    fn release_without_reschedule(mut self) {
        self.active = false;
        if let Some(me) = self.coordinator.upgrade()
            && let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&self.engine)
        {
            entry.busy = false;
            entry.need_read = false;
            entry.need_push = false;
        }
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        if let Some(me) = self.coordinator.upgrade() {
            let reschedule = {
                let mut bridge = me.bridge.lock();
                if let Some(entry) = bridge.bookmark_sync.engines.get_mut(&self.engine) {
                    entry.busy = false;
                    !me.is_shutting_down() && (entry.need_read || entry.need_push)
                } else {
                    false
                }
            };
            if reschedule {
                let weak = self.coordinator.clone();
                let engine = self.engine.clone();
                me.post(move |_| {
                    if let Some(me) = weak.upgrade() {
                        me.work_engine_bookmarks(&engine);
                    }
                });
            }
        }
    }
}

impl AppCoordinator {
    fn has_bookmark_profile(state: &BrowserState, engine: &str) -> bool {
        state
            .profile_order
            .iter()
            .any(|p| !p.is_incognito() && state.engine_profile(p) == engine)
    }

    fn loaded_bookmark_profile(&self, state: &BrowserState, engine: &str) -> Option<ProfileId> {
        let canonical = crate::reconcile::chromium_profile_folder(engine);
        state
            .profile_order
            .iter()
            .find(|p| {
                !p.is_incognito()
                    && crate::reconcile::canonical_profile_folder(state, p) == canonical
                    && self.engine_profile(p).is_some()
            })
            .cloned()
    }

    fn bookmark_work_token(&self, state: &BrowserState, profile: &ProfileId) -> BookmarkWorkToken {
        BookmarkWorkToken {
            profile: profile.clone(),
            expected_folder: crate::reconcile::canonical_profile_folder(state, profile),
            expected_gen: self.bridge.lock().profile_generation(profile),
        }
    }

    fn bookmark_token_valid(&self, token: &BookmarkWorkToken) -> bool {
        if self.is_shutting_down() {
            return false;
        }
        let state = self.store.snapshot();
        state.profiles.contains_key(&token.profile)
            && crate::reconcile::canonical_profile_folder(&state, &token.profile)
                == token.expected_folder
            && self.bridge.lock().profile_generation(&token.profile) == token.expected_gen
    }

    fn abort_stale_bookmark_work(
        &self,
        engine: &str,
        aborted_attempt: Option<Arc<Flat>>,
        guard: BusyGuard,
    ) {
        let state = self.store.snapshot();
        if !Self::has_bookmark_profile(&state, engine) {
            self.bridge.lock().bookmark_sync.engines.remove(engine);
            guard.release_without_reschedule();
        } else if self.is_shutting_down() {
            guard.release_without_reschedule();
        } else {
            let has_loaded = self.loaded_bookmark_profile(&state, engine).is_some();
            if let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
                if let Some(attempt) = aborted_attempt {
                    entry.pending_attempt = Some(attempt);
                }
                if has_loaded {
                    entry.need_read = true;
                } else {
                    entry.started = false;
                }
            }
            guard.finish();
        }
    }

    fn handle_failed_read(
        &self,
        engine: &str,
        is_recovery: bool,
        recovery_tree: Option<Arc<BookmarkTree>>,
        had_push: bool,
        guard: BusyGuard,
    ) {
        let latest_tree = self.store.snapshot().bookmarks.get(engine).cloned();
        if let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
            if is_recovery {
                let edited_during_recovery =
                    recovery_tree.is_some() && !opt_arc_ptr_eq(&latest_tree, &recovery_tree);
                if edited_during_recovery {
                    entry.clear_failures();
                    entry.paused_tree = None;
                    entry.need_read = true;
                    entry.recovery_read = true;
                    entry.recovery_tree = latest_tree;
                } else {
                    let target_tree = recovery_tree.or(latest_tree.clone());
                    let failures = entry.record_failure(target_tree.as_ref());
                    if failures <= MAX_APPLY_RETRIES {
                        entry.need_read = true;
                        entry.recovery_read = true;
                        entry.recovery_tree = target_tree;
                    } else {
                        log::warn!(
                            "[bookmarks] stopping bookmark recovery reads for {engine} after {} failures",
                            failures
                        );
                        let canonical_fallback = entry.pending_attempt.is_none()
                            && entry.shadow.is_some()
                            && (!entry.verify_url_updates.is_empty()
                                || !entry.unverified_urls.is_empty())
                            && latest_tree
                                .as_ref()
                                .is_some_and(|t| Self::tree_needs_push(entry, t));
                        entry.recovery_read = false;
                        entry.recovery_tree = None;
                        if canonical_fallback {
                            entry.mark_url_updates_unverified();
                            entry.clear_failures();
                            entry.need_push = true;
                            entry.skip_canonical_read = true;
                        } else {
                            entry.paused_tree = latest_tree;
                        }
                    }
                }
            } else if (!entry.verify_url_updates.is_empty() || !entry.unconfirmed_keys.is_empty())
                && entry.shadow.is_some()
            {
                let verify_tree = entry.synced_tree.clone().or_else(|| latest_tree.clone());
                let failures = entry.record_failure(verify_tree.as_ref());
                if failures <= MAX_APPLY_RETRIES {
                    entry.need_read = true;
                    if had_push {
                        entry.need_push = true;
                    }
                } else {
                    entry.mark_url_updates_unverified();
                    if had_push {
                        entry.need_push = true;
                    }
                }
            } else if had_push && entry.shadow.is_some() {
                if entry.pending_attempt.is_some() {
                    entry.need_read = true;
                    entry.recovery_read = true;
                    entry.recovery_tree = latest_tree;
                } else {
                    entry.need_push = true;
                }
            }
        }
        guard.finish();
    }

    fn tree_needs_push(entry: &EngineState, tree: &Arc<BookmarkTree>) -> bool {
        entry.shadow.is_some()
            && !entry
                .synced_tree
                .as_ref()
                .is_some_and(|synced| Arc::ptr_eq(synced, tree))
            && !entry
                .paused_tree
                .as_ref()
                .is_some_and(|paused| Arc::ptr_eq(paused, tree))
            && !entry
                .installing_tree
                .as_ref()
                .is_some_and(|installing| Arc::ptr_eq(installing, tree))
    }

    pub(crate) fn bookmarks_need_push(&self, state: &BrowserState) -> bool {
        let bridge = self.bridge.lock();
        bridge.bookmark_sync.engines.iter().any(|(engine, entry)| {
            state
                .bookmarks
                .get(engine)
                .is_some_and(|tree| Self::tree_needs_push(entry, tree))
        })
    }

    pub(crate) fn engine_bookmarks_read(&self, engine: &str) -> bool {
        self.bridge
            .lock()
            .bookmark_sync
            .engines
            .get(engine)
            .is_some_and(|e| e.shadow.is_some())
    }

    pub(crate) fn load_engine_bookmarks(&self) {
        if self.is_shutting_down() {
            return;
        }
        let state = self.store.snapshot();
        for profile in state.profile_order.iter() {
            if profile.is_incognito() || self.engine_profile(profile).is_none() {
                continue;
            }
            let engine = state.engine_profile(profile);
            let start = {
                let mut bridge = self.bridge.lock();
                let entry = bridge
                    .bookmark_sync
                    .engines
                    .entry(engine.clone())
                    .or_default();
                let first = !std::mem::replace(&mut entry.started, true);
                if first && entry.shadow.is_none() {
                    entry.shown_tree = state.bookmarks.get(&engine).cloned();
                }
                first
            };
            if start {
                self.read_engine_bookmarks(&engine);
            }
        }
    }

    pub(crate) fn refresh_engine_bookmarks(&self, event: Option<&ardia_engine::ServiceEvent>) {
        if self.is_shutting_down() {
            return;
        }
        let folder = crate::reconcile::chromium_profile_folder;
        let canonical = event.map(|e| folder(crate::history_sync::event_profile_folder(e)));
        let engines: Vec<String> = {
            let mut bridge = self.bridge.lock();
            bridge
                .bookmark_sync
                .engines
                .iter_mut()
                .filter(|(key, entry)| {
                    (entry.shadow.is_some() || entry.started || entry.busy)
                        && canonical.as_ref().is_none_or(|name| folder(key) == *name)
                })
                .map(|(key, entry)| {
                    entry.clear_failures();
                    entry.paused_tree = None;
                    entry.recovery_tree = None;
                    key.clone()
                })
                .collect()
        };
        for engine in engines {
            self.read_engine_bookmarks(&engine);
        }
    }

    pub(crate) fn push_engine_bookmarks(&self) {
        if self.is_shutting_down() {
            return;
        }
        let state = self.store.snapshot();
        let engines: Vec<String> = {
            let mut bridge = self.bridge.lock();
            bridge
                .bookmark_sync
                .engines
                .iter_mut()
                .filter(|(engine, entry)| {
                    state
                        .bookmarks
                        .get(engine.as_str())
                        .is_some_and(|tree| Self::tree_needs_push(entry, tree))
                })
                .map(|(engine, entry)| {
                    let current_tree = state.bookmarks.get(engine.as_str()).cloned();
                    let switching_recovery = entry.pending_attempt.is_some()
                        && entry.recovery_tree.is_some()
                        && !opt_arc_ptr_eq(&entry.recovery_tree, &current_tree);
                    let switching_failed_tree = entry.last_failed_tree.is_some()
                        && !opt_arc_ptr_eq(&entry.last_failed_tree, &current_tree);
                    if (!entry.busy && !entry.need_read)
                        || entry.paused_tree.is_some()
                        || switching_recovery
                        || switching_failed_tree
                    {
                        entry.clear_failures();
                        entry.paused_tree = None;
                    }
                    entry.skip_canonical_read = false;
                    if entry.pending_attempt.is_some() {
                        entry.need_read = true;
                        entry.recovery_read = true;
                        entry.recovery_tree = current_tree;
                        entry.need_push = false;
                    } else {
                        entry.need_push = true;
                    }
                    engine.clone()
                })
                .collect()
        };
        for engine in engines {
            self.work_engine_bookmarks(&engine);
        }
    }

    fn read_engine_bookmarks(&self, engine: &str) {
        self.bridge
            .lock()
            .bookmark_sync
            .engines
            .entry(engine.to_owned())
            .or_default()
            .need_read = true;
        self.work_engine_bookmarks(engine);
    }

    fn install_bookmarks_tree(
        &self,
        engine: &str,
        expected: Option<&Arc<BookmarkTree>>,
        next_tree: &Arc<BookmarkTree>,
    ) -> ReplaceBookmarksOutcome {
        {
            let mut bridge = self.bridge.lock();
            if let Some(entry) = bridge.bookmark_sync.engines.get_mut(engine) {
                entry.installing_tree = Some(Arc::clone(next_tree));
            }
        }
        let outcome =
            self.store
                .replace_bookmarks_if_current(engine, expected, Arc::clone(next_tree));
        if let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
            entry.installing_tree = None;
        }
        outcome
    }

    fn handle_apply_reply(
        &self,
        engine: &str,
        reply: Result<Value, ardia_engine::EngineError>,
        ctx: ApplyContext,
        guard: BusyGuard,
    ) {
        let ApplyContext {
            applied_shadow,
            attempted_tree,
            url_updates,
            added_url_ids,
            key_updates,
        } = ctx;
        let mut latest_tree = self.store.snapshot().bookmarks.get(engine).cloned();
        let mut bridge = self.bridge.lock();
        let Some(entry) = bridge.bookmark_sync.engines.get_mut(engine) else {
            drop(bridge);
            guard.release_without_reschedule();
            return;
        };
        match reply {
            Ok(value) => {
                let skipped = value.get("skipped").and_then(Value::as_u64).unwrap_or(0);
                let invalid: Vec<String> = value
                    .get("invalid")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if !invalid.is_empty() {
                    for id in &invalid {
                        if let Some(BookmarkNode::Url { url, .. }) = attempted_tree.get(id) {
                            entry.rejected_urls.insert(
                                id.clone(),
                                RejectedUrl {
                                    desired: url.clone(),
                                    chromium_baseline: None,
                                },
                            );
                        } else if let Some(url) = applied_shadow
                            .nodes
                            .get(id)
                            .and_then(|node| node.url.clone())
                        {
                            entry.rejected_urls.insert(
                                id.clone(),
                                RejectedUrl {
                                    desired: url,
                                    chromium_baseline: None,
                                },
                            );
                        }
                    }
                    log::warn!(
                        "[bookmarks] Chrome rejected {} invalid bookmark URL(s) in {engine}",
                        invalid.len()
                    );
                }
                if skipped == 0 && invalid.is_empty() {
                    for (id, retry_after_add) in &key_updates {
                        if let Some(node) = applied_shadow.nodes.get(id) {
                            let baseline = entry.unconfirmed_keys.get(id).map_or_else(
                                || {
                                    entry
                                        .shadow
                                        .as_ref()
                                        .and_then(|shadow| shadow.nodes.get(id))
                                        .and_then(|node| node.key.clone())
                                },
                                |key| key.baseline.clone(),
                            );
                            entry.unconfirmed_keys.insert(
                                id.clone(),
                                UnconfirmedKey {
                                    folder: node.folder,
                                    baseline,
                                    desired: node.key.clone(),
                                    retry_after_add: *retry_after_add,
                                },
                            );
                        }
                    }
                    let mut effective_verify = entry.verify_url_updates.clone();
                    effective_verify.extend(url_updates.clone());
                    let shadow_to_store = if effective_verify.is_empty() {
                        Arc::clone(&applied_shadow)
                    } else {
                        let mut copy = (*applied_shadow).clone();
                        for (id, pending) in &effective_verify {
                            if let Some(node) = copy.nodes.get_mut(id)
                                && !node.folder
                            {
                                node.url = Some(
                                    pending
                                        .confirmed_old_url
                                        .clone()
                                        .unwrap_or_else(|| pending.old_url.clone()),
                                );
                            }
                        }
                        Arc::new(copy)
                    };
                    let cleaned = {
                        let confirmed = confirmed_pending(&shadow_to_store, &attempted_tree);
                        (attempted_tree.pending_engine().iter().any(&confirmed)
                            || !key_updates.is_empty())
                        .then(|| {
                            Arc::new(
                                attempted_tree
                                    .without_pending_engine(&confirmed)
                                    .with_pending_engine_keys(
                                        attempted_tree.pending_engine_keys().iter().cloned().chain(
                                            key_updates.iter().map(|(id, _)| BookmarkId::new(id)),
                                        ),
                                    ),
                            )
                        })
                    };
                    let mut final_tree = Arc::clone(&attempted_tree);
                    if let Some(cleaned) = cleaned {
                        drop(bridge);
                        match self.install_bookmarks_tree(engine, Some(&attempted_tree), &cleaned) {
                            ReplaceBookmarksOutcome::Applied => {
                                final_tree = cleaned;
                                latest_tree = Some(Arc::clone(&final_tree));
                            }
                            ReplaceBookmarksOutcome::Stale => {
                                latest_tree = self.store.snapshot().bookmarks.get(engine).cloned();
                            }
                            ReplaceBookmarksOutcome::MissingProfile => {
                                self.bridge.lock().bookmark_sync.engines.remove(engine);
                                guard.release_without_reschedule();
                                return;
                            }
                            ReplaceBookmarksOutcome::Shutdown => {
                                guard.release_without_reschedule();
                                return;
                            }
                        }
                        bridge = self.bridge.lock();
                    }
                    if let Some(entry) = bridge.bookmark_sync.engines.get_mut(engine) {
                        for id in added_url_ids {
                            entry.unverified_urls.entry(id).or_insert(None);
                        }
                        entry
                            .unverified_urls
                            .retain(|id, _| shadow_to_store.nodes.contains_key(id));
                        entry.skip_canonical_read = false;
                        entry.shadow = Some(shadow_to_store);
                        entry.pending_attempt = None;
                        entry.synced_tree = Some(Arc::clone(&final_tree));
                        entry.paused_tree = None;
                        entry.clear_failures();
                        entry.recovery_read = false;
                        entry.recovery_tree = None;
                        if !url_updates.is_empty() {
                            entry.verify_url_updates.extend(url_updates);
                            entry.need_read = true;
                        }
                        entry.need_read |= !key_updates.is_empty()
                            || !self
                                .store
                                .snapshot()
                                .orphaned_folder_looks(engine)
                                .is_empty();
                        if !opt_arc_ptr_eq(&latest_tree, &Some(final_tree)) {
                            entry.need_push = true;
                        }
                    }
                } else if let Some(failures) =
                    entry.retry_failed_apply(applied_shadow, attempted_tree, latest_tree)
                {
                    log::warn!(
                        "[bookmarks] stopping bookmark sync retries for {engine} after {failures} failed apply attempts (skipped={skipped}, invalid={})",
                        invalid.len()
                    );
                }
            }
            Err(problem) => {
                log::warn!("[bookmarks] couldn't save {engine}'s bookmarks to Chrome: {problem}");
                if let Some(failures) =
                    entry.retry_failed_apply(applied_shadow, attempted_tree, latest_tree)
                {
                    log::warn!(
                        "[bookmarks] stopping bookmark sync retries for {engine} after {failures} errors"
                    );
                }
            }
        }
        drop(bridge);
        guard.finish();
    }

    fn work_engine_bookmarks(&self, engine: &str) {
        if self.is_shutting_down() {
            return;
        }
        let take = {
            let mut bridge = self.bridge.lock();
            let state = bridge
                .bookmark_sync
                .engines
                .entry(engine.to_owned())
                .or_default();
            if state.busy || !(state.need_read || state.need_push) {
                None
            } else {
                state.busy = true;
                let read = state.need_read;
                let had_push = state.need_push;
                let (is_recovery, recovery_tree) = if read {
                    state.need_read = false;
                    state.need_push = false;
                    (
                        std::mem::replace(&mut state.recovery_read, false),
                        state.recovery_tree.take(),
                    )
                } else {
                    state.need_push = false;
                    (false, None)
                };
                Some((read, had_push, is_recovery, recovery_tree))
            }
        };
        let Some((read, had_push, is_recovery, recovery_tree)) = take else {
            return;
        };
        let consent = crate::counted::token();
        let guard = BusyGuard::new(self.weak(), engine.to_owned());
        let state_snapshot = self.store.snapshot();
        let Some(profile) = self.loaded_bookmark_profile(&state_snapshot, engine) else {
            if !Self::has_bookmark_profile(&state_snapshot, engine) {
                self.bridge.lock().bookmark_sync.engines.remove(engine);
                guard.release_without_reschedule();
                return;
            }
            if read && let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
                entry.started = false;
            }
            guard.finish();
            return;
        };
        let (Some(core), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            if read && let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
                entry.started = false;
            }
            guard.finish();
            return;
        };
        let token = self.bookmark_work_token(&state_snapshot, &profile);
        let me = self.weak();
        let engine = engine.to_owned();
        if read {
            let watch = Services::new(core.as_ref(), &dir).bookmarks().watch();
            let tree = Services::new(core.as_ref(), &dir).bookmarks().tree();
            let apply_core = core.clone();
            self.spawn(async move {
                let guard = guard;
                let _ = watch.await;
                let answer = tree.await;
                let Some(me) = me.upgrade() else { return };
                if !me.bookmark_token_valid(&token) {
                    me.abort_stale_bookmark_work(&engine, None, guard);
                    return;
                }
                let Ok(answer) = answer else {
                    log::warn!("[bookmarks] couldn't read {engine}'s bookmarks from Chrome");
                    me.handle_failed_read(&engine, is_recovery, recovery_tree, had_push, guard);
                    return;
                };
                let current_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                let (
                    shadow,
                    pending_attempt,
                    shown_tree,
                    synced_tree,
                    rejected_urls,
                    verify_url_updates,
                    unconfirmed_keys,
                ) = {
                    let mut bridge = me.bridge.lock();
                    let Some(entry) = bridge.bookmark_sync.engines.get_mut(&engine) else {
                        drop(bridge);
                        guard.release_without_reschedule();
                        return;
                    };
                    if let Some(tree) = current_tree.as_deref() {
                        prune_rejected_urls(&mut entry.rejected_urls, tree);
                    }
                    (
                        entry.shadow.clone(),
                        entry.pending_attempt.clone(),
                        entry.shown_tree.clone(),
                        entry.synced_tree.clone(),
                        entry.rejected_urls.clone(),
                        entry.verify_url_updates.clone(),
                        entry.unconfirmed_keys.clone(),
                    )
                };
                let checked_verify_updates = verify_url_updates.clone();
                let work_engine = engine.clone();
                let work_current = current_tree.clone();
                let now = ardia_state::store::now_ms();
                let unchanged_shadow = shadow.clone();
                #[cfg(test)]
                let test_me = me.weak();
                let prepared = run_off_main(&me, move || {
                    #[cfg(test)]
                    if let Some(coord) = test_me.upgrade() {
                        let mut bridge = coord.bridge.lock();
                        bridge
                            .bookmark_sync
                            .prep_threads
                            .push(std::thread::current().id());
                        bridge.bookmark_sync.prep_count += 1;
                    }
                    prepare_read_work(ReadInputs {
                        engine: work_engine,
                        answer,
                        shadow,
                        pending_attempt,
                        shown_tree,
                        synced_tree,
                        current_tree: work_current,
                        rejected_urls,
                        verify_url_updates,
                        unconfirmed_keys,
                        now,
                    })
                })
                .await;
                if !me.bookmark_token_valid(&token) {
                    me.abort_stale_bookmark_work(&engine, None, guard);
                    return;
                }
                let Some(Some(prepared)) = prepared else {
                    log::warn!("[bookmarks] couldn't parse {engine}'s bookmarks from Chrome");
                    me.handle_failed_read(&engine, is_recovery, recovery_tree, had_push, guard);
                    return;
                };
                #[cfg(test)]
                {
                    let hook = me.bridge.lock().bookmark_sync.before_read_install.take();
                    if let Some(hook) = hook {
                        hook();
                    }
                }
                match prepared {
                    ReadWork::Unchanged => {
                        let latest_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                        if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                        {
                            entry.pending_attempt = None;
                            entry.unverified_urls.clear();
                            entry.skip_canonical_read = false;
                            entry.clear_failures();
                            entry.paused_tree = None;
                            entry.recovery_read = false;
                            entry.recovery_tree = None;
                            if !opt_arc_ptr_eq(&latest_tree, &current_tree) {
                                entry.need_push = true;
                            }
                        }
                        mark_read(&engine);
                        if opt_arc_ptr_eq(&latest_tree, &current_tree)
                            && let Some(shadow) = unchanged_shadow.as_deref()
                        {
                            me.prune_orphaned_folder_looks(
                                &engine,
                                apply_core.as_ref(),
                                &dir,
                                shadow,
                                &token,
                                consent,
                            )
                            .await;
                        }
                        guard.finish();
                    }
                    ReadWork::Apply {
                        fetched,
                        applied_shadow,
                        next_tree,
                        tree_changed,
                        to_send,
                        url_updates,
                        added_url_ids,
                        verified_rejected,
                        settled_writes,
                    } => {
                        let adopted_tree = if tree_changed {
                            match me.install_bookmarks_tree(
                                &engine,
                                current_tree.as_ref(),
                                &next_tree,
                            ) {
                                ReplaceBookmarksOutcome::Applied => Arc::clone(&next_tree),
                                ReplaceBookmarksOutcome::Stale => {
                                    if let Some(entry) =
                                        me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                                    {
                                        entry.need_read = true;
                                        if is_recovery {
                                            entry.recovery_read = true;
                                            entry.recovery_tree = recovery_tree;
                                        }
                                    }
                                    guard.finish();
                                    return;
                                }
                                ReplaceBookmarksOutcome::MissingProfile => {
                                    me.bridge.lock().bookmark_sync.engines.remove(&engine);
                                    guard.release_without_reschedule();
                                    return;
                                }
                                ReplaceBookmarksOutcome::Shutdown => {
                                    guard.release_without_reschedule();
                                    return;
                                }
                            }
                        } else {
                            let latest_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                            if !me.bookmark_token_valid(&token) {
                                me.abort_stale_bookmark_work(&engine, None, guard);
                                return;
                            }
                            if !opt_arc_ptr_eq(&latest_tree, &current_tree) {
                                if let Some(entry) =
                                    me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                                {
                                    entry.need_read = true;
                                    if is_recovery {
                                        entry.recovery_read = true;
                                        entry.recovery_tree = recovery_tree;
                                    }
                                }
                                guard.finish();
                                return;
                            }
                            current_tree
                                .clone()
                                .unwrap_or_else(|| Arc::clone(&next_tree))
                        };
                        if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                        {
                            entry.shadow = Some(Arc::clone(&fetched));
                            entry.shown_tree = None;
                            entry.pending_attempt = None;
                            entry.unverified_urls.clear();
                            entry.skip_canonical_read = false;
                            for (id, pending) in &checked_verify_updates {
                                if entry.verify_url_updates.get(id) == Some(pending) {
                                    entry.verify_url_updates.remove(id);
                                }
                            }
                            for settled in settled_writes {
                                match settled {
                                    SettledBookmarkWrite::RejectedUrl(id) => {
                                        entry.rejected_urls.remove(&id);
                                    }
                                    SettledBookmarkWrite::UnconfirmedKey(id) => {
                                        entry.unconfirmed_keys.remove(&id);
                                    }
                                }
                            }
                            entry.rejected_urls.extend(verified_rejected);
                            if to_send.is_empty() {
                                entry.synced_tree = Some(Arc::clone(&adopted_tree));
                                entry.paused_tree = None;
                                entry.clear_failures();
                                entry.recovery_read = false;
                                entry.recovery_tree = None;
                            }
                        }
                        mark_read(&engine);
                        if to_send.is_empty() {
                            me.prune_orphaned_folder_looks(
                                &engine,
                                apply_core.as_ref(),
                                &dir,
                                &fetched,
                                &token,
                                consent,
                            )
                            .await;
                            guard.finish();
                            return;
                        }
                        let key_updates = written_key_ids(&to_send);
                        let reply = Services::new(apply_core.as_ref(), &dir)
                            .bookmarks()
                            .apply(Value::Array(to_send))
                            .await;
                        if !me.bookmark_token_valid(&token) {
                            me.abort_stale_bookmark_work(&engine, Some(applied_shadow), guard);
                            return;
                        }
                        me.handle_apply_reply(
                            &engine,
                            reply,
                            ApplyContext {
                                applied_shadow,
                                attempted_tree: adopted_tree,
                                url_updates,
                                added_url_ids,
                                key_updates,
                            },
                            guard,
                        );
                    }
                }
            });
            return;
        }
        let current_tree = state_snapshot.bookmarks.get(&engine).cloned();
        let Some(desired_tree) = current_tree else {
            guard.finish();
            return;
        };
        let (shadow, rejected_urls, verify_url_updates, unverified_urls, skip_canonical_read) = {
            let mut bridge = self.bridge.lock();
            let Some(entry) = bridge.bookmark_sync.engines.get_mut(&engine) else {
                drop(bridge);
                guard.release_without_reschedule();
                return;
            };
            if entry.pending_attempt.is_some() {
                entry.need_read = true;
                entry.recovery_read = true;
                entry.recovery_tree = Some(Arc::clone(&desired_tree));
                drop(bridge);
                guard.finish();
                return;
            }
            if !Self::tree_needs_push(entry, &desired_tree) {
                drop(bridge);
                self.read_again_for_looks(&engine);
                guard.finish();
                return;
            }
            let Some(shadow) = entry.shadow.clone() else {
                drop(bridge);
                guard.finish();
                return;
            };
            prune_rejected_urls(&mut entry.rejected_urls, &desired_tree);
            (
                shadow,
                entry.rejected_urls.clone(),
                entry.verify_url_updates.clone(),
                entry.unverified_urls.clone(),
                std::mem::take(&mut entry.skip_canonical_read),
            )
        };
        self.spawn(async move {
            let guard = guard;
            let Some(me) = me.upgrade() else { return };
            let work_engine = engine.clone();
            let work_tree = Arc::clone(&desired_tree);
            let check_shadow = Arc::clone(&shadow);
            let now = ardia_state::store::now_ms();
            #[cfg(test)]
            let test_me = me.weak();
            let Some(mut work) = run_off_main(&me, move || {
                #[cfg(test)]
                if let Some(coord) = test_me.upgrade() {
                    let mut bridge = coord.bridge.lock();
                    bridge
                        .bookmark_sync
                        .prep_threads
                        .push(std::thread::current().id());
                    bridge.bookmark_sync.prep_count += 1;
                }
                prepare_push_work(
                    &shadow,
                    &work_tree,
                    &work_engine,
                    &rejected_urls,
                    &verify_url_updates,
                    &unverified_urls,
                    now,
                )
            })
            .await
            else {
                if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine) {
                    let failures = entry.record_failure(Some(&desired_tree));
                    if failures <= MAX_APPLY_RETRIES {
                        entry.need_push = true;
                    } else {
                        entry.paused_tree = Some(desired_tree);
                    }
                }
                guard.finish();
                return;
            };
            if !me.bookmark_token_valid(&token) {
                me.abort_stale_bookmark_work(&engine, None, guard);
                return;
            }
            #[cfg(test)]
            {
                let hook = me.bridge.lock().bookmark_sync.before_push_install.take();
                if let Some(hook) = hook {
                    hook();
                }
            }
            ardia_telemetry::counts::raise("bookmark_sync_diff_ms_max", work.diff_ms);
            let needs_canonical_baseline = !skip_canonical_read && {
                let bridge = me.bridge.lock();
                bridge.bookmark_sync.engines.get(&engine).is_some_and(|e| {
                    work.url_updates.keys().any(|id| {
                        e.verify_url_updates.contains_key(id) || e.unverified_urls.contains_key(id)
                    })
                })
            };
            if needs_canonical_baseline {
                if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine) {
                    entry.need_read = true;
                    entry.recovery_read = true;
                    entry.recovery_tree = Some(desired_tree);
                }
                guard.finish();
                return;
            }
            if skip_canonical_read && !work.url_updates.is_empty() {
                let bridge = me.bridge.lock();
                if let Some(e) = bridge.bookmark_sync.engines.get(&engine) {
                    for (id, pending) in &mut work.url_updates {
                        let prev = e.verify_url_updates.get(id);
                        if prev.is_some() || e.unverified_urls.contains_key(id) {
                            if let Some(prev) = prev {
                                for old in &prev.unverified_old_urls {
                                    if !pending.unverified_old_urls.contains(old) {
                                        pending.unverified_old_urls.push(old.clone());
                                    }
                                }
                            }
                            if !pending.old_url.is_empty()
                                && !pending.unverified_old_urls.contains(&pending.old_url)
                            {
                                pending.unverified_old_urls.push(pending.old_url.clone());
                            }
                        }
                    }
                }
            }
            let mut target_tree = if let Some(normalized) = work.normalized {
                match me.install_bookmarks_tree(&engine, Some(&desired_tree), &normalized) {
                    ReplaceBookmarksOutcome::Applied => normalized,
                    ReplaceBookmarksOutcome::Stale => {
                        if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                        {
                            entry.need_push = true;
                        }
                        guard.finish();
                        return;
                    }
                    ReplaceBookmarksOutcome::MissingProfile => {
                        me.bridge.lock().bookmark_sync.engines.remove(&engine);
                        guard.release_without_reschedule();
                        return;
                    }
                    ReplaceBookmarksOutcome::Shutdown => {
                        guard.release_without_reschedule();
                        return;
                    }
                }
            } else {
                let latest_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                if !opt_arc_ptr_eq(&latest_tree, &Some(Arc::clone(&desired_tree))) {
                    if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine) {
                        entry.need_push = true;
                    }
                    guard.finish();
                    return;
                }
                Arc::clone(&desired_tree)
            };
            if work.ops.is_empty() {
                let cleaned = {
                    let confirmed = confirmed_pending(&check_shadow, &target_tree);
                    target_tree
                        .pending_engine()
                        .iter()
                        .any(&confirmed)
                        .then(|| Arc::new(target_tree.without_pending_engine(&confirmed)))
                };
                if let Some(cleaned) = cleaned {
                    match me.install_bookmarks_tree(&engine, Some(&target_tree), &cleaned) {
                        ReplaceBookmarksOutcome::Applied => {
                            target_tree = cleaned;
                        }
                        ReplaceBookmarksOutcome::Stale => {
                            if let Some(entry) =
                                me.bridge.lock().bookmark_sync.engines.get_mut(&engine)
                            {
                                entry.need_push = true;
                            }
                            guard.finish();
                            return;
                        }
                        ReplaceBookmarksOutcome::MissingProfile => {
                            me.bridge.lock().bookmark_sync.engines.remove(&engine);
                            guard.release_without_reschedule();
                            return;
                        }
                        ReplaceBookmarksOutcome::Shutdown => {
                            guard.release_without_reschedule();
                            return;
                        }
                    }
                }
                let latest_tree = me.store.snapshot().bookmarks.get(&engine).cloned();
                if let Some(entry) = me.bridge.lock().bookmark_sync.engines.get_mut(&engine) {
                    entry.synced_tree = Some(Arc::clone(&target_tree));
                    entry.paused_tree = None;
                    entry.clear_failures();
                    if !opt_arc_ptr_eq(&latest_tree, &Some(target_tree)) {
                        entry.need_push = true;
                    }
                }
                me.read_again_for_looks(&engine);
                guard.finish();
                return;
            }
            let key_updates = written_key_ids(&work.ops);
            let reply = Services::new(core.as_ref(), &dir)
                .bookmarks()
                .apply(Value::Array(work.ops))
                .await;
            if !me.bookmark_token_valid(&token) {
                me.abort_stale_bookmark_work(&engine, Some(work.applied_shadow), guard);
                return;
            }
            me.handle_apply_reply(
                &engine,
                reply,
                ApplyContext {
                    applied_shadow: work.applied_shadow,
                    attempted_tree: target_tree,
                    url_updates: work.url_updates,
                    added_url_ids: work.added_url_ids,
                    key_updates,
                },
                guard,
            );
        });
    }

    async fn prune_orphaned_folder_looks(
        &self,
        engine: &str,
        apply_core: &dyn ardia_engine::BrowserEngine,
        dir: &str,
        chrome: &Flat,
        token: &BookmarkWorkToken,
        consent: crate::counted::Token,
    ) {
        let candidates = self.looks_missing_from(engine, chrome);
        if candidates.is_empty() {
            return;
        }
        let mut gone = Vec::new();
        for (at, folder) in candidates.into_iter().enumerate() {
            if at > 0 && at % LOOK_PROBES_PER_TURN == 0 {
                next_turn().await;
            }
            let reply = Services::new(apply_core, dir)
                .bookmarks()
                .apply(json!([{ "op": "update", "id": folder.as_str() }]))
                .await;
            if reply.ok().is_some_and(|r| missing_in_chrome(&r)) {
                gone.push(folder);
            }
        }
        let reread = self
            .bridge
            .lock()
            .bookmark_sync
            .engines
            .get(engine)
            .is_none_or(|e| e.need_read);
        if !reread && self.bookmark_token_valid(token) {
            self.forget_folder_looks(engine, gone, consent);
        }
    }

    fn looks_missing_from(&self, engine: &str, chrome: &Flat) -> Vec<BookmarkId> {
        self.store
            .snapshot()
            .orphaned_folder_looks(engine)
            .into_iter()
            .filter(|folder| !chrome.nodes.contains_key(folder.as_str()))
            .collect()
    }

    fn forget_folder_looks(
        &self,
        engine: &str,
        folders: Vec<BookmarkId>,
        consent: crate::counted::Token,
    ) {
        if folders.is_empty() {
            return;
        }
        let gone = folders.len() as u64;
        self.dispatch_quietly(Action::ForgetFolderLooks {
            engine: engine.to_owned(),
            folders,
        });
        ardia_telemetry::counts::add_for(consent.as_ref(), "folder_looks_pruned", gone);
    }

    fn read_again_for_looks(&self, engine: &str) {
        if self
            .store
            .snapshot()
            .orphaned_folder_looks(engine)
            .is_empty()
        {
            return;
        }
        if let Some(entry) = self.bridge.lock().bookmark_sync.engines.get_mut(engine) {
            entry.need_read = true;
        }
    }

    fn finish_bookmark_work(&self, engine: &str) {
        let again = {
            let mut bridge = self.bridge.lock();
            let Some(state) = bridge.bookmark_sync.engines.get_mut(engine) else {
                return;
            };
            state.busy = false;
            !self.is_shutting_down() && (state.need_read || state.need_push)
        };
        if again {
            let me = self.weak();
            let engine = engine.to_owned();
            self.post(move |_| {
                if let Some(me) = me.upgrade() {
                    me.work_engine_bookmarks(&engine);
                }
            });
        }
    }
}

fn missing_in_chrome(reply: &Value) -> bool {
    let none_invalid = reply
        .get("invalid")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    none_invalid
        && reply.get("applied").and_then(Value::as_u64) == Some(0)
        && reply.get("skipped").and_then(Value::as_u64) == Some(1)
}

fn next_turn() -> impl std::future::Future<Output = ()> {
    let mut yielded = false;
    futures::future::poll_fn(move |cx| {
        if yielded {
            return std::task::Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> ardia_state::IdGen {
        ardia_state::IdGen::with_launch("bm")
    }

    fn tree() -> BookmarkTree {
        let ids = ids();
        let mut tree = BookmarkTree::new("", 1);
        let bar = tree.bar();
        let folder = tree.add_folder(&ids, &bar, None, "Work", 2).unwrap();
        tree.add_url(&ids, &folder, None, "Docs", "https://docs.example/", 3)
            .unwrap();
        tree.add_url(&ids, &bar, None, "A", "https://a.example/", 4)
            .unwrap();
        let other = tree.other();
        tree.add_url(&ids, &other, None, "O", "https://o.example/", 5)
            .unwrap();
        tree
    }

    fn engine_json(flat: &Flat, id: &str) -> Value {
        let node = &flat.nodes[id];
        let mut value = json!({ "id": id, "k": if node.folder { "f" } else { "u" }, "t": node.title, "a": node.added_at });
        if let Some(url) = &node.url {
            value["u"] = url.clone().into();
        }
        if let Some(key) = &node.key {
            value["key"] = key.clone().into();
        }
        if node.folder {
            value["c"] = Value::Array(
                flat.children[id]
                    .iter()
                    .map(|c| engine_json(flat, c))
                    .collect(),
            );
        }
        value
    }

    fn synthetic_large_engine_tree(total_urls: usize) -> Value {
        let mut idx = 0usize;
        let make_url = |n: usize| {
            let url_idx = if n.is_multiple_of(17) { n / 17 } else { n };
            json!({
                "id": bookmark_uuid_for(&format!("chrome-u-{n}")),
                "k": "u",
                "t": format!("Bookmark Item {n}"),
                "u": format!("https://example-{url_idx}.test/item/{url_idx}?n={}", n % 25),
                "a": 1_795_000_000_000i64 + n as i64,
            })
        };
        let mut bar_children = Vec::new();
        for f in 0..40 {
            let mut subfolders = Vec::new();
            for sf in 0..4 {
                let mut items = Vec::new();
                for _ in 0..50 {
                    if idx >= total_urls {
                        break;
                    }
                    items.push(make_url(idx));
                    idx += 1;
                }
                subfolders.push(json!({
                    "id": bookmark_uuid_for(&format!("chrome-sf-{f}-{sf}")),
                    "k": "f",
                    "t": format!("Sub-{f}-{sf}"),
                    "a": 1_795_000_000_000i64,
                    "c": items,
                }));
            }
            bar_children.push(json!({
                "id": bookmark_uuid_for(&format!("chrome-bf-{f}")),
                "k": "f",
                "t": format!("BarFolder-{f}"),
                "a": 1_795_000_000_000i64,
                "c": subfolders,
            }));
        }
        bar_children.push(json!({
            "id": bookmark_uuid_for("chrome-empty-folder"),
            "k": "f",
            "t": "EmptyFolder",
            "a": 1_795_000_000_000i64,
            "c": [],
        }));
        let mut other_children = Vec::new();
        let mut of = 0usize;
        while idx < total_urls {
            let mut items = Vec::new();
            for _ in 0..80 {
                if idx >= total_urls {
                    break;
                }
                items.push(make_url(idx));
                idx += 1;
            }
            other_children.push(json!({
                "id": bookmark_uuid_for(&format!("chrome-of-{of}")),
                "k": "f",
                "t": format!("OtherFolder-{of}"),
                "a": 1_795_000_000_000i64,
                "c": items,
            }));
            of += 1;
        }
        json!({
            "bar": {
                "id": "0bc5d13f-2cba-5d74-951f-3f233fe6c908",
                "k": "f",
                "t": "Bookmarks Bar",
                "a": 1_795_000_000_000i64,
                "c": bar_children,
            },
            "other": {
                "id": "82b081ec-3dd3-529c-8475-ab6c344590dd",
                "k": "f",
                "t": "Other Bookmarks",
                "a": 1_795_000_000_000i64,
                "c": other_children,
            },
            "synced": {
                "id": "4cf2e351-0e85-532b-bb37-df045d8f8d0f",
                "k": "f",
                "t": "Mobile Bookmarks",
                "a": 1_795_000_000_000i64,
                "c": [],
            },
        })
    }

    fn mock_chrome_accepts_url(url: &str) -> bool {
        url.starts_with("https://")
            && url.len() > "https://".len()
            && !url.contains('[')
            && !url.contains(' ')
            && !url.contains("chrome-rejected.invalid")
    }

    fn strict_chrome_apply(tree: &mut Flat, ops: &[Value], engine: &str) -> Value {
        let mut applied = 0usize;
        let mut invalid = Vec::new();
        for op in ops {
            let Some(id) = op.get("id").and_then(Value::as_str) else {
                break;
            };
            let kind = op.get("op").and_then(Value::as_str).unwrap_or_default();
            if !is_bookmark_uuid(id) {
                break;
            }
            if kind == "update"
                && op
                    .get("key")
                    .is_some_and(|key| !key.is_null() && !key.is_string())
            {
                invalid.push(Value::String(id.to_owned()));
                continue;
            }
            if kind == "add" {
                let folder = op.get("k").and_then(Value::as_str) != Some("u");
                if !folder {
                    let url = op.get("u").and_then(Value::as_str).unwrap_or_default();
                    if !mock_chrome_accepts_url(url) {
                        invalid.push(Value::String(id.to_owned()));
                        continue;
                    }
                }
            }
            if kind == "update"
                && op
                    .get("u")
                    .and_then(Value::as_str)
                    .is_some_and(|u| !mock_chrome_accepts_url(u))
            {
                let mut stripped = op.clone();
                if let Some(obj) = stripped.as_object_mut() {
                    obj.remove("u");
                }
                *tree = apply_ops(tree, std::slice::from_ref(&stripped), engine);
                applied += 1;
                continue;
            }
            *tree = apply_ops(tree, std::slice::from_ref(op), engine);
            applied += 1;
        }
        let skipped = ops.len().saturating_sub(applied + invalid.len());
        json!({ "applied": applied, "skipped": skipped, "invalid": invalid })
    }

    fn engine_tree_from_flat(flat: &Flat, engine: &str) -> Value {
        let (bar, other) = roots_for(engine);
        json!({
            "bar": engine_json(flat, &bar),
            "other": engine_json(flat, &other),
        })
    }

    fn manual_spawner(
        app: &AppCoordinator,
    ) -> (
        std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>>,
        std::task::Waker,
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::task::{Wake, Waker};

        struct FlagWake(AtomicBool);
        impl Wake for FlagWake {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::Release);
            }
        }

        let tasks: std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&tasks);
        app.attach_spawner(move |task| sink.borrow_mut().push(task));
        let flag = Arc::new(FlagWake(AtomicBool::new(false)));
        (tasks, Waker::from(flag))
    }

    fn poll_once(
        app: &AppCoordinator,
        tasks: &std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>>,
        waker: &std::task::Waker,
    ) {
        use std::task::{Context, Poll};

        app.pump();
        let mut pending = std::mem::take(&mut *tasks.borrow_mut());
        let mut still = Vec::new();
        let mut cx = Context::from_waker(waker);
        for mut task in pending.drain(..) {
            if matches!(task.as_mut().poll(&mut cx), Poll::Pending) {
                still.push(task);
            }
        }
        tasks.borrow_mut().extend(still);
    }

    fn drain_manual(
        app: &AppCoordinator,
        engine: &str,
        tasks: &std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>>,
        waker: &std::task::Waker,
        ready: &dyn Fn() -> bool,
    ) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            poll_once(app, tasks, waker);
            let busy = app
                .bridge
                .lock()
                .bookmark_sync
                .engines
                .get(engine)
                .is_some_and(|e| e.busy || e.need_read || e.need_push);
            if !busy && ready() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("manual bookmark test did not settle in time");
    }

    type ApplyHook = Arc<
        dyn Fn(usize, &mut Flat, Vec<Value>) -> Result<Value, ardia_engine::EngineError>
            + Send
            + Sync,
    >;

    type ReadFailure = Box<dyn FnMut(usize) -> bool + Send>;

    #[derive(Clone)]
    struct Chrome {
        flat: Arc<Mutex<Flat>>,
        reads: Arc<std::sync::atomic::AtomicUsize>,
        applies: Arc<std::sync::atomic::AtomicUsize>,
        sent: Arc<Mutex<Vec<Value>>>,
        calls: Arc<Mutex<Vec<&'static str>>>,
        failing_reads: Arc<Mutex<ReadFailure>>,
        failing_applies: Arc<std::sync::atomic::AtomicBool>,
        apply_hook: Arc<Mutex<Option<ApplyHook>>>,
    }

    impl Chrome {
        fn install(world: &crate::tab_lifecycle::tests::World, initial: &Value) -> Self {
            use std::sync::atomic::Ordering;
            let chrome = Chrome {
                flat: Arc::new(Mutex::new(flat_from_engine(initial, "").unwrap())),
                reads: Arc::default(),
                applies: Arc::default(),
                sent: Arc::default(),
                calls: Arc::default(),
                failing_reads: Arc::new(Mutex::new(Box::new(|_| false))),
                failing_applies: Arc::default(),
                apply_hook: Arc::default(),
            };
            world
                .engine
                .set_service_handler("ac_bookmarks_watch", |_, _| Ok(json!({ "ok": true })));
            let read = chrome.clone();
            world
                .engine
                .set_service_handler("ac_bookmarks_tree", move |_, _| {
                    let n = read.reads.fetch_add(1, Ordering::SeqCst);
                    read.calls.lock().push("tree");
                    if (read.failing_reads.lock())(n) {
                        return Err(ardia_engine::EngineError::BadReply("read failed".into()));
                    }
                    Ok(engine_tree_from_flat(&read.flat.lock(), ""))
                });
            let write = chrome.clone();
            world
                .engine
                .set_service_handler("ac_bookmarks_apply", move |_, args| {
                    let n = write.applies.fetch_add(1, Ordering::SeqCst);
                    write.calls.lock().push("apply");
                    let ops = args
                        .get("ops")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    write.sent.lock().extend(ops.iter().cloned());
                    if write.failing_applies.load(Ordering::SeqCst) {
                        return Ok(json!({ "applied": 0, "skipped": 1, "invalid": [] }));
                    }
                    let hook = write.apply_hook.lock().clone();
                    let mut flat = write.flat.lock();
                    match hook {
                        Some(hook) => hook(n, &mut flat, ops),
                        None => Ok(strict_chrome_apply(&mut flat, &ops, "")),
                    }
                });
            chrome
        }

        fn lock(&self) -> parking_lot::MutexGuard<'_, Flat> {
            self.flat.lock()
        }

        fn reads(&self) -> usize {
            self.reads.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn applies(&self) -> usize {
            self.applies.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn fail_reads(&self, failing: impl FnMut(usize) -> bool + Send + 'static) {
            *self.failing_reads.lock() = Box::new(failing);
        }

        fn fail_applies(&self, failing: bool) {
            self.failing_applies
                .store(failing, std::sync::atomic::Ordering::SeqCst);
        }

        fn on_apply(
            &self,
            hook: impl Fn(usize, &mut Flat, Vec<Value>) -> Result<Value, ardia_engine::EngineError>
            + Send
            + Sync
            + 'static,
        ) {
            *self.apply_hook.lock() = Some(Arc::new(hook));
        }

        fn edit(&self, ops: &[Value]) {
            let mut flat = self.flat.lock();
            *flat = apply_ops(&flat, ops, "");
        }

        fn url(&self, id: &str) -> Option<String> {
            self.flat.lock().nodes.get(id).and_then(|n| n.url.clone())
        }
    }

    fn chrome_changed(app: &AppCoordinator) {
        app.refresh_engine_bookmarks(Some(&ardia_engine::ServiceEvent {
            topic: "bookmarks.changed".into(),
            profile: Some("/mock/Default".into()),
            off_the_record: false,
            payload: json!({ "profile": "/mock/Default" }),
        }));
    }

    fn add_at(
        app: &AppCoordinator,
        parent: &BookmarkId,
        index: Option<usize>,
        title: &str,
        url: &str,
    ) -> BookmarkId {
        app.dispatch_action(Action::AddBookmarkAt {
            profile: ProfileId::default_profile(),
            parent: Some(parent.clone()),
            index,
            title: title.into(),
            url: url.into(),
        })
        .unwrap()
        .bookmark
        .expect("bookmark id")
    }

    fn rename(app: &AppCoordinator, id: &str, title: &str) {
        app.dispatch_action(Action::RenameBookmark {
            profile: ProfileId::default_profile(),
            id: BookmarkId::new(id),
            title: title.into(),
        })
        .unwrap();
    }

    fn update(app: &AppCoordinator, id: &str, title: Option<&str>, url: Option<&str>) {
        app.dispatch_action(Action::UpdateBookmark {
            profile: ProfileId::default_profile(),
            id: BookmarkId::new(id),
            title: title.map(Into::into),
            url: url.map(Into::into),
        })
        .unwrap();
    }

    fn stored(app: &AppCoordinator) -> Arc<BookmarkTree> {
        app.store().snapshot().bookmarks.get("").unwrap().clone()
    }

    fn seed(app: &AppCoordinator, tree: BookmarkTree) {
        let mut next = (*app.store().snapshot()).clone();
        Arc::make_mut(&mut next.bookmarks).insert("".into(), Arc::new(tree));
        app.store().replace(next);
    }

    fn entry<R>(app: &AppCoordinator, read: impl FnOnce(&EngineState) -> R) -> R {
        read(app.bridge.lock().bookmark_sync.engines.get("").unwrap())
    }

    fn wait_held(
        world: &crate::tab_lifecycle::tests::World,
        tasks: &std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>>,
        waker: &std::task::Waker,
    ) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while world.engine.gate().held().is_empty() {
            assert!(std::time::Instant::now() < deadline);
            poll_once(&world.app, tasks, waker);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn release(world: &crate::tab_lifecycle::tests::World) {
        world.engine.gate().stop_holding();
        world.engine.gate().release_all();
    }

    fn roots_json(bar: Value, other: Value) -> Value {
        json!({
            "bar": { "id": "bar", "k": "f", "t": "Bookmarks Bar", "a": 1, "c": bar },
            "other": { "id": "other", "k": "f", "t": "Other Bookmarks", "a": 1, "c": other },
        })
    }

    fn url_json(id: &str, title: &str, url: &str, added_at: i64) -> Value {
        json!({ "id": id, "k": "u", "t": title, "u": url, "a": added_at })
    }

    fn add_op(id: &str, title: &str, url: &str, parent: &str) -> Value {
        json!({ "op": "add", "id": id, "k": "u", "t": title, "u": url, "a": 3, "parent": parent })
    }

    fn deep_chain(prefix: &str, depth: usize) -> Value {
        let mut node = url_json(
            &bookmark_uuid_for(&format!("{prefix}-leaf")),
            "Leaf",
            &format!("https://{prefix}-leaf.example/"),
            1,
        );
        for d in (0..depth).rev() {
            node = json!({
                "id": bookmark_uuid_for(&format!("{prefix}-folder-{d}")),
                "k": "f",
                "t": format!("{prefix}-{d}"),
                "a": 1,
                "c": [node],
            });
        }
        node
    }

    fn url_node(id: &str, parent: &str, title: &str, url: &str, added_at: i64) -> BookmarkNode {
        BookmarkNode::Url {
            id: BookmarkId::new(id),
            parent_id: BookmarkId::new(parent),
            title: title.into(),
            url: url.into(),
            favicon: None,
            added_at,
            sync_key: None,
        }
    }

    fn folder_node(
        id: &str,
        parent: Option<&str>,
        title: &str,
        children: &[&str],
        added_at: i64,
    ) -> BookmarkNode {
        BookmarkNode::Folder {
            id: BookmarkId::new(id),
            parent_id: parent.map(BookmarkId::new),
            title: title.into(),
            children: children.iter().map(|c| BookmarkId::new(*c)).collect(),
            added_at,
            sync_key: None,
        }
    }

    fn cached(bar: &[&str], other: &[&str], nodes: Vec<BookmarkNode>, now: i64) -> BookmarkTree {
        let (bar_id, other_id) = roots_for("");
        let nodes = [
            folder_node(&bar_id, None, "Bookmarks Bar", bar, 1),
            folder_node(&other_id, None, "Other Bookmarks", other, 1),
        ]
        .into_iter()
        .chain(nodes)
        .collect();
        BookmarkTree::from_nodes("", nodes, now)
    }

    fn bar_id() -> BookmarkId {
        BookmarkId::new(roots_for("").0.as_str())
    }

    fn first_read(world: &crate::tab_lifecycle::tests::World) {
        world.app.bridge.lock().bookmark_sync.engines.clear();
        world.pump();
    }

    fn need_push(app: &AppCoordinator) -> bool {
        app.bookmarks_need_push(&app.store().snapshot())
    }

    fn create_profile(app: &AppCoordinator, name: &str) -> ProfileId {
        app.dispatch_action(Action::CreateProfile {
            name: name.into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .expect("profile")
    }

    fn switch(app: &AppCoordinator, window: &ardia_state::ids::WindowId, profile: &ProfileId) {
        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: profile.clone(),
        })
        .unwrap();
    }

    #[test]
    fn store_trees_round_trip_and_ops_rebuild_them() {
        let flat = flat_from_tree(&tree());
        let (bar, other) = roots_for("");
        let engine =
            json!({ "bar": engine_json(&flat, &bar), "other": engine_json(&flat, &other) });
        let back = flat_from_engine(&engine, "").unwrap();
        assert_eq!(back.children, flat.children);
        assert_eq!(back.nodes.len(), flat.nodes.len());
        let rebuilt = tree_from_flat(&back, "", None, 9);
        assert_eq!(flat_from_tree(&rebuilt).children, flat.children);

        let before = tree();
        let mut after = before.clone();
        let bar = after.bar();
        let ids: Vec<BookmarkId> = after.children(bar.as_str()).to_vec();
        after.move_node(ids[1].as_str(), &bar, Some(0)).unwrap();
        after.rename(ids[0].as_str(), "Work 2").unwrap();
        let other = after.other();
        let added = after
            .add_url(
                &ardia_state::IdGen::with_launch("bm2"),
                &other,
                None,
                "New",
                "https://new.example/",
                7,
            )
            .unwrap();
        let docs = after.children(ids[0].as_str()).to_vec();
        after.remove(docs[0].as_str()).unwrap();
        let from = flat_from_tree(&before);
        let to = flat_from_tree(&after);
        let ops = bookmark_ops(&from, &to, "");
        let kinds: Vec<&str> = ops.iter().map(|o| o["op"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec!["move", "update", "add", "remove"]);
        assert_eq!(ops[2]["id"], json!(added.as_str()));
        assert_eq!(ops[2]["parent"], json!("other"));
        let applied = apply_ops(&from, &ops, "");
        assert_eq!(applied.children, to.children);
        assert_eq!(
            applied.nodes.keys().collect::<HashSet<_>>(),
            to.nodes.keys().collect::<HashSet<_>>()
        );
        assert!(bookmark_ops(&to, &to, "").is_empty());
    }

    #[test]
    fn edits_made_while_a_space_is_unloaded_reach_chrome_when_it_or_a_sharing_sibling_reopens() {
        for reopen_sibling in [false, true] {
            let world = crate::tab_lifecycle::tests::World::new(0);
            let app = &world.app;
            let window = app.store().snapshot().window_order[0].clone();
            let work = create_profile(app, "Work");
            let side = create_profile(app, "Side");
            if reopen_sibling {
                app.dispatch_action(Action::ShareProfileData {
                    profile: side.clone(),
                    with: work.clone(),
                })
                .unwrap();
            }
            let key = app.store().snapshot().engine_profile(&work);
            let chrome = Chrome::install(
                &world,
                &roots_json(
                    json!([url_json("bm-1", "Initial", "https://initial.example/", 2)]),
                    json!([]),
                ),
            );
            switch(app, &window, &work);
            world.pump();
            assert!(app.engine_bookmarks_read(&key));
            switch(app, &window, &ProfileId::default_profile());
            world.pump();
            app.forget_engine_profile(app.engine_profile(&work).expect("work loaded"));
            assert!(app.engine_profile(&work).is_none());
            assert!(app.engine_profile(&side).is_none());

            let editor = if reopen_sibling { &side } else { &work };
            app.dispatch_action(Action::AddBookmark {
                profile: editor.clone(),
                parent: Some(BookmarkId::new(roots_for(&key).0.as_str())),
                title: "Offline Edit".into(),
                url: "https://offline.example/".into(),
            })
            .unwrap();
            world.pump();
            assert!(app.engine_profile(&work).is_none());
            assert!(chrome.sent.lock().is_empty());

            switch(app, &window, editor);
            world.pump();
            assert_eq!(app.engine_profile(&work).is_none(), reopen_sibling);
            let tree = app.store().snapshot().bookmarks.get(&key).cloned().unwrap();
            assert!(
                flat_from_tree(&tree)
                    .nodes
                    .values()
                    .any(|node| node.url.as_deref() == Some("https://offline.example/"))
            );
            assert!(
                chrome
                    .sent
                    .lock()
                    .iter()
                    .any(|op| op["u"] == "https://offline.example/")
            );
        }
    }

    #[test]
    fn large_tree_prepares_off_main_pushes_one_add_and_stays_idle() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &synthetic_large_engine_tree(13_200));
        let (tasks, waker) = manual_spawner(app);
        assert!(app.has_spawner());
        let main_tid = std::thread::current().id();
        {
            let mut bridge = app.bridge.lock();
            bridge.bookmark_sync.engines.clear();
            bridge.bookmark_sync.prep_threads.clear();
            bridge.bookmark_sync.prep_count = 0;
        }
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));
        assert_eq!((chrome.reads(), chrome.applies()), (1, 0));

        let added = add_at(
            app,
            &bar_id(),
            Some(0),
            "Off Main",
            "https://off-main.example/",
        );
        assert!(is_bookmark_uuid(added.as_str()));
        drain_manual(app, "", &tasks, &waker, &|| {
            chrome.lock().nodes.contains_key(added.as_str())
        });
        assert_eq!((chrome.reads(), chrome.applies()), (1, 1));
        let (prep_threads, preps_before_idle) = {
            let bridge = app.bridge.lock();
            (
                bridge.bookmark_sync.prep_threads.clone(),
                bridge.bookmark_sync.prep_count,
            )
        };
        assert!(prep_threads.len() >= 2);
        assert!(prep_threads.iter().all(|tid| *tid != main_tid));

        for _ in 0..20 {
            app.push_engine_bookmarks();
        }
        for _ in 0..10 {
            let state = (*app.store().snapshot()).clone();
            app.store().replace(state);
            drain_manual(app, "", &tasks, &waker, &|| true);
        }
        assert_eq!(
            app.bridge.lock().bookmark_sync.prep_count,
            preps_before_idle
        );
        assert_eq!((chrome.reads(), chrome.applies()), (1, 1));
        assert!(!need_push(app));
    }

    #[test]
    fn legacy_non_uuid_bookmarks_heal_and_quiesce_without_looping() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &synthetic_large_engine_tree(500));
        first_read(&world);

        let current = stored(app);
        let bar = current.bar();
        let mut nodes: Vec<BookmarkNode> = current.nodes().cloned().collect();
        for node in &mut nodes {
            if let BookmarkNode::Folder { id, children, .. } = node
                && *id == bar
            {
                children.push(BookmarkId::new("bm-legacy-non-uuid-1"));
            }
        }
        nodes.push(url_node(
            "bm-legacy-non-uuid-1",
            bar.as_str(),
            "Legacy Saved",
            "https://legacy-saved.example/",
            10,
        ));
        seed(app, BookmarkTree::from_nodes("", nodes, 11));
        world.pump();

        let healed = bookmark_uuid_for("bm-legacy-non-uuid-1");
        assert_eq!(
            chrome.lock().nodes[&healed].key.as_deref(),
            Some("bm-legacy-non-uuid-1")
        );
        assert_eq!((chrome.reads(), chrome.applies()), (2, 1));
        assert!(!need_push(app));
        assert!(matches!(
            stored(app).get(&healed),
            Some(BookmarkNode::Url { sync_key: Some(key), .. }) if key == "bm-legacy-non-uuid-1"
        ));
    }

    #[test]
    fn rejected_urls_stay_local_until_fixed_and_failing_applies_stop_after_the_retry_budget() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        first_read(&world);

        let bad = add_at(app, &bar_id(), None, "Bad", "https://[bad");
        let good = add_at(app, &bar_id(), None, "Good", "https://good.example/");
        world.pump();
        assert!(chrome.reads() <= 3 && chrome.applies() <= 2);
        assert!(chrome.lock().nodes.contains_key(good.as_str()));
        assert!(!chrome.lock().nodes.contains_key(bad.as_str()));
        assert!(stored(app).get(bad.as_str()).is_some());
        assert!(entry(app, |e| !e
            .shadow
            .as_ref()
            .unwrap()
            .nodes
            .contains_key(bad.as_str())));
        assert!(!need_push(app));

        update(app, bad.as_str(), None, Some("https://fixed.example/"));
        world.pump();
        assert_eq!(
            chrome.url(bad.as_str()).as_deref(),
            Some("https://fixed.example/")
        );
        assert!(entry(app, |e| e.rejected_urls.is_empty()));
        assert!(!need_push(app));

        chrome.fail_applies(true);
        let (reads, applies) = (chrome.reads(), chrome.applies());
        add_at(
            app,
            &bar_id(),
            None,
            "Failing Push",
            "https://failing.example/",
        );
        for _ in 0..20 {
            world.pump();
        }
        assert_eq!(chrome.reads() - reads, usize::from(MAX_APPLY_RETRIES));
        assert_eq!(
            chrome.applies() - applies,
            usize::from(MAX_APPLY_RETRIES) + 1
        );
        assert!(!need_push(app));
    }

    #[test]
    fn deep_trees_parse_without_dangling_children_and_echoes_and_read_errors_quiesce() {
        let over = flat_from_engine(
            &roots_json(
                json!([deep_chain(
                    "over",
                    ardia_state::bookmarks::MAX_BOOKMARK_DEPTH + 4
                )]),
                json!([]),
            ),
            "",
        )
        .unwrap();
        assert!(
            over.children
                .values()
                .flatten()
                .all(|kid| over.nodes.contains_key(kid))
        );

        let deep = roots_json(json!([deep_chain("json-deep", 60)]), json!([]));
        let parsed: Value = serde_json::from_str(&deep.to_string()).unwrap();
        let leaf = bookmark_uuid_for("json-deep-leaf");
        assert!(
            flat_from_engine(&parsed, "")
                .unwrap()
                .nodes
                .contains_key(&leaf)
        );

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &parsed);
        chrome.fail_reads(|_| true);
        first_read(&world);
        assert!(!app.engine_bookmarks_read(""));
        assert!(entry(app, |e| !e.busy && !e.need_read && !e.need_push));
        chrome.fail_reads(|_| false);
        chrome_changed(app);
        world.pump();
        assert!(stored(app).get(&leaf).is_some());

        let (reads, applies) = (chrome.reads(), chrome.applies());
        add_at(
            app,
            &bar_id(),
            None,
            "Echo Test",
            "https://echo-test.example/",
        );
        world.pump();
        assert_eq!((chrome.reads(), chrome.applies()), (reads, applies + 1));
        chrome_changed(app);
        world.pump();
        assert_eq!((chrome.reads(), chrome.applies()), (reads + 1, applies + 1));
        assert!(!need_push(app));
    }

    #[test]
    fn stale_read_retry_keeps_both_chrome_and_local_edits() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let a_id = bookmark_uuid_for("stale-read-a");
        let b_id = bookmark_uuid_for("stale-read-b");
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&a_id, "Old Title", "https://a.example/", 2)]),
                json!([]),
            ),
        );
        let (tasks, waker) = manual_spawner(app);
        app.bridge.lock().bookmark_sync.engines.clear();
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));

        chrome.edit(&[add_op(&b_id, "Chrome Added B", "https://b.example/", "bar")]);
        let app_for_hook = Arc::clone(app);
        let a_for_hook = a_id.clone();
        app.bridge.lock().bookmark_sync.before_read_install = Some(Box::new(move || {
            rename(&app_for_hook, &a_for_hook, "Renamed A");
        }));
        chrome_changed(app);
        drain_manual(app, "", &tasks, &waker, &|| {
            let chrome = chrome.lock();
            chrome
                .nodes
                .get(&a_id)
                .is_some_and(|n| n.title == "Renamed A")
                && chrome.nodes.contains_key(&b_id)
        });
        assert!(chrome.reads() >= 3);
        assert_eq!(stored(app).get(&a_id).unwrap().title(), "Renamed A");
        assert!(stored(app).get(&b_id).is_some());
    }

    #[test]
    fn first_read_heals_cached_legacy_bookmarks_without_resurrecting_deleted_uuids() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let (bar, other) = roots_for("");
        let kept = bookmark_uuid_for("chrome-kept");
        let deleted_folder = bookmark_uuid_for("chrome-deleted-folder");
        let deleted_url = bookmark_uuid_for("chrome-deleted-url");
        seed(
            app,
            cached(
                &[
                    &kept,
                    &deleted_folder,
                    &deleted_url,
                    "bf-legacy-folder",
                    "bm-legacy-top",
                ],
                &[],
                vec![
                    url_node(&kept, &bar, "Kept", "https://kept.example/", 2),
                    folder_node(
                        &deleted_folder,
                        Some(&bar),
                        "Deleted Folder",
                        &["bm-legacy-orphan"],
                        3,
                    ),
                    url_node(
                        "bm-legacy-orphan",
                        &deleted_folder,
                        "Legacy Under Deleted",
                        "https://legacy-orphan.example/",
                        4,
                    ),
                    url_node(
                        &deleted_url,
                        &bar,
                        "Deleted UUID",
                        "https://deleted.example/",
                        5,
                    ),
                    folder_node(
                        "bf-legacy-folder",
                        Some(&bar),
                        "Legacy Folder",
                        &["bm-legacy-child"],
                        6,
                    ),
                    url_node(
                        "bm-legacy-child",
                        "bf-legacy-folder",
                        "Legacy Child",
                        "https://legacy-child.example/",
                        7,
                    ),
                    url_node(
                        "bm-legacy-top",
                        &bar,
                        "Legacy Top",
                        "https://legacy-top.example/",
                        8,
                    ),
                ],
                9,
            ),
        );
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&kept, "Kept", "https://kept.example/", 2)]),
                json!([]),
            ),
        );
        first_read(&world);

        let healed_folder = bookmark_uuid_for("bf-legacy-folder");
        let stored = stored(app);
        assert!(stored.get(&kept).is_some());
        assert!(stored.get(&deleted_folder).is_none());
        assert!(stored.get(&deleted_url).is_none());
        for (legacy, parent) in [
            ("bf-legacy-folder", bar.as_str()),
            ("bm-legacy-top", bar.as_str()),
            ("bm-legacy-child", healed_folder.as_str()),
            ("bm-legacy-orphan", other.as_str()),
        ] {
            let healed = bookmark_uuid_for(legacy);
            let node = stored.get(&healed).unwrap();
            assert_eq!(node_sync_key(node), Some(legacy));
            assert_eq!(
                flat_from_tree(&stored).nodes[&healed].parent.as_deref(),
                Some(parent)
            );
            assert!(chrome.lock().nodes.contains_key(&healed));
        }
        assert!(!chrome.lock().nodes.contains_key(&deleted_folder));
        assert!(!chrome.lock().nodes.contains_key(&deleted_url));
        assert!(!need_push(app));
    }

    #[test]
    fn failed_apply_budget_resets_for_new_edits_and_paused_edits_merge_on_chrome_change() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        let (tasks, waker) = manual_spawner(app);
        app.bridge.lock().bookmark_sync.engines.clear();
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));

        chrome.fail_applies(true);
        world.engine.gate().hold_services(&["ac_bookmarks_apply"]);
        let id_a = add_at(app, &bar_id(), None, "A", "https://a.example/");
        for _ in 0..MAX_APPLY_RETRIES {
            wait_held(&world, &tasks, &waker);
            world.engine.gate().release_all();
        }
        wait_held(&world, &tasks, &waker);
        let id_b = add_at(app, &bar_id(), None, "B", "https://b.example/");
        chrome.fail_applies(false);
        release(&world);
        drain_manual(app, "", &tasks, &waker, &|| {
            chrome.lock().nodes.contains_key(id_b.as_str())
        });
        assert!(chrome.lock().nodes.contains_key(id_a.as_str()));
        assert!(!need_push(app));

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        first_read(&world);
        chrome.fail_applies(true);
        let unsaved = add_at(
            app,
            &bar_id(),
            None,
            "Unsaved Local",
            "https://unsaved-local.example/",
        );
        for _ in 0..10 {
            world.pump();
        }
        assert!(entry(app, |e| e.paused_tree.is_some()));
        assert!(!need_push(app));

        chrome.fail_applies(false);
        let id_c = bookmark_uuid_for("chrome-added-c");
        chrome.edit(&[add_op(
            &id_c,
            "Chrome C",
            "https://chrome-c.example/",
            "bar",
        )]);
        chrome_changed(app);
        world.pump();
        for id in [unsaved.as_str(), id_c.as_str()] {
            assert!(stored(app).get(id).is_some());
            assert!(chrome.lock().nodes.contains_key(id));
        }

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        chrome.fail_applies(true);
        first_read(&world);
        let first = add_at(app, &bar_id(), None, "First", "https://first.example/");
        world.pump();
        assert!(entry(app, |e| e.paused_tree.is_some()
            && e.pending_attempt.is_some()));
        chrome.fail_applies(false);
        let calls_before = chrome.calls.lock().len();
        let second = add_at(app, &bar_id(), None, "Second", "https://second.example/");
        world.pump();
        assert_eq!(chrome.calls.lock().get(calls_before).copied(), Some("tree"));
        assert!(chrome.lock().nodes.contains_key(first.as_str()));
        assert!(chrome.lock().nodes.contains_key(second.as_str()));
        assert!(entry(app, |e| e.pending_attempt.is_none()));
    }

    #[test]
    fn apply_ops_skips_stale_ops_and_partial_updates_keep_concurrent_urls() {
        let id_a = bookmark_uuid_for("batch-a");
        let id_b = bookmark_uuid_for("batch-b");
        let base = flat_from_engine(
            &roots_json(
                json!([
                    url_json(&id_a, "A", "https://a-old.example/", 2),
                    url_json(&id_b, "B", "https://b.example/", 3),
                ]),
                json!([]),
            ),
            "",
        )
        .unwrap();
        let chrome_removed_a = apply_ops(&base, &[json!({ "op": "remove", "id": id_a })], "");
        let both_removed = apply_ops(
            &chrome_removed_a,
            &[
                json!({ "op": "remove", "id": id_a }),
                json!({ "op": "remove", "id": id_b }),
            ],
            "",
        );
        assert!(!both_removed.nodes.contains_key(&id_a));
        assert!(!both_removed.nodes.contains_key(&id_b));

        let mut local_renamed = base.clone();
        local_renamed.nodes.get_mut(&id_a).unwrap().title = "A Renamed".into();
        let rename_ops = bookmark_ops(&base, &local_renamed, "");
        assert_eq!(
            rename_ops,
            vec![json!({ "op": "update", "id": id_a, "t": "A Renamed" })]
        );
        let mut chrome_url_changed = base;
        chrome_url_changed.nodes.get_mut(&id_a).unwrap().url =
            Some("https://a-chrome-new.example/".into());
        let merged = apply_ops(&chrome_url_changed, &rename_ops, "");
        assert_eq!(merged.nodes[&id_a].title, "A Renamed");
        assert_eq!(
            merged.nodes[&id_a].url.as_deref(),
            Some("https://a-chrome-new.example/")
        );
    }

    #[test]
    fn interrupted_and_failed_reads_retry_and_keep_pending_work() {
        let id_a = bookmark_uuid_for("init-a");
        let id_b = bookmark_uuid_for("init-b");
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&id_a, "A", "https://a.example/", 2)]),
                json!([]),
            ),
        );
        let (tasks, waker) = manual_spawner(app);
        app.bridge.lock().bookmark_sync.engines.clear();
        world.engine.gate().hold_services(&["ac_bookmarks_tree"]);
        app.load_engine_bookmarks();
        wait_held(&world, &tasks, &waker);
        assert!(!app.engine_bookmarks_read(""));
        chrome.edit(&[add_op(&id_b, "B", "https://b.example/", "bar")]);
        chrome_changed(app);
        release(&world);
        drain_manual(app, "", &tasks, &waker, &|| {
            app.store()
                .snapshot()
                .bookmarks
                .get("")
                .is_some_and(|t| t.get(&id_b).is_some())
        });
        assert_eq!(chrome.reads(), 2);
        assert!(stored(app).get(&id_a).is_some());

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&id_a, "Guard A", "https://guard-a.example/", 2)]),
                json!([]),
            ),
        );
        let (tasks, waker) = manual_spawner(app);
        app.bridge.lock().bookmark_sync.engines.clear();
        world.engine.gate().hold_services(&["ac_bookmarks_tree"]);
        app.load_engine_bookmarks();
        wait_held(&world, &tasks, &waker);
        assert!(entry(app, |e| e.busy));
        tasks.borrow_mut().clear();
        assert!(entry(app, |e| !e.busy));
        release(&world);
        chrome_changed(app);
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));
        assert!(stored(app).get(&id_a).is_some());

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        first_read(&world);
        chrome.fail_reads(|_| true);
        let kept = add_at(
            app,
            &bar_id(),
            None,
            "Kept Across Failed Read",
            "https://kept-push.example/",
        );
        {
            let mut bridge = app.bridge.lock();
            let entry = bridge.bookmark_sync.engines.get_mut("").unwrap();
            entry.need_read = true;
            entry.need_push = true;
        }
        app.work_engine_bookmarks("");
        world.pump();
        assert!(chrome.lock().nodes.contains_key(kept.as_str()));

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        chrome.fail_reads(|n| n == 1);
        chrome.on_apply(|n, flat, ops| {
            if n == 0 {
                return Ok(json!({ "applied": 0, "skipped": 1, "invalid": [] }));
            }
            Ok(strict_chrome_apply(flat, &ops, ""))
        });
        first_read(&world);
        let recovered = add_at(
            app,
            &bar_id(),
            None,
            "Recovered",
            "https://recovered-read.example/",
        );
        world.pump();
        assert!(chrome.lock().nodes.contains_key(recovered.as_str()));
        assert_eq!(chrome.reads(), 3);
        app.bridge.lock().bookmark_sync.fail_next_offload = true;
        let second = add_at(
            app,
            &bar_id(),
            None,
            "Dropped Prep",
            "https://recovered-prep.example/",
        );
        world.pump();
        assert!(chrome.lock().nodes.contains_key(second.as_str()));
    }

    #[test]
    fn partial_apply_reconciles_newer_local_revert_without_overwriting() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let id_x = bookmark_uuid_for("partial-x");
        let id_y = bookmark_uuid_for("partial-y");
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([
                    url_json(&id_x, "Old", "https://x.example/", 2),
                    url_json(&id_y, "Old", "https://y.example/", 3),
                ]),
                json!([]),
            ),
        );
        chrome.on_apply(|n, flat, ops| {
            if n == 0 && ops.len() >= 2 {
                *flat = apply_ops(flat, &ops[..1], "");
                return Ok(json!({ "applied": 1, "skipped": ops.len() - 1, "invalid": [] }));
            }
            Ok(strict_chrome_apply(flat, &ops, ""))
        });
        let (tasks, waker) = manual_spawner(app);
        app.bridge.lock().bookmark_sync.engines.clear();
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));

        world.engine.gate().hold_services(&["ac_bookmarks_apply"]);
        rename(app, &id_x, "New");
        rename(app, &id_y, "New");
        wait_held(&world, &tasks, &waker);
        rename(app, &id_x, "Old");
        release(&world);
        drain_manual(app, "", &tasks, &waker, &|| {
            let chrome = chrome.lock();
            chrome.nodes[&id_x].title == "Old" && chrome.nodes[&id_y].title == "New"
        });
        assert_eq!(stored(app).get(&id_x).unwrap().title(), "Old");
        assert_eq!(stored(app).get(&id_y).unwrap().title(), "New");
    }

    #[test]
    fn deleting_a_profile_mid_sync_drops_its_cache_but_a_sharing_profile_keeps_syncing() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let window = app.store().snapshot().window_order[0].clone();
        let shared_bm = bookmark_uuid_for("shared-surviving-bm");
        Chrome::install(
            &world,
            &roots_json(
                json!([url_json(
                    &shared_bm,
                    "Shared BM",
                    "https://shared.example/",
                    2
                )]),
                json!([]),
            ),
        );
        let (tasks, waker) = manual_spawner(app);
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));

        let work_read = create_profile(app, "DeleteMidRead");
        let key_read = app.store().snapshot().engine_profile(&work_read);
        world.engine.gate().hold_services(&["ac_bookmarks_tree"]);
        switch(app, &window, &work_read);
        wait_held(&world, &tasks, &waker);
        app.dispatch_action(Action::DeleteProfile { profile: work_read })
            .unwrap();
        release(&world);
        drain_manual(app, &key_read, &tasks, &waker, &|| true);
        assert!(app.store().snapshot().bookmarks.get(&key_read).is_none());
        assert!(
            !app.bridge
                .lock()
                .bookmark_sync
                .engines
                .contains_key(&key_read)
        );

        let work_push = create_profile(app, "DeleteMidPush");
        let key_push = app.store().snapshot().engine_profile(&work_push);
        switch(app, &window, &work_push);
        drain_manual(app, &key_push, &tasks, &waker, &|| {
            app.engine_bookmarks_read(&key_push)
        });
        world.engine.gate().hold_services(&["ac_bookmarks_apply"]);
        app.dispatch_action(Action::AddBookmarkAt {
            profile: work_push.clone(),
            parent: Some(BookmarkId::new(roots_for(&key_push).0.as_str())),
            index: None,
            title: "Mid Push".into(),
            url: "https://mid-push.example/".into(),
        })
        .unwrap();
        wait_held(&world, &tasks, &waker);
        app.dispatch_action(Action::DeleteProfile { profile: work_push })
            .unwrap();
        release(&world);
        drain_manual(app, &key_push, &tasks, &waker, &|| true);
        assert!(app.store().snapshot().bookmarks.get(&key_push).is_none());
        assert!(
            !app.bridge
                .lock()
                .bookmark_sync
                .engines
                .contains_key(&key_push)
        );

        let prof_a = create_profile(app, "SharedA");
        let prof_b = create_profile(app, "SharedB");
        app.dispatch_action(Action::ShareProfileData {
            profile: prof_b.clone(),
            with: prof_a.clone(),
        })
        .unwrap();
        let key = app.store().snapshot().engine_profile(&prof_a);
        assert_eq!(key, app.store().snapshot().engine_profile(&prof_b));
        world.engine.gate().hold_services(&["ac_bookmarks_tree"]);
        switch(app, &window, &prof_a);
        wait_held(&world, &tasks, &waker);
        switch(app, &window, &prof_b);
        poll_once(app, &tasks, &waker);
        app.dispatch_action(Action::DeleteProfile { profile: prof_a })
            .unwrap();
        release(&world);
        drain_manual(app, &key, &tasks, &waker, &|| {
            app.engine_bookmarks_read(&key)
        });
        let tree = app.store().snapshot().bookmarks.get(&key).unwrap().clone();
        assert!(tree.get(&shared_bm).is_some());
    }

    #[test]
    fn legacy_ids_heal_onto_existing_chrome_nodes_or_fresh_uuids_without_collisions() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let bar = roots_for("").0;
        let colliding = bookmark_uuid_for("bm-collide");
        seed(
            app,
            cached(
                &["bm-collide"],
                &[],
                vec![url_node(
                    "bm-collide",
                    &bar,
                    "Local Legacy",
                    "https://local-legacy.example/",
                    2,
                )],
                3,
            ),
        );
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(
                    &colliding,
                    "Chrome Native",
                    "https://chrome-native.example/",
                    10
                )]),
                json!([]),
            ),
        );
        first_read(&world);
        let salted = bookmark_uuid_for("bm-collide#1");
        assert_eq!(chrome.lock().nodes[&colliding].title, "Chrome Native");
        assert_eq!(
            chrome.url(&colliding).as_deref(),
            Some("https://chrome-native.example/")
        );
        assert_eq!(chrome.lock().nodes[&salted].title, "Local Legacy");
        assert_eq!(
            stored(app).get(&colliding).unwrap().title(),
            "Chrome Native"
        );
        assert!(matches!(
            stored(app).get(&salted),
            Some(BookmarkNode::Url { title, sync_key: Some(k), .. })
                if title == "Local Legacy" && k == "bm-collide"
        ));

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let existing_bm = bookmark_uuid_for("bm-already-in-chrome");
        let existing_folder = bookmark_uuid_for("bf-already-in-chrome");
        seed(
            app,
            cached(
                &["bm-already-in-chrome", "bf-already-in-chrome"],
                &[],
                vec![
                    url_node(
                        "bm-already-in-chrome",
                        &bar,
                        "Already Synced",
                        "https://already-synced.example/",
                        2,
                    ),
                    folder_node(
                        "bf-already-in-chrome",
                        Some(&bar),
                        "Existing Folder",
                        &["bm-new-child"],
                        3,
                    ),
                    url_node(
                        "bm-new-child",
                        "bf-already-in-chrome",
                        "New Child",
                        "https://new-child.example/",
                        4,
                    ),
                ],
                5,
            ),
        );
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([
                    { "id": existing_bm, "k": "u", "t": "Already Synced", "u": "https://already-synced.example/", "a": 2, "key": "bm-already-in-chrome" },
                    { "id": existing_folder, "k": "f", "t": "Existing Folder", "a": 3, "key": "bf-already-in-chrome", "c": [] }
                ]),
                json!([]),
            ),
        );
        first_read(&world);
        let new_child = bookmark_uuid_for("bm-new-child");
        let chrome = chrome.lock();
        assert_eq!(chrome.children[&bar].len(), 2);
        assert!(
            !chrome
                .nodes
                .contains_key(&bookmark_uuid_for("bm-already-in-chrome#1"))
        );
        assert_eq!(chrome.children[&existing_folder], vec![new_child]);
    }

    #[test]
    fn startup_rescues_persisted_unacknowledged_uuid_and_locally_invalid_legacy_url() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = ardia_state::persistence::DataDir::new(dir.path());
        let bar = roots_for("").0;
        let kept = bookmark_uuid_for("startup-kept");
        let deleted = bookmark_uuid_for("startup-deleted");
        let mut tree = cached(
            &[&kept, &deleted, "bm-invalid-https-colon"],
            &[],
            vec![
                url_node(&kept, &bar, "Kept", "https://kept.example/", 2),
                url_node(&deleted, &bar, "Deleted", "https://deleted.example/", 3),
                url_node(
                    "bm-invalid-https-colon",
                    &bar,
                    "Bad Legacy URL",
                    "https:",
                    4,
                ),
            ],
            5,
        );
        let unacked = tree
            .add_url(
                &ids(),
                &bar_id(),
                None,
                "Unacked Local UUID",
                "https://unacked.example/",
                6,
            )
            .unwrap();
        assert!(tree.is_pending_engine(unacked.as_str()));
        ardia_state::persistence::documents::save_bookmarks(&data_dir, [(&String::new(), &tree)])
            .unwrap();
        let loaded = ardia_state::persistence::documents::load_bookmarks(&data_dir, 10)
            .get("")
            .unwrap()
            .clone();
        assert!(loaded.is_pending_engine(unacked.as_str()));
        assert!(!loaded.is_pending_engine(&deleted));

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        seed(app, loaded);
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&kept, "Kept", "https://kept.example/", 2)]),
                json!([]),
            ),
        );
        first_read(&world);
        let bad = bookmark_uuid_for("bm-invalid-https-colon");
        let stored_tree = stored(app);
        assert!(stored_tree.get(&kept).is_some());
        assert!(stored_tree.get(&deleted).is_none());
        assert!(stored_tree.get(unacked.as_str()).is_some());
        assert!(!stored_tree.is_pending_engine(unacked.as_str()));
        assert!(matches!(
            stored_tree.get(&bad),
            Some(BookmarkNode::Url { url, sync_key: Some(k), .. })
                if url == "https:" && k == "bm-invalid-https-colon"
        ));
        assert!(stored_tree.is_pending_engine(&bad));
        assert!(chrome.lock().nodes.contains_key(unacked.as_str()));
        assert!(!chrome.lock().nodes.contains_key(&deleted));
        assert!(!chrome.lock().nodes.contains_key(&bad));
        assert!(!need_push(app));

        update(app, &bad, None, Some("https://fixed-legacy.example/"));
        world.pump();
        assert_eq!(
            chrome.url(&bad).as_deref(),
            Some("https://fixed-legacy.example/")
        );
        assert!(!stored(app).is_pending_engine(&bad));
    }

    #[test]
    fn rejected_url_edits_keep_sibling_order_and_survive_reads_until_fixed() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let bar = roots_for("").0;
        let id_a = bookmark_uuid_for("order-a");
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&id_a, "A", "https://a.example/", 2)]),
                json!([]),
            ),
        );
        first_read(&world);
        let bad = add_at(
            app,
            &bar_id(),
            Some(0),
            "Bad",
            "https://chrome-rejected.invalid/",
        );
        world.pump();
        assert!(!chrome.lock().nodes.contains_key(bad.as_str()));
        let b = add_at(app, &bar_id(), Some(1), "B", "https://b.example/");
        world.pump();
        assert_eq!(
            chrome.lock().children[&bar],
            vec![b.as_str().to_owned(), id_a.clone()]
        );
        let local: Vec<String> = stored(app)
            .children(&bar)
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect();
        assert_eq!(
            local,
            vec![bad.as_str().to_owned(), b.as_str().to_owned(), id_a.clone()]
        );
        assert!(!need_push(app));

        update(
            app,
            &id_a,
            Some("Renamed With Bad URL"),
            Some("https://[bad"),
        );
        world.pump();
        assert_eq!(chrome.lock().nodes[&id_a].title, "Renamed With Bad URL");
        assert_eq!(chrome.url(&id_a).as_deref(), Some("https://a.example/"));
        assert!(entry(app, |e| {
            e.shadow.as_ref().unwrap().nodes[&id_a].url.as_deref() == Some("https://a.example/")
                && e.rejected_urls.get(&id_a).map(|r| r.desired.as_str()) == Some("https://[bad")
        }));
        chrome_changed(app);
        world.pump();
        assert!(matches!(
            stored(app).get(&id_a),
            Some(BookmarkNode::Url { title, url, .. })
                if title == "Renamed With Bad URL" && url == "https://[bad"
        ));
        assert!(!need_push(app));

        update(app, &id_a, None, Some("https://valid-fixed.example/"));
        world.pump();
        assert_eq!(
            chrome.url(&id_a).as_deref(),
            Some("https://valid-fixed.example/")
        );
        assert!(entry(app, |e| !e.rejected_urls.contains_key(&id_a)));
    }

    fn bar_flat(kids: Value) -> Flat {
        flat_from_engine(&roots_json(kids, json!([])), "").unwrap()
    }

    fn cold_read(answer: Value, current: &Arc<BookmarkTree>) -> ReadInputs {
        ReadInputs {
            engine: String::new(),
            answer,
            shadow: None,
            pending_attempt: None,
            shown_tree: Some(Arc::clone(current)),
            synced_tree: None,
            current_tree: Some(Arc::clone(current)),
            rejected_urls: HashMap::new(),
            verify_url_updates: HashMap::new(),
            unconfirmed_keys: HashMap::new(),
            now: 20,
        }
    }

    fn warm_read(
        answer: Value,
        shadow: &Arc<Flat>,
        pending_attempt: Option<Arc<Flat>>,
        current: &Arc<BookmarkTree>,
    ) -> ReadInputs {
        let synced = Arc::new(tree_from_flat(shadow, "", None, 0));
        ReadInputs {
            shadow: Some(Arc::clone(shadow)),
            pending_attempt,
            shown_tree: Some(Arc::clone(&synced)),
            synced_tree: Some(synced),
            ..cold_read(answer, current)
        }
    }

    fn applied(inputs: ReadInputs) -> (Arc<BookmarkTree>, Vec<Value>) {
        match prepare_read_work(inputs) {
            Some(ReadWork::Apply {
                next_tree, to_send, ..
            }) => (next_tree, to_send),
            _ => panic!("expected ReadWork::Apply"),
        }
    }

    fn reloaded(tree: &BookmarkTree) -> Arc<BookmarkTree> {
        let scratch = tempfile::tempdir().unwrap();
        let data = ardia_state::persistence::DataDir::new(scratch.path());
        ardia_state::persistence::documents::save_bookmarks(&data, [(&String::new(), tree)])
            .unwrap();
        Arc::new(ardia_state::persistence::documents::load_bookmarks(&data, 30)[""].clone())
    }

    #[test]
    fn key_changes_go_to_chrome_as_in_place_updates() {
        let reused = bookmark_uuid_for("legacy-key");
        let salted = bookmark_uuid_for("legacy-key#1");
        let folder = bookmark_uuid_for("folder-key");
        let kept = bookmark_uuid_for("kept-child");
        let dropped = bookmark_uuid_for("dropped-child");
        let from = bar_flat(json!([
            { "id": reused, "k": "u", "t": "Old Legacy", "u": "https://old.example/", "a": 2, "key": "legacy-key" },
            { "id": folder, "k": "f", "t": "Folder", "a": 3, "key": "folder-old", "c": [
                url_json(&kept, "Kept", "https://kept.example/", 4),
                url_json(&dropped, "Dropped", "https://dropped.example/", 5),
            ] }
        ]));
        let to = bar_flat(json!([
            url_json(&reused, "Native UUID Now", "https://native.example/", 6),
            { "id": salted, "k": "u", "t": "New Legacy", "u": "https://new-legacy.example/", "a": 7, "key": "legacy-key" },
            { "id": folder, "k": "f", "t": "Folder", "a": 3, "key": "folder-new", "c": [
                url_json(&kept, "Kept", "https://kept.example/", 4),
            ] }
        ]));
        let ops = bookmark_ops(&from, &to, "");
        assert!(ops.contains(&json!({
            "op": "update", "id": reused, "t": "Native UUID Now",
            "u": "https://native.example/", "key": null
        })));
        assert!(ops.contains(&json!({ "op": "update", "id": folder, "key": "folder-new" })));
        assert!(
            !ops.iter()
                .any(|op| op["op"] == "remove" && (op["id"] == folder || op["id"] == reused))
        );
        assert!(
            ops.iter()
                .any(|op| op["op"] == "remove" && op["id"] == dropped)
        );
        let mut simulated = from;
        let reply = strict_chrome_apply(&mut simulated, &ops, "");
        assert_eq!(
            (reply["skipped"].clone(), reply["invalid"].clone()),
            (json!(0), json!([]))
        );
        assert_eq!(simulated.nodes[&reused].key, None);
        assert_eq!(
            simulated.nodes[&reused].url.as_deref(),
            Some("https://native.example/")
        );
        assert_eq!(simulated.nodes[&salted].key.as_deref(), Some("legacy-key"));
        assert_eq!(simulated.nodes[&folder].key.as_deref(), Some("folder-new"));
        assert_eq!(simulated.children[&folder], vec![kept]);
        assert!(!simulated.nodes.contains_key(&dropped));

        let folder = bookmark_uuid_for("key-round-trip-folder");
        let child = bookmark_uuid_for("key-round-trip-child");
        let original = bar_flat(json!([
            { "id": folder, "k": "f", "t": "Folder", "a": 2, "c": [
                url_json(&child, "Child", "https://child.example/", 3),
            ] }
        ]));
        let mut live = original.clone();
        for key in [Some("first"), Some("second"), None] {
            let stale = tree_from_flat(&live, "", None, 10);
            let mut desired = live.clone();
            for id in [&folder, &child] {
                desired.nodes.get_mut(id).unwrap().key = key.map(str::to_owned);
            }
            let ops = bookmark_ops(&live, &desired, "");
            assert_eq!(
                ops,
                vec![
                    json!({ "op": "update", "id": folder, "key": key }),
                    json!({ "op": "update", "id": child, "key": key }),
                ]
            );
            let current = Arc::new(
                tree_from_flat(&desired, "", None, 11)
                    .with_pending_engine_keys([&folder, &child].into_iter().map(BookmarkId::new)),
            );
            assert_eq!(
                applied(cold_read(engine_tree_from_flat(&live, ""), &current)).1,
                ops
            );
            let reply = strict_chrome_apply(&mut live, &ops, "");
            assert_eq!(reply, json!({ "applied": 2, "skipped": 0, "invalid": [] }));
            assert_eq!(live, desired);
            let fetched = flat_from_engine(&engine_tree_from_flat(&live, ""), "").unwrap();
            for prior in [None, Some(&stale)] {
                let rebuilt = tree_from_flat(&fetched, "", prior, 20);
                assert_eq!(node_sync_key(rebuilt.get(&folder).unwrap()), key);
                assert_eq!(node_sync_key(rebuilt.get(&child).unwrap()), key);
                assert_eq!(rebuilt.children(&folder), &[BookmarkId::new(&child)]);
                assert_eq!(rebuilt.get(&child).unwrap().title(), "Child");
            }
        }
        assert_eq!(live, original);

        let id = bookmark_uuid_for("empty-key");
        let clear = bar_flat(json!([url_json(&id, "", "https://example.com/", 0)]));
        let mut empty = clear.clone();
        empty.nodes.get_mut(&id).unwrap().key = Some(String::new());
        let cached = tree_from_flat_with_pending(
            &empty,
            "",
            None,
            HashSet::from([BookmarkId::new(&id)]),
            10,
        );
        assert!(fetched_matches_tree_node(
            &clear.nodes[&id],
            cached.get(&id).unwrap()
        ));
        assert!(bookmark_ops(&clear, &empty, "").is_empty());
        let mut legacy = clear;
        legacy.nodes.get_mut(&id).unwrap().key = Some("legacy".into());
        assert_eq!(
            bookmark_ops(&legacy, &empty, ""),
            vec![json!({ "op": "update", "id": id, "key": null })]
        );
    }

    #[test]
    fn rebase_keeps_chrome_data_when_kinds_or_keys_changed_on_both_sides() {
        let id = bookmark_uuid_for("rebase-key-conflict");
        let folder = |key| bar_flat(json!([{ "id": id, "k": "f", "key": key, "c": [] }]));
        let (base, desired) = (folder("baseline"), folder("attempted"));
        let url = bar_flat(
            json!([{ "id": id, "k": "u", "u": "https://example.com/", "key": "url-key" }]),
        );
        assert!(rebase_ops_for_target(&base, &desired, &url, "", false).is_empty());
        assert!(rebase_ops_for_target(&base, &desired, &folder("newer-key"), "", true).is_empty());
        assert_eq!(
            rebase_ops_for_target(&base, &desired, &base, "", true),
            vec![json!({ "op": "update", "id": id, "key": "attempted" })]
        );

        let url = |id: &str, key: Option<&str>| json!({ "id": id, "k": "u", "u": "https://example.com/", "key": key });
        let folder = |id: &str, key: Option<&str>, kids: Vec<Value>| json!({ "id": id, "k": "f", "key": key, "c": kids });
        let rebased = |from: &Flat, to: &Flat, target: &Flat| {
            apply_ops(
                target,
                &rebase_ops_for_target(from, to, target, "", false),
                "",
            )
        };

        let (x, z, child) = (
            bookmark_uuid_for("reused-x"),
            bookmark_uuid_for("removed-z"),
            bookmark_uuid_for("nested-child"),
        );
        let to = bar_flat(json!([
            folder(&x, None, vec![url(&child, None)]),
            url(&z, None)
        ]));
        let out = rebased(
            &bar_flat(json!([url(&x, None), folder(&z, None, vec![])])),
            &to,
            &bar_flat(json!([folder(
                &z,
                None,
                vec![folder(&x, None, vec![url(&child, None)])]
            )])),
        );
        assert_eq!(out.children, to.children);
        assert_eq!(
            (&out.nodes[&x], &out.nodes[&child]),
            (&to.nodes[&x], &to.nodes[&child])
        );

        let (f, y, c) = (
            bookmark_uuid_for("nested-convert-f"),
            bookmark_uuid_for("nested-convert-y"),
            bookmark_uuid_for("nested-convert-child"),
        );
        let out = rebased(
            &bar_flat(json!([folder(&f, None, vec![url(&y, None)])])),
            &bar_flat(json!([
                url(&f, None),
                folder(&y, Some("folder-key"), vec![url(&c, None)])
            ])),
            &bar_flat(json!([url(&f, None), url(&y, None)])),
        );
        assert!(out.nodes[&y].folder);
        assert_eq!(out.nodes[&y].key.as_deref(), Some("folder-key"));
        assert_eq!(out.children[&y], vec![c]);

        let (f, y) = (
            bookmark_uuid_for("replaced-f"),
            bookmark_uuid_for("surviving-y"),
        );
        let from = bar_flat(json!([folder(&f, None, vec![url(&y, Some("old"))])]));
        let target = bar_flat(json!([url(&f, None), url(&y, Some("old"))]));
        for key in [Some("new"), None] {
            let to = bar_flat(json!([url(&f, None), url(&y, key)]));
            let ops = rebase_ops_for_target(&from, &to, &target, "", false);
            assert!(ops.iter().any(|op| op["op"] == "add"
                && op["id"] == y
                && op.get("key") == Some(&json!(key))));
            assert_eq!(apply_ops(&target, &ops, "").nodes[&y], to.nodes[&y]);
        }

        let (f, y) = (
            bookmark_uuid_for("key-preserve-f"),
            bookmark_uuid_for("key-preserve-y"),
        );
        let from = bar_flat(json!([folder(&f, None, vec![url(&y, Some("old"))])]));
        let to = bar_flat(json!([url(&f, None), url(&y, Some("old"))]));
        let out = rebased(
            &from,
            &to,
            &bar_flat(json!([url(&f, None), url(&y, Some("chromium"))])),
        );
        assert_eq!(out.nodes[&y].key.as_deref(), Some("chromium"));
        let out = rebased(
            &from,
            &to,
            &bar_flat(json!([url(&f, None), folder(&y, Some("chromium"), vec![])])),
        );
        assert!(out.nodes[&y].folder);
        assert_eq!(out.nodes[&y].key.as_deref(), Some("chromium"));
    }

    #[test]
    fn cold_start_pushes_persisted_key_intent_and_keeps_newer_chrome_content() {
        use crate::sync_engine::adapters::bookmarks::applied_tree;

        let legacy = "bf-key-change-with-child-rename";
        let folder = bookmark_uuid_for(legacy);
        let renamed = bookmark_uuid_for("synced-renamed-child");
        let untouched = bookmark_uuid_for("synced-untouched-child");
        let answer = |sibling: &str| {
            roots_json(
                json!([{ "id": folder, "k": "f", "t": "Folder", "key": legacy, "c": [
                    { "id": renamed, "k": "u", "t": "Old title", "u": "https://renamed.example/" },
                    { "id": untouched, "k": "u", "t": sibling, "u": "https://untouched.example/" }
                ] }]),
                json!([]),
            )
        };
        let original = tree_from_flat(
            &flat_from_engine(&answer("Original sibling"), "").unwrap(),
            "",
            None,
            10,
        );
        let updates = [
            (format!("bm:{folder}"), json!({ "k": "f", "p": "bar", "t": "Folder", "a": 0, "pos": "V" })),
            (format!("bm:{renamed}"), json!({ "k": "u", "p": folder, "t": "Synced title", "u": "https://renamed.example/", "a": 0, "pos": "V" })),
            (format!("bm:{untouched}"), json!({ "k": "u", "p": folder, "t": "Original sibling", "u": "https://untouched.example/", "a": 0, "pos": "W" })),
        ].into_iter().collect();
        let synced = applied_tree(&original, &updates, 20).unwrap();
        assert!(synced.pending_engine_keys().contains(folder.as_str()));
        assert!(!synced.is_pending_engine(&folder));
        let (next, to_send) = applied(cold_read(
            answer("New Chromium sibling"),
            &reloaded(&synced),
        ));
        assert_eq!(
            to_send,
            vec![
                json!({ "op": "update", "id": folder, "key": null }),
                json!({ "op": "update", "id": renamed, "t": "Synced title" }),
            ]
        );
        assert_eq!(next.get(&renamed).unwrap().title(), "Synced title");
        assert_eq!(
            next.get(&untouched).unwrap().title(),
            "New Chromium sibling"
        );

        let legacy = "bm-new-legacy-key";
        let id = bookmark_uuid_for(legacy);
        let visible = [(
            format!("bm:{legacy}"),
            json!({ "k": "u", "p": "bar", "t": "Bookmark", "u": "https://example.com/", "a": 1, "pos": "V" }),
        )]
        .into_iter()
        .collect();
        let cached = reloaded(&applied_tree(&BookmarkTree::new("", 0), &visible, 1).unwrap());
        assert!(cached.pending_engine_keys().contains(id.as_str()));
        for (children, expected_op) in [
            (json!([]), "add"),
            (
                json!([{ "id": id, "k": "u", "t": "Bookmark", "u": "https://example.com/", "a": 1, "key": "chromium-key" }]),
                "update",
            ),
        ] {
            let (next, to_send) = applied(cold_read(roots_json(children, json!([])), &cached));
            assert_eq!(node_sync_key(next.get(&id).unwrap()), Some(legacy));
            assert_eq!(to_send.len(), 1, "{to_send:?}");
            assert_eq!(
                (&to_send[0]["op"], &to_send[0]["id"], &to_send[0]["key"]),
                (&json!(expected_op), &json!(id), &json!(legacy))
            );
        }

        let url = bookmark_uuid_for("cold-key-url");
        let folder = bookmark_uuid_for("cold-key-folder");
        let answer = roots_json(
            json!([
                { "id": folder, "k": "f", "t": "Chromium folder", "key": "legacy-folder", "c": [] },
                { "id": url, "k": "u", "t": "Chromium title", "u": "https://chromium.example/", "key": "legacy-url" }
            ]),
            json!([]),
        );
        let mut local = flat_from_engine(&answer, "").unwrap();
        local.nodes.get_mut(&folder).unwrap().key = Some("persisted-folder".into());
        let leaf = local.nodes.get_mut(&url).unwrap();
        leaf.key = None;
        leaf.title = "Cached title".into();
        leaf.url = Some("https://cached.example/".into());
        let clean = tree_from_flat(&local, "", None, 10);
        let pending = clean
            .clone()
            .with_pending_engine_keys([&folder, &url].into_iter().map(BookmarkId::new));
        let current = reloaded(&pending);
        assert!(current.pending_engine().is_empty());
        assert_eq!(current.pending_engine_keys(), pending.pending_engine_keys());
        let mut title_pending = clean.clone();
        title_pending.mark_pending_engine(BookmarkId::new(&url));
        for clean in [clean, title_pending] {
            let (next, to_send) = applied(cold_read(answer.clone(), &Arc::new(clean)));
            assert!(to_send.iter().all(|op| op.get("key").is_none()));
            assert_eq!(node_sync_key(next.get(&url).unwrap()), Some("legacy-url"));
            assert_eq!(
                node_sync_key(next.get(&folder).unwrap()),
                Some("legacy-folder")
            );
        }
        let (next, to_send) = applied(cold_read(answer, &current));
        assert_eq!(
            to_send,
            vec![
                json!({ "op": "update", "id": folder, "key": "persisted-folder" }),
                json!({ "op": "update", "id": url, "key": null }),
            ]
        );
        assert!(
            matches!(next.get(&url), Some(BookmarkNode::Url { title, url, sync_key: None, .. })
            if title == "Chromium title" && url == "https://chromium.example/")
        );
    }

    #[test]
    fn recovery_never_replaces_a_chrome_node_of_another_kind_at_the_same_uuid() {
        let id = bookmark_uuid_for("add-collides-with-chromium-folder");
        let child = bookmark_uuid_for("chromium-folder-child");
        let base = Arc::new(bar_flat(json!([])));
        let desired = Arc::new(bar_flat(json!([
            { "id": id, "k": "u", "t": "Bookmark", "u": "https://local.example/", "key": "local-key" }
        ])));
        let current = Arc::new(tree_from_flat(&desired, "", None, 1));
        let fetched = roots_json(
            json!([{ "id": id, "k": "f", "t": "Bookmark", "key": "chromium-key", "c": [
                { "id": child, "k": "u", "u": "https://child.example/" }
            ] }]),
            json!([]),
        );
        for pending_attempt in [None, Some(Arc::clone(&desired))] {
            let (next, to_send) =
                applied(warm_read(fetched.clone(), &base, pending_attempt, &current));
            assert!(to_send.is_empty(), "{to_send:?}");
            assert_eq!(next.children(&id), &[BookmarkId::new(&child)]);
            assert_eq!(node_sync_key(next.get(&id).unwrap()), Some("chromium-key"));
        }

        let bar = roots_for("").0;
        let id = bookmark_uuid_for("add-folder-collides-with-chromium-url");
        let child = bookmark_uuid_for("local-folder-child");
        let sub = bookmark_uuid_for("local-folder-sub");
        let grandchild = bookmark_uuid_for("local-folder-grandchild");
        let extra = bookmark_uuid_for("local-folder-extra-after-attempt");
        let local_folder = |with_extra: bool| {
            let mut kids = vec![
                json!({ "id": child, "k": "u", "t": "Child", "u": "https://child.example/" }),
                json!({ "id": sub, "k": "f", "t": "Sub", "c": [
                    { "id": grandchild, "k": "u", "t": "Grand", "u": "https://grand.example/" }
                ] }),
            ];
            if with_extra {
                kids.push(
                    json!({ "id": extra, "k": "u", "t": "Extra", "u": "https://extra.example/" }),
                );
            }
            Arc::new(bar_flat(
                json!([{ "id": id, "k": "f", "t": "Local Folder", "key": "local-key", "c": kids }]),
            ))
        };
        let attempt = local_folder(false);
        let fetched = roots_json(
            json!([{ "id": id, "k": "u", "t": "Chromium URL", "u": "https://chromium.example/", "key": "chromium-key" }]),
            json!([]),
        );
        for (current, pending_attempt, expect_extra) in [
            (Arc::clone(&attempt), None, false),
            (Arc::clone(&attempt), Some(Arc::clone(&attempt)), false),
            (local_folder(true), Some(Arc::clone(&attempt)), true),
        ] {
            let current = Arc::new(tree_from_flat(&current, "", None, 1));
            let (next, to_send) =
                applied(warm_read(fetched.clone(), &base, pending_attempt, &current));
            assert!(
                matches!(next.get(&id), Some(BookmarkNode::Url { title, url, .. })
                if title == "Chromium URL" && url == "https://chromium.example/")
            );
            assert_eq!(node_sync_key(next.get(&id).unwrap()), Some("chromium-key"));
            assert_eq!(next.children(&sub), &[BookmarkId::new(&grandchild)]);
            assert!(!to_send.iter().any(|op| op["id"] == id), "{to_send:?}");
            let mut expected_bar = vec![
                BookmarkId::new(&id),
                BookmarkId::new(&child),
                BookmarkId::new(&sub),
            ];
            if expect_extra {
                expected_bar.push(BookmarkId::new(&extra));
            }
            assert_eq!(next.children(&bar), expected_bar.as_slice());
        }
    }

    #[test]
    fn key_writes_stay_pending_until_chrome_confirms_them() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let id = bookmark_uuid_for("ignored-key-write");
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([{ "id": id, "k": "u", "t": "Leaf", "u": "https://leaf.example/", "key": "legacy" }]),
                json!([]),
            ),
        );
        let capable = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let engine_capable = Arc::clone(&capable);
        chrome.on_apply(move |_, flat, mut ops| {
            if !engine_capable.load(std::sync::atomic::Ordering::SeqCst) {
                for op in &mut ops {
                    op.as_object_mut().unwrap().remove("key");
                }
            }
            Ok(strict_chrome_apply(flat, &ops, ""))
        });
        first_read(&world);
        let change = |key: Option<&str>| {
            let mut local = flat_from_tree(&stored(app));
            local.nodes.get_mut(&id).unwrap().key = key.map(str::to_owned);
            seed(
                app,
                tree_from_flat_with_pending(
                    &local,
                    "",
                    None,
                    HashSet::from([BookmarkId::new(&id)]),
                    10,
                ),
            );
            app.push_engine_bookmarks();
            world.pump();
        };
        let read = || {
            app.read_engine_bookmarks("");
            world.pump();
            stored(app)
        };
        change(None);
        for _ in 0..3 {
            let local = read();
            assert_eq!(node_sync_key(local.get(&id).unwrap()), None);
            assert!(!local.is_pending_engine(&id));
            assert_eq!(chrome.lock().nodes[&id].key.as_deref(), Some("legacy"));
            assert_eq!(chrome.applies(), 1);
        }
        let cached = read();
        let answer = {
            let mut chrome = chrome.lock();
            let node = chrome.nodes.get_mut(&id).unwrap();
            node.url = Some("https://new-chromium.example/".into());
            node.title = "New Chromium title".into();
            engine_tree_from_flat(&chrome, "")
        };
        let (next, to_send) = applied(cold_read(answer, &cached));
        assert_eq!(
            to_send,
            vec![json!({ "op": "update", "id": id, "key": null })]
        );
        assert!(
            matches!(next.get(&id), Some(BookmarkNode::Url { title, url, .. })
            if title == "New Chromium title" && url == "https://new-chromium.example/")
        );
        capable.store(true, std::sync::atomic::Ordering::SeqCst);
        change(Some("replacement"));
        let local = read();
        assert_eq!(node_sync_key(local.get(&id).unwrap()), Some("replacement"));
        assert!(!local.is_pending_engine(&id));
        assert_eq!(chrome.lock().nodes[&id].key.as_deref(), Some("replacement"));
        assert_eq!(chrome.applies(), 2);

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let id = bookmark_uuid_for("raced-bookmark-add");
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        chrome.on_apply(|_, flat, mut ops| {
            for op in &mut ops {
                if op["op"] == "add"
                    && op["id"]
                        .as_str()
                        .is_some_and(|id| flat.nodes.contains_key(id))
                {
                    op.as_object_mut().unwrap().remove("key");
                }
            }
            Ok(strict_chrome_apply(flat, &ops, ""))
        });
        first_read(&world);
        let add = |key| json!({ "op": "add", "id": id, "parent": "bar", "k": "u", "u": "https://leaf.example/", "key": key });
        let desired = apply_ops(&flat_from_tree(&stored(app)), &[add("desired")], "");
        chrome.edit(&[add("chromium")]);
        seed(
            app,
            tree_from_flat_with_pending(
                &desired,
                "",
                None,
                HashSet::from([BookmarkId::new(&id)]),
                10,
            ),
        );
        app.push_engine_bookmarks();
        world.pump();
        app.read_engine_bookmarks("");
        world.pump();
        assert_eq!(chrome.lock().nodes[&id].key.as_deref(), Some("desired"));
        assert_eq!(
            node_sync_key(stored(app).get(&id).unwrap()),
            Some("desired")
        );
        assert!(!stored(app).is_pending_engine(&id));
        assert_eq!(chrome.applies(), 2);
    }

    #[test]
    fn replaying_a_folder_key_change_keeps_concurrent_chrome_children() {
        let folder = bookmark_uuid_for("folder-key-recovery");
        let existing = bookmark_uuid_for("existing-child");
        let concurrent = bookmark_uuid_for("concurrent-chrome-child");
        let existing_json = url_json(&existing, "Existing", "https://existing.example/", 3);
        let concurrent_json = url_json(
            &concurrent,
            "Concurrent Chrome",
            "https://concurrent.example/",
            4,
        );
        let tree_with = |key: &str, kids: Vec<Value>| {
            roots_json(
                json!([{ "id": folder, "k": "f", "t": "Shared Folder", "a": 2, "key": key, "c": kids }]),
                json!([]),
            )
        };
        let base = Arc::new(
            flat_from_engine(&tree_with("old-key", vec![existing_json.clone()]), "").unwrap(),
        );
        let attempt = Arc::new(
            flat_from_engine(&tree_with("new-key", vec![existing_json.clone()]), "").unwrap(),
        );
        let current = Arc::new(tree_from_flat(&attempt, "", None, 10));
        let replay = |answer: &Value, shadow: &Arc<Flat>| {
            applied(ReadInputs {
                shadow: Some(Arc::clone(shadow)),
                pending_attempt: Some(Arc::clone(&attempt)),
                shown_tree: None,
                ..cold_read(answer.clone(), &current)
            })
        };
        let both = vec![BookmarkId::new(&existing), BookmarkId::new(&concurrent)];

        let (next, to_send) = replay(
            &tree_with(
                "new-key",
                vec![existing_json.clone(), concurrent_json.clone()],
            ),
            &base,
        );
        assert!(to_send.is_empty());
        assert_eq!(next.children(&folder), both.as_slice());

        let old_key = tree_with("old-key", vec![existing_json, concurrent_json.clone()]);
        let (next, to_send) = replay(&old_key, &base);
        assert_eq!(
            to_send,
            vec![json!({ "op": "update", "id": folder, "key": "new-key" })]
        );
        let mut simulated = flat_from_engine(&old_key, "").unwrap();
        assert_eq!(
            strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
            0
        );
        assert_eq!(simulated.nodes[&folder].key.as_deref(), Some("new-key"));
        assert_eq!(
            simulated.children[&folder],
            vec![existing.clone(), concurrent.clone()]
        );
        assert_eq!(next.children(&folder), both.as_slice());

        let swapped = Arc::new(bar_flat(json!([url_json(
            &folder,
            "Old Leaf",
            "https://old-leaf.example/",
            2
        )])));
        let removed_only = roots_json(json!([]), json!([]));
        let (next, to_send) = replay(&removed_only, &swapped);
        assert_eq!(next.children(&folder), &[BookmarkId::new(&existing)]);
        let mut simulated = flat_from_engine(&removed_only, "").unwrap();
        assert_eq!(
            strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
            0
        );
        assert_eq!(simulated.nodes[&folder].key.as_deref(), Some("new-key"));
        assert_eq!(simulated.children[&folder], vec![existing.clone()]);

        let recreated_empty = tree_with("new-key", vec![concurrent_json]);
        let (next, to_send) = replay(&recreated_empty, &swapped);
        let mut simulated = flat_from_engine(&recreated_empty, "").unwrap();
        assert_eq!(
            strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
            0
        );
        for id in [&existing, &concurrent] {
            assert!(simulated.nodes.contains_key(id));
            assert!(next.get(id).is_some());
        }
    }

    #[test]
    fn first_read_with_a_local_edit_lets_chromes_newer_title_win_for_untouched_legacy_nodes() {
        let bar = roots_for("").0;
        let legacy = "bm-legacy-first-read";
        let chrome_uuid = bookmark_uuid_for(legacy);
        let shown = Arc::new(cached(
            &[legacy],
            &[],
            vec![url_node(
                legacy,
                &bar,
                "Old Local Title",
                "https://legacy.example/",
                2,
            )],
            5,
        ));
        let mut edited = (*shown).clone();
        let added = edited
            .add_url(
                &ardia_state::IdGen::with_launch("first-read-edit"),
                &bar_id(),
                None,
                "Added Local",
                "https://new.example/",
                6,
            )
            .unwrap();
        let answer = roots_json(
            json!([{ "id": chrome_uuid, "k": "u", "t": "Chrome Newer Title", "u": "https://legacy.example/", "a": 2, "key": legacy }]),
            json!([]),
        );
        let (next, to_send) = applied(ReadInputs {
            shown_tree: Some(shown),
            ..cold_read(answer, &Arc::new(edited))
        });
        assert_eq!(
            next.get(&chrome_uuid).unwrap().title(),
            "Chrome Newer Title"
        );
        assert!(next.get(added.as_str()).is_some());
        assert!(!to_send.iter().any(|op| op["id"] == chrome_uuid));
    }

    #[test]
    fn pushes_track_edits_made_while_reads_and_pushes_are_in_flight() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        let app_for_read = Arc::clone(app);
        let second: Arc<Mutex<Option<BookmarkId>>> = Arc::default();
        let second_read = Arc::clone(&second);
        chrome.fail_reads(move |n| {
            if n == 2 {
                *second_read.lock() = Some(add_at(
                    &app_for_read,
                    &bar_id(),
                    None,
                    "Newer During Recovery",
                    "https://newer-recovery.example/",
                ));
            }
            n == 1 || n == 2
        });
        chrome.on_apply(|n, flat, ops| {
            if n == 0 {
                return Ok(json!({ "applied": 0, "skipped": 1, "invalid": [] }));
            }
            Ok(strict_chrome_apply(flat, &ops, ""))
        });
        first_read(&world);
        let first = add_at(
            app,
            &bar_id(),
            None,
            "First Recovery",
            "https://first-recovery.example/",
        );
        world.pump();
        let second = second
            .lock()
            .clone()
            .expect("second created during recovery");
        assert!(chrome.lock().nodes.contains_key(first.as_str()));
        assert!(chrome.lock().nodes.contains_key(second.as_str()));
        assert!(entry(app, |e| e.paused_tree.is_none()));

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        let app_for_apply = Arc::clone(app);
        let invalid: Arc<Mutex<Option<BookmarkId>>> = Arc::default();
        let invalid_apply = Arc::clone(&invalid);
        chrome.on_apply(move |_, flat, ops| {
            let reply = strict_chrome_apply(flat, &ops, "");
            if invalid_apply.lock().is_none() {
                *invalid_apply.lock() = Some(add_at(
                    &app_for_apply,
                    &bar_id(),
                    None,
                    "Invalid Concurrent",
                    "chrome://",
                ));
            }
            Ok(reply)
        });
        first_read(&world);
        let valid = add_at(
            app,
            &bar_id(),
            None,
            "Valid Acked",
            "https://valid-acked.example/",
        );
        world.pump();
        let invalid = invalid.lock().clone().expect("invalid added");
        assert!(!stored(app).is_pending_engine(valid.as_str()));
        assert!(stored(app).is_pending_engine(invalid.as_str()));
        assert!(chrome.lock().nodes.contains_key(valid.as_str()));
        assert!(!chrome.lock().nodes.contains_key(invalid.as_str()));

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        first_read(&world);
        let undone = add_at(
            app,
            &bar_id(),
            None,
            "Will Be Undone",
            "https://undone.example/",
        );
        let app_for_hook = Arc::clone(app);
        let undo_id = undone.clone();
        app.bridge.lock().bookmark_sync.before_push_install = Some(Box::new(move || {
            app_for_hook
                .dispatch_action(Action::RemoveBookmark {
                    profile: ProfileId::default_profile(),
                    id: undo_id,
                })
                .unwrap();
        }));
        world.pump();
        assert!(!chrome.lock().nodes.contains_key(undone.as_str()));
        assert!(chrome.sent.lock().is_empty());
    }

    #[test]
    fn url_updates_chrome_silently_ignores_are_kept_locally_and_canonical_urls_are_adopted() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let id_a = bookmark_uuid_for("gurl-verify-a");
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&id_a, "Original", "https://old.example/", 2)]),
                json!([]),
            ),
        );
        chrome.on_apply(|_, flat, ops| {
            let mut applied = 0usize;
            for op in &ops {
                if op["op"] == "update"
                    && let Some(node) = op["id"].as_str().and_then(|id| flat.nodes.get_mut(id))
                {
                    if let Some(t) = op["t"].as_str() {
                        node.title = t.to_owned();
                    }
                    match op["u"].as_str() {
                        Some("https://canonical.example") => {
                            node.url = Some("https://canonical.example/".to_owned());
                        }
                        Some(u @ ("https://old.example/" | "https://good.example/")) => {
                            node.url = Some(u.to_owned());
                        }
                        _ => {}
                    }
                    applied += 1;
                }
            }
            Ok(json!({ "applied": applied, "skipped": 0, "invalid": [] }))
        });
        first_read(&world);
        for bad_url in [
            "filesystem:https://example.test/.\t/a",
            "chrome://settings:65536/",
        ] {
            update(app, &id_a, Some("Kept Title"), Some(bad_url));
            world.pump();
            assert_eq!(chrome.lock().nodes[&id_a].title, "Kept Title");
            assert_eq!(chrome.url(&id_a).as_deref(), Some("https://old.example/"));
            assert!(entry(app, |e| {
                e.shadow.as_ref().unwrap().nodes[&id_a].url.as_deref()
                    == Some("https://old.example/")
                    && e.rejected_urls.get(&id_a).map(|r| r.desired.as_str()) == Some(bad_url)
            }));
            let applies = chrome.applies();
            chrome_changed(app);
            world.pump();
            assert_eq!(chrome.applies(), applies);
            assert!(
                matches!(stored(app).get(&id_a), Some(BookmarkNode::Url { url, .. }) if url == bad_url)
            );
        }
        update(app, &id_a, None, Some("https://canonical.example"));
        world.pump();
        assert_eq!(
            chrome.url(&id_a).as_deref(),
            Some("https://canonical.example/")
        );
        assert!(
            matches!(stored(app).get(&id_a), Some(BookmarkNode::Url { url, .. }) if url == "https://canonical.example/")
        );
        assert!(entry(app, |e| e.rejected_urls.is_empty()));
    }

    #[test]
    fn cold_start_replaces_a_keyed_folder_in_place_and_keeps_every_child() {
        let bar = roots_for("").0;
        {
            let (legacy, chrome_title, chrome_child, cached_title) = (
                "cold-start-key-replace",
                "Old Legacy Folder",
                "cold-start-chrome-only-child",
                "Cached Child",
            );
            let folder = bookmark_uuid_for(legacy);
            let cached_child = bookmark_uuid_for(&format!("{legacy}-cached-child"));
            let chrome_child = bookmark_uuid_for(chrome_child);
            let local = cached(
                &[&folder],
                &[],
                vec![
                    folder_node(
                        &folder,
                        Some(&bar),
                        "New Native Folder",
                        &[&cached_child],
                        5,
                    ),
                    url_node(
                        &cached_child,
                        &folder,
                        cached_title,
                        "https://cached-child.example/",
                        6,
                    ),
                ],
                10,
            );
            let local = Arc::new(
                BookmarkTree::from_nodes_with_pending(
                    "",
                    local.nodes().cloned().collect(),
                    HashSet::from([BookmarkId::new(&folder), BookmarkId::new(&cached_child)]),
                    10,
                )
                .with_pending_engine_keys([BookmarkId::new(&folder)]),
            );
            let answer = roots_json(
                json!([{ "id": folder, "k": "f", "t": chrome_title, "a": 2, "key": legacy, "c": [
                    url_json(&chrome_child, "Chrome Only", "https://chrome-only.example/", 3),
                ] }]),
                json!([]),
            );
            let (next, to_send) = applied(cold_read(answer.clone(), &local));
            assert_eq!(next.get(&folder).unwrap().title(), "New Native Folder");
            assert!(next.get(&chrome_child).is_some());
            assert!(next.get(&cached_child).is_some());
            assert!(
                !to_send
                    .iter()
                    .any(|op| op["op"] == "remove" && op["id"] == folder)
            );
            let mut simulated = flat_from_engine(&answer, "").unwrap();
            assert_eq!(
                strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
                0
            );
            assert_eq!(simulated.nodes[&folder].title, "New Native Folder");
            assert_eq!(
                (
                    simulated.nodes[&folder].added_at,
                    simulated.nodes[&folder].key.clone()
                ),
                (2, None)
            );
            assert!(simulated.children[&folder].contains(&chrome_child));
            assert!(simulated.children[&folder].contains(&cached_child));

            let recreated_empty = roots_json(
                json!([{ "id": folder, "k": "f", "t": "New Native Folder", "a": 5, "c": [] }]),
                json!([]),
            );
            let (next, to_send) = applied(cold_read(recreated_empty.clone(), &local));
            assert_eq!(next.children(&folder), &[BookmarkId::new(&cached_child)]);
            let mut simulated = flat_from_engine(&recreated_empty, "").unwrap();
            assert_eq!(
                strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
                0
            );
            assert_eq!(simulated.children[&folder], vec![cached_child]);
        }
    }

    #[test]
    fn interrupted_kind_swaps_replay_moves_respect_chrome_deletes_and_keep_children_pending() {
        let folder = bookmark_uuid_for("recreate-folder-edge");
        let deleted = bookmark_uuid_for("deleted-in-chrome");
        let moved = bookmark_uuid_for("moved-into-folder");
        let keyed_folder = |key: &str, kids: Value| json!({ "id": folder, "k": "f", "t": "Folder", "a": 2, "key": key, "c": kids });
        let replay = |base: Flat, attempt: Flat, answer: &Value| {
            let attempt = Arc::new(attempt);
            let current = Arc::new(tree_from_flat(&attempt, "", None, 10));
            applied(ReadInputs {
                shadow: Some(Arc::new(base)),
                pending_attempt: Some(attempt),
                shown_tree: None,
                ..cold_read(answer.clone(), &current)
            })
        };
        let deleted_json = url_json(&deleted, "Deleted", "https://deleted.example/", 3);
        let answer = roots_json(json!([keyed_folder("old-key", json!([]))]), json!([]));
        let (next, to_send) = replay(
            bar_flat(json!([keyed_folder(
                "old-key",
                json!([deleted_json.clone()])
            )])),
            bar_flat(json!([keyed_folder("new-key", json!([deleted_json]))])),
            &answer,
        );
        assert!(next.get(&deleted).is_none());
        assert_eq!(
            to_send,
            vec![json!({ "op": "update", "id": folder, "key": "new-key" })]
        );
        let mut simulated = flat_from_engine(&answer, "").unwrap();
        assert_eq!(
            strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
            0
        );
        assert!(!simulated.nodes.contains_key(&deleted));

        let moved_json = url_json(&moved, "Moved", "https://moved.example/", 3);
        let leaf = url_json(&folder, "Old Leaf", "https://old-leaf.example/", 2);
        let answer = roots_json(json!([moved_json]), json!([]));
        let (next, to_send) = replay(
            bar_flat(json!([leaf, moved_json.clone()])),
            bar_flat(json!([keyed_folder("new-key", json!([moved_json]))])),
            &answer,
        );
        assert_eq!(next.children(&folder), &[BookmarkId::new(&moved)]);
        let mut simulated = flat_from_engine(&answer, "").unwrap();
        assert_eq!(
            strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
            0
        );
        assert_eq!(simulated.nodes[&folder].key.as_deref(), Some("new-key"));
        assert_eq!(simulated.children[&folder], vec![moved]);

        let child = bookmark_uuid_for("pending-child-existing");
        let attempt = Arc::new(bar_flat(json!([keyed_folder(
            "new-key",
            json!([url_json(&child, "Existing", "https://existing.example/", 3)])
        )])));
        let current = Arc::new(tree_from_flat_with_pending(
            &attempt,
            "",
            None,
            HashSet::from([BookmarkId::new(&folder), BookmarkId::new(&child)]),
            10,
        ));
        let (next, _) = applied(ReadInputs {
            shadow: Some(Arc::new(bar_flat(json!([leaf.clone()])))),
            pending_attempt: Some(attempt),
            shown_tree: None,
            ..cold_read(roots_json(json!([leaf]), json!([])), &current)
        });
        assert!(next.is_pending_engine(&folder));
        assert!(next.is_pending_engine(&child));
        let recreated_empty = roots_json(json!([keyed_folder("new-key", json!([]))]), json!([]));
        let (after_restart, restart_ops) = applied(cold_read(recreated_empty.clone(), &next));
        assert_eq!(after_restart.children(&folder), &[BookmarkId::new(&child)]);
        let mut simulated = flat_from_engine(&recreated_empty, "").unwrap();
        assert_eq!(
            strict_chrome_apply(&mut simulated, &restart_ops, "")["skipped"],
            0
        );
        assert_eq!(simulated.children[&folder], vec![child]);
    }

    #[test]
    fn newer_edit_during_recovery_gets_a_fresh_retry_budget() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        let app_for_read = Arc::clone(app);
        let second: Arc<Mutex<Option<BookmarkId>>> = Arc::default();
        let second_read = Arc::clone(&second);
        chrome.fail_reads(move |n| {
            if n == 2 {
                *second_read.lock() = Some(add_at(
                    &app_for_read,
                    &bar_id(),
                    None,
                    "Second Edit",
                    "https://second-budget.example/",
                ));
            }
            false
        });
        chrome.on_apply(|n, flat, ops| {
            if n < 4 {
                return Ok(json!({ "applied": 0, "skipped": 1, "invalid": [] }));
            }
            Ok(strict_chrome_apply(flat, &ops, ""))
        });
        first_read(&world);
        let first = add_at(
            app,
            &bar_id(),
            None,
            "First Edit",
            "https://first-budget.example/",
        );
        world.pump();
        let second = second
            .lock()
            .clone()
            .expect("second edit created during recovery");
        assert!(chrome.lock().nodes.contains_key(first.as_str()));
        assert!(chrome.lock().nodes.contains_key(second.as_str()));
        assert!(entry(app, |e| e.paused_tree.is_none()));
    }

    #[test]
    fn rescued_bookmarks_land_at_their_saved_positions_in_linear_time() {
        let bar = roots_for("").0;
        let ids = |prefix: &str, n: usize| -> Vec<String> {
            (0..n)
                .map(|i| bookmark_uuid_for(&format!("{prefix}-{i}")))
                .collect()
        };
        let json_for = |ids: &[String]| -> Vec<Value> {
            ids.iter()
                .map(|id| url_json(id, id, &format!("https://{id}.example/"), 2))
                .collect()
        };
        let [a, b, p0, p1, p2] =
            ["pos-a", "pos-b", "pos-p0", "pos-p1", "pos-p2"].map(bookmark_uuid_for);
        let desired = bar_flat(json!(json_for(&[
            p0.clone(),
            a.clone(),
            p1.clone(),
            p2.clone(),
            b.clone()
        ])));
        let target = bar_flat(json!(json_for(&[a.clone(), b.clone()])));
        let rescue: HashSet<&str> = [p0.as_str(), p1.as_str(), p2.as_str()]
            .into_iter()
            .collect();
        let ops = rescue_pending_ops(&desired, &rescue, &target, &HashMap::new(), "");
        assert_eq!(
            apply_ops(&target, &ops, "").children[&bar],
            vec![p0, a, p1, p2, b]
        );

        let front = ids("front", 1_500);
        let existing = ids("existing", 3_000);
        let all: Vec<String> = front.iter().chain(&existing).cloned().collect();
        let desired = bar_flat(json!(json_for(&all)));
        let target = bar_flat(json!(json_for(&existing)));
        let rescue: HashSet<&str> = front.iter().map(String::as_str).collect();
        let ops = rescue_pending_ops(&desired, &rescue, &target, &HashMap::new(), "");
        assert_eq!(ops.len(), front.len());
        for (i, op) in ops.iter().enumerate() {
            assert_eq!((&op["id"], &op["index"]), (&json!(front[i]), &json!(i)));
        }
        assert_eq!(apply_ops(&target, &ops, "").children[&bar], all);
    }

    #[test]
    fn local_url_revert_before_verification_wins_even_when_verification_reads_fail() {
        for failing_reads in [false, true] {
            let world = crate::tab_lifecycle::tests::World::new(0);
            let app = &world.app;
            let id_a = bookmark_uuid_for("revert-before-verify-a");
            let chrome = Chrome::install(
                &world,
                &roots_json(
                    json!([url_json(&id_a, "A", "https://old.example/", 2)]),
                    json!([]),
                ),
            );
            if failing_reads {
                chrome.fail_reads(|n| (1..=4).contains(&n));
            }
            let (tasks, waker) = manual_spawner(app);
            app.bridge.lock().bookmark_sync.engines.clear();
            drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));
            world.engine.gate().hold_services(&["ac_bookmarks_tree"]);
            update(app, &id_a, None, Some("https://new.example/"));
            wait_held(&world, &tasks, &waker);
            assert_eq!(chrome.url(&id_a).as_deref(), Some("https://new.example/"));
            update(app, &id_a, None, Some("https://old.example/"));
            release(&world);
            drain_manual(app, "", &tasks, &waker, &|| {
                failing_reads || entry(app, |e| e.verify_url_updates.is_empty())
            });
            assert_eq!(chrome.url(&id_a).as_deref(), Some("https://old.example/"));
            if !failing_reads {
                assert!(
                    matches!(stored(app).get(&id_a), Some(BookmarkNode::Url { url, .. }) if url == "https://old.example/")
                );
            }
        }
    }

    #[test]
    fn canonical_spellings_neither_mask_later_chrome_edits_nor_hide_later_rejections() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let id_a = bookmark_uuid_for("canon-mask-a");
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&id_a, "A", "https://example.test/", 2)]),
                json!([]),
            ),
        );
        chrome.on_apply(|_, flat, ops| {
            let mut applied = 0usize;
            for op in &ops {
                if op["op"] == "update"
                    && let Some(node) = op["id"].as_str().and_then(|id| flat.nodes.get_mut(id))
                {
                    if let Some(u) = op["u"].as_str() {
                        let canonical = if u == "https://example.test" {
                            "https://example.test/"
                        } else {
                            u
                        };
                        node.url = Some(canonical.to_owned());
                    }
                    applied += 1;
                }
            }
            Ok(json!({ "applied": applied, "skipped": 0, "invalid": [] }))
        });
        first_read(&world);
        update(app, &id_a, None, Some("https://example.test"));
        world.pump();
        assert!(!need_push(app));
        chrome.lock().nodes.get_mut(&id_a).unwrap().url = Some("https://other.test/".to_owned());
        chrome_changed(app);
        world.pump();
        assert!(
            matches!(stored(app).get(&id_a), Some(BookmarkNode::Url { url, .. }) if url == "https://other.test/")
        );
        assert!(entry(app, |e| e.rejected_urls.is_empty()));

        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let chrome = Chrome::install(&world, &roots_json(json!([]), json!([])));
        chrome.on_apply(|_, flat, mut ops| {
            for op in &mut ops {
                if op["op"] == "add" && op["u"] == "https://example.test" {
                    op["u"] = json!("https://example.test/");
                }
            }
            Ok(strict_chrome_apply(flat, &ops, ""))
        });
        first_read(&world);
        let added = add_at(app, &bar_id(), None, "Fresh Raw", "https://example.test");
        world.pump();
        assert_eq!(
            chrome.url(added.as_str()).as_deref(),
            Some("https://example.test/")
        );
        update(app, added.as_str(), None, Some("https://[bad"));
        world.pump();
        assert!(
            matches!(stored(app).get(added.as_str()), Some(BookmarkNode::Url { url, .. }) if url == "https://[bad")
        );
        assert_eq!(
            chrome.url(added.as_str()).as_deref(),
            Some("https://example.test/")
        );
        assert!(entry(app, |e| e.rejected_urls.contains_key(added.as_str())));
    }

    #[test]
    fn apply_ops_batches_keep_exact_order() {
        let bar = roots_for("").0;
        let ids = |prefix: &str, n: usize| -> Vec<String> {
            (0..n)
                .map(|i| bookmark_uuid_for(&format!("{prefix}-{i}")))
                .collect()
        };
        let add = |id: &str, index: Option<usize>| {
            let mut op = add_op(id, "T", &format!("https://{id}.example/"), "bar");
            if let Some(index) = index {
                op["index"] = json!(index);
            }
            op
        };
        let existing = ids("bulk-existing", 3_000);
        let target = bar_flat(json!(
            existing
                .iter()
                .map(|id| url_json(id, "E", &format!("https://{id}.example/"), 2))
                .collect::<Vec<_>>()
        ));

        let front = ids("bulk-front", 2_000);
        let (mid, tail) = (
            bookmark_uuid_for("bulk-mid"),
            bookmark_uuid_for("bulk-tail"),
        );
        let mut ops: Vec<Value> = front
            .iter()
            .enumerate()
            .map(|(i, id)| add(id, Some(i)))
            .collect();
        ops.push(add(&mid, Some(front.len() + 1)));
        ops.push(add(&tail, Some(front.len() + existing.len() + 1)));
        let mut expected = front;
        expected.push(existing[0].clone());
        expected.push(mid);
        expected.extend_from_slice(&existing[1..]);
        expected.push(tail);
        assert_eq!(apply_ops(&target, &ops, "").children[&bar], expected);

        let (rev_a, rev_b) = (bookmark_uuid_for("rev-a"), bookmark_uuid_for("rev-b"));
        let reversed = apply_ops(&target, &[add(&rev_a, Some(0)), add(&rev_b, Some(0))], "");
        assert_eq!(
            reversed.children[&bar][..3],
            [rev_b, rev_a, existing[0].clone()]
        );

        let appended = ids("append-new", 2_000);
        let mut ops: Vec<Value> = appended
            .iter()
            .enumerate()
            .map(|(i, id)| add(id, Some(existing.len() + i)))
            .collect();
        ops.push(json!({ "op": "move", "id": existing[0], "parent": "bar", "index": existing.len() + appended.len() - 1 }));
        let after_move = bookmark_uuid_for("append-after-move");
        ops.push(add(&after_move, None));
        let mut expected = existing[1..].to_vec();
        expected.extend(appended);
        expected.push(existing[0].clone());
        expected.push(after_move);
        assert_eq!(apply_ops(&target, &ops, "").children[&bar], expected);
    }

    #[test]
    fn renaming_a_keyed_folder_updates_it_in_place_and_reads_back_the_cleared_key() {
        let folder = bookmark_uuid_for("no-recreate-folder");
        let existing = bookmark_uuid_for("no-recreate-existing-child");
        let concurrent = bookmark_uuid_for("no-recreate-concurrent-child");
        let existing_json = url_json(&existing, "Existing", "https://existing.example/", 43);
        let from = bar_flat(
            json!([{ "id": folder, "k": "f", "t": "Old Folder", "a": 42, "key": "legacy-folder", "c": [existing_json] }]),
        );
        let to = bar_flat(
            json!([{ "id": folder, "k": "f", "t": "Renamed Folder", "a": 999, "c": [existing_json] }]),
        );
        let ops = bookmark_ops(&from, &to, "");
        assert!(
            !ops.iter()
                .any(|op| op["op"] == "remove" && op["id"] == folder)
        );
        let mut live = bar_flat(
            json!([{ "id": folder, "k": "f", "t": "Old Folder", "a": 42, "key": "legacy-folder", "c": [
            existing_json,
            url_json(&concurrent, "Concurrent", "https://concurrent.example/", 44),
        ] }]),
        );
        assert_eq!(strict_chrome_apply(&mut live, &ops, "")["skipped"], 0);
        assert_eq!(
            (
                live.nodes[&folder].title.as_str(),
                live.nodes[&folder].added_at
            ),
            ("Renamed Folder", 42)
        );
        assert_eq!(live.children[&folder], vec![existing, concurrent]);
        let (next, to_send) = applied(ReadInputs {
            shadow: Some(Arc::new(from)),
            shown_tree: None,
            ..cold_read(
                engine_tree_from_flat(&live, ""),
                &Arc::new(tree_from_flat(&to, "", None, 10)),
            )
        });
        assert!(to_send.is_empty());
        assert!(matches!(
            next.get(&folder),
            Some(BookmarkNode::Folder { sync_key: None, .. })
        ));
    }

    fn gurl_apply(flat: &mut Flat, ops: Vec<Value>) -> Result<Value, ardia_engine::EngineError> {
        let count = ops.len();
        let kept: Vec<Value> = ops
            .into_iter()
            .filter(|op| {
                !(op["op"] == "update" && op["u"].as_str().is_some_and(|u| u.contains('[')))
            })
            .map(|mut op| {
                if let Some(host) = op["u"].as_str().and_then(|u| u.strip_prefix("https://"))
                    && !host.contains(['/', '['])
                {
                    op["u"] = json!(format!("https://{host}/"));
                }
                op
            })
            .collect();
        strict_chrome_apply(flat, &kept, "");
        Ok(json!({ "applied": count, "skipped": 0, "invalid": [] }))
    }

    struct Edited {
        world: crate::tab_lifecycle::tests::World,
        chrome: Chrome,
        id: String,
        tasks: std::rc::Rc<std::cell::RefCell<Vec<crate::coordinator::LocalTask>>>,
        waker: std::task::Waker,
    }

    fn edit_url_twice_while_verifying(
        failing_reads: impl FnMut(usize) -> bool + Send + 'static,
        first: &str,
        second: &str,
        configure: impl FnOnce(&Chrome, &str),
    ) -> Edited {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let id = bookmark_uuid_for(&format!("{first} then {second}"));
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([url_json(&id, "A", "https://old.example/", 2)]),
                json!([]),
            ),
        );
        chrome.fail_reads(failing_reads);
        chrome.on_apply(|_, flat, ops| gurl_apply(flat, ops));
        configure(&chrome, &id);
        let app = &world.app;
        let (tasks, waker) = manual_spawner(app);
        app.bridge.lock().bookmark_sync.engines.clear();
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));
        world.engine.gate().hold_services(&["ac_bookmarks_tree"]);
        update(app, &id, None, Some(first));
        wait_held(&world, &tasks, &waker);
        update(app, &id, None, Some(second));
        release(&world);
        drain_manual(app, "", &tasks, &waker, &|| true);
        Edited {
            world,
            chrome,
            id,
            tasks,
            waker,
        }
    }

    fn local_url(app: &AppCoordinator, id: &str) -> String {
        match stored(app).get(id) {
            Some(BookmarkNode::Url { url, .. }) => url.clone(),
            other => panic!("expected a URL bookmark, got {other:?}"),
        }
    }

    fn rejected(app: &AppCoordinator, id: &str) -> Option<RejectedUrl> {
        entry(app, |e| e.rejected_urls.get(id).cloned())
    }

    fn rejected_from(desired: &str, baseline: &str) -> Option<RejectedUrl> {
        Some(RejectedUrl {
            desired: desired.into(),
            chromium_baseline: Some(baseline.into()),
        })
    }

    #[test]
    fn second_url_edit_during_failing_verification_reaches_chrome_or_stays_editable() {
        for (failing, first, second, chrome_url, local, rejected_baseline) in [
            (
                (1..=3usize),
                "https://[bad1",
                "https://[bad2",
                "https://old.example/",
                "https://[bad2",
                Some("https://old.example/"),
            ),
            (
                (1..=3),
                "https://new.example",
                "https://[bad",
                "https://new.example/",
                "https://[bad",
                Some("https://new.example/"),
            ),
            (
                (1..=4),
                "https://new.example",
                "https://c.example/",
                "https://c.example/",
                "https://c.example/",
                None,
            ),
        ] {
            let edited = edit_url_twice_while_verifying(
                move |n| failing.contains(&n),
                first,
                second,
                |_, _| {},
            );
            let app = &edited.world.app;
            assert_eq!(edited.chrome.url(&edited.id).as_deref(), Some(chrome_url));
            assert_eq!(local_url(app, &edited.id), local);
            assert!(entry(app, |e| e.verify_url_updates.is_empty()
                && e.paused_tree.is_none()));
            assert_eq!(
                rejected(app, &edited.id),
                rejected_baseline.and_then(|base| rejected_from(local, base))
            );
            assert!(!need_push(app));
        }

        let edited = edit_url_twice_while_verifying(
            |n| (1..=3).contains(&n),
            "https://new.example",
            "https://local.example/",
            |chrome, id| {
                let id = id.to_owned();
                chrome.on_apply(move |n, flat, ops| {
                    let saw_local = ops
                        .iter()
                        .any(|op| op["op"] == "update" && op["u"] == "https://local.example/");
                    let reply = gurl_apply(flat, ops);
                    if n == 1 && saw_local {
                        flat.nodes.get_mut(&id).unwrap().url =
                            Some("https://external.example/".into());
                    }
                    reply
                });
            },
        );
        assert_eq!(
            edited.chrome.url(&edited.id).as_deref(),
            Some("https://external.example/")
        );
        assert_eq!(
            local_url(&edited.world.app, &edited.id),
            "https://external.example/"
        );
        assert_eq!(edited.chrome.applies(), 2);
        assert!(entry(&edited.world.app, |e| e
            .verify_url_updates
            .is_empty()));

        let edited = edit_url_twice_while_verifying(
            |n| (1..=6).contains(&n),
            "https://new.example",
            "https://c.example/",
            |chrome, _| {
                chrome.on_apply(|n, flat, ops| {
                    if n == 1 {
                        return Err(ardia_engine::EngineError::BadReply(
                            "transient apply error".into(),
                        ));
                    }
                    gurl_apply(flat, ops)
                });
            },
        );
        assert_eq!(
            edited.chrome.url(&edited.id).as_deref(),
            Some("https://c.example/")
        );
        assert_eq!(
            local_url(&edited.world.app, &edited.id),
            "https://c.example/"
        );
        assert_eq!(edited.chrome.applies(), 3);
        assert!(entry(&edited.world.app, |e| e.paused_tree.is_none()));
    }

    #[test]
    fn exhausted_verification_reads_fall_back_to_pushing_and_recover_cleanly() {
        let edited = edit_url_twice_while_verifying(
            |n| n >= 1,
            "https://new.example",
            "https://c.example/",
            |_, _| {},
        );
        let app = &edited.world.app;
        assert_eq!(
            edited.chrome.url(&edited.id).as_deref(),
            Some("https://c.example/")
        );
        assert_eq!(edited.chrome.reads(), 10);
        let persisted = stored(app);
        assert!(!persisted.is_pending_engine(&edited.id));
        edited
            .chrome
            .lock()
            .nodes
            .get_mut(&edited.id)
            .unwrap()
            .title = "Renamed in Chrome".into();
        let answer = engine_tree_from_flat(&edited.chrome.lock(), "");
        let (next, to_send) = applied(cold_read(answer, &persisted));
        assert!(to_send.is_empty());
        assert!(
            matches!(next.get(&edited.id), Some(BookmarkNode::Url { title, url, .. })
            if title == "Renamed in Chrome" && url == "https://c.example/")
        );

        let edited = edit_url_twice_while_verifying(
            |n| (1..=9).contains(&n),
            "https://new.example",
            "https://[bad",
            |_, _| {},
        );
        let app = &edited.world.app;
        assert_eq!(edited.chrome.reads(), 10);
        assert_eq!(
            edited.chrome.url(&edited.id).as_deref(),
            Some("https://new.example/")
        );
        chrome_changed(app);
        drain_manual(app, "", &edited.tasks, &edited.waker, &|| true);
        assert!(entry(app, |e| e.verify_url_updates.is_empty()));
        assert_eq!(local_url(app, &edited.id), "https://[bad");
        assert_eq!(
            rejected(app, &edited.id),
            rejected_from("https://[bad", "https://new.example/")
        );

        for (failing, first, after_first, second, chrome_url, reads_after_second) in [
            (
                None,
                "https://new.example",
                "https://new.example/",
                "https://c.example/",
                "https://c.example/",
                Some(10),
            ),
            (
                Some(4),
                "https://new.example",
                "https://new.example/",
                "https://[bad",
                "https://new.example/",
                None,
            ),
            (
                Some(4),
                "https://[bad",
                "https://old.example/",
                "",
                "https://old.example/",
                None,
            ),
        ] {
            let world = crate::tab_lifecycle::tests::World::new(0);
            let app = &world.app;
            let id = bookmark_uuid_for(&format!("sequential {first} {second}"));
            let chrome = Chrome::install(
                &world,
                &roots_json(
                    json!([url_json(&id, "A", "https://old.example/", 2)]),
                    json!([]),
                ),
            );
            chrome.fail_reads(move |n| n >= 1 && failing.is_none_or(|end| n < end));
            chrome.on_apply(|_, flat, ops| gurl_apply(flat, ops));
            first_read(&world);
            update(app, &id, None, Some(first));
            world.pump();
            assert_eq!(chrome.reads(), 4);
            assert_eq!(chrome.url(&id).as_deref(), Some(after_first));
            if second.is_empty() {
                chrome_changed(app);
                world.pump();
                assert!(entry(app, |e| e.verify_url_updates.is_empty()));
                assert_eq!(local_url(app, &id), first);
                assert_eq!(
                    rejected(app, &id),
                    rejected_from(first, "https://old.example/")
                );
                continue;
            }
            update(app, &id, None, Some(second));
            world.pump();
            assert_eq!(chrome.url(&id).as_deref(), Some(chrome_url));
            assert_eq!(local_url(app, &id), second);
            if let Some(reads) = reads_after_second {
                assert_eq!(chrome.reads(), reads);
            } else {
                assert!(rejected(app, &id).is_some());
            }
        }
    }

    #[test]
    fn rejected_urls_never_hide_or_overwrite_newer_chrome_urls() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let id_x = bookmark_uuid_for("rej-concurrent-x");
        let id_y = bookmark_uuid_for("rej-concurrent-y");
        let chrome = Chrome::install(
            &world,
            &roots_json(
                json!([
                    url_json(&id_x, "X", "https://old.example/", 2),
                    url_json(&id_y, "Y", "https://y.example/", 3)
                ]),
                json!([]),
            ),
        );
        let (tasks, waker) = manual_spawner(app);
        app.bridge.lock().bookmark_sync.engines.clear();
        drain_manual(app, "", &tasks, &waker, &|| app.engine_bookmarks_read(""));
        update(app, &id_x, None, Some("https://[bad"));
        drain_manual(app, "", &tasks, &waker, &|| {
            entry(app, |e| e.rejected_urls.contains_key(&id_x))
        });
        world.engine.gate().hold_services(&["ac_bookmarks_tree"]);
        chrome.lock().nodes.get_mut(&id_x).unwrap().url =
            Some("https://chrome-new.example/".to_owned());
        chrome_changed(app);
        wait_held(&world, &tasks, &waker);
        rename(app, &id_y, "Renamed Y");
        release(&world);
        drain_manual(app, "", &tasks, &waker, &|| true);
        assert_eq!(stored(app).get(&id_y).unwrap().title(), "Renamed Y");
        assert_eq!(local_url(app, &id_x), "https://chrome-new.example/");
        assert_eq!(
            chrome.url(&id_x).as_deref(),
            Some("https://chrome-new.example/")
        );
        assert_eq!(chrome.lock().nodes[&id_y].title, "Renamed Y");
        assert!(entry(app, |e| e.rejected_urls.is_empty()));

        let x_json = |title: &str, url: &str| url_json(&id_x, title, url, 2);
        let y_json = |title: &str| url_json(&id_y, title, "https://y.example/", 3);
        let current = Arc::new(tree_from_flat(
            &bar_flat(json!([x_json("X", "https://[bad"), y_json("Y2")])),
            "",
            None,
            10,
        ));
        let fetched = roots_json(
            json!([x_json("X", "https://chrome-new.example/"), y_json("Y1")]),
            json!([]),
        );
        let (next, to_send) = applied(ReadInputs {
            shadow: Some(Arc::new(bar_flat(json!([
                x_json("X", "https://old.example/"),
                y_json("Y1")
            ])))),
            pending_attempt: Some(Arc::new(bar_flat(json!([
                x_json("X", "https://old.example/"),
                y_json("Y2")
            ])))),
            shown_tree: None,
            rejected_urls: HashMap::from([(
                id_x.clone(),
                rejected_from("https://[bad", "https://old.example/").unwrap(),
            )]),
            ..cold_read(fetched.clone(), &current)
        });
        assert!(
            matches!(next.get(&id_x), Some(BookmarkNode::Url { url, .. }) if url == "https://chrome-new.example/")
        );
        assert_eq!(next.get(&id_y).unwrap().title(), "Y2");
        assert!(
            !to_send
                .iter()
                .any(|op| op["id"] == id_x && op.get("u").is_some())
        );
        let mut simulated = flat_from_engine(&fetched, "").unwrap();
        assert_eq!(
            strict_chrome_apply(&mut simulated, &to_send, "")["skipped"],
            0
        );
        assert_eq!(
            simulated.nodes[&id_x].url.as_deref(),
            Some("https://chrome-new.example/")
        );
        assert_eq!(simulated.nodes[&id_y].title, "Y2");

        let node = bookmark_uuid_for("folder-to-url-invalid-inplace");
        let desired = bar_flat(json!([url_json(&node, "Edited Leaf", "https://[bad", 5)]));
        let current = Arc::new(tree_from_flat(&desired, "", None, 10));
        let answer = roots_json(
            json!([{ "id": node, "k": "u", "t": "Valid Chrome Leaf", "u": "https://valid-chrome.example/", "a": 3, "key": "stale-key" }]),
            json!([]),
        );
        let Some(ReadWork::Apply {
            fetched,
            next_tree,
            to_send,
            url_updates,
            ..
        }) = prepare_read_work(ReadInputs {
            shadow: Some(Arc::new(bar_flat(
                json!([{ "id": node, "k": "f", "t": "Old Folder", "a": 2, "key": "stale-key", "c": [] }]),
            ))),
            shown_tree: None,
            ..cold_read(answer, &current)
        })
        else {
            panic!("expected ReadWork::Apply");
        };
        assert!(
            !to_send
                .iter()
                .any(|op| op["op"] == "remove" && op["id"] == node)
        );
        assert!(to_send.iter().any(|op| op["op"] == "update"
            && op["id"] == node
            && op.get("key") == Some(&Value::Null)));
        assert!(
            matches!(next_tree.get(&node), Some(BookmarkNode::Url { sync_key: None, url, .. }) if url == "https://[bad")
        );
        let Some(ReadWork::Apply {
            next_tree,
            to_send,
            verified_rejected,
            ..
        }) = prepare_read_work(ReadInputs {
            shadow: Some(fetched),
            shown_tree: None,
            synced_tree: Some(Arc::clone(&next_tree)),
            verify_url_updates: url_updates,
            ..cold_read(
                roots_json(
                    json!([url_json(
                        &node,
                        "Edited Leaf",
                        "https://valid-chrome.example/",
                        3
                    )]),
                    json!([]),
                ),
                &next_tree,
            )
        })
        else {
            panic!("expected ReadWork::Apply");
        };
        assert!(to_send.is_empty());
        assert!(
            matches!(next_tree.get(&node), Some(BookmarkNode::Url { sync_key: None, url, .. }) if url == "https://[bad")
        );
        assert_eq!(
            verified_rejected.get(&node).cloned(),
            rejected_from("https://[bad", "https://valid-chrome.example/")
        );
    }
}
