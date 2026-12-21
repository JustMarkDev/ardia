pub mod apply;
pub mod area;
pub mod claims;
pub mod extract;
mod homes;
pub mod open_tabs;
pub mod small;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ardia_state::groups::GroupColor;
use ardia_state::model::{TabPin, TileFolder};
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, ScopeState,
};
use ardia_state::sync_engine::{IndexMap, IndexSet};
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_state::{BrowserState, ProfileId, WindowId};
use serde_json::{Map, Value};

use super::{CycleContext, InTodaysNames, UntilJoined};

pub(super) fn local_group_depths(
    s: &BrowserState,
    profile: &ProfileId,
    pinned: bool,
) -> HashMap<String, usize> {
    s.groups
        .values()
        .filter(|g| g.profile_id == *profile && g.pinned == pinned)
        .map(|g| {
            (
                g.pin_key().to_owned(),
                ardia_state::groups::depth(&s.groups, g.id.as_str()),
            )
        })
        .collect()
}

pub(super) fn folded_into(
    start: &str,
    local: &HashMap<String, usize>,
    recorded: &HashMap<String, String>,
    parent_of: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if local.contains_key(start) {
        return None;
    }
    if let Some(keeper) = recorded
        .get(start)
        .filter(|k| local.contains_key(k.as_str()))
    {
        return Some(keeper.clone());
    }
    let mut seen: HashSet<String> = HashSet::from([start.to_owned()]);
    let mut at = parent_of(start)?;
    loop {
        if let Some(depth) = local.get(&at) {
            return (*depth == ardia_state::groups::MAX_GROUP_DEPTH).then_some(at);
        }
        if !seen.insert(at.clone()) {
            return None;
        }
        at = parent_of(&at)?;
    }
}

const FOLDED_GROUPS: &str = "foldedGroups";

type NotedFolds = IndexMap<String, Option<String>>;

fn folds_slot(profile: &ProfileId) -> String {
    format!("folded-groups:{}", profile.as_str())
}

pub(super) fn folds_of(
    s: &BrowserState,
    profile: &ProfileId,
    pinned: bool,
    prefix: &str,
    visible: &IndexMap<String, Value>,
) -> Vec<(String, Option<String>)> {
    let local = local_group_depths(s, profile, pinned);
    let parent_of = |g: &str| {
        visible
            .get(&format!("{prefix}{g}"))
            .and_then(|v| v.get("p").and_then(Value::as_str).map(str::to_owned))
    };
    let unrecorded = HashMap::new();
    visible
        .keys()
        .filter_map(|k| k.strip_prefix(prefix))
        .filter_map(|g| {
            let key = format!("{prefix}{g}");
            if local.contains_key(g) {
                return Some((key, None));
            }
            folded_into(g, &local, &unrecorded, parent_of).map(|keeper| (key, Some(keeper)))
        })
        .collect()
}

pub(super) fn note_folds(
    cx: &CycleContext,
    profile: &ProfileId,
    folds: Vec<(String, Option<String>)>,
) {
    if folds.is_empty() {
        return;
    }
    cx.memory
        .lock()
        .slot::<NotedFolds>(&folds_slot(profile))
        .extend(folds);
}

