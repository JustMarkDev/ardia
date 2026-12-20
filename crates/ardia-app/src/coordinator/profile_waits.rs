use std::collections::HashMap;

use ardia_profile::gate::{Gate, Held, hold};
use ardia_state::ProfileId;

#[derive(Default)]
pub struct ProfileWaits {
    waits: HashMap<ProfileId, (u64, Held)>,
}

impl ProfileWaits {
    pub fn insert(&mut self, profile: ProfileId, wait: u64) -> Option<u64> {
        self.waits
            .insert(profile, (wait, hold(Gate::ProfileWaits)))
            .map(|(was, _)| was)
    }

    pub fn remove(&mut self, profile: &ProfileId) -> Option<u64> {
        self.waits.remove(profile).map(|(wait, _)| wait)
    }

    pub fn get(&self, profile: &ProfileId) -> Option<&u64> {
        self.waits.get(profile).map(|(wait, _)| wait)
    }

    pub fn contains_key(&self, profile: &ProfileId) -> bool {
        self.waits.contains_key(profile)
    }

    pub fn keys(&self) -> impl Iterator<Item = &ProfileId> {
        self.waits.keys()
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&ProfileId, &mut u64) -> bool) {
        self.waits.retain(|profile, (wait, _)| keep(profile, wait));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_waits_keep_the_map_contract_while_holding_the_gate() {
        let mut waits = ProfileWaits::default();
        waits.insert(ProfileId::new("a"), 1);
        waits.insert(ProfileId::new("b"), 2);
        assert_eq!(waits.insert(ProfileId::new("a"), 3), Some(1));
        assert_eq!(waits.get(&ProfileId::new("a")), Some(&3));
        waits.retain(|profile, _| profile.as_str() != "b");
        assert_eq!(waits.remove(&ProfileId::new("a")), Some(3));
        assert!(!waits.contains_key(&ProfileId::new("a")));
        assert_eq!(waits.keys().count(), 0);
    }
}
