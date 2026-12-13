use super::*;
use ardia_state::bookmarks::BookmarkNode;

use ardia_state::state::BookmarkMap;

pub(super) struct Baseline {
    source: std::sync::Weak<BookmarkMap>,
    nodes: Arc<BookmarkMap>,
}

impl Baseline {
    pub(super) fn capture(state: &BrowserState, previous: Option<&Arc<Self>>) -> Arc<Self> {
        let source = Arc::downgrade(&state.bookmarks);
        if let Some(old) = previous.filter(|old| old.source.ptr_eq(&source)) {
            return Arc::clone(old);
        }
        let nodes = state
            .bookmarks
            .iter()
            .map(|(key, tree)| (key.clone(), Arc::new(tree.node_snapshot())))
            .collect();
        Arc::new(Self {
            source,
            nodes: Arc::new(nodes),
        })
    }

    pub(super) fn view(&self) -> Arc<BookmarkMap> {
        self.source
            .upgrade()
            .unwrap_or_else(|| Arc::clone(&self.nodes))
    }
}

const MAX_BOOKMARK_IDS: usize = 1000;

fn same_bookmark(a: &BookmarkNode, b: &BookmarkNode) -> bool {
    match (a, b) {
        (
            BookmarkNode::Url {
                title: ta,
                parent_id: pa,
                url: ua,
                ..
            },
            BookmarkNode::Url {
                title: tb,
                parent_id: pb,
                url: ub,
                ..
            },
        ) => ta == tb && pa == pb && ua == ub,
        (
            BookmarkNode::Folder {
                title: ta,
                parent_id: pa,
                children: ca,
                ..
            },
            BookmarkNode::Folder {
                title: tb,
                parent_id: pb,
                children: cb,
                ..
            },
        ) => ta == tb && pa == pb && ca == cb,
        _ => false,
    }
}

fn bookmark_owners(state: &BrowserState, key: &str) -> Vec<String> {
    state
        .profile_order
        .iter()
        .filter(|p| !p.is_incognito() && state.engine_profile(p) == key)
        .map(|p| p.to_string())
        .collect()
}

pub fn bookmark_changes(prev: &BrowserState, next: &BrowserState) -> Vec<Value> {
    let mut by_profile: Vec<(String, [Vec<String>; 3])> = Vec::new();
    let mut note = |owners: &[String], bucket: usize, id: &str| {
        for owner in owners {
            let slot = match by_profile.iter().position(|(p, _)| p == owner) {
                Some(at) => at,
                None => {
                    by_profile.push((owner.clone(), Default::default()));
                    by_profile.len() - 1
                }
            };
            by_profile[slot].1[bucket].push(id.to_owned());
        }
    };
    for (key, tree) in next.bookmarks.iter() {
        let before = prev.bookmarks.get(key);
        if before.is_some_and(|b| b.shares_nodes(tree)) {
            continue;
        }
        let owners = bookmark_owners(next, key);
        let loaded_before = before.is_some();
        for node in tree.nodes() {
            match before.and_then(|b| b.get(node.id().as_str())) {
                None if loaded_before => note(&owners, 0, node.id().as_str()),
                None => {}
                Some(was) if !same_bookmark(was, node) => note(&owners, 1, node.id().as_str()),
                Some(_) => {}
            }
        }
        if let Some(before) = before {
            for node in before.nodes() {
                if tree.get(node.id().as_str()).is_none() {
                    note(&owners, 2, node.id().as_str());
                }
            }
        }
    }
    for (key, tree) in prev.bookmarks.iter() {
        if next.bookmarks.contains_key(key) {
            continue;
        }
        let owners = bookmark_owners(prev, key);
        for node in tree.nodes() {
            note(&owners, 2, node.id().as_str());
        }
    }
    let capped =
        |ids: &[String]| -> Vec<String> { ids.iter().take(MAX_BOOKMARK_IDS).cloned().collect() };
    by_profile
        .into_iter()
        .map(|(profile, [added, changed, removed])| {
            json!({
                "profile": profile,
                "count": added.len() + changed.len() + removed.len(),
                "added": capped(&added),
                "changed": capped(&changed),
                "removed": capped(&removed),
            })
        })
        .collect()
}
