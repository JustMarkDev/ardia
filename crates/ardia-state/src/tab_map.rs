use crate::ids::TabId;
use crate::tabs::Tab;
use indexmap::{Equivalent, IndexSet};
use std::fmt;
use std::hash::Hash;
use std::iter::FusedIterator;
use std::ops::Index;
use std::sync::Arc;

const CHUNK_BITS: u32 = 5;
const CHUNK_LEN: usize = 1 << CHUNK_BITS;
const SLOT_MASK: usize = CHUNK_LEN - 1;

type Ids = IndexSet<TabId, foldhash::fast::RandomState>;
type Chunk = Arc<[Arc<Tab>]>;

#[derive(Clone, Default)]
pub struct TabMap {
    ids: Arc<Ids>,
    chunks: Vec<Chunk>,
}

impl TabMap {
    pub fn new() -> TabMap {
        TabMap::default()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    fn value(&self, index: usize) -> &Arc<Tab> {
        &self.chunks[index >> CHUNK_BITS][index & SLOT_MASK]
    }

    fn value_mut(&mut self, index: usize) -> &mut Arc<Tab> {
        &mut Arc::make_mut(&mut self.chunks[index >> CHUNK_BITS])[index & SLOT_MASK]
    }

    pub fn get_index_of<Q>(&self, key: &Q) -> Option<usize>
    where
        Q: ?Sized + Hash + Equivalent<TabId>,
    {
        self.ids.get_index_of(key)
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        Q: ?Sized + Hash + Equivalent<TabId>,
    {
        self.ids.contains(key)
    }

    pub fn get<Q>(&self, key: &Q) -> Option<&Arc<Tab>>
    where
        Q: ?Sized + Hash + Equivalent<TabId>,
    {
        self.get_index_of(key).map(|index| self.value(index))
    }

    pub fn get_key_value<Q>(&self, key: &Q) -> Option<(&TabId, &Arc<Tab>)>
    where
        Q: ?Sized + Hash + Equivalent<TabId>,
    {
        let (index, id) = self.ids.get_full(key)?;
        Some((id, self.value(index)))
    }

    pub fn get_full<Q>(&self, key: &Q) -> Option<(usize, &TabId, &Arc<Tab>)>
    where
        Q: ?Sized + Hash + Equivalent<TabId>,
    {
        let (index, id) = self.ids.get_full(key)?;
        Some((index, id, self.value(index)))
    }

    pub fn get_index(&self, index: usize) -> Option<(&TabId, &Arc<Tab>)> {
        let id = self.ids.get_index(index)?;
        Some((id, self.value(index)))
    }

    pub fn first(&self) -> Option<(&TabId, &Arc<Tab>)> {
        self.get_index(0)
    }

    pub fn last(&self) -> Option<(&TabId, &Arc<Tab>)> {
        self.get_index(self.len().checked_sub(1)?)
    }

    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut Arc<Tab>>
    where
        Q: ?Sized + Hash + Equivalent<TabId>,
    {
        let index = self.get_index_of(key)?;
        Some(self.value_mut(index))
    }

    pub fn iter(&self) -> Iter<'_> {
        Iter {
            ids: self.ids.iter(),
            values: self.values(),
        }
    }

    pub fn keys(&self) -> indexmap::set::Iter<'_, TabId> {
        self.ids.iter()
    }

