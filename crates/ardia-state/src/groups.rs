use crate::ids::{GroupId, ProfileId, TabId, WindowId};
use crate::json::{self, Fields};
use crate::macros::string_enum;
use crate::model::Millis;
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

string_enum!(GroupColor {
    Grey = "grey",
    Blue = "blue",
    Red = "red",
    Yellow = "yellow",
    Green = "green",
    Pink = "pink",
    Purple = "purple",
    Cyan = "cyan",
    Orange = "orange",
    NoColor = "none",
} default NoColor);

fn group_color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<GroupColor>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value.as_str().and_then(GroupColor::from_key))
}

pub const FOLDER_LOOKS: &str = "folderLooks";
const MAX_FOLDER_LOOK_TEXT: usize = 1024;

pub(crate) fn bounded_folder_looks(table: &Value) -> Option<Value> {
    let rows: serde_json::Map<String, Value> = table
        .as_object()?
        .iter()
        .filter(|(folder, _)| !folder.is_empty() && folder.len() <= MAX_FOLDER_LOOK_TEXT)
        .filter_map(|(folder, row)| Some((folder.clone(), bounded_folder_look(row)?)))
        .collect();
    (!rows.is_empty()).then_some(Value::Object(rows))
}

fn bounded_folder_look(row: &Value) -> Option<Value> {
    let row = row.as_object()?;
    let text = |key: &str| match row.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) if s.len() <= MAX_FOLDER_LOOK_TEXT => Some(Some(s.clone())),
        _ => None,
    };
    let color = match row.get("color") {
        None | Some(Value::Null) => None,
        Some(Value::String(key)) => Some(GroupColor::from_key(key)?),
        _ => return None,
    };
    FolderLook::new(text("icon")?, color)?;
    text("engine")?;
    let kept: serde_json::Map<String, Value> = ["icon", "color", "engine"]
        .into_iter()
        .filter_map(|key| Some((key.to_owned(), row.get(key)?.clone())))
        .collect();
    Some(Value::Object(kept))
}

#[derive(Clone, Debug, PartialEq)]
pub struct FolderLook {
    pub icon: Option<String>,
    pub color: Option<GroupColor>,
}

impl FolderLook {
    pub fn new(icon: Option<String>, color: Option<GroupColor>) -> Option<Self> {
        let icon = icon.filter(|icon| !icon.trim().is_empty());
        (icon.is_some() || color.is_some()).then_some(Self { icon, color })
    }

    pub fn of(group: &TabGroup) -> Option<Self> {
        Self::new(group.icon.clone(), group.color)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabGroup {
    pub id: GroupId,
    pub window_id: WindowId,
    pub profile_id: ProfileId,
    #[serde(default, deserialize_with = "json::lenient")]
    pub name: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub icon: Option<String>,
    #[serde(default, deserialize_with = "group_color")]
    pub color: Option<GroupColor>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub collapsed: bool,
    #[serde(default, deserialize_with = "json::lenient")]
    pub pinned: bool,
    pub tab_ids: Vec<TabId>,
    #[serde(default, deserialize_with = "json::millis")]
    pub created_at: Millis,
    #[serde(
        default,
        skip_serializing_if = "json::is_false",
        serialize_with = "json::serialize_true",
        deserialize_with = "json::true_flag"
    )]
    pub auto_ungroup: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub pinned_opener_id: Option<TabId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub pin_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub parent_id: Option<GroupId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub shown_tab_ids: Option<Vec<TabId>>,
    #[serde(flatten)]
    pub extra: Fields,
}

impl TabGroup {
    pub fn new(
        id: GroupId,
        window_id: WindowId,
        profile_id: ProfileId,
        tab_ids: Vec<TabId>,
        now: Millis,
    ) -> Self {
        TabGroup {
            id,
            window_id,
            profile_id,
            name: String::new(),
            icon: None,
            color: None,
            collapsed: false,
            pinned: false,
            tab_ids,
            created_at: now,
            auto_ungroup: false,
            pinned_opener_id: None,
            pin_key: None,
            parent_id: None,
            shown_tab_ids: None,
            extra: Fields::new(),
        }
    }

    pub fn pin_key(&self) -> &str {
        self.pin_key.as_deref().unwrap_or(self.id.as_str())
    }

    pub fn row_is_valid(row: &Value) -> bool {
        let Some(fields) = row.as_object() else {
            return false;
        };
        json::own_id(fields.get("id"))
            && json::own_id(fields.get("windowId"))
            && json::own_id(fields.get("profileId"))
            && json::string_list(fields.get("tabIds"))
    }

