use super::*;
use std::collections::{HashMap, HashSet};

impl BookmarkTree {
    pub fn restore_removed(&mut self, removed: &RemovedBookmarks) -> usize {
        let mut by_parent: IndexMap<BookmarkId, Vec<&BookmarkPlace>> = IndexMap::new();
        for place in &removed.places {
            if self.nodes.contains_key(&place.id) {
                continue;
            }
            by_parent
                .entry(place.parent.clone())
                .or_default()
                .push(place);
        }
        by_parent.retain(|parent, _| {
            matches!(self.nodes.get(parent), Some(BookmarkNode::Folder { .. }))
        });
        if by_parent.is_empty() {
            return 0;
        }
        let mut restored = 0;
        self.invalidate_url_index();
        let nodes = std::sync::Arc::make_mut(&mut self.nodes);
        let by_id: HashMap<_, _> = removed
            .nodes
            .iter()
            .rev()
            .map(|node| (node.id(), node))
            .collect();
        for (parent, mut list) in by_parent {
            let Some(BookmarkNode::Folder { children, .. }) = nodes.get(&parent) else {
                continue;
            };
            list.sort_by_key(|p| p.index);
            let staying = children.clone();
            let mut next: Vec<BookmarkId> = Vec::with_capacity(staying.len() + list.len());
            let mut kept = 0;
            for place in &list {
                while next.len() < place.index && kept < staying.len() {
                    next.push(staying[kept].clone());
                    kept += 1;
                }
                next.push(place.id.clone());
            }
            next.extend(staying[kept..].iter().cloned());
            if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(&parent) {
                *children = next;
            }
            let mut stack: Vec<BookmarkId> = list.iter().map(|p| p.id.clone()).collect();
            while let Some(id) = stack.pop() {
                if nodes.contains_key(&id) {
                    continue;
                }
                let Some(&node) = by_id.get(&id) else {
                    continue;
                };
                if let BookmarkNode::Folder { children, .. } = node {
                    stack.extend(children.iter().cloned());
                }
                nodes.insert(id.clone(), node.clone());
                self.pending_engine.insert(id);
                restored += 1;
            }
        }
        restored
    }

    pub fn move_many(
        &mut self,
        ids: &[BookmarkId],
        parent: &BookmarkId,
        index: Option<usize>,
    ) -> Result<usize, BookmarkError> {
        if !self.nodes.contains_key(parent) {
            return Err(BookmarkError::Missing);
        }
        if !self.is_folder(parent.as_str()) {
            return Err(BookmarkError::NotAFolder);
        }
        let mut above: std::collections::HashSet<BookmarkId> =
            self.ancestors(parent.as_str()).into_iter().collect();
        above.insert(parent.clone());
        let mut picked_set = HashSet::new();
        let picked: Vec<_> = ids
            .iter()
            .filter(|id| {
                !above.contains(*id)
                    && self.nodes.get(*id).and_then(BookmarkNode::parent).is_some()
                    && picked_set.insert(*id)
            })
            .collect();
        let moving: Vec<_> = picked
            .into_iter()
            .filter(|id| {
                let mut current = *id;
                for _ in 0..=MAX_BOOKMARK_DEPTH {
                    let Some(parent) = self.nodes.get(current).and_then(BookmarkNode::parent)
                    else {
                        break;
                    };
                    if picked_set.contains(parent) {
                        return false;
                    }
                    current = parent;
                }
                true
            })
            .cloned()
            .collect();
        if moving.is_empty() {
            return Ok(0);
        }
        let moving_set: HashSet<_> = moving.iter().collect();
        let sources: HashSet<_> = moving
            .iter()
            .filter_map(|id| self.nodes.get(id)?.parent().cloned())
            .collect();
        let nodes = self.nodes_mut();
        for source in sources {
            if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(&source) {
                children.retain(|id| !moving_set.contains(id));
            }
        }
        for id in &moving {
            if let Some(node) = nodes.get_mut(id) {
                node.set_parent(parent.clone());
            }
        }
        if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(parent) {
            let at = index.unwrap_or(children.len()).min(children.len());
            children.splice(at..at, moving.iter().cloned());
        }
        Ok(moving.len())
    }
}