    pub fn values(&self) -> Values<'_> {
        Values {
            front: [].iter(),
            chunks: self.chunks.iter(),
            back: [].iter(),
            len: self.len(),
        }
    }

    pub fn values_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Arc<Tab>> {
        self.chunks
            .iter_mut()
            .flat_map(|chunk| Arc::make_mut(chunk).iter_mut())
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&TabId, &mut Arc<Tab>)> {
        self.ids.iter().zip(
            self.chunks
                .iter_mut()
                .flat_map(|chunk| Arc::make_mut(chunk).iter_mut()),
        )
    }

    pub fn into_values(self) -> impl DoubleEndedIterator<Item = Arc<Tab>> {
        self.chunks.into_iter().flat_map(|chunk| chunk.to_vec())
    }

    pub fn insert(&mut self, key: TabId, value: Arc<Tab>) -> Option<Arc<Tab>> {
        self.insert_full(key, value).1
    }

    pub fn insert_full(&mut self, key: TabId, value: Arc<Tab>) -> (usize, Option<Arc<Tab>>) {
        if let Some(index) = self.get_index_of(&key) {
            let old = std::mem::replace(self.value_mut(index), value);
            return (index, Some(old));
        }
        Arc::make_mut(&mut self.ids).insert(key);
        self.push_value(value);
        (self.len() - 1, None)
    }

    fn push_value(&mut self, value: Arc<Tab>) {
        self.push_values(vec![value]);
    }

    fn take_values_from(&mut self, index: usize) -> Vec<Arc<Tab>> {
        let first = index >> CHUNK_BITS;
        let mut taken = Vec::with_capacity((self.chunks.len() - first) * CHUNK_LEN);
        for chunk in self.chunks.drain(first..) {
            taken.extend(chunk.iter().cloned());
        }
        let kept = index & SLOT_MASK;
        if kept != 0 {
            self.chunks.push(taken.drain(..kept).collect());
        }
        taken
    }

    fn push_values(&mut self, values: Vec<Arc<Tab>>) {
        let mut values = values.into_iter();
        if let Some(last) = self.chunks.last_mut()
            && last.len() < CHUNK_LEN
            && !values.as_slice().is_empty()
        {
            let room = CHUNK_LEN - last.len();
            *last = last
                .iter()
                .cloned()
                .chain(values.by_ref().take(room))
                .collect();
        }
        while !values.as_slice().is_empty() {
            self.chunks.push(values.by_ref().take(CHUNK_LEN).collect());
        }
    }

    pub fn shift_remove<Q>(&mut self, key: &Q) -> Option<Arc<Tab>>
    where
        Q: ?Sized + Hash + Equivalent<TabId>,
    {
        let index = self.get_index_of(key)?;
        self.shift_remove_index(index).map(|(_, value)| value)
    }

    pub fn shift_remove_index(&mut self, index: usize) -> Option<(TabId, Arc<Tab>)> {
        if index >= self.len() {
            return None;
        }
        let id = Arc::make_mut(&mut self.ids).shift_remove_index(index)?;
        let mut tail = self.take_values_from(index);
        let value = tail.remove(0);
        self.push_values(tail);
        Some((id, value))
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&TabId, &mut Arc<Tab>) -> bool) {
        let mut kept = Vec::with_capacity(self.len());
        let mut ids = self.ids.iter();
        for chunk in &mut self.chunks {
            if let Some(values) = Arc::get_mut(chunk) {
                for value in values.iter_mut() {
                    kept.push(ids.next().is_some_and(|id| keep(id, value)));
                }
                continue;
            }
            for slot in 0..chunk.len() {
                let mut value = Arc::clone(&chunk[slot]);
                kept.push(ids.next().is_some_and(|id| keep(id, &mut value)));
                if !Arc::ptr_eq(&value, &chunk[slot]) {
                    Arc::make_mut(chunk)[slot] = value;
                }
            }
        }
        let Some(first_removed) = kept.iter().position(|keeps| !keeps) else {
            return;
        };
        let mut decisions = kept.iter();
        Arc::make_mut(&mut self.ids).retain(|_| decisions.next().is_some_and(|keeps| *keeps));
        let start = first_removed & !SLOT_MASK;
        let mut values = self.take_values_from(start);
        let mut decisions = kept[start..].iter();
        values.retain(|_| decisions.next().is_some_and(|keeps| *keeps));
        self.push_values(values);
    }

    pub fn clear(&mut self) {
        *self = TabMap {
            ids: Arc::new(Ids::with_hasher(self.ids.hasher().clone())),
            chunks: Vec::new(),
        };
    }

    pub fn reserve(&mut self, additional: usize) {
        if additional != 0 {
            Arc::make_mut(&mut self.ids).reserve(additional);
        }
    }

    pub fn same_ids(&self, other: &TabMap) -> bool {
        Arc::ptr_eq(&self.ids, &other.ids)
    }

    pub fn changed_ids(&self, was: &TabMap) -> Vec<TabId> {
        if let Some(changed) = self.changed_ids_with_same_order(was) {
            return changed;
        }
        let shorter = self.len().min(was.len());
        let prefix = self
            .ids
            .iter()
            .zip(was.ids.iter())
            .take_while(|(id, was_id)| id == was_id)
            .count();
        let suffix = self
            .ids
            .iter()
            .rev()
            .zip(was.ids.iter().rev())
            .take(shorter - prefix)
            .take_while(|(id, was_id)| id == was_id)
            .count();
        let replaced = |(id, (tab, before)): (&TabId, (&Arc<Tab>, &Arc<Tab>))| {
            (!Arc::ptr_eq(tab, before)).then(|| id.clone())
        };
        let mut changed: Vec<TabId> = self
            .ids
            .iter()
            .zip(self.values().zip(was.values()))
            .take(prefix)
            .filter_map(replaced)
            .collect();
        changed.extend(
            self.ids[prefix..self.len() - suffix]
                .iter()
                .zip(self.values().skip(prefix))
                .filter(|(id, tab)| was.get(*id).is_none_or(|before| !Arc::ptr_eq(tab, before)))
                .map(|(id, _)| id.clone()),
        );
        changed.extend(
            self.ids
                .iter()
                .rev()
                .zip(self.values().rev().zip(was.values().rev()))
                .take(suffix)
                .filter_map(replaced)
                .collect::<Vec<_>>()
                .into_iter()
                .rev(),
        );
        changed.extend(
            was.ids[prefix..was.len() - suffix]
                .iter()
                .filter(|id| !self.contains_key(*id))
                .cloned(),
        );
        changed
    }

    fn changed_ids_with_same_order(&self, was: &TabMap) -> Option<Vec<TabId>> {
        if !self.same_ids(was) || self.chunks.len() != was.chunks.len() {
            return None;
        }
        let mut changed = Vec::new();
        for (chunk_index, (now, before)) in self.chunks.iter().zip(&was.chunks).enumerate() {
            if Arc::ptr_eq(now, before) {
                continue;
            }
            let start = chunk_index << CHUNK_BITS;
            for (slot, (tab, before)) in now.iter().zip(before.iter()).enumerate() {
                if !Arc::ptr_eq(tab, before) {
                    changed.push(self.ids[start + slot].clone());
                }
            }
        }
        Some(changed)
    }
}

