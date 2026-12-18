use std::collections::{HashMap, HashSet};

pub struct CookieStoreWatch<S> {
    store: S,
    pub(super) profiles: HashSet<String>,
}

pub fn watch_cookie_store<S>(
    stores: &mut HashMap<usize, CookieStoreWatch<S>>,
    key: usize,
    profile: &str,
    store: impl FnOnce() -> S,
) -> (bool, bool) {
    match stores.entry(key) {
        std::collections::hash_map::Entry::Occupied(mut watched) => {
            (watched.get_mut().profiles.insert(profile.to_owned()), false)
        }
        std::collections::hash_map::Entry::Vacant(watched) => {
            watched.insert(CookieStoreWatch {
                store: store(),
                profiles: HashSet::from([profile.to_owned()]),
            });
            (true, true)
        }
    }
}

pub fn unwatch_cookie_store<S>(
    stores: &mut HashMap<usize, CookieStoreWatch<S>>,
    profile: &str,
) -> Option<S> {
    let key = stores.iter_mut().find_map(|(key, watched)| {
        (watched.profiles.remove(profile) && watched.profiles.is_empty()).then_some(*key)
    })?;
    stores.remove(&key).map(|watched| watched.store)
}

#[cfg(feature = "test-hooks")]
impl<S> CookieStoreWatch<S> {
    pub fn profiles(&self) -> &HashSet<String> {
        &self.profiles
    }
}
