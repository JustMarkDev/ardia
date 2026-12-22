use super::*;
use crate::omnibox::url::same_page;
use crate::{
    split_origins::{PaneOrigins, map_slot_ids, mirror_split},
    splits::SplitSlot,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub tab: Arc<Tab>,
    pub group: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct GroupSpec {
    pub group: Arc<TabGroup>,
    pub parent: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Section {
    pub items: Vec<Item>,
    pub groups: IndexMap<String, GroupSpec>,
    pub own: Vec<Arc<TabGroup>>,
    pub duplicate: bool,
    pub splits: Option<Vec<SplitView>>,
}

fn is_tile(t: &Tab) -> bool {
    t.pin.as_ref().is_some_and(TabPin::is_tile)
}

fn stack_at(v: &SplitView) -> Option<usize> {
    v.slots.iter().position(SplitSlot::is_stack)
}

pub(super) fn with_splits(s: &BrowserState, w: &BrowserWindow, mut x: Section) -> Section {
    let key_of: HashMap<TabId, TabId> = x
        .items
        .iter()
        .filter(|i| !is_tile(&i.tab))
        .map(|i| (i.tab.id.clone(), TabId::new(i.tab.pin_key())))
        .collect();
    let splits = s
        .splits
        .values()
        .filter(|v| v.window_id == w.id && v.tab_ids().iter().all(|id| key_of.contains_key(id)))
        .map(|v| mirror_split(v, map_slot_ids(&v.slots, |id| key_of[id].clone())))
        .filter(|v| {
            let keys = v.tab_ids();
            keys.iter().collect::<HashSet<_>>().len() == keys.len()
        })
        .collect();
    x.splits = Some(splits);
    x
}

pub(super) fn is_top_app_item(item: &Item) -> bool {
    item.group.is_none() && is_tile(&item.tab)
}

pub(super) fn top_app_items(section: &Section) -> Vec<Item> {
    section
        .items
        .iter()
        .filter(|i| is_top_app_item(i))
        .cloned()
        .collect()
}

pub(super) fn tiles_sig(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| tile_sig(&i.tab))
        .collect::<Vec<_>>()
        .join("\n")
}

const EDITABLE: usize = 7;

fn editable(t: &Tab) -> [String; EDITABLE] {
    [
        t.pinned_url.clone().unwrap_or_default(),
        t.custom_title.clone().unwrap_or_default(),
        t.custom_icon.clone().unwrap_or_default(),
        t.tile_letters.clone().unwrap_or_default(),
        format!("{:?}", t.pin),
        format!("{:?}", t.reopen_at_pinned_url),
        format!("{:?}", t.container_id),
    ]
}

fn with_edits(target: &Tab, was: &Tab, now: &Tab) -> Option<Tab> {
    let before = editable(was);
    let after = editable(now);
    if before == after {
        return None;
    }
    let mut out = target.clone();
    if before[0] != after[0] {
        out.pinned_url = now.pinned_url.clone();
        out.pinned_favicon = now.pinned_favicon.clone();
    }
    if before[1] != after[1] {
        out.custom_title = now.custom_title.clone();
    }
    if before[2] != after[2] {
        out.custom_icon = now.custom_icon.clone();
    }
    if before[3] != after[3] {
        out.tile_letters = now.tile_letters.clone();
    }
    if before[4] != after[4] {
        out.pin = now.pin.clone();
    }
    if before[5] != after[5] {
        out.reopen_at_pinned_url = now.reopen_at_pinned_url;
    }
    if before[6] != after[6] {
        out.container_id = now.container_id.clone();
    }
    Some(out)
}

pub(super) enum TileReentry {
    KeepDetails,
    UseSource,
}

fn legacy_tile_copies(parts: &[&[Item]]) -> Vec<Vec<Item>> {
    let explicit: HashSet<_> = parts
        .iter()
        .flat_map(|part| part.iter())
        .filter_map(|item| item.tab.pin_key.as_deref())
        .collect();
    let mut earlier: Vec<&Tab> = Vec::new();
    parts
        .iter()
        .map(|part| {
            let distinct: Vec<_> = part
                .iter()
                .filter(|item| {
                    let tab = &item.tab;
                    explicit.contains(tab.pin_key())
                        || !earlier.iter().any(|other| {
                            !explicit.contains(other.pin_key())
                                && tab.pin_key() != other.pin_key()
                                && same_page(pin_home(tab), pin_home(other))
                                && editable(tab)[1..] == editable(other)[1..]
                        })
                })
                .collect();
            earlier.extend(distinct.iter().map(|&item| item.tab.as_ref()));
            distinct.into_iter().cloned().collect()
        })
        .collect()
}

fn merge_tiles(parts: &[&[Item]]) -> Vec<Item> {
    let mut items: IndexMap<&str, &Item> = IndexMap::new();
    for part in parts {
        for tile in *part {
            items.entry(tile.tab.pin_key()).or_insert(tile);
        }
    }
    let mut successors: Vec<HashSet<usize>> = vec![HashSet::new(); items.len()];
    let mut incoming = vec![0; items.len()];
    for part in parts {
        for pair in part.windows(2) {
            let from = items.get_index_of(pair[0].tab.pin_key()).expect("tile key");
            let to = items.get_index_of(pair[1].tab.pin_key()).expect("tile key");
            if from != to && successors[from].insert(to) {
                incoming[to] += 1;
            }
        }
    }
    let mut pending: BTreeSet<_> = (0..items.len()).collect();
    let mut available: BTreeSet<_> = pending
        .iter()
        .copied()
        .filter(|i| incoming[*i] == 0)
        .collect();
    let mut ordered = Vec::with_capacity(items.len());
    while let Some(i) = available.pop_first().or_else(|| pending.first().copied()) {
        pending.remove(&i);
        ordered.push(items[i].clone());
        for &to in &successors[i] {
            incoming[to] -= 1;
            if incoming[to] == 0 && pending.contains(&to) {
                available.insert(to);
            }
        }
    }
    ordered
}

pub(super) fn with_tile_changes(
    target: &[Item],
    before: &[Item],
    after: &[Item],
    blocked: &HashSet<String>,
    reentry: TileReentry,
) -> Vec<Item> {
    let key = |i: &Item| i.tab.pin_key().to_owned();
    let before_of: IndexMap<String, &Item> = before.iter().map(|i| (key(i), i)).collect();
    let after_keys: HashSet<String> = after.iter().map(key).collect();
    let held: HashSet<String> = target.iter().map(key).collect();
    let reentering: HashSet<String> = after
        .iter()
        .map(key)
        .filter(|k| !before_of.contains_key(k) && held.contains(k) && !blocked.contains(k))
        .collect();
    let mut out: Vec<Item> = target
        .iter()
        .filter(|i| after_keys.contains(&key(i)) || !before_of.contains_key(&key(i)))
        .map(|i| {
            let k = key(i);
            let Some(now) = after.iter().find(|a| key(a) == k) else {
                return i.clone();
            };
            if blocked.contains(&k) {
                return i.clone();
            }
            if reentering.contains(&k) {
                if matches!(reentry, TileReentry::UseSource) {
                    return now.clone();
                }
                let mut tab = (*i.tab).clone();
                tab.pin = now.tab.pin.clone();
                return Item {
                    tab: Arc::new(tab),
                    group: i.group.clone(),
                };
            }
            let Some(was) = before_of.get(&k) else {
                return i.clone();
            };
            match with_edits(&i.tab, &was.tab, &now.tab) {
                Some(tab) => Item {
                    tab: Arc::new(tab),
                    group: i.group.clone(),
                },
                None => i.clone(),
            }
        })
        .collect();
    let shared = |keys: Vec<String>| -> Vec<String> {
        keys.into_iter()
            .filter(|k| {
                (before_of.contains_key(k) && after_keys.contains(k)) || reentering.contains(k)
            })
            .collect()
    };
    let source_order = shared(after.iter().map(key).collect());
    if !reentering.is_empty() || shared(before.iter().map(key).collect()) != source_order {
        let in_out: HashSet<String> = out.iter().map(key).collect();
        let order: Vec<String> = source_order
            .into_iter()
            .filter(|k| in_out.contains(k))
            .collect();
        let by_key: IndexMap<String, Item> = out.iter().map(|i| (key(i), i.clone())).collect();
        let mut n = 0;
        for slot in out.iter_mut() {
            if !order.contains(&key(slot)) {
                continue;
            }
            if let Some(item) = order.get(n).and_then(|k| by_key.get(k)) {
                *slot = item.clone();
            }
            n += 1;
        }
    }
    for (n, item) in after.iter().enumerate() {
        let k = key(item);
        if before_of.contains_key(&k) || blocked.contains(&k) || out.iter().any(|i| key(i) == k) {
            continue;
        }
        let mut anchor: Option<usize> = None;
        for m in (0..n).rev() {
            let earlier = key(&after[m]);
            if let Some(at) = out.iter().position(|i| key(i) == earlier) {
                anchor = Some(at);
                break;
            }
        }
        let place = anchor.map_or(0, |a| a + 1);
        out.insert(place, item.clone());
    }
    out
}

fn sidebar(mut section: Section) -> Section {
    section.items.retain(|item| !is_top_app_item(item));
    section
}

fn split_sig(v: &SplitView) -> String {
    let keys: Vec<String> = v.tab_ids().iter().map(|k| k.to_string()).collect();
    format!(
        "S{}\u{1}{:?}\u{1}{}",
        keys.join("\u{3}"),
        v.orientation,
        stack_at(v).map(|i| i.to_string()).unwrap_or_default(),
    )
}

pub(super) fn pinned_section(s: &BrowserState, w: &BrowserWindow, profile: &ProfileId) -> Section {
    with_splits(s, w, section_of(s, w, profile))
}

pub(super) fn sidebar_signature(
    s: &BrowserState,
    w: &BrowserWindow,
    profile: &ProfileId,
) -> String {
    signature(&sidebar(pinned_section(s, w, profile)))
}

pub(crate) fn pin_home(tab: &Tab) -> &str {
    tab.pin_home()
}

pub(super) fn is_regular(w: Option<&Arc<BrowserWindow>>) -> bool {
    w.is_some_and(|w| w.kind == WindowKind::Main)
}

fn group_depth(groups: &groups::Groups, id: &GroupId) -> usize {
    let mut depth = 0;
    let mut at = groups.get(id).and_then(|g| g.parent_id.clone());
    while let Some(parent) = at {
        depth += 1;
        if depth > 64 {
            break;
        }
        at = groups.get(&parent).and_then(|g| g.parent_id.clone());
    }
    depth
}

pub(super) fn innermost_pinned(
    groups: &groups::Groups,
    own: &[Arc<TabGroup>],
) -> HashMap<TabId, Arc<TabGroup>> {
    let mut sorted: Vec<&Arc<TabGroup>> = own.iter().collect();
    sorted.sort_by_key(|g| group_depth(groups, &g.id));
    let mut inner = HashMap::new();
    for g in sorted {
        for id in &g.tab_ids {
            inner.insert(id.clone(), Arc::clone(g));
        }
    }
    inner
}

pub(super) fn pinned_chain(
    groups: &groups::Groups,
    g: &Arc<TabGroup>,
    own_ids: &HashSet<GroupId>,
) -> Vec<Arc<TabGroup>> {
    let mut chain = vec![Arc::clone(g)];
    let mut at = g.parent_id.clone();
    let mut guard = 0;
    while let Some(parent) = at {
        guard += 1;
        if guard > 64 {
            break;
        }
        let Some(p) = groups.get(&parent) else {
            break;
        };
        if own_ids.contains(&parent) {
            chain.insert(0, Arc::clone(p));
        }
        at = p.parent_id.clone();
    }
    chain
}

pub(crate) fn section_of(s: &BrowserState, w: &BrowserWindow, profile: &ProfileId) -> Section {
    let mine: Vec<Arc<TabGroup>> = s
        .groups
        .values()
        .filter(|g| g.pinned && g.window_id == w.id && g.profile_id == *profile)
        .cloned()
        .collect();
    let own_ids: HashSet<GroupId> = mine.iter().map(|g| g.id.clone()).collect();
    let inner = innermost_pinned(&s.groups, &mine);
    let mut x = Section::default();
    let mut owned: HashSet<GroupId> = HashSet::new();
    for id in &w.tab_ids {
        let Some(t) = s.tabs.get(id) else {
            continue;
        };
        if t.profile_id != *profile {
            continue;
        }
        let g = if t.pin.is_some() {
            None
        } else {
            inner.get(id).cloned()
        };
        if t.pin.is_none() && g.is_none() {
            continue;
        }
        if let Some(g) = g.as_ref() {
            for c in pinned_chain(&s.groups, g, &own_ids) {
                if !owned.insert(c.id.clone()) {
                    continue;
                }
                let key = c.pin_key().to_owned();
                if x.groups.contains_key(&key) {
                    x.duplicate = true;
                } else {
                    let parent = c
                        .parent_id
                        .as_ref()
                        .filter(|p| own_ids.contains(*p))
                        .and_then(|p| s.groups.get(p))
                        .map(|p| p.pin_key().to_owned());
                    x.groups.insert(
                        key,
                        GroupSpec {
                            group: Arc::clone(&c),
                            parent,
                        },
                    );
                }
                x.own.push(c);
            }
        }
        x.items.push(Item {
            tab: Arc::clone(t),
            group: g.map(|g| g.pin_key().to_owned()),
        });
    }
    x
}

pub(crate) fn chain_of(x: &Section, key: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut at = key.map(str::to_owned);
    while let Some(k) = at {
        if out.contains(&k) {
            break;
        }
        let Some(spec) = x.groups.get(&k) else {
            break;
        };
        out.insert(0, k.clone());
        at = spec.parent.clone();
    }
    out
}

pub(super) fn tile_sig(t: &Tab) -> String {
    let folder = t.pin.as_ref().and_then(TabPin::folder);
    format!(
        "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
        t.pin_key(),
        t.pinned_url.as_deref().unwrap_or(""),
        t.custom_title.as_deref().unwrap_or(""),
        t.custom_icon.as_deref().unwrap_or(""),
        t.tile_letters.as_deref().unwrap_or(""),
        reopen_sig(t),
        if t.pin == Some(TabPin::Row) { "r" } else { "" },
        folder.map(|f| f.id.as_str()).unwrap_or(""),
        folder.map(|f| f.name.as_str()).unwrap_or(""),
        folder
            .and_then(|f| f.renamed_at)
            .map(|r| r.to_string())
            .unwrap_or_default(),
    )
}

fn reopen_sig(t: &Tab) -> &'static str {
    match t.reopen_at_pinned_url {
        Some(true) => "true",
        Some(false) => "false",
        None => "",
    }
}