impl fmt::Debug for TabMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl PartialEq for TabMap {
    fn eq(&self, other: &TabMap) -> bool {
        if self.len() != other.len() {
            return false;
        }
        if self.same_ids(other) {
            return self.chunks.iter().zip(&other.chunks).all(|(a, b)| a == b);
        }
        self.iter()
            .all(|(id, tab)| other.get(id).is_some_and(|other| tab == other))
    }
}

impl<Q> Index<&Q> for TabMap
where
    Q: ?Sized + Hash + Equivalent<TabId>,
{
    type Output = Arc<Tab>;

    fn index(&self, key: &Q) -> &Arc<Tab> {
        self.get(key).expect("TabMap: key not found")
    }
}

impl Index<usize> for TabMap {
    type Output = Arc<Tab>;

    fn index(&self, index: usize) -> &Arc<Tab> {
        assert!(
            index < self.len(),
            "TabMap: index out of bounds: the len is {} but the index is {index}",
            self.len()
        );
        self.value(index)
    }
}

impl Extend<(TabId, Arc<Tab>)> for TabMap {
    fn extend<I: IntoIterator<Item = (TabId, Arc<Tab>)>>(&mut self, entries: I) {
        let entries = entries.into_iter();
        let reserve = if self.is_empty() {
            entries.size_hint().0
        } else {
            entries.size_hint().0.div_ceil(2)
        };
        self.reserve(reserve);
        let mut staged = Staged {
            committed: self.len(),
            added: Vec::new(),
            map: self,
        };
        for (id, tab) in entries {
            staged.put(id, tab);
        }
    }
}

