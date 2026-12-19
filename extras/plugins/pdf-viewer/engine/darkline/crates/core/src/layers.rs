//! Optional content groups (layers): the catalog a document declares, the state a viewer shows,
//! and the changes a person or an action makes to it.
//!
//! A layer is a PDF optional content group (`/OCG`): content marked with it is drawn only while
//! the group is on. The catalog here is the document's default configuration (`/OCProperties`)
//! as a tree, with the small runtime state a viewer toggles, resolved into the one
//! [`OcgVisibility`] the interpreter draws with. A document without `/OCProperties` never builds
//! a catalog and pays nothing.
//!
//! Rules the state keeps (ISO 32000-2 8.11.4.3, 12.2.5.2):
//! - A locked group can't be toggled from the layers UI; a `SetOCGState` action ignores the lock.
//! - A radio-button group (`/RBGroups`) is at most one on: turning one of its groups on turns
//!   the others off, even a locked one.
//! - A group can be turned off, and all of them can be: no group on is a legal state.

use hayro_interpret::hayro_syntax::object::ObjectIdentifier;
use hayro_interpret::OcgVisibility;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// One optional content group, by its place in the file's cross-reference table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct LayerId {
    pub obj_num: u32,
    pub gen_num: u16,
}

impl LayerId {
    pub fn new(obj_num: u32, gen_num: u16) -> Self {
        Self { obj_num, gen_num }
    }

    /// The id as one number, for cache keys and FFI.
    pub fn to_u64(self) -> u64 {
        ((self.obj_num as u64) << 16) | (self.gen_num as u64)
    }

    pub fn from_u64(v: u64) -> Self {
        Self { obj_num: (v >> 16) as u32, gen_num: (v & 0xffff) as u16 }
    }

    /// Parse `"12 0"`: an object number, a space, a generation number.
    pub fn parse(s: &str) -> Option<Self> {
        let (obj, generation) = s.split_once(' ')?;
        Some(Self { obj_num: obj.parse().ok()?, gen_num: generation.parse().ok()? })
    }

    pub(crate) fn to_object_id(self) -> ObjectIdentifier {
        ObjectIdentifier::new(self.obj_num, i32::from(self.gen_num))
    }
}

impl std::fmt::Display for LayerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.obj_num, self.gen_num)
    }
}

impl From<ObjectIdentifier> for LayerId {
    fn from(id: ObjectIdentifier) -> Self {
        Self { obj_num: id.obj_number, gen_num: id.gen_number.max(0) as u16 }
    }
}

/// What the default configuration says a group starts as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LayerBaseState {
    /// On, except where `/OFF` says otherwise.
    #[default]
    On,
    /// Off, except where `/ON` says otherwise.
    Off,
    /// Unchanged from the previous state; `/ON` and `/OFF` still apply.
    Unchanged,
}

/// Which pages a layers panel lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum LayerListMode {
    #[default]
    AllPages,
    VisiblePages,
}

/// One group, as the catalog presents it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct LayerInfo {
    pub id: LayerId,
    pub name: String,
    /// On in the document's default configuration.
    pub default_visible: bool,
    /// Toggled by an action but not by a person (`/Locked`).
    pub locked: bool,
    /// `/Intent`: `View` when the group says nothing.
    pub intent: Vec<String>,
    /// The radio-button groups it belongs to, as indices into [`LayerCatalog::rb_groups`].
    pub radio_groups: Vec<usize>,
    /// `/Usage /View /ViewState`, when the group names one.
    pub usage_view: Option<bool>,
    pub usage_print: Option<bool>,
    pub usage_export: Option<bool>,
}

/// The layers panel's tree, from the default configuration's `/Order`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "kind", rename_all = "snake_case"))]
pub enum LayerTreeNode {
    /// A toggleable group, with the groups and labels under it.
    Group { id: LayerId, children: Vec<LayerTreeNode> },
    /// A heading from `/Order` that is not an OCG (it only groups what it contains).
    Label { title: String, children: Vec<LayerTreeNode> },
}

impl LayerTreeNode {
    fn children(&self) -> &[LayerTreeNode] {
        match self {
            Self::Group { children, .. } | Self::Label { children, .. } => children,
        }
    }
}

/// A flattened row's content.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum FlatLayerKind {
    Group(LayerId),
    Label(String),
}

/// One row of the panel: its depth, the row it sits under, and whether it holds children.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct FlatLayerRow {
    pub depth: usize,
    /// The index of this row's parent in the flattened list (a `Group` or `Label` row).
    pub parent: Option<usize>,
    pub kind: FlatLayerKind,
    pub has_children: bool,
}

