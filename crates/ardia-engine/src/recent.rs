use std::borrow::Borrow;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

pub fn push_capped<T, const CAP: usize>(queue: &mut VecDeque<T>, value: T) {
    const {
        assert!(CAP > 0);
    }
    if queue.len() == CAP {
        queue.pop_front();
    }
    queue.push_back(value);
}

#[derive(Clone, Debug)]
pub struct Ring<T, const CAP: usize>(VecDeque<T>);

impl<T, const CAP: usize> Default for Ring<T, CAP> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T, const CAP: usize> std::ops::Deref for Ring<T, CAP> {
    type Target = VecDeque<T>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T, const CAP: usize> Ring<T, CAP> {
    pub fn push(&mut self, value: T) {
        push_capped::<_, CAP>(&mut self.0, value);
    }

    pub fn pop_front(&mut self) -> Option<T> {
        self.0.pop_front()
    }

    pub fn pop_front_if(&mut self, predicate: impl FnOnce(&mut T) -> bool) -> Option<T> {
        self.0.pop_front_if(predicate)
    }

    pub fn pop_back(&mut self) -> Option<T> {
        self.0.pop_back()
    }

    pub fn back_mut(&mut self) -> Option<&mut T> {
        self.0.back_mut()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut()
    }

    pub fn retain(&mut self, keep: impl FnMut(&T) -> bool) {
        self.0.retain(keep);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(Clone, Debug)]
struct Entry<K, V> {
    older: Option<K>,
    newer: Option<K>,
    value: V,
}

#[derive(Clone, Debug)]
pub struct Recent<K, V, const CAP: usize> {
    entries: HashMap<K, Entry<K, V>>,
    oldest: Option<K>,
    newest: Option<K>,
}

impl<K, V, const CAP: usize> Default for Recent<K, V, CAP> {
    fn default() -> Self {
        Self {
            entries: HashMap::default(),
            oldest: None,
            newest: None,
        }
    }
}

impl<K: Clone + Eq + Hash, V, const CAP: usize> Recent<K, V, CAP> {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.oldest.is_none()
    }

    pub fn contains_key<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.get(key).is_some()
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let mut next = self.oldest.clone();
        while let Some(key) = next {
            let entry = self.entries.get(&key).unwrap();
            next = entry.newer.clone();
            if !keep(&key, &entry.value) {
                self.remove(&key);
            }
        }
    }

    pub fn get<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.entries.get(key).map(|entry| &entry.value)
    }

    pub fn get_mut<Q: Eq + Hash + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        self.entries.get_mut(key).map(|entry| &mut entry.value)
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<(K, V)> {
        const {
            assert!(CAP > 0);
        }
        self.remove(&key);
        let evicted = if self.len() == CAP {
            let oldest = self.oldest.take().unwrap();
            let removed = self.remove(&oldest).unwrap();
            Some((oldest, removed))
        } else {
            None
        };
        let older = self.newest.replace(key.clone());
        if let Some(previous) = &older {
            self.entries.get_mut::<K>(previous).unwrap().newer = Some(key.clone());
        } else {
            self.oldest = Some(key.clone());
        }
        self.entries.insert(
            key,
            Entry {
                older,
                newer: None,
                value,
            },
        );
        evicted
    }

    pub fn pop_oldest(&mut self) -> Option<V> {
        let key = self.oldest.take()?;
        self.remove(&key)
    }

    pub fn remove<Q: Eq + Hash + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        let Entry {
            older,
            newer,
            value,
        } = self.entries.remove(key)?;
        if let Some(previous) = &older {
            self.entries.get_mut::<K>(previous).unwrap().newer = newer.clone();
        } else {
            self.oldest = newer.clone();
        }
        if let Some(next) = &newer {
            self.entries.get_mut::<K>(next).unwrap().older = older;
        } else {
            self.newest = older;
        }
        Some(value)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        let mut next = self.oldest.as_ref();
        std::iter::from_fn(move || {
            let key = next?;
            let entry = self.entries.get(key)?;
            next = entry.newer.as_ref();
            Some((key, &entry.value))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ring_sequence() {
        for mut code in 0..4usize.pow(8) {
            let mut queue = Ring::<_, 3>(VecDeque::with_capacity(3));
            let mut model = Vec::new();
            for _ in 0..8 {
                let op = code % 4;
                code /= 4;
                match op {
                    0 => {
                        queue.clear();
                        model.clear();
                    }
                    1 => {
                        assert_eq!(queue.pop_front(), model.pop());
                    }
                    _ => {
                        queue.push(op);
                        model.insert(0, op);
                        model.truncate(3);
                    }
                }
                assert!(queue.iter().eq(model.iter().rev()));
                assert_eq!(queue.capacity(), 3);
            }
        }
    }

    #[test]
    fn closing_an_owner_removes_only_its_entries() {
        for kind in 0..3 {
            for owners in 0u8..64 {
                let a = std::array::from_fn(|i| 116 + ((owners >> i) & 1));
                let b = std::array::from_fn(|i| 116 + ((owners >> (i + 3)) & 1));
                let mut cache = Recent::<u8, [u8; 3], 2>::default();
                cache.insert(0, a);
                cache.insert(1, b);
                cache.retain(|_, owner| owner[kind] != 117);
                assert_eq!(cache.get(&0), (a[kind] != 117).then_some(&a));
                assert_eq!(cache.get(&1), (b[kind] != 117).then_some(&b));
            }
        }
    }

    #[test]
    fn every_recent_operation_sequence() {
        for mut trace in 0..7usize.pow(6) {
            let mut cache = Recent::<usize, usize, 2>::default();
            let mut model = VecDeque::new();
            for step in 0..6 {
                let op = trace % 7;
                trace /= 7;
                let key = op % 3;
                if op == 6 {
                    cache = Recent::default();
                    model.clear();
                } else if op < 3 {
                    model.retain(|&(k, _)| k != key);
                    model.push_back((key, step));
                    let evicted = (model.len() > 2).then(|| model.pop_front().unwrap());
                    assert_eq!(cache.insert(key, step), evicted);
                } else {
                    let found = model.iter().position(|&(k, _)| k == key);
                    assert_eq!(
                        cache.remove(&key),
                        found.map(|i| model.remove(i).unwrap().1)
                    );
                }
                assert_eq!(cache.len(), model.len());
                assert!(
                    cache
                        .iter()
                        .map(|(&k, &v)| (k, v))
                        .eq(model.iter().copied())
                );
            }
        }
    }
}