fn member_sig(t: &Tab) -> String {
    format!(
        "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
        t.pin_key(),
        t.pinned_url.as_deref().unwrap_or(""),
        t.custom_title.as_deref().unwrap_or(""),
        t.custom_icon.as_deref().unwrap_or(""),
        t.tile_letters.as_deref().unwrap_or(""),
        reopen_sig(t),
    )
}

fn signature_items(x: &Section, items: &[Item]) -> Vec<String> {
    let mut shown: HashSet<String> = HashSet::new();
    let mut lines: Vec<String> = Vec::new();
    for item in items {
        for key in chain_of(x, item.group.as_deref()) {
            if !shown.insert(key.clone()) {
                continue;
            }
            let spec = &x.groups[&key];
            let g = &spec.group;
            lines.push(format!(
                "G{key}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
                g.name,
                g.icon.as_deref().unwrap_or(""),
                g.color.map(|c| format!("{c:?}")).unwrap_or_default(),
                spec.parent.as_deref().unwrap_or(""),
            ));
        }
        lines.push(match item.group.as_deref() {
            Some(group) => format!("{}\u{2}{group}", member_sig(&item.tab)),
            None => tile_sig(&item.tab),
        });
    }
    lines
}

pub(crate) fn signature(x: &Section) -> String {
    let mut lines = signature_items(x, &x.items);
    if let Some(splits) = &x.splits {
        let mut sigs: Vec<String> = splits.iter().map(split_sig).collect();
        sigs.sort();
        lines.extend(sigs);
    }
    lines.join("\n")
}