struct Staged<'a> {
    map: &'a mut TabMap,
    committed: usize,
    added: Vec<Arc<Tab>>,
}

impl Staged<'_> {
    fn put(&mut self, id: TabId, tab: Arc<Tab>) {
        match Arc::make_mut(&mut self.map.ids).insert_full(id) {
            (_, true) => self.added.push(tab),
            (index, false) if index >= self.committed => self.added[index - self.committed] = tab,
            (index, false) => *self.map.value_mut(index) = tab,
        }
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        self.map.push_values(std::mem::take(&mut self.added));
    }
}

impl FromIterator<(TabId, Arc<Tab>)> for TabMap {
    fn from_iter<I: IntoIterator<Item = (TabId, Arc<Tab>)>>(entries: I) -> TabMap {
        let mut map = TabMap::new();
        map.extend(entries);
        map
    }
}

impl<const N: usize> From<[(TabId, Arc<Tab>); N]> for TabMap {
    fn from(entries: [(TabId, Arc<Tab>); N]) -> TabMap {
        entries.into_iter().collect()
    }
}

impl<'a> IntoIterator for &'a TabMap {
    type Item = (&'a TabId, &'a Arc<Tab>);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl IntoIterator for TabMap {
    type Item = (TabId, Arc<Tab>);
    type IntoIter = std::iter::Zip<indexmap::set::IntoIter<TabId>, std::vec::IntoIter<Arc<Tab>>>;

    fn into_iter(self) -> Self::IntoIter {
        let ids = Arc::try_unwrap(self.ids).unwrap_or_else(|shared| shared.as_ref().clone());
        let values: Vec<Arc<Tab>> = self
            .chunks
            .iter()
            .flat_map(|chunk| chunk.iter().cloned())
            .collect();
        ids.into_iter().zip(values)
    }
}

#[derive(Clone)]
pub struct Values<'a> {
    front: std::slice::Iter<'a, Arc<Tab>>,
    chunks: std::slice::Iter<'a, Chunk>,
    back: std::slice::Iter<'a, Arc<Tab>>,
    len: usize,
}

impl<'a> Iterator for Values<'a> {
    type Item = &'a Arc<Tab>;

    fn next(&mut self) -> Option<&'a Arc<Tab>> {
        loop {
            if let Some(value) = self.front.next() {
                self.len -= 1;
                return Some(value);
            }
            match self.chunks.next() {
                Some(chunk) => self.front = chunk.iter(),
                None => {
                    let value = self.back.next()?;
                    self.len -= 1;
                    return Some(value);
                }
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.len, Some(self.len))
    }

    fn count(self) -> usize {
        self.len
    }
}

impl DoubleEndedIterator for Values<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(value) = self.back.next_back() {
                self.len -= 1;
                return Some(value);
            }
            match self.chunks.next_back() {
                Some(chunk) => self.back = chunk.iter(),
                None => {
                    let value = self.front.next_back()?;
                    self.len -= 1;
                    return Some(value);
                }
            }
        }
    }
}

impl ExactSizeIterator for Values<'_> {}

impl FusedIterator for Values<'_> {}

#[derive(Clone)]
pub struct Iter<'a> {
    ids: indexmap::set::Iter<'a, TabId>,
    values: Values<'a>,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a TabId, &'a Arc<Tab>);

    fn next(&mut self) -> Option<Self::Item> {
        Some((self.ids.next()?, self.values.next()?))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.values.size_hint()
    }

    fn count(self) -> usize {
        self.values.len
    }
}

impl DoubleEndedIterator for Iter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        Some((self.ids.next_back()?, self.values.next_back()?))
    }
}

impl ExactSizeIterator for Iter<'_> {}

impl FusedIterator for Iter<'_> {}

#[cfg(test)]
mod tests;
