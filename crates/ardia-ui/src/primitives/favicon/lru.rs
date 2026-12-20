use std::collections::HashMap;
use std::hash::Hash;

struct LruNode<K, V> {
    key: K,
    value: V,
    bytes: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

pub(crate) struct BoundedLru<K, V> {
    cap: usize,
    max_bytes: usize,
    total_bytes: usize,
    entries: HashMap<K, usize>,
    nodes: Vec<Option<LruNode<K, V>>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
}

impl<K: Eq + Hash + Clone, V> BoundedLru<K, V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self::with_max_bytes(cap, usize::MAX)
    }

    pub(crate) fn with_max_bytes(cap: usize, max_bytes: usize) -> Self {
        Self {
            cap: cap.max(1),
            max_bytes,
            total_bytes: 0,
            entries: HashMap::new(),
            nodes: Vec::new(),
            free: Vec::new(),
            head: None,
            tail: None,
        }
    }

    pub(crate) fn peek<Q>(&self, key: &Q) -> Option<&V>
    where
        K: std::borrow::Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let index = *self.entries.get(key)?;
        self.nodes[index].as_ref().map(|node| &node.value)
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<&V> {
        let index = *self.entries.get(key)?;
        self.move_to_front(index);
        self.nodes[index].as_ref().map(|node| &node.value)
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        let index = self.entries.remove(key)?;
        self.unlink(index);
        let removed = self.nodes[index].take()?;
        self.free.push(index);
        self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        Some(removed.value)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) {
        self.insert_sized(key, value, 0);
    }

    pub(crate) fn insert_evicting(&mut self, key: K, value: V, on_evict: impl FnMut(V)) {
        self.insert_sized_evicting(key, value, 0, on_evict);
    }

    pub(crate) fn insert_sized(&mut self, key: K, value: V, bytes: usize) {
        self.insert_sized_evicting(key, value, bytes, |_| {});
    }

    pub(crate) fn insert_sized_evicting(
        &mut self,
        key: K,
        value: V,
        bytes: usize,
        mut on_evict: impl FnMut(V),
    ) {
        if let Some(previous) = self.remove(&key) {
            on_evict(previous);
        }
        if bytes > self.max_bytes {
            on_evict(value);
            return;
        }
        if self.entries.len() >= self.cap {
            let target_len = self.cap.saturating_sub((self.cap / 4).max(1));
            self.evict_until(target_len, self.max_bytes, &mut on_evict);
        }
        if self.total_bytes > self.max_bytes - bytes {
            let max_kept = self.max_bytes - bytes;
            let target_bytes = (self.max_bytes - self.max_bytes / 4).min(max_kept);
            self.evict_until(self.cap, target_bytes, &mut on_evict);
        }
        let node = LruNode {
            key: key.clone(),
            value,
            bytes,
            prev: None,
            next: self.head,
        };
        let index = match self.free.pop() {
            Some(slot) => {
                self.nodes[slot] = Some(node);
                slot
            }
            None => {
                let slot = self.nodes.len();
                self.nodes.push(Some(node));
                slot
            }
        };
        if let Some(old_head) = self.head {
            if let Some(head_node) = self.nodes[old_head].as_mut() {
                head_node.prev = Some(index);
            }
        } else {
            self.tail = Some(index);
        }
        self.head = Some(index);
        self.entries.insert(key, index);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
    }

    pub(crate) fn trim_to_budget(
        &mut self,
        max_entries: usize,
        max_bytes: usize,
        mut keep: impl FnMut(&K) -> bool,
        mut on_evict: impl FnMut(V),
    ) -> usize {
        let mut evicted = 0usize;
        let mut cursor = self.tail;
        while let Some(index) = cursor {
            if self.entries.len() <= max_entries && self.total_bytes <= max_bytes {
                break;
            }
            let (prev, should_keep) = match self.nodes[index].as_ref() {
                Some(node) => (node.prev, keep(&node.key)),
                None => break,
            };
            cursor = prev;
            if should_keep {
                continue;
            }
            self.unlink(index);
            if let Some(removed) = self.nodes[index].take() {
                self.entries.remove(&removed.key);
                self.free.push(index);
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
                on_evict(removed.value);
                evicted += 1;
            }
        }
        evicted
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.nodes.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
        self.total_bytes = 0;
    }

    fn move_to_front(&mut self, index: usize) {
        if self.head == Some(index) {
            return;
        }
        self.unlink(index);
        if let Some(old_head) = self.head
            && let Some(head_node) = self.nodes[old_head].as_mut()
        {
            head_node.prev = Some(index);
        } else {
            self.tail = Some(index);
        }
        if let Some(node) = self.nodes[index].as_mut() {
            node.prev = None;
            node.next = self.head;
        }
        self.head = Some(index);
    }

    fn unlink(&mut self, index: usize) {
        let (prev, next) = match self.nodes[index].as_ref() {
            Some(node) => (node.prev, node.next),
            None => return,
        };
        match prev {
            Some(prev_idx) => {
                if let Some(prev_node) = self.nodes[prev_idx].as_mut() {
                    prev_node.next = next;
                }
            }
            None => self.head = next,
        }
        match next {
            Some(next_idx) => {
                if let Some(next_node) = self.nodes[next_idx].as_mut() {
                    next_node.prev = prev;
                }
            }
            None => self.tail = prev,
        }
    }

    fn evict_until(
        &mut self,
        target_len: usize,
        target_bytes: usize,
        on_evict: &mut impl FnMut(V),
    ) {
        while self.entries.len() > target_len || self.total_bytes > target_bytes {
            let Some(index) = self.tail else {
                break;
            };
            self.unlink(index);
            let Some(removed) = self.nodes[index].take() else {
                break;
            };
            self.entries.remove(&removed.key);
            self.free.push(index);
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            on_evict(removed.value);
        }
    }
}
