use std::collections::HashMap;
use std::hash::Hash;

use ardia_engine::EngineProfileId;
use ardia_state::ProfileId;

#[derive(Clone, Debug)]
pub struct BiMap<A, B> {
    forward: HashMap<A, B>,
    backward: HashMap<B, A>,
}

impl<A, B> Default for BiMap<A, B> {
    fn default() -> Self {
        Self {
            forward: HashMap::new(),
            backward: HashMap::new(),
        }
    }
}

impl<A: Clone + Eq + Hash, B: Clone + Eq + Hash> BiMap<A, B> {
    pub fn insert(&mut self, a: A, b: B) {
        if let Some(old) = self.forward.insert(a.clone(), b.clone())
            && old != b
        {
            self.backward.remove(&old);
        }
        if let Some(old) = self.backward.insert(b, a.clone())
            && old != a
        {
            self.forward.remove(&old);
        }
    }

    pub fn by_left(&self, a: &A) -> Option<&B> {
        self.forward.get(a)
    }

    pub fn by_right(&self, b: &B) -> Option<&A> {
        self.backward.get(b)
    }

    pub fn remove_left(&mut self, a: &A) -> Option<B> {
        let b = self.forward.remove(a)?;
        self.backward.remove(&b);
        Some(b)
    }

    pub fn remove_right(&mut self, b: &B) -> Option<A> {
        let a = self.backward.remove(b)?;
        self.forward.remove(&a);
        Some(a)
    }

    pub fn len(&self) -> usize {
        self.forward.len()
    }

    pub fn is_empty(&self) -> bool {
        self.forward.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&A, &B)> {
        self.forward.iter()
    }

    pub fn lefts(&self) -> Vec<A> {
        self.forward.keys().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.forward.clear();
        self.backward.clear();
    }
}

pub struct MirroredBiMap<A, B> {
    map: BiMap<A, B>,
    rights: RightIndex<A, B>,
}

pub struct RightIndex<A, B>(std::sync::Arc<parking_lot::RwLock<BiMap<A, B>>>);

impl<A, B> Clone for RightIndex<A, B> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<A: Clone + Eq + Hash, B: Clone + Eq + Hash> RightIndex<A, B> {
    pub fn get(&self, b: &B) -> Option<A> {
        self.0.read().by_right(b).cloned()
    }

    pub fn left(&self, a: &A) -> Option<B> {
        self.0.read().by_left(a).cloned()
    }
}

impl<A, B> Default for MirroredBiMap<A, B> {
    fn default() -> Self {
        Self {
            map: BiMap::default(),
            rights: RightIndex(std::sync::Arc::default()),
        }
    }
}

impl<A: Clone + Eq + Hash, B: Clone + Eq + Hash> MirroredBiMap<A, B> {
    pub fn right_index(&self) -> RightIndex<A, B> {
        self.rights.clone()
    }

    pub fn insert(&mut self, a: A, b: B) {
        self.map.insert(a.clone(), b.clone());
        self.rights.0.write().insert(a, b);
    }

    pub fn by_left(&self, a: &A) -> Option<&B> {
        self.map.by_left(a)
    }

    pub fn by_right(&self, b: &B) -> Option<&A> {
        self.map.by_right(b)
    }

    pub fn remove_left(&mut self, a: &A) -> Option<B> {
        let removed = self.map.remove_left(a);
        self.rights.0.write().remove_left(a);
        removed
    }

    pub fn remove_right(&mut self, b: &B) -> Option<A> {
        let removed = self.map.remove_right(b);
        self.rights.0.write().remove_right(b);
        removed
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.rights.0.write().clear();
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&A, &B)> {
        self.map.iter()
    }

    pub fn lefts(&self) -> Vec<A> {
        self.map.lefts()
    }
}

pub struct SharedMap<K, V>(std::sync::Arc<parking_lot::Mutex<HashMap<K, V>>>);

impl<K, V> Clone for SharedMap<K, V> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<K, V> Default for SharedMap<K, V> {
    fn default() -> Self {
        Self(std::sync::Arc::default())
    }
}

