use crate::ids::{BookmarkId, IdGen};
use crate::json;
use crate::model::Millis;
use crate::omnibox::suggest::PageRow;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
mod batch;

pub const BAR_ROOT: &str = "bar";
pub const OTHER_ROOT: &str = "other";
pub const MAX_BOOKMARK_DEPTH: usize = 64;
pub const UNTITLED_FOLDER: &str = "Untitled Folder";
pub const LEGACY_BOOKMARK_SEED: &str = "netnyahoo-bookmark:";

pub fn is_bookmark_uuid(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    if bytes[8] != b'-' || bytes[13] != b'-' || bytes[18] != b'-' || bytes[23] != b'-' {
        return false;
    }
    bytes.iter().enumerate().all(|(i, b)| {
        matches!(i, 8 | 13 | 18 | 23) || b.is_ascii_digit() || (b'a'..=b'f').contains(b)
    })
}

fn uuid_from(words: [u32; 4]) -> String {
    let hex: String = words.iter().map(|w| format!("{w:08x}")).collect();
    let nibble = u8::from_str_radix(&hex[16..17], 16).unwrap_or(0);
    let v = format!("{:x}", (nibble & 0x3) | 0x8);
    format!(
        "{}-{}-4{}-{}{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        v,
        &hex[17..20],
        &hex[20..32]
    )
}

pub fn bookmark_uuid_for(id: &str) -> String {
    if is_bookmark_uuid(id) {
        return id.to_owned();
    }
    let text = format!("{LEGACY_BOOKMARK_SEED}{id}");
    let (mut h1, mut h2, mut h3, mut h4): (u32, u32, u32, u32) =
        (1779033703, 3144134277, 1013904242, 2773480762);
    for k in text.encode_utf16() {
        let k = u32::from(k);
        h1 = h2 ^ (h1 ^ k).wrapping_mul(597399067);
        h2 = h3 ^ (h2 ^ k).wrapping_mul(2869860233);
        h3 = h4 ^ (h3 ^ k).wrapping_mul(951274213);
        h4 = h1 ^ (h4 ^ k).wrapping_mul(2716044179);
    }
    h1 = (h3 ^ (h1 >> 18)).wrapping_mul(597399067);
    h2 = (h4 ^ (h2 >> 22)).wrapping_mul(2869860233);
    h3 = (h1 ^ (h3 >> 17)).wrapping_mul(951274213);
    h4 = (h2 ^ (h4 >> 19)).wrapping_mul(2716044179);
    h1 ^= h2 ^ h3 ^ h4;
    h2 ^= h1;
    h3 ^= h1;
    h4 ^= h1;
    uuid_from([h1, h2, h3, h4])
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum BookmarkNode {
    #[serde(rename_all = "camelCase")]
    Url {
        id: BookmarkId,
        parent_id: BookmarkId,
        #[serde(default, deserialize_with = "json::lenient")]
        title: String,
        url: String,
        #[serde(default, deserialize_with = "json::lenient")]
        favicon: Option<String>,
        #[serde(default, deserialize_with = "json::millis")]
        added_at: Millis,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "json::lenient"
        )]
        sync_key: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Folder {
        id: BookmarkId,
        #[serde(default, deserialize_with = "json::lenient")]
        parent_id: Option<BookmarkId>,
        #[serde(default, deserialize_with = "json::lenient")]
        title: String,
        #[serde(default, deserialize_with = "json::lenient")]
        children: Vec<BookmarkId>,
        #[serde(default, deserialize_with = "json::millis")]
        added_at: Millis,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "json::lenient"
        )]
        sync_key: Option<String>,
    },
}

impl BookmarkNode {
    pub fn id(&self) -> &BookmarkId {
        match self {
            BookmarkNode::Url { id, .. } | BookmarkNode::Folder { id, .. } => id,
        }
    }

    pub fn parent(&self) -> Option<&BookmarkId> {
        match self {
            BookmarkNode::Url { parent_id, .. } => Some(parent_id),
            BookmarkNode::Folder { parent_id, .. } => parent_id.as_ref(),
        }
    }