/// Depth-first rows of `nodes`, parents before their children.
pub fn flatten_order(nodes: &[LayerTreeNode]) -> Vec<FlatLayerRow> {
    fn walk(nodes: &[LayerTreeNode], depth: usize, parent: Option<usize>, out: &mut Vec<FlatLayerRow>) {
        for node in nodes {
            let index = out.len();
            let kind = match node {
                LayerTreeNode::Group { id, .. } => FlatLayerKind::Group(*id),
                LayerTreeNode::Label { title, .. } => FlatLayerKind::Label(title.clone()),
            };
            out.push(FlatLayerRow { depth, parent, kind, has_children: !node.children().is_empty() });
            walk(node.children(), depth + 1, Some(index), out);
        }
    }
    let mut out = Vec::new();
    walk(nodes, 0, None, &mut out);
    out
}

/// A document's optional content: its groups, the panel's order, and the default state.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct LayerCatalog {
    pub groups: Vec<LayerInfo>,
    pub order: Vec<LayerTreeNode>,
    /// Radio-button groups: turning one member on turns the others off.
    pub rb_groups: Vec<Vec<LayerId>>,
    pub base_state: LayerBaseState,
    pub list_mode: LayerListMode,
    /// The groups off in the default configuration.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub default_inactive: HashSet<LayerId>,
}

impl LayerCatalog {
    pub fn group(&self, id: LayerId) -> Option<&LayerInfo> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// Whether the panel has anything to show: at least one group in `/Order`, at any depth.
    pub fn has_ui_layers(&self) -> bool {
        fn has_group(nodes: &[LayerTreeNode]) -> bool {
            nodes.iter().any(|n| match n {
                LayerTreeNode::Group { .. } => true,
                LayerTreeNode::Label { children, .. } => has_group(children),
            })
        }
        has_group(&self.order)
    }

    /// A group from what a person or an action typed: its exact id (`"12 0"`), a bare object
    /// number when only one group has it, or its exact name.
    pub fn resolve_name_or_id(&self, query: &str) -> Option<LayerId> {
        if let Some(id) = LayerId::parse(query)
            && self.group(id).is_some()
        {
            return Some(id);
        }
        if !query.is_empty()
            && query.bytes().all(|b| b.is_ascii_digit())
            && let Ok(obj_num) = query.parse::<u32>()
        {
            let mut found = self.groups.iter().filter(|g| g.id.obj_num == obj_num);
            if let (Some(g), None) = (found.next(), found.next()) {
                return Some(g.id);
            }
        }
        self.groups.iter().find(|g| g.name == query).map(|g| g.id)
    }
}

/// One step of a `SetOCGState` action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OcgStateOp {
    On(Vec<LayerId>),
    Off(Vec<LayerId>),
    Toggle(Vec<LayerId>),
}

/// A `SetOCGState` action: its steps run left to right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetOcgStateAction {
    pub ops: Vec<OcgStateOp>,
    /// `/PreserveRB` (true when absent): turning a group on turns its radio-button siblings off.
    pub preserve_rb: bool,
}

/// What [`LayerRuntime::set_visible`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerToggleResult {
    Changed { generation: u64 },
    Unchanged,
    /// The group is `/Locked`: the UI can't toggle it.
    Locked,
    NotFound,
}

impl LayerToggleResult {
    fn changed(self) -> bool {
        matches!(self, Self::Changed { .. })
    }
}

/// The catalog and the state to draw with, at one moment.
#[derive(Clone, Debug)]
pub struct LayerSnapshot {
    pub catalog: Arc<LayerCatalog>,
    pub inactive: HashSet<LayerId>,
    pub generation: u64,
    /// The state is the document's default configuration.
    pub is_default: bool,
}

impl LayerSnapshot {
    pub fn is_visible(&self, id: LayerId) -> bool {
        !self.inactive.contains(&id)
    }

    pub fn flatten(&self) -> Vec<FlatLayerRow> {
        flatten_order(&self.catalog.order)
    }
}

struct LayerMutable {
    inactive: HashSet<LayerId>,
    visibility: Arc<OcgVisibility>,
}

/// A document's layer state: the catalog, the groups off, and the interpreter's resolved form.
pub(crate) struct LayerRuntime {
    catalog: Arc<LayerCatalog>,
    generation: AtomicU64,
    state: RwLock<LayerMutable>,
}