    pub fn dissolves_when_alone(&self) -> bool {
        self.auto_ungroup && self.pinned_opener_id.is_none() && !self.pinned
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedGroupInfo {
    pub id: GroupId,
    #[serde(default, deserialize_with = "json::lenient")]
    pub name: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub icon: Option<String>,
    #[serde(default, deserialize_with = "group_color")]
    pub color: Option<GroupColor>,
    #[serde(
        default,
        skip_serializing_if = "json::is_false",
        serialize_with = "json::serialize_true",
        deserialize_with = "json::true_flag"
    )]
    pub pinned: bool,
    #[serde(
        default,
        skip_serializing_if = "json::is_false",
        deserialize_with = "json::true_flag"
    )]
    pub auto_ungroup: bool,
    #[serde(flatten)]
    pub extra: Fields,
}

pub type Groups = IndexMap<GroupId, Arc<TabGroup>>;

pub const MAX_GROUP_DEPTH: usize = 32;

pub fn ancestors(groups: &Groups, id: &str) -> Vec<GroupId> {
    let mut seen: Vec<GroupId> = Vec::new();
    let mut visited: HashSet<&str> = HashSet::from([id]);
    let mut at = groups.get(id);
    while let Some(group) = at {
        let Some(parent) = group
            .parent_id
            .as_ref()
            .filter(|p| groups.contains_key(p.as_str()))
        else {
            break;
        };
        if !visited.insert(parent.as_str()) {
            break;
        }
        seen.push(parent.clone());
        at = groups.get(parent.as_str());
    }
    seen
}

enum DepthHit {
    Root,
    Known(usize),
    Cycle(usize),
}

fn depths_by_index(groups: &Groups) -> Vec<usize> {
    const UNSET: usize = usize::MAX;
    let mut known = vec![UNSET; groups.len()];
    let mut in_path = vec![UNSET; groups.len()];
    let mut path: Vec<usize> = Vec::new();
    for start in 0..groups.len() {
        if known[start] != UNSET {
            continue;
        }
        let mut at = start;
        let hit = loop {
            if known[at] != UNSET {
                break DepthHit::Known(known[at]);
            }
            if in_path[at] != UNSET {
                break DepthHit::Cycle(in_path[at]);
            }
            in_path[at] = path.len();
            path.push(at);
            match groups[at]
                .parent_id
                .as_ref()
                .and_then(|p| groups.get_index_of(p.as_str()))
            {
                Some(parent) => at = parent,
                None => break DepthHit::Root,
            }
        };
        match hit {
            DepthHit::Root => {
                for (depth, &idx) in path.iter().rev().enumerate() {
                    known[idx] = depth;
                }
            }
            DepthHit::Known(base) => {
                for (i, &idx) in path.iter().rev().enumerate() {
                    known[idx] = base + 1 + i;
                }
            }
            DepthHit::Cycle(cycle_start) => {
                let cycle_depth = path.len() - cycle_start - 1;
                for &idx in &path[cycle_start..] {
                    known[idx] = cycle_depth;
                }
                for (i, &idx) in path[..cycle_start].iter().rev().enumerate() {
                    known[idx] = cycle_depth + 1 + i;
                }
            }
        }
        for &idx in &path {
            in_path[idx] = UNSET;
        }
        path.clear();
    }
    known
}

fn depths(groups: &Groups) -> HashMap<&str, usize> {
    let by_index = depths_by_index(groups);
    groups
        .keys()
        .zip(by_index)
        .map(|(id, depth)| (id.as_str(), depth))
        .collect()
}

fn on_loops(groups: &Groups) -> HashSet<&str> {
    let mut settled: HashSet<&str> = HashSet::with_capacity(groups.len());
    let mut looped: HashSet<&str> = HashSet::new();
    for start in groups.keys() {
        let mut path: Vec<&str> = Vec::new();
        let mut on_path: HashMap<&str, usize> = HashMap::new();
        let mut at = Some(start.as_str());
        while let Some(id) = at {
            if settled.contains(id) {
                break;
            }
            if let Some(from) = on_path.get(id) {
                looped.extend(path[*from..].iter().copied());
                break;
            }
            on_path.insert(id, path.len());
            path.push(id);
            at = groups[id]
                .parent_id
                .as_ref()
                .map(|p| p.as_str())
                .filter(|p| groups.contains_key(*p));
        }
        settled.extend(path);
    }
    looped
}

