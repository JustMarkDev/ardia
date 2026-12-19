use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Debug)]
pub(super) struct Descending(pub f64);

impl PartialEq for Descending {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Descending {}

impl PartialOrd for Descending {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Descending {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.total_cmp(&self.0)
    }
}

struct Entry<K, V>(K, V);

impl<K: Ord, V> PartialEq for Entry<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<K: Ord, V> Eq for Entry<K, V> {}

impl<K: Ord, V> PartialOrd for Entry<K, V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<K: Ord, V> Ord for Entry<K, V> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

pub(super) struct Top<K, V> {
    heap: BinaryHeap<Entry<K, V>>,
    limit: usize,
}

impl<K: Ord, V> Top<K, V> {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            heap: BinaryHeap::with_capacity(limit.min(64)),
            limit,
        }
    }

    pub(super) fn push(&mut self, key: K, value: V) {
        if self.heap.len() < self.limit {
            self.heap.push(Entry(key, value));
        } else if self.heap.peek().is_some_and(|worst| key < worst.0)
            && let Some(mut worst) = self.heap.peek_mut()
        {
            *worst = Entry(key, value);
        }
    }

    pub(super) fn floor(&self) -> Option<&V> {
        self.heap
            .peek()
            .filter(|_| self.heap.len() == self.limit)
            .map(|worst| &worst.1)
    }

    pub(super) fn finish(self) -> Vec<V> {
        self.heap
            .into_sorted_vec()
            .into_iter()
            .map(|entry| entry.1)
            .collect()
    }
}

pub fn best_by_key<T, K: Ord>(
    rows: impl IntoIterator<Item = T>,
    limit: usize,
    key: impl Fn(&T) -> K,
) -> Vec<T> {
    let mut best = Top::new(limit);
    for (order, row) in rows.into_iter().enumerate() {
        best.push((key(&row), order), row);
    }
    best.finish()
}