    pub fn title(&self) -> &str {
        match self {
            BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. } => title,
        }
    }

    pub fn label(&self) -> &str {
        match self {
            BookmarkNode::Url { title, url, .. } if title.trim().is_empty() => url,
            BookmarkNode::Folder { title, .. } if title.trim().is_empty() => UNTITLED_FOLDER,
            BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. } => title,
        }
    }

    fn set_parent(&mut self, parent: BookmarkId) {
        match self {
            BookmarkNode::Url { parent_id, .. } => *parent_id = parent,
            BookmarkNode::Folder { parent_id, .. } => *parent_id = Some(parent),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BookmarkError {
    #[error("no bookmark or folder has that id")]
    Missing,
    #[error("that bookmark can't hold children")]
    NotAFolder,
    #[error("a folder can't move inside itself")]
    Cycle,
    #[error("the bookmarks bar and other bookmarks can't be removed or moved")]
    Root,
}

#[derive(Clone)]
pub struct BookmarkTree {
    pub engine_profile: String,
    nodes: std::sync::Arc<IndexMap<BookmarkId, BookmarkNode>>,
    url_index: std::sync::Arc<std::sync::OnceLock<std::collections::HashMap<String, usize>>>,
    pending_engine: std::collections::HashSet<BookmarkId>,
    pending_engine_keys: std::collections::HashSet<BookmarkId>,
}

impl std::fmt::Debug for BookmarkTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BookmarkTree")
            .field("engine_profile", &self.engine_profile)
            .field("nodes", &self.nodes)
            .field("pending_engine", &self.pending_engine)
            .field("pending_engine_keys", &self.pending_engine_keys)
            .finish()
    }
}

impl PartialEq for BookmarkTree {
    fn eq(&self, other: &Self) -> bool {
        self.engine_profile == other.engine_profile
            && (std::sync::Arc::ptr_eq(&self.nodes, &other.nodes) || self.nodes == other.nodes)
    }
}

fn root_id(root: &str, engine_profile: &str) -> BookmarkId {
    let profile = if engine_profile.is_empty() {
        crate::ids::DEFAULT_PROFILE_ID
    } else {
        engine_profile
    };
    BookmarkId::new(format!("{root}@{profile}"))
}

impl BookmarkTree {
    pub fn new(engine_profile: &str, now: Millis) -> Self {
        let mut tree = BookmarkTree {
            engine_profile: engine_profile.to_owned(),
            nodes: std::sync::Arc::new(IndexMap::new()),
            url_index: std::sync::Arc::new(std::sync::OnceLock::new()),
            pending_engine: std::collections::HashSet::new(),
            pending_engine_keys: std::collections::HashSet::new(),
        };
        tree.ensure_roots(now);
        tree
    }

    pub fn from_nodes(engine_profile: &str, nodes: Vec<BookmarkNode>, now: Millis) -> Self {
        let mut tree = BookmarkTree {
            engine_profile: engine_profile.to_owned(),
            nodes: std::sync::Arc::new(nodes.into_iter().map(|n| (n.id().clone(), n)).collect()),
            url_index: std::sync::Arc::new(std::sync::OnceLock::new()),
            pending_engine: std::collections::HashSet::new(),
            pending_engine_keys: std::collections::HashSet::new(),
        };
        tree.ensure_roots(now);
        tree.repair();
        tree
    }

    pub fn from_nodes_with_pending(
        engine_profile: &str,
        nodes: Vec<BookmarkNode>,
        pending_engine: std::collections::HashSet<BookmarkId>,
        now: Millis,
    ) -> Self {
        let mut tree = BookmarkTree {
            engine_profile: engine_profile.to_owned(),
            nodes: std::sync::Arc::new(nodes.into_iter().map(|n| (n.id().clone(), n)).collect()),
            url_index: std::sync::Arc::new(std::sync::OnceLock::new()),
            pending_engine,
            pending_engine_keys: std::collections::HashSet::new(),
        };
        tree.ensure_roots(now);
        tree.repair();
        tree
    }

    pub fn pending_engine(&self) -> &std::collections::HashSet<BookmarkId> {
        &self.pending_engine
    }

    pub fn pending_engine_keys(&self) -> &std::collections::HashSet<BookmarkId> {
        &self.pending_engine_keys
    }

    pub fn with_pending_engine_keys(mut self, keys: impl IntoIterator<Item = BookmarkId>) -> Self {
        self.pending_engine_keys = keys
            .into_iter()
            .filter(|id| !self.is_root(id.as_str()) && self.nodes.contains_key(id))
            .collect();
        self
    }

    pub fn is_pending_engine(&self, id: &str) -> bool {
        self.pending_engine.contains(id)
    }

    pub fn mark_pending_engine(&mut self, id: BookmarkId) {
        if !self.is_root(id.as_str()) && self.nodes.contains_key(&id) {
            self.pending_engine.insert(id);
        }
    }

    pub fn without_pending_engine(&self, mut predicate: impl FnMut(&BookmarkId) -> bool) -> Self {
        let pending_engine = self
            .pending_engine
            .iter()
            .filter(|id| !predicate(id))
            .cloned()
            .collect();
        BookmarkTree {
            engine_profile: self.engine_profile.clone(),
            nodes: std::sync::Arc::clone(&self.nodes),
            url_index: std::sync::Arc::clone(&self.url_index),
            pending_engine,
            pending_engine_keys: self.pending_engine_keys.clone(),
        }
    }