pub fn fold_past_the_limit(groups: &mut Groups) -> bool {
    let deep: Vec<(GroupId, GroupId)> = {
        let depth = depths(groups);
        if depth.values().all(|d| *d <= MAX_GROUP_DEPTH) {
            return false;
        }
        let mut keeper: HashMap<&str, &str> = HashMap::new();
        let mut ordered: Vec<(&str, usize)> = depth
            .iter()
            .filter(|(_, d)| **d > MAX_GROUP_DEPTH)
            .map(|(id, d)| (*id, *d))
            .collect();
        ordered.sort_by_key(|(_, d)| *d);
        for (id, _) in &ordered {
            let parent = groups[*id]
                .parent_id
                .as_ref()
                .map(|p| p.as_str())
                .unwrap_or_default();
            let held_by = if depth.get(parent) == Some(&MAX_GROUP_DEPTH) {
                parent
            } else {
                keeper.get(parent).copied().unwrap_or(parent)
            };
            keeper.insert(id, held_by);
        }
        ordered
            .iter()
            .map(|(id, _)| (GroupId::new(id), GroupId::new(keeper[id])))
            .collect()
    };
    let mut gathered: HashMap<GroupId, Vec<TabId>> = HashMap::new();
    for (id, keeper) in &deep {
        if let Some(g) = groups.get(id) {
            gathered
                .entry(keeper.clone())
                .or_default()
                .extend(g.tab_ids.iter().cloned());
        }
    }
    for (keeper, tabs) in gathered {
        if let Some(holder) = groups.get_mut(&keeper) {
            let held: HashSet<TabId> = holder.tab_ids.iter().cloned().collect();
            let mut added: HashSet<TabId> = HashSet::new();
            let missing: Vec<TabId> = tabs
                .into_iter()
                .filter(|t| !held.contains(t) && added.insert(t.clone()))
                .collect();
            if !missing.is_empty() {
                Arc::make_mut(holder).tab_ids.extend(missing);
            }
        }
    }
    let gone: HashSet<GroupId> = deep.into_iter().map(|(id, _)| id).collect();
    groups.retain(|id, _| !gone.contains(id));
    true
}

pub fn depth(groups: &Groups, id: &str) -> usize {
    ancestors(groups, id).len()
}

pub fn subtree_height(groups: &Groups, id: &str) -> usize {
    let below = descendants(groups, id);
    if below.is_empty() {
        return 0;
    }
    let depth = depths(groups);
    let top = depth.get(id).copied().unwrap_or(0);
    below
        .iter()
        .filter_map(|d| depth.get(d.as_str()))
        .map(|d| d.saturating_sub(top))
        .max()
        .unwrap_or(0)
}

pub fn root(groups: &Groups, id: &str) -> Option<GroupId> {
    ancestors(groups, id)
        .pop()
        .or_else(|| groups.contains_key(id).then(|| GroupId::new(id)))
}

pub fn descendants(groups: &Groups, id: &str) -> Vec<GroupId> {
    let mut children: HashMap<&str, Vec<&GroupId>> = HashMap::new();
    for group in groups.values() {
        if let Some(parent) = &group.parent_id {
            children.entry(parent.as_str()).or_default().push(&group.id);
        }
    }
    let mut seen: HashSet<&str> = HashSet::from([id]);
    let mut out = Vec::new();
    let mut stack: Vec<&str> = vec![id];
    while let Some(at) = stack.pop() {
        for child in children.get(at).into_iter().flatten() {
            if seen.insert(child.as_str()) {
                out.push((*child).clone());
                stack.push(child.as_str());
            }
        }
    }
    out
}

pub fn innermost_group_of(groups: &Groups, tab: &str) -> Option<GroupId> {
    group_index(groups).innermost.get(tab).cloned()
}

pub fn in_pinned_group(groups: &Groups, tab: &str) -> bool {
    group_index(groups).pinned.contains(tab)
}

#[derive(Default)]
pub struct GroupIndex {
    pub innermost: HashMap<TabId, GroupId>,
    pub pinned: HashSet<TabId>,
}

const GROUP_INDEXES_KEPT: usize = 4;

struct KeptGroupIndex {
    owner: Option<std::sync::Weak<Groups>>,
    seen: Vec<Arc<TabGroup>>,
    index: Arc<GroupIndex>,
}

thread_local! {
    static GROUP_INDEX: std::cell::RefCell<Vec<KeptGroupIndex>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static EMPTY_GROUP_INDEX: Arc<GroupIndex> = Arc::new(GroupIndex::default());
}

fn empty_group_index() -> Arc<GroupIndex> {
    EMPTY_GROUP_INDEX.with(Arc::clone)
}

fn same_owner(owner: &Option<std::sync::Weak<Groups>>, ptr: *const Groups) -> bool {
    owner
        .as_ref()
        .is_some_and(|w| w.strong_count() > 0 && std::ptr::eq(w.as_ptr(), ptr))
}