fn kept_folds(state: &ScopeState) -> IndexMap<String, String> {
    state
        .other
        .get(FOLDED_GROUPS)
        .and_then(Value::as_object)
        .map(|folds| {
            folds
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn recorded_folds(
    cx: &CycleContext,
    profile: &ProfileId,
    state: &ScopeState,
    prefix: &str,
) -> HashMap<String, String> {
    let mut folds: HashMap<String, String> = kept_folds(state)
        .into_iter()
        .filter_map(|(k, keeper)| k.strip_prefix(prefix).map(|g| (g.to_owned(), keeper)))
        .collect();
    let mut memory = cx.memory.lock();
    for (k, keeper) in memory.slot::<NotedFolds>(&folds_slot(profile)).iter() {
        let Some(g) = k.strip_prefix(prefix) else {
            continue;
        };
        match keeper {
            Some(keeper) => {
                folds.insert(g.to_owned(), keeper.clone());
            }
            None => {
                folds.remove(g);
            }
        }
    }
    folds
}

fn keep_folds(cx: &CycleContext, profile: &ProfileId, state: &mut ScopeState) {
    let noted = std::mem::take(cx.memory.lock().slot::<NotedFolds>(&folds_slot(profile)));
    let mut folds = kept_folds(state);
    for (k, keeper) in noted {
        match keeper {
            Some(keeper) => {
                folds.insert(k, keeper);
            }
            None => {
                folds.shift_remove(&k);
            }
        }
    }
    folds.retain(|k, _| state.records.get(k).is_some_and(|r| !r.v.is_null()));
    let next = (!folds.is_empty()).then(|| {
        Value::Object(
            folds
                .into_iter()
                .map(|(k, keeper)| (k, Value::String(keeper)))
                .collect(),
        )
    });
    if state.other.get(FOLDED_GROUPS) == next.as_ref() {
        return;
    }
    match next {
        Some(folds) => {
            state.other.insert(FOLDED_GROUPS.to_owned(), folds);
        }
        None => {
            state.other.shift_remove(FOLDED_GROUPS);
        }
    }
}

pub const PIN_TAB: &str = "pin:t:";
pub const PIN_GROUP: &str = "pin:g:";
pub const PIN_NEST_GROUP: &str = "pinn:g:";
pub const PIN_NEST_TAB: &str = "pinn:t:";
pub const GROUP_LOOK: &str = "pgc:";
pub const NO_BOX: &str = "none";
pub const PIN_ORDER: &str = "pord:g:";
pub const PIN_ROW: &str = "pinrow:";
pub const ROW: i64 = 1;
pub const TILE: i64 = 0;
pub const PIN_HOME: &str = "pgh:";
pub const PIN_LETTERS: &str = "plet:";
pub const TILE_FOLDER: &str = "tilefold:";
pub const FOLDER_NAME: &str = "tilefold:n:";

pub fn group_choice_key(key: &str) -> String {
    format!("group:{key}")
}

pub fn place_choice_key(key: &str) -> String {
    format!("place:{key}")
}

pub fn order_choice_key(key: &str) -> String {
    format!("order:{key}")
}

pub fn legacy_color(color: Option<GroupColor>) -> Value {
    match color {
        None | Some(GroupColor::NoColor) => Value::Null,
        Some(c) => Value::String(c.key().to_owned()),
    }
}

pub fn looked_color(color: Option<&Value>, look: Option<&Value>) -> Option<GroupColor> {
    let parsed = color.and_then(Value::as_str).and_then(GroupColor::from_key);
    if parsed.is_none() && look.and_then(Value::as_str) == Some(NO_BOX) {
        return Some(GroupColor::NoColor);
    }
    parsed
}

pub fn anchor_in(value: Option<&Value>) -> Option<Option<String>> {
    let a = value?.as_object()?.get("a")?;
    match a {
        Value::Null => Some(None),
        Value::String(s) => Some(Some(s.clone())),
        _ => None,
    }
}

pub fn synced_home(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|s| !ardia_state::tabs::is_blank_address(s))
        .map(|s| ardia_state::tabs::app_new_tab_address(s.to_owned()))
}

pub fn synced_folder_id(value: Option<&Value>) -> Option<String> {
    value?.as_object()?.get("f")?.as_str().map(str::to_owned)
}

pub fn synced_name(value: Option<&Value>) -> Option<String> {
    value?.as_object()?.get("n")?.as_str().map(str::to_owned)
}

pub fn marked_tile(base: &dyn Fn(&str) -> Option<Value>, key: &str) -> TabPin {
    match synced_folder_id(base(&format!("{TILE_FOLDER}{key}")).as_ref()) {
        Some(id) => {
            let name =
                synced_name(base(&format!("{FOLDER_NAME}{id}")).as_ref()).unwrap_or_default();
            TabPin::Tile {
                folder: Some(TileFolder {
                    id,
                    name,
                    renamed_at: None,
                }),
            }
        }
        None => TabPin::TILE,
    }
}

pub fn is_row(pin: Option<&TabPin>) -> bool {
    pin.is_some_and(TabPin::is_row)
}

pub fn main_windows(s: &BrowserState) -> Vec<Arc<BrowserWindow>> {
    s.window_order
        .iter()
        .filter_map(|id| s.windows.get(id))
        .filter(|w| w.kind == WindowKind::Main)
        .cloned()
        .collect()
}

pub fn home_window(s: &BrowserState, profile: &ProfileId) -> Option<WindowId> {
    let mut order: Vec<&WindowId> = Vec::new();
    for id in s.focus_order.iter().chain(s.window_order.iter()) {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    let windows: Vec<&Arc<BrowserWindow>> = order
        .into_iter()
        .filter_map(|id| s.windows.get(id))
        .filter(|w| w.kind == WindowKind::Main)
        .collect();
    let shows = |w: &BrowserWindow| {
        w.tab_ids
            .iter()
            .any(|id| s.tabs.get(id).is_some_and(|t| t.profile_id == *profile))
    };
    windows
        .iter()
        .find(|w| w.profile_id == *profile && shows(w))
        .or_else(|| windows.iter().find(|w| shows(w)))
        .or_else(|| windows.iter().find(|w| w.profile_id == *profile))
        .or_else(|| windows.first())
        .map(|w| w.id.clone())
}

pub fn windows_home_first(s: &BrowserState, home: Option<&WindowId>) -> Vec<Arc<BrowserWindow>> {
    let all = main_windows(s);
    match home.and_then(|h| s.windows.get(h)) {
        Some(home) => std::iter::once(home.clone())
            .chain(all.into_iter().filter(|w| w.id != home.id))
            .collect(),
        None => all,
    }
}

pub fn choices(s: &BrowserState, profile: &ProfileId) -> Map<String, Value> {
    s.persisted
        .pin_choices
        .get(profile.as_str())
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub fn pin_sync(s: &BrowserState, profile: &ProfileId) -> Map<String, Value> {
    s.persisted
        .pin_sync
        .get(profile.as_str())
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub fn choice_still_out(chosen: &Map<String, Value>, choice: &str, stamp: Option<&str>) -> bool {
    match chosen.get(choice).and_then(Value::as_str) {
        Some(at) => stamp.is_none_or(|stamp| stamp < at),
        None => false,
    }
}

pub fn settle_choices(cx: &CycleContext, profile: &ProfileId, published: HashMap<String, String>) {
    if published.is_empty() {
        return;
    }
    cx.host
        .update_state(|s| (settled_choices(s, profile, &published), ()));
}

fn settled_choices(
    s: &BrowserState,
    profile: &ProfileId,
    published: &HashMap<String, String>,
) -> Option<BrowserState> {
    let mine = s
        .persisted
        .pin_choices
        .get(profile.as_str())
        .and_then(Value::as_object)?;
    let left: Map<String, Value> = mine
        .iter()
        .filter(|(k, v)| published.get(*k).map(String::as_str) != v.as_str())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if left.len() == mine.len() {
        return None;
    }
    let mut next = s.clone();
    let persisted = Arc::make_mut(&mut next.persisted);
    if left.is_empty() {
        persisted.pin_choices.shift_remove(profile.as_str());
    } else {
        persisted
            .pin_choices
            .insert(profile.as_str().to_owned(), Value::Object(left));
    }
    Some(next)
}

pub fn unpinned_remotely(cx: &ExtractContext, key: &str) -> bool {
    let k = format!("{PIN_TAB}{key}");
    cx.known(&k) && cx.remote(&k).is_some_and(Value::is_null)
}

pub fn pinned_members(s: &BrowserState) -> HashSet<ardia_state::TabId> {
    ardia_state::groups::pinned_group_members(&s.groups)
}

pub(super) fn tab_mut<'a>(
    s: &'a mut BrowserState,
    id: &str,
) -> Option<&'a mut ardia_state::tabs::Tab> {
    Arc::make_mut(&mut s.tabs).get_mut(id).map(Arc::make_mut)
}

pub fn new_tab_id() -> ardia_state::TabId {
    ardia_state::TabId::new(format!("tab-{}", uuid::Uuid::new_v4().simple()))
}

pub fn new_group_id() -> ardia_state::GroupId {
    ardia_state::GroupId::new(format!("g-{}", uuid::Uuid::new_v4().simple()))
}

pub struct PinnedAdapter {
    cx: CycleContext,
    profile: ProfileId,
}

impl Adapter for PinnedAdapter {
    fn prefix(&self) -> &str {
        "pin"
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        extract::extract_pinned(&self.cx, &self.profile, cx)
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        let before = self.cx.host.state();
        let ok = apply::apply_pinned(&self.cx, &self.profile, visible, changed, records);
        let after = self.cx.host.state();
        open_tabs::note_pin_pages(&self.cx, &self.profile, &before, &after);
        ok
    }
}

pub fn adapters(
    cx: &CycleContext,
    profile: &ProfileId,
    synced_pinned: bool,
) -> Vec<Box<dyn Adapter>> {
    let mut list: Vec<Box<dyn Adapter>> = Vec::new();
    if synced_pinned {
        let area: [Box<dyn Adapter>; 7] = [
            Box::new(small::TileFoldersAdapter::new(cx, profile)),
            Box::new(small::RowsAdapter::new(cx, profile)),
            Box::new(small::OrderAdapter::new(cx, profile)),
            Box::new(small::GroupLooksAdapter::new(cx, profile)),
            Box::new(InTodaysNames(small::HomesAdapter::new(cx, profile))),
            Box::new(InTodaysNames(PinnedAdapter {
                cx: cx.clone(),
                profile: profile.clone(),
            })),
            Box::new(small::LettersAdapter::new(cx, profile)),
        ];
        list.extend(
            area.into_iter()
                .map(|adapter| until_joined(cx, profile, Box::new(super::FromSession(adapter)))),
        );
    }
    list.extend(
        open_tabs::adapters(cx, profile)
            .into_iter()
            .map(|adapter| until_joined(cx, profile, adapter)),
    );
    list
}

fn until_joined(
    cx: &CycleContext,
    profile: &ProfileId,
    adapter: Box<dyn Adapter>,
) -> Box<dyn Adapter> {
    Box::new(UntilJoined {
        adapter,
        cx: cx.clone(),
        profile: profile.clone(),
    })
}

pub fn prepare_scope(cx: &CycleContext, profile: &ProfileId, state: &mut ScopeState) {
    open_tabs::prepare(cx, profile, state);
    keep_folds(cx, profile, state);
}