    fn invalidate_url_index(&mut self) {
        if let Some(lock) = std::sync::Arc::get_mut(&mut self.url_index) {
            lock.take();
        } else {
            self.url_index = std::sync::Arc::new(std::sync::OnceLock::new());
        }
    }

    fn nodes_mut(&mut self) -> &mut IndexMap<BookmarkId, BookmarkNode> {
        self.invalidate_url_index();
        std::sync::Arc::make_mut(&mut self.nodes)
    }

    fn ensure_roots(&mut self, now: Millis) {
        let bar_id = root_id(BAR_ROOT, &self.engine_profile);
        let other_id = root_id(OTHER_ROOT, &self.engine_profile);
        let nodes = self.nodes_mut();
        for (id, title) in [(bar_id, "Bookmarks Bar"), (other_id, "Other Bookmarks")] {
            let stored = nodes.entry(id.clone()).or_insert(BookmarkNode::Folder {
                id,
                parent_id: None,
                title: title.into(),
                children: Vec::new(),
                added_at: now,
                sync_key: None,
            });
            if let BookmarkNode::Folder { parent_id, .. } = stored {
                *parent_id = None;
            }
        }
    }

    fn repair(&mut self) {
        let mut cut: Vec<BookmarkId> = Vec::new();
        let mut walked: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::with_capacity(self.nodes.len());
        for (walk, start) in self.nodes.keys().enumerate() {
            let mut at = Some(start);
            while let Some(id) = at {
                if let Some(&seen) = walked.get(id.as_str()) {
                    if seen == walk {
                        cut.push(id.clone());
                    }
                    break;
                }
                walked.insert(id.as_str(), walk);
                at = self.nodes.get(id).and_then(BookmarkNode::parent);
            }
        }
        let home = [self.other(), self.bar()].into_iter().find(|root| {
            matches!(
                self.nodes.get(root),
                Some(BookmarkNode::Folder {
                    parent_id: None,
                    ..
                })
            )
        });
        if let Some(home) = home.filter(|_| !cut.is_empty()) {
            let nodes = self.nodes_mut();
            for id in &cut {
                if let Some(node) = nodes.get_mut(id) {
                    node.set_parent(home.clone());
                }
            }
            if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(&home) {
                children.extend(cut);
            }
        }
        let mut fixes: Vec<(BookmarkId, Vec<BookmarkId>)> = Vec::new();
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for (id, node) in self.nodes.iter() {
            let BookmarkNode::Folder { children, .. } = node else {
                continue;
            };
            let parents_ok = children
                .iter()
                .all(|c| self.nodes.get(c).is_some_and(|n| n.parent() == Some(id)));
            let unique_ok = if !parents_ok {
                false
            } else if children.len() <= 16 {
                !children
                    .iter()
                    .enumerate()
                    .any(|(i, c)| children[..i].contains(c))
            } else {
                seen.clear();
                children.iter().all(|c| seen.insert(c.as_str()))
            };
            if parents_ok && unique_ok {
                continue;
            }
            let mut kept: std::collections::HashSet<&str> = std::collections::HashSet::new();
            let unique: Vec<BookmarkId> = children
                .iter()
                .filter(|c| {
                    self.nodes.get(*c).is_some_and(|n| n.parent() == Some(id))
                        && kept.insert(c.as_str())
                })
                .cloned()
                .collect();
            fixes.push((id.clone(), unique));
        }
        if !fixes.is_empty() {
            let nodes = self.nodes_mut();
            for (id, unique) in fixes {
                if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(&id) {
                    *children = unique;
                }
            }
        }
        if !self.pending_engine.is_empty() {
            let bar = self.bar();
            let other = self.other();
            self.pending_engine
                .retain(|id| *id != bar && *id != other && self.nodes.contains_key(id));
        }
    }

    pub fn bar(&self) -> BookmarkId {
        root_id(BAR_ROOT, &self.engine_profile)
    }

    pub fn other(&self) -> BookmarkId {
        root_id(OTHER_ROOT, &self.engine_profile)
    }

    pub fn get(&self, id: &str) -> Option<&BookmarkNode> {
        self.nodes.get(id)
    }

    pub fn node_snapshot(&self) -> Self {
        Self {
            engine_profile: self.engine_profile.clone(),
            nodes: self.nodes.clone(),
            url_index: Default::default(),
            pending_engine: Default::default(),
            pending_engine_keys: Default::default(),
        }
    }