fn same_groups(seen: &[Arc<TabGroup>], groups: &Groups) -> bool {
    seen.len() == groups.len()
        && seen
            .iter()
            .zip(groups.values())
            .all(|(seen, group)| Arc::ptr_eq(seen, group))
}

fn promote_kept(kept: &mut Vec<KeptGroupIndex>, at: usize) -> Arc<GroupIndex> {
    if at + 1 != kept.len() {
        let hit = kept.remove(at);
        kept.push(hit);
    }
    Arc::clone(&kept[kept.len() - 1].index)
}

pub fn group_index(groups: &Groups) -> Arc<GroupIndex> {
    if groups.is_empty() {
        return empty_group_index();
    }
    let ptr = groups as *const Groups;
    GROUP_INDEX.with(|cell| {
        let mut kept = cell.borrow_mut();
        if let Some(at) = kept
            .iter()
            .rposition(|entry| same_owner(&entry.owner, ptr) || same_groups(&entry.seen, groups))
        {
            return promote_kept(&mut kept, at);
        }
        let index = Arc::new(GroupIndex {
            innermost: build_innermost_index(groups),
            pinned: pinned_group_members(groups),
        });
        let seen = groups.values().cloned().collect();
        kept.push(KeptGroupIndex {
            owner: None,
            seen,
            index: Arc::clone(&index),
        });
        let over = kept.len().saturating_sub(GROUP_INDEXES_KEPT);
        kept.drain(..over);
        index
    })
}

pub fn group_index_arc(groups: &Arc<Groups>) -> Arc<GroupIndex> {
    if groups.is_empty() {
        return empty_group_index();
    }
    let ptr = Arc::as_ptr(groups);
    GROUP_INDEX.with(|cell| {
        let mut kept = cell.borrow_mut();
        if let Some(at) = kept.iter().rposition(|entry| same_owner(&entry.owner, ptr)) {
            return promote_kept(&mut kept, at);
        }
        if let Some(at) = kept
            .iter()
            .rposition(|entry| same_groups(&entry.seen, groups))
        {
            kept[at].owner = Some(Arc::downgrade(groups));
            return promote_kept(&mut kept, at);
        }
        let index = Arc::new(GroupIndex {
            innermost: build_innermost_index(groups),
            pinned: pinned_group_members(groups),
        });
        let seen = groups.values().cloned().collect();
        kept.push(KeptGroupIndex {
            owner: Some(Arc::downgrade(groups)),
            seen,
            index: Arc::clone(&index),
        });
        let over = kept.len().saturating_sub(GROUP_INDEXES_KEPT);
        kept.drain(..over);
        index
    })
}

