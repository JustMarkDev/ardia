use super::times::Times;
use crate::TabId;
use crate::model::Millis;
use crate::state::{BrowserState, TabMap};
use crate::tab_share::family_key;
use crate::tabs::Tab;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const SHARDS: usize = 64;

#[derive(Clone, Debug, Default)]
pub struct Deselected {
    at: Times<Arc<str>, SHARDS>,
    families: Option<Arc<Families>>,
}

#[cfg(test)]
impl PartialEq for Deselected {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
    }
}

#[derive(Debug)]
struct Families {
    tabs: TabMap,
    members: Arc<HashMap<String, Vec<TabId>>>,
}

fn family_of(t: &Tab) -> (&str, &str) {
    (t.profile_id.as_str(), t.pin_key())
}

impl Families {
    fn of(tabs: &TabMap) -> Families {
        let mut members: HashMap<String, Vec<TabId>> = HashMap::with_capacity(tabs.len());
        for t in tabs.values() {
            members.entry(family_key(t)).or_default().push(t.id.clone());
        }
        Families {
            tabs: tabs.clone(),
            members: Arc::new(members),
        }
    }

    fn fit(&self, tabs: &TabMap) -> bool {
        tabs.same_ids(&self.tabs)
            && tabs.changed_ids(&self.tabs).iter().all(|id| {
                match (tabs.get(id), self.tabs.get(id)) {
                    (Some(now), Some(was)) => family_of(now) == family_of(was),
                    _ => false,
                }
            })
    }

    fn refreshed(&self, tabs: &TabMap) -> Families {
        Families {
            tabs: tabs.clone(),
            members: Arc::clone(&self.members),
        }
    }
}

impl Deselected {
    pub fn note(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        match self
            .families
            .take()
            .filter(|families| families.fit(&s.tabs))
        {
            Some(families) => self.note_within(Arc::new(families.refreshed(&s.tabs)), s, ids, at),
            None => self.note_fully(s, ids, at),
        }
    }

    fn note_fully(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        if s.tabs
            .values()
            .any(|t| t.profile_id.as_str().contains('\u{1}'))
        {
            self.note_by_encoded_keys(s, ids, at);
            return;
        }
        let families = Arc::new(Families::of(&s.tabs));
        self.at
            .retain(|key| s.tabs.contains_key(&**key) || families.members.contains_key(&**key));
        self.note_within(families, s, ids, at);
    }

    fn note_within(
        &mut self,
        families: Arc<Families>,
        s: &BrowserState,
        ids: &[TabId],
        at: Millis,
    ) {
        for t in ids.iter().filter_map(|id| s.tabs.get(id)) {
            let key = family_key(t);
            for member in families.members.get(&key).into_iter().flatten() {
                self.at.insert(Arc::from(member.as_str()), at);
            }
            self.at.insert(Arc::from(key), at);
        }
        self.families = Some(families);
    }

    fn note_by_encoded_keys(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        let open: HashSet<String> = s
            .tabs
            .values()
            .flat_map(|t| [t.id.as_str().to_owned(), family_key(t)])
            .collect();
        self.at.retain(|key| open.contains(&**key));
        let left: HashSet<String> = ids
            .iter()
            .filter_map(|id| s.tabs.get(id))
            .map(|t| family_key(t))
            .collect();
        if left.is_empty() {
            return;
        }
        for key in &left {
            self.at.insert(Arc::from(key.as_str()), at);
        }
        for t in s.tabs.values() {
            if left.contains(&family_key(t)) {
                self.at.insert(Arc::from(t.id.as_str()), at);
            }
        }
    }

    pub(super) fn of(&self, key: &str) -> Millis {
        self.at.get(key).unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> HashMap<String, Millis> {
        self.at.iter().map(|(k, at)| (k.to_string(), at)).collect()
    }
}

#[cfg(test)]
mod tests;
