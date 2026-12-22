use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ardia_state::actions::same_address;
use ardia_state::sync_engine::IndexMap;
use ardia_state::sync_engine::scope::{ApplyRecords, ScopeState};
use ardia_state::{BrowserState, ProfileId};
use serde_json::Value;

use super::{PIN_GROUP, PIN_NEST_GROUP, PIN_NEST_TAB, PIN_TAB};
use crate::adapters::CycleContext;

pub fn joining(state: &ScopeState) -> bool {
    state.await_remote == Some(true) && !state.joined
}

pub fn pair_up<L, R>(
    locals: &[L],
    remotes: &[R],
    same: impl Fn(&L, &R) -> bool,
) -> Vec<(usize, usize)> {
    let mut taken = vec![false; locals.len()];
    let mut pairs = Vec::with_capacity(locals.len().min(remotes.len()));
    for (r, remote) in remotes.iter().enumerate() {
        if let Some(l) = (0..locals.len()).find(|&l| !taken[l] && same(&locals[l], remote)) {
            taken[l] = true;
            pairs.push((l, r));
        }
    }
    pairs
}

struct LocalPin {
    key: String,
    home: String,
    url: String,
    group: Option<String>,
}

struct RemotePin<'a> {
    key: &'a str,
    url: &'a str,
    group: Option<&'a str>,
}

fn text<'a>(v: &'a Value, field: &str) -> Option<&'a str> {
    v.get(field).and_then(Value::as_str)
}

fn unsynced(records: &ApplyRecords, prefix: &str, key: &str) -> bool {
    let k = format!("{prefix}{key}");
    !records.known(&k) && records.base(&k).is_none()
}

fn claim_keys(
    s: &mut BrowserState,
    profile: &ProfileId,
    visible: &IndexMap<String, Value>,
    records: &ApplyRecords,
) -> bool {
    let unsynced = |prefix: &str, key: &str| unsynced(records, prefix, key);
    let mut claimed = false;
    for prefix in [PIN_GROUP, PIN_NEST_GROUP] {
        loop {
            let groups = claim_groups(s, profile, visible, prefix, &unsynced);
            if groups.is_empty() {
                break;
            }
            rename_groups(s, profile, &groups);
            claimed = true;
        }
    }
    let pins = claim_pins(s, profile, visible, &unsynced);
    rename_tabs(s, profile, &pins);
    claimed || !pins.is_empty()
}

pub fn claim_in_host(cx: &CycleContext, profile: &ProfileId, records: &ApplyRecords) {
    if !joining(records.state()) {
        return;
    }
    let visible = records.state().visible("pin");
    cx.host.update_state(|orig| {
        let mut s = orig.clone();
        let claimed = claim_keys(&mut s, profile, &visible, records);
        (claimed.then_some(s), ())
    });
}

pub fn claim_unsynced<'v>(
    s: &mut BrowserState,
    profile: &ProfileId,
    visible: &'v IndexMap<String, Value>,
    records: &ApplyRecords,
) -> Cow<'v, IndexMap<String, Value>> {
    if !joining(records.state()) {
        return Cow::Borrowed(visible);
    }
    claim_keys(s, profile, visible, records);
    let kept = local_members_of_synced_groups(s, profile, visible, records);
    if kept.is_empty() {
        return Cow::Borrowed(visible);
    }
    let mut view = visible.clone();
    view.extend(kept);
    Cow::Owned(view)
}

fn local_members_of_synced_groups(
    s: &BrowserState,
    profile: &ProfileId,
    visible: &IndexMap<String, Value>,
    records: &ApplyRecords,
) -> Vec<(String, Value)> {
    let base = |key: &str| records.base(key);
    let local = super::extract::pinned_values(s, profile, &base, &HashMap::new(), records.now);
    let mut groups: HashSet<String> = visible
        .keys()
        .filter_map(|k| {
            k.strip_prefix(PIN_GROUP)
                .or_else(|| k.strip_prefix(PIN_NEST_GROUP))
        })
        .map(str::to_owned)
        .collect();
    let mut kept = Vec::new();
    let unseen = || local.iter().filter(|(k, _)| !visible.contains_key(*k));
    for (k, v) in unseen() {
        let Some(key) = k.strip_prefix(PIN_NEST_GROUP) else {
            continue;
        };
        let parent = text(v, "p").is_some_and(|g| groups.contains(g));
        if parent && unsynced(records, PIN_NEST_GROUP, key) {
            groups.insert(key.to_owned());
            kept.push((k.clone(), v.clone()));
        }
    }
    let mut kept_tabs = HashSet::new();
    for (k, v) in unseen() {
        let parent = |field: &str| text(v, field).is_some_and(|g| groups.contains(g));
        if let Some(key) = k.strip_prefix(PIN_TAB) {
            if parent("g") && unsynced(records, PIN_TAB, key) {
                kept_tabs.insert(key.to_owned());
                kept.push((k.clone(), v.clone()));
            }
        } else if let Some(key) = k.strip_prefix(PIN_NEST_TAB)
            && kept_tabs.contains(key)
            && parent("g")
        {
            kept.push((k.clone(), v.clone()));
        }
    }
    kept
}