thread_local! {
    static INNERMOST_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn innermost_index_builds() -> u64 {
    INNERMOST_BUILDS.with(std::cell::Cell::get)
}

fn build_innermost_index(groups: &Groups) -> HashMap<TabId, GroupId> {
    INNERMOST_BUILDS.with(|builds| builds.set(builds.get() + 1));
    if groups.is_empty() {
        return HashMap::new();
    }
    let mut out: HashMap<TabId, GroupId> = HashMap::new();
    if groups.values().all(|g| g.parent_id.is_none()) {
        for group in groups.values() {
            for tab in &group.tab_ids {
                out.insert(tab.clone(), group.id.clone());
            }
        }
        return out;
    }
    let depth_of = depths_by_index(groups);
    let mut order: Vec<(usize, &Arc<TabGroup>)> = groups
        .values()
        .enumerate()
        .map(|(i, g)| (depth_of[i], g))
        .collect();
    order.sort_by_key(|(d, _)| *d);
    for (_, group) in order {
        for tab in &group.tab_ids {
            out.insert(tab.clone(), group.id.clone());
        }
    }
    out
}

pub fn pinned_group_members(groups: &Groups) -> HashSet<TabId> {
    groups
        .values()
        .filter(|g| g.pinned)
        .flat_map(|g| g.tab_ids.iter().cloned())
        .collect()
}

pub fn reparent(next: &mut Groups, was: &Groups) {
    let orphans: Vec<(GroupId, Option<GroupId>)> = next
        .values()
        .filter_map(|g| {
            let parent = g.parent_id.as_ref()?;
            if next.contains_key(parent.as_str()) {
                return None;
            }
            let mut up = was.get(parent.as_str()).and_then(|p| p.parent_id.clone());
            let mut guard = 0;
            while let Some(candidate) = &up {
                if next.contains_key(candidate.as_str()) || guard > was.len() {
                    break;
                }
                up = was
                    .get(candidate.as_str())
                    .and_then(|p| p.parent_id.clone());
                guard += 1;
            }
            Some((g.id.clone(), up.filter(|u| next.contains_key(u.as_str()))))
        })
        .collect();
    for (id, parent) in orphans {
        if let Some(group) = next.get_mut(id.as_str()) {
            Arc::make_mut(group).parent_id = parent;
        }
    }
}

pub fn common_group(groups: &Groups, tabs: &[TabId]) -> Option<GroupId> {
    let mut best: Option<(&GroupId, usize)> = None;
    for g in groups.values() {
        if tabs.is_empty() || !tabs.iter().all(|t| g.tab_ids.contains(t)) {
            continue;
        }
        let at = depth(groups, g.id.as_str());
        if best.is_none_or(|(_, d)| at > d) {
            best = Some((&g.id, at));
        }
    }
    best.map(|(id, _)| id.clone())
}

pub fn hold_in_ancestors(groups: &mut Groups, group: &GroupId, tabs: &[TabId]) {
    for id in ancestors(groups, group.as_str()) {
        let Some(holder) = groups.get_mut(&id) else {
            continue;
        };
        let missing: Vec<TabId> = tabs
            .iter()
            .filter(|t| !holder.tab_ids.contains(t))
            .cloned()
            .collect();
        if !missing.is_empty() {
            Arc::make_mut(holder).tab_ids.extend(missing);
        }
    }
}

pub fn leave_groups(groups: &Groups, gone: &HashSet<TabId>) -> Groups {
    leave_groups_keeping(groups, gone, &HashSet::new())
}

pub fn leave_groups_keeping(
    groups: &Groups,
    gone: &HashSet<TabId>,
    keep: &HashSet<GroupId>,
) -> Groups {
    if !groups
        .values()
        .any(|g| !keep.contains(&g.id) && g.tab_ids.iter().any(|t| gone.contains(t)))
    {
        return groups.clone();
    }
    let mut next = Groups::new();
    for (id, group) in groups {
        if keep.contains(id) {
            next.insert(id.clone(), Arc::clone(group));
            continue;
        }
        let tab_ids: Vec<TabId> = group
            .tab_ids
            .iter()
            .filter(|t| !gone.contains(*t))
            .cloned()
            .collect();
        if tab_ids.len() == group.tab_ids.len() {
            next.insert(id.clone(), Arc::clone(group));
        } else if tab_ids.len() > usize::from(group.dissolves_when_alone()) {
            let mut kept = (**group).clone();
            kept.tab_ids = tab_ids;
            next.insert(id.clone(), Arc::new(kept));
        }
    }
    reparent(&mut next, groups);
    next
}

pub fn nest_groups(groups: &Groups) -> Groups {
    let mut next = groups.clone();
    let looped = on_loops(groups);
    let broken: Vec<GroupId> = groups
        .values()
        .filter(|g| {
            g.parent_id
                .as_ref()
                .is_some_and(|p| match groups.get(p.as_str()) {
                    Some(parent) => {
                        parent.window_id != g.window_id
                            || parent.profile_id != g.profile_id
                            || looped.contains(g.id.as_str())
                    }
                    None => true,
                })
        })
        .map(|g| g.id.clone())
        .collect();
    drop(looped);
    for id in &broken {
        if let Some(g) = next.get_mut(id) {
            Arc::make_mut(g).parent_id = None;
        }
    }
    fold_past_the_limit(&mut next);
    let depth_of = depths(&next);
    let mut nested: Vec<(GroupId, usize)> = next
        .values()
        .filter(|g| g.parent_id.is_some())
        .map(|g| (g.id.clone(), depth_of[g.id.as_str()]))
        .collect();
    drop(depth_of);
    nested.sort_by_key(|(_, d)| std::cmp::Reverse(*d));
    for (id, _) in &nested {
        let child = Arc::clone(&next[id]);
        let Some(parent) = child.parent_id.as_ref().and_then(|p| next.get_mut(p)) else {
            continue;
        };
        let missing: Vec<TabId> = child
            .tab_ids
            .iter()
            .filter(|t| !parent.tab_ids.contains(t))
            .cloned()
            .collect();
        if !missing.is_empty() {
            Arc::make_mut(parent).tab_ids.extend(missing);
        }
    }
    for (id, _) in nested.iter().rev() {
        let pinned = next[id]
            .parent_id
            .as_ref()
            .and_then(|p| next.get(p))
            .is_some_and(|p| p.pinned);
        if next[id].pinned != pinned {
            Arc::make_mut(next.get_mut(id).expect("nested group")).pinned = pinned;
        }
    }
    let mut holders: IndexMap<TabId, Vec<GroupId>> = IndexMap::new();
    for g in next.values() {
        for t in &g.tab_ids {
            holders.entry(t.clone()).or_default().push(g.id.clone());
        }
    }
    let mut leaving: HashMap<GroupId, HashSet<TabId>> = HashMap::new();
    for (tab, ids) in holders.iter().filter(|(_, ids)| ids.len() > 1) {
        let deepest = ids
            .iter()
            .max_by_key(|g| depth(&next, g.as_str()))
            .cloned()
            .expect("a holder");
        let chain = ancestors(&next, deepest.as_str());
        for id in ids.iter().filter(|g| **g != deepest && !chain.contains(g)) {
            leaving.entry(id.clone()).or_default().insert(tab.clone());
        }
    }
    for (id, gone) in leaving {
        if let Some(g) = next.get_mut(&id) {
            Arc::make_mut(g).tab_ids.retain(|t| !gone.contains(t));
        }
    }
    let emptied: Vec<GroupId> = next
        .values()
        .filter(|g| g.tab_ids.is_empty())
        .map(|g| g.id.clone())
        .collect();
    if emptied.is_empty() {
        return next;
    }
    let settled = next.clone();
    for id in &emptied {
        next.shift_remove(id);
    }
    reparent(&mut next, &settled);
    next
}

fn group_tabs_ordered(tab_ids: &[TabId], at: &HashMap<&TabId, usize>) -> bool {
    tab_ids
        .windows(2)
        .all(|pair| match (at.get(&pair[0]), at.get(&pair[1])) {
            (Some(a), Some(b)) => a < b,
            _ => false,
        })
        && tab_ids.iter().all(|t| at.contains_key(t))
}

pub fn synced_group_order(
    groups: &Groups,
    window: &WindowId,
    tab_order: &[TabId],
) -> Option<Groups> {
    if !groups.values().any(|g| &g.window_id == window) {
        return None;
    }
    let at: HashMap<&TabId, usize> = tab_order
        .iter()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    let mut next: Option<Groups> = None;
    for (id, group) in groups {
        if &group.window_id != window || group_tabs_ordered(&group.tab_ids, &at) {
            continue;
        }
        let members: HashSet<&TabId> = group.tab_ids.iter().collect();
        let tab_ids: Vec<TabId> = tab_order
            .iter()
            .filter(|t| members.contains(t))
            .cloned()
            .collect();
        if tab_ids != group.tab_ids {
            let out = next.get_or_insert_with(|| groups.clone());
            if let Some(target) = out.get_mut(id) {
                Arc::make_mut(target).tab_ids = tab_ids;
            }
        }
    }
    next
}

pub fn sync_group_order(groups: &mut Groups, window: &WindowId, tab_order: &[TabId]) {
    if !groups.values().any(|g| &g.window_id == window) {
        return;
    }
    let at: HashMap<&TabId, usize> = tab_order
        .iter()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    for group in groups.values_mut() {
        if &group.window_id != window || group_tabs_ordered(&group.tab_ids, &at) {
            continue;
        }
        let members: HashSet<&TabId> = group.tab_ids.iter().collect();
        let tab_ids = tab_order
            .iter()
            .filter(|t| members.contains(t))
            .cloned()
            .collect();
        Arc::make_mut(group).tab_ids = tab_ids;
    }
}

pub fn place_block(tab_ids: &[TabId], block: &[TabId]) -> Vec<TabId> {
    let members: HashSet<&TabId> = block.iter().collect();
    let Some(first) = tab_ids.iter().position(|t| members.contains(t)) else {
        return tab_ids.to_vec();
    };
    let mut rest: Vec<TabId> = tab_ids
        .iter()
        .filter(|t| !members.contains(t))
        .cloned()
        .collect();
    let before = tab_ids[..first]
        .iter()
        .filter(|t| !members.contains(t))
        .count();
    rest.splice(before..before, block.iter().cloned());
    rest
}

pub fn place_groups(mut tab_ids: Vec<TabId>, groups: &Groups, window: &WindowId) -> Vec<TabId> {
    let mut own: Vec<(usize, &Arc<TabGroup>)> = groups
        .values()
        .enumerate()
        .filter(|(_, g)| &g.window_id == window)
        .collect();
    if own.is_empty() {
        return tab_ids;
    }
    if own.len() > 1 && groups.values().any(|g| g.parent_id.is_some()) {
        let depth_of = depths_by_index(groups);
        own.sort_by_key(|(i, _)| depth_of[*i]);
    }
    let mut at: HashMap<TabId, usize> = tab_ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), i))
        .collect();
    for (_, group) in own {
        let mut low = usize::MAX;
        let mut high = 0usize;
        let mut count = 0usize;
        for tab in &group.tab_ids {
            if let Some(&pos) = at.get(tab) {
                low = low.min(pos);
                high = high.max(pos);
                count += 1;
            }
        }
        if count == 0 || high - low + 1 == count {
            continue;
        }
        let members: HashSet<&TabId> = group.tab_ids.iter().collect();
        let span = &mut tab_ids[low..=high];
        let mut reordered = Vec::with_capacity(span.len());
        for tab in span.iter() {
            if members.contains(tab) {
                reordered.push(tab.clone());
            }
        }
        for tab in span.iter() {
            if !members.contains(tab) {
                reordered.push(tab.clone());
            }
        }
        span.clone_from_slice(&reordered);
        for (offset, id) in tab_ids[low..=high].iter().enumerate() {
            if let Some(slot) = at.get_mut(id) {
                *slot = low + offset;
            }
        }
    }
    tab_ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn group(id: &str, parent: Option<&str>, tabs: &[&str]) -> (GroupId, Arc<TabGroup>) {
        let mut g = TabGroup::new(
            GroupId::new(id),
            WindowId::new("w"),
            ProfileId::default_profile(),
            tabs.iter().map(|t| TabId::new(*t)).collect(),
            0,
        );
        g.parent_id = parent.map(GroupId::new);
        (GroupId::new(id), Arc::new(g))
    }

    fn ids(list: &[&str]) -> Vec<TabId> {
        list.iter().map(|t| TabId::new(*t)).collect()
    }

    fn innermost_by_scan(groups: &Groups, tab: &str) -> Option<GroupId> {
        groups
            .values()
            .filter(|g| g.tab_ids.iter().any(|t| t == tab))
            .max_by_key(|g| depth(groups, g.id.as_str()))
            .map(|g| g.id.clone())
    }

    #[test]
    fn the_innermost_index_answers_as_the_scan_did_and_follows_changes() {
        let mut groups: Groups = [
            group("outer", None, &["1", "2", "3"]),
            group("inner", Some("outer"), &["2", "3"]),
            group("deep", Some("inner"), &["3"]),
            group("twin", Some("outer"), &["3", "4"]),
            group("loop-a", Some("loop-b"), &["5"]),
            group("loop-b", Some("loop-a"), &["5"]),
        ]
        .into_iter()
        .collect();
        for tab in ["1", "2", "3", "4", "5", "6"] {
            assert_eq!(
                innermost_group_of(&groups, tab),
                innermost_by_scan(&groups, tab),
                "{tab}"
            );
        }
        let (id, moved) = group("deep", Some("inner"), &["2"]);
        groups.insert(id, moved);
        for tab in ["2", "3"] {
            assert_eq!(
                innermost_group_of(&groups, tab),
                innermost_by_scan(&groups, tab),
                "{tab}"
            );
        }
        assert_eq!(innermost_group_of(&groups, "2"), Some(GroupId::new("deep")));
    }

    #[test]
    fn alternating_between_two_group_sets_builds_each_index_once() {
        let (id, outer) = group("alternate-outer", None, &["a1", "a2"]);
        let before: Groups = [(id.clone(), outer.clone())].into_iter().collect();
        let mut renamed = (*outer).clone();
        renamed.name = "Renamed".into();
        let after: Groups = [(id, Arc::new(renamed))].into_iter().collect();
        innermost_group_of(&before, "a1");
        innermost_group_of(&after, "a1");
        let built = innermost_index_builds();
        for _ in 0..50 {
            innermost_group_of(&before, "a2");
            innermost_group_of(&after, "a2");
        }
        assert_eq!(innermost_index_builds(), built);
    }

    #[test]
    fn pinned_membership_follows_the_groups_pinned_flag() {
        let (outer_id, outer) = group("outer", None, &["1", "2"]);
        let (inner_id, inner) = group("inner", Some("outer"), &["2", "3"]);
        let mut groups: Groups = [(outer_id.clone(), outer), (inner_id, inner)]
            .into_iter()
            .collect();
        assert!(!in_pinned_group(&groups, "1"));
        let mut pinned = (*groups[&outer_id]).clone();
        pinned.pinned = true;
        groups.insert(outer_id, Arc::new(pinned));
        assert!(in_pinned_group(&groups, "1"));
        assert!(in_pinned_group(&groups, "2"));
        assert!(!in_pinned_group(&groups, "3"));
    }

    #[test]
    fn real_group_rows_round_trip() {
        let row = json!({"collapsed": true, "color": null, "createdAt": 1795624452667u64, "icon": null, "id": "g-1", "name": "Kyrra", "parentId": "g-0", "pinned": true, "profileId": "default", "tabIds": ["tab-a", "tab-b"], "windowId": "w-1"});
        assert!(TabGroup::row_is_valid(&row));
        let g: TabGroup = serde_json::from_value(row.clone()).unwrap();
        assert_eq!(serde_json::to_value(&g).unwrap(), row);
        let bad: TabGroup = serde_json::from_value(
            json!({"id": "g", "windowId": "w", "profileId": "p", "tabIds": [], "color": "magenta"}),
        )
        .unwrap();
        assert_eq!(bad.color, None);
    }

    #[test]
    fn nesting_walks_survive_cycles() {
        let groups: Groups = [
            group("a", None, &["1"]),
            group("b", Some("a"), &["1"]),
            group("c", Some("b"), &["1"]),
            group("x", Some("y"), &[]),
            group("y", Some("x"), &[]),
        ]
        .into_iter()
        .collect();
        assert_eq!(depth(&groups, "c"), 2);
        assert_eq!(root(&groups, "c").unwrap().as_str(), "a");
        assert_eq!(descendants(&groups, "a").len(), 2);
        assert!(depth(&groups, "x") <= 2);
        assert_eq!(innermost_group_of(&groups, "1").unwrap().as_str(), "c");
    }

    #[test]
    fn leaving_groups_drops_empty_ones_and_reparents_children() {
        let groups: Groups = [
            group("a", None, &["1"]),
            group("b", Some("a"), &["2"]),
            group("c", Some("b"), &["3"]),
        ]
        .into_iter()
        .collect();
        let left = leave_groups(&groups, &HashSet::from([TabId::new("2")]));
        assert!(!left.contains_key("b"));
        assert_eq!(left["c"].parent_id.as_ref().unwrap().as_str(), "a");
    }

    #[test]
    fn group_blocks_stay_contiguous() {
        let groups: Groups = [group("a", None, &["2", "4"])].into_iter().collect();
        let placed = place_groups(
            ids(&["1", "2", "3", "4", "5"]),
            &groups,
            &WindowId::new("w"),
        );
        assert_eq!(placed, ids(&["1", "2", "4", "3", "5"]));
        let mut synced = groups;
        sync_group_order(&mut synced, &WindowId::new("w"), &ids(&["4", "1", "2"]));
        assert_eq!(synced["a"].tab_ids, ids(&["4", "2"]));
    }

    #[test]
    fn depths_by_index_handles_deep_child_first_chains_and_cycle_tails() {
        const CHAIN_LEN: usize = 2000;
        let mut groups = Groups::new();
        for i in (0..CHAIN_LEN).rev() {
            let id = format!("g-{i}");
            let parent = (i > 0).then(|| format!("g-{}", i - 1));
            let (gid, g) = group(&id, parent.as_deref(), &[]);
            groups.insert(gid, g);
        }
        let extra = [
            group("tail-1", Some("tail-0"), &[]),
            group("tail-0", Some("cyc-0"), &[]),
            group("cyc-0", Some("cyc-1"), &[]),
            group("cyc-1", Some("cyc-0"), &[]),
            group("self", Some("self"), &[]),
        ];
        for (gid, g) in extra {
            groups.insert(gid, g);
        }

        let by_index = depths_by_index(&groups);
        for i in 0..CHAIN_LEN {
            let id = format!("g-{i}");
            let idx = groups.get_index_of(id.as_str()).unwrap();
            assert_eq!(by_index[idx], i);
        }
        for (id, expected) in [
            ("tail-1", 3),
            ("tail-0", 2),
            ("cyc-0", 1),
            ("cyc-1", 1),
            ("self", 0),
        ] {
            let idx = groups.get_index_of(id).unwrap();
            assert_eq!(by_index[idx], expected, "{id}");
            assert_eq!(by_index[idx], depth(&groups, id), "{id}");
        }
    }

    #[test]
    fn build_innermost_index_sizes_to_distinct_tabs_not_ancestor_memberships() {
        let tabs: Vec<String> = (0..64).map(|i| format!("t-{i}")).collect();
        let tab_refs: Vec<&str> = tabs.iter().map(String::as_str).collect();
        let mut groups = Groups::new();
        for level in 0..=MAX_GROUP_DEPTH {
            let id = format!("nested-{level}");
            let parent = (level > 0).then(|| format!("nested-{}", level - 1));
            let (gid, g) = group(&id, parent.as_deref(), &tab_refs);
            groups.insert(gid, g);
        }
        let innermost = build_innermost_index(&groups);
        assert_eq!(innermost.len(), tabs.len());
        assert_eq!(
            innermost.get("t-0"),
            Some(&GroupId::new(format!("nested-{MAX_GROUP_DEPTH}")))
        );
        assert!(innermost.capacity() < tabs.len() * 4);
    }
}