fn sidebar_item_signature(section: &Section, item: &Item) -> Vec<String> {
    let mut lines = signature_items(section, std::slice::from_ref(item));
    let mut splits: Vec<_> = section
        .splits
        .iter()
        .flatten()
        .filter(|split| split.tab_ids().iter().any(|id| id == item.tab.pin_key()))
        .map(split_sig)
        .collect();
    splits.sort();
    lines.extend(splits);
    lines
}

fn edited_sidebar_keys(
    before: &Section,
    after_pins: &Section,
    moved: &HashSet<TabId>,
) -> HashSet<String> {
    let old: HashMap<_, _> = before
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| (item.tab.pin_key(), (index, item)))
        .collect();
    let still_pinned: HashSet<_> = after_pins
        .items
        .iter()
        .map(|item| item.tab.pin_key())
        .collect();
    let mut edited: HashSet<_> = old
        .keys()
        .filter(|key| !still_pinned.contains(**key))
        .map(|key| (*key).to_owned())
        .collect();
    let rows = after_pins
        .items
        .iter()
        .filter(|item| !is_top_app_item(item));
    let mut greatest = 0;
    for item in rows.clone() {
        let key = item.tab.pin_key();
        match old.get(key) {
            Some((index, was)) => {
                if (moved.contains(&item.tab.id) && *index < greatest)
                    || sidebar_item_signature(before, was)
                        != sidebar_item_signature(after_pins, item)
                {
                    edited.insert(key.to_owned());
                }
                greatest = greatest.max(*index);
            }
            None => {
                edited.insert(key.to_owned());
            }
        }
    }
    let mut lowest = before.items.len();
    for item in rows.rev() {
        let key = item.tab.pin_key();
        if let Some((index, _)) = old.get(key) {
            if moved.contains(&item.tab.id) && *index > lowest {
                edited.insert(key.to_owned());
            }
            lowest = lowest.min(*index);
        }
    }
    edited
}

pub(super) fn has_duplicates(x: &Section) -> bool {
    let keys: HashSet<&str> = x.items.iter().map(|i| i.tab.pin_key()).collect();
    x.duplicate || keys.len() < x.items.len()
}

