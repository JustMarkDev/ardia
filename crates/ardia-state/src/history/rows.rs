use super::{HistoryDelta, HistoryEntry};
use crate::omnibox::suggest::{document_key, route_of, with_root_slash};
use hashbrown::HashTable;
use std::cmp::Reverse;
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

const BLOCK: usize = 64;
const SHARDS: usize = 128;

type Block = Arc<Vec<Option<HistoryEntry>>>;

#[derive(Clone, Debug, Default)]
pub(super) struct Rows {
    blocks: Vec<Block>,
    index: Vec<Arc<HashTable<usize>>>,
    hash: RandomState,
    slots: usize,
    len: usize,
}

fn key(url: &str) -> (&str, &str) {
    (document_key(url), route_of(url))
}

fn key_at(blocks: &[Block], at: usize) -> (&str, &str) {
    key(&blocks[at / BLOCK][at % BLOCK]
        .as_ref()
        .expect("indexed history slot")
        .url)
}

fn shard(hash: u64) -> usize {
    (hash >> 32) as usize % SHARDS
}

impl PartialEq for Rows {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.values().all(|e| other.get(&e.url) == Some(e))
    }
}

impl Rows {
    pub fn with_capacity(len: usize) -> Self {
        let index = if len < SHARDS {
            vec![Arc::default(); SHARDS]
        } else {
            (0..SHARDS)
                .map(|_| Arc::new(HashTable::with_capacity(len.div_ceil(SHARDS))))
                .collect()
        };
        Self {
            blocks: Vec::with_capacity(len.div_ceil(BLOCK)),
            index,
            ..Self::default()
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn values(&self) -> impl Iterator<Item = &HistoryEntry> {
        self.blocks.iter().flat_map(|b| b.iter().flatten())
    }

    pub fn changed_since<'a>(&'a self, old: &'a Rows) -> Option<HistoryDelta<'a>> {
        let appended = self.slots.checked_sub(old.slots)?;
        if appended > 64 || self.len < old.len {
            return None;
        }
        let mut delta = HistoryDelta::default();
        let mut dirty_blocks = self.blocks.len().checked_sub(old.blocks.len())?;
        for (block, seen) in self.blocks.iter().zip(&old.blocks) {
            if Arc::ptr_eq(block, seen) {
                continue;
            }
            dirty_blocks += 1;
            if dirty_blocks > 8 {
                return None;
            }
            for (row, was) in block.iter().zip(seen.iter()) {
                match (row, was) {
                    (None, None) => {}
                    (None, Some(was)) => delta.removed.push(&was.url),
                    (Some(row), Some(was))
                        if row.url == was.url
                            || with_root_slash(&row.url) == with_root_slash(&was.url) =>
                    {
                        if row != was {
                            delta.changed.push(row);
                        }
                    }
                    _ => return None,
                }
            }
        }
        for at in old.slots..self.slots {
            delta
                .changed
                .push(self.blocks[at / BLOCK][at % BLOCK].as_ref()?);
        }
        (self.len + delta.removed.len() == old.len + appended).then_some(delta)
    }

    fn position(&self, url: &str) -> Option<usize> {
        let k = key(url);
        let hash = self.hash.hash_one(k);
        self.index
            .get(shard(hash))?
            .find(hash, |&at| key_at(&self.blocks, at) == k)
            .copied()
    }

    pub fn get(&self, url: &str) -> Option<&HistoryEntry> {
        let at = self.position(url)?;
        self.blocks[at / BLOCK][at % BLOCK].as_ref()
    }

    fn slot_mut(&mut self, at: usize) -> &mut Option<HistoryEntry> {
        &mut Arc::make_mut(&mut self.blocks[at / BLOCK])[at % BLOCK]
    }

    pub fn get_mut_if(
        &mut self,
        url: &str,
        edit: impl FnOnce(&HistoryEntry) -> bool,
    ) -> Option<&mut HistoryEntry> {
        let at = self.position(url)?;
        if !edit(self.blocks[at / BLOCK][at % BLOCK].as_ref()?) {
            return None;
        }
        self.slot_mut(at).as_mut()
    }

    pub fn insert(&mut self, entry: HistoryEntry) -> &mut HistoryEntry {
        if self.index.is_empty() {
            *self = Self::with_capacity(0);
        }
        let k = key(&entry.url);
        let hash = self.hash.hash_one(k);
        let at = *Arc::make_mut(&mut self.index[shard(hash)])
            .entry(
                hash,
                |&at| key_at(&self.blocks, at) == k,
                |&at| self.hash.hash_one(key_at(&self.blocks, at)),
            )
            .or_insert(self.slots)
            .get();
        if at == self.slots {
            if at.is_multiple_of(BLOCK) {
                self.blocks.push(Arc::new(Vec::new()));
            }
            Arc::make_mut(&mut self.blocks[at / BLOCK]).push(None);
            self.slots += 1;
            self.len += 1;
        }
        self.slot_mut(at).insert(entry)
    }

    fn remove_at(&mut self, at: usize) {
        let hash = self.hash.hash_one(key_at(&self.blocks, at));
        Arc::make_mut(&mut self.index[shard(hash)])
            .find_entry(hash, |&slot| slot == at)
            .expect("history index contains the live slot")
            .remove();
        *self.slot_mut(at) = None;
        self.len -= 1;
    }

    pub fn remove_oldest(&mut self) {
        let victim = self
            .blocks
            .iter()
            .flat_map(|b| b.iter())
            .enumerate()
            .filter_map(|(at, row)| Some((row.as_ref()?.last_visit, Reverse(at))))
            .min();
        if let Some((_, Reverse(at))) = victim {
            self.remove_at(at);
            self.compact_if_sparse();
        }
    }

    pub fn remove(&mut self, url: &str) -> bool {
        let Some(at) = self.position(url) else {
            return false;
        };
        self.remove_at(at);
        self.compact_if_sparse();
        true
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&HistoryEntry) -> bool) {
        for at in 0..self.slots {
            if let Some(entry) = &self.blocks[at / BLOCK][at % BLOCK]
                && !keep(entry)
            {
                self.remove_at(at);
            }
        }
        self.compact_if_sparse();
    }

    fn compact_if_sparse(&mut self) {
        if self.slots - self.len <= self.len / 2 {
            return;
        }
        let old = std::mem::replace(self, Self::with_capacity(self.len));
        for block in old.blocks {
            if self.slots.is_multiple_of(BLOCK) && block.iter().all(Option::is_some) {
                let start = self.slots;
                self.slots += block.len();
                self.len += block.len();
                self.blocks.push(block);
                for at in start..self.slots {
                    let hash = self.hash.hash_one(key_at(&self.blocks, at));
                    Arc::make_mut(&mut self.index[shard(hash)]).insert_unique(hash, at, |&slot| {
                        self.hash.hash_one(key_at(&self.blocks, slot))
                    });
                }
            } else {
                for entry in Arc::unwrap_or_clone(block).into_iter().flatten() {
                    self.insert(entry);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::History;

    #[test]
    fn append_delta_reports_the_displaced_row() {
        let mut history = History::default();
        history.record_visit("https://old.test/", "Old", None, 1);
        history.record_visit("https://keep.test/", "Keep", None, 2);
        let before = history.clone();
        history.record_visit("https://fresh.test/", "Fresh", None, 3);
        history.entries.remove_oldest();
        let delta = history.changed_since(&before).unwrap();
        assert_eq!(delta.removed, ["https://old.test/"]);
        assert_eq!(delta.changed.len(), 1);
        assert_eq!(delta.changed[0].title, "Fresh");
    }

    #[test]
    fn append_delta_includes_modified_prefix_and_stops_after_one_block() {
        let mut history = History::default();
        history.record_visit("https://example.org/", "First", None, 1);
        let before = history.clone();
        history.record_visit("https://example.org", "Updated", None, 2);
        for i in 0..64 {
            history.record_visit(&format!("https://example.org/{i}"), "", None, 3);
        }
        let changed = history.changed_since(&before).unwrap().changed;
        assert_eq!(changed.len(), 65);
        assert_eq!(changed[0].title, "Updated");
        assert_eq!(changed[64].url, "https://example.org/63");
        history.record_visit("https://example.org/64", "", None, 4);
        assert!(history.changed_since(&before).is_none());
    }
}