impl<K: Eq + Hash, V: Clone> SharedMap<K, V> {
    pub fn insert(&self, key: K, value: V) -> Option<V> {
        self.0.lock().insert(key, value)
    }

    pub fn set(&self, key: K, value: Option<V>) {
        let mut map = self.0.lock();
        match value {
            Some(value) => map.insert(key, value),
            None => map.remove(&key),
        };
    }

    pub fn remove(&self, key: &K) -> Option<V> {
        self.0.lock().remove(key)
    }

    pub fn get(&self, key: &K) -> Option<V> {
        self.0.lock().get(key).cloned()
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.0.lock().contains_key(key)
    }

    pub fn remove_if(&self, key: &K, matches: impl FnOnce(&V) -> bool) -> bool {
        let mut map = self.0.lock();
        let found = map.get(key).is_some_and(matches);
        if found {
            map.remove(key);
        }
        found
    }

    pub fn retain(&self, keep: impl FnMut(&K, &mut V) -> bool) {
        self.0.lock().retain(keep);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileOwner {
    Regular(ProfileId),
    Private(ProfileId),
}

impl ProfileOwner {
    pub fn of(profile: &ProfileId) -> Self {
        if profile.is_incognito() {
            ProfileOwner::Private(profile.incognito_original())
        } else {
            ProfileOwner::Regular(profile.clone())
        }
    }

    pub fn is_private(&self) -> bool {
        matches!(self, ProfileOwner::Private(_))
    }

    pub fn original(&self) -> &ProfileId {
        match self {
            ProfileOwner::Regular(profile) | ProfileOwner::Private(profile) => profile,
        }
    }
}

#[derive(Debug, Default)]
pub struct ProfileMap {
    engine: HashMap<ProfileId, EngineProfileId>,
    owners: HashMap<EngineProfileId, ProfileOwner>,
    epochs: HashMap<EngineProfileId, u64>,
    next_epoch: u64,
    published: ProfileReader,
}

#[derive(Debug, Default)]
struct ProfileView {
    engine: HashMap<ProfileId, EngineProfileId>,
    owners: HashMap<EngineProfileId, ProfileOwner>,
}

#[derive(Clone, Debug, Default)]
pub struct ProfileReader(std::sync::Arc<parking_lot::RwLock<ProfileView>>);

impl ProfileReader {
    pub fn engine_of(&self, profile: &ProfileId) -> Option<EngineProfileId> {
        self.0.read().engine.get(profile).copied()
    }

    pub fn owner(&self, engine_profile: EngineProfileId) -> Option<ProfileOwner> {
        self.0.read().owners.get(&engine_profile).cloned()
    }
}

impl Clone for ProfileMap {
    fn clone(&self) -> Self {
        let copy = ProfileMap {
            engine: self.engine.clone(),
            owners: self.owners.clone(),
            epochs: self.epochs.clone(),
            next_epoch: self.next_epoch,
            published: ProfileReader::default(),
        };
        copy.publish();
        copy
    }
}

impl ProfileMap {
    pub fn reader(&self) -> ProfileReader {
        self.published.clone()
    }

    fn publish(&self) {
        *self.published.0.write() = ProfileView {
            engine: self.engine.clone(),
            owners: self.owners.clone(),
        };
    }

    fn ensure_epoch(&mut self, engine_profile: EngineProfileId) -> u64 {
        *self.epochs.entry(engine_profile).or_insert_with(|| {
            self.next_epoch += 1;
            self.next_epoch
        })
    }

    fn retire_owner(&mut self, profile: &ProfileId, engine_profile: EngineProfileId) {
        let mut remaining: Vec<ProfileId> = self
            .engine
            .iter()
            .filter(|&(_, id)| *id == engine_profile)
            .map(|(other, _)| other.clone())
            .collect();
        if remaining.is_empty() {
            self.owners.remove(&engine_profile);
            self.epochs.remove(&engine_profile);
            return;
        }
        let dropped = ProfileOwner::of(profile);
        if self.owners.get(&engine_profile) == Some(&dropped) {
            remaining.sort_by(|a, b| a.as_str().cmp(b.as_str()));
            let next = remaining
                .iter()
                .find(|other| other.is_incognito() == profile.is_incognito())
                .or_else(|| remaining.first())
                .expect("remaining is non-empty");
            self.owners.insert(engine_profile, ProfileOwner::of(next));
        }
    }

    pub fn insert(&mut self, profile: ProfileId, engine_profile: EngineProfileId) {
        let owner = ProfileOwner::of(&profile);
        if let Some(known) = self.owners.get(&engine_profile)
            && known.is_private() != owner.is_private()
        {
            log::warn!("{engine_profile} is private to one profile and regular to another");
        }
        let previous = self.engine.insert(profile.clone(), engine_profile);
        if let Some(previous) = previous
            && previous != engine_profile
        {
            self.retire_owner(&profile, previous);
        }
        self.ensure_epoch(engine_profile);
        let keep = owner.is_private() && self.owners.contains_key(&engine_profile);
        if !keep {
            self.owners.insert(engine_profile, owner);
        }
        self.publish();
    }

    pub fn alias(&mut self, profile: ProfileId, engine_profile: EngineProfileId) {
        let previous = self.engine.insert(profile.clone(), engine_profile);
        if let Some(previous) = previous
            && previous != engine_profile
        {
            self.retire_owner(&profile, previous);
        }
        self.ensure_epoch(engine_profile);
        self.publish();
    }

    pub fn note_owner(&mut self, engine_profile: EngineProfileId, owner: ProfileOwner) {
        self.owners.entry(engine_profile).or_insert(owner);
        self.publish();
    }

    pub fn forget(&mut self, profile: &ProfileId) {
        let Some(engine_profile) = self.engine.remove(profile) else {
            return;
        };
        self.retire_owner(profile, engine_profile);
        self.publish();
    }

    pub fn forget_engine(&mut self, engine_profile: EngineProfileId) -> Vec<ProfileId> {
        let mut forgotten: Vec<ProfileId> = self
            .engine
            .iter()
            .filter(|&(_, id)| *id == engine_profile)
            .map(|(profile, _)| profile.clone())
            .collect();
        forgotten.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        for profile in &forgotten {
            self.engine.remove(profile);
        }
        self.owners.remove(&engine_profile);
        self.epochs.remove(&engine_profile);
        self.publish();
        forgotten
    }

    pub fn epoch(&self, engine_profile: EngineProfileId) -> Option<u64> {
        self.epochs.get(&engine_profile).copied()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&ProfileId, EngineProfileId)> {
        self.engine.iter().map(|(profile, id)| (profile, *id))
    }

    pub fn engine_of(&self, profile: &ProfileId) -> Option<EngineProfileId> {
        self.engine.get(profile).copied()
    }

    pub fn owner(&self, engine_profile: EngineProfileId) -> Option<&ProfileOwner> {
        self.owners.get(&engine_profile)
    }

    pub fn engine_profiles(&self) -> Vec<EngineProfileId> {
        self.owners.keys().copied().collect()
    }

    pub fn retain_private(&mut self, keep: impl Fn(&ProfileId) -> bool) {
        let dropped: Vec<ProfileId> = self
            .engine
            .keys()
            .filter(|profile| profile.is_incognito() && !keep(profile))
            .cloned()
            .collect();
        for profile in dropped {
            self.forget(&profile);
        }
    }

    pub fn len(&self) -> usize {
        self.engine.len()
    }

    pub fn is_empty(&self) -> bool {
        self.engine.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine_profile(raw: u64) -> EngineProfileId {
        EngineProfileId::from_raw(raw).unwrap()
    }

    #[test]
    fn private_windows_share_one_engine_profile() {
        let mut map = ProfileMap::default();
        let regular = ProfileId::new("p-1");
        let first = ProfileId::incognito(&ardia_state::WindowId::new("w-1"), &regular);
        let second = ProfileId::incognito(&ardia_state::WindowId::new("w-2"), &regular);
        map.insert(regular.clone(), engine_profile(1));
        map.insert(first.clone(), engine_profile(2));
        map.insert(second.clone(), engine_profile(2));
        assert_eq!(map.engine_of(&first), Some(engine_profile(2)));
        assert_eq!(map.engine_of(&second), Some(engine_profile(2)));
        assert_eq!(
            map.owner(engine_profile(2)),
            Some(&ProfileOwner::Private(regular.clone()))
        );
        assert_eq!(
            map.owner(engine_profile(1)),
            Some(&ProfileOwner::Regular(regular.clone()))
        );
        map.retain_private(|profile| profile == &second);
        assert_eq!(map.engine_of(&first), None);
        assert_eq!(map.engine_of(&second), Some(engine_profile(2)));
        assert_eq!(map.engine_of(&regular), Some(engine_profile(1)));
        let mut owners = map.engine_profiles();
        owners.sort();
        assert_eq!(owners, vec![engine_profile(1), engine_profile(2)]);
        let stranger = ProfileId::incognito(&ardia_state::WindowId::new("w-3"), &regular);
        map.alias(stranger.clone(), engine_profile(4));
        assert_eq!(map.engine_of(&stranger), Some(engine_profile(4)));
        assert_eq!(
            map.owner(engine_profile(4)),
            None,
            "an alias never claims an owner"
        );
        map.note_owner(engine_profile(3), ProfileOwner::Private(regular.clone()));
        map.note_owner(engine_profile(3), ProfileOwner::Regular(regular));
        assert!(
            map.owner(engine_profile(3))
                .is_some_and(ProfileOwner::is_private)
        );
    }

    #[test]
    fn both_sides_stay_one_to_one() {
        let mut map: BiMap<&str, u32> = BiMap::default();
        map.insert("a", 1);
        map.insert("b", 2);
        map.insert("a", 3);
        assert_eq!(map.by_left(&"a"), Some(&3));
        assert_eq!(map.by_right(&1), None, "a's old partner is forgotten");
        map.insert("c", 2);
        assert_eq!(map.by_left(&"b"), None, "b lost 2 to c");
        assert_eq!(map.by_right(&2), Some(&"c"));
        assert_eq!(map.len(), 2);
        assert_eq!(map.remove_right(&3), Some("a"));
        assert_eq!(map.remove_left(&"c"), Some(2));
        assert!(map.is_empty());
    }

    #[test]
    fn forgetting_the_owner_of_a_shared_engine_profile_reassigns_ownership() {
        let mut map = ProfileMap::default();
        let work = ProfileId::new("work");
        let side = ProfileId::new("side");
        map.insert(work.clone(), engine_profile(5));
        map.insert(side.clone(), engine_profile(5));
        assert_eq!(
            map.owner(engine_profile(5)),
            Some(&ProfileOwner::Regular(side.clone()))
        );
        map.forget(&side);
        assert_eq!(map.engine_of(&side), None);
        assert_eq!(map.engine_of(&work), Some(engine_profile(5)));
        assert_eq!(
            map.owner(engine_profile(5)),
            Some(&ProfileOwner::Regular(work.clone())),
            "a surviving shared space inherits ownership instead of leaving a dead owner"
        );
        map.forget(&work);
        assert_eq!(map.owner(engine_profile(5)), None);
    }

    #[test]
    fn rebinding_and_pruning_private_profiles_retire_stale_owners() {
        let mut map = ProfileMap::default();
        let work = ProfileId::new("work");
        map.insert(work.clone(), engine_profile(10));
        map.insert(work.clone(), engine_profile(11));
        assert_eq!(map.owner(engine_profile(10)), None);
        assert_eq!(
            map.owner(engine_profile(11)),
            Some(&ProfileOwner::Regular(work.clone()))
        );
        let private = ProfileId::incognito(&ardia_state::WindowId::new("w-9"), &work);
        map.insert(private.clone(), engine_profile(12));
        map.retain_private(|_| false);
        assert_eq!(map.engine_of(&private), None);
        assert_eq!(map.owner(engine_profile(12)), None);
    }
}