    pub fn shares_nodes(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.nodes, &other.nodes)
    }

    pub fn nodes(&self) -> impl Iterator<Item = &BookmarkNode> {
        self.nodes.values()
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 2
    }

    pub fn children(&self, folder: &str) -> &[BookmarkId] {
        match self.nodes.get(folder) {
            Some(BookmarkNode::Folder { children, .. }) => children,
            _ => &[],
        }
    }

    fn is_root(&self, id: &str) -> bool {
        id == self.bar().as_str() || id == self.other().as_str()
    }

    fn insert_child(
        &mut self,
        parent: &BookmarkId,
        index: Option<usize>,
        node: BookmarkNode,
    ) -> Result<BookmarkId, BookmarkError> {
        match self.nodes.get(parent) {
            Some(BookmarkNode::Folder { .. }) => {}
            Some(_) => return Err(BookmarkError::NotAFolder),
            None => return Err(BookmarkError::Missing),
        }
        let id = node.id().clone();
        let nodes = self.nodes_mut();
        if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(parent) {
            let at = index.unwrap_or(children.len()).min(children.len());
            children.insert(at, id.clone());
        }
        nodes.insert(id.clone(), node);
        self.pending_engine.insert(id.clone());
        Ok(id)
    }

    fn next_uuid(&self, ids: &IdGen, prefix: &str) -> BookmarkId {
        loop {
            let id = BookmarkId::from(bookmark_uuid_for(&ids.next(prefix)));
            if !self.nodes.contains_key(&id) {
                return id;
            }
        }
    }

    pub fn add_url(
        &mut self,
        ids: &IdGen,
        parent: &BookmarkId,
        index: Option<usize>,
        title: &str,
        url: &str,
        now: Millis,
    ) -> Result<BookmarkId, BookmarkError> {
        let id = self.next_uuid(ids, "bm");
        self.insert_child(
            parent,
            index,
            BookmarkNode::Url {
                id,
                parent_id: parent.clone(),
                title: title.into(),
                url: url.into(),
                favicon: None,
                added_at: now,
                sync_key: None,
            },
        )
    }

    pub fn add_folder(
        &mut self,
        ids: &IdGen,
        parent: &BookmarkId,
        index: Option<usize>,
        title: &str,
        now: Millis,
    ) -> Result<BookmarkId, BookmarkError> {
        let id = self.next_uuid(ids, "bf");
        self.insert_child(
            parent,
            index,
            BookmarkNode::Folder {
                id,
                parent_id: Some(parent.clone()),
                title: title.into(),
                children: Vec::new(),
                added_at: now,
                sync_key: None,
            },
        )
    }

    pub fn rename(&mut self, id: &str, new_title: &str) -> Result<(), BookmarkError> {
        if !self.nodes.contains_key(id) {
            return Err(BookmarkError::Missing);
        }
        let nodes = self.nodes_mut();
        match nodes.get_mut(id) {
            Some(BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. }) => {
                *title = new_title.to_owned();
                Ok(())
            }
            None => Err(BookmarkError::Missing),
        }
    }

    fn detach(&mut self, id: &str) {
        let parent = self.nodes.get(id).and_then(|n| n.parent().cloned());
        if let Some(parent) = parent {
            let nodes = self.nodes_mut();
            if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(&parent) {
                children.retain(|c| c != id);
            }
        }
    }

    pub fn remove(&mut self, id: &str) -> Result<usize, BookmarkError> {
        if self.is_root(id) {
            return Err(BookmarkError::Root);
        }
        let has_children = match self.nodes.get(id) {
            Some(BookmarkNode::Folder { children, .. }) => !children.is_empty(),
            Some(BookmarkNode::Url { .. }) => false,
            None => return Err(BookmarkError::Missing),
        };
        self.detach(id);
        if !has_children {
            self.pending_engine.remove(id);
            self.pending_engine_keys.remove(id);
            let removed = usize::from(self.nodes_mut().shift_remove(id).is_some());
            return Ok(removed);
        }
        let mut to_remove: std::collections::HashSet<BookmarkId> = std::collections::HashSet::new();
        let mut stack = vec![BookmarkId::new(id)];
        while let Some(at) = stack.pop() {
            if let Some(node) = self.nodes.get(&at)
                && to_remove.insert(at)
                && let BookmarkNode::Folder { children, .. } = node
            {
                stack.extend(children.iter().cloned());
            }
        }
        for gone in &to_remove {
            self.pending_engine.remove(gone);
            self.pending_engine_keys.remove(gone);
        }
        let removed = to_remove.len();
        self.nodes_mut().retain(|k, _| !to_remove.contains(k));
        Ok(removed)
    }

    fn ancestor_ids(&self, id: &str) -> impl Iterator<Item = &BookmarkId> {
        let mut seen = std::collections::HashSet::new();
        std::iter::successors(self.get(id).and_then(BookmarkNode::parent), |parent| {
            self.nodes.get(*parent).and_then(BookmarkNode::parent)
        })
        .take(self.nodes.len())
        .take_while(move |parent| seen.insert(*parent))
    }

    pub fn ancestors(&self, id: &str) -> Vec<BookmarkId> {
        self.ancestor_ids(id).cloned().collect()
    }

    pub fn move_node(
        &mut self,
        id: &str,
        parent: &BookmarkId,
        index: Option<usize>,
    ) -> Result<(), BookmarkError> {
        if self.is_root(id) {
            return Err(BookmarkError::Root);
        }
        if !self.nodes.contains_key(id) {
            return Err(BookmarkError::Missing);
        }
        if parent.as_str() == id {
            return Err(BookmarkError::Cycle);
        }
        if !matches!(self.nodes.get(parent), Some(BookmarkNode::Folder { .. })) {
            return Err(BookmarkError::NotAFolder);
        }
        if self.ancestor_ids(parent.as_str()).any(|a| a == id) {
            return Err(BookmarkError::Cycle);
        }
        self.detach(id);
        let nodes = self.nodes_mut();
        if let Some(node) = nodes.get_mut(id) {
            node.set_parent(parent.clone());
        }
        if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(parent) {
            let at = index.unwrap_or(children.len()).min(children.len());
            children.insert(at, BookmarkId::new(id));
        }
        Ok(())
    }

    pub fn find_url(&self, url: &str) -> Option<&BookmarkNode> {
        let index = self.url_index.get_or_init(|| {
            let mut map = std::collections::HashMap::with_capacity(self.nodes.len());
            for (i, node) in self.nodes.values().enumerate() {
                if let BookmarkNode::Url { url, .. } = node
                    && !map.contains_key(url.as_str())
                {
                    map.insert(url.clone(), i);
                }
            }
            map
        });
        index
            .get(url)
            .and_then(|&i| self.nodes.get_index(i).map(|(_, n)| n))
    }

    pub fn rows(&self) -> impl Iterator<Item = PageRow<'_>> {
        self.nodes.values().filter_map(|n| match n {
            BookmarkNode::Url {
                url,
                title,
                favicon,
                ..
            } => Some(PageRow {
                url,
                title: title.trim(),
                favicon: favicon.as_deref(),
                visits: 0,
                last_visit: 0,
            }),
            BookmarkNode::Folder { .. } => None,
        })
    }

    pub fn import(
        &mut self,
        ids: &IdGen,
        parent: &BookmarkId,
        imported: &ardia_import_core::BookmarkNode,
        now: Millis,
    ) -> Result<usize, BookmarkError> {
        let mut added = 0;
        let mut stack: Vec<(BookmarkId, &ardia_import_core::BookmarkNode, usize)> = imported
            .children
            .iter()
            .flatten()
            .rev()
            .map(|c| (parent.clone(), c, 0))
            .collect();
        while let Some((into, node, depth)) = stack.pop() {
            let at = |ms: Option<f64>| ms.filter(|v| v.is_finite()).map_or(now, |v| v as Millis);
            match node.node_type {
                ardia_import_core::NodeType::Url => {
                    if let Some(url) = node
                        .url
                        .as_deref()
                        .filter(|u| !crate::omnibox::url::is_javascript_url(u))
                    {
                        self.add_url(ids, &into, None, &node.title, url, at(node.date_added))?;
                        added += 1;
                    }
                }
                ardia_import_core::NodeType::Folder => {
                    if depth >= MAX_BOOKMARK_DEPTH {
                        continue;
                    }
                    let folder =
                        self.add_folder(ids, &into, None, &node.title, at(node.date_added))?;
                    added += 1;
                    stack.extend(
                        node.children
                            .iter()
                            .flatten()
                            .rev()
                            .map(|c| (folder.clone(), c, depth + 1)),
                    );
                }
            }
        }
        Ok(added)
    }

    pub fn to_value(&self) -> Value {
        Value::Array(
            self.nodes
                .values()
                .map(|n| serde_json::to_value(n).unwrap_or(Value::Null))
                .collect(),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkPlace {
    pub id: BookmarkId,
    pub parent: BookmarkId,
    pub index: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemovedBookmarks {
    pub nodes: Vec<BookmarkNode>,
    pub places: Vec<BookmarkPlace>,
    pub looks: Vec<(BookmarkId, crate::groups::FolderLook)>,
}

impl BookmarkTree {
    pub fn is_folder(&self, id: &str) -> bool {
        matches!(self.nodes.get(id), Some(BookmarkNode::Folder { .. }))
    }

    pub fn depth_of(&self, id: &str) -> usize {
        self.ancestor_ids(id).count()
    }

    pub fn height_of(&self, id: &str) -> usize {
        let mut deepest = 0;
        let mut stack = vec![(BookmarkId::new(id), 0usize)];
        while let Some((at, depth)) = stack.pop() {
            deepest = deepest.max(depth);
            if depth > MAX_BOOKMARK_DEPTH {
                break;
            }
            if let Some(BookmarkNode::Folder { children, .. }) = self.nodes.get(&at) {
                stack.extend(children.iter().map(|c| (c.clone(), depth + 1)));
            }
        }
        deepest
    }

    pub fn set_url(&mut self, id: &str, new_url: &str) -> Result<(), BookmarkError> {
        match self.nodes.get(id) {
            Some(BookmarkNode::Url { .. }) => {}
            Some(BookmarkNode::Folder { .. }) => return Err(BookmarkError::NotAFolder),
            None => return Err(BookmarkError::Missing),
        }
        let nodes = self.nodes_mut();
        if let Some(BookmarkNode::Url { url, .. }) = nodes.get_mut(id) {
            *url = new_url.to_owned();
        }
        Ok(())
    }

    fn removable_tops(&self, ids: &[BookmarkId]) -> Vec<BookmarkId> {
        let removable: std::collections::HashSet<&BookmarkId> = ids
            .iter()
            .filter(|id| self.nodes.get(*id).and_then(BookmarkNode::parent).is_some())
            .collect();
        let mut tops: Vec<BookmarkId> = Vec::new();
        for id in ids {
            if removable.contains(id)
                && !tops.contains(id)
                && !self
                    .ancestor_ids(id.as_str())
                    .any(|a| removable.contains(a))
            {
                tops.push(id.clone());
            }
        }
        tops
    }

    pub fn removal_of(&self, ids: &[BookmarkId]) -> RemovedBookmarks {
        let mut removed = RemovedBookmarks::default();
        for id in self.removable_tops(ids) {
            let Some(parent) = self.nodes.get(&id).and_then(BookmarkNode::parent).cloned() else {
                continue;
            };
            let index = self
                .children(parent.as_str())
                .iter()
                .position(|c| c == &id)
                .unwrap_or(0);
            removed.places.push(BookmarkPlace {
                id: id.clone(),
                parent,
                index,
            });
            let mut stack = vec![id];
            while let Some(at) = stack.pop() {
                if let Some(node) = self.nodes.get(&at) {
                    if let BookmarkNode::Folder { children, .. } = node {
                        stack.extend(children.iter().cloned());
                    }
                    removed.nodes.push(node.clone());
                }
            }
        }
        removed
    }

    pub fn remove_many(&mut self, ids: &[BookmarkId]) -> usize {
        let tops = self.removable_tops(ids);
        if tops.is_empty() {
            return 0;
        }
        if tops.len() == 1 {
            return self.remove(tops[0].as_str()).unwrap_or(0);
        }
        let top_set: std::collections::HashSet<&BookmarkId> = tops.iter().collect();
        let mut parents: std::collections::HashSet<BookmarkId> = std::collections::HashSet::new();
        for id in &tops {
            if let Some(parent) = self.nodes.get(id).and_then(BookmarkNode::parent) {
                parents.insert(parent.clone());
            }
        }
        let mut to_remove: std::collections::HashSet<BookmarkId> = std::collections::HashSet::new();
        let mut stack: Vec<BookmarkId> = tops.clone();
        while let Some(at) = stack.pop() {
            if let Some(node) = self.nodes.get(&at)
                && to_remove.insert(at)
                && let BookmarkNode::Folder { children, .. } = node
            {
                stack.extend(children.iter().cloned());
            }
        }
        for gone in &to_remove {
            self.pending_engine.remove(gone);
            self.pending_engine_keys.remove(gone);
        }
        let removed = to_remove.len();
        let nodes = self.nodes_mut();
        for parent in &parents {
            if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(parent) {
                children.retain(|c| !top_set.contains(c));
            }
        }
        nodes.retain(|k, _| !to_remove.contains(k));
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree() -> BookmarkTree {
        let nodes: Vec<BookmarkNode> = serde_json::from_value(json!([
            {"kind": "folder", "id": "bar@default", "parentId": null, "title": "Bookmarks Bar", "children": ["a", "b", "ghost"], "addedAt": 1795525598667u64},
            {"kind": "url", "id": "a", "parentId": "bar@default", "title": "A", "url": "https://a.example/", "favicon": null, "addedAt": 1},
            {"kind": "folder", "id": "b", "parentId": "bar@default", "title": "B", "children": ["c"], "addedAt": 2},
            {"kind": "url", "id": "c", "parentId": "b", "title": "C", "url": "https://c.example/", "favicon": null, "addedAt": 3}
        ]))
        .unwrap();
        BookmarkTree::from_nodes("", nodes, 0)
    }

    #[test]
    fn cache_rows_round_trip_and_dangling_children_are_dropped() {
        let t = tree();
        assert_eq!(
            t.children("bar@default")
                .iter()
                .map(BookmarkId::as_str)
                .collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert!(t.get("other@default").is_some());
        let value = t.to_value();
        let back: Vec<BookmarkNode> = serde_json::from_value(value).unwrap();
        assert_eq!(back.len(), t.len());
        assert_eq!(t.rows().count(), 2);
    }

    #[test]
    fn stored_parent_cycles_are_cut_into_a_root_folder() {
        let load =
            |rows: Value| BookmarkTree::from_nodes("", serde_json::from_value(rows).unwrap(), 0);
        let folder = |id: &str, parent: &str, kids: &[&str]| json!({"kind": "folder", "id": id, "parentId": parent, "title": id, "children": kids, "addedAt": 1});
        let t = load(json!([
            folder("bar@default", "a", &[]),
            folder("a", "b", &["b"]),
            folder("b", "a", &["a"])
        ]));
        assert_eq!(t.children("other@default"), &[BookmarkId::new("a")]);
        assert_eq!(t.get("bar@default").and_then(BookmarkNode::parent), None);
        let t = load(json!([
            {"kind": "url", "id": "other@default", "parentId": "a", "title": "O", "url": "https://o.example/", "favicon": null, "addedAt": 1},
            folder("a", "b", &["b", "other@default"]),
            folder("b", "a", &["a"])
        ]));
        assert_eq!(t.children("bar@default"), &[BookmarkId::new("a")]);
    }

    #[test]
    fn moves_refuse_cycles_and_roots() {
        let mut t = tree();
        assert_eq!(
            t.move_node("b", &BookmarkId::new("c"), None),
            Err(BookmarkError::NotAFolder)
        );
        assert_eq!(
            t.move_node("b", &BookmarkId::new("b"), None),
            Err(BookmarkError::Cycle)
        );
        assert_eq!(
            t.move_node("bar@default", &t.other(), None),
            Err(BookmarkError::Root)
        );
        let other = t.other();
        t.move_node("a", &other, Some(0)).unwrap();
        assert_eq!(t.children("other@default"), &[BookmarkId::new("a")]);
        assert_eq!(t.get("a").unwrap().parent(), Some(&other));
        assert_eq!(t.remove("b"), Ok(2));
        assert_eq!(t.remove("bar@default"), Err(BookmarkError::Root));
        assert_eq!(t.remove("zzz"), Err(BookmarkError::Missing));
    }

    #[test]
    fn moves_respect_ancestors_beyond_the_depth_limit() {
        let mut tree = BookmarkTree::new("", 0);
        let ids = IdGen::with_launch("deep");
        let bar = tree.bar();
        let top = tree.add_folder(&ids, &bar, None, "Top", 0).unwrap();
        let mut deepest = top.clone();
        for _ in 0..MAX_BOOKMARK_DEPTH + 2 {
            deepest = tree.add_folder(&ids, &deepest, None, "Child", 0).unwrap();
        }
        let before = tree.clone();
        assert_eq!(
            tree.move_node(top.as_str(), &deepest, None),
            Err(BookmarkError::Cycle)
        );
        assert_eq!(
            tree.move_many(std::slice::from_ref(&top), &deepest, None),
            Ok(0)
        );
        assert_eq!(tree, before);
        assert_eq!(tree.ancestors(deepest.as_str()).last(), Some(&bar));
        assert_eq!(tree.move_many(&[top, deepest], &tree.other(), None), Ok(1));
    }

    #[test]
    fn adds_and_imports_into_folders() {
        let mut t = tree();
        let ids = IdGen::with_launch("t");
        let bar = t.bar();
        let folder = t.add_folder(&ids, &bar, Some(0), "New", 5).unwrap();
        let link = t
            .add_url(&ids, &folder, None, "Rust", "https://rust-lang.org/", 6)
            .unwrap();
        assert_eq!(t.children(folder.as_str()), &[link]);
        assert_eq!(
            t.add_url(&ids, &BookmarkId::new("a"), None, "x", "y", 0),
            Err(BookmarkError::NotAFolder)
        );
        let imported = ardia_import_core::BookmarkNode::folder(
            "Imported",
            vec![
                ardia_import_core::BookmarkNode::link("One", "https://one.example/", Some(1000.0)),
                ardia_import_core::BookmarkNode::link("Evil", "javascript:alert(1)", None),
                ardia_import_core::BookmarkNode::folder(
                    "Sub",
                    vec![ardia_import_core::BookmarkNode::link(
                        "Two",
                        "https://two.example/",
                        None,
                    )],
                    None,
                ),
            ],
            None,
        );
        let other = t.other();
        assert_eq!(t.import(&ids, &other, &imported, 9), Ok(3));
        assert!(t.find_url("https://two.example/").is_some());
        assert!(t.find_url("javascript:alert(1)").is_none());
        t.rename("a", "Renamed").unwrap();
        assert_eq!(t.get("a").unwrap().title(), "Renamed");
    }

    #[test]
    fn untitled_nodes_keep_a_readable_label() {
        let mut t = BookmarkTree::new("", 1);
        let ids = IdGen::with_launch("label-check");
        let bar = t.bar();
        let link = t
            .add_url(&ids, &bar, None, "  ", "https://solo.example/", 0)
            .unwrap();
        let folder = t.add_folder(&ids, &bar, None, "", 0).unwrap();
        let named = t
            .add_url(&ids, &bar, None, "Named", "https://named.example/", 0)
            .unwrap();
        assert_eq!(
            t.get(link.as_str()).unwrap().label(),
            "https://solo.example/"
        );
        assert_eq!(t.get(folder.as_str()).unwrap().label(), UNTITLED_FOLDER);
        assert_eq!(t.get(named.as_str()).unwrap().label(), "Named");
        let row = t
            .rows()
            .find(|row| row.url == "https://solo.example/")
            .unwrap();
        assert_eq!(row.title, "");
        t.rename(named.as_str(), "").unwrap();
        assert_eq!(t.get(named.as_str()).unwrap().title(), "");
    }

    #[test]
    fn newly_created_bookmarks_and_folders_use_lowercase_uuids() {
        let mut t = BookmarkTree::new("", 1);
        let ids = IdGen::with_launch("uuid-check");
        let bar = t.bar();
        let folder = t.add_folder(&ids, &bar, None, "Work", 2).unwrap();
        let link = t
            .add_url(&ids, &folder, None, "Docs", "https://docs.example/", 3)
            .unwrap();
        assert!(is_bookmark_uuid(folder.as_str()));
        assert!(is_bookmark_uuid(link.as_str()));
        assert_ne!(folder, link);
        assert_eq!(
            bookmark_uuid_for("bm-1"),
            "de8f26f1-cf94-4896-bcf5-f260fa6f106a"
        );
    }

    #[test]
    fn without_pending_engine_shares_nodes_arc_and_clears_matching_ids() {
        let mut t = BookmarkTree::new("", 1);
        let ids = IdGen::with_launch("pending-share");
        let bar = t.bar();
        let a = t
            .add_url(&ids, &bar, None, "A", "https://a.example/", 2)
            .unwrap();
        let b = t
            .add_url(&ids, &bar, None, "B", "https://b.example/", 3)
            .unwrap();
        assert!(t.is_pending_engine(a.as_str()));
        assert!(t.is_pending_engine(b.as_str()));
        let cleaned = t.without_pending_engine(|id| id == &a);
        assert!(std::sync::Arc::ptr_eq(&t.nodes, &cleaned.nodes));
        assert_eq!(t, cleaned);
        assert!(!cleaned.is_pending_engine(a.as_str()));
        assert!(cleaned.is_pending_engine(b.as_str()));
        assert!(t.is_pending_engine(a.as_str()));

        let mut shared = cleaned.clone();
        let removed = RemovedBookmarks {
            nodes: vec![BookmarkNode::Url {
                id: BookmarkId::new("missing-restore"),
                parent_id: BookmarkId::new("gone-folder"),
                title: "Gone".into(),
                url: "https://gone.example/".into(),
                favicon: None,
                added_at: 4,
                sync_key: None,
            }],
            places: vec![BookmarkPlace {
                id: BookmarkId::new("missing-restore"),
                parent: BookmarkId::new("gone-folder"),
                index: 0,
            }],
            looks: Vec::new(),
        };
        assert_eq!(shared.restore_removed(&removed), 0);
        assert!(std::sync::Arc::ptr_eq(&shared.nodes, &cleaned.nodes));
    }
}