impl LayerRuntime {
    pub(crate) fn new(catalog: Arc<LayerCatalog>) -> Self {
        let inactive = catalog.default_inactive.clone();
        let visibility = visibility_of(&inactive);
        Self { catalog, generation: AtomicU64::new(0), state: RwLock::new(LayerMutable { inactive, visibility }) }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn has_ui_layers(&self) -> bool {
        self.catalog.has_ui_layers()
    }

    pub(crate) fn catalog(&self) -> Arc<LayerCatalog> {
        self.catalog.clone()
    }

    pub(crate) fn visibility(&self) -> Arc<OcgVisibility> {
        self.state.read().unwrap().visibility.clone()
    }

    pub(crate) fn snapshot(&self) -> LayerSnapshot {
        let state = self.state.read().unwrap();
        LayerSnapshot {
            catalog: self.catalog.clone(),
            inactive: state.inactive.clone(),
            generation: self.generation(),
            is_default: state.inactive == self.catalog.default_inactive,
        }
    }

    /// Turn `id` on or off from the layers UI; `/Locked` groups won't move.
    pub(crate) fn set_visible(&self, id: LayerId, visible: bool) -> LayerToggleResult {
        let Some(group) = self.catalog.group(id) else { return LayerToggleResult::NotFound };
        if group.locked {
            return LayerToggleResult::Locked;
        }
        let mut state = self.state.write().unwrap();
        let before = state.inactive.clone();
        if visible {
            turn_on(&self.catalog, &mut state.inactive, id, true);
        } else {
            state.inactive.insert(id);
        }
        commit(&mut state, before, &self.generation)
    }

    /// Back to the document's default configuration.
    pub(crate) fn reset(&self) -> bool {
        let mut state = self.state.write().unwrap();
        if state.inactive == self.catalog.default_inactive {
            return false;
        }
        state.inactive.clone_from(&self.catalog.default_inactive);
        state.visibility = visibility_of(&state.inactive);
        self.generation.fetch_add(1, Ordering::Release);
        true
    }

    /// Run a `SetOCGState` action. Its steps run left to right, in order, and `/Locked` is
    /// ignored (ISO 32000-2 12.6.4.13): an action is the document's own instruction.
    pub(crate) fn apply_set_ocg_state(&self, action: &SetOcgStateAction) -> bool {
        let mut state = self.state.write().unwrap();
        let before = state.inactive.clone();
        for op in &action.ops {
            match op {
                OcgStateOp::On(ids) => {
                    for &id in ids {
                        if self.catalog.group(id).is_some() {
                            turn_on(&self.catalog, &mut state.inactive, id, action.preserve_rb);
                        }
                    }
                }
                OcgStateOp::Off(ids) => {
                    for &id in ids {
                        if self.catalog.group(id).is_some() {
                            state.inactive.insert(id);
                        }
                    }
                }
                OcgStateOp::Toggle(ids) => {
                    for &id in ids {
                        if self.catalog.group(id).is_none() {
                            continue;
                        }
                        if state.inactive.contains(&id) {
                            turn_on(&self.catalog, &mut state.inactive, id, action.preserve_rb);
                        } else {
                            state.inactive.insert(id);
                        }
                    }
                }
            }
        }
        commit(&mut state, before, &self.generation).changed()
    }

    /// The visibility `turn_on` then `turn_off` gives, from the default configuration, without
    /// changing this document (a preview, a print job).
    pub(crate) fn compute_override(&self, turn_on_ids: &[LayerId], turn_off: &[LayerId], preserve_rb: bool) -> Arc<OcgVisibility> {
        let mut inactive = self.catalog.default_inactive.clone();
        for &id in turn_on_ids {
            if self.catalog.group(id).is_some() {
                turn_on(&self.catalog, &mut inactive, id, preserve_rb);
            }
        }
        for &id in turn_off {
            if self.catalog.group(id).is_some() {
                inactive.insert(id);
            }
        }
        visibility_of(&inactive)
    }
}

fn visibility_of(inactive: &HashSet<LayerId>) -> Arc<OcgVisibility> {
    if inactive.is_empty() {
        OcgVisibility::all_visible()
    } else {
        Arc::new(OcgVisibility::from_inactive(inactive.iter().map(|id| id.to_object_id())))
    }
}

/// Turn a group on, and its radio-button siblings off (even locked ones: the group is exclusive).
fn turn_on(catalog: &LayerCatalog, inactive: &mut HashSet<LayerId>, id: LayerId, preserve_rb: bool) {
    inactive.remove(&id);
    if !preserve_rb {
        return;
    }
    for group in &catalog.rb_groups {
        if group.contains(&id) {
            for &sibling in group {
                if sibling != id {
                    inactive.insert(sibling);
                }
            }
        }
    }
}

/// Take the state after a change: bump the generation and rebuild the interpreter's form when
/// the set of off groups moved.
fn commit(state: &mut LayerMutable, before: HashSet<LayerId>, generation: &AtomicU64) -> LayerToggleResult {
    if state.inactive == before {
        return LayerToggleResult::Unchanged;
    }
    state.visibility = visibility_of(&state.inactive);
    let generation = generation.fetch_add(1, Ordering::Release) + 1;
    LayerToggleResult::Changed { generation }
}