pub(crate) fn union(sections: &[Section], same_pages: bool) -> Section {
    let mut spec = Section::default();
    let mut keys: HashSet<String> = HashSet::new();
    for x in sections {
        let earlier: Vec<String> = spec
            .items
            .iter()
            .filter(|i| i.group.is_none())
            .map(|i| pin_home(&i.tab).to_owned())
            .collect();
        let paired: HashSet<TabId> = x
            .splits
            .iter()
            .flatten()
            .flat_map(|v| v.tab_ids())
            .collect();
        for (key, g) in &x.groups {
            if !spec.groups.contains_key(key) {
                spec.groups.insert(key.clone(), g.clone());
            }
        }
        let mut anchor: Option<usize> = None;
        for item in &x.items {
            let key = item.tab.pin_key().to_owned();
            if keys.contains(&key) {
                anchor = spec.items.iter().position(|i| i.tab.pin_key() == key);
                continue;
            }
            if same_pages
                && item.group.is_none()
                && !paired.contains(key.as_str())
                && earlier
                    .iter()
                    .any(|home| same_page(home, pin_home(&item.tab)))
            {
                continue;
            }
            keys.insert(key);
            let within =
                |i: &Item, k: &str| chain_of(&spec, i.group.as_deref()).iter().any(|c| c == k);
            let last_in = |k: &str| spec.items.iter().rposition(|i| within(i, k));
            let host = chain_of(&spec, item.group.as_deref())
                .into_iter()
                .rev()
                .find(|k| last_in(k).is_some());
            let at: Option<usize> = match host {
                Some(host) => match anchor {
                    Some(a) if within(&spec.items[a], &host) => Some(a),
                    _ => last_in(&host),
                },
                None => match anchor {
                    Some(a) => Some(a),
                    None if item.group.is_some() => spec.items.len().checked_sub(1),
                    None => spec.items.iter().rposition(|i| i.group.is_none()),
                },
            };
            let place = at.map_or(0, |a| a + 1);
            spec.items.insert(place, item.clone());
            anchor = Some(place);
        }
        if let Some(splits) = &x.splits {
            let out = spec.splits.get_or_insert_with(Vec::new);
            for v in splits {
                let keys = v.tab_ids();
                if !out
                    .iter()
                    .any(|u| u.tab_ids().iter().any(|k| keys.contains(k)))
                {
                    out.push(v.clone());
                }
            }
        }
    }
    spec
}

pub(super) fn tree_order(x: &Section) -> Vec<Item> {
    enum Node {
        Leaf(usize),
        Group(String),
    }
    let mut kids: IndexMap<Option<String>, Vec<Node>> = IndexMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (index, item) in x.items.iter().enumerate() {
        let chain = chain_of(x, item.group.as_deref());
        kids.entry(chain.last().cloned())
            .or_default()
            .push(Node::Leaf(index));
        for i in (0..chain.len()).rev() {
            if !seen.insert(chain[i].clone()) {
                break;
            }
            let parent = if i == 0 {
                None
            } else {
                Some(chain[i - 1].clone())
            };
            kids.entry(parent)
                .or_default()
                .push(Node::Group(chain[i].clone()));
        }
    }
    fn flat(
        parent: Option<String>,
        kids: &IndexMap<Option<String>, Vec<Node>>,
        x: &Section,
        out: &mut Vec<Item>,
        depth: usize,
    ) {
        if depth > 64 {
            return;
        }
        for node in kids.get(&parent).map(Vec::as_slice).unwrap_or_default() {
            match node {
                Node::Leaf(i) => out.push(x.items[*i].clone()),
                Node::Group(k) => flat(Some(k.clone()), kids, x, out, depth + 1),
            }
        }
    }
    let mut out = Vec::new();
    flat(None, &kids, x, &mut out, 0);
    out
}

pub(super) fn key_field(id: &str, key: &str) -> Option<String> {
    (id != key).then(|| key.to_owned())
}

const MIRROR_ROUNDS: usize = 8;

fn same_pin_state(s: &BrowserState, was: &BrowserState) -> bool {
    Arc::ptr_eq(&s.tabs, &was.tabs)
        && Arc::ptr_eq(&s.groups, &was.groups)
        && Arc::ptr_eq(&s.splits, &was.splits)
        && Arc::ptr_eq(&s.windows, &was.windows)
}

fn pinned_splits_changed(s: &BrowserState, prev: &BrowserState) -> bool {
    if Arc::ptr_eq(&s.splits, &prev.splits) || *s.splits == *prev.splits {
        return false;
    }
    let members = groups::pinned_group_members(&s.groups);
    let pinned_pane = |id: &TabId| {
        s.tabs.get(id).is_some_and(|t| t.pin.is_some())
            || prev.tabs.get(id).is_some_and(|t| t.pin.is_some())
            || members.contains(id)
    };
    s.splits
        .values()
        .chain(prev.splits.values())
        .any(|v| v.tab_ids().iter().any(pinned_pane))
}

pub(crate) fn pins_may_differ(s: &BrowserState, prev: &BrowserState) -> bool {
    if !Arc::ptr_eq(&s.groups, &prev.groups) || pinned_splits_changed(s, prev) {
        return true;
    }
    if !Arc::ptr_eq(&s.windows, &prev.windows) {
        let alike = s.windows.len() == prev.windows.len()
            && s.windows.iter().all(|(id, w)| {
                prev.windows.get(id).is_some_and(|b| {
                    Arc::ptr_eq(w, b)
                        || (w.tab_ids == b.tab_ids
                            && w.profile_id == b.profile_id
                            && w.kind == b.kind)
                })
            });
        if !alike {
            return true;
        }
    }
    if Arc::ptr_eq(&s.tabs, &prev.tabs) {
        return false;
    }
    let members = groups::pinned_group_members(&s.groups);
    for id in crate::state::changed_tab_ids(&s.tabs, &prev.tabs) {
        match (s.tabs.get(&id), prev.tabs.get(&id)) {
            (Some(a), Some(b)) => {
                if a.pin != b.pin
                    || a.pinned_url != b.pinned_url
                    || a.custom_title != b.custom_title
                    || a.custom_icon != b.custom_icon
                    || a.tile_letters != b.tile_letters
                    || a.reopen_at_pinned_url != b.reopen_at_pinned_url
                    || a.profile_id != b.profile_id
                    || a.window_id != b.window_id
                    || a.pin_key != b.pin_key
                    || a.container_id != b.container_id
                {
                    return true;
                }
            }
            (a, b) => {
                if a.is_some_and(|t| t.pin.is_some())
                    || b.is_some_and(|t| t.pin.is_some())
                    || members.contains(&id)
                {
                    return true;
                }
            }
        }
    }
    false
}