fn claim_groups(
    s: &BrowserState,
    profile: &ProfileId,
    visible: &IndexMap<String, Value>,
    prefix: &str,
    unsynced: &dyn Fn(&str, &str) -> bool,
) -> HashMap<String, String> {
    let mine = || s.groups.values().filter(|g| g.profile_id == *profile);
    let held: HashSet<&str> = mine().map(|g| g.pin_key()).collect();
    let nested = prefix == PIN_NEST_GROUP;
    let remotes: Vec<(&str, &str, Option<&str>)> = visible
        .iter()
        .filter_map(|(k, v)| {
            let key = k.strip_prefix(prefix)?;
            let parent = text(v, "p").filter(|_| nested);
            (!held.contains(key)).then(|| (key, text(v, "n").unwrap_or_default(), parent))
        })
        .collect();
    let parent_key = |g: &ardia_state::groups::TabGroup| {
        let parent = g.parent_id.as_ref()?;
        s.groups.get(parent).map(|p| p.pin_key().to_owned())
    };
    let mut locals: Vec<(String, String, Option<String>)> = mine()
        .filter(|g| g.pinned && g.parent_id.is_some() == nested)
        .filter(|g| unsynced(prefix, g.pin_key()))
        .map(|g| (g.pin_key().to_owned(), g.name.clone(), parent_key(g)))
        .collect();
    locals.sort();
    locals.dedup_by(|a, b| a.0 == b.0);
    let same = |local: &(String, String, Option<String>), remote: &(&str, &str, Option<&str>)| {
        local.1 == remote.1 && local.2.as_deref() == remote.2
    };
    pair_up(&locals, &remotes, same)
        .into_iter()
        .map(|(l, r)| (locals[l].0.clone(), remotes[r].0.to_owned()))
        .collect()
}

fn claim_pins(
    s: &BrowserState,
    profile: &ProfileId,
    visible: &IndexMap<String, Value>,
    unsynced: &dyn Fn(&str, &str) -> bool,
) -> HashMap<String, String> {
    let mut member_of: HashMap<&str, (usize, String)> = HashMap::new();
    for g in s
        .groups
        .values()
        .filter(|g| g.pinned && g.profile_id == *profile)
    {
        let depth = ardia_state::groups::ancestors(&s.groups, g.id.as_str()).len();
        for t in &g.tab_ids {
            if member_of.get(t.as_str()).is_none_or(|(d, _)| depth > *d) {
                member_of.insert(t.as_str(), (depth, g.pin_key().to_owned()));
            }
        }
    }
    let mine = || s.tabs.values().filter(|t| t.profile_id == *profile);
    let held: HashSet<&str> = mine().map(|t| t.pin_key()).collect();
    let remotes: Vec<RemotePin> = visible
        .iter()
        .filter_map(|(k, v)| {
            let key = k.strip_prefix(PIN_TAB)?;
            let url = text(v, "u").filter(|u| !u.is_empty())?;
            let nested = visible.get(&format!("{PIN_NEST_TAB}{key}"));
            (!held.contains(key)).then(|| RemotePin {
                key,
                url,
                group: nested.and_then(|n| text(n, "g")).or_else(|| text(v, "g")),
            })
        })
        .collect();
    let mut locals: Vec<LocalPin> = mine()
        .filter(|t| t.pin.is_some() || member_of.contains_key(t.id.as_str()))
        .filter(|t| unsynced(PIN_TAB, t.pin_key()))
        .map(|t| LocalPin {
            key: t.pin_key().to_owned(),
            home: t.pin_home().to_owned(),
            url: t.url.clone(),
            group: member_of.get(t.id.as_str()).map(|(_, g)| g.clone()),
        })
        .collect();
    locals.sort_by(|a, b| a.key.cmp(&b.key));
    locals.dedup_by(|a, b| a.key == b.key);
    let same = |local: &LocalPin, remote: &RemotePin| {
        let pages: &[&String] = match local.group {
            None => &[&local.home],
            Some(_) => &[&local.home, &local.url],
        };
        local.group.as_deref() == remote.group
            && pages
                .iter()
                .any(|u| !u.is_empty() && same_address(u, remote.url))
    };
    pair_up(&locals, &remotes, same)
        .into_iter()
        .map(|(l, r)| (locals[l].key.clone(), remotes[r].key.to_owned()))
        .collect()
}

fn rename_groups(s: &mut BrowserState, profile: &ProfileId, renames: &HashMap<String, String>) {
    if renames.is_empty() {
        return;
    }
    for g in Arc::make_mut(&mut s.groups).values_mut() {
        if g.profile_id != *profile {
            continue;
        }
        let Some(to) = renames.get(g.pin_key()) else {
            continue;
        };
        let g = Arc::make_mut(g);
        g.pin_key = (*to != g.id.as_str()).then(|| to.clone());
    }
}

fn rename_tabs(s: &mut BrowserState, profile: &ProfileId, renames: &HashMap<String, String>) {
    if renames.is_empty() {
        return;
    }
    for t in Arc::make_mut(&mut s.tabs).values_mut() {
        if t.profile_id != *profile {
            continue;
        }
        let Some(to) = renames.get(t.pin_key()) else {
            continue;
        };
        let t = Arc::make_mut(t);
        t.pin_key = (*to != t.id.as_str()).then(|| to.clone());
    }
}

#[cfg(kani)]
mod proofs {
    use super::pair_up;

    #[kani::proof]
    #[kani::unwind(5)]
    fn pairing_claims_each_side_at_most_once_and_leaves_no_match_unclaimed() {
        let locals: [u8; 3] = kani::any();
        let remotes: [u8; 3] = kani::any();
        let pairs = pair_up(&locals, &remotes, |l, r| l == r);
        let mut local_used = [false; 3];
        let mut remote_used = [false; 3];
        for &(l, r) in &pairs {
            assert!(locals[l] == remotes[r]);
            assert!(!local_used[l] && !remote_used[r]);
            local_used[l] = true;
            remote_used[r] = true;
        }
        for l in 0..3 {
            for r in 0..3 {
                assert!(local_used[l] || remote_used[r] || locals[l] != remotes[r]);
            }
        }
    }
}
