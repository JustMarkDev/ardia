use crate::model::Millis;
use std::borrow::Borrow;
use std::hash::{BuildHasher, Hash};
use std::sync::Arc;

const ROUTING: foldhash::fast::FixedState = foldhash::fast::FixedState::with_seed(0x0de5_e1ec_7ed0);

pub(crate) fn shard_of<Q: ?Sized + Hash>(key: &Q, shards: usize) -> usize {
    (ROUTING.hash_one(key) % shards as u64) as usize
}

fn read<K: Borrow<Q>, Q: ?Sized + Ord>(shard: &[(K, Millis)], key: &Q) -> Option<Millis> {
    let at = shard.binary_search_by(|(k, _)| k.borrow().cmp(key)).ok()?;
    Some(shard[at].1)
}

fn put<K: Ord>(shard: &mut Vec<(K, Millis)>, key: K, at: Millis) {
    match shard.binary_search_by(|(k, _)| k.cmp(&key)) {
        Ok(found) => shard[found].1 = at,
        Err(slot) => shard.insert(slot, (key, at)),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Times<K, const SHARDS: usize> {
    shards: Vec<Arc<Vec<(K, Millis)>>>,
}

impl<K, const SHARDS: usize> Default for Times<K, SHARDS> {
    fn default() -> Self {
        Times { shards: Vec::new() }
    }
}

impl<K: Ord + Hash + Clone, const SHARDS: usize> Times<K, SHARDS> {
    pub(crate) fn get<Q>(&self, key: &Q) -> Option<Millis>
    where
        K: Borrow<Q>,
        Q: ?Sized + Ord + Hash,
    {
        read(self.shards.get(shard_of(key, SHARDS))?, key)
    }

    pub(crate) fn insert(&mut self, key: K, at: Millis) {
        if self.shards.is_empty() {
            self.shards = (0..SHARDS).map(|_| Arc::default()).collect();
        }
        put(
            Arc::make_mut(&mut self.shards[shard_of(&key, SHARDS)]),
            key,
            at,
        );
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        for shard in &mut self.shards {
            if !shard.iter().all(|(k, _)| keep(k)) {
                Arc::make_mut(shard).retain(|(k, _)| keep(k));
            }
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.shards.iter().map(|shard| shard.len()).sum()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&K, Millis)> {
        self.shards
            .iter()
            .flat_map(|shard| shard.iter().map(|(k, at)| (k, *at)))
    }
}

impl<K: Ord + Hash + Clone, const SHARDS: usize> PartialEq for Times<K, SHARDS> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::Times;

    const KEYS: u8 = 6;

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Insert(u8, i64),
        Retain(u8),
    }

    fn steps() -> Vec<Step> {
        let mut steps: Vec<Step> = (0..KEYS)
            .map(|key| Step::Insert(key, i64::from(key) + 1))
            .collect();
        steps.extend([Step::Insert(0, -7), Step::Insert(KEYS - 1, -7)]);
        steps.extend([0b00_0000, 0b01_0101, 0b11_1110, 0b11_1111].map(Step::Retain));
        steps
    }

    fn walk(
        depth: usize,
        times: &Times<u8, 2>,
        table: &[Option<i64>; KEYS as usize],
        trail: &mut Vec<Step>,
    ) {
        if trail.len() == depth {
            return;
        }
        for step in steps() {
            let mut next = times.clone();
            let mut next_table = *table;
            match step {
                Step::Insert(key, at) => {
                    next.insert(key, at);
                    next_table[key as usize] = Some(at);
                }
                Step::Retain(kept) => {
                    next.retain(|key| kept & (1 << key) != 0);
                    for (key, slot) in next_table.iter_mut().enumerate() {
                        if kept & (1 << key) == 0 {
                            *slot = None;
                        }
                    }
                }
            }
            trail.push(step);
            for key in 0..KEYS {
                assert_eq!(next.get(&key), next_table[key as usize], "after {trail:?}");
                assert_eq!(
                    times.get(&key),
                    table[key as usize],
                    "a copy changed after {trail:?}"
                );
            }
            assert_eq!(next.len(), next_table.iter().flatten().count());
            let mut listed: Vec<u8> = next.iter().map(|(key, _)| *key).collect();
            listed.sort_unstable();
            listed.dedup();
            assert_eq!(
                listed.len(),
                next.len(),
                "a key is listed twice after {trail:?}"
            );
            walk(depth, &next, &next_table, trail);
            trail.pop();
        }
    }

    #[test]
    fn every_short_run_of_inserts_and_retains_reads_like_a_table_and_leaves_copies_alone() {
        let routes: Vec<usize> = (0..KEYS).map(|key| super::shard_of(&key, 2)).collect();
        assert!(
            routes.contains(&0) && routes.contains(&1),
            "the keys must reach both shards for the walk to cover routing: {routes:?}"
        );
        walk(
            4,
            &Times::default(),
            &[None; KEYS as usize],
            &mut Vec::new(),
        );
    }

    #[test]
    fn equal_contents_compare_equal_whatever_their_history() {
        let mut grown: Times<u8, 2> = Times::default();
        for key in [3, 1, 2, 0] {
            grown.insert(key, 9);
        }
        grown.retain(|key| *key != 2);
        let mut direct: Times<u8, 2> = Times::default();
        for key in [0, 1, 3] {
            direct.insert(key, 9);
        }
        assert!(grown == direct);
        direct.insert(1, 10);
        assert!(grown != direct);
        assert!(
            Times::<u8, 2>::default() == {
                let mut emptied = Times::default();
                emptied.insert(1, 1);
                emptied.retain(|_| false);
                emptied
            }
        );
    }
}

#[cfg(kani)]
mod proofs {
    use super::{put, read};

    const KEYS: u8 = 3;

    #[kani::proof]
    #[kani::unwind(4)]
    fn two_puts_leave_a_sorted_shard_that_reads_like_a_table() {
        let mut shard: Vec<(u8, i64)> = Vec::with_capacity(2);
        let mut table = [None; KEYS as usize];
        for _ in 0..2 {
            let key: u8 = kani::any();
            kani::assume(key < KEYS);
            let at: i64 = kani::any();
            put(&mut shard, key, at);
            table[key as usize] = Some(at);
        }
        for key in 0..KEYS {
            assert_eq!(read(&shard, &key), table[key as usize]);
        }
        assert!(shard.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(shard.len(), table.iter().flatten().count());
        std::mem::forget(shard);
    }
}