impl Tx<'_> {
    fn copy_of(&mut self, src: &Tab, window: &WindowId, profile: &ProfileId, tile: bool) -> TabId {
        let keep_page = super::pin_homes::keeps_last_page(&self.s.settings, src);
        let url = if tile && !keep_page {
            pin_home(src).to_owned()
        } else {
            src.url.clone()
        };
        let at_source = same_page(&src.url, &url);
        let id = self.ids.tab();
        let container = self.owned_container(profile, src.container_id.clone());
        let mut t = Tab::new(id.clone(), window.clone(), profile.clone(), url, self.now);
        t.container_id = container;
        t.zoom = self.s.settings.page_zoom();
        t.title = if at_source {
            src.title.clone()
        } else {
            String::new()
        };
        t.favicon = if at_source { src.favicon.clone() } else { None };
        t.pinned_favicon = src.pinned_favicon.clone();
        t.pin = if tile {
            Some(src.pin.clone().unwrap_or(TabPin::TILE))
        } else {
            None
        };
        t.pinned_url = src
            .pinned_url
            .clone()
            .filter(|u| !crate::tabs::is_blank_address(u))
            .or_else(|| tile.then(|| src.url.clone()))
            .filter(|u| !crate::tabs::is_blank_address(u));
        t.custom_title = src.custom_title.clone();
        t.custom_icon = src.custom_icon.clone();
        t.tile_letters = src.tile_letters.clone();
        t.reopen_at_pinned_url = src.reopen_at_pinned_url;
        t.muted = src.muted;
        t.zoom = src.zoom;
        t.pin_key = Some(src.pin_key().to_owned());
        t.page = TabPage::ASLEEP;
        t.unseen = false;
        Arc::make_mut(&mut self.s.tabs).insert(id.clone(), Arc::new(t));
        self.note_tab(&id, Topics::TABS, false);
        id
    }

    pub(super) fn conform(
        &mut self,
        window: &WindowId,
        profile: &ProfileId,
        spec: &Section,
    ) -> PaneOrigins {
        let Some(w) = self.s.windows.get(window).cloned() else {
            return PaneOrigins::new();
        };
        let cur = section_of(self.s, &w, profile);
        let mine: Vec<Arc<Tab>> = cur.items.iter().map(|i| Arc::clone(&i.tab)).collect();
        let wanted: HashSet<String> = spec
            .items
            .iter()
            .map(|i| i.tab.pin_key().to_owned())
            .collect();
        let mut used: HashSet<TabId> = HashSet::new();
        let order = tree_order(spec);
        let mut local: Vec<TabId> = Vec::new();
        for item in &order {
            let tile = item.group.is_none();
            let src = &item.tab;
            let key = src.pin_key().to_owned();
            let same: Vec<&Arc<Tab>> = mine
                .iter()
                .filter(|m| m.pin_key() == key && !used.contains(&m.id))
                .collect();
            let mut found = same
                .iter()
                .find(|m| m.page.has_page())
                .or_else(|| same.iter().find(|m| !pin_home(m).is_empty()))
                .or_else(|| same.first())
                .map(|m| Arc::clone(m));
            if found.is_none() && tile {
                found = mine
                    .iter()
                    .find(|m| {
                        m.pin.is_some()
                            && !used.contains(&m.id)
                            && !wanted.contains(m.pin_key())
                            && same_page(pin_home(m), pin_home(src))
                    })
                    .cloned();
            }
            let id = match found {
                None => {
                    let id = self.copy_of(src, window, profile, tile);
                    used.insert(id.clone());
                    id
                }
                Some(t) => {
                    used.insert(t.id.clone());
                    let pinned_url = crate::tabs::pins::pin_home_address(
                        src.pinned_url.as_deref(),
                        if tile { &src.url } else { "" },
                    )
                    .or_else(|| super::pin_homes::pin_home_of(&t, true));
                    if let Some(home) = pinned_url.as_deref()
                        && t.pinned_url != pinned_url
                    {
                        self.update_pane_origin_url(&t.id, home);
                    }
                    let target = if tile {
                        pinned_url.clone()
                    } else {
                        src.pinned_url
                            .as_deref()
                            .filter(|home| !crate::tabs::is_blank_address(home))
                            .filter(|home| {
                                t.pinned_url.as_deref().is_some_and(|was| {
                                    !crate::tabs::is_blank_address(was)
                                        && !super::pin_homes::same_address(was, home)
                                })
                            })
                            .map(str::to_owned)
                    };
                    let mut choosing = (*t).clone();
                    choosing.reopen_at_pinned_url = src.reopen_at_pinned_url;
                    let relocate = target.as_deref().is_some_and(|target| {
                        !t.page.has_page()
                            && !super::pin_homes::same_address(&t.url, target)
                            && !super::pin_homes::keeps_last_page(&self.s.settings, &choosing)
                    });
                    let home = target.unwrap_or_default();
                    let container = self.owned_container(&t.profile_id, src.container_id.clone());
                    let _ = self.edit_tab(&t.id, Topics::TABS, false, |e| {
                        e.container_id = container;
                        e.pin_key = key_field(e.id.as_str(), &key);
                        e.pin = if tile {
                            Some(src.pin.clone().unwrap_or(TabPin::TILE))
                        } else {
                            None
                        };
                        e.custom_title = src.custom_title.clone();
                        e.custom_icon = src.custom_icon.clone();
                        e.tile_letters = src.tile_letters.clone();
                        e.reopen_at_pinned_url = src.reopen_at_pinned_url;
                        e.pinned_favicon = src.pinned_favicon.clone();
                        e.pinned_url = pinned_url;
                        if relocate {
                            e.url = home;
                            e.title = src.title.clone();
                            e.favicon = src.favicon.clone();
                            if matches!(
                                e.page.kind,
                                PageKind::Idle | PageKind::Asleep | PageKind::Frozen { .. }
                            ) {
                                e.page.wake = None;
                            }
                        }
                    });
                    t.id.clone()
                }
            };
            local.push(id);
        }
        let mut within: IndexMap<String, Vec<TabId>> = IndexMap::new();
        for (item, id) in order.iter().zip(local.iter()) {
            for key in chain_of(spec, item.group.as_deref()) {
                within.entry(key).or_default().push(id.clone());
            }
        }
        let mut groups = (*self.s.groups).clone();
        let mut used_groups: HashSet<GroupId> = HashSet::new();
        let mut group_of: HashMap<String, GroupId> = HashMap::new();
        for (key, tab_ids) in &within {
            let Some(src) = spec.groups.get(key) else {
                continue;
            };
            let own = cur
                .own
                .iter()
                .find(|g| !used_groups.contains(&g.id) && g.pin_key() == key)
                .cloned();
            let id = own
                .as_ref()
                .map_or_else(|| self.ids.group(), |g| g.id.clone());
            used_groups.insert(id.clone());
            group_of.insert(key.clone(), id.clone());
            let mut g = own.map(|g| (*g).clone()).unwrap_or_else(|| {
                let mut g = TabGroup::new(
                    id.clone(),
                    window.clone(),
                    profile.clone(),
                    Vec::new(),
                    self.now,
                );
                g.collapsed = src.group.collapsed;
                g
            });
            g.pin_key = key_field(id.as_str(), key);
            g.name = src.group.name.clone();
            g.icon = src.group.icon.clone();
            g.color = src.group.color;
            g.pinned = true;
            g.tab_ids = tab_ids.clone();
            g.parent_id = src.parent.as_ref().and_then(|p| group_of.get(p).cloned());
            groups.insert(id, Arc::new(g));
        }
        let shown: HashSet<TabId> = w.active_tab_ids.values().cloned().collect();
        let leaving: Vec<Arc<Tab>> = mine
            .iter()
            .filter(|t| !used.contains(&t.id))
            .cloned()
            .collect();
        let off_screen_copy = |t: &Tab| {
            matches!(t.page.kind, PageKind::Frozen { .. }) && t.profile_id != w.profile_id
        };
        let demoted: Vec<TabId> = leaving
            .iter()
            .filter(|t| t.page.has_page() || (shown.contains(&t.id) && !off_screen_copy(t)))
            .map(|t| t.id.clone())
            .collect();
        let gone: Vec<TabId> = leaving
            .iter()
            .filter(|t| !demoted.contains(&t.id))
            .map(|t| t.id.clone())
            .collect();
        for id in &demoted {
            let _ = self.edit_tab(id, Topics::TABS, false, |e| {
                e.pin = None;
                e.pinned_url = None;
                e.pinned_favicon = None;
                e.pin_key = None;
            });
        }
        let stays: HashSet<TabId> = demoted.iter().cloned().collect();
        let mut kept: HashSet<GroupId> = HashSet::new();
        for g in &cur.own {
            if used_groups.contains(&g.id) {
                continue;
            }
            let left: Vec<TabId> = g
                .tab_ids
                .iter()
                .filter(|t| stays.contains(*t))
                .cloned()
                .collect();
            if left.is_empty() {
                groups.shift_remove(&g.id);
            } else {
                let mut edited = (**g).clone();
                edited.pinned = false;
                edited.pin_key = None;
                edited.tab_ids = left;
                groups.insert(g.id.clone(), Arc::new(edited));
                kept.insert(g.id.clone());
            }
        }
        for id in &kept {
            let parent = groups.get(id).and_then(|g| g.parent_id.clone());
            if parent.is_some_and(|p| !kept.contains(&p))
                && let Some(g) = groups.get(id).cloned()
            {
                let mut edited = (*g).clone();
                edited.parent_id = None;
                groups.insert(id.clone(), Arc::new(edited));
            }
        }
        if groups != *self.s.groups {
            self.set_groups(groups);
        }
        let section: HashSet<TabId> = mine
            .iter()
            .map(|t| t.id.clone())
            .chain(local.iter().cloned())
            .collect();
        let current = self.s.windows[window].tab_ids.clone();
        let mut ids: Vec<TabId> = local.clone();
        ids.extend(demoted.iter().cloned());
        ids.extend(current.into_iter().filter(|id| !section.contains(id)));
        ids.extend(gone.iter().cloned());
        let mut restores = PaneOrigins::new();
        if let Some(want) = &spec.splits {
            let pane_of: HashMap<TabId, TabId> = order
                .iter()
                .zip(local.iter())
                .filter(|(i, _)| !is_tile(&i.tab))
                .map(|(i, id)| (TabId::new(i.tab.pin_key()), id.clone()))
                .collect();
            (ids, restores) = self.conform_splits(window, want, &pane_of, ids);
        }
        if let Some(win) = self.window_mut(window) {
            win.tab_ids = ids;
        }
        self.reorder_window(window);
        if !gone.is_empty() {
            self.remove_tabs(&gone, false);
            self.reorder_window(window);
        }
        restores
    }

    fn conform_splits(
        &mut self,
        window: &WindowId,
        want: &[SplitView],
        pane_of: &HashMap<TabId, TabId>,
        mut ids: Vec<TabId>,
    ) -> (Vec<TabId>, PaneOrigins) {
        let panes: HashSet<&TabId> = pane_of.values().collect();
        let blank = TabId::new("");
        let wanted: Vec<SplitView> = want
            .iter()
            .map(|v| {
                SplitView::new(
                    SplitId::new(""),
                    window.clone(),
                    v.orientation,
                    map_slot_ids(&v.slots, |k| pane_of.get(k).unwrap_or(&blank).clone()),
                )
                .normalized()
            })
            .filter(|v| {
                let ids = v.tab_ids();
                let distinct: HashSet<&TabId> = ids.iter().collect();
                distinct.len() == ids.len() && ids.iter().all(|id| !id.as_str().is_empty())
            })
            .collect();
        let same = |v: &SplitView, x: &SplitView| {
            v.tab_ids() == x.tab_ids()
                && v.orientation == x.orientation
                && stack_at(v) == stack_at(x)
        };
        let stale: Vec<SplitId> = self
            .s
            .splits
            .values()
            .filter(|v| {
                v.window_id == *window
                    && v.tab_ids().iter().all(|id| panes.contains(id))
                    && !wanted.iter().any(|x| same(v, x))
            })
            .map(|v| v.id.clone())
            .collect();
        let mut carried_local = PaneOrigins::new();
        if !stale.is_empty() {
            crate::split_origins::remove_splits_keeping_origins(
                self.splits_mut(),
                &stale,
                &mut carried_local,
            );
        }
        for x in &wanted {
            if !self.s.splits.values().any(|v| same(v, x)) {
                let id = self.ids.split();
                crate::split_origins::replace_mirrored_split(
                    self.splits_mut(),
                    id.clone(),
                    x,
                    &mut carried_local,
                );
                push_unique(&mut self.out.changes.splits, &id);
            }
            let block: Vec<TabId> = ids
                .iter()
                .filter(|id| x.contains(id.as_str()))
                .cloned()
                .collect();
            ids = groups::place_block(&ids, &block);
        }
        (ids, carried_local)
    }

    pub(crate) fn mirror_pins(&mut self, prev: &BrowserState, moved: &HashSet<TabId>) {
        let mut input = self.s.clone();
        self.mirror_pins_once(prev, moved, &mut input);
        for _ in 1..MIRROR_ROUNDS {
            if same_pin_state(self.s, &input) {
                return;
            }
            let base = std::mem::replace(&mut input, self.s.clone());
            self.mirror_pins_once(&base, &HashSet::new(), &mut input);
        }
    }

    fn mirror_pins_once(
        &mut self,
        prev: &BrowserState,
        moved: &HashSet<TabId>,
        next_base: &mut BrowserState,
    ) {
        if !pins_may_differ(self.s, prev) {
            return;
        }
        let mut order: Vec<WindowId> = Vec::new();
        let mut seen_windows: HashSet<&WindowId> = HashSet::new();
        for id in self.s.focus_order.iter().chain(self.s.window_order.iter()) {
            if is_regular(self.s.windows.get(id)) && seen_windows.insert(id) {
                order.push(id.clone());
            }
        }
        let mut by_profile: IndexMap<ProfileId, Vec<WindowId>> = IndexMap::new();
        for id in &order {
            let w = &self.s.windows[id];
            let mut seen: HashSet<&ProfileId> = HashSet::new();
            for t in w.tab_ids.iter().filter_map(|t| self.s.tabs.get(t)) {
                if !t.profile_id.is_incognito() && seen.insert(&t.profile_id) {
                    by_profile
                        .entry(t.profile_id.clone())
                        .or_default()
                        .push(id.clone());
                }
            }
        }
        let mut restores = Vec::new();
        for (profile, ids) in &by_profile {
            for id in ids {
                let Some(w) = self.s.windows.get(id).cloned() else {
                    continue;
                };
                let x = pinned_section(self.s, &w, profile);
                if has_duplicates(&x) {
                    let spec = union(std::slice::from_ref(&x), true);
                    let origins = self.conform(id, profile, &spec);
                    restores.extend(origins.into_iter().map(|(t, o)| (id.clone(), t, o)));
                }
            }
        }
        for (profile, ids) in &by_profile {
            if ids.len() < 2 {
                continue;
            }
            let sections: Vec<(WindowId, Section)> = ids
                .iter()
                .filter_map(|id| {
                    let w = self.s.windows.get(id)?.clone();
                    Some((id.clone(), pinned_section(self.s, &w, profile)))
                })
                .collect();
            let sigs: Vec<String> = sections.iter().map(|(_, x)| signature(x)).collect();
            if sigs.iter().all(|s| *s == sigs[0]) {
                continue;
            }
            let before: IndexMap<usize, Section> = sections
                .iter()
                .enumerate()
                .filter_map(|(i, (id, _))| {
                    let window = prev
                        .windows
                        .get(id)
                        .filter(|w| w.kind == WindowKind::Main)?;
                    window
                        .tab_ids
                        .iter()
                        .any(|t| prev.tabs.get(t).is_some_and(|t| &t.profile_id == profile))
                        .then(|| (i, pinned_section(prev, window, profile)))
                })
                .collect();
            let ordered: Vec<_> = before
                .keys()
                .copied()
                .chain((0..sections.len()).filter(|i| !before.contains_key(i)))
                .collect();
            let sidebars: Vec<_> = sections
                .iter()
                .map(|(_, section)| sidebar(section.clone()))
                .collect();
            let source = before
                .iter()
                .find(|(i, was)| signature(&sidebar((*was).clone())) != signature(&sidebars[**i]));
            let mut spec = source
                .map(|(i, _)| sidebars[*i].clone())
                .unwrap_or_else(|| {
                    let parts: Vec<_> = ordered.iter().map(|i| sidebars[*i].clone()).collect();
                    union(&parts, true)
                });
            let blocked = source
                .map(|(i, was)| edited_sidebar_keys(&sidebar(was.clone()), &sections[*i].1, moved))
                .unwrap_or_default();
            let tiles: Vec<_> = sections
                .iter()
                .map(|(_, section)| top_app_items(section))
                .collect();
            let prior: IndexMap<_, _> = before
                .iter()
                .map(|(i, section)| (*i, top_app_items(section)))
                .collect();
            let mut parts: Vec<_> = ordered
                .iter()
                .map(|i| prior.get(i).unwrap_or(&tiles[*i]).as_slice())
                .collect();
            parts.sort_by_key(|part| std::cmp::Reverse(part.len()));
            let mut merged = if before.is_empty() {
                let distinct = legacy_tile_copies(&parts);
                let slices: Vec<_> = distinct.iter().map(Vec::as_slice).collect();
                merge_tiles(&slices)
            } else {
                merge_tiles(&parts)
            };
            let mut edits = prior
                .iter()
                .filter(|(i, was)| tiles_sig(was) != tiles_sig(&tiles[**i]));
            let mut apply = |(i, was): (&usize, &Vec<Item>)| {
                merged =
                    with_tile_changes(&merged, was, &tiles[*i], &blocked, TileReentry::UseSource);
            };
            if crate::sync_writes::writing_from_sync() {
                edits.rev().for_each(apply);
            } else if let Some(edit) = edits.next() {
                apply(edit);
            }
            merged.retain(|item| !blocked.contains(item.tab.pin_key()));
            let keys: HashSet<_> = merged.iter().map(|item| item.tab.pin_key()).collect();
            spec.items.retain(|item| !keys.contains(item.tab.pin_key()));
            merged.append(&mut spec.items);
            spec.items = merged;
            let want = signature(&spec);
            for (i, (id, _)) in sections.iter().enumerate() {
                if sigs[i] != want {
                    let origins = self.conform(id, profile, &spec);
                    restores.extend(origins.into_iter().map(|(t, o)| (id.clone(), t, o)));
                }
            }
        }
        if !restores.is_empty() {
            *next_base = self.s.clone();
            self.restore_dissolved_origins(restores);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{PageKind, TabPin};
    use crate::windows::WindowKind;
    use crate::{Action, BrowserState, IdGen, NewTab, TabId, WindowId};

    fn tiles(s: &BrowserState, window: &WindowId) -> Vec<(String, String)> {
        s.windows[window]
            .tab_ids
            .iter()
            .filter_map(|t| s.tabs.get(t))
            .filter(|t| t.pin.is_some())
            .map(|t| (t.pin_key().to_owned(), t.url.clone()))
            .collect()
    }

    fn open(s: &mut BrowserState, ids: &IdGen) -> WindowId {
        s.apply(
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            },
            0,
            ids,
        )
        .unwrap()
        .window
        .unwrap()
    }

    fn pin(s: &mut BrowserState, ids: &IdGen, window: &WindowId, url: &str) -> TabId {
        s.apply(
            Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    pin: Some(TabPin::TILE),
                    background: true,
                    ..NewTab::default()
                },
            },
            0,
            ids,
        )
        .unwrap()
        .tab
        .unwrap()
    }

    #[test]
    fn a_new_window_gets_asleep_copies_of_the_pins() {
        let ids = IdGen::new(0);
        let (mut s, _) = BrowserState::hydrate(
            crate::persistence::session::SessionData::fresh(Default::default()),
            0,
        );
        let w1 = open(&mut s, &ids);
        let mail = pin(&mut s, &ids, &w1, "https://mail.example.com/");
        let w2 = open(&mut s, &ids);
        let copied = tiles(&s, &w2);
        assert_eq!(copied, tiles(&s, &w1));
        assert_eq!(copied.len(), 1);
        let copy = s.windows[&w2]
            .tab_ids
            .iter()
            .find(|t| s.tabs[*t].pin.is_some())
            .unwrap();
        assert_ne!(*copy, mail);
        assert_eq!(s.tabs[copy].page.kind, PageKind::Asleep);
        assert_eq!(s.tabs[copy].pin_key(), mail.as_str());
        let news = pin(&mut s, &ids, &w2, "https://news.example.com/");
        assert_eq!(tiles(&s, &w1).len(), 2);
        assert_eq!(tiles(&s, &w1), tiles(&s, &w2));
        s.apply(
            Action::CloseTabs {
                tabs: vec![news],
                last_closes_window: false,
            },
            0,
            &ids,
        )
        .ok();
        assert_eq!(tiles(&s, &w1), tiles(&s, &w2));
    }

    #[test]
    fn the_pinned_icon_follows_a_redirected_tile_into_asleep_and_frozen_copies() {
        let ids = IdGen::new(0);
        let mut s = BrowserState::from_session(
            crate::persistence::session::SessionData::fresh(Default::default()),
            0,
        );
        let first = open(&mut s, &ids);
        let home = "https://mail.example/";
        let mail = pin(&mut s, &ids, &first, home);
        let update = |url: &str, icon: &str| Action::UpdatePage {
            tab: mail.clone(),
            update: crate::PageUpdate {
                url: Some(url.into()),
                favicon: Some(Some(icon.into())),
                ..Default::default()
            },
        };
        s.apply(
            Action::ToggleReopenAtPinnedUrl { tab: mail.clone() },
            1,
            &ids,
        )
        .unwrap();
        s.apply(update(home, "https://cdn.example/mail.png"), 2, &ids)
            .unwrap();
        s.apply(
            update("https://login.example/", "https://login.example/icon.png"),
            3,
            &ids,
        )
        .unwrap();
        let second = open(&mut s, &ids);
        let copy = s.windows[&second]
            .tab_ids
            .iter()
            .find(|id| s.tabs[*id].pin.is_some())
            .unwrap()
            .clone();
        let icon = |s: &BrowserState| s.tabs[&copy].pinned_favicon.clone().unwrap();
        assert_eq!(s.tabs[&copy].url, "https://login.example/");
        assert_eq!(
            icon(&s).icon.as_deref(),
            Some("https://cdn.example/mail.png")
        );
        s.apply(update(home, "https://cdn.example/unread.png"), 4, &ids)
            .unwrap();
        assert_eq!(
            icon(&s).icon.as_deref(),
            Some("https://cdn.example/unread.png")
        );
        s.apply(Action::ActivateTab { tab: copy.clone() }, 5, &ids)
            .unwrap();
        assert!(matches!(s.tabs[&copy].page.kind, PageKind::Frozen { .. }));
        s.apply(update(home, "https://cdn.example/read.png"), 6, &ids)
            .unwrap();
        assert_eq!(
            icon(&s).icon.as_deref(),
            Some("https://cdn.example/read.png")
        );
    }

    #[test]
    fn activating_the_copy_hands_the_live_page_over() {
        let ids = IdGen::new(0);
        let (mut s, _) = BrowserState::hydrate(
            crate::persistence::session::SessionData::fresh(Default::default()),
            0,
        );
        let w1 = open(&mut s, &ids);
        let mail = pin(&mut s, &ids, &w1, "https://mail.example.com/");
        s.apply(Action::ActivateTab { tab: mail.clone() }, 1, &ids)
            .unwrap();
        let w2 = open(&mut s, &ids);
        let copy = s.windows[&w2]
            .tab_ids
            .iter()
            .find(|t| s.tabs[*t].pin.is_some())
            .cloned()
            .unwrap();
        s.apply(Action::ActivateTab { tab: copy.clone() }, 2, &ids)
            .unwrap();
        assert_eq!(s.tabs[&mail].window_id, w2);
        assert!(matches!(s.tabs[&copy].page.kind, PageKind::Frozen { .. }));
        assert_eq!(tiles(&s, &w1).len(), 1);
        assert_eq!(tiles(&s, &w2).len(), 1);
    }
}
