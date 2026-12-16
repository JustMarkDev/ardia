use std::collections::HashSet;
use std::sync::Arc;

use ardia_state::actions::{Action, GroupPatch, NewTab, Outcome};
use ardia_state::groups::{self, GroupColor, TabGroup};
use ardia_state::model::TabPin;
use ardia_state::{BrowserState, GroupId, ProfileId, TabId, WindowId};
use serde_json::{Map, Value, json};

use crate::control_apply_closes as closes;
use crate::control_methods::{eligible_kind, eligible_tab, last_focused_eligible};
use crate::control_ops::{NO_GROUP_ICON, NO_ROW_ICON, Op, result_ref};
use crate::control_workspace::{
    group_fields, group_label, icon_name, is_eligible_group, tab_node, window_active,
};
use crate::coordinator::AppCoordinator;

pub const SHARED_GROUPS_SIDEBAR_ONLY: &str = "shared folder groups change only from the sidebar";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changed {
    pub tabs: Vec<String>,
    pub groups: Vec<String>,
}

impl Changed {
    fn is_empty(&self) -> bool {
        self.tabs.is_empty() && self.groups.is_empty()
    }

    fn to_value(&self) -> Value {
        let mut out = Map::new();
        if !self.tabs.is_empty() {
            out.insert("tabs".into(), json!(self.tabs));
        }
        if !self.groups.is_empty() {
            out.insert("groups".into(), json!(self.groups));
        }
        Value::Object(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpError {
    pub code: &'static str,
    pub message: String,
    pub changed: Option<Changed>,
}

fn err(code: &'static str, message: impl Into<String>) -> OpError {
    OpError {
        code,
        message: message.into(),
        changed: None,
    }
}

fn fail(message: impl std::fmt::Display) -> OpError {
    err("failed", format!("Ardia didn't do that: {message}"))
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

type Done<T> = Result<T, OpError>;
type ScopeFn<'s, R> = dyn Fn(&R) -> Done<NameScope> + 's;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpResult {
    pub tabs: Option<Vec<String>>,
    pub group: Option<String>,
    pub label: Option<String>,
    pub icon: Option<Value>,
    pub outcomes: Option<Map<String, Value>>,
}

impl OpResult {
    fn tabs(ids: &[TabId]) -> Self {
        OpResult {
            tabs: Some(ids.iter().map(|t| t.to_string()).collect()),
            ..OpResult::default()
        }
    }

    pub fn to_value(&self, op: &str) -> Value {
        let mut out = Map::new();
        out.insert("op".into(), json!(op));
        if let Some(group) = &self.group {
            out.insert("group".into(), json!(group));
        }
        if let Some(label) = &self.label {
            out.insert("label".into(), json!(label));
        }
        if let Some(icon) = &self.icon {
            out.insert("icon".into(), icon.clone());
        }
        if let Some(tabs) = &self.tabs {
            out.insert("tabs".into(), json!(tabs));
        }
        if let Some(outcomes) = &self.outcomes {
            out.insert("outcomes".into(), Value::Object(outcomes.clone()));
        }
        Value::Object(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Space {
    window: WindowId,
    profile: ProfileId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorKind {
    Tab,
    Group,
}

#[derive(Clone, Debug, PartialEq)]
struct Anchor {
    kind: AnchorKind,
    id: String,
    window: WindowId,
    profile: ProfileId,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Placement {
    pinned: bool,
    row: Option<bool>,
    group: Option<Option<GroupId>>,
    before: Option<TabId>,
}

#[derive(Clone, Debug, PartialEq)]
struct Destination {
    space: Space,
    placement: Placement,
    anchor: Option<Anchor>,
    after: bool,
}

#[derive(Clone, Debug)]
enum Target {
    Unset,
    Top,
    Group(Arc<TabGroup>),
}

impl Target {
    fn group(&self) -> Option<&Arc<TabGroup>> {
        match self {
            Target::Group(g) => Some(g),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct NameScope {
    window: WindowId,
    profile: Option<ProfileId>,
}

fn folded(text: &str) -> String {
    text.trim().to_lowercase()
}

fn index_in(state: &BrowserState, id: &str) -> i64 {
    state
        .tab(id)
        .and_then(|t| state.window(t.window_id.as_str()))
        .and_then(|w| w.tab_ids.iter().position(|t| t.as_str() == id))
        .map_or(-1, |i| i as i64)
}

fn with_ancestors(state: &BrowserState, id: Option<&GroupId>) -> Vec<GroupId> {
    let Some(id) = id else {
        return Vec::new();
    };
    let mut out = vec![id.clone()];
    out.extend(groups::ancestors(&state.groups, id.as_str()));
    out
}

fn with_descendants(state: &BrowserState, id: &GroupId) -> Vec<GroupId> {
    let mut out = vec![id.clone()];
    out.extend(groups::descendants(&state.groups, id.as_str()));
    out
}

fn closed_group_for(state: &BrowserState, g: &Arc<TabGroup>) -> Arc<TabGroup> {
    let mut target = Arc::clone(g);
    while let Some(parent) = target
        .parent_id
        .as_ref()
        .and_then(|p| state.group(p.as_str()))
        .filter(|p| p.tab_ids.len() == target.tab_ids.len())
    {
        target = Arc::clone(parent);
    }
    target
}

fn next_outside(
    state: &BrowserState,
    window: &WindowId,
    profile: &ProfileId,
    from: usize,
    skip: &HashSet<TabId>,
) -> Option<TabId> {
    let w = state.window(window.as_str())?;
    w.tab_ids
        .iter()
        .skip(from)
        .find(|id| {
            !skip.contains(*id)
                && state
                    .tab(id.as_str())
                    .is_some_and(|t| &t.profile_id == profile)
        })
        .cloned()
}

fn root_of_tab(state: &BrowserState, tab: &str) -> Option<Arc<TabGroup>> {
    groups::innermost_group_of(&state.groups, tab)
        .and_then(|inner| groups::root(&state.groups, inner.as_str()))
        .and_then(|root| state.group(root.as_str()).cloned())
}

fn block_end(state: &BrowserState, tab: &TabId) -> usize {
    let Some(w) = state
        .tab(tab.as_str())
        .and_then(|t| state.window(t.window_id.as_str()))
    else {
        return 0;
    };
    let at = |id: &TabId| w.tab_ids.iter().position(|t| t == id);
    let last = match root_of_tab(state, tab.as_str()) {
        Some(root) => root.tab_ids.iter().filter_map(at).max(),
        None => at(tab),
    };
    last.map_or(0, |i| i + 1)
}

fn split_partners(state: &BrowserState, ids: &[TabId]) -> Vec<TabId> {
    let mut out: Vec<TabId> = Vec::new();
    for id in ids {
        let panes = state
            .split_of(id.as_str())
            .map(|s| s.tab_ids())
            .unwrap_or_else(|| vec![id.clone()]);
        for pane in std::iter::once(id.clone()).chain(panes) {
            if !out.contains(&pane) {
                out.push(pane);
            }
        }
    }
    out
}

fn is_pinned_row(state: &BrowserState, tab: &str) -> bool {
    state
        .tab(tab)
        .and_then(|t| t.pin.as_ref())
        .is_some_and(TabPin::is_row)
}

fn group_color(name: &str) -> Option<GroupColor> {
    if name == "neutral" {
        None
    } else {
        GroupColor::from_key(name)
    }
}

fn group_patch(op: &Op) -> GroupPatch {
    GroupPatch {
        name: op.text("name").map(str::to_owned),
        icon: op.get("icon").map(|v| v.as_str().map(str::to_owned)),
        color: op.text("color").map(group_color),
        collapsed: op.flag("collapsed"),
        ..GroupPatch::default()
    }
}

fn patch_is_empty(patch: &GroupPatch) -> bool {
    patch.name.is_none()
        && patch.icon.is_none()
        && patch.color.is_none()
        && patch.collapsed.is_none()
}

#[derive(Default)]
struct Expect {
    window: Option<WindowId>,
    profile: Option<ProfileId>,
    pinned: Option<bool>,
    parent: Option<Option<GroupId>>,
    tabs: Option<Vec<TabId>>,
    patch: GroupPatch,
}

pub struct Runner<'a> {
    c: &'a AppCoordinator,
    pub results: Vec<OpResult>,
    folders: Option<Arc<crate::shared_folders::SharedFolders>>,
}

impl<'a> Runner<'a> {
    pub fn new(c: &'a AppCoordinator) -> Self {
        Runner {
            c,
            results: Vec::new(),
            folders: crate::sync_engine::ui_bridge::shared_folders(c),
        }
    }

    fn s(&self) -> Arc<BrowserState> {
        self.c.store().snapshot()
    }

    fn act(&self, action: Action) -> Option<Outcome> {
        if self.folders.is_none()
            && crate::sync_engine::ui_bridge::can_build(self.c)
            && crate::shared_folders::removed_group(&action, &self.s()).is_some()
        {
            return None;
        }
        crate::close_warnings::without_warnings(|| self.c.dispatch_action(action))
            .inspect_err(|problem| log::debug!("an apply op changed nothing: {problem}"))
            .ok()
    }

    fn kept_open(&self, state: &BrowserState, group: &GroupId) -> bool {
        self.folders.as_ref().is_some_and(|folders| {
            crate::shared_folders::shared_group_of(state, folders, group).is_some()
        })
    }

    fn shared_root(&self, state: &BrowserState, group: &str) -> Option<GroupId> {
        let root = groups::root(&state.groups, group)?;
        self.kept_open(state, &root).then_some(root)
    }

    fn shared_root_of_tab(&self, state: &BrowserState, tab: &str) -> Option<GroupId> {
        let inner = groups::innermost_group_of(&state.groups, tab)?;
        self.shared_root(state, inner.as_str())
    }

    fn refuse_kept_open(&self, g: &TabGroup, what: &str) -> Done<()> {
        if self.kept_open(&self.s(), &g.id) {
            return Err(err(
                "refused",
                format!(
                    "Group {} is a shared folder; {what} it in the sidebar.",
                    g.id
                ),
            ));
        }
        Ok(())
    }

    fn guard_emptied(&self, leaving: &HashSet<TabId>, staying: &[GroupId]) -> Done<()> {
        if leaving.is_empty() {
            return Ok(());
        }
        let state = self.s();
        for g in state.groups.values() {
            if staying.contains(&g.id)
                || !self.kept_open(&state, &g.id)
                || g.tab_ids.is_empty()
                || !g.tab_ids.iter().all(|t| leaving.contains(t))
            {
                continue;
            }
            return Err(err(
                "refused",
                format!(
                    "That would empty shared folder {}; change it in the sidebar.",
                    g.id
                ),
            ));
        }
        Ok(())
    }

    fn tab_refs(&self, refs: &[String]) -> Done<Vec<TabId>> {
        let mut ids: Vec<TabId> = Vec::new();
        for r in refs {
            match result_ref(r) {
                None => ids.push(TabId::new(r.as_str())),
                Some(at) => {
                    let tabs = self
                        .results
                        .get(at)
                        .and_then(|res| res.tabs.as_ref())
                        .filter(|t| !t.is_empty())
                        .ok_or_else(|| err("bad_request", format!("{r} made no tabs.")))?;
                    ids.extend(tabs.iter().map(|t| TabId::new(t.as_str())));
                }
            }
        }
        let state = self.s();
        if let Some(id) = ids.iter().find(|id| !eligible_tab(&state, id.as_str())) {
            return Err(err(
                "no_window",
                format!("There's no tab {id} the ardia command can use."),
            ));
        }
        let mut seen = HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        Ok(ids)
    }

    fn tab_ref(&self, r: &str) -> Done<TabId> {
        let ids = self.tab_refs(&[r.to_owned()])?;
        if ids.len() != 1 {
            return Err(err(
                "bad_request",
                format!("{r} made {} tabs; name one.", ids.len()),
            ));
        }
        Ok(ids[0].clone())
    }

    fn any_scope(&self) -> Done<NameScope> {
        Ok(NameScope {
            window: self.default_window(None)?,
            profile: None,
        })
    }

    fn group_named(&self, name: &str, scope: &NameScope) -> Done<Arc<TabGroup>> {
        let state = self.s();
        let want = folded(name);
        let pool: Vec<&Arc<TabGroup>> = state
            .groups
            .values()
            .filter(|g| {
                is_eligible_group(&state, g.id.as_str())
                    && g.window_id == scope.window
                    && scope.profile.as_ref().is_none_or(|p| &g.profile_id == p)
            })
            .collect();
        let mut found: Vec<&Arc<TabGroup>> = pool
            .iter()
            .filter(|g| folded(&g.name) == want)
            .copied()
            .collect();
        if found.is_empty() {
            found = pool
                .iter()
                .filter(|g| g.name.trim().is_empty() && folded(&group_label(&state, g)) == want)
                .copied()
                .collect();
        }
        let place = match &scope.profile {
            Some(p) => format!("window {}, profile {p}", scope.window),
            None => format!("window {}", scope.window),
        };
        match found.as_slice() {
            [] => Err(err(
                "no_window",
                format!(
                    "There's no group named {} in {place} (ardia groups lists them; --window picks another window).",
                    quoted(name)
                ),
            )),
            [one] => Ok(Arc::clone(one)),
            many => {
                let list: Vec<String> = many
                    .iter()
                    .map(|g| {
                        let inside = g
                            .parent_id
                            .as_ref()
                            .map(|p| format!(", inside {p}"))
                            .unwrap_or_default();
                        format!(
                            "{} ({}{inside}, profile {})",
                            g.id,
                            quoted(&group_label(&state, g)),
                            g.profile_id
                        )
                    })
                    .collect();
                Err(err(
                    "bad_request",
                    format!(
                        "{} names {} groups in {place}: {}. Give one id.",
                        quoted(name),
                        many.len(),
                        list.join(", ")
                    ),
                ))
            }
        }
    }

    fn group_ref(
        &self,
        value: &Value,
        scope: &dyn Fn(&Self) -> Done<NameScope>,
    ) -> Done<Arc<TabGroup>> {
        let state = self.s();
        match value {
            Value::String(r) => {
                let id = match result_ref(r) {
                    None => state.group(r).map(|g| g.id.to_string()),
                    Some(at) => Some(
                        self.results
                            .get(at)
                            .and_then(|res| res.group.clone())
                            .ok_or_else(|| err("bad_request", format!("{r} made no group.")))?,
                    ),
                };
                if let Some(id) = id {
                    if !is_eligible_group(&state, &id) {
                        return Err(err(
                            "no_window",
                            format!("There's no group {id} the ardia command can use."),
                        ));
                    }
                    return state
                        .group(&id)
                        .cloned()
                        .ok_or_else(|| err("no_window", format!("There's no group {id}.")));
                }
                self.group_named(r, &scope(self)?)
            }
            other => {
                let name = other["name"].as_str().unwrap_or_default();
                self.group_named(name, &scope(self)?)
            }
        }
    }

    fn labelled(&self, group: &GroupId) -> OpResult {
        let state = self.s();
        match state.group(group.as_str()) {
            Some(g) => OpResult {
                group: Some(group.to_string()),
                label: Some(group_label(&state, g)),
                icon: Some(icon_name(g.icon.as_deref())),
                ..OpResult::default()
            },
            None => OpResult {
                group: Some(group.to_string()),
                ..OpResult::default()
            },
        }
    }

    fn anchor_ref(&self, r: &str) -> Done<Anchor> {
        let state = self.s();
        let group = match result_ref(r) {
            None => state.group(r).map(|g| g.id.to_string()),
            Some(at) => self.results.get(at).and_then(|res| res.group.clone()),
        };
        if let Some(group) = group {
            let g = self.group_ref(&Value::String(group), &Self::any_scope)?;
            return Ok(Anchor {
                kind: AnchorKind::Group,
                id: g.id.to_string(),
                window: g.window_id.clone(),
                profile: g.profile_id.clone(),
            });
        }
        let id = self.tab_ref(r)?;
        let t = state
            .tab(id.as_str())
            .ok_or_else(|| err("no_window", format!("There's no tab {id}.")))?;
        Ok(Anchor {
            kind: AnchorKind::Tab,
            id: id.to_string(),
            window: t.window_id.clone(),
            profile: t.profile_id.clone(),
        })
    }

    fn normal_window(&self, id: &str) -> Done<WindowId> {
        if eligible_kind(&self.s(), id) != Some("normal") {
            return Err(err(
                "no_window",
                format!("There's no window {id} the ardia command can use."),
            ));
        }
        Ok(WindowId::new(id))
    }

    fn default_window(&self, profile: Option<&ProfileId>) -> Done<WindowId> {
        let state = self.s();
        let normal = |id: &WindowId| eligible_kind(&state, id.as_str()) == Some("normal");
        let order: Vec<&WindowId> = state
            .focus_order
            .iter()
            .chain(
                state
                    .window_order
                    .iter()
                    .filter(|id| !state.focus_order.contains(id)),
            )
            .filter(|id| normal(id))
            .collect();
        let showing = profile.and_then(|p| {
            order
                .iter()
                .find(|id| {
                    state
                        .window(id.as_str())
                        .is_some_and(|w| &w.profile_id == p)
                })
                .copied()
        });
        let last = last_focused_eligible(&state).filter(normal);
        showing
            .cloned()
            .or(last)
            .or_else(|| order.first().map(|id| (*id).clone()))
            .ok_or_else(|| {
                err(
                    "no_window",
                    "No browser window the ardia command can use is open.",
                )
            })
    }

    fn space(&self, op: &Op, fallback: Option<Space>) -> Done<Space> {
        let profile = op.text("profile").map(ProfileId::new);
        let window_profile = |w: &WindowId| {
            self.s()
                .window(w.as_str())
                .map(|w| w.profile_id.clone())
                .unwrap_or_default()
        };
        if let Some(window) = op.text("window") {
            let window = self.normal_window(window)?;
            let profile = profile.unwrap_or_else(|| window_profile(&window));
            return Ok(Space { window, profile });
        }
        if let Some(fallback) = fallback
            && profile.as_ref().is_none_or(|p| p == &fallback.profile)
        {
            return Ok(fallback);
        }
        let window = self.default_window(profile.as_ref())?;
        let profile = profile.unwrap_or_else(|| window_profile(&window));
        Ok(Space { window, profile })
    }

    fn outermost(&self, anchor: &Anchor) -> Anchor {
        let state = self.s();
        let inner = match anchor.kind {
            AnchorKind::Group => Some(GroupId::new(anchor.id.as_str())),
            AnchorKind::Tab => groups::innermost_group_of(&state.groups, &anchor.id),
        };
        match inner.and_then(|g| groups::root(&state.groups, g.as_str())) {
            Some(root) => Anchor {
                kind: AnchorKind::Group,
                id: root.to_string(),
                ..anchor.clone()
            },
            None => anchor.clone(),
        }
    }

    fn beside_anchor(
        &self,
        asked: &Anchor,
        after: bool,
        moving: &HashSet<TabId>,
        group: &Target,
    ) -> Done<Destination> {
        let state = self.s();
        let anchor = if matches!(group, Target::Top) {
            self.outermost(asked)
        } else {
            asked.clone()
        };
        let Some(w) = state.window(anchor.window.as_str()) else {
            return Err(err(
                "no_window",
                format!("There's no window {}.", anchor.window),
            ));
        };
        let position = |id: &TabId| w.tab_ids.iter().position(|t| t == id);
        let placement = match anchor.kind {
            AnchorKind::Group => {
                let g = state
                    .group(&anchor.id)
                    .ok_or_else(|| err("no_window", format!("There's no group {}.", anchor.id)))?;
                let mut skip = moving.clone();
                skip.extend(g.tab_ids.iter().cloned());
                let end = g
                    .tab_ids
                    .iter()
                    .filter_map(position)
                    .max()
                    .map_or(0, |i| i + 1);
                let first = w
                    .tab_ids
                    .iter()
                    .find(|id| g.tab_ids.contains(id) && !moving.contains(*id))
                    .cloned();
                let before = if after {
                    next_outside(&state, &w.id, &anchor.profile, end, &skip)
                } else {
                    first
                };
                let group_id = match group {
                    Target::Group(target) => Some(target.id.clone()),
                    Target::Top => None,
                    Target::Unset => g.parent_id.clone(),
                };
                if g.parent_id.is_none() && g.pinned && group.group().is_none() {
                    Placement {
                        pinned: true,
                        row: Some(true),
                        group: None,
                        before,
                    }
                } else {
                    Placement {
                        pinned: false,
                        row: None,
                        group: Some(group_id),
                        before,
                    }
                }
            }
            AnchorKind::Tab => {
                let id = TabId::new(anchor.id.as_str());
                if moving.contains(&id) {
                    return Err(err(
                        "bad_request",
                        format!("Tab {id} can't go next to itself."),
                    ));
                }
                let t = state
                    .tab(id.as_str())
                    .ok_or_else(|| err("no_window", format!("There's no tab {id}.")))?;
                let before = if after {
                    next_outside(
                        &state,
                        &w.id,
                        &anchor.profile,
                        position(&id).map_or(0, |i| i + 1),
                        moving,
                    )
                } else {
                    Some(id.clone())
                };
                let group_id = match group {
                    Target::Group(target) => Some(target.id.clone()),
                    Target::Top => None,
                    Target::Unset => groups::innermost_group_of(&state.groups, id.as_str()),
                };
                if t.pin.is_some() && group.group().is_none() {
                    Placement {
                        pinned: true,
                        row: Some(is_pinned_row(&state, id.as_str())),
                        group: None,
                        before,
                    }
                } else {
                    Placement {
                        pinned: false,
                        row: None,
                        group: Some(group_id),
                        before,
                    }
                }
            }
        };
        Ok(Destination {
            space: Space {
                window: anchor.window.clone(),
                profile: anchor.profile.clone(),
            },
            placement,
            anchor: Some(anchor),
            after,
        })
    }

    fn inside_group(&self, anchor: &Anchor, group: &TabGroup) -> bool {
        match anchor.kind {
            AnchorKind::Tab => group.tab_ids.iter().any(|t| t.as_str() == anchor.id),
            AnchorKind::Group => {
                anchor.id != group.id.as_str()
                    && groups::ancestors(&self.s().groups, &anchor.id).contains(&group.id)
            }
        }
    }

    fn destination(
        &self,
        op: &Op,
        moving: &HashSet<TabId>,
        group: &Target,
    ) -> Done<Option<Destination>> {
        if let Some(r) = op.anchor() {
            let anchor = self.anchor_ref(r)?;
            if let Some(g) = group.group() {
                if anchor.window != g.window_id || anchor.profile != g.profile_id {
                    return Err(err(
                        "bad_request",
                        format!("{r} is in another window or profile than group {}.", g.id),
                    ));
                }
                if !self.inside_group(&anchor, g) {
                    return Err(err(
                        "bad_request",
                        format!("{r} isn't inside group {}.", g.id),
                    ));
                }
            }
            return self
                .beside_anchor(&anchor, op.has("after"), moving, group)
                .map(Some);
        }
        Ok(group.group().map(|g| Destination {
            space: Space {
                window: g.window_id.clone(),
                profile: g.profile_id.clone(),
            },
            placement: Placement {
                pinned: false,
                row: None,
                group: Some(Some(g.id.clone())),
                before: None,
            },
            anchor: None,
            after: false,
        }))
    }

    fn check_same(&self, dest: &Space, op: &Op) -> Done<()> {
        if let Some(window) = op.text("window")
            && window != dest.window.as_str()
        {
            return Err(err(
                "bad_request",
                format!(
                    "The destination is in window {}, not {window}.",
                    dest.window
                ),
            ));
        }
        if let Some(profile) = op.text("profile")
            && profile != dest.profile.as_str()
        {
            return Err(err(
                "bad_request",
                format!(
                    "The destination is in profile {}, not {profile}.",
                    dest.profile
                ),
            ));
        }
        Ok(())
    }

    fn with_panes(&self, ids: &[TabId]) -> Done<Vec<TabId>> {
        let state = self.s();
        let all = split_partners(&state, ids);
        if let Some(id) = all.iter().find(|id| !eligible_tab(&state, id.as_str())) {
            return Err(err(
                "no_window",
                format!(
                    "Tab {id}, in a split with the tabs named, isn't one the ardia command can use."
                ),
            ));
        }
        Ok(all)
    }

    fn organizable(&self, ids: &[TabId]) -> Done<()> {
        let state = self.s();
        for id in ids {
            let window = state.tab(id.as_str()).map(|t| t.window_id.clone());
            if window.is_none_or(|w| eligible_kind(&state, w.as_str()) != Some("normal")) {
                return Err(err(
                    "bad_request",
                    format!("Tab {id} is in Little Ardia, which holds one tab."),
                ));
            }
        }
        Ok(())
    }

    fn profile_movable(&self, ids: &[TabId], profile: &ProfileId) -> Done<()> {
        let state = self.s();
        if let Some(tile) = ids.iter().find(|id| {
            state.tab(id.as_str()).is_some_and(|t| {
                &t.profile_id != profile && t.pin.as_ref().is_some_and(TabPin::is_tile)
            })
        }) {
            return Err(err(
                "bad_request",
                format!("Tab {tile} is a Top Apps tile, which stays with its profile."),
            ));
        }
        Ok(())
    }

    fn no_split_tiles(
        &self,
        panes: &[TabId],
        placement: Option<&Placement>,
        place: &str,
    ) -> Done<()> {
        if !placement.is_some_and(|p| p.pinned && p.row == Some(false)) {
            return Ok(());
        }
        let state = self.s();
        if let Some(paired) = panes
            .iter()
            .find(|id| state.split_of(id.as_str()).is_some())
        {
            return Err(err(
                "bad_request",
                format!(
                    "Tab {paired} is in a split, whose panes pin together as rows, so it can't go {place}."
                ),
            ));
        }
        Ok(())
    }

    fn group_section(
        &self,
        dest: Option<&Destination>,
        fallback: (Option<GroupId>, bool),
        asked_pinned: Option<bool>,
        own: &HashSet<GroupId>,
    ) -> Done<(Option<GroupId>, bool)> {
        let state = self.s();
        let r = dest.and_then(|d| d.anchor.as_ref()).map(|a| a.id.clone());
        if dest.is_some_and(|d| d.placement.pinned && d.placement.row != Some(true)) {
            return Err(err(
                "bad_request",
                format!(
                    "{} is a Top Apps tile; groups don't go among tiles.",
                    r.unwrap_or_default()
                ),
            ));
        }
        let parent = match dest {
            Some(d) if d.placement.pinned => None,
            Some(d) => d.placement.group.clone().flatten(),
            None => fallback.0.clone(),
        };
        if let Some(p) = &parent
            && own.contains(p)
        {
            return Err(err(
                "bad_request",
                format!("A group can't go inside itself ({p})."),
            ));
        }
        let section_pinned = match (&parent, dest) {
            (Some(p), _) => state.group(p.as_str()).map(|g| g.pinned),
            (None, Some(d)) => Some(d.placement.pinned),
            (None, None) => None,
        };
        if let (Some(section), Some(asked)) = (section_pinned, asked_pinned)
            && section != asked
        {
            return Err(err(
                "bad_request",
                format!(
                    "{} is {} the pinned section, so the group can't be {} there.",
                    r.or_else(|| parent.as_ref().map(|p| p.to_string()))
                        .unwrap_or_default(),
                    if section { "in" } else { "outside" },
                    if asked { "pinned" } else { "unpinned" }
                ),
            ));
        }
        let pinned = section_pinned.or(asked_pinned).unwrap_or(fallback.1);
        Ok((parent, pinned))
    }

    fn leaving_tabs(&self, ids: &[TabId], to: &Space, placed: bool) -> HashSet<TabId> {
        let state = self.s();
        ids.iter()
            .filter(|id| {
                placed
                    || state
                        .tab(id.as_str())
                        .is_some_and(|t| t.window_id != to.window || t.profile_id != to.profile)
            })
            .cloned()
            .collect()
    }

    fn expect_tabs(&self, ids: &[TabId], to: &Space, placement: Option<&Placement>) -> Done<()> {
        let state = self.s();
        for id in ids {
            let Some(t) = state.tab(id.as_str()) else {
                return Err(fail(format!("tab {id} is gone.")));
            };
            if t.window_id != to.window || t.profile_id != to.profile {
                return Err(fail(format!(
                    "tab {id} isn't in window {}, profile {}.",
                    to.window, to.profile
                )));
            }
            let Some(p) = placement else {
                continue;
            };
            if p.pinned {
                let row_ok = p
                    .row
                    .is_none_or(|row| is_pinned_row(&state, id.as_str()) == row);
                if t.pin.is_none() || !row_ok {
                    return Err(fail(format!("tab {id} isn't pinned as asked.")));
                }
            } else if let Some(group) = &p.group {
                let in_group = match group {
                    Some(g) => state
                        .group(g.as_str())
                        .is_some_and(|g| g.tab_ids.contains(id)),
                    None => groups::innermost_group_of(&state.groups, id.as_str()).is_none(),
                };
                if !in_group || t.pin.is_some() {
                    return Err(fail(match group {
                        Some(g) => format!("tab {id} isn't in group {g}."),
                        None => format!("tab {id} is still in a group."),
                    }));
                }
            }
            if let Some(before) = &p.before
                && state.tab(before.as_str()).is_some()
                && index_in(&state, id.as_str()) > index_in(&state, before.as_str())
            {
                return Err(fail(format!("tab {id} isn't before {before}.")));
            }
        }
        Ok(())
    }

    fn expect_beside(&self, ids: &[TabId], anchor: Option<&Anchor>, after: bool) -> Done<()> {
        let Some(anchor) = anchor else {
            return Ok(());
        };
        let state = self.s();
        let order: Vec<TabId> = state
            .window(anchor.window.as_str())
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default();
        let at = |id: &TabId| order.iter().position(|t| t == id).map_or(-1, |i| i as i64);
        let moving: HashSet<&TabId> = ids.iter().collect();
        let marks: Vec<i64> = match anchor.kind {
            AnchorKind::Tab => vec![TabId::new(anchor.id.as_str())],
            AnchorKind::Group => state
                .group(&anchor.id)
                .map(|g| g.tab_ids.clone())
                .unwrap_or_default(),
        }
        .iter()
        .filter(|id| !moving.contains(id))
        .map(at)
        .collect();
        let edge = if after {
            marks.iter().max()
        } else {
            marks.iter().min()
        };
        let Some(edge) = edge.copied() else {
            return Ok(());
        };
        if let Some(off) = ids.iter().find(|id| {
            if after {
                at(id) <= edge
            } else {
                at(id) >= edge
            }
        }) {
            return Err(fail(format!(
                "tab {off} isn't {} {}.",
                if after { "after" } else { "before" },
                anchor.id
            )));
        }
        Ok(())
    }

    fn expect_group(&self, id: &GroupId, want: &Expect) -> Done<()> {
        let state = self.s();
        let Some(g) = state.group(id.as_str()) else {
            return Err(fail(format!("group {id} is gone.")));
        };
        let wrong = |key: &str| fail(format!("group {id}'s {key} isn't what was asked."));
        if want.window.as_ref().is_some_and(|w| w != &g.window_id) {
            return Err(wrong("windowId"));
        }
        if want.profile.as_ref().is_some_and(|p| p != &g.profile_id) {
            return Err(wrong("profileId"));
        }
        if want.pinned.is_some_and(|p| p != g.pinned) {
            return Err(wrong("pinned"));
        }
        if want.patch.name.as_ref().is_some_and(|n| n != &g.name) {
            return Err(wrong("name"));
        }
        if want.patch.icon.as_ref().is_some_and(|i| i != &g.icon) {
            return Err(wrong("icon"));
        }
        if want.patch.color.as_ref().is_some_and(|c| c != &g.color) {
            return Err(wrong("color"));
        }
        if want.patch.collapsed.is_some_and(|c| c != g.collapsed) {
            return Err(wrong("collapsed"));
        }
        if let Some(parent) = &want.parent
            && parent != &g.parent_id
        {
            return Err(fail(format!(
                "group {id} isn't inside {}.",
                parent
                    .as_ref()
                    .map_or_else(|| "the top level".to_owned(), |p| p.to_string())
            )));
        }
        if want
            .tabs
            .as_ref()
            .is_some_and(|tabs| !tabs.iter().all(|t| g.tab_ids.contains(t)))
        {
            return Err(fail(format!("group {id} doesn't hold every tab asked.")));
        }
        Ok(())
    }

    fn after_change<T>(&self, changed: Changed, check: impl FnOnce() -> Done<T>) -> Done<T> {
        check().map_err(|mut problem| {
            problem.changed = Some(changed);
            problem
        })
    }

    fn moved_into(&self, ids: &[TabId], to: &Space) -> Vec<TabId> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let state = self.s();
            let mut id = id.clone();
            if state
                .tab(id.as_str())
                .is_some_and(|t| t.profile_id != to.profile)
                && let Some(moved) = self
                    .act(Action::MoveTabsToProfile {
                        tabs: vec![id.clone()],
                        profile: to.profile.clone(),
                        before: None,
                        background: true,
                    })
                    .and_then(|o| o.tab)
            {
                id = moved;
            }
            if self
                .s()
                .tab(id.as_str())
                .is_some_and(|t| t.window_id != to.window)
            {
                self.act(Action::MoveTab {
                    tab: id.clone(),
                    window: to.window.clone(),
                    index: usize::MAX,
                });
            }
            out.push(id);
        }
        out
    }

    fn place_tab(&self, id: &TabId, p: &Placement) {
        let state = self.s();
        let Some(t) = state.tab(id.as_str()).cloned() else {
            return;
        };
        if p.pinned {
            let row = p.row.unwrap_or_else(|| match &t.pin {
                Some(pin) => pin.is_row(),
                None => state.split_of(id.as_str()).is_some(),
            });
            if t.pin.as_ref().is_none_or(|pin| pin.is_row() != row) {
                self.act(Action::PinTabs {
                    tabs: vec![id.clone()],
                    pin: Some(if row { TabPin::Row } else { TabPin::TILE }),
                });
            }
        } else {
            if t.pin.is_some() {
                self.act(Action::PinTabs {
                    tabs: vec![id.clone()],
                    pin: None,
                });
            }
            match &p.group {
                Some(Some(group)) => {
                    if groups::innermost_group_of(&self.s().groups, id.as_str()).as_ref()
                        != Some(group)
                    {
                        self.act(Action::AddToGroup {
                            group: group.clone(),
                            tabs: vec![id.clone()],
                        });
                    }
                }
                Some(None)
                    if groups::innermost_group_of(&self.s().groups, id.as_str()).is_some() =>
                {
                    self.act(Action::RemoveFromGroups {
                        tabs: vec![id.clone()],
                    });
                }
                Some(None) => {}
                None => {}
            }
        }
        if let Some(before) = p.before.as_ref().filter(|b| *b != id) {
            let window = self.s().tab(id.as_str()).map(|t| t.window_id.clone());
            if let Some(window) = window {
                self.act(Action::MoveTabs {
                    tabs: vec![id.clone()],
                    window,
                    before: Some(before.clone()),
                });
            }
        }
    }

    fn place_each(&self, ids: &[TabId], p: &Placement) {
        for id in ids {
            self.place_tab(id, p);
        }
    }

    fn open_tabs(&self, urls: &[String], to: &Space, created: &mut Vec<TabId>) -> Done<Vec<TabId>> {
        let mut ids = Vec::new();
        for url in urls {
            let made = self
                .act(Action::NewTab {
                    window: to.window.clone(),
                    tab: NewTab {
                        url: Some(url.clone()).filter(|u| !u.is_empty()),
                        profile: Some(to.profile.clone()),
                        background: true,
                        after: ids.last().cloned(),
                        ..NewTab::default()
                    },
                })
                .and_then(|o| o.tab);
            let Some(id) = made else {
                let shown = if url.is_empty() {
                    "A New Tab"
                } else {
                    url.as_str()
                };
                return Err(err(
                    "refused",
                    format!(
                        "{shown} didn't open: a tab.opening rule cancelled it, or Ardia refused it."
                    ),
                ));
            };
            ids.push(id.clone());
            created.push(id);
        }
        Ok(ids)
    }

    fn undo_open(&self, ids: &[TabId], problem: OpError, touched: Changed) -> OpError {
        if ids.is_empty() {
            let mut problem = problem;
            if !touched.is_empty() {
                problem.changed = Some(touched);
            }
            return problem;
        }
        let state = self.s();
        for id in ids
            .iter()
            .filter(|id| state.tab(id.as_str()).is_some_and(|t| t.pin.is_some()))
        {
            self.act(Action::SetPin {
                tab: id.clone(),
                pin: None,
            });
        }
        let pinned_members: Vec<TabId> = ids
            .iter()
            .filter(|id| self.s().in_pinned_container(id.as_str()))
            .cloned()
            .collect();
        if !pinned_members.is_empty() {
            self.act(Action::RemoveFromGroups {
                tabs: pinned_members,
            });
        }
        let open: Vec<TabId> = ids
            .iter()
            .filter(|id| self.s().tab(id.as_str()).is_some())
            .cloned()
            .collect();
        self.act(Action::CloseTabs {
            tabs: open,
            last_closes_window: false,
        });
        let state = self.s();
        let left: Vec<String> = ids
            .iter()
            .filter(|id| state.tab(id.as_str()).is_some())
            .map(|id| id.to_string())
            .collect();
        let undone = if left.is_empty() {
            format!(
                "; it closed the {} tab{} it opened",
                ids.len(),
                if ids.len() == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "; {} of the tabs it opened are still open: {}",
                left.len(),
                left.join(", ")
            )
        };
        let base = problem
            .message
            .strip_suffix('.')
            .unwrap_or(&problem.message);
        let mut tabs: Vec<String> = touched
            .tabs
            .iter()
            .filter(|id| state.tab(id).is_some())
            .cloned()
            .collect();
        tabs.extend(left);
        let changed = Changed {
            tabs,
            groups: touched
                .groups
                .iter()
                .filter(|id| state.group(id).is_some())
                .cloned()
                .collect(),
        };
        OpError {
            code: problem.code,
            message: format!("{base}{undone}."),
            changed: (!changed.is_empty()).then_some(changed),
        }
    }

    fn besides_own_group(&self, ids: &[TabId], to: &Space) -> Option<TabId> {
        let state = self.s();
        let first = state.tab(ids.first()?.as_str())?;
        if first.window_id != to.window {
            return None;
        }
        let skip: HashSet<TabId> = ids.iter().cloned().collect();
        next_outside(
            &state,
            &to.window,
            &to.profile,
            block_end(&state, &ids[0]),
            &skip,
        )
    }

    fn above_source(&self, ids: &[TabId], to: &Space) -> Option<TabId> {
        let state = self.s();
        let first = state.tab(ids.first()?.as_str())?;
        let source = (first.window_id == to.window && first.profile_id == to.profile)
            .then(|| root_of_tab(&state, first.id.as_str()))
            .flatten();
        let moving: HashSet<&TabId> = ids.iter().collect();
        let top = source.and_then(|source| {
            state.window(to.window.as_str()).and_then(|w| {
                w.tab_ids
                    .iter()
                    .find(|id| source.tab_ids.contains(id) && !moving.contains(id))
                    .cloned()
            })
        });
        top.or_else(|| self.besides_own_group(ids, to))
    }

    fn section_name(p: &Placement) -> String {
        if p.pinned {
            if p.row == Some(true) {
                "pinned rows".into()
            } else {
                "Top Apps tiles".into()
            }
        } else {
            match &p.group {
                Some(Some(g)) => format!("group {g}"),
                _ => "tabs".into(),
            }
        }
    }

    fn open(&self, op: &Op) -> Done<OpResult> {
        let group = match op.get("group") {
            Some(value) => Target::Group(self.group_ref(value, &|me: &Self| {
                Ok(NameScope {
                    window: me.space(op, None)?.window,
                    profile: op.text("profile").map(ProfileId::new),
                })
            })?),
            None => Target::Unset,
        };
        let pin = op.text("pin");
        if group.group().is_some() && pin.is_some() {
            return Err(err(
                "bad_request",
                "A pinned tile or row can't go into a group; pin the group instead.",
            ));
        }
        let dest = self.destination(op, &HashSet::new(), &group)?;
        if let Some(dest) = &dest {
            self.check_same(&dest.space, op)?;
        }
        let asked = pin.map(|pin| Placement {
            pinned: true,
            row: Some(pin == "row"),
            group: None,
            before: dest.as_ref().and_then(|d| d.placement.before.clone()),
        });
        if let (Some(asked), Some(dest)) = (&asked, &dest)
            && (!dest.placement.pinned
                || dest.placement.row.unwrap_or(false) != asked.row.unwrap_or(false))
        {
            return Err(err(
                "bad_request",
                format!(
                    "{} is among {}, where a pinned {} can't go.",
                    op.anchor().unwrap_or_default(),
                    Self::section_name(&dest.placement),
                    pin.unwrap_or_default()
                ),
            ));
        }
        let to = match &dest {
            Some(dest) => dest.space.clone(),
            None => self.space(op, None)?,
        };
        let placement = asked.or_else(|| dest.as_ref().map(|d| d.placement.clone()));
        let mut created = Vec::new();
        let opened = (|| {
            let ids = self.open_tabs(&op.list("urls"), &to, &mut created)?;
            if let Some(placement) = &placement {
                self.place_each(&ids, placement);
            }
            self.expect_tabs(&ids, &to, placement.as_ref())?;
            self.expect_beside(
                &ids,
                dest.as_ref().and_then(|d| d.anchor.as_ref()),
                dest.as_ref().is_some_and(|d| d.after),
            )?;
            Ok(ids)
        })();
        let ids =
            opened.map_err(|problem| self.undo_open(&created, problem, Changed::default()))?;
        if op.flag("activate") == Some(true)
            && let Some(first) = ids.first()
        {
            self.act(Action::ActivateTab { tab: first.clone() });
        }
        Ok(OpResult::tabs(&ids))
    }

    fn move_tabs(&self, op: &Op) -> Done<OpResult> {
        let ids = self.tab_refs(&op.list("tabs"))?;
        let panes = self.with_panes(&ids)?;
        self.organizable(&panes)?;
        let state = self.s();
        let first_window = state
            .tab(ids[0].as_str())
            .map(|t| t.window_id.clone())
            .unwrap_or_default();
        let group = match op.get("group") {
            None => Target::Unset,
            Some(Value::Null) => Target::Top,
            Some(value) => Target::Group(self.group_ref(value, &|me: &Self| {
                Ok(NameScope {
                    window: match op.text("window") {
                        Some(w) => me.normal_window(w)?,
                        None => first_window.clone(),
                    },
                    profile: op.text("profile").map(ProfileId::new),
                })
            })?),
        };
        let moving: HashSet<TabId> = panes.iter().cloned().collect();
        let dest = self.destination(op, &moving, &group)?;
        if let Some(dest) = &dest {
            self.check_same(&dest.space, op)?;
        }
        let first = state
            .tab(ids[0].as_str())
            .cloned()
            .ok_or_else(|| err("no_window", format!("There's no tab {}.", ids[0])))?;
        let to = match &dest {
            Some(dest) => dest.space.clone(),
            None => self.space(
                op,
                Some(Space {
                    window: first.window_id.clone(),
                    profile: first.profile_id.clone(),
                }),
            )?,
        };
        self.profile_movable(&ids, &to.profile)?;
        let anchor_id = dest
            .as_ref()
            .and_then(|d| d.anchor.as_ref())
            .map(|a| a.id.clone())
            .unwrap_or_default();
        self.no_split_tiles(
            &panes,
            dest.as_ref().map(|d| &d.placement),
            &format!("next to Top Apps tile {anchor_id}"),
        )?;
        let placement = match (&dest, &group) {
            (Some(dest), _) => Some(dest.placement.clone()),
            (None, Target::Top) => Some(Placement {
                pinned: false,
                row: None,
                group: Some(None),
                before: self.besides_own_group(&panes, &to),
            }),
            _ => None,
        };
        let mut leaving = self.leaving_tabs(&ids, &to, placement.is_some());
        if placement.is_some() {
            leaving.extend(panes.iter().cloned());
        }
        let staying = match &placement {
            Some(p) if !p.pinned => with_ancestors(&state, p.group.clone().flatten().as_ref()),
            _ => Vec::new(),
        };
        self.guard_emptied(&leaving, &staying)?;
        let ids = self.moved_into(&ids, &to);
        if let Some(placement) = &placement {
            self.place_each(&ids, placement);
        }
        let changed = Changed {
            tabs: panes.iter().map(|t| t.to_string()).collect(),
            groups: Vec::new(),
        };
        self.after_change(changed, || {
            self.expect_tabs(&ids, &to, placement.as_ref())?;
            self.expect_beside(
                &ids,
                dest.as_ref().and_then(|d| d.anchor.as_ref()),
                dest.as_ref().is_some_and(|d| d.after),
            )
        })?;
        Ok(OpResult::tabs(&ids))
    }

    fn by_space(&self, ids: &[TabId]) -> Vec<Vec<TabId>> {
        let state = self.s();
        let mut out: Vec<((WindowId, ProfileId), Vec<TabId>)> = Vec::new();
        for id in ids {
            let Some(t) = state.tab(id.as_str()) else {
                continue;
            };
            let key = (t.window_id.clone(), t.profile_id.clone());
            match out.iter_mut().find(|(k, _)| *k == key) {
                Some((_, list)) => list.push(id.clone()),
                None => out.push((key, vec![id.clone()])),
            }
        }
        out.into_iter().map(|(_, list)| list).collect()
    }

    fn pin(&self, op: &Op) -> Done<OpResult> {
        let ids = self.tab_refs(&op.list("tabs"))?;
        let panes = self.with_panes(&ids)?;
        self.organizable(&panes)?;
        let row = op.text("as").map(|a| a == "row");
        self.no_split_tiles(
            &panes,
            (row == Some(false))
                .then_some(Placement {
                    pinned: true,
                    row: Some(false),
                    group: None,
                    before: None,
                })
                .as_ref(),
            "among Top Apps tiles; pin it as a row",
        )?;
        self.guard_emptied(&panes.iter().cloned().collect(), &[])?;
        let placement = Placement {
            pinned: true,
            row,
            group: None,
            before: None,
        };
        for set in self.by_space(&panes) {
            self.place_each(&set, &placement);
        }
        let state = self.s();
        let changed = Changed {
            tabs: panes.iter().map(|t| t.to_string()).collect(),
            groups: Vec::new(),
        };
        self.after_change(changed, || {
            for id in &panes {
                let Some(t) = state.tab(id.as_str()) else {
                    return Err(fail(format!("tab {id} is gone.")));
                };
                self.expect_tabs(
                    std::slice::from_ref(id),
                    &Space {
                        window: t.window_id.clone(),
                        profile: t.profile_id.clone(),
                    },
                    Some(&placement),
                )?;
            }
            Ok(())
        })?;
        Ok(OpResult::tabs(&ids))
    }

    fn unpin(&self, op: &Op) -> Done<OpResult> {
        let ids = self.tab_refs(&op.list("tabs"))?;
        let panes = self.with_panes(&ids)?;
        self.organizable(&panes)?;
        let state = self.s();
        let own: Vec<TabId> = ids
            .iter()
            .filter(|id| state.tab(id.as_str()).is_some_and(|t| t.pin.is_some()))
            .cloned()
            .collect();
        let members: Vec<TabId> = panes
            .iter()
            .filter(|id| {
                state.tab(id.as_str()).is_some_and(|t| t.pin.is_none())
                    && state.in_pinned_container(id.as_str())
            })
            .cloned()
            .collect();
        for id in &members {
            if let Some(root) = root_of_tab(&state, id.as_str()) {
                self.refuse_kept_open(&root, "change")?;
            }
        }
        self.guard_emptied(&members.iter().cloned().collect(), &[])?;
        for id in &own {
            self.act(Action::SetPin {
                tab: id.clone(),
                pin: None,
            });
        }
        if !members.is_empty() {
            self.act(Action::RemoveFromGroups { tabs: members });
        }
        let changed = Changed {
            tabs: panes.iter().map(|t| t.to_string()).collect(),
            groups: Vec::new(),
        };
        self.after_change(changed, || {
            let state = self.s();
            if let Some(id) = ids.iter().find(|id| state.in_pinned_container(id.as_str())) {
                return Err(fail(format!("tab {id} is still pinned.")));
            }
            Ok(())
        })?;
        Ok(OpResult::tabs(&ids))
    }

    fn create_group(&self, op: &Op) -> Done<OpResult> {
        let named = match op.has("tabs") {
            true => self.tab_refs(&op.list("tabs"))?,
            false => Vec::new(),
        };
        let given = self.with_panes(&named)?;
        self.organizable(&given)?;
        let state = self.s();
        if let Some(tile) = given.iter().find(|id| {
            state
                .tab(id.as_str())
                .and_then(|t| t.pin.as_ref())
                .is_some_and(TabPin::is_tile)
        }) {
            return Err(err(
                "bad_request",
                format!("Tab {tile} is a Top Apps tile; unpin it before grouping it."),
            ));
        }
        let first_window = given
            .first()
            .and_then(|id| state.tab(id.as_str()))
            .map(|t| t.window_id.clone());
        let parent = match op.get("parent") {
            Some(value) => Some(self.group_ref(value, &|me: &Self| {
                Ok(NameScope {
                    window: match (&first_window, op.has("window")) {
                        (Some(w), false) => w.clone(),
                        _ => me.space(op, None)?.window,
                    },
                    profile: op.text("profile").map(ProfileId::new),
                })
            })?),
            None => None,
        };
        let parent_target = parent.clone().map_or(Target::Unset, Target::Group);
        let moving: HashSet<TabId> = given.iter().cloned().collect();
        let dest = self.destination(op, &moving, &parent_target)?;
        if let Some(dest) = &dest {
            self.check_same(&dest.space, op)?;
        }
        let (parent_id, pinned) = self.group_section(
            dest.as_ref(),
            (
                parent.as_ref().map(|p| p.id.clone()),
                parent.as_ref().is_none_or(|p| p.pinned),
            ),
            op.flag("pinned"),
            &HashSet::new(),
        )?;
        let first = given.first().and_then(|id| state.tab(id.as_str())).cloned();
        let to = match &dest {
            Some(dest) => dest.space.clone(),
            None => self.space(
                op,
                first.as_ref().map(|t| Space {
                    window: t.window_id.clone(),
                    profile: t.profile_id.clone(),
                }),
            )?,
        };
        self.profile_movable(&given, &to.profile)?;
        self.guard_emptied(
            &given.iter().cloned().collect(),
            &with_ancestors(&state, parent_id.as_ref()),
        )?;
        let before = match &dest {
            Some(dest) => dest.placement.before.clone(),
            None if parent_id.is_some() || given.is_empty() => None,
            None => self.above_source(&given, &to),
        };
        let mut created: Vec<TabId> = Vec::new();
        let mut made: Option<GroupId> = None;
        let built = (|| {
            if op.has("urls") {
                self.open_tabs(&op.list("urls"), &to, &mut created)?;
            }
            if given.is_empty() && created.is_empty() {
                self.open_tabs(&[String::new()], &to, &mut created)?;
            }
            let moved = self.moved_into(&given, &to);
            let ids: Vec<TabId> = moved.iter().chain(created.iter()).cloned().collect();
            let before = before.clone().or_else(|| {
                (parent_id.is_none() && given.is_empty())
                    .then(|| self.besides_own_group(&ids, &to))
                    .flatten()
            });
            let placement = if dest.is_some() && pinned && parent_id.is_none() {
                Placement {
                    pinned: true,
                    row: Some(true),
                    group: None,
                    before,
                }
            } else {
                Placement {
                    pinned: false,
                    row: None,
                    group: Some(parent_id.clone()),
                    before,
                }
            };
            self.place_each(&ids, &placement);
            let name = op.text("name").unwrap_or_default().to_owned();
            let id = self
                .act(Action::GroupTabs {
                    tabs: ids.clone(),
                    name,
                    pinned,
                })
                .and_then(|o| o.group)
                .ok_or_else(|| fail("the group couldn't be made."))?;
            made = Some(id.clone());
            let mut patch = group_patch(op);
            patch.name = None;
            if !patch_is_empty(&patch) {
                self.act(Action::UpdateGroup {
                    group: id.clone(),
                    patch: patch.clone(),
                });
            }
            if let Some(parent) = &parent_id
                && self
                    .s()
                    .group(id.as_str())
                    .is_some_and(|g| g.parent_id.as_ref() != Some(parent))
            {
                self.act(Action::MoveGroup {
                    group: id.clone(),
                    before: None,
                    pinned,
                    parent: Some(parent.clone()),
                });
            }
            self.expect_group(
                &id,
                &Expect {
                    window: Some(to.window.clone()),
                    profile: Some(to.profile.clone()),
                    pinned: Some(pinned),
                    parent: Some(parent_id.clone()),
                    tabs: Some(ids.clone()),
                    patch,
                },
            )?;
            self.expect_beside(
                &ids,
                dest.as_ref().and_then(|d| d.anchor.as_ref()),
                dest.as_ref().is_some_and(|d| d.after),
            )?;
            let mut result = self.labelled(&id);
            result.tabs = Some(ids.iter().map(|t| t.to_string()).collect());
            Ok(result)
        })();
        built.map_err(|problem| {
            self.undo_open(
                &created,
                problem,
                Changed {
                    tabs: given.iter().map(|t| t.to_string()).collect(),
                    groups: made.iter().map(|g| g.to_string()).collect(),
                },
            )
        })
    }

    fn move_group(&self, op: &Op) -> Done<OpResult> {
        let asked = self.group_ref(op.get("group").unwrap_or(&Value::Null), &Self::any_scope)?;
        let profile = match op.text("profile") {
            Some(p) => ProfileId::new(p),
            None => asked.profile_id.clone(),
        };
        let window = match op.text("window") {
            Some(w) => self.normal_window(w)?,
            None => asked.window_id.clone(),
        };
        let changes_profile = profile != asked.profile_id;
        let changes_window = window != asked.window_id;
        if changes_profile {
            self.refuse_kept_open(&asked, "move")?;
        }
        if changes_window && asked.pinned {
            return Err(err(
                "refused",
                format!(
                    "Group {} is pinned, so it's in every window of its profile.",
                    asked.id
                ),
            ));
        }
        let parent = match op.get("parent") {
            None => Target::Unset,
            Some(Value::Null) => Target::Top,
            Some(value) => {
                let scope_profile = op
                    .text("profile")
                    .map(ProfileId::new)
                    .unwrap_or_else(|| asked.profile_id.clone());
                Target::Group(self.group_ref(value, &|_: &Self| {
                    Ok(NameScope {
                        window: window.clone(),
                        profile: Some(scope_profile.clone()),
                    })
                })?)
            }
        };
        let r = op.anchor();
        let anchor = r.map(|r| self.anchor_ref(r)).transpose()?;
        if let Some(p) = parent.group()
            && (p.window_id != window || p.profile_id != profile)
        {
            return Err(err(
                "bad_request",
                format!(
                    "The parent is in another window or profile than group {} would be.",
                    asked.id
                ),
            ));
        }
        if let Some(a) = &anchor
            && (a.window != window || a.profile != profile)
        {
            return Err(err(
                "bad_request",
                format!(
                    "The anchor is in another window or profile than group {} would be.",
                    asked.id
                ),
            ));
        }
        let state = self.s();
        let own: HashSet<GroupId> = with_descendants(&state, &asked.id).into_iter().collect();
        if let Some(p) = parent.group()
            && own.contains(&p.id)
        {
            return Err(err(
                "bad_request",
                format!("Group {} can't go inside {}.", asked.id, p.id),
            ));
        }
        if let Some(a) = &anchor {
            let inside = match a.kind {
                AnchorKind::Group => own.contains(&GroupId::new(a.id.as_str())),
                AnchorKind::Tab => asked.tab_ids.iter().any(|t| t.as_str() == a.id),
            };
            if inside {
                return Err(err(
                    "bad_request",
                    format!("{} is inside group {}.", r.unwrap_or_default(), asked.id),
                ));
            }
            if let Some(p) = parent.group() {
                let within = match a.kind {
                    AnchorKind::Tab => p.tab_ids.iter().any(|t| t.as_str() == a.id),
                    AnchorKind::Group => {
                        a.id != p.id.as_str()
                            && groups::descendants(&state.groups, p.id.as_str())
                                .iter()
                                .any(|g| g.as_str() == a.id)
                    }
                };
                if !within {
                    return Err(err(
                        "bad_request",
                        format!("{} isn't inside group {}.", r.unwrap_or_default(), p.id),
                    ));
                }
            }
        }
        let moving: HashSet<TabId> = asked.tab_ids.iter().cloned().collect();
        let dest = anchor
            .as_ref()
            .map(|a| self.beside_anchor(a, op.has("after"), &moving, &parent))
            .transpose()?;
        let fallback_parent = match &parent {
            Target::Unset => asked.parent_id.clone(),
            Target::Top => None,
            Target::Group(p) => Some(p.id.clone()),
        };
        let fallback_pinned = fallback_parent
            .as_ref()
            .and_then(|p| state.group(p.as_str()))
            .map_or(asked.pinned, |p| p.pinned);
        let (parent_id, pinned) = self.group_section(
            dest.as_ref(),
            (fallback_parent, fallback_pinned),
            op.flag("pinned"),
            &own,
        )?;
        if parent_id.is_some() {
            self.refuse_kept_open(&asked, "nest")?;
        }
        if !pinned && asked.pinned {
            self.refuse_kept_open(&asked, "unpin")?;
        }
        if changes_profile || changes_window {
            self.guard_emptied(
                &asked.tab_ids.iter().cloned().collect(),
                &own.iter().cloned().collect::<Vec<_>>(),
            )?;
        }
        let mut moved = asked.id.clone();
        if changes_profile {
            moved = self.move_group_to_profile(&asked, &profile)?;
        }
        if changes_window {
            self.act(Action::MoveGroupToWindow {
                group: moved.clone(),
                window: window.clone(),
            });
        }
        let changed = Changed {
            tabs: Vec::new(),
            groups: vec![moved.to_string()],
        };
        if anchor.is_none() && matches!(parent, Target::Unset) && !op.has("pinned") {
            self.after_change(changed, || {
                self.expect_group(
                    &moved,
                    &Expect {
                        window: Some(window.clone()),
                        profile: Some(profile.clone()),
                        ..Expect::default()
                    },
                )
            })?;
            return Ok(self.labelled(&moved));
        }
        self.act(Action::MoveGroup {
            group: moved.clone(),
            before: dest.as_ref().and_then(|d| d.placement.before.clone()),
            pinned,
            parent: parent_id.clone(),
        });
        self.after_change(changed, || {
            self.expect_group(
                &moved,
                &Expect {
                    window: Some(window.clone()),
                    profile: Some(profile.clone()),
                    parent: Some(parent_id.clone()),
                    pinned: Some(pinned),
                    ..Expect::default()
                },
            )?;
            let members = self
                .s()
                .group(moved.as_str())
                .map(|g| g.tab_ids.clone())
                .unwrap_or_default();
            self.expect_beside(
                &members,
                dest.as_ref().and_then(|d| d.anchor.as_ref()),
                dest.as_ref().is_some_and(|d| d.after),
            )
        })?;
        Ok(self.labelled(&moved))
    }

    fn move_group_to_profile(&self, g: &TabGroup, profile: &ProfileId) -> Done<GroupId> {
        self.act(Action::MoveGroupToProfile {
            group: g.id.clone(),
            profile: profile.clone(),
            background: true,
            place: None,
        })
        .and_then(|o| o.group)
        .filter(|id| self.s().group(id.as_str()).is_some())
        .ok_or_else(|| fail(format!("group {} didn't move.", g.id)))
    }

    fn remove_group(&self, op: &Op) -> Done<OpResult> {
        let g = self.group_ref(op.get("group").unwrap_or(&Value::Null), &Self::any_scope)?;
        self.refuse_kept_open(&g, "remove")?;
        let target = if op.name == "group.ungroup" {
            Arc::clone(&g)
        } else {
            closed_group_for(&self.s(), &g)
        };
        let mut named = self.labelled(&target.id);
        self.refuse_kept_open(&target, "remove")?;
        if op.name != "group.ungroup" {
            self.guard_emptied(&target.tab_ids.iter().cloned().collect(), &[])?;
        }
        let pending = closes::GroupClose::before(self.c, op.name, &target);
        self.act(match op.name {
            "group.ungroup" => Action::Ungroup {
                group: g.id.clone(),
            },
            "group.close" => Action::CloseGroup {
                group: g.id.clone(),
            },
            _ => Action::DeleteGroup {
                group: g.id.clone(),
            },
        });
        if self.s().group(target.id.as_str()).is_some() {
            named.outcomes = Some(pending.waits().map_err(fail)?);
        }
        named.tabs = Some(target.tab_ids.iter().map(ToString::to_string).collect());
        Ok(named)
    }

    fn mute(&self, op: &Op, muted: bool) -> Done<OpResult> {
        let ids = self.tab_refs(&op.list("tabs"))?;
        for id in &ids {
            let state = self.s();
            if !muted
                && state
                    .tab(id.as_str())
                    .is_some_and(|t| ardia_state::mute::site_muted(&state, t))
            {
                self.act(Action::SetSiteMuted {
                    tab: id.clone(),
                    muted: false,
                });
            }
            if self.s().tab(id.as_str()).is_some_and(|t| t.muted != muted) {
                self.act(Action::SetMuted {
                    tab: id.clone(),
                    muted,
                });
            }
            if self.s().tab(id.as_str()).is_none_or(|t| t.muted != muted) {
                return Err(fail(format!(
                    "tab {id} isn't {}.",
                    if muted { "muted" } else { "unmuted" }
                )));
            }
        }
        Ok(OpResult::tabs(&ids))
    }

    fn sleep(&self, op: &Op) -> Done<OpResult> {
        let ids = self.tab_refs(&op.list("tabs"))?;
        let mut outcomes = Map::new();
        for id in &ids {
            let state = self.s();
            let outcome = match state.tab(id.as_str()) {
                None => "gone",
                Some(_) if self.c.shown_family(&state).contains(id) => "shown",
                Some(_) if state.in_pinned_container(id.as_str()) => {
                    self.act(Action::CloseTabs {
                        tabs: vec![id.clone()],
                        last_closes_window: false,
                    });
                    closes::unloaded(self.c, id)
                }
                Some(t) if !t.page.has_page() => "already",
                Some(_) => {
                    self.act(Action::SleepTabs {
                        tabs: vec![id.clone()],
                    });
                    if self.s().tab(id.as_str()).is_some_and(|t| t.page.has_page()) {
                        "refused"
                    } else {
                        "asleep"
                    }
                }
            };
            outcomes.insert(id.to_string(), json!(outcome));
        }
        Ok(OpResult {
            outcomes: Some(outcomes),
            ..OpResult::tabs(&ids)
        })
    }

    fn wake(&self, op: &Op) -> Done<OpResult> {
        let ids = self.tab_refs(&op.list("tabs"))?;
        let mut outcomes = Map::new();
        for id in &ids {
            let state = self.s();
            let outcome = match state.tab(id.as_str()) {
                None => "gone",
                Some(t) if t.page.has_page() || t.url.is_empty() => "already",
                Some(t) => {
                    let url = t.url.clone();
                    match self.act(Action::Navigate {
                        tab: id.clone(),
                        input: url,
                    }) {
                        Some(_) => "loading",
                        None => "failed",
                    }
                }
            };
            outcomes.insert(id.to_string(), json!(outcome));
        }
        Ok(OpResult {
            outcomes: Some(outcomes),
            ..OpResult::tabs(&ids)
        })
    }

    fn close(&self, op: &Op) -> Done<OpResult> {
        let ids = self.tab_refs(&op.list("tabs"))?;
        self.act(Action::CloseTabs {
            tabs: ids.clone(),
            last_closes_window: false,
        });
        let outcomes = closes::tab_close_outcomes(self.c, &self.s(), &ids)
            .map_err(|left| fail(format!("tab {left} is still open.")))?;
        Ok(OpResult {
            outcomes,
            ..OpResult::tabs(&ids)
        })
    }

    fn rename(&self, op: &Op) -> Done<OpResult> {
        let id = self.tab_ref(op.text("tab").unwrap_or_default())?;
        let title = self
            .s()
            .tab(id.as_str())
            .map(|t| t.title.clone())
            .unwrap_or_default();
        let name = op.text("title").unwrap_or_default().to_owned();
        let custom = (!name.is_empty() && name != title).then_some(name);
        self.act(Action::RenameTab {
            tab: id.clone(),
            title: custom.clone(),
        });
        if self.s().tab(id.as_str()).map(|t| t.custom_title.clone()) != Some(custom) {
            return Err(fail(format!("tab {id} wasn't renamed.")));
        }
        Ok(OpResult::tabs(std::slice::from_ref(&id)))
    }

    fn tab_icon(&self, op: &Op) -> Done<OpResult> {
        let id = self.tab_ref(op.text("tab").unwrap_or_default())?;
        let given = op.text("icon");
        let none = given == Some(NO_GROUP_ICON);
        if none && !is_pinned_row(&self.s(), id.as_str()) {
            return Err(err(
                "bad_request",
                "\"none\" is for groups and pinned rows; give null to reset a tab's icon.",
            ));
        }
        let icon = if none {
            Some(NO_ROW_ICON.to_owned())
        } else {
            given.map(str::to_owned)
        };
        self.act(Action::SetTabIcon {
            tab: id.clone(),
            icon: icon.clone(),
        });
        if self.s().tab(id.as_str()).map(|t| t.custom_icon.clone()) != Some(icon) {
            return Err(fail(format!("tab {id}'s icon didn't change.")));
        }
        Ok(OpResult::tabs(std::slice::from_ref(&id)))
    }

    fn update_group(&self, op: &Op) -> Done<OpResult> {
        let g = self.group_ref(op.get("group").unwrap_or(&Value::Null), &Self::any_scope)?;
        let patch = group_patch(op);
        self.act(Action::UpdateGroup {
            group: g.id.clone(),
            patch: patch.clone(),
        });
        self.expect_group(
            &g.id,
            &Expect {
                patch,
                ..Expect::default()
            },
        )?;
        Ok(self.labelled(&g.id))
    }

    fn resolved_group(
        &self,
        value: Option<&Value>,
        scope: Option<&ScopeFn<'_, Self>>,
    ) -> Option<GroupId> {
        let value = value.filter(|v| !v.is_null())?;
        let found = match scope {
            Some(scope) => self.group_ref(value, scope),
            None => self.group_ref(value, &Self::any_scope),
        };
        found
            .ok()
            .and_then(|g| self.shared_root(&self.s(), g.id.as_str()))
    }

    fn inside_anchor(&self, r: Option<&str>) -> Option<GroupId> {
        let anchor = self.anchor_ref(r?).ok()?;
        let state = self.s();
        match anchor.kind {
            AnchorKind::Tab => self.shared_root_of_tab(&state, &anchor.id),
            AnchorKind::Group => self
                .shared_root(&state, &anchor.id)
                .filter(|root| root.as_str() != anchor.id),
        }
    }

    fn members_shared(&self, op: &Op, key: &str) -> Option<GroupId> {
        let refs = match op.get(key)? {
            Value::Array(_) => op.list(key),
            Value::String(text) => vec![text.clone()],
            _ => return None,
        };
        let ids = self.tab_refs(&refs).ok()?;
        let state = self.s();
        ids.iter()
            .find_map(|id| self.shared_root_of_tab(&state, id.as_str()))
    }

    fn shared_touched(&self, op: &Op) -> Option<GroupId> {
        let first_tab = || {
            self.tab_refs(&op.list("tabs"))
                .ok()
                .and_then(|ids| ids.first().cloned())
        };
        let scope = |me: &Self| -> Done<NameScope> {
            let profile = op.text("profile").map(ProfileId::new);
            let window = match op.name {
                "tab.move" => match op.text("window") {
                    Some(w) => me.normal_window(w)?,
                    None => first_tab()
                        .and_then(|t| me.s().tab(t.as_str()).map(|t| t.window_id.clone()))
                        .unwrap_or_default(),
                },
                "group.create" if !op.has("window") && first_tab().is_some() => first_tab()
                    .and_then(|t| me.s().tab(t.as_str()).map(|t| t.window_id.clone()))
                    .unwrap_or_default(),
                _ => me.space(op, None)?.window,
            };
            Ok(NameScope { window, profile })
        };
        let destination = || {
            self.resolved_group(op.get("group"), Some(&scope))
                .or_else(|| self.resolved_group(op.get("parent"), Some(&scope)))
                .or_else(|| self.inside_anchor(op.text("before")))
                .or_else(|| self.inside_anchor(op.text("after")))
        };
        match op.name {
            "open" => destination(),
            "tab.move" | "group.create" => self.members_shared(op, "tabs").or_else(destination),
            "tab.pin" | "tab.unpin" | "tab.close" => self.members_shared(op, "tabs"),
            "tab.rename" => self.members_shared(op, "tab"),
            "group.update" if op.has("name") => self.resolved_group(op.get("group"), None),
            "group.move" => self
                .resolved_group(op.get("group"), None)
                .or_else(|| {
                    let asked = self.group_ref(op.get("group")?, &Self::any_scope).ok()?;
                    let window = match op.text("window") {
                        Some(w) => self.normal_window(w).ok()?,
                        None => asked.window_id.clone(),
                    };
                    let profile = op
                        .text("profile")
                        .map(ProfileId::new)
                        .unwrap_or_else(|| asked.profile_id.clone());
                    self.resolved_group(
                        op.get("parent"),
                        Some(&move |_: &Self| {
                            Ok(NameScope {
                                window: window.clone(),
                                profile: Some(profile.clone()),
                            })
                        }),
                    )
                })
                .or_else(|| self.inside_anchor(op.text("before")))
                .or_else(|| self.inside_anchor(op.text("after"))),
            "group.ungroup" | "group.close" | "group.delete" => {
                self.resolved_group(op.get("group"), None)
            }
            _ => None,
        }
    }

    pub fn run_op(&self, op: &mut Op) -> Done<OpResult> {
        if let Some(given) = op.text("profile") {
            let profile = crate::control_profiles::control_profile(&self.s(), given)
                .map_err(|error| err(error.code, error.message))?;
            if profile.as_str() != given {
                op.fields.insert("profile".into(), json!(profile.as_str()));
            }
        }
        if self.folders.is_some()
            && let Some(hit) = self.shared_touched(op)
        {
            return Err(err(
                "refused",
                format!("Group {hit} is a shared folder; {SHARED_GROUPS_SIDEBAR_ONLY}."),
            ));
        }
        match op.name {
            "open" => self.open(op),
            "tab.move" => self.move_tabs(op),
            "tab.pin" => self.pin(op),
            "tab.unpin" => self.unpin(op),
            "tab.activate" => {
                let id = self.tab_ref(op.text("tab").unwrap_or_default())?;
                self.act(Action::ActivateTab { tab: id.clone() });
                Ok(OpResult::tabs(std::slice::from_ref(&id)))
            }
            "tab.mute" => self.mute(op, true),
            "tab.unmute" => self.mute(op, false),
            "tab.sleep" => self.sleep(op),
            "tab.wake" => self.wake(op),
            "tab.close" => self.close(op),
            "tab.rename" => self.rename(op),
            "tab.icon" => self.tab_icon(op),
            "group.create" => self.create_group(op),
            "group.update" => self.update_group(op),
            "group.move" => self.move_group(op),
            _ => self.remove_group(op),
        }
    }

    pub fn settled(&self, ops: &[Op]) -> (Value, Value, Value) {
        let state = self.s();
        let mut tab_ids: Vec<String> = Vec::new();
        let mut group_ids: Vec<String> = Vec::new();
        for result in &self.results {
            for tab in result.tabs.iter().flatten() {
                if !tab_ids.contains(tab) && eligible_tab(&state, tab) {
                    tab_ids.push(tab.clone());
                }
            }
            if let Some(group) = &result.group
                && !group_ids.contains(group)
                && is_eligible_group(&state, group)
            {
                group_ids.push(group.clone());
            }
        }
        let mut windows: Vec<WindowId> = Vec::new();
        let mut note = |w: &WindowId| {
            if !windows.contains(w) {
                windows.push(w.clone());
            }
        };
        for tab in &tab_ids {
            if let Some(t) = state.tab(tab) {
                note(&t.window_id);
            }
        }
        for group in &group_ids {
            if let Some(g) = state.group(group) {
                note(&g.window_id);
            }
        }
        for op in ops {
            if let Some(window) = op.text("window")
                && eligible_kind(&state, window).is_some()
            {
                note(&WindowId::new(window));
            }
        }
        let tabs: Vec<Value> = tab_ids.iter().map(|id| tab_node(&state, id, -1)).collect();
        let groups: Vec<Value> = group_ids
            .iter()
            .filter_map(|id| state.group(id))
            .map(|g| {
                let mut fields = group_fields(&state, g);
                fields.insert(
                    "tabs".into(),
                    json!(g.tab_ids.iter().map(TabId::as_str).collect::<Vec<_>>()),
                );
                Value::Object(fields)
            })
            .collect();
        let windows: Vec<Value> = windows
            .iter()
            .map(|w| {
                json!({ "id": w.as_str(), "activeTab": window_active(&state, w.as_str()).map(|t| t.to_string()) })
            })
            .collect();
        (
            Value::Array(tabs),
            Value::Array(groups),
            Value::Array(windows),
        )
    }
}

impl AppCoordinator {
    pub(crate) fn control_apply(&self, params: &Value) -> Result<Value, crate::ipc::ControlError> {
        if let Some(fields) = params.as_object() {
            let unknown: Vec<&str> = fields
                .keys()
                .map(String::as_str)
                .filter(|key| *key != "ops")
                .collect();
            if !unknown.is_empty() {
                return Err(crate::ipc::ControlError::new(
                    "bad_request",
                    format!("apply takes ops, not {}.", unknown.join(", ")),
                ));
            }
        }
        let mut ops = match crate::control_ops::parse_ops(params.get("ops")) {
            Ok(ops) => ops,
            Err(problem) => {
                ardia_telemetry::counts::count("cli_edit_failures");
                return Err(crate::ipc::ControlError::new(problem.code, problem.message));
            }
        };
        let mut runner = Runner::new(self);
        let mut error: Option<Value> = None;
        for (index, op) in ops.iter_mut().enumerate() {
            if !self.program_control_on() {
                error = Some(
                    json!({ "index": index, "code": "failed", "message": crate::ipc::CONTROL_OFF }),
                );
                break;
            }
            match runner.run_op(op) {
                Ok(result) => runner.results.push(result),
                Err(problem) => {
                    let mut detail = json!({
                        "index": index,
                        "code": problem.code,
                        "message": format!("Operation {index} ({}): {}", op.name, problem.message),
                    });
                    if let Some(changed) = problem.changed.filter(|c| !c.is_empty()) {
                        detail["changed"] = changed.to_value();
                    }
                    error = Some(detail);
                    break;
                }
            }
        }
        let applied = &ops[..runner.results.len()];
        let group_edits = applied
            .iter()
            .filter(|op| op.name.starts_with("group."))
            .count();
        ardia_telemetry::counts::add("cli_tab_edits", (applied.len() - group_edits) as u64);
        ardia_telemetry::counts::add("cli_group_edits", group_edits as u64);
        if error.is_some() {
            ardia_telemetry::counts::count("cli_edit_failures");
        }
        let (tabs, groups, windows) = runner.settled(&ops);
        let results: Vec<Value> = runner
            .results
            .iter()
            .zip(&ops)
            .map(|(result, op)| result.to_value(op.name))
            .collect();
        let mut out = json!({
            "ok": error.is_none(),
            "applied": runner.results.len(),
            "results": results,
        });
        if let Some(error) = error {
            out["error"] = error;
        }
        out["tabs"] = tabs;
        out["groups"] = groups;
        out["windows"] = windows;
        Ok(out)
    }
}
