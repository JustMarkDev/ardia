use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::scale::px;
use ardia_state::model::{Orientation, TabPin};
use ardia_state::settings::TabHold;
use ardia_state::tabs::Tab;
use ardia_state::{Action, GroupId, ProfileId, TabId};
use ardia_theme::RgbaColor;
use ardia_theme::color::{from_oklab, oklab};
use ardia_theme::layout::sidebar;
use gpui::{
    AnchoredPositionMode, AnimationExt, AnyElement, App, Bounds, Context, DragMoveEvent,
    FontWeight, Hsla, IntoElement, ParentElement, Pixels, Point, Render, Styled, Window, anchored,
    deferred, div, point, prelude::*,
};

use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::controls::shadow;
use crate::primitives::fade_label::fade_label;
use crate::primitives::favicon::{Favicon, render_favicon};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::sidebar::drag_motion::{
    self, Lane, Metrics, Preview, Room, RoomKey, RowFrame, aim_preview, aim_rows, aim_section,
    gap_beside, pins_a_row, room_targets, split_hit,
};
use crate::sidebar::pinned_grid::{DeviceScale, GridFit, fitted_grid};
use crate::sidebar::row_look::{self, SidebarTokens};
use crate::window::chrome::{Chrome, TabDrag};

pub const PIN_ZONE_HYSTERESIS: f32 = 6.0;
pub const INTO_GROUP_HYSTERESIS: f32 = 1.0;
pub const PIN_ZONE_SLOP: f32 = 6.0;
pub const SPLIT_HOLD_MS: u64 = 250;
pub const SPLIT_STAGE_MS: u64 = 900;
pub const HELD_BAND: f32 = 0.1;
pub const SPLIT_REST_SLOP: f32 = 4.0;
pub const PANE_ZONE_SLOP: f32 = 6.0;
pub const SPLIT_GAP: f32 = 14.0;
pub const EDGE_BAND: f32 = 24.0;
pub const EDGE_REACH: f32 = 32.0;
pub const EDGE_SLOP: f32 = 10.0;
pub const EDGE_HOLD_MS: u64 = 320;
pub const EDGE_GLOW_WIDTH: f32 = 36.0;
pub const GHOST_OPACITY: f32 = 0.96;
pub const GHOST_STEP_DEEPER: f64 = 0.07;
pub const GHOST_STEP_LIGHTER: f64 = 0.015;
pub const TILE_GHOST_POINTER: f32 = 0.37;
pub const DRAG_GHOST_SHADOW: (f32, f32, f32, f32) = (0.45, 0.18, 10.0, 4.0);
const DRAG_GHOST_BORDER: f32 = 0.5;
pub const GHOST_CLIP_ROOM: f32 = DRAG_GHOST_SHADOW.2 * 3.0 + DRAG_GHOST_SHADOW.3 * 2.0;
pub const SPLIT_ROW_PREFIX: &str = "~split:";
pub const GHOST_BADGE_OFFSET: (f32, f32) = (-6.0, -4.0);

pub fn split_row_key(split: &str) -> TabId {
    TabId::from(format!("{SPLIT_ROW_PREFIX}{split}").as_str())
}

pub fn split_row_id(key: &TabId) -> Option<&str> {
    key.as_str().strip_prefix(SPLIT_ROW_PREFIX)
}

pub fn folded_group_id(key: &TabId) -> Option<&str> {
    key.as_str().strip_prefix(FOLDED_GROUP_PREFIX)
}

const FOLDED_GROUP_PREFIX: &str = "~group:";

#[derive(Clone, Debug, PartialEq)]
pub struct FoldedHead {
    pub first: TabId,
    pub members: Rc<[TabId]>,
    pub last: TabId,
    pub parent: Option<GroupId>,
    pub collapsed: bool,
}

impl FoldedHead {
    pub fn above(&self, moving: impl Fn(&TabId) -> bool) -> Option<&TabId> {
        self.members.iter().find(|tab| !moving(tab))
    }
}

mod drop_hooks;
use drop_hooks::{drop_event, in_a_group};

pub type FoldedHeads = Rc<HashMap<TabId, FoldedHead>>;

pub fn drags_split(s: &ActiveDrag) -> bool {
    split_row_id(&s.tab).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitRow {
    pub panes: Vec<TabId>,
    pub size: usize,
    pub stacked: bool,
}

impl SplitRow {
    pub fn full(&self) -> bool {
        self.size >= ardia_state::splits::MAX_SPLIT_PANES
    }
}

pub type SplitRows = Rc<HashMap<TabId, SplitRow>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitHalf {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropSpot {
    BeforeRow(TabId),
    AfterRow(TabId),
    RowsEnd,
    PinnedEnd,
    Tile(usize),
    Folder(TabId, usize),
    Split(TabId, SplitHalf),
    Group(TabId),
    Pane(TabId, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneDrag {
    pub split: TabId,
    pub panes: Rc<Vec<TabId>>,
    pub from: usize,
    pub lead: f32,
    pub content: f32,
}

impl PaneDrag {
    pub fn pitch(&self, count: usize) -> (f32, f32) {
        let gap = f32::from(px(PANE_GAP));
        let count = count.max(1) as f32;
        let width = ((self.content - gap * (count - 1.0)) / count).max(0.0);
        (width, width + gap)
    }

    pub fn index_at(&self, x: f32) -> usize {
        let (_, pitch) = self.pitch(self.panes.len());
        let gap = f32::from(px(PANE_GAP));
        let slot = ((x - self.lead + gap / 2.0) / pitch.max(1.0)).floor();
        (slot.max(0.0) as usize).min(self.panes.len().saturating_sub(1))
    }

    pub fn dragged(&self) -> Option<&TabId> {
        self.panes.get(self.from)
    }

    pub fn order_at(&self, index: usize) -> Vec<TabId> {
        let Some(dragged) = self.dragged() else {
            return self.panes.to_vec();
        };
        let mut order: Vec<TabId> = self
            .panes
            .iter()
            .filter(|p| *p != dragged)
            .cloned()
            .collect();
        order.insert(index.min(order.len()), dragged.clone());
        order
    }

    pub fn targets(&self, spot: Option<&DropSpot>) -> Vec<(TabId, f32, f32)> {
        let rest: Vec<&TabId> = self
            .panes
            .iter()
            .filter(|p| Some(*p) != self.dragged())
            .collect();
        let slot = match spot {
            Some(DropSpot::Pane(key, index)) if *key == self.split => Some(*index),
            _ => None,
        };
        let count = rest.len() + usize::from(slot.is_some());
        let (width, pitch) = self.pitch(count);
        rest.into_iter()
            .enumerate()
            .map(|(i, pane)| {
                let at = match slot {
                    Some(slot) if i >= slot => i + 1,
                    _ => i,
                };
                (pane.clone(), at as f32 * pitch, width)
            })
            .collect()
    }
}

pub const PANE_GAP: f32 = drag_motion::PANE_GAP;

#[derive(Clone, Copy, Debug)]
pub struct PaneSlot {
    pub x: drag_motion::Slide,
    pub w: drag_motion::Slide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragKind {
    Row,
    Tile,
    Group,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldStage {
    Waiting,
    Group,
    Split,
}

#[derive(Clone, Debug)]
struct SplitRest {
    target: TabId,
    at: Point<Pixels>,
    since: Instant,
    stage: HoldStage,
    due: Option<Instant>,
}

impl SplitRest {
    fn new(target: TabId, at: Point<Pixels>, since: Instant) -> Self {
        Self {
            target,
            at,
            since,
            stage: HoldStage::Waiting,
            due: None,
        }
    }

    const fn is_armed(&self) -> bool {
        !matches!(self.stage, HoldStage::Waiting)
    }

    const fn is_split(&self) -> bool {
        matches!(self.stage, HoldStage::Split)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EdgeHold {
    #[default]
    Idle,
    Armed {
        edge: Edge,
        since: Instant,
    },
    Spent,
}

impl EdgeHold {
    pub const fn edge(self) -> Option<Edge> {
        match self {
            Self::Armed { edge, .. } => Some(edge),
            Self::Idle | Self::Spent => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageHover {
    #[default]
    Off,
    Over,
    Target,
}

impl PageHover {
    pub const fn from_flags(on_page: bool, target: bool) -> Self {
        match (on_page, target) {
            (true, true) => Self::Target,
            (true, false) => Self::Over,
            (false, _) => Self::Off,
        }
    }

    pub const fn is_over(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn is_target(self) -> bool {
        matches!(self, Self::Target)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiftPhase {
    Pressed(Option<Point<Pixels>>),
    Lifted,
    ReliftPending { queued: bool },
}

impl LiftPhase {
    pub const fn is_lifted(self) -> bool {
        !matches!(self, Self::Pressed(_))
    }

    pub const fn needs_relift(self) -> bool {
        matches!(self, Self::ReliftPending { .. })
    }
}

#[derive(Clone, Debug, Default)]
pub enum DragSubject {
    #[default]
    Tab,
    Group {
        id: GroupId,
        members: Rc<HashSet<TabId>>,
        height: f32,
    },
    Folder {
        id: String,
        members: Rc<Vec<TabId>>,
    },
    Pane {
        drag: PaneDrag,
        slots: HashMap<TabId, PaneSlot>,
    },
}

impl DragSubject {
    pub fn group_id(&self) -> Option<&GroupId> {
        match self {
            Self::Group { id, .. } => Some(id),
            Self::Tab | Self::Folder { .. } | Self::Pane { .. } => None,
        }
    }

    pub fn group_height(&self) -> f32 {
        match self {
            Self::Group { height, .. } => *height,
            Self::Tab | Self::Folder { .. } | Self::Pane { .. } => 0.0,
        }
    }

    pub fn folder(&self) -> Option<(&str, &Rc<Vec<TabId>>)> {
        match self {
            Self::Folder { id, members } => Some((id.as_str(), members)),
            Self::Tab | Self::Group { .. } | Self::Pane { .. } => None,
        }
    }

    pub fn pane(&self) -> Option<&PaneDrag> {
        match self {
            Self::Pane { drag, .. } => Some(drag),
            Self::Tab | Self::Group { .. } | Self::Folder { .. } => None,
        }
    }

    pub const fn is_group_or_folder(&self) -> bool {
        matches!(self, Self::Group { .. } | Self::Folder { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileHop {
    Icon(ardia_state::ProfileId),
    Edge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileSwitchOrigin {
    Direct,
    Hold(crate::press_telemetry::DragProfileHold),
}

impl ProfileSwitchOrigin {
    pub const fn hold(self) -> Option<crate::press_telemetry::DragProfileHold> {
        match self {
            Self::Direct => None,
            Self::Hold(hold) => Some(hold),
        }
    }
}

pub(super) fn profile_shown(s: &mut ActiveDrag, profile: &ProfileId) -> ProfileSwitchOrigin {
    use crate::press_telemetry::DragProfileHold;
    match s.profiles.hop.take() {
        Some(ProfileHop::Icon(id)) if id == *profile => {
            ProfileSwitchOrigin::Hold(DragProfileHold::Icon)
        }
        Some(ProfileHop::Edge) => ProfileSwitchOrigin::Hold(DragProfileHold::Edge),
        _ => ProfileSwitchOrigin::Direct,
    }
}

pub fn note_profile_shown(window: &str, profile: &ardia_state::ProfileId) {
    if let Some(by) = with_drag(window, |s| Some(profile_shown(s, profile))) {
        crate::press_telemetry::note_drag_profile_switch(by.hold());
    }
}

#[derive(Default)]
struct WindowDrag {
    sidebar_px: Option<(f32, f32)>,
    phase: DragState,
}

#[derive(Default)]
enum DragState {
    #[default]
    Idle,
    Armed(Point<Pixels>),
    External {
        spot: DropSpot,
        at: Instant,
    },
    Active(Box<ActiveDrag>),
}

impl DragState {
    fn spot(&self) -> Option<&DropSpot> {
        match self {
            Self::Active(drag) => drag.aim.spot.as_ref(),
            Self::External { spot, .. } => Some(spot),
            Self::Idle | Self::Armed(_) => None,
        }
    }

    fn live(&self) -> bool {
        match self {
            Self::Active(_) => true,
            Self::External { at, .. } => {
                crate::sidebar::motion_clock::since(*at) < Duration::from_millis(EXTERNAL_HOLD_MS)
            }
            Self::Idle | Self::Armed(_) => false,
        }
    }

    fn start(&mut self, mut drag: ActiveDrag) {
        if let Self::Armed(at) = self {
            drag.grip.lift = LiftPhase::Pressed(Some(*at));
        }
        *self = Self::Active(Box::new(drag));
    }
}

#[derive(Clone, Debug)]
pub struct ActiveDrag {
    pub tab: TabId,
    pub kind: DragKind,
    pub subject: DragSubject,
    pub moving: Rc<Vec<TabId>>,
    serial: u64,
    pub grip: Grip,
    pub profiles: DragProfiles,
    pub aim: DropTargets,
    lanes: DropLanes,
    scroll: gpui::ScrollHandle,
    scroll_base: f32,
    scrolling: bool,
    pub page_hover: PageHover,
    pub tab_hold: TabHold,
    group_tops: Rc<Vec<(GroupId, f32)>>,
    list_top: Option<f32>,
    pinned_tail: Option<f32>,
    seam_row: Option<TabId>,
    pub tile_target: Option<f32>,
    pin_gap: Option<drag_motion::Slide>,
}

#[derive(Clone, Debug)]
pub struct Grip {
    pub lift: LiftPhase,
    pointer: Option<Point<Pixels>>,
    grab: Point<Pixels>,
    pub ghost: Option<Rc<Ghost>>,
}

#[derive(Clone, Debug)]
pub struct DragProfiles {
    pub home: ProfileId,
    pub shown: ProfileId,
    pub dot: Option<ProfileDot>,
    pub hop: Option<ProfileHop>,
    pub edge: EdgeHold,
}

#[derive(Clone, Debug)]
pub struct ProfileDot {
    pub profile: ProfileId,
    pub hold_since: Option<Instant>,
}

impl DragProfiles {
    pub fn dot_at(&self, profile: &ProfileId) -> Option<&ProfileDot> {
        self.dot.as_ref().filter(|dot| &dot.profile == profile)
    }

    pub fn held_since(&self, profile: &ProfileId) -> Option<Instant> {
        self.dot_at(profile)?.hold_since
    }

    pub(super) fn new(home: ProfileId) -> Self {
        Self {
            shown: home.clone(),
            home,
            dot: None,
            hop: None,
            edge: EdgeHold::Idle,
        }
    }

    fn at_home(&self) -> bool {
        self.shown == self.home
    }
}

#[derive(Clone, Debug, Default)]
pub struct DropTargets {
    pub spot: Option<DropSpot>,
    pub gap: Option<DropSpot>,
    pub into: Option<GroupId>,
    pub frames: Rc<Vec<RowFrame>>,
    pub source: Option<RowFrame>,
    pub room: Room,
    pub preview: Option<Preview>,
    pub group_preview: Option<Preview>,
    rest: Option<SplitRest>,
    folder: FolderHold,
    pub over_tiles: bool,
    tiles: TileGeometry,
    grid_paint: Option<GridPaint>,
}

#[derive(Clone, Debug, Default)]
enum TileGeometry {
    #[default]
    Unplaced,
    PinSlot(Bounds<Pixels>),
    Grid {
        paint: GridPaint,
        floor: f32,
        growth: f32,
        target: Rc<GridTarget>,
    },
}

impl TileGeometry {
    fn pin_slot(&self) -> bool {
        matches!(self, Self::PinSlot(_))
    }
}

pub fn begin_folder(window: &str, folder: &str, members: Vec<TabId>) {
    with_drag(window, |s| {
        s.subject = DragSubject::Folder {
            id: folder.to_owned(),
            members: Rc::new(members),
        };
    });
}

pub fn dragged_folder(window: &str) -> Option<String> {
    with_drag(window, |s| s.subject.folder().map(|(id, _)| id.to_owned()))
}

pub fn begin_group(
    window: &str,
    group: &ardia_state::GroupId,
    members: HashSet<TabId>,
    height: f32,
) {
    with_drag(window, |s| {
        s.subject = DragSubject::Group {
            id: group.clone(),
            members: Rc::new(members),
            height,
        };
    });
}

pub fn dragged_group(window: &str) -> Option<ardia_state::GroupId> {
    with_drag(window, |s| s.subject.group_id().cloned())
}

pub const FOLDER_HOLD_MS: u64 = 400;
pub const FOLDER_REACH: f32 = 0.3;
pub const FOLDER_REACH_HELD: f32 = 0.45;

#[derive(Clone, Debug, Default, PartialEq)]
enum FolderHold {
    #[default]
    Idle,
    Waiting {
        head: TabId,
        since: Instant,
    },
    Ready(TabId),
}

impl FolderHold {
    fn aim(&mut self, head: &TabId, is_folder: bool) -> Option<Instant> {
        match self {
            Self::Waiting { head: held, .. } | Self::Ready(held) if held == head => None,
            _ if is_folder => {
                *self = Self::Ready(head.clone());
                None
            }
            _ => {
                let since = crate::sidebar::motion_clock::now();
                *self = Self::Waiting {
                    head: head.clone(),
                    since,
                };
                Some(since)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TilePart {
    Gap,
    Centre,
    Before,
    After,
}

#[allow(clippy::too_many_arguments)]
pub fn tile_part(
    grid: Bounds<Pixels>,
    slot: usize,
    gap: Option<usize>,
    fit: GridFit,
    pointer: Point<Pixels>,
    folders: bool,
    held: bool,
) -> (Option<usize>, TilePart) {
    let Some(gap) = gap.filter(|g| *g != slot) else {
        return (None, TilePart::Gap);
    };
    let index = if slot < gap { slot } else { slot - 1 };
    let columns = fit.columns.max(1);
    let scale = f32::from(px(1.0));
    let (width, tile_gap, height) = (fit.width, fit.gap, fit.height);
    let x = (f32::from(pointer.x) - f32::from(grid.origin.x)) / scale;
    let y = (f32::from(pointer.y) - f32::from(grid.origin.y)) / scale;
    let mid = (slot % columns) as f32 * (width + tile_gap) + width / 2.0;
    let top = (slot / columns) as f32 * (height + tile_gap);
    let reach = if held {
        FOLDER_REACH_HELD
    } else {
        FOLDER_REACH
    };
    let centre = folders
        && (x - mid).abs() < width * reach
        && (y - (top + height / 2.0)).abs() <= (height + tile_gap) / 2.0;
    let part = if centre {
        TilePart::Centre
    } else if x < mid {
        TilePart::Before
    } else {
        TilePart::After
    };
    (Some(index), part)
}

pub const EXTERNAL_HOLD_MS: u64 = 400;

impl ActiveDrag {
    fn preview_group(&self) -> bool {
        self.tab_hold == TabHold::Group && !self.aim.rest.as_ref().is_some_and(SplitRest::is_split)
    }

    pub fn preview_moving(&self, now: Instant) -> bool {
        self.aim
            .preview
            .as_ref()
            .is_some_and(|p| p.shown.moving(now) || p.to_left.moving(now))
    }
}

pub fn external_moved(
    window: &str,
    bounds: Bounds<Pixels>,
    pointer: Point<Pixels>,
    target: Option<&TabId>,
    win: &mut Window,
) {
    if !bounds.contains(&pointer) {
        return;
    }
    let changed = with_window(window, |s| {
        let gap_above =
            target.is_some_and(|t| s.phase.spot() == Some(&DropSpot::BeforeRow(t.clone())));
        let spot = match target {
            Some(tab) => row_spot(bounds, gap_above, pointer, tab),
            None => DropSpot::RowsEnd,
        };
        let changed = s.phase.spot() != Some(&spot) || !s.phase.live();
        if let DragState::Active(drag) = &mut s.phase {
            drag.aim.spot = Some(spot);
            drag.aim.over_tiles = false;
        } else {
            s.phase = DragState::External {
                spot,
                at: crate::sidebar::motion_clock::now(),
            };
        }
        changed
    });
    if changed {
        win.refresh();
    }
}

pub fn external_left_rows(window: &str, win: &mut Window) {
    let cleared = with_window(window, |s| {
        if matches!(s.phase, DragState::External { .. }) {
            s.phase = DragState::Idle;
            return true;
        }
        false
    });
    if cleared {
        win.refresh();
    }
}

pub fn external_live(c: &Chrome) -> bool {
    with_window(c.window.id.as_str(), |s| {
        matches!(s.phase, DragState::External { .. }) && s.phase.live()
    })
}

pub fn live_spot(window: &str) -> Option<DropSpot> {
    with_window(window, |s| {
        s.phase.spot().filter(|_| s.phase.live()).cloned()
    })
}

pub fn external_index(window: &str, tab_ids: &[TabId]) -> Option<usize> {
    let spot = with_window(window, |s| {
        let spot = s.phase.spot().filter(|_| s.phase.live()).cloned();
        if matches!(s.phase, DragState::External { .. }) {
            s.phase = DragState::Idle;
        }
        spot
    });
    match spot? {
        DropSpot::BeforeRow(t) => tab_ids.iter().position(|id| *id == t),
        DropSpot::AfterRow(t) => tab_ids.iter().position(|id| *id == t).map(|i| i + 1),
        _ => None,
    }
}

crate::window::forget::window_state! {
    static DRAGS: HashMap<String, WindowDrag>;
    static WHOLE_SPLIT_PRESSES: HashMap<String, Rc<std::cell::Cell<bool>>>;
}

fn with_window<R>(window: &str, f: impl FnOnce(&mut WindowDrag) -> R) -> R {
    DRAGS.with_borrow_mut(|drags| match drags.get_mut(window) {
        Some(state) => f(state),
        None => f(drags.entry(window.to_owned()).or_default()),
    })
}

pub fn with_drag<R: Default>(window: &str, f: impl FnOnce(&mut ActiveDrag) -> R) -> R {
    DRAGS.with_borrow_mut(|drags| match drags.get_mut(window) {
        Some(WindowDrag {
            phase: DragState::Active(drag),
            ..
        }) => f(drag),
        _ => R::default(),
    })
}

pub fn active(c: &Chrome) -> bool {
    with_drag(c.window.id.as_str(), |_| true)
}

pub fn is_dragged(c: &Chrome, tab: &TabId) -> bool {
    with_drag(c.window.id.as_str(), |s| {
        s.grip.lift.is_lifted() && &s.tab == tab
    })
}

pub fn live_drag(window: &str) -> Option<TabId> {
    with_drag(window, |s| Some(s.tab.clone()))
}

thread_local! {
    static LAST_FRAME: std::cell::Cell<(u64, bool)> = const { std::cell::Cell::new((0, false)) };
}

pub fn note_frame() {
    let built = crate::sidebar::tab_row::rows_built();
    let (before, lifted) = LAST_FRAME.with(|last| last.replace((built, lifted_anywhere())));
    if lifted {
        crate::press_telemetry::note_drag_frame(built.saturating_sub(before));
    }
}

pub fn needs_every_row(window: &str) -> bool {
    with_drag(window, |s| !matches!(s.grip.lift, LiftPhase::Lifted))
}

pub fn lifted_anywhere() -> bool {
    DRAGS.with(|drags| {
        drags
            .borrow()
            .values()
            .any(|s| matches!(&s.phase, DragState::Active(drag) if drag.grip.lift.is_lifted()))
    })
}

pub fn note_page(window: &str, on_page: bool, target: bool) -> bool {
    with_drag(window, |s| {
        let next = PageHover::from_flags(on_page, target);
        let changed = s.page_hover != next;
        s.page_hover = next;
        changed
    })
}

pub fn into_group_band(top: f32, height: f32, y: f32, held: f32) -> bool {
    (y - (top + height / 2.0)).abs() < height / 3.0 + held
}

pub fn snapshot_into(window: &str) -> Option<ardia_state::GroupId> {
    with_drag(window, |s| s.aim.into.clone())
}

pub fn over_top_apps(window: &str) -> bool {
    with_drag(window, |s| s.aim.over_tiles)
}

pub fn header_shown_shift(window: &str, group: &GroupId) -> f32 {
    with_drag(window, |s| {
        if !s.grip.lift.is_lifted() {
            return 0.0;
        }
        let Some(top) = s
            .group_tops
            .iter()
            .find(|(g, _)| g == group)
            .map(|(_, top)| *top)
        else {
            return 0.0;
        };
        let anchor = |tab: &TabId| s.aim.frames.iter().find(|f| &f.tab == tab).map(|f| f.top);
        let pinned = s.list_top.is_some_and(|list_top| top < list_top);
        let above = |key: &RoomKey| match key {
            RoomKey::Above(t) => anchor(t).is_some_and(|at| at <= top),
            RoomKey::Below(t) => {
                drag_motion::group_tail(&s.aim.frames, t).is_some_and(|f| f.top < top)
            }
            RoomKey::PinnedEnd => !pinned,
            RoomKey::Source => s
                .aim
                .source
                .as_ref()
                .map(|f| f.top)
                .or_else(|| {
                    let dragged = s.subject.group_id()?;
                    s.group_tops
                        .iter()
                        .find(|(g, _)| g == dragged)
                        .map(|(_, at)| *at)
                })
                .is_some_and(|at| at < top),
            RoomKey::End => false,
        };
        let now = crate::sidebar::motion_clock::now();
        s.aim
            .room
            .still_to_move(now)
            .filter(|(key, _)| above(key))
            .map(|(_, left)| left)
            .sum()
    })
}

pub fn note_into(window: &str, group: Option<ardia_state::GroupId>) -> bool {
    let changed = with_drag(window, |s| {
        if s.aim.into == group {
            return false;
        }
        if group.is_none() {
            s.aim.gap = None;
        }
        s.aim.into = group;
        true
    });
    if changed {
        note_drop_aim(window);
    }
    changed
}

pub fn end(window: &str) {
    take_drag(window);
}

pub(super) fn take_drag(window: &str) -> Option<Box<ActiveDrag>> {
    let drag = with_window(window, |s| match std::mem::take(&mut s.phase) {
        DragState::Active(drag) => Some(drag),
        other => {
            s.phase = other;
            None
        }
    })?;
    crate::primitives::haptics::forget_aim(&format!("sidebar:{window}"));
    Some(drag)
}

pub fn cancel(window: &str, win: &mut Window, cx: &mut App) -> bool {
    let Some(state) = take_drag(window) else {
        return false;
    };
    settle_after(window, &state.tab, &state, true, None);
    cx.stop_active_drag(win);
    true
}

thread_local! {
    static SERIALS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn drag_serial(window: &str) -> Option<u64> {
    with_drag(window, |s| Some(s.serial))
}

pub fn note_press(window: &str, at: Point<Pixels>) {
    with_window(window, |s| {
        if !matches!(s.phase, DragState::Active(_)) {
            s.phase = DragState::Armed(at);
        }
    });
}

pub fn press_picks_whole_split(window: &str) -> Rc<std::cell::Cell<bool>> {
    WHOLE_SPLIT_PRESSES.with(|presses| {
        presses
            .borrow_mut()
            .entry(window.to_owned())
            .or_insert_with(|| Rc::new(std::cell::Cell::new(false)))
            .clone()
    })
}

pub fn begin(
    window: &str,
    tab: &TabId,
    kind: DragKind,
    drops: &DropContext,
    grab: Point<Pixels>,
    ghost: &Ghost,
) {
    DROP_TABLES.with(|cell| *cell.borrow_mut() = None);
    drag_motion::clear_settle(window);
    crate::press_telemetry::note_drag_began();
    let scroll = crate::sidebar::scroll_edge::handle(&format!("{window}:{}", drops.profile));
    let drag = ActiveDrag::new(
        tab.clone(),
        kind,
        drops,
        scroll,
        grab,
        Some(Rc::new(ghost.clone())),
    );
    with_window(window, |s| s.phase.start(drag));
}

impl ActiveDrag {
    #[cfg(test)]
    pub(crate) fn for_test(tab: TabId, kind: DragKind, drops: &DropContext) -> Self {
        Self::new(
            tab,
            kind,
            drops,
            gpui::ScrollHandle::new(),
            Point::default(),
            None,
        )
    }

    fn new(
        tab: TabId,
        kind: DragKind,
        drops: &DropContext,
        scroll: gpui::ScrollHandle,
        grab: Point<Pixels>,
        ghost: Option<Rc<Ghost>>,
    ) -> Self {
        Self {
            moving: Rc::new(drops.moving_with(&tab)),
            tab,
            kind,
            profiles: DragProfiles::new(drops.profile.clone()),
            scroll,
            grip: Grip {
                lift: LiftPhase::Pressed(None),
                pointer: None,
                grab,
                ghost,
            },
            subject: DragSubject::Tab,
            serial: SERIALS.with(|serial| {
                serial.set(serial.get() + 1);
                serial.get()
            }),
            aim: DropTargets::default(),
            lanes: drops.lanes(),
            tab_hold: drops.tab_hold,
            scroll_base: 0.0,
            scrolling: false,
            page_hover: PageHover::default(),
            group_tops: Rc::default(),
            list_top: None,
            pinned_tail: None,
            seam_row: None,
            tile_target: None,
            pin_gap: None,
        }
    }
}

pub fn begin_pane(window: &str, pane: PaneDrag) {
    with_drag(window, |s| {
        s.moving = Rc::new(Vec::new());
        s.subject = DragSubject::Pane {
            drag: pane,
            slots: HashMap::new(),
        };
    });
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneRoom {
    pub dragged: TabId,
    pub slots: Vec<(TabId, f32, f32)>,
    pub moving: bool,
}

pub fn pane_room(c: &Chrome, key: &TabId) -> Option<PaneRoom> {
    let now = crate::sidebar::motion_clock::now();
    with_drag(c.window.id.as_str(), |s| {
        if !s.grip.lift.is_lifted() {
            return None;
        }
        let DragSubject::Pane {
            drag: pane,
            slots: pane_slots,
        } = &s.subject
        else {
            return None;
        };
        if &pane.split != key {
            return None;
        }
        let dragged = pane.dragged()?.clone();
        let mut moving = false;
        let slots = pane
            .panes
            .iter()
            .filter(|p| **p != dragged)
            .filter_map(|p| {
                let slot = pane_slots.get(p)?;
                moving |= slot.x.moving(now) || slot.w.moving(now);
                Some((p.clone(), slot.x.value(now), slot.w.value(now)))
            })
            .collect();
        Some(PaneRoom {
            dragged,
            slots,
            moving,
        })
    })
}

fn aim_pane_slots(s: &mut ActiveDrag, now: Instant) -> bool {
    let DragSubject::Pane { drag: pane, slots } = &mut s.subject else {
        return false;
    };
    let (width, pitch) = pane.pitch(pane.panes.len());
    let mut moved = false;
    for (tab, x, w) in pane.targets(s.aim.spot.as_ref()) {
        let at = pane.panes.iter().position(|p| *p == tab).unwrap_or(0);
        let slot = slots.entry(tab).or_insert_with(|| PaneSlot {
            x: drag_motion::Slide::resting(at as f32 * pitch, drag_motion::ROOM_OMEGA),
            w: drag_motion::Slide::resting(width, drag_motion::ROOM_OMEGA),
        });
        moved |= slot.x.aim(x, now);
        moved |= slot.w.aim(w, now);
    }
    moved
        || slots
            .values()
            .any(|slot| slot.x.moving(now) || slot.w.moving(now))
}

pub fn group_hold(c: &Chrome, key: &TabId) -> Option<(f32, bool)> {
    let now = crate::sidebar::motion_clock::now();
    with_drag(c.window.id.as_str(), |s| {
        let p = s.aim.group_preview.as_ref().filter(|p| &p.tab == key)?;
        let shown = p.shown.value(now);
        let moving = p.shown.moving(now);
        (shown > 0.0 || moving).then_some((shown, moving))
    })
}

pub fn follow_page(
    s: &mut ActiveDrag,
    profile: &ardia_state::ProfileId,
    lanes: DropLanes,
    scroll: gpui::ScrollHandle,
) -> bool {
    if !s.grip.lift.is_lifted() || &s.profiles.shown == profile {
        return false;
    }
    s.profiles.shown = profile.clone();
    if matches!(s.profiles.edge, EdgeHold::Armed { .. }) {
        s.profiles.edge = EdgeHold::Idle;
    }
    s.lanes = lanes;
    s.scroll = scroll;
    s.aim = DropTargets::default();
    let queued = matches!(s.grip.lift, LiftPhase::ReliftPending { queued: true });
    s.grip.lift = LiftPhase::ReliftPending { queued };
    true
}

fn visible_group<'a>(
    mut group: &'a GroupId,
    heads: &'a FoldedHeads,
) -> (&'a GroupId, Option<TabId>) {
    let mut visible = (group, None);
    let mut child = None;
    for _ in 0..heads.len() {
        let key = drag_motion::group_row_key(group);
        let Some(head) = heads.get(&key) else {
            break;
        };
        if head.collapsed {
            visible = (group, child);
        }
        let Some(parent) = head.parent.as_ref() else {
            break;
        };
        child = Some(key);
        group = parent;
    }
    visible
}

pub fn row_snapshot(
    rows: Vec<(TabId, f32, f32, f32)>,
    tab: &TabId,
    lanes: &DropLanes,
) -> (Vec<RowFrame>, Option<RowFrame>) {
    let DropLanes {
        pins,
        groups,
        splits,
        folded: folded_heads,
        ..
    } = lanes;
    let panes: HashSet<&TabId> = splits
        .iter()
        .filter(|(key, _)| split_row_id(key).is_some())
        .flat_map(|(_, s)| s.panes.iter())
        .collect();
    let mut all: Vec<RowFrame> = rows
        .into_iter()
        .filter(|(id, ..)| !panes.contains(id))
        .filter_map(|(id, top, left, width)| {
            let (lead, panes) = match splits.get(&id) {
                Some(split) => (split.panes.first()?.clone(), split.panes.len()),
                None => (id.clone(), 1),
            };
            let pin = pins.get(&lead)?;
            if pin.as_ref().is_some_and(TabPin::is_tile) {
                return None;
            }
            let group_key = folded_group_id(&id);
            let open_group = folded_heads.get(&id).is_some_and(|head| !head.collapsed);
            Some(RowFrame {
                lane: Lane {
                    pinned: matches!(pin, Some(TabPin::Row)),
                    group: folded_heads
                        .get(&id)
                        .and_then(|head| head.parent.clone())
                        .or_else(|| {
                            groups
                                .get(&lead)
                                .map(|id| visible_group(id, folded_heads).0.clone())
                        }),
                },
                pinned_section: matches!(pin, Some(TabPin::Row)),
                splits: group_key.is_none(),
                panes,
                open_group,
                tab: id,
                top,
                left,
                width,
            })
        })
        .collect();
    all.sort_by(|a, b| a.top.total_cmp(&b.top));
    let source = all
        .iter()
        .position(|f| &f.tab == tab)
        .map(|i| all.remove(i));
    (all, source)
}

fn lift(window: &str, s: &mut ActiveDrag) {
    s.grip.lift = LiftPhase::Lifted;
    let _ = crate::sidebar::hover_card::interrupt_deferred(window);
    let tab = &s.tab;
    let lanes = &s.lanes;
    let placed = crate::sidebar::list_motion::row_frames(window);
    let (group_id, members, height) = match &s.subject {
        DragSubject::Group {
            id,
            members,
            height,
        } => (Some(id), Some(members.clone()), *height),
        DragSubject::Tab | DragSubject::Folder { .. } | DragSubject::Pane { .. } => {
            (None, None, 0.0)
        }
    };
    let block_top = group_id.and_then(|g| {
        let key = TabId::from(format!("~group:{}", g.as_str()).as_str());
        placed
            .iter()
            .find(|(id, ..)| *id == key)
            .map(|(_, top, ..)| *top)
    });
    let in_block = |id: &TabId| {
        let Some(members) = members.as_ref() else {
            return false;
        };
        match lanes.splits.get(id) {
            Some(split) => split.panes.iter().any(|pane| members.contains(pane)),
            None => members.contains(id),
        }
    };
    let rows: Vec<_> = placed
        .into_iter()
        .filter(|(id, ..)| !in_block(id))
        .filter(|(id, top, ..)| {
            folded_group_id(id).is_none()
                || block_top.is_none_or(|block| *top < block || *top >= block + height)
        })
        .map(|(id, top, left, width)| match block_top {
            Some(block) if top > block => (id, top - height, left, width),
            _ => (id, top, left, width),
        })
        .collect();
    s.group_tops = Rc::new(
        rows.iter()
            .filter_map(|(id, top, ..)| {
                let group = id.as_str().strip_prefix("~group:")?;
                Some((GroupId::new(group), *top))
            })
            .collect(),
    );
    let (mut frames, mut source) = row_snapshot(rows, tab, lanes);
    let edge = |which| {
        crate::sidebar::list_motion::section_edge(window, s.profiles.shown.as_str(), which).map(
            |at| match block_top {
                Some(block) if at > block => (at - height).max(block),
                _ => at,
            },
        )
    };
    s.list_top = edge(crate::sidebar::list_motion::SectionEdge::ListTop);
    s.pinned_tail = edge(crate::sidebar::list_motion::SectionEdge::PinnedTail);
    if let Some(list_top) = s.list_top {
        for f in frames.iter_mut().chain(source.as_mut()) {
            f.pinned_section = f.top < list_top;
        }
    }
    if source.is_some() && s.kind == DragKind::Row {
        s.aim.room.start(RoomKey::Source, Metrics::now().pitch);
    }
    if s.kind == DragKind::Group {
        s.aim.room.start(RoomKey::Source, height);
    }
    s.aim.frames = Rc::new(frames);
    s.aim.source = source;
    s.scroll_base = s.scroll_shift_now();
}

impl ActiveDrag {
    pub fn scroll_shift_now(&self) -> f32 {
        f32::from(self.scroll.offset().y)
    }

    pub fn scrolled(&self) -> f32 {
        self.scroll_shift_now() - self.scroll_base
    }

    pub fn painted_grid(&self, bounds: Bounds<Pixels>) -> GridPaint {
        GridPaint {
            bounds,
            scroll: self.scroll_shift_now(),
        }
    }

    pub fn note_grid_paint(&mut self, bounds: Bounds<Pixels>) -> GridPaint {
        let paint = self.painted_grid(bounds);
        self.aim.grid_paint = Some(paint);
        paint
    }

    pub fn hitbox_paint(&self, hitbox: Bounds<Pixels>) -> GridPaint {
        self.aim
            .grid_paint
            .filter(|paint| paint.bounds == hitbox)
            .unwrap_or_else(|| self.painted_grid(hitbox))
    }

    fn place_grid(&mut self, paint: GridPaint, target: &GridTarget, growth: f32) {
        self.aim.tiles = TileGeometry::Grid {
            paint,
            floor: f32::from(px(target.place.floor())),
            growth,
            target: Rc::new(target.clone()),
        };
    }

    pub fn tiles_now(&self) -> Option<Bounds<Pixels>> {
        match &self.aim.tiles {
            TileGeometry::Unplaced => None,
            TileGeometry::PinSlot(bounds) => Some(*bounds),
            TileGeometry::Grid { paint, target, .. } => {
                let mut bounds = paint.bounds;
                if target.place.scrolls() {
                    bounds.origin.y += gpui::px(self.scroll_shift_now() - paint.scroll);
                }
                Some(bounds)
            }
        }
    }

    pub fn over_grid(&self, pointer: Point<Pixels>, was_over: bool) -> bool {
        match &self.aim.tiles {
            TileGeometry::Unplaced => false,
            TileGeometry::PinSlot(bounds) => inside_zone(*bounds, pointer),
            TileGeometry::Grid { floor, .. } => self.tiles_now().is_some_and(|b| {
                pointer.x >= b.origin.x
                    && pointer.x <= b.right()
                    && over_pins(
                        f32::from(pointer.y),
                        f32::from(b.bottom()) + floor,
                        was_over,
                    )
            }),
        }
    }

    fn edge_speed(&self, pointer: Point<Pixels>) -> f32 {
        let view = self.scroll.bounds();
        if view.size.height <= gpui::px(0.) || !view.contains(&pointer) {
            return 0.0;
        }
        drag_motion::edge_scroll_speed(
            f32::from(pointer.y),
            f32::from(view.origin.y),
            f32::from(view.size.height),
            f32::from(crate::scale::px(drag_motion::SCROLL_EDGE)),
        )
    }
}

fn auto_scroll(window: &str, win: &mut Window, cx: &mut App) {
    let start = with_drag(window, |s| {
        let go = s.grip.lift.is_lifted()
            && !s.scrolling
            && s.grip.pointer.is_some_and(|p| s.edge_speed(p) != 0.0);
        if go {
            s.scrolling = true;
        }
        go
    });
    if !start {
        return;
    }
    let key = window.to_owned();
    win.spawn(cx, async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let more = cx
                .update(|window, cx| {
                    let moved = with_drag(&key, |s| {
                        let speed = s.grip.pointer.map_or(0.0, |p| s.edge_speed(p));
                        if speed == 0.0 {
                            s.scrolling = false;
                            return None;
                        }
                        let handle = &s.scroll;
                        let offset = handle.offset();
                        let floor = -f32::from(handle.max_offset().y);
                        let next = (f32::from(offset.y) - speed).clamp(floor.min(0.0), 0.0);
                        if (next - f32::from(offset.y)).abs() < f32::EPSILON {
                            s.scrolling = false;
                            return None;
                        }
                        handle.set_offset(point(offset.x, gpui::px(next)));
                        Some(())
                    });
                    if moved.is_some() {
                        after_autoscroll(&key, window, cx);
                        window.refresh();
                    }
                    moved.is_some()
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }
    })
    .detach();
}

pub fn retarget(window: &str, win: &mut Window, cx: &mut App) -> bool {
    let now = crate::sidebar::motion_clock::now();
    let m = Metrics::now();
    let mut hold: Option<Duration> = None;
    let changed = with_window(window, |state| {
        let sidebar_px = state.sidebar_px;
        let DragState::Active(s) = &mut state.phase else {
            return false;
        };
        let Some(pointer) = s.grip.pointer else {
            return false;
        };
        match s.grip.lift {
            LiftPhase::Pressed(press) => {
                let lifted = press.is_none_or(|press| {
                    let d = pointer - press;
                    f32::from(d.x).hypot(f32::from(d.y))
                        > f32::from(crate::scale::px(drag_motion::LIFT_SLOP))
                });
                if !lifted {
                    return false;
                }
                if !crate::primitives::virtual_list::painted_all(window) {
                    win.refresh();
                    return false;
                }
                lift(window, s);
            }
            LiftPhase::ReliftPending { .. } => {
                if crate::sidebar::pager::paging(window)
                    || !crate::primitives::virtual_list::painted_all(window)
                {
                    win.refresh();
                    return false;
                }
                lift(window, s);
            }
            LiftPhase::Lifted => {}
        }
        let before = (
            s.aim.spot.clone(),
            s.aim.gap.clone(),
            s.aim.preview.as_ref().map(|p| (p.tab.clone(), p.half)),
        );
        let (x, y) = (f32::from(pointer.x), f32::from(pointer.y) - s.scrolled());
        let away = s.profiles.dot.is_some()
            || sidebar_px.is_some_and(|(left, width)| {
                let slop = f32::from(crate::scale::px(drag_motion::AWAY_SLOP));
                x > left + width + slop || x < left - slop
            });
        let into = s.aim.into.is_some();
        let over_tiles = !away
            && !into
            && crate::sidebar::pinned_shown()
            && s.kind != DragKind::Group
            && !drags_split(s)
            && s.over_grid(pointer, s.aim.over_tiles);
        let split_over_tiles = !away
            && crate::sidebar::pinned_shown()
            && drags_split(s)
            && s.over_grid(pointer, false);
        let collapse =
            (s.kind == DragKind::Row && s.aim.source.is_some()) || s.kind == DragKind::Group;
        let mut armed: Option<(TabId, SplitHalf)> = None;
        if into {
            s.aim.rest = None;
            s.aim.spot = None;
        } else if away || split_over_tiles {
            s.aim.rest = None;
            s.aim.spot = None;
            s.aim.gap = None;
        } else if over_tiles {
            s.aim.rest = None;
            s.aim.gap = None;
            if let Some(row) = s.seam_row.take() {
                s.aim.room.start(RoomKey::Above(row), 0.0);
            }
            if s.aim.tiles.pin_slot() {
                s.aim.spot = Some(DropSpot::Tile(0));
            }
        } else {
            let seam = if s.aim.over_tiles {
                s.aim.over_tiles = false;
                if matches!(s.aim.spot, Some(DropSpot::Tile(_) | DropSpot::Folder(..))) {
                    s.aim.spot = None;
                }
                hand_seam_room(s, pointer, m)
            } else {
                None
            };
            let frames = s.aim.frames.clone();
            let source = s.aim.source.clone();
            let capsule = s.subject.pane().and_then(|pane| {
                let f = frames.iter().find(|f| f.tab == pane.split)?;
                let top =
                    drag_motion::shown_top(f, &frames, source.as_ref(), s.aim.gap.as_ref(), m);
                let slop = if matches!(s.aim.spot, Some(DropSpot::Pane(..))) {
                    f32::from(crate::scale::px(PANE_ZONE_SLOP))
                } else {
                    0.0
                };
                let inside = x >= f.left
                    && x <= f.left + f.width
                    && y >= top - slop
                    && y <= top + m.height + slop;
                inside.then(|| DropSpot::Pane(pane.split.clone(), pane.index_at(x - f.left)))
            });
            let home_page = s.profiles.at_home();
            let lone_top_app = s.kind == DragKind::Tile && s.subject.folder().is_none();
            let holds = (s.kind == DragKind::Row || lone_top_app)
                && s.profiles.edge.edge().is_none()
                && capsule.is_none()
                && ((lone_top_app && home_page)
                    || source.as_ref().is_some_and(|f| f.splits)
                    || (s.subject.pane().is_some() && home_page));
            let split_ready = s.moving.len() < 2 && !drags_split(s);
            let splits = holds && (s.tab_hold == TabHold::Group || split_ready);
            let two_stage = s.tab_hold == TabHold::Group && split_ready;
            let moving = s.moving.clone();
            let offered = splits
                .then(|| split_hit(&frames, source.as_ref(), s.aim.gap.as_ref(), point(x, y), m))
                .flatten()
                .filter(|(target, _)| !moving.contains(target))
                .or_else(|| {
                    let rest = s
                        .aim
                        .rest
                        .as_ref()
                        .filter(|r| (r.is_armed() || two_stage) && splits)?;
                    let f = frames.iter().find(|f| f.tab == rest.target)?;
                    let top =
                        drag_motion::shown_top(f, &frames, source.as_ref(), s.aim.gap.as_ref(), m);
                    let inside = x >= f.left
                        && x <= f.left + f.width
                        && y > top + m.height * HELD_BAND
                        && y < top + m.height * (1.0 - HELD_BAND);
                    let half = if x < f.left + f.width / 2.0 {
                        SplitHalf::Left
                    } else {
                        SplitHalf::Right
                    };
                    inside.then(|| (rest.target.clone(), half))
                });
            let mut waiting = None;
            let in_capsule = capsule.is_some();
            if let Some(spot) = capsule {
                s.aim.rest = None;
                s.aim.gap = None;
                s.aim.spot = Some(spot);
            }
            match offered {
                Some((target, half)) if two_stage => {
                    let now = crate::sidebar::motion_clock::now();
                    if !s
                        .aim
                        .rest
                        .as_ref()
                        .is_some_and(|rest| rest.target == target)
                    {
                        s.aim.rest = Some(SplitRest::new(target.clone(), pointer, now));
                    }
                    if let Some(rest) = s.aim.rest.as_mut() {
                        let (armed_now, next) = two_stage_hold(rest, now);
                        hold = next;
                        if armed_now {
                            armed = Some((target, half));
                        } else {
                            waiting = Some(target);
                        }
                    }
                }
                Some((target, half)) => {
                    let (ready, started) = match &s.aim.rest {
                        Some(rest) if rest.target == target => {
                            let d = pointer - rest.at;
                            let still = f32::from(d.x).hypot(f32::from(d.y))
                                <= f32::from(crate::scale::px(SPLIT_REST_SLOP));
                            let ready = rest.is_armed()
                                || (still
                                    && crate::sidebar::motion_clock::since(rest.since)
                                        >= Duration::from_millis(SPLIT_HOLD_MS));
                            if ready || still {
                                (ready, false)
                            } else {
                                (false, true)
                            }
                        }
                        _ => (false, true),
                    };
                    if started {
                        let now = crate::sidebar::motion_clock::now();
                        s.aim.rest = Some(SplitRest::new(target.clone(), pointer, now));
                        hold = Some(Duration::from_millis(SPLIT_HOLD_MS + 5));
                    }
                    if ready {
                        if let Some(rest) = s.aim.rest.as_mut() {
                            rest.stage = HoldStage::Group;
                        }
                        armed = Some((target, half));
                    } else {
                        waiting = Some(target);
                    }
                }
                None => s.aim.rest = None,
            }
            if let Some((target, half)) = armed.as_ref().filter(|_| !in_capsule) {
                s.aim.spot = Some(if s.preview_group() {
                    DropSpot::Group(target.clone())
                } else {
                    DropSpot::Split(target.clone(), *half)
                });
            } else if !in_capsule
                && !waiting.as_ref().is_some_and(|w| {
                    !matches!(s.aim.spot, Some(DropSpot::Split(..) | DropSpot::Group(_)))
                        && gap_beside(&frames, s.aim.gap.as_ref(), w)
                })
            {
                let spot = match (seam, s.list_top) {
                    (Some(spot), _) => spot,
                    (None, Some(list_top)) => {
                        let pinned = if s.kind == DragKind::Group {
                            y < list_top
                        } else {
                            over_pins(y, list_top, pins_a_row(&frames, s.aim.spot.as_ref()))
                        };
                        aim_section(
                            &frames,
                            source.as_ref(),
                            s.aim.gap.as_ref(),
                            y,
                            m,
                            pinned,
                            pinned.then_some(list_top - PIN_ZONE_HYSTERESIS),
                        )
                    }
                    (None, None) => aim_rows(&frames, source.as_ref(), s.aim.gap.as_ref(), y, m),
                };
                s.aim.gap = Some(spot.clone());
                s.aim.spot = Some(spot);
            }
        }
        s.aim.over_tiles = over_tiles;
        let edge_dropped = disarm_edge_over_tiles(s);
        let pin_gap_to = if over_tiles && s.aim.tiles.pin_slot() {
            pin_slot_pitch()
        } else {
            0.0
        };
        let pin_gap_moved = s
            .pin_gap
            .get_or_insert_with(|| drag_motion::Slide::resting(0.0, drag_motion::ROOM_OMEGA))
            .aim(pin_gap_to, now);
        let full = |target: &TabId| s.lanes.splits.get(target).is_some_and(SplitRow::full);
        let groups = s.preview_group();
        let previewed = armed.as_ref().filter(|(t, _)| !groups && !full(t));
        aim_preview(&mut s.aim.preview, previewed.map(|(t, h)| (t, *h)), now);
        let grouped = armed.as_ref().filter(|_| groups);
        aim_preview(&mut s.aim.group_preview, grouped.map(|(t, h)| (t, *h)), now);
        let panes_moved = aim_pane_slots(s, now);
        let insertion_gap = s.aim.gap.as_ref().filter(|gap| {
            **gap != DropSpot::RowsEnd
                || !matches!(s.aim.spot, Some(DropSpot::Split(..) | DropSpot::Group(_)))
        });
        let targets = room_targets(insertion_gap, collapse, m);
        let moved = s.aim.room.aim(&targets, now);
        let after = (
            s.aim.spot.clone(),
            s.aim.gap.clone(),
            s.aim.preview.as_ref().map(|p| (p.tab.clone(), p.half)),
        );
        moved || pin_gap_moved || panes_moved || edge_dropped || before != after
    });
    note_drop_aim(window);
    if let Some(after) = hold {
        drag_motion::retarget_later(window, after, win, cx);
    }
    changed
}

fn hand_seam_room(s: &mut ActiveDrag, pointer: Point<Pixels>, m: Metrics) -> Option<DropSpot> {
    let TileGeometry::Grid { floor, growth, .. } = &s.aim.tiles else {
        return None;
    };
    let grid = s.tiles_now().filter(|_| *growth > 0.0)?;
    let below = f32::from(pointer.y) - f32::from(grid.bottom());
    if below < 0.0 || below >= floor + m.height {
        return None;
    }
    let seam = f32::from(grid.bottom()) - growth - s.scrolled();
    let dragged = s.aim.source.as_ref().map(|f| &f.tab);
    let first = s
        .aim
        .frames
        .iter()
        .filter(|f| f.top >= seam && !s.moving.contains(&f.tab) && Some(&f.tab) != dragged)
        .min_by(|a, b| a.top.total_cmp(&b.top))
        .map(|f| f.tab.clone())?;
    s.aim.room.start(RoomKey::Above(first.clone()), *growth);
    s.seam_row = Some(first.clone());
    let spot = DropSpot::BeforeRow(first);
    s.aim.gap = Some(spot.clone());
    Some(spot)
}

fn two_stage_hold(rest: &mut SplitRest, now: Instant) -> (bool, Option<Duration>) {
    let arm = Duration::from_millis(SPLIT_HOLD_MS);
    let split = Duration::from_millis(SPLIT_STAGE_MS);
    let over = now.saturating_duration_since(rest.since);
    if over >= arm && matches!(rest.stage, HoldStage::Waiting) {
        rest.stage = HoldStage::Group;
        ardia_telemetry::counts::count("tab_hold_group_previews");
    }
    if over >= split && !matches!(rest.stage, HoldStage::Split) {
        rest.stage = HoldStage::Split;
        ardia_telemetry::counts::count("tab_hold_split_previews");
    }
    let threshold = if over < arm { arm } else { split };
    let pending = rest.due.is_some_and(|due| now < due);
    let next = (over < split && !pending).then(|| threshold - over + Duration::from_millis(5));
    if let Some(after) = next {
        rest.due = Some(now + after);
    }
    (rest.is_armed(), next)
}

pub fn point_moved(window: &str, pointer: Point<Pixels>, win: &mut Window, cx: &mut App) {
    let fresh = with_drag(window, |s| {
        let fresh = s.grip.pointer != Some(pointer);
        s.grip.pointer = Some(pointer);
        fresh
    });
    if fresh && retarget(window, win, cx) {
        win.refresh();
    }
    if fresh {
        auto_scroll(window, win, cx);
    }
}

pub fn row_spot(
    bounds: Bounds<Pixels>,
    gap_above: bool,
    pointer: Point<Pixels>,
    tab: &TabId,
) -> DropSpot {
    let pitch = px(sidebar::row_pitch());
    let top = if gap_above {
        bounds.origin.y + pitch
    } else {
        bounds.origin.y
    };
    let center = top + px(sidebar::row_height()) / 2.0;
    if pointer.y < center {
        DropSpot::BeforeRow(tab.clone())
    } else {
        DropSpot::AfterRow(tab.clone())
    }
}

pub fn inside_zone(zone: Bounds<Pixels>, pointer: Point<Pixels>) -> bool {
    let slop = crate::scale::px(PIN_ZONE_SLOP);
    pointer.x >= zone.origin.x - slop
        && pointer.x <= zone.right() + slop
        && pointer.y >= zone.origin.y - slop
        && pointer.y <= zone.bottom() + slop
}

pub fn over_pins(y: f32, list_top: f32, was_over: bool) -> bool {
    y < list_top
        + if was_over {
            PIN_ZONE_HYSTERESIS
        } else {
            -PIN_ZONE_HYSTERESIS
        }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeZone {
    pub left: f32,
    pub width: f32,
    pub window_width: f32,
    pub scale: f32,
}

pub fn edge_at(zone: EdgeZone, x: f32, armed: Option<Edge>) -> Option<Edge> {
    let band = EDGE_BAND * zone.scale;
    if zone.width < band * 3.0 {
        return None;
    }
    let right = zone.left + zone.width;
    let grow = |edge: Edge| {
        if armed == Some(edge) {
            EDGE_SLOP * zone.scale
        } else {
            0.0
        }
    };
    let reach = EDGE_REACH * zone.scale;
    let left_rim = if zone.left <= reach { 0.0 } else { zone.left };
    let right_rim = if right >= zone.window_width - reach {
        zone.window_width
    } else {
        right
    };
    let left_inner = zone.left + band + grow(Edge::Left);
    let left_outer = left_rim - reach - grow(Edge::Left);
    let right_inner = right - band - grow(Edge::Right);
    let right_outer = right_rim + reach + grow(Edge::Right);
    if x >= left_outer && x < left_inner {
        Some(Edge::Left)
    } else if x > right_inner && x <= right_outer {
        Some(Edge::Right)
    } else {
        None
    }
}

fn note_drop_aim(window: &str) {
    let aim = with_drag(window, |s| {
        s.grip
            .lift
            .is_lifted()
            .then(|| match (&s.aim.spot, &s.aim.into) {
                (_, Some(group)) => Some(format!("into:{group:?}")),
                (Some(spot), None) => Some(format!("{spot:?}")),
                (None, None) => None,
            })
    });
    if let Some(aim) = aim {
        crate::primitives::haptics::note_aim(&format!("sidebar:{window}"), aim);
    }
}

fn set_spot(window: &str, spot: Option<DropSpot>, over_tiles: bool, win: &mut Window) {
    let changed = with_drag(window, |s| {
        let changed = s.aim.spot != spot || s.aim.over_tiles != over_tiles;
        s.aim.spot = spot;
        s.aim.over_tiles = over_tiles;
        disarm_edge_over_tiles(s) || changed
    });
    note_drop_aim(window);
    if changed {
        win.refresh();
    }
}

fn edge_may_hop(s: &ActiveDrag) -> bool {
    s.grip.lift.is_lifted() && !s.aim.over_tiles && s.profiles.dot.is_none() && !drags_split(s)
}

fn disarm_edge_over_tiles(s: &mut ActiveDrag) -> bool {
    if !s.aim.over_tiles || !matches!(s.profiles.edge, EdgeHold::Armed { .. }) {
        return false;
    }
    s.profiles.edge = EdgeHold::Idle;
    true
}

pub(crate) fn aim_edge(
    c_window: &str,
    emit: &Emit,
    sidebar: Option<(f32, f32)>,
    pointer: Point<Pixels>,
    win: &mut Window,
    cx: &mut App,
) {
    let Some((x, w)) = sidebar else {
        return;
    };
    let scale = crate::scale::current();
    let zone = EdgeZone {
        left: x * scale,
        width: w * scale,
        window_width: f32::from(win.viewport_size().width),
        scale,
    };
    let pointer_x = f32::from(pointer.x);
    let start = with_drag(c_window, |s| {
        let edge = edge_at(zone, pointer_x, s.profiles.edge.edge()).filter(|_| edge_may_hop(s));
        match (s.profiles.edge, edge) {
            (EdgeHold::Spent, None) => {
                s.profiles.edge = EdgeHold::Idle;
                None
            }
            (EdgeHold::Idle, None) | (EdgeHold::Spent, Some(_)) => None,
            (EdgeHold::Armed { .. }, None) => {
                s.profiles.edge = EdgeHold::Idle;
                Some(None)
            }
            (EdgeHold::Armed { edge: cur, .. }, Some(next)) if cur == next => None,
            (EdgeHold::Idle | EdgeHold::Armed { .. }, Some(next)) => {
                s.profiles.edge = EdgeHold::Armed {
                    edge: next,
                    since: crate::sidebar::motion_clock::now(),
                };
                s.aim.rest = None;
                Some(Some(next))
            }
        }
    });
    let Some(edge) = start else {
        return;
    };
    win.refresh();
    let Some(edge) = edge else {
        return;
    };
    let key = c_window.to_owned();
    let emit = emit.clone();
    win.spawn(cx, async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(EDGE_HOLD_MS))
            .await;
        let _ = cx.update(|window, cx| {
            let fire = with_drag(&key, |s| {
                let held = matches!(
                    s.profiles.edge,
                    EdgeHold::Armed { edge: cur, since }
                        if cur == edge
                            && edge_may_hop(s)
                            && crate::sidebar::motion_clock::since(since)
                                >= Duration::from_millis(EDGE_HOLD_MS)
                );
                if held {
                    s.profiles.edge = EdgeHold::Spent;
                    s.profiles.hop = Some(ProfileHop::Edge);
                }
                held
            });
            if fire {
                emit.send(
                    Msg::command(match edge {
                        Edge::Left => "previousProfile",
                        Edge::Right => "nextProfile",
                    }),
                    window,
                    cx,
                );
                window.refresh();
            }
        });
    })
    .detach();
}

#[derive(Clone)]
pub struct RowTarget {
    pub window: String,
    pub emit: Emit,
    pub tab: TabId,
    pub sidebar: Option<(f32, f32)>,
    pub splits: bool,
}

impl RowTarget {
    pub fn new(c: &Chrome, tab: &Tab) -> Self {
        RowTarget {
            window: c.window.id.as_str().to_owned(),
            emit: c.emit.clone(),
            tab: tab.id.clone(),
            sidebar: c.layout.shown_sidebar().map(|r| (r.x, r.w)),
            splits: tab.pin.is_none() && c.state.split_of(tab.id.as_str()).is_none(),
        }
    }

    pub fn split_row(c: &Chrome, key: &TabId) -> Self {
        RowTarget {
            window: c.window.id.as_str().to_owned(),
            emit: c.emit.clone(),
            tab: key.clone(),
            sidebar: c.layout.shown_sidebar().map(|r| (r.x, r.w)),
            splits: false,
        }
    }

    pub fn moved(&self, event: &DragMoveEvent<TabDrag>, win: &mut Window, cx: &mut App) {
        let pointer = event.event.position;
        note_sidebar(&self.window, self.sidebar);
        point_moved(&self.window, pointer, win, cx);
        aim_edge(&self.window, &self.emit, self.sidebar, pointer, win, cx);
    }
}

pub fn note_sidebar(window: &str, sidebar: Option<(f32, f32)>) {
    let Some((x, w)) = sidebar else {
        return;
    };
    let scale = crate::scale::current();
    with_window(window, |s| s.sidebar_px = Some((x * scale, w * scale)));
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    Before(TabId),
    End,
}

pub fn incoming_before(rows: &[(TabId, f32)], y: f32, row_height: f32) -> Incoming {
    rows.iter()
        .find(|(_, top)| top + row_height / 2.0 > y)
        .map_or(Incoming::End, |(id, _)| Incoming::Before(id.clone()))
}

pub fn incoming(c: &Chrome) -> Option<Incoming> {
    let state = c.host.store().snapshot();
    let (_, y) = crate::sidebar::strip_drag::incoming(&c.window.id, &state.focus_order)?;
    let drops = DropContext::new(c);
    let window = c.window.id.as_str();
    let rows: Vec<(TabId, f32)> = drops
        .order
        .iter()
        .filter(|id| !matches!(drops.pins.get(*id), Some(Some(pin)) if pin.is_tile()))
        .filter_map(|id| {
            crate::sidebar::list_motion::row_top(window, id)
                .map(|top| (id.clone(), crate::scale::points(Pixels::from(top))))
        })
        .collect();
    let spot = incoming_before(&rows, y, sidebar::row_height());
    let index = match &spot {
        Incoming::Before(id) => c.window.tab_ids.iter().position(|t| t == id),
        Incoming::End => None,
    };
    crate::sidebar::strip_drag::set_insert(&c.window.id, index);
    Some(spot)
}

pub fn note_window_bounds(c: &Chrome) -> AnyElement {
    let window = c.window.id.clone();
    let order = c.state.focus_order.clone();
    gpui::canvas(
        move |_, w, _| {
            let b = w.bounds();
            crate::sidebar::strip_drag::note_window_order(order.clone());
            crate::sidebar::strip_drag::note_bounds(
                &window,
                crate::sidebar::strip_drag::ScreenRect {
                    x: crate::scale::points(b.origin.x),
                    y: crate::scale::points(b.origin.y),
                    w: crate::scale::points(b.size.width),
                    h: crate::scale::points(b.size.height),
                },
            );
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
    .into_any_element()
}

pub fn note_cross_move(
    window: &ardia_state::WindowId,
    event: &DragMoveEvent<TabDrag>,
    win: &mut Window,
    cx: &mut App,
) {
    if split_row_id(&event.drag(cx).tab).is_some() {
        return;
    }
    let b = win.bounds();
    let at = (
        crate::scale::points(b.origin.x + event.event.position.x),
        crate::scale::points(b.origin.y + event.event.position.y),
    );
    let tab = event.drag(cx).tab.clone();
    if crate::sidebar::strip_drag::moved(window, &tab, at) {
        cx.refresh_windows();
    }
}

pub fn land_cross(
    window: &ardia_state::WindowId,
    store: &ardia_state::BrowserStore,
    emit: &Emit,
    win: &mut Window,
    cx: &mut App,
) {
    let moving = with_drag(window.as_str(), |s| s.moving.clone());
    let msg = match crate::sidebar::strip_drag::release(window, &store.snapshot().focus_order) {
        Some(crate::sidebar::strip_drag::Release::Across(landing)) => {
            let tabs = carried(&moving, &landing.tab);
            let last = tabs.last().cloned().unwrap_or_else(|| landing.tab.clone());
            let index = landing.index.unwrap_or(usize::MAX);
            let mut actions: Vec<Action> = tabs
                .into_iter()
                .enumerate()
                .map(|(i, tab)| Action::MoveTab {
                    tab,
                    window: landing.window.clone(),
                    index: index.saturating_add(i),
                })
                .collect();
            actions.push(Action::ActivateTab { tab: last });
            Msg::Stores(actions)
        }
        Some(crate::sidebar::strip_drag::Release::Outside { tab, at }) => Msg::TearOff {
            tabs: carried(&moving, &tab),
            at,
        },
        None => return,
    };
    end(window.as_str());
    emit.send(msg, win, cx);
    cx.refresh_windows();
}

fn carried(moving: &[TabId], tab: &TabId) -> Vec<TabId> {
    if moving.len() > 1 && moving.contains(tab) {
        moving.to_vec()
    } else {
        vec![tab.clone()]
    }
}

pub const MAX_DROPPED_TABS: usize = 50;

pub fn dropped_file_urls(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| crate::window::page_overlays::file_url(p))
        .take(MAX_DROPPED_TABS)
        .collect()
}

fn is_web_drop(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.and_then(|r| r.chars().next())
        .is_some_and(|c| c != '/' && !c.is_whitespace())
}

pub fn dropped_item_urls(items: &gpui::ExternalItems) -> Vec<String> {
    let mut urls = dropped_file_urls(items.paths());
    urls.extend(
        items
            .urls()
            .iter()
            .map(|url| url.trim().to_owned())
            .filter(|url| is_web_drop(url)),
    );
    if urls.is_empty() {
        urls.extend(dropped_text_url(items.text()));
    }
    distinct_urls(urls)
}

fn dropped_text_url(text: Option<&str>) -> Option<String> {
    let raw = text?.trim();
    if raw.chars().any(char::is_whitespace) {
        return None;
    }
    ardia_state::omnibox::url::fixup_url(raw).filter(|url| is_web_drop(url))
}

pub fn distinct_urls(urls: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    urls.into_iter()
        .filter(|url| seen.insert(url.clone()))
        .take(MAX_DROPPED_TABS)
        .collect()
}

pub fn items_drop(
    window: &ardia_state::WindowId,
    index: Option<usize>,
    items: &gpui::ExternalItems,
) -> Option<Msg> {
    urls_drop(window, index, dropped_item_urls(items), None, true)
}

pub fn pinned_items_drop(
    window: &ardia_state::WindowId,
    index: Option<usize>,
    items: &gpui::ExternalItems,
    pin: TabPin,
) -> Option<Msg> {
    urls_drop(window, index, dropped_item_urls(items), Some(pin), true)
}

fn urls_drop(
    window: &ardia_state::WindowId,
    index: Option<usize>,
    urls: Vec<String>,
    pin: Option<TabPin>,
    background: bool,
) -> Option<Msg> {
    let urls = distinct_urls(urls);
    if urls.is_empty() {
        return None;
    }
    Some(Msg::Stores(
        urls.into_iter()
            .enumerate()
            .map(|(i, url)| Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some(url),
                    background: background || i > 0,
                    index: index.map(|at| at + i),
                    pin: pin.clone(),
                    ..ardia_state::NewTab::default()
                },
            })
            .collect(),
    ))
}

pub fn sidebar_link_drop(
    c: &Chrome,
) -> impl Fn(&gpui::ExternalItems, &mut Window, &mut App) + use<> {
    let emit = c.emit.clone();
    let window_id = c.window.id.clone();
    let store = c.host.store().clone();
    move |items, window, cx| {
        let index = store
            .snapshot()
            .window(window_id.as_str())
            .map(|w| external_index(window_id.as_str(), &w.tab_ids).unwrap_or(w.tab_ids.len()));
        if let Some(msg) = items_drop(&window_id, index, items) {
            emit.send(msg, window, cx);
        }
        window.refresh();
    }
}

pub fn tile_link_drop(c: &Chrome) -> impl Fn(&gpui::ExternalItems, &mut Window, &mut App) + use<> {
    let emit = c.emit.clone();
    let window_id = c.window.id.clone();
    move |items, window, cx| {
        external_index(window_id.as_str(), &[]);
        if let Some(msg) = pinned_items_drop(&window_id, None, items, TabPin::TILE) {
            emit.send(msg, window, cx);
        }
        window.refresh();
    }
}

pub fn file_drop(
    window: &ardia_state::WindowId,
    index: Option<usize>,
    paths: &gpui::ExternalPaths,
) -> Option<Msg> {
    urls_drop(window, index, dropped_file_urls(paths.paths()), None, false)
}

pub fn carried_tabs(window: &str, tab: &TabId) -> Vec<TabId> {
    with_drag(window, |s| {
        (!s.moving.is_empty() && (split_row_id(tab).is_some() || s.moving.contains(tab)))
            .then(|| s.moving.to_vec())
    })
    .unwrap_or_else(|| vec![tab.clone()])
}

pub fn row_gaps(c: &Chrome, tab: &TabId) -> (bool, bool) {
    if let Some(Incoming::Before(id)) = incoming(c) {
        return (&id == tab, false);
    }
    with_window(c.window.id.as_str(), |s| match s.phase.spot() {
        Some(DropSpot::BeforeRow(t)) if t == tab => (s.phase.live(), false),
        Some(DropSpot::AfterRow(t)) if t == tab => (false, s.phase.live()),
        _ => (false, false),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewLook {
    pub half: SplitHalf,
    pub shown: f32,
    pub to_left: f32,
    pub width: Option<f32>,
    pub moving: bool,
}

pub fn split_half(c: &Chrome, tab: &TabId) -> Option<PreviewLook> {
    let now = crate::sidebar::motion_clock::now();
    with_drag(c.window.id.as_str(), |s| {
        let p = s.aim.preview.as_ref().filter(|p| &p.tab == tab)?;
        let shown = p.shown.value(now);
        let moving = p.shown.moving(now) || p.to_left.moving(now);
        (shown > 0.0 || moving).then(|| PreviewLook {
            half: p.half,
            shown,
            to_left: p.to_left.value(now),
            width: s.aim.frames.iter().find(|f| &f.tab == tab).map(|f| f.width),
            moving,
        })
    })
}

fn full_split(window: &str, key: &TabId) -> bool {
    with_drag(window, |s| {
        s.lanes.splits.get(key).is_some_and(SplitRow::full)
    })
}

pub fn full_split_half(c: &Chrome, key: &TabId) -> Option<SplitHalf> {
    with_drag(c.window.id.as_str(), |s| match &s.aim.spot {
        Some(DropSpot::Split(target, half))
            if target == key && s.lanes.splits.get(key).is_some_and(SplitRow::full) =>
        {
            Some(*half)
        }
        _ => None,
    })
}

pub fn gap_of(height: f32) -> AnyElement {
    div().flex_none().h(Pixels::from(height)).into_any_element()
}

pub fn split_halves(half: SplitHalf, fill: Hsla) -> AnyElement {
    let radius = row_look::chrome_radius();
    div()
        .absolute()
        .inset_0()
        .flex()
        .gap(px(SPLIT_GAP))
        .child(
            div()
                .flex_1()
                .rounded(px(radius))
                .when(half == SplitHalf::Left, |d| d.bg(fill)),
        )
        .child(
            div()
                .flex_1()
                .rounded(px(radius))
                .when(half == SplitHalf::Right, |d| d.bg(fill)),
        )
        .into_any_element()
}

#[derive(Clone)]
pub struct DropContext {
    pub window: String,
    pub emit: Emit,
    pub pins: Rc<HashMap<TabId, Option<TabPin>>>,
    pub groups: Rc<HashMap<TabId, GroupId>>,
    pub tiles: Rc<Vec<TabId>>,
    pub order: Rc<Vec<TabId>>,
    pub profile: ardia_state::ProfileId,
    pub current: bool,
    pub selection: Rc<Vec<TabId>>,
    pub splits: SplitRows,
    pub tab_hold: TabHold,
    pub folded: FoldedHeads,
}

type TablesKey = (usize, usize, usize, usize, String, u64);

pub fn page_of(
    page: Option<&ardia_state::ProfileId>,
    window: &ardia_state::ProfileId,
) -> (ardia_state::ProfileId, bool) {
    match page {
        Some(page) => (page.clone(), page == window),
        None => (window.clone(), true),
    }
}

type DropTables = (
    Rc<HashMap<TabId, Option<TabPin>>>,
    Rc<HashMap<TabId, GroupId>>,
    Rc<Vec<TabId>>,
    Rc<Vec<TabId>>,
    SplitRows,
    FoldedHeads,
);

thread_local! {
    static DROP_TABLES: RefCell<Option<(TablesKey, DropTables)>> = const { RefCell::new(None) };
    static OTHER_PAGE_TABLES: RefCell<Vec<(TablesKey, DropTables)>> = const { RefCell::new(Vec::new()) };
}

const OTHER_PAGES_KEPT: usize = 4;

thread_local! {
    static TABLE_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn drop_table_builds() -> u64 {
    TABLE_BUILDS.with(std::cell::Cell::get)
}

fn other_page_tables(key: &TablesKey, build: impl FnOnce() -> DropTables) -> DropTables {
    if let Some(found) = OTHER_PAGE_TABLES.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(cached, _)| cached == key)
            .map(|(_, tables)| tables.clone())
    }) {
        return found;
    }
    let tables = build();
    OTHER_PAGE_TABLES.with(|cell| {
        let mut cached = cell.borrow_mut();
        cached.retain(|(old, _)| old.4 != key.4 || old.5 != key.5);
        cached.push((key.clone(), tables.clone()));
        let over = cached.len().saturating_sub(OTHER_PAGES_KEPT);
        cached.drain(..over);
    });
    tables
}

impl DropContext {
    pub fn first_row(&self) -> Option<&TabId> {
        self.order
            .iter()
            .find(|id| !matches!(self.pins.get(*id), Some(Some(pin)) if pin.is_tile()))
    }

    pub fn new(c: &Chrome) -> Self {
        let key: TablesKey = (
            Arc::as_ptr(&c.state.tabs) as usize,
            Arc::as_ptr(&c.state.groups) as usize,
            Arc::as_ptr(&c.state.windows) as usize,
            Arc::as_ptr(&c.state.splits) as usize,
            c.window.id.as_str().to_owned(),
            c.sections.generation,
        );
        let (profile, current) = page_of(c.sections.profile.as_ref(), &c.window.profile_id);
        let cached = DROP_TABLES.with(|cell| {
            cell.borrow()
                .as_ref()
                .filter(|(cached, _)| *cached == key)
                .map(|(_, tables)| tables.clone())
        });
        let (pins, groups, tiles, order, splits, folded) = match cached {
            Some(tables) => tables,
            None if !current => other_page_tables(&key, || Self::tables(c)),
            None => {
                let tables = Self::tables(c);
                let previous = DROP_TABLES.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .filter(|(old, _)| old.4 == key.4)
                        .map(|(_, old)| (old.1.clone(), old.3.clone()))
                });
                if let Some((groups_before, before)) = previous {
                    if crate::sidebar::list_motion::order_changed(
                        (before.as_slice(), &*groups_before),
                        (tables.3.as_slice(), &*tables.1),
                    ) {
                        crate::sidebar::list_motion::note_list_change(c.window.id.as_str());
                    }
                    let closed =
                        crate::sidebar::list_motion::closed_rows(&before, &tables.3, |id| {
                            c.state.tab(id.as_str()).is_some()
                        });
                    crate::sidebar::list_motion::note_closes(c.window.id.as_str(), &closed);
                    let jumped = if drag_motion::busy(c.window.id.as_str()) {
                        Vec::new()
                    } else {
                        crate::sidebar::list_motion::jumped_rows(&before, &tables.3)
                    };
                    crate::sidebar::list_motion::note_jumps(c.window.id.as_str(), &jumped);
                    let opened = crate::sidebar::list_motion::opened_rows(&before, &tables.3);
                    crate::sidebar::list_motion::note_opens(c.window.id.as_str(), &opened);
                }
                crate::sidebar::tab_badge_motion::retain_tabs(c.window.id.as_str(), |id| {
                    c.state.tab(id.as_str()).is_some()
                });
                drag_motion::note_order(
                    &key.4,
                    &tables.3,
                    &DropLanes {
                        order: tables.3.clone(),
                        pins: tables.0.clone(),
                        groups: tables.1.clone(),
                        splits: tables.4.clone(),
                        folded: tables.5.clone(),
                    },
                );
                DROP_TABLES.with(|cell| *cell.borrow_mut() = Some((key, tables.clone())));
                tables
            }
        };
        let drops = DropContext {
            window: c.window.id.as_str().to_owned(),
            emit: c.emit.clone(),
            pins,
            groups,
            tiles,
            order,
            profile,
            current,
            selection: Rc::new(c.window.chrome.selection.clone()),
            splits,
            tab_hold: c.state.settings.tab_hold,
            folded,
        };
        if current
            && with_drag(&drops.window, |s| {
                follow_page(
                    s,
                    &drops.profile,
                    drops.lanes(),
                    crate::sidebar::scroll_edge::handle(&format!(
                        "{}:{}",
                        drops.window, drops.profile
                    )),
                )
            })
        {
            crate::primitives::haptics::forget_aim(&format!("sidebar:{}", drops.window));
        }
        drops
    }

    pub fn into_group(&self, carried: Vec<TabId>, group: &ardia_state::GroupId) -> Vec<Msg> {
        if carried
            .first()
            .is_some_and(|lead| !self.pins.contains_key(lead))
        {
            return vec![Msg::Store(Action::DropTabsInProfile {
                tabs: carried,
                profile: self.profile.clone(),
                before: None,
                lane: ardia_state::actions::ProfileLane::List(Some(group.clone())),
            })];
        }
        carried
            .into_iter()
            .map(|tab| Msg::DropTab {
                tab,
                before: None,
                group: Some(group.clone()),
                pin: None,
            })
            .collect()
    }

    fn lanes(&self) -> DropLanes {
        DropLanes {
            order: self.order.clone(),
            pins: self.pins.clone(),
            groups: self.groups.clone(),
            splits: self.splits.clone(),
            folded: self.folded.clone(),
        }
    }

    pub fn moving_with(&self, tab: &TabId) -> Vec<TabId> {
        if let Some(split) = self.splits.get(tab).filter(|_| split_row_id(tab).is_some()) {
            return split.panes.clone();
        }
        if self.selection.len() < 2 || !self.selection.contains(tab) {
            return Vec::new();
        }
        self.order
            .iter()
            .filter(|id| self.selection.contains(id))
            .cloned()
            .collect()
    }

    fn tables(c: &Chrome) -> DropTables {
        TABLE_BUILDS.with(|builds| builds.set(builds.get() + 1));
        Self::tables_for(c.state, c.sections)
    }

    pub(crate) fn tables_for(
        state: &ardia_state::BrowserState,
        sections: &crate::sidebar::model::Sections,
    ) -> DropTables {
        let mut pins = HashMap::new();
        let mut groups = HashMap::new();
        let mut splits = HashMap::new();
        let mut folded = HashMap::new();
        let order = sections.ordered_tabs();
        for id in &order {
            if let Some(tab) = state.tab(id.as_str()) {
                pins.insert(id.clone(), tab.pin.clone());
            }
            if let Some(inner) = ardia_state::groups::innermost_group_of(&state.groups, id.as_str())
            {
                let mut chain = ardia_state::groups::ancestors(&state.groups, inner.as_str());
                chain.reverse();
                chain.push(inner);
                for (at, group) in chain.iter().enumerate() {
                    let key = drag_motion::group_row_key(group);
                    match folded.get_mut(&key) {
                        Some(FoldedHead { last, .. }) => *last = id.clone(),
                        None => {
                            let parent = at.checked_sub(1).map(|p| chain[p].clone());
                            let info = state.groups.get(group);
                            let pinned = info.is_some_and(|g| g.pinned);
                            let collapsed = info.is_some_and(|g| g.collapsed);
                            let pin = (pinned && parent.is_none()).then_some(TabPin::Row);
                            pins.insert(key.clone(), pin);
                            let members: Rc<[TabId]> = match info {
                                Some(g) if !g.tab_ids.is_empty() => Rc::from(g.tab_ids.as_slice()),
                                _ => Rc::from([id.clone()]),
                            };
                            folded.insert(
                                key,
                                FoldedHead {
                                    first: id.clone(),
                                    members,
                                    last: id.clone(),
                                    parent,
                                    collapsed,
                                },
                            );
                        }
                    }
                }
            }
            if let Some(group) = state.group_of(id.as_str()) {
                groups.insert(id.clone(), group.id.clone());
            }
            if let Some(split) = state.split_of(id.as_str()) {
                let panes = ardia_state::tidy::split_row_panes(state, id);
                let stacked = split.orientation == Orientation::Vertical;
                if panes.contains(id) {
                    splits
                        .entry(split_row_key(split.id.as_str()))
                        .or_insert_with(|| SplitRow {
                            panes,
                            size: split.pane_count(),
                            stacked,
                        });
                } else if split.pane_count() >= ardia_state::splits::MAX_SPLIT_PANES {
                    splits.insert(
                        id.clone(),
                        SplitRow {
                            panes: vec![id.clone()],
                            size: split.pane_count(),
                            stacked,
                        },
                    );
                }
            }
        }
        (
            Rc::new(pins),
            Rc::new(groups),
            Rc::new(
                crate::sidebar::folders::tile_cells(&sections.tiles)
                    .iter()
                    .filter_map(|cell| crate::sidebar::pinned_grid::cell_head(cell).cloned())
                    .collect(),
            ),
            Rc::new(order),
            Rc::new(splits),
            Rc::new(folded),
        )
    }

    pub fn dragged_tabs(&self, tab: &TabId, state: &ActiveDrag) -> Vec<TabId> {
        if split_row_id(tab).is_some() || (state.moving.len() > 1 && state.moving.contains(tab)) {
            return state.moving.to_vec();
        }
        vec![tab.clone()]
    }

    pub fn row_spot(&self, spot: DropSpot) -> DropSpot {
        let panes = |key: &TabId| self.splits.get(key).map(|split| &split.panes);
        match spot {
            DropSpot::BeforeRow(key) => match panes(&key).and_then(|p| p.first()) {
                Some(first) => DropSpot::BeforeRow(first.clone()),
                None => DropSpot::BeforeRow(key),
            },
            DropSpot::AfterRow(key) => match panes(&key).and_then(|p| p.last()) {
                Some(last) => DropSpot::AfterRow(last.clone()),
                None => DropSpot::AfterRow(key),
            },
            spot => spot,
        }
    }

    fn gap_spot(&self, spot: DropSpot) -> DropSpot {
        let anchor = |tab: TabId| {
            self.groups
                .get(&tab)
                .and_then(|id| visible_group(id, &self.folded).1)
                .unwrap_or(tab)
        };
        match self.row_spot(spot) {
            DropSpot::BeforeRow(key) => DropSpot::BeforeRow(anchor(key)),
            DropSpot::AfterRow(key) => DropSpot::AfterRow(anchor(key)),
            spot => spot,
        }
    }

    fn split_drop(&self, tab: &TabId, target: &TabId, half: SplitHalf) -> Vec<Msg> {
        let Some(split) = self.splits.get(target) else {
            let side = match half {
                SplitHalf::Left => ardia_state::splits::SplitSide::Left,
                SplitHalf::Right => ardia_state::splits::SplitSide::Right,
            };
            return vec![Msg::Store(Action::DropIntoSplit {
                tab: tab.clone(),
                anchor: target.clone(),
                side,
            })];
        };
        if split.full() {
            return vec![Msg::Store(crate::content::split_view::maxed_out_toast(
                &ardia_state::WindowId::from(self.window.as_str()),
            ))];
        }
        let anchor = match half {
            SplitHalf::Left => split.panes.first(),
            SplitHalf::Right => split.panes.last(),
        };
        let Some(anchor) = anchor.cloned() else {
            return Vec::new();
        };
        let side = match (half, split.stacked) {
            (SplitHalf::Left, false) => ardia_state::splits::SplitSide::Left,
            (SplitHalf::Right, false) => ardia_state::splits::SplitSide::Right,
            (SplitHalf::Left, true) => ardia_state::splits::SplitSide::Top,
            (SplitHalf::Right, true) => ardia_state::splits::SplitSide::Bottom,
        };
        vec![Msg::Store(Action::DropIntoSplit {
            tab: tab.clone(),
            anchor,
            side,
        })]
    }

    pub fn drop(&self, drag: &TabDrag, win: &mut Window, cx: &mut App) {
        if !self.current {
            return;
        }
        let Some(state) = take_drag(&self.window) else {
            return;
        };
        crate::press_telemetry::note_drag_ended(
            self.drop_kind(drag.dragged(), &state),
            state.aim.spot.is_some(),
            state.grip.lift.is_lifted(),
        );
        if !state.grip.lift.is_lifted() {
            win.refresh();
            return;
        }
        let mut messages = self.messages(drag.dragged(), &state);
        if !messages.is_empty()
            && crate::plugins::hooks::dispatch(drop_event(&state), &self.window, cx)
        {
            messages.clear();
        }
        let unchanged = messages
            .iter()
            .all(|msg| matches!(msg, Msg::Store(Action::PushToast { .. })));
        if !unchanged {
            if let Some(under) = pinned_row_drop(&state, &messages) {
                crate::press_telemetry::note_pinned_row_drop(under);
            }
            note_drop_counts(&state, &messages);
            if let Some(pinned) = split_lane_joined(&messages, &self.pins) {
                crate::press_telemetry::note_split_joined_lane(pinned);
            }
        }
        let lanes = state.profiles.at_home().then(|| self.lanes());
        settle_after(&self.window, drag.dragged(), &state, unchanged, lanes);
        for msg in messages {
            self.emit.send(msg, win, cx);
        }
        win.refresh();
    }

    fn drop_kind(
        &self,
        tab: &TabId,
        state: &ActiveDrag,
    ) -> Option<crate::press_telemetry::SidebarDrop> {
        use crate::press_telemetry::SidebarDrop;
        let spot = state.aim.spot.as_ref()?;
        if state.subject.is_group_or_folder() {
            return None;
        }
        let known = self.pins.contains_key(tab) || self.splits.contains_key(tab);
        if matches!(spot, DropSpot::Group(_) | DropSpot::Pane(..)) {
            return None;
        }
        Some(match spot {
            DropSpot::Split(_, SplitHalf::Left) => SidebarDrop::SplitLeft,
            DropSpot::Split(_, SplitHalf::Right) => SidebarDrop::SplitRight,
            _ if !known => SidebarDrop::OtherProfile,
            DropSpot::Tile(_) | DropSpot::Folder(..) => SidebarDrop::Tile,
            DropSpot::BeforeRow(_)
            | DropSpot::AfterRow(_)
            | DropSpot::RowsEnd
            | DropSpot::PinnedEnd
            | DropSpot::Group(_)
            | DropSpot::Pane(..) => SidebarDrop::Gap,
        })
    }

    pub fn messages(&self, tab: &TabId, state: &ActiveDrag) -> Vec<Msg> {
        if let Some(pane) = state.subject.pane() {
            return self.pane_messages(tab, pane, state);
        }
        let mut out = self.placed_messages(tab, state);
        if !matches!(out.as_slice(), [Msg::Store(Action::DropPinnedRows { .. })])
            && let Some(block) = self.split_block(tab, state)
        {
            out.push(Msg::Store(block));
        }
        out
    }

    fn split_block(&self, tab: &TabId, state: &ActiveDrag) -> Option<Action> {
        split_row_id(tab)?;
        let panes = self.dragged_tabs(tab, state);
        let lead = panes.first()?;
        if !self.pins.contains_key(lead) {
            return None;
        }
        let before = match self.gap_spot(state.aim.spot.clone()?) {
            DropSpot::BeforeRow(target) => match self.folded.get(&target) {
                Some(head) => head
                    .above(|t| panes.contains(t))
                    .cloned()
                    .or_else(|| next_outside(&self.order, &head.first, &panes)),
                None if panes.contains(&target) => next_outside(&self.order, &target, &panes),
                None => Some(target),
            },
            DropSpot::AfterRow(target) => {
                let last = self.folded.get(&target).map_or(&target, |head| &head.last);
                next_outside(&self.order, last, &panes)
            }
            DropSpot::RowsEnd | DropSpot::PinnedEnd => None,
            DropSpot::Tile(_)
            | DropSpot::Folder(..)
            | DropSpot::Split(..)
            | DropSpot::Group(_)
            | DropSpot::Pane(..) => return None,
        };
        Some(Action::MoveTabs {
            tabs: panes,
            window: ardia_state::WindowId::from(self.window.as_str()),
            before,
        })
    }

    fn pane_messages(&self, tab: &TabId, pane: &PaneDrag, state: &ActiveDrag) -> Vec<Msg> {
        match state.aim.spot.as_ref() {
            None => Vec::new(),
            Some(DropSpot::Pane(_, index)) => pane_swaps(&pane.panes, &pane.order_at(*index)),
            Some(DropSpot::Split(target, half)) => self.split_drop(tab, target, *half),
            Some(
                DropSpot::BeforeRow(_)
                | DropSpot::AfterRow(_)
                | DropSpot::RowsEnd
                | DropSpot::PinnedEnd
                | DropSpot::Tile(_)
                | DropSpot::Folder(..)
                | DropSpot::Group(_),
            ) => {
                let placed = self.placed_messages(tab, state);
                if placed.is_empty() {
                    return placed;
                }
                let mut out = vec![Msg::Store(Action::RemoveFromSplit { tab: tab.clone() })];
                out.extend(placed);
                out
            }
        }
    }

    fn hold_group_messages(&self, tab: &TabId, target: &TabId, state: &ActiveDrag) -> Vec<Msg> {
        let mut out = self.placed_at(
            tab,
            state,
            self.row_spot(DropSpot::AfterRow(target.clone())),
        );
        let split = self
            .splits
            .get(target)
            .filter(|_| split_row_id(target).is_some());
        if out.is_empty() {
            return out;
        }
        let mut tabs = split.map_or_else(|| vec![target.clone()], |s| s.panes.clone());
        for moving in self.dragged_tabs(tab, state) {
            if !tabs.contains(&moving) {
                tabs.push(moving);
            }
        }
        out.push(Msg::Store(Action::CreateGroup {
            tabs,
            name: String::new(),
        }));
        out
    }

    fn placed_messages(&self, tab: &TabId, state: &ActiveDrag) -> Vec<Msg> {
        let Some(spot) = state.aim.spot.clone() else {
            return Vec::new();
        };
        if let DropSpot::Group(target) = &spot {
            return self.hold_group_messages(tab, target, state);
        }
        self.placed_at(tab, state, self.gap_spot(spot))
    }

    fn placed_at(&self, tab: &TabId, state: &ActiveDrag, spot: DropSpot) -> Vec<Msg> {
        if let DragSubject::Group {
            id: group, members, ..
        } = &state.subject
        {
            if state.profiles.home != self.profile {
                let place = group_drop_place(
                    &self.order,
                    &self.pins,
                    &self.groups,
                    &self.folded,
                    group,
                    &spot,
                    members,
                );
                return cross_profile_group_drop(
                    group.clone(),
                    &state.profiles.home,
                    &self.profile,
                    place,
                );
            }
            return self.group_messages(group.clone(), &spot, members);
        }
        let folder = state.subject.folder().map(|(_, members)| members.to_vec());
        if let Some(members) = &folder
            && members
                .first()
                .is_none_or(|lead| self.pins.contains_key(lead))
        {
            return folder_drop_messages(
                &self.tiles,
                &self.order,
                &self.pins,
                &self.groups,
                &self.folded,
                &self.window,
                &spot,
                members,
            );
        }
        let moving: Vec<TabId> = match (folder, &spot) {
            (Some(_), DropSpot::Split(..) | DropSpot::Folder(..)) => return Vec::new(),
            (Some(members), _) => members,
            (None, DropSpot::Split(..)) => vec![tab.clone()],
            (None, _) => self.dragged_tabs(tab, state),
        };
        let Some(lead) = moving.first().cloned() else {
            return Vec::new();
        };
        let after_target = |target: &TabId| next_outside(&self.order, target, &moving);
        let before_target = |target: &TabId| {
            if moving.contains(target) {
                after_target(target)
            } else {
                Some(target.clone())
            }
        };
        if matches!(spot, DropSpot::Group(_) | DropSpot::Pane(..)) {
            return Vec::new();
        }
        let beside_fold = match &spot {
            DropSpot::BeforeRow(key) | DropSpot::AfterRow(key) => {
                self.folded.get(key).map(|head| {
                    let before = if matches!(spot, DropSpot::AfterRow(_)) {
                        after_target(&head.last)
                    } else {
                        head.above(|t| moving.contains(t))
                            .cloned()
                            .or_else(|| after_target(&head.first))
                    };
                    let pin = self.pins.get(key).cloned().flatten();
                    (before, head.parent.clone(), pin)
                })
            }
            _ => None,
        };
        if !self.pins.contains_key(&lead) && !matches!(spot, DropSpot::Split(..)) {
            if let Some((before, group, pin)) = beside_fold {
                let lane = match pin {
                    Some(TabPin::Row) => ardia_state::actions::ProfileLane::Row,
                    _ => ardia_state::actions::ProfileLane::List(group),
                };
                return vec![Msg::Store(Action::DropTabsInProfile {
                    tabs: moving,
                    profile: self.profile.clone(),
                    before,
                    lane,
                })];
            }
            let before = match &spot {
                DropSpot::BeforeRow(target) => before_target(target),
                DropSpot::AfterRow(target) => after_target(target),
                DropSpot::Tile(index) | DropSpot::Folder(_, index) => {
                    let dragged = state.subject.folder().map(|(folder, _)| folder);
                    self.tiles
                        .iter()
                        .filter(|t| {
                            dragged.is_none()
                                || self
                                    .pins
                                    .get(*t)
                                    .and_then(Option::as_ref)
                                    .and_then(TabPin::folder)
                                    .map(|f| f.id.as_str())
                                    != dragged
                        })
                        .nth(*index)
                        .cloned()
                }
                DropSpot::RowsEnd
                | DropSpot::PinnedEnd
                | DropSpot::Split(..)
                | DropSpot::Group(_)
                | DropSpot::Pane(..) => None,
            };
            let lane = match &spot {
                DropSpot::Tile(_) | DropSpot::Folder(..) => ardia_state::actions::ProfileLane::Tile,
                DropSpot::PinnedEnd => ardia_state::actions::ProfileLane::Row,
                DropSpot::BeforeRow(target) | DropSpot::AfterRow(target)
                    if matches!(self.pins.get(target), Some(Some(TabPin::Row))) =>
                {
                    ardia_state::actions::ProfileLane::Row
                }
                DropSpot::BeforeRow(target) | DropSpot::AfterRow(target) => {
                    ardia_state::actions::ProfileLane::List(self.groups.get(target).cloned())
                }
                DropSpot::RowsEnd
                | DropSpot::Split(..)
                | DropSpot::Group(_)
                | DropSpot::Pane(..) => ardia_state::actions::ProfileLane::List(None),
            };
            return vec![Msg::Store(Action::DropTabsInProfile {
                tabs: moving,
                profile: self.profile.clone(),
                before,
                lane,
            })];
        }
        if self.profile.is_incognito() && pins_on_drop(&spot, &self.pins) {
            return Vec::new();
        }
        let after = matches!(spot, DropSpot::AfterRow(_));
        match spot {
            DropSpot::Tile(_) | DropSpot::Folder(..) if split_row_id(tab).is_some() => Vec::new(),
            DropSpot::Folder(head, _) => vec![Msg::Store(Action::AddToTileFolder {
                tabs: moving,
                onto: head,
                before: None,
            })],
            DropSpot::Tile(index) => {
                let cells: Vec<&TabId> =
                    self.tiles.iter().filter(|t| !moving.contains(t)).collect();
                let before = cells.get(index).map(|t| (*t).clone());
                moving
                    .iter()
                    .map(|tab| Msg::DropTab {
                        tab: tab.clone(),
                        before: before.clone(),
                        group: None,
                        pin: Some(true),
                    })
                    .collect()
            }
            DropSpot::Split(target, half) => self.split_drop(tab, &target, half),
            DropSpot::RowsEnd => moving
                .iter()
                .map(|tab| Msg::DropTab {
                    tab: tab.clone(),
                    before: None,
                    group: None,
                    pin: Some(false),
                })
                .collect(),
            DropSpot::PinnedEnd => pinned_row_messages(&moving, None),
            DropSpot::Group(_) | DropSpot::Pane(..) => Vec::new(),
            DropSpot::BeforeRow(target) | DropSpot::AfterRow(target) => {
                let (before, group, target_pin) = match beside_fold {
                    Some(beside) => beside,
                    None => (
                        if after {
                            after_target(&target)
                        } else {
                            before_target(&target)
                        },
                        self.groups.get(&target).cloned(),
                        self.pins.get(&target).cloned().flatten(),
                    ),
                };
                if group.is_none() && matches!(target_pin, Some(TabPin::Row)) {
                    return pinned_row_messages(&moving, before);
                }
                let leaves_groups = group.is_none()
                    && before
                        .as_ref()
                        .is_some_and(|b| in_a_group(&self.groups, &self.folded, b));
                let placed_before = before.clone();
                let before = if leaves_groups { None } else { before };
                let mut out = Vec::new();
                for tab in &moving {
                    let moving_pin = self.pins.get(tab).cloned().flatten();
                    let pin = match target_pin {
                        Some(TabPin::Row) => {
                            if moving_pin != Some(TabPin::Row) {
                                out.push(Msg::Store(Action::PinTabs {
                                    tabs: vec![tab.clone()],
                                    pin: Some(TabPin::Row),
                                }));
                            }
                            None
                        }
                        _ => Some(false),
                    };
                    out.push(Msg::DropTab {
                        tab: tab.clone(),
                        before: before.clone(),
                        group: group.clone(),
                        pin,
                    });
                }
                if leaves_groups {
                    out.push(Msg::Store(Action::MoveTabs {
                        tabs: moving.clone(),
                        window: ardia_state::WindowId::from(self.window.as_str()),
                        before: placed_before,
                    }));
                }
                out
            }
        }
    }
}

impl DropContext {
    pub fn group_messages(
        &self,
        group: ardia_state::GroupId,
        spot: &DropSpot,
        members: &HashSet<TabId>,
    ) -> Vec<Msg> {
        group_drop_messages(
            &self.order,
            &self.pins,
            &self.groups,
            &self.folded,
            group,
            spot,
            members,
        )
    }
}

fn pins_on_drop(spot: &DropSpot, pins: &HashMap<TabId, Option<TabPin>>) -> bool {
    match spot {
        DropSpot::Tile(_) | DropSpot::Folder(..) => true,
        DropSpot::BeforeRow(target) | DropSpot::AfterRow(target) => {
            matches!(pins.get(target), Some(Some(TabPin::Row)))
        }
        DropSpot::PinnedEnd => true,
        DropSpot::Group(target) => matches!(pins.get(target), Some(Some(TabPin::Row))),
        DropSpot::RowsEnd | DropSpot::Split(..) | DropSpot::Pane(..) => false,
    }
}

pub fn pane_swaps(from: &[TabId], to: &[TabId]) -> Vec<Msg> {
    let mut now = from.to_vec();
    let mut out = Vec::new();
    for (at, wanted) in to.iter().enumerate() {
        let Some(found) = now.iter().position(|t| t == wanted) else {
            continue;
        };
        if found == at || at >= now.len() {
            continue;
        }
        out.push(Msg::Store(Action::SwapPanes {
            a: now[at].clone(),
            b: wanted.clone(),
        }));
        now.swap(at, found);
    }
    out
}

pub fn split_lane_joined(messages: &[Msg], pins: &HashMap<TabId, Option<TabPin>>) -> Option<bool> {
    #[derive(PartialEq)]
    enum Lane {
        Row,
        List,
        Tile,
    }
    let lane = |tab: &TabId| match pins.get(tab).and_then(Option::as_ref) {
        Some(pin) if pin.is_row() => Lane::Row,
        Some(_) => Lane::Tile,
        None => Lane::List,
    };
    messages.iter().find_map(|msg| match msg {
        Msg::Store(Action::DropIntoSplit { tab, anchor, .. }) => {
            let joined = lane(anchor);
            (joined != Lane::Tile && lane(tab) != joined).then_some(joined == Lane::Row)
        }
        _ => None,
    })
}

fn pinned_row_drop(state: &ActiveDrag, messages: &[Msg]) -> Option<bool> {
    let other_profile = messages
        .iter()
        .any(|m| matches!(m, Msg::Store(Action::DropTabsInProfile { .. })));
    (!other_profile
        && !state.subject.is_group_or_folder()
        && pins_a_row(&state.aim.frames, state.aim.spot.as_ref()))
    .then(|| up_under_a_pinned_group(state))
}

pub(crate) fn up_under_a_pinned_group(state: &ActiveDrag) -> bool {
    let from_tab_list = state.kind == DragKind::Row
        && state.subject.pane().is_none()
        && state.profiles.at_home()
        && state
            .aim
            .source
            .as_ref()
            .is_some_and(|f| !f.pinned_section && !f.lane.pinned);
    from_tab_list
        && state.aim.spot == Some(DropSpot::PinnedEnd)
        && state
            .aim
            .frames
            .iter()
            .rfind(|f| f.pinned_section)
            .is_some_and(|f| f.lane.group.is_some() || folded_group_id(&f.tab).is_some())
}

fn note_drop_counts(state: &ActiveDrag, messages: &[Msg]) {
    let field = match (&state.aim.spot, state.subject.pane().is_some()) {
        (Some(DropSpot::Pane(..)), true) => Some("split_pane_reorders"),
        (Some(_), true) => Some("split_panes_dragged_out"),
        _ => None,
    };
    if let Some(field) = field {
        ardia_telemetry::counts::count(field);
    }
    let made = |made: fn(&Msg) -> bool| messages.iter().any(made);
    match &state.aim.spot {
        Some(DropSpot::Group(_)) => ardia_telemetry::counts::count("tab_hold_groups_made"),
        Some(spot @ (DropSpot::BeforeRow(key) | DropSpot::AfterRow(key)))
            if !messages.is_empty() =>
        {
            let plain_tab = !state.subject.is_group_or_folder();
            match state.lanes.folded.get(key).map(|head| head.collapsed) {
                Some(true) => ardia_telemetry::counts::count("tab_drops_beside_folded_group"),
                Some(false) if plain_tab && matches!(spot, DropSpot::BeforeRow(_)) => {
                    ardia_telemetry::counts::count("tab_drops_before_open_group")
                }
                Some(false) if plain_tab && matches!(spot, DropSpot::AfterRow(_)) => {
                    ardia_telemetry::counts::count("tab_drops_after_open_group")
                }
                _ => {}
            }
        }
        Some(DropSpot::Split(..))
            if made(|m| matches!(m, Msg::Store(Action::DropIntoSplit { .. }))) =>
        {
            ardia_telemetry::counts::count("tab_hold_splits_made")
        }
        _ => {}
    }
}

fn pinned_row_messages(moving: &[TabId], before: Option<TabId>) -> Vec<Msg> {
    vec![Msg::Store(Action::DropPinnedRows {
        tabs: moving.to_vec(),
        before,
    })]
}

#[allow(clippy::too_many_arguments)]
pub fn folder_drop_messages(
    tiles: &[TabId],
    order: &[TabId],
    pins: &HashMap<TabId, Option<TabPin>>,
    groups: &HashMap<TabId, GroupId>,
    folded: &HashMap<TabId, FoldedHead>,
    window: &str,
    spot: &DropSpot,
    members: &[TabId],
) -> Vec<Msg> {
    let outside = |id: &&TabId| !members.contains(*id);
    let onto_row = matches!(
        spot,
        DropSpot::BeforeRow(target) | DropSpot::AfterRow(target)
            if matches!(pins.get(target), Some(Some(TabPin::Row)))
    );
    let folded_target = matches!(
        spot,
        DropSpot::BeforeRow(target) | DropSpot::AfterRow(target) if folded.contains_key(target)
    );
    let (before, group, pin) = match spot {
        DropSpot::Tile(index) => (
            tiles.iter().filter(outside).nth(*index).cloned(),
            None,
            Some(true),
        ),
        DropSpot::BeforeRow(target) => match folded.get(target) {
            Some(head) => (
                Some(
                    head.above(|t| members.contains(t))
                        .unwrap_or(&head.first)
                        .clone(),
                ),
                head.parent.clone(),
                Some(false),
            ),
            None => (
                Some(target.clone()),
                groups.get(target).cloned(),
                Some(false),
            ),
        },
        DropSpot::AfterRow(target) => {
            let (last, group) = match folded.get(target) {
                Some(head) => (&head.last, head.parent.clone()),
                None => (target, groups.get(target).cloned()),
            };
            (
                order
                    .iter()
                    .skip_while(|id| *id != last)
                    .skip(1)
                    .find(outside)
                    .cloned(),
                group,
                Some(false),
            )
        }
        DropSpot::RowsEnd => (None, None, Some(false)),
        DropSpot::PinnedEnd => return pinned_row_messages(members, None),
        DropSpot::Folder(..) | DropSpot::Split(..) | DropSpot::Group(_) | DropSpot::Pane(..) => {
            return Vec::new();
        }
    };
    let leaves_groups = pin != Some(true)
        && group.is_none()
        && before
            .as_ref()
            .is_some_and(|b| in_a_group(groups, folded, b));
    if onto_row && (folded_target || leaves_groups) {
        return pinned_row_messages(members, before);
    }
    let placed_before = before.clone();
    let before = if leaves_groups { None } else { before };
    let mut out = Vec::new();
    if onto_row {
        out.push(Msg::Store(Action::PinTabs {
            tabs: members.to_vec(),
            pin: Some(TabPin::Row),
        }));
    }
    out.extend(members.iter().map(|tab| Msg::DropTab {
        tab: tab.clone(),
        before: before.clone(),
        group: group.clone(),
        pin: if onto_row { None } else { pin },
    }));
    if leaves_groups {
        out.push(Msg::Store(Action::MoveTabs {
            tabs: members.to_vec(),
            window: ardia_state::WindowId::from(window),
            before: placed_before,
        }));
    }
    out
}

pub fn cross_profile_group_drop(
    group: GroupId,
    home: &ardia_state::ProfileId,
    target: &ardia_state::ProfileId,
    place: Option<ardia_state::actions::GroupPlace>,
) -> Vec<Msg> {
    let Some(place) = place else {
        return Vec::new();
    };
    if home == target || home.is_incognito() || target.is_incognito() {
        return Vec::new();
    }
    vec![Msg::Store(Action::MoveGroupToProfile {
        group,
        profile: target.clone(),
        background: false,
        place: Some(place),
    })]
}

pub fn group_drop_messages(
    order: &[TabId],
    pins: &HashMap<TabId, Option<TabPin>>,
    groups: &HashMap<TabId, GroupId>,
    folded: &HashMap<TabId, FoldedHead>,
    group: ardia_state::GroupId,
    spot: &DropSpot,
    members: &HashSet<TabId>,
) -> Vec<Msg> {
    group_drop_place(order, pins, groups, folded, &group, spot, members)
        .map(|place| {
            Msg::Store(Action::MoveGroup {
                group,
                before: place.before,
                pinned: place.pinned,
                parent: place.parent,
            })
        })
        .into_iter()
        .collect()
}

pub fn group_drop_place(
    order: &[TabId],
    pins: &HashMap<TabId, Option<TabPin>>,
    groups: &HashMap<TabId, GroupId>,
    folded: &HashMap<TabId, FoldedHead>,
    group: &GroupId,
    spot: &DropSpot,
    members: &HashSet<TabId>,
) -> Option<ardia_state::actions::GroupPlace> {
    let after = |target: &TabId| {
        order
            .iter()
            .skip_while(|id| *id != target)
            .skip(1)
            .find(|id| !members.contains(*id))
            .cloned()
    };
    let (before, anchor, parent) = match spot {
        DropSpot::BeforeRow(target) => match folded.get(target) {
            Some(head) => (
                head.above(|t| members.contains(t))
                    .cloned()
                    .or_else(|| after(&head.first)),
                Some(target.clone()),
                head.parent.clone(),
            ),
            None => (
                if members.contains(target) {
                    after(target)
                } else {
                    Some(target.clone())
                },
                Some(target.clone()),
                groups.get(target).cloned(),
            ),
        },
        DropSpot::AfterRow(target) => match folded.get(target) {
            Some(head) => (after(&head.last), Some(target.clone()), head.parent.clone()),
            None => (
                after(target),
                Some(target.clone()),
                groups.get(target).cloned(),
            ),
        },
        DropSpot::RowsEnd | DropSpot::PinnedEnd => (None, None, None),
        DropSpot::Tile(_)
        | DropSpot::Folder(..)
        | DropSpot::Split(..)
        | DropSpot::Group(_)
        | DropSpot::Pane(..) => return None,
    };
    let pinned = *spot == DropSpot::PinnedEnd
        || anchor
            .as_ref()
            .is_some_and(|t| matches!(pins.get(t), Some(Some(TabPin::Row))));
    let parent = parent.filter(|g| g != group);
    Some(ardia_state::actions::GroupPlace {
        before,
        pinned,
        parent,
    })
}

pub fn settle_after(
    window: &str,
    tab: &TabId,
    state: &ActiveDrag,
    cancel: bool,
    lanes: Option<DropLanes>,
) {
    if !state.grip.lift.is_lifted() {
        return;
    }
    let m = Metrics::now();
    let now = crate::sidebar::motion_clock::now();
    let mut room = state.aim.room.clone();
    let rows = !cancel
        && matches!(
            state.aim.spot,
            Some(
                DropSpot::BeforeRow(_)
                    | DropSpot::AfterRow(_)
                    | DropSpot::RowsEnd
                    | DropSpot::PinnedEnd
            )
        );
    let to = if rows {
        drag_motion::slot_of(
            &state.aim.frames,
            state.aim.source.as_ref(),
            state.aim.gap.as_ref(),
            m,
        )
        .or_else(|| pinned_tail_slot(state))
    } else if cancel {
        let targets = if state.aim.source.is_some() && state.kind == DragKind::Row {
            vec![(RoomKey::Source, m.pitch)]
        } else if state.kind == DragKind::Group {
            vec![(RoomKey::Source, state.subject.group_height())]
        } else {
            Vec::new()
        };
        room.aim(&targets, now);
        state.aim.source.as_ref().map(|f| point(f.left, f.top))
    } else {
        None
    };
    let shift = state.scrolled();
    let to = to.map(|at| point(at.x, at.y + shift));
    let landing = match (state.grip.pointer, state.grip.ghost.as_ref()) {
        (Some(pointer), Some(ghost))
            if state.kind != DragKind::Tile
                && (state.kind == DragKind::Row || rows)
                && (to.is_some() || (rows && lanes.is_some())) =>
        {
            let from = {
                let (dx, dy) = ghost.landing_shift();
                let scale = crate::scale::current();
                point(
                    f32::from(pointer.x - state.grip.grab.x) + dx * scale,
                    f32::from(pointer.y - state.grip.grab.y) + dy * scale,
                )
            };
            Some(drag_motion::Landing {
                ghost: ghost.clone(),
                from,
                to: to.unwrap_or(from),
                since: now,
                row: rows.then(|| {
                    state
                        .subject
                        .group_id()
                        .map(drag_motion::group_row_key)
                        .or_else(|| state.aim.source.as_ref().map(|f| f.tab.clone()))
                        .unwrap_or_else(|| tab.clone())
                }),
                dropped_pass: crate::sidebar::list_motion::pass(window),
                followed: false,
                guessed: to.is_none(),
                placed: false,
            })
        }
        _ => None,
    };
    drag_motion::settle(
        window,
        drag_motion::Settle {
            source: tab.clone(),
            room,
            order: state.lanes.order.clone(),
            lanes: lanes.map(Rc::new),
            since: now,
            released_pass: None,
            released: state.kind == DragKind::Tile,
            until_landed: cancel || landing.is_some(),
            landing,
            group: state.subject.group_id().cloned(),
        },
    );
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropLanes {
    pub order: Rc<Vec<TabId>>,
    pub pins: Rc<HashMap<TabId, Option<TabPin>>>,
    pub groups: Rc<HashMap<TabId, GroupId>>,
    pub splits: SplitRows,
    pub folded: FoldedHeads,
}

fn pinned_tail_slot(state: &ActiveDrag) -> Option<Point<f32>> {
    if state.aim.gap != Some(DropSpot::PinnedEnd) {
        return None;
    }
    let left = state.aim.frames.first().or(state.aim.source.as_ref())?.left;
    Some(point(left, state.pinned_tail?))
}

pub fn pinned_tail(c: &Chrome) -> AnyElement {
    let window = c.window.id.as_str();
    let height = drag_motion::pinned_end_room(window).unwrap_or(0.0);
    div()
        .relative()
        .flex_none()
        .w_full()
        .h(Pixels::from(height))
        .child(crate::sidebar::list_motion::section_edge_probe(
            window,
            c.window.profile_id.as_str(),
            crate::sidebar::list_motion::SectionEdge::PinnedTail,
        ))
        .into_any_element()
}

pub fn next_after(order: &[TabId], target: &TabId, moving: &TabId) -> Option<TabId> {
    next_outside(order, target, std::slice::from_ref(moving))
}

pub fn next_outside(order: &[TabId], target: &TabId, moving: &[TabId]) -> Option<TabId> {
    let at = order.iter().position(|t| t == target)?;
    order[at + 1..]
        .iter()
        .find(|t| !moving.contains(t))
        .cloned()
}

pub fn tile_slot(
    grid: Bounds<Pixels>,
    total: usize,
    fit: GridFit,
    pointer: Point<Pixels>,
) -> usize {
    let gap = px(fit.gap);
    let height = px(fit.height);
    let width = fit.width;
    let columns = fit.columns.max(1);
    let rows = total.div_ceil(columns).max(1);
    let y = pointer.y - grid.origin.y + gap / 2.0;
    let x = pointer.x - grid.origin.x + gap / 2.0;
    let row = ((y / (height + gap)).floor().max(0.0) as usize).min(rows - 1);
    let column = ((x / (px(width) + gap)).floor().max(0.0) as usize).min(columns - 1);
    (row * columns + column).min(total.saturating_sub(1))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridPaint {
    pub bounds: Bounds<Pixels>,
    pub scroll: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridPlace {
    Fixed,
    Scrolling,
}

impl GridPlace {
    pub fn floor(self) -> f32 {
        match self {
            GridPlace::Fixed => crate::sidebar::TILES_TO_LIST,
            GridPlace::Scrolling => 0.0,
        }
    }

    pub fn scrolls(self) -> bool {
        self == GridPlace::Scrolling
    }
}

fn after_autoscroll(window: &str, win: &mut Window, cx: &mut App) {
    retarget(window, win, cx);
    reaim_grid(window, win, cx);
}

fn reaim_grid(window: &str, win: &mut Window, cx: &mut App) {
    let aim = with_drag(window, |s| {
        let TileGeometry::Grid { target, .. } = &s.aim.tiles else {
            return None;
        };
        Some((target.clone(), s.grip.pointer?, s.tab.clone()))
    });
    if let Some((grid, pointer, dragged)) = aim {
        grid.aim_slot(pointer, dragged, win, cx);
    }
}

fn same_bounds(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let near = |x: Pixels, y: Pixels| (f32::from(x) - f32::from(y)).abs() < 0.5;
    near(a.origin.x, b.origin.x)
        && near(a.origin.y, b.origin.y)
        && near(a.size.width, b.size.width)
        && near(a.size.height, b.size.height)
}

#[derive(Clone)]
pub struct GridTarget {
    pub window: String,
    pub emit: Emit,
    pub sidebar: Option<(f32, f32)>,
    pub cells: usize,
    pub home: Option<usize>,
    pub inner: f32,
    pub balanced: bool,
    pub scale: DeviceScale,
    pub heads: Rc<Vec<(TabId, bool)>>,
    pub folders: bool,
    pub can_folder: Rc<HashSet<TabId>>,
    pub current: bool,
    pub place: GridPlace,
}

fn index_head(heads: &[(TabId, bool)], gap: Option<usize>, slot: usize) -> Option<TabId> {
    let gap = gap.filter(|g| *g != slot)?;
    let index = if slot < gap { slot } else { slot - 1 };
    heads.get(index).map(|(h, _)| h.clone())
}

impl std::fmt::Debug for GridTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GridTarget")
            .field("window", &self.window)
            .field("cells", &self.cells)
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

impl GridTarget {
    pub fn moved(&self, event: &DragMoveEvent<TabDrag>, win: &mut Window, cx: &mut App) {
        if !self.current {
            return;
        }
        let pointer = event.event.position;
        note_sidebar(&self.window, self.sidebar);
        self.moved_at(event.bounds, pointer, event.drag(cx).tab.clone(), win, cx);
        aim_edge(&self.window, &self.emit, self.sidebar, pointer, win, cx);
    }

    fn moved_at(
        &self,
        hitbox: Bounds<Pixels>,
        pointer: Point<Pixels>,
        dragged: TabId,
        win: &mut Window,
        cx: &mut App,
    ) {
        let Some(paint) = with_drag(&self.window, |s| Some(s.hitbox_paint(hitbox))) else {
            return;
        };
        self.aim(paint, pointer, dragged, win, cx);
    }

    fn aim_after_paint(&self, paint: GridPaint, serial: u64, win: &mut Window, cx: &mut App) {
        let live = with_drag(&self.window, |s| {
            (s.serial == serial && matches!(s.grip.lift, LiftPhase::Lifted))
                .then(|| s.grip.pointer.map(|pointer| (pointer, s.tab.clone())))
                .flatten()
        });
        if let Some((pointer, dragged)) = live {
            self.aim(paint, pointer, dragged, win, cx);
        }
    }

    pub fn aim_resting(self) -> AnyElement {
        gpui::canvas(
            move |bounds, window, _| {
                if !self.current {
                    return;
                }
                let resting = with_drag(&self.window, |s| {
                    if !matches!(s.grip.lift, LiftPhase::Lifted) {
                        return None;
                    }
                    let paint = s.note_grid_paint(bounds);
                    let stale = match s.tiles_now() {
                        None => true,
                        Some(known) => !s.aim.tiles.pin_slot() && !same_bounds(known, bounds),
                    };
                    stale.then_some((paint, s.serial))
                });
                if let Some((paint, serial)) = resting {
                    window.on_next_frame(move |window, cx| {
                        self.aim_after_paint(paint, serial, window, cx)
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    fn aim(
        &self,
        paint: GridPaint,
        pointer: Point<Pixels>,
        dragged: TabId,
        win: &mut Window,
        cx: &mut App,
    ) {
        let total = self.cells + 1;
        let fit = fitted_grid(total, self.inner, self.balanced, self.scale);
        let width = fit.width;
        let growth = if self.cells == 0 || self.home.is_some() {
            0.0
        } else {
            let resting = fitted_grid(self.cells, self.inner, self.balanced, self.scale);
            f32::from(px(fit.span(total) - resting.span(self.cells))).max(0.0)
        };
        let (reshaped, still) = with_drag(&self.window, |s| {
            let before = s.tiles_now();
            s.place_grid(paint, self, growth);
            s.tile_target = Some(width);
            let reshaped = !before
                .zip(s.tiles_now())
                .is_some_and(|(was, now)| same_bounds(was, now));
            (reshaped, s.grip.pointer == Some(pointer))
        });
        point_moved(&self.window, pointer, win, cx);
        if reshaped && still && retarget(&self.window, win, cx) {
            win.refresh();
        }
        self.aim_slot(pointer, dragged, win, cx);
    }

    fn aim_slot(&self, pointer: Point<Pixels>, dragged: TabId, win: &mut Window, cx: &mut App) {
        let total = self.cells + 1;
        let fit = fitted_grid(total, self.inner, self.balanced, self.scale);
        let Some((bounds, was_over, over)) = with_drag(&self.window, |s| {
            let aimable = s.grip.lift.is_lifted() && s.kind != DragKind::Group && !drags_split(s);
            s.tiles_now().filter(|_| aimable).map(|bounds| {
                (
                    bounds,
                    s.aim.over_tiles,
                    s.aim.into.is_none() && s.over_grid(pointer, s.aim.over_tiles),
                )
            })
        }) else {
            return;
        };
        if !over {
            if was_over {
                with_drag(&self.window, |s| {
                    s.aim.over_tiles = false;
                    s.aim.folder = FolderHold::Idle;
                    if matches!(s.aim.spot, Some(DropSpot::Tile(_) | DropSpot::Folder(..))) {
                        s.aim.spot = None;
                    }
                });
                win.refresh();
            }
            return;
        }
        let slot = tile_slot(bounds, total, fit, pointer);
        let folders = self.folders && self.can_folder.contains(&dragged);
        let (gap, held) = with_drag(&self.window, |s| {
            let gap = match (&s.aim.spot, s.aim.over_tiles) {
                (Some(DropSpot::Tile(g) | DropSpot::Folder(_, g)), true) => *g,
                _ => resting_tile_gap(self.home, self.cells, s.aim.spot.is_some()),
            };
            let held = match &s.aim.folder {
                FolderHold::Ready(head) => Some(head.clone()),
                _ => None,
            };
            (gap, held)
        });
        let (index, part) = tile_part(
            bounds,
            slot,
            Some(gap),
            fit,
            pointer,
            folders,
            index_head(&self.heads, Some(gap), slot).is_some_and(|h| held.as_ref() == Some(&h)),
        );
        let spot = match (part, index) {
            (TilePart::Centre, Some(index)) => {
                let Some((head, is_folder)) = self.heads.get(index).cloned() else {
                    return;
                };
                let (started, ready) = with_drag(&self.window, |s| {
                    let started = s.aim.folder.aim(&head, is_folder);
                    (started, matches!(s.aim.folder, FolderHold::Ready(_)))
                });
                if let Some(since) = started {
                    arm_folder_later(&self.window, head.clone(), since, win, cx);
                }
                if ready {
                    DropSpot::Folder(head, gap)
                } else {
                    DropSpot::Tile(gap)
                }
            }
            _ => {
                with_drag(&self.window, |s| s.aim.folder = FolderHold::Idle);
                DropSpot::Tile(match (part, index) {
                    (TilePart::Before, Some(index)) => index,
                    (TilePart::After, Some(index)) => index + 1,
                    _ => gap,
                })
            }
        };
        set_spot(&self.window, Some(spot), true, win);
    }
}

pub fn resting_tile_gap(home: Option<usize>, cells: usize, aimed: bool) -> usize {
    home.filter(|_| !aimed).unwrap_or(cells).min(cells)
}

pub fn tile_gap_index(c: &Chrome) -> Option<usize> {
    with_drag(c.window.id.as_str(), |s| match s.aim.spot {
        Some(DropSpot::Tile(index) | DropSpot::Folder(_, index)) if s.aim.over_tiles => Some(index),
        _ => None,
    })
}

pub fn folder_target(c: &Chrome) -> Option<TabId> {
    with_drag(c.window.id.as_str(), |s| match &s.aim.spot {
        Some(DropSpot::Folder(head, _)) if s.aim.over_tiles => Some(head.clone()),
        _ => None,
    })
}

pub fn arm_folder(s: &mut ActiveDrag, head: &TabId, since: Instant) -> bool {
    let gap = match s.aim.spot {
        Some(DropSpot::Tile(g)) => g,
        _ => return false,
    };
    if !s.aim.over_tiles
        || !matches!(&s.aim.folder, FolderHold::Waiting {head: held, since: at} if held == head && *at == since)
    {
        return false;
    }
    s.aim.folder = FolderHold::Ready(head.clone());
    s.aim.spot = Some(DropSpot::Folder(head.clone(), gap));
    true
}

fn arm_folder_later(window: &str, head: TabId, since: Instant, win: &mut Window, cx: &mut App) {
    let key = window.to_owned();
    win.spawn(cx, async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(FOLDER_HOLD_MS))
            .await;
        let _ = cx.update(|window, _| {
            let armed = with_drag(&key, |s| arm_folder(s, &head, since));
            if armed {
                window.refresh();
            }
        });
    })
    .detach();
}

fn tone_step(surface: RgbaColor, accent: RgbaColor, lightness: f64) -> RgbaColor {
    const ACCENT_SHARE: f64 = 0.32;
    const ACCENT_MIN_CHROMA: f64 = 0.02;
    const CHROMA_MAX: f64 = 0.07;
    const CHROMA_PER_LIGHTNESS: f64 = 0.3;
    let rgb = |c: RgbaColor| [f64::from(c.r), f64::from(c.g), f64::from(c.b)];
    let [l, a, b] = oklab(rgb(surface));
    let [_, pa, pb] = oklab(rgb(accent));
    let accent_chroma = pa.hypot(pb);
    let target = (l + lightness).clamp(0.0, 1.0);
    let own = a.hypot(b);
    let tinted = accent_chroma >= ACCENT_MIN_CHROMA;
    let wanted = if tinted {
        CHROMA_MAX
            .min(target * CHROMA_PER_LIGHTNESS)
            .min(own.max(accent_chroma * ACCENT_SHARE))
    } else {
        own
    };
    let (ua, ub) = if tinted {
        (pa / accent_chroma, pb / accent_chroma)
    } else if own > 1e-6 {
        (a / own, b / own)
    } else {
        (0.0, 0.0)
    };
    let at = |chroma: f64| from_oklab([target, ua * chroma, ub * chroma]);
    let in_gamut = |v: [f64; 3]| v.iter().all(|c| *c >= -1e-4 && *c <= 1.0 + 1e-4);
    let mut chroma = wanted;
    if !in_gamut(at(wanted)) {
        let (mut inside, mut outside) = (0.0, wanted);
        for _ in 0..16 {
            let mid = (inside + outside) / 2.0;
            if in_gamut(at(mid)) {
                inside = mid;
            } else {
                outside = mid;
            }
        }
        chroma = inside;
    }
    let [r, g, b] = at(chroma);
    RgbaColor {
        r: r.clamp(0.0, 1.0) as f32,
        g: g.clamp(0.0, 1.0) as f32,
        b: b.clamp(0.0, 1.0) as f32,
        a: 1.0,
    }
}

fn sidebar_surface(c: &Chrome) -> (RgbaColor, RgbaColor) {
    let theme = &c.look.theme;
    let [top, bottom] = theme.window_tint;
    let sidebar_color = if theme.custom.is_some() {
        top
    } else {
        RgbaColor {
            r: (top.r + bottom.r) / 2.0,
            g: (top.g + bottom.g) / 2.0,
            b: (top.b + bottom.b) / 2.0,
            a: 1.0,
        }
    };
    let accent = if theme.custom.is_some() {
        sidebar_color
    } else {
        theme.backdrop.tint.color
    };
    (sidebar_color.opaque(), accent)
}

fn sidebar_tones(c: &Chrome) -> (RgbaColor, RgbaColor) {
    let (sidebar_color, accent) = sidebar_surface(c);
    (c.look.theme.roles.tab_selected.over(sidebar_color), accent)
}

pub const MIN_PANE_TEXT_CONTRAST: f32 = 4.5;
const MIN_SHOWN_PANE_DISTANCE: f32 = 0.04;
const PANE_REACH: [f64; 5] = [1.0, 1.5, 2.0, 3.0, 4.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneSteps {
    pub rest: f64,
    pub hover: f64,
    pub pressed: f64,
    pub selected: f64,
}

pub const DARK_PANE_STEPS: PaneSteps = PaneSteps {
    rest: 0.06,
    hover: 0.09,
    pressed: 0.12,
    selected: 0.14,
};

pub const LIGHT_PANE_STEPS: PaneSteps = PaneSteps {
    rest: -0.04,
    hover: -0.06,
    pressed: -0.08,
    selected: 0.05,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneColors {
    pub rest: RgbaColor,
    pub hover: RgbaColor,
    pub pressed: RgbaColor,
    pub selected: RgbaColor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneTones {
    pub rest: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,
}

fn text_contrast(ink: RgbaColor, fill: RgbaColor) -> f32 {
    ink.over(fill).contrast_ratio(fill)
}

fn shown_pane(
    surface: RgbaColor,
    accent: RgbaColor,
    step: f64,
    ink: RgbaColor,
    rest: RgbaColor,
) -> RgbaColor {
    let candidates = [step, -step, -2.2 * step].map(|s| tone_step(surface, accent, s));
    candidates
        .iter()
        .copied()
        .find(|fill| {
            text_contrast(ink, *fill) >= MIN_PANE_TEXT_CONTRAST
                && fill.distance(rest) >= MIN_SHOWN_PANE_DISTANCE
        })
        .unwrap_or_else(|| {
            candidates
                .iter()
                .copied()
                .fold(candidates[0], |best, fill| {
                    if text_contrast(ink, fill) > text_contrast(ink, best) {
                        fill
                    } else {
                        best
                    }
                })
        })
}

pub fn pane_colors(
    surface: RgbaColor,
    accent: RgbaColor,
    dark: bool,
    ink: RgbaColor,
    selected_ink: RgbaColor,
) -> PaneColors {
    let steps = if dark {
        DARK_PANE_STEPS
    } else {
        LIGHT_PANE_STEPS
    };
    let readable = |step: f64| text_contrast(ink, tone_step(surface, accent, step));
    let sign = if readable(steps.rest) >= MIN_PANE_TEXT_CONTRAST
        || readable(steps.rest) >= readable(-steps.rest)
    {
        1.0
    } else {
        -1.0
    };
    let reach = PANE_REACH
        .iter()
        .copied()
        .find(|k| readable(sign * k * steps.rest) >= MIN_PANE_TEXT_CONTRAST)
        .unwrap_or(4.0);
    let at = |step: f64| tone_step(surface, accent, sign * (step + (reach - 1.0) * steps.rest));
    let rest = at(steps.rest);
    PaneColors {
        rest,
        hover: at(steps.hover),
        pressed: at(steps.pressed),
        selected: shown_pane(surface, accent, steps.selected, selected_ink, rest),
    }
}

pub fn pane_steps(
    surface: RgbaColor,
    accent: RgbaColor,
    dark: bool,
    ink: RgbaColor,
) -> (RgbaColor, RgbaColor) {
    let colors = pane_colors(surface, accent, dark, ink, ink);
    (colors.rest, colors.hover)
}

pub fn active_pane_tones(c: &Chrome) -> (Hsla, Hsla) {
    let (selected, accent) = sidebar_tones(c);
    let (rest, hover) = pane_steps(selected, accent, c.p.dark, c.look.theme.roles.text_tab);
    (hsla(rest), hsla(hover))
}

pub fn split_pane_tones(c: &Chrome, row_active: bool) -> PaneTones {
    let (sidebar_color, accent) = sidebar_surface(c);
    let roles = &c.look.theme.roles;
    let surface = if row_active {
        roles.tab_selected.over(sidebar_color)
    } else {
        roles.tab_hover.over(sidebar_color)
    };
    let colors = pane_colors(
        surface,
        accent,
        c.p.dark,
        roles.text_tab,
        c.look.theme.row_selected_text,
    );
    PaneTones {
        rest: hsla(colors.rest),
        hover: hsla(colors.hover),
        pressed: hsla(colors.pressed),
        selected: hsla(colors.selected),
    }
}

pub fn ghost_fill(c: &Chrome) -> Hsla {
    let theme = &c.look.theme;
    let [top, bottom] = theme.window_tint;
    let sidebar_color = if theme.custom.is_some() {
        top
    } else {
        RgbaColor {
            r: (top.r + bottom.r) / 2.0,
            g: (top.g + bottom.g) / 2.0,
            b: (top.b + bottom.b) / 2.0,
            a: 1.0,
        }
    };
    let selected = theme.roles.tab_selected.over(sidebar_color.opaque());
    let accent = if theme.custom.is_some() {
        sidebar_color
    } else {
        theme.backdrop.tint.color
    };
    let ink = theme.row_selected_text;
    let light_ink = ink.contrast_ratio(RgbaColor::BLACK) > ink.contrast_ratio(RgbaColor::WHITE);
    let step = if light_ink {
        -GHOST_STEP_DEEPER
    } else {
        GHOST_STEP_LIGHTER
    };
    hsla(tone_step(selected, accent, step))
}

#[derive(Clone)]
pub enum GhostArt {
    Folder {
        id: gpui::SharedString,
        side: f32,
        palette: crate::sidebar::group_list::FolderPalette,
    },
    Mosaic(Vec<Vec<Favicon>>),
    Panes(crate::sidebar::split_rules::GhostPanes),
}

fn ghost_icon(ghost: &Ghost, tile: bool) -> AnyElement {
    match &ghost.art {
        Some(GhostArt::Folder { id, side, palette }) => {
            crate::sidebar::group_list::folder_art(id.clone(), false, *side, *palette)
                .into_any_element()
        }
        Some(GhostArt::Mosaic(rows)) if tile => {
            let cell = crate::sidebar::folders::MOSAIC_CELL;
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_around()
                .children(rows.iter().map(|row| {
                    div()
                        .flex()
                        .items_center()
                        .justify_around()
                        .children(row.iter().map(|favicon| {
                            div()
                                .flex_none()
                                .size(px(cell))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(render_favicon(favicon, cell, &ghost.p))
                        }))
                }))
                .into_any_element()
        }
        _ => render_favicon(&ghost.favicon, 16., &ghost.p),
    }
}

#[derive(Clone)]
pub struct Ghost {
    pub window: String,
    pub title: gpui::SharedString,
    pub favicon: Favicon,
    pub p: Palette,
    pub tokens: SidebarTokens,
    pub fill: Hsla,
    pub ink: Hsla,
    pub row_width: f32,
    pub tile_width: f32,
    pub kind: DragKind,
    pub title_size: f32,
    pub card: crate::content::drag_card::DragCard,
    pub art: Option<GhostArt>,
    pub count: usize,
    pub chip: Option<(f32, f32)>,
    pub lead: (f32, f32),
    pub container: Option<row_look::ContainerMark>,
}

pub struct GhostView {
    pub ghost: Ghost,
    look: Option<GhostLook>,
    card: crate::content::drag_card::CardMotion,
}

impl std::fmt::Debug for Ghost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ghost").field("title", &self.title).finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LookTarget {
    w: f32,
    h: f32,
    corner: f32,
    shift_x: f32,
    shift_y: f32,
    tile: f32,
    pane: f32,
}

#[derive(Clone, Copy, Debug)]
struct GhostLook {
    target: LookTarget,
    w: drag_motion::Slide,
    h: drag_motion::Slide,
    corner: drag_motion::Slide,
    shift_x: drag_motion::Slide,
    shift_y: drag_motion::Slide,
    tile: drag_motion::Slide,
    pane: drag_motion::Slide,
}

impl GhostLook {
    fn new(t: LookTarget) -> Self {
        let at = |v: f32| drag_motion::Slide::resting(v, drag_motion::MORPH_OMEGA);
        GhostLook {
            target: t,
            w: at(t.w),
            h: at(t.h),
            corner: at(t.corner),
            shift_x: at(t.shift_x),
            shift_y: at(t.shift_y),
            tile: at(t.tile),
            pane: at(t.pane),
        }
    }

    fn aim(&mut self, t: LookTarget, now: Instant) {
        if self.target == t {
            return;
        }
        self.target = t;
        self.w.aim(t.w, now);
        self.h.aim(t.h, now);
        self.corner.aim(t.corner, now);
        self.shift_x.aim(t.shift_x, now);
        self.shift_y.aim(t.shift_y, now);
        self.tile.aim(t.tile, now);
        self.pane.aim(t.pane, now);
    }

    fn settle_tile(&mut self) {
        self.tile = drag_motion::Slide::resting(self.target.tile, drag_motion::MORPH_OMEGA);
    }

    fn moving(&self, now: Instant) -> bool {
        [
            self.w,
            self.h,
            self.corner,
            self.shift_x,
            self.shift_y,
            self.tile,
            self.pane,
        ]
        .iter()
        .any(|s| s.moving(now))
    }
}

impl Drop for GhostView {
    fn drop(&mut self) {
        let Some(state) = take_drag(&self.ghost.window) else {
            return;
        };
        let sidebar_px = with_window(&self.ghost.window, |s| s.sidebar_px);
        let inside = match (state.grip.pointer, sidebar_px) {
            (Some(pointer), Some((left, width))) => {
                let x = f32::from(pointer.x);
                x >= left && x <= left + width
            }
            _ => false,
        };
        if inside {
            settle_after(&self.ghost.window, &state.tab, &state, true, None);
        }
    }
}

impl Ghost {
    pub fn landing_shift(&self) -> (f32, f32) {
        match self.chip {
            Some((_, offset)) => (-offset, -drag_motion::PANE_INSET),
            None => self.lead,
        }
    }

    pub fn view(self) -> GhostView {
        GhostView {
            ghost: self,
            look: None,
            card: crate::content::drag_card::CardMotion::default(),
        }
    }
}

impl Ghost {
    pub fn new(c: &Chrome, tab: &Tab, kind: DragKind, row_width: f32, tile_width: f32) -> Self {
        Ghost {
            window: c.window.id.as_str().to_owned(),
            title: crate::window::chrome::tab_title(tab),
            favicon: c.tile_favicon(tab),
            p: *c.p,
            tokens: row_look::tokens_of(c),
            fill: ghost_fill(c),
            ink: c.p.text_selected,
            row_width,
            tile_width,
            kind,
            title_size: row_look::title_size(c),
            card: crate::content::drag_card::DragCard::new(c, &tab.id),
            art: None,
            count: 1,
            chip: None,
            lead: (0.0, 0.0),
            container: row_look::container_mark(c.state, tab),
        }
    }
}

pub fn ghost_face(
    ghost: &Ghost,
    w: f32,
    h: f32,
    radius: f32,
    tile: bool,
    lifted: f32,
) -> gpui::Div {
    let (dark_alpha, light_alpha, blur, y) = DRAG_GHOST_SHADOW;
    let alpha = if ghost.p.dark {
        dark_alpha
    } else {
        light_alpha
    };
    let panes = match &ghost.art {
        Some(GhostArt::Panes(panes)) if !tile => Some(panes.clone()),
        _ => None,
    };
    let labelled = !tile && panes.is_none();
    div()
        .debug_selector(move || {
            if tile {
                "drag-ghost-tile-face".into()
            } else {
                "drag-ghost-row-face".into()
            }
        })
        .w(px(w))
        .h(px(h))
        .rounded(px(radius))
        .shadow(vec![shadow(Hsla::black().opacity(alpha * lifted), y, blur)])
        .child(
            div()
                .size_full()
                .rounded(px(radius))
                .when(tile, |d| d.continuous_corners())
                .opacity(GHOST_OPACITY)
                .bg(ghost.fill)
                .border(px(DRAG_GHOST_BORDER))
                .border_color(ghost.tokens.drag_border)
                .flex()
                .items_center()
                .overflow_hidden()
                .when(tile, |d| d.justify_center())
                .when(labelled, |d| {
                    d.pl(px(sidebar::ROW_CONTENT_LEFT))
                        .pr(px(sidebar::ROW_TRAILING))
                        .gap(px(row_look::SPACE_M))
                })
                .when_some(panes, |d, panes| {
                    d.child(crate::sidebar::split_rules::ghost_pane_chips(
                        &panes, ghost.ink, &ghost.p,
                    ))
                })
                .when_some(ghost.container.filter(|_| labelled), |d, mark| {
                    d.child(row_look::container_wash_inside_border(
                        mark,
                        radius,
                        DRAG_GHOST_BORDER,
                    ))
                })
                .when(tile || labelled, |d| d.child(ghost_icon(ghost, tile)))
                .when(labelled, |d| {
                    d.child(
                        fade_label(ghost.title.clone(), ghost.ink, ghost.title_size)
                            .weight(if ghost.kind == DragKind::Group {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .line_height(18.),
                    )
                }),
        )
        .when(ghost.count > 1 && ghost.art.is_none(), |d| {
            d.relative().child(ghost_count(ghost))
        })
}

fn ghost_count(ghost: &Ghost) -> AnyElement {
    let (top, right) = GHOST_BADGE_OFFSET;
    div()
        .absolute()
        .top(px(top))
        .right(px(right))
        .debug_selector(|| "drag-ghost-count".into())
        .child(
            crate::primitives::controls::badge(ghost.count.to_string(), &ghost.p)
                .tone(crate::primitives::controls::BadgeTone::Accent),
        )
        .into_any_element()
}

pub fn ghost_tile_face(
    over_tiles: bool,
    into: bool,
    tile_kind: bool,
    spot: Option<&DropSpot>,
) -> bool {
    let row_spot = matches!(
        spot,
        Some(
            DropSpot::BeforeRow(_)
                | DropSpot::AfterRow(_)
                | DropSpot::RowsEnd
                | DropSpot::PinnedEnd
        )
    );
    !into && (over_tiles || tile_kind && !row_spot)
}

fn retarget_after_relift(key: &str, win: &mut Window, cx: &mut App) {
    let start = with_drag(key, |s| {
        if let LiftPhase::ReliftPending { queued } = &mut s.grip.lift
            && !*queued
        {
            *queued = true;
            true
        } else {
            false
        }
    });
    if !start {
        return;
    }
    let key = key.to_owned();
    win.spawn(cx, async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let more = cx
                .update(|window, cx| {
                    if retarget(&key, window, cx) {
                        window.refresh();
                    }
                    with_drag(&key, |s| s.grip.lift.needs_relift())
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }
        with_drag(&key, |s| {
            if let LiftPhase::ReliftPending { queued } = &mut s.grip.lift {
                *queued = false;
            }
        });
    })
    .detach();
}

impl Render for GhostView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = crate::sidebar::motion_clock::now();
        let ghost = &self.ghost;
        let m = Metrics::now();
        retarget_after_relift(&ghost.window, window, cx);
        let state = with_window(&ghost.window, |window| {
            let DragState::Active(s) = &window.phase else {
                return Default::default();
            };
            (
                s.grip.lift.is_lifted(),
                s.aim.over_tiles,
                s.aim.spot.clone(),
                s.grip.pointer,
                s.grip.grab,
                s.aim.frames.clone(),
                s.aim.source.clone(),
                s.aim.gap.clone(),
                s.scrolled(),
                s.page_hover,
                s.tile_target,
                (
                    window.sidebar_px,
                    s.profiles.dot.is_some(),
                    s.aim.into.is_some(),
                ),
            )
        });
        let (
            lifted,
            over_tiles,
            spot,
            pointer,
            grab,
            frames,
            source,
            gap,
            scrolled,
            page_hover,
            tile_target,
            (sidebar_px, over_profiles, into),
        ) = state;
        let tile_kind = ghost.kind == DragKind::Tile;
        let tile_face = ghost_tile_face(over_tiles, into, tile_kind, spot.as_ref());
        let pane = match (&spot, pointer) {
            (Some(DropSpot::Split(target, half)), Some(pointer)) => frames
                .iter()
                .find(|f| &f.tab == target && !full_split(&ghost.window, target))
                .map(|f| {
                    let top = drag_motion::shown_top(f, &frames, source.as_ref(), gap.as_ref(), m);
                    let slot = drag_motion::pane_slot(f, top + scrolled, *half, m);
                    (slot, pointer - grab)
                }),
            _ => None,
        };
        let scale = crate::scale::current();
        let points = |v: Pixels| f32::from(v) / scale;
        let anchored_at = |w: f32, h: f32| {
            let lead = if tile_kind {
                w * TILE_GHOST_POINTER
            } else {
                w / 2.0
            };
            (points(grab.x) - lead, points(grab.y) - h / 2.0)
        };
        let in_capsule = !lifted || matches!(spot, Some(DropSpot::Pane(..)));
        let chip = ghost.chip.filter(|_| !tile_face);
        let chip_shift = match chip {
            Some(_) if in_capsule => (0.0, 0.0),
            Some(_) | None => ghost.landing_shift(),
        };
        let base = if tile_kind {
            (
                ghost.tile_width,
                sidebar::pinned_tile_height(),
                sidebar::PINNED_TILE_RADIUS,
            )
        } else if let Some((width, _)) = chip.filter(|_| in_capsule) {
            (
                width,
                sidebar::row_height() - drag_motion::PANE_INSET * 2.0,
                (row_look::chrome_radius() - drag_motion::PANE_INSET).max(0.0),
            )
        } else {
            (
                ghost.row_width,
                sidebar::row_height(),
                row_look::chrome_radius(),
            )
        };
        let target = if let Some((slot, origin)) = pane {
            LookTarget {
                w: points(slot.size.width),
                h: points(slot.size.height),
                corner: (row_look::chrome_radius() - drag_motion::PANE_INSET).max(0.0),
                shift_x: points(slot.origin.x - origin.x),
                shift_y: points(slot.origin.y - origin.y),
                tile: 0.0,
                pane: 1.0,
            }
        } else if matches!(spot, Some(DropSpot::Group(_))) {
            let side = sidebar::row_height() - drag_motion::PANE_INSET * 2.0;
            let (shift_x, shift_y) = anchored_at(side, side);
            LookTarget {
                w: side,
                h: side,
                corner: (row_look::chrome_radius() - drag_motion::PANE_INSET).max(0.0),
                shift_x,
                shift_y,
                tile: 1.0,
                pane: 0.0,
            }
        } else if tile_face != tile_kind {
            let (w, h, corner) = if tile_face {
                (
                    tile_target.unwrap_or(ghost.tile_width),
                    sidebar::pinned_tile_height(),
                    sidebar::PINNED_TILE_RADIUS,
                )
            } else {
                (
                    ghost.row_width,
                    sidebar::row_height(),
                    row_look::chrome_radius(),
                )
            };
            let (shift_x, shift_y) = anchored_at(w, h);
            LookTarget {
                w,
                h,
                corner,
                shift_x,
                shift_y,
                tile: if tile_face { 1.0 } else { 0.0 },
                pane: 0.0,
            }
        } else {
            LookTarget {
                w: base.0,
                h: base.1,
                corner: base.2,
                shift_x: chip_shift.0,
                shift_y: chip_shift.1,
                tile: if tile_kind { 1.0 } else { 0.0 },
                pane: 0.0,
            }
        };
        let look = self.look.get_or_insert_with(|| GhostLook::new(target));
        look.aim(target, now);
        if into {
            look.settle_tile();
        }
        let moving = look.moving(now);
        let tile_shown = look.tile.value(now) > 0.5;
        let pane_shown = look.pane.value(now);
        let hidden = !lifted;
        self.card.aim(matches!(page_hover, PageHover::Over), now);
        if moving || self.card.moving(now) {
            window.request_animation_frame();
        }
        if page_hover.is_over() {
            let shown = self.card.progress(now).filter(|_| !page_hover.is_target());
            return div().children(shown.map(|progress| {
                let pill = crate::content::drag_card::CardFrame {
                    x: 0.0,
                    y: 0.0,
                    w: look.w.value(now),
                    h: look.h.value(now),
                };
                let frame = crate::content::drag_card::card_frame(
                    pill,
                    [points(grab.x), points(grab.y)],
                    progress,
                );
                if progress <= 0.0 {
                    div()
                        .absolute()
                        .left(px(frame.x))
                        .top(px(frame.y))
                        .child(ghost_face(
                            ghost,
                            frame.w,
                            frame.h,
                            look.corner.value(now),
                            tile_shown,
                            1.0,
                        ))
                } else {
                    crate::content::drag_card::drag_card(&ghost.card, frame)
                }
            }));
        }
        let face = div()
            .absolute()
            .top(px(GHOST_CLIP_ROOM + look.shift_y.value(now)))
            .opacity(
                (1.0 - pane_shown)
                    * if over_profiles {
                        crate::sidebar::drag_profiles::GHOST_OVER_PROFILES
                    } else {
                        1.0
                    },
            )
            .child(ghost_face(
                ghost,
                look.w.value(now),
                look.h.value(now),
                look.corner.value(now),
                tile_shown,
                1.0 - pane_shown,
            ));
        let origin_x = pointer.map(|p| points(p.x - grab.x));
        let clip = match (origin_x, sidebar_px, pane) {
            (Some(origin_x), Some((left, width)), None) => {
                Some((left / scale - origin_x, width / scale))
            }
            _ => None,
        };
        let (clip_left, clip_width) = clip.unwrap_or((
            look.shift_x.value(now).min(0.0) - GHOST_CLIP_ROOM,
            look.w.value(now) + look.shift_x.value(now).abs() + 2.0 * GHOST_CLIP_ROOM,
        ));
        div()
            .when(hidden, |d| d.invisible())
            .relative()
            .left(px(clip_left))
            .top(px(-GHOST_CLIP_ROOM))
            .w(px(clip_width.max(0.0)))
            .h(px(look.h.value(now)
                + look.shift_y.value(now).abs()
                + 2.0 * GHOST_CLIP_ROOM))
            .overflow_hidden()
            .child(face.left(px(look.shift_x.value(now) - clip_left)))
    }
}

pub const EDGE_GLOW_FILL: [(f32, f32); 4] = [(0.0, 0.0), (0.2, 1.0), (0.8, 1.0), (1.0, 0.0)];
pub const EDGE_GLOW_FADE: [(f32, f32); 5] = [
    (0.0, 1.0),
    (0.15, 0.75),
    (0.35, 0.42),
    (0.6, 0.15),
    (1.0, 0.0),
];

pub fn edge_fade(edge: Edge) -> Vec<(f32, f32)> {
    match edge {
        Edge::Left => EDGE_GLOW_FADE.to_vec(),
        Edge::Right => EDGE_GLOW_FADE
            .iter()
            .rev()
            .map(|(at, alpha)| (1.0 - at, *alpha))
            .collect(),
    }
}

pub fn edge_glow(c: &Chrome) -> Option<AnyElement> {
    let edge = with_drag(c.window.id.as_str(), |s| s.profiles.edge.edge())?;
    let rect = c.layout.shown_sidebar()?;
    let color = row_look::tokens_of(c).edge_glow;
    let fade = edge_fade(edge);
    let x = match edge {
        Edge::Left => rect.x,
        Edge::Right => rect.x + rect.w - EDGE_GLOW_WIDTH,
    };
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(point(px(x), px(rect.y)))
                .child(
                    div()
                        .w(px(EDGE_GLOW_WIDTH))
                        .h(px(rect.h))
                        .relative()
                        .child(
                            crate::primitives::gradient_fill::gradient_fill(color, &EDGE_GLOW_FILL)
                                .fade(&fade),
                        )
                        .with_animation(
                            "edge-glow",
                            gpui::Animation::new(Duration::from_millis(180)),
                            |d, t| d.opacity(t),
                        ),
                ),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

pub fn pin_slot_zone(c: &Chrome) -> AnyElement {
    let tokens = row_look::tokens_of(c);
    let lit = with_drag(c.window.id.as_str(), |s| s.aim.over_tiles);
    div()
        .w_full()
        .h(px(sidebar::pinned_tile_height()))
        .rounded(px(sidebar::PINNED_TILE_RADIUS))
        .border(px(1.5))
        .border_dashed()
        .border_color(tokens.drop_mark)
        .bg(hsla(c.look.theme.roles.drop_zone_fill))
        .opacity(if lit { 1.0 } else { 0.0 })
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::Pin, 13., tokens.drop_mark))
        .into_any_element()
}

pub fn pin_field_zone(c: &Chrome) -> Option<AnyElement> {
    if !c.sections.tiles.is_empty() {
        return None;
    }
    let window = c.window.id.as_str().to_owned();
    let (shown, lit) = with_drag(&window, |s| {
        (
            s.grip.lift.is_lifted(),
            s.aim.over_tiles && s.aim.tiles.pin_slot(),
        )
    });
    if !shown {
        return None;
    }
    let tokens = row_look::tokens_of(c);
    let emit = c.emit.clone();
    let sidebar = c.layout.shown_sidebar().map(|r| (r.x, r.w));
    let drops = DropContext::new(c);
    Some(
        div()
            .id("pin-field-zone")
            .debug_selector(|| "pin-field-zone".into())
            .absolute()
            .inset_0()
            .rounded(px(row_look::chrome_radius()))
            .border(px(if lit { 1.5 } else { 1.0 }))
            .border_dashed()
            .border_color(if lit {
                tokens.drop_mark
            } else {
                tokens.drag_border
            })
            .bg(tokens.drag_silhouette)
            .flex()
            .items_center()
            .justify_center()
            .child(icon(
                Icon::Pin,
                13.,
                if lit {
                    tokens.drop_mark
                } else {
                    c.p.text_secondary
                },
            ))
            .on_drag_move::<TabDrag>(move |event, win, cx| {
                pin_zone_moved(
                    &window,
                    &emit,
                    sidebar,
                    event.bounds,
                    event.event.position,
                    win,
                    cx,
                )
            })
            .on_drop(move |drag: &TabDrag, win, cx| drops.drop(drag, win, cx))
            .into_any_element(),
    )
}

fn pin_zone_moved(
    window: &str,
    emit: &Emit,
    sidebar: Option<(f32, f32)>,
    zone: Bounds<Pixels>,
    pointer: Point<Pixels>,
    win: &mut Window,
    cx: &mut App,
) {
    note_sidebar(window, sidebar);
    let width = f32::from(zone.size.width) / crate::scale::current();
    let placed = with_drag(window, |s| {
        let placed = !matches!(s.aim.tiles, TileGeometry::PinSlot(bounds) if bounds == zone);
        s.aim.tiles = TileGeometry::PinSlot(zone);
        s.tile_target = Some(width);
        placed
    });
    point_moved(window, pointer, win, cx);
    aim_edge(window, emit, sidebar, pointer, win, cx);
    if placed && retarget(window, win, cx) {
        win.refresh();
    }
}

pub fn pin_slot_pitch() -> f32 {
    sidebar::pinned_tile_height() + sidebar::PINNED_TILE_GAP
}

fn pin_slot_shown(c: &Chrome) -> bool {
    !c.layout.sidebar_field
        && crate::sidebar::pinned_shown()
        && c.sections.tiles.is_empty()
        && with_drag(c.window.id.as_str(), |s| s.grip.lift.is_lifted())
}

fn pin_gap_now(window: &str, now: Instant) -> (f32, bool) {
    with_drag(window, |s| {
        s.pin_gap
            .map_or((0.0, false), |g| (g.value(now), g.moving(now)))
    })
}

pub fn pin_slot_gap(c: &Chrome) -> Option<AnyElement> {
    if c.layout.sidebar_field || !crate::sidebar::pinned_shown() || !c.sections.tiles.is_empty() {
        return None;
    }
    let (height, moving) = pin_gap_now(c.window.id.as_str(), crate::sidebar::motion_clock::now());
    (height > 0.0 || moving).then(|| {
        div()
            .flex_none()
            .h(px(height))
            .when(moving, |d| d.child(crate::sidebar::tab_row::frame_pump()))
            .into_any_element()
    })
}

pub fn pin_slot_overlay(c: &Chrome) -> Option<AnyElement> {
    if !pin_slot_shown(c) {
        return None;
    }
    let window = c.window.id.as_str().to_owned();
    let (gap, _) = pin_gap_now(&window, crate::sidebar::motion_clock::now());
    let lit = with_drag(&window, |s| s.aim.over_tiles && s.aim.tiles.pin_slot());
    let first_row_top = c.layout.first_row_top;
    let region_height = if lit {
        first_row_top + sidebar::pinned_tile_height()
    } else {
        first_row_top - sidebar::row_gap()
    };
    let tokens = row_look::tokens_of(c);
    let emit = c.emit.clone();
    let sidebar_rect = c.layout.shown_sidebar().map(|r| (r.x, r.w));
    let drops = DropContext::new(c);
    Some(
        div()
            .absolute()
            .top_0()
            .left(px(sidebar::INSET))
            .right(px(sidebar::INSET))
            .child(
                div()
                    .id("pin-slot-region")
                    .debug_selector(|| "pin-slot-region".into())
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(region_height.max(0.0)))
                    .on_drag_move::<TabDrag>(move |event, win, cx| {
                        pin_zone_moved(
                            &window,
                            &emit,
                            sidebar_rect,
                            event.bounds,
                            event.event.position,
                            win,
                            cx,
                        )
                    })
                    .on_drop(move |drag: &TabDrag, win, cx| drops.drop(drag, win, cx)),
            )
            .child(
                div()
                    .debug_selector(|| "pin-slot-zone".into())
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(first_row_top))
                    .h(px(sidebar::pinned_tile_height()))
                    .opacity((gap / pin_slot_pitch()).clamp(0.0, 1.0))
                    .rounded(px(sidebar::PINNED_TILE_RADIUS))
                    .border(px(1.5))
                    .border_dashed()
                    .border_color(tokens.drop_mark)
                    .bg(hsla(c.look.theme.roles.drop_zone_fill))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::Pin, 13., tokens.drop_mark)),
            )
            .into_any_element(),
    )
}

pub fn row_ghost_width(c: &Chrome) -> f32 {
    (c.layout.sidebar_width - 2.0 * sidebar::INSET).max(0.0)
}

pub fn order(c: &Chrome) -> Rc<Vec<TabId>> {
    DropContext::new(c).order
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use gpui::size;

    fn id(s: &str) -> TabId {
        TabId::from(s)
    }

    fn ids(xs: &[&str]) -> Vec<TabId> {
        xs.iter().copied().map(id).collect()
    }

    fn pt(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn pin_map(xs: &[(&str, Option<TabPin>)]) -> HashMap<TabId, Option<TabPin>> {
        xs.iter().map(|(k, v)| (id(k), v.clone())).collect()
    }

    fn group_map(xs: &[(&str, &str)]) -> HashMap<TabId, GroupId> {
        xs.iter().map(|(k, g)| (id(k), GroupId::new(*g))).collect()
    }

    fn folded_head(members: &[&str], parent: Option<&str>, collapsed: bool) -> FoldedHead {
        let list = ids(members);
        FoldedHead {
            first: list[0].clone(),
            last: list[list.len() - 1].clone(),
            members: Rc::from(list),
            parent: parent.map(GroupId::new),
            collapsed,
        }
    }

    fn frame_at(tab: &str, top: f32, pinned: bool, group: Option<&str>) -> RowFrame {
        RowFrame {
            tab: id(tab),
            top,
            left: 9.0,
            width: 172.0,
            lane: Lane {
                pinned: pinned && group.is_none(),
                group: group.map(GroupId::new),
            },
            pinned_section: pinned,
            splits: true,
            panes: 1,
            open_group: false,
        }
    }

    fn row_at(y: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(pt(0., y), size(px(200.), px(h)))
    }

    struct DropFixture {
        order: Vec<TabId>,
        pins: HashMap<TabId, Option<TabPin>>,
        groups: HashMap<TabId, GroupId>,
        folded: HashMap<TabId, FoldedHead>,
    }

    impl DropFixture {
        fn new(order: &[&str]) -> Self {
            Self {
                order: ids(order),
                pins: HashMap::new(),
                groups: HashMap::new(),
                folded: HashMap::new(),
            }
        }

        fn move_group(
            &self,
            group: &str,
            members: &[&str],
            spot: DropSpot,
        ) -> (Option<TabId>, Option<String>, bool) {
            let set: HashSet<TabId> = ids(members).into_iter().collect();
            let msgs = group_drop_messages(
                &self.order,
                &self.pins,
                &self.groups,
                &self.folded,
                GroupId::new(group),
                &spot,
                &set,
            );
            match msgs.as_slice() {
                [
                    Msg::Store(Action::MoveGroup {
                        before,
                        parent,
                        pinned,
                        ..
                    }),
                ] => (
                    before.clone(),
                    parent.as_ref().map(|p| p.as_str().to_owned()),
                    *pinned,
                ),
                other => panic!("{other:?}"),
            }
        }

        fn drop_folder(&self, tiles: &[&str], members: &[&str], spot: DropSpot) -> Vec<Msg> {
            let (tiles, members) = (ids(tiles), ids(members));
            folder_drop_messages(
                &tiles,
                &self.order,
                &self.pins,
                &self.groups,
                &self.folded,
                "w",
                &spot,
                &members,
            )
        }
    }

    #[test]
    fn pinned_row_drops_and_under_pinned_group_detection() {
        let tabs = [id("a"), id("mail")];
        assert!(matches!(
            pinned_row_messages(&tabs, None).as_slice(),
            [Msg::Store(Action::DropPinnedRows { tabs: moved, before: None })] if moved == &tabs
        ));

        let folded = drag_motion::group_row_key(&GroupId::new("g"));
        let make = |last: RowFrame, source: Option<RowFrame>| {
            let mut s = test_row("s");
            s.aim.spot = Some(DropSpot::PinnedEnd);
            s.aim.frames = Rc::new(vec![
                frame_at("p", 0.0, true, None),
                last,
                frame_at("l", 120.0, false, None),
            ]);
            s.aim.source = source;
            s
        };
        let from_list = Some(frame_at("s", 200.0, false, None));
        let member = frame_at("m", 40.0, true, Some("g"));
        let base = make(member.clone(), from_list.clone());
        let home = [Msg::DropTab {
            tab: id("s"),
            before: None,
            group: None,
            pin: None,
        }];
        let away_msg = [Msg::Store(Action::DropTabsInProfile {
            tabs: ids(&["s"]),
            profile: ProfileId::new("work"),
            before: None,
            lane: ardia_state::actions::ProfileLane::Row,
        })];
        assert_eq!(pinned_row_drop(&base, &home), Some(true));
        assert_eq!(pinned_row_drop(&base, &away_msg), None);

        assert!(up_under_a_pinned_group(&base));
        assert!(up_under_a_pinned_group(&make(
            frame_at(folded.as_str(), 40.0, true, None),
            from_list.clone(),
        )));
        assert!(!up_under_a_pinned_group(&make(
            frame_at("r", 40.0, true, None),
            from_list
        )));
        assert!(!up_under_a_pinned_group(&make(
            member.clone(),
            Some(frame_at("s", 10.0, true, None))
        )));
        assert!(!up_under_a_pinned_group(&make(member, None)));
        let pane = PaneDrag {
            split: id("~split:x"),
            panes: Rc::new(ids(&["s", "o"])),
            from: 0,
            lead: 0.0,
            content: 172.0,
        };
        assert!(!up_under_a_pinned_group(&ActiveDrag {
            subject: DragSubject::Pane {
                drag: pane,
                slots: HashMap::new(),
            },
            ..base.clone()
        }));
        let mut away = base.clone();
        away.profiles.shown = ProfileId::new("work");
        assert!(!up_under_a_pinned_group(&away));
        let mut after = base;
        after.aim.spot = Some(DropSpot::AfterRow(id("m")));
        assert!(!up_under_a_pinned_group(&after));
    }

    #[test]
    fn profile_paging_and_folder_hold_rearming() {
        let (home, work) = (ProfileId::default_profile(), ProfileId::new("work"));
        assert_eq!(page_of(None, &home), (home.clone(), true));
        assert_eq!(page_of(Some(&home), &home), (home.clone(), true));
        assert_eq!(page_of(Some(&work), &home), (work.clone(), false));

        let new_scroll = gpui::ScrollHandle::new();
        let mut s = test_row("t");
        s.grip.lift = LiftPhase::Lifted;
        s.aim.spot = Some(DropSpot::RowsEnd);
        s.aim.frames = Rc::new(vec![frame_at("h", 0.0, false, None)]);
        let lanes = DropLanes {
            order: Rc::new(ids(&["w"])),
            ..Default::default()
        };
        let follow = |s: &mut ActiveDrag, p: &ProfileId| {
            follow_page(s, p, lanes.clone(), new_scroll.clone())
        };
        assert!(!follow(&mut s, &home));
        assert!(follow(&mut s, &work));
        assert!(s.grip.lift.needs_relift() && s.aim.frames.is_empty() && s.aim.spot.is_none());
        assert_eq!(s.lanes.order, lanes.order);
        assert!(!follow(&mut s, &work));
        s.grip.lift = LiftPhase::ReliftPending { queued: true };
        assert!(follow(&mut s, &home));
        assert_eq!(s.grip.lift, LiftPhase::ReliftPending { queued: true });
        assert_eq!(s.profiles.shown, home);

        let head = id("head");
        let first = Instant::now();
        let again = first + Duration::from_millis(150);
        let mut hold = test_row("t");
        hold.aim.spot = Some(DropSpot::Tile(2));
        hold.aim.over_tiles = true;
        hold.aim.folder = FolderHold::Waiting {
            head: head.clone(),
            since: again,
        };
        assert!(!arm_folder(&mut hold, &head, first));
        assert_eq!(hold.aim.spot, Some(DropSpot::Tile(2)));
        assert!(arm_folder(&mut hold, &head, again));
        assert_eq!(hold.aim.spot, Some(DropSpot::Folder(head, 2)));
    }

    #[test]
    fn split_rows_lanes_and_pane_tones() {
        let (a, b, c) = (id("a"), id("b"), id("c"));
        let key = split_row_key("s1");
        let pins = pin_map(&[("a", None), ("b", None), ("c", None)]);
        let splits = HashMap::from([(
            key.clone(),
            SplitRow {
                panes: vec![a.clone(), b],
                size: 2,
                stacked: false,
            },
        )]);
        let lanes = DropLanes {
            pins: Rc::new(pins),
            splits: Rc::new(splits),
            ..Default::default()
        };
        let rows = vec![
            (a, 40.0, 0.0, 100.0),
            (key.clone(), 40.0, 0.0, 100.0),
            (c.clone(), 77.0, 0.0, 100.0),
        ];
        let (frames, source) = row_snapshot(rows, &c, &lanes);
        assert_eq!(source.map(|f| f.tab), Some(c));
        assert_eq!(frames.len(), 1);
        assert_eq!(
            (&frames[0].tab, frames[0].panes, frames[0].splits),
            (&key, 2, true)
        );
        assert_eq!(split_row_id(&key), Some("s1"));

        let pins = pin_map(&[
            ("list", None),
            ("other", None),
            ("row", Some(TabPin::Row)),
            ("tile", Some(TabPin::Tile { folder: None })),
        ]);
        for (tab, anchor, want) in [
            ("list", "row", Some(true)),
            ("row", "list", Some(false)),
            ("tile", "row", Some(true)),
            ("list", "other", None),
            ("list", "tile", None),
        ] {
            let msg = [Msg::Store(Action::DropIntoSplit {
                tab: id(tab),
                anchor: id(anchor),
                side: ardia_state::splits::SplitSide::Left,
            })];
            assert_eq!(split_lane_joined(&msg, &pins), want);
        }
        assert_eq!(split_lane_joined(&[], &pins), None);

        let surface = RgbaColor::new(0.38, 0.38, 0.38, 1.0);
        let grey = RgbaColor::new(0.5, 0.5, 0.5, 1.0);
        let ink = RgbaColor::new(1.0, 1.0, 1.0, 0.6);
        let tones = pane_colors(surface, grey, true, ink, ink);
        assert!(tones.rest.luminance() < surface.luminance());
        assert!(tones.hover.luminance() < tones.rest.luminance());
        assert!(tones.pressed.luminance() < tones.hover.luminance());
        let opaque = RgbaColor::new(1.0, 1.0, 1.0, 1.0);
        let bright = pane_colors(surface, grey, true, opaque, opaque);
        assert!(bright.rest.luminance() > surface.luminance());
        assert!(bright.selected.distance(bright.rest) >= MIN_SHOWN_PANE_DISTANCE);
        let fill = tone_step(
            RgbaColor::hex(0x2A1E23),
            RgbaColor::hex(0x6E4BD8),
            -GHOST_STEP_DEEPER,
        );
        assert!(fill.a == 1.0 && fill.r <= 1.0 && fill.g >= 0.0);
    }

    #[test]
    fn row_zone_group_split_and_tile_hit_testing() {
        let tab = id("t");
        let h = sidebar::row_height();
        assert_eq!(
            row_spot(row_at(100., h), false, pt(10., 110.), &tab),
            DropSpot::BeforeRow(tab.clone())
        );
        assert_eq!(
            row_spot(row_at(100., h), false, pt(10., 120.), &tab),
            DropSpot::AfterRow(tab.clone())
        );
        assert_eq!(
            row_spot(
                row_at(100., h + sidebar::row_pitch()),
                true,
                pt(10., 120.),
                &tab
            ),
            DropSpot::BeforeRow(tab),
        );
        assert!(
            over_pins(103., 100., true)
                && !over_pins(103., 100., false)
                && over_pins(93., 100., false)
        );
        let zone = row_at(46., 34.);
        for (x, y, want) in [
            (-6., 40., true),
            (-7., 60., false),
            (100., 86., true),
            (100., 87., false),
            (100., 39., false),
        ] {
            assert_eq!(inside_zone(zone, pt(x, y)), want);
        }
        assert!(
            into_group_band(100.0, 36.0, 118.0, 0.0) && into_group_band(100.0, 36.0, 106.5, 0.0)
        );
        assert!(
            !into_group_band(100.0, 36.0, 105.0, 0.0) && !into_group_band(100.0, 36.0, 131.0, 0.0)
        );
        let row = DropSpot::BeforeRow(TabId::from("row"));
        assert!(ghost_tile_face(true, false, false, None));
        assert!(ghost_tile_face(false, false, true, None));
        assert!(!ghost_tile_face(false, false, true, Some(&row)));
        assert!(!ghost_tile_face(false, true, true, None));
        assert!(!ghost_tile_face(true, true, true, None));
        assert!(!ghost_tile_face(false, false, false, None));
        assert!(
            into_group_band(100.0, 36.0, 105.5, INTO_GROUP_HYSTERESIS)
                && into_group_band(100.0, 36.0, 130.5, INTO_GROUP_HYSTERESIS)
                && !into_group_band(100.0, 36.0, 104.5, INTO_GROUP_HYSTERESIS)
        );

        let grid = Bounds::new(pt(0.0, 0.0), size(px(178.0), px(100.0)));
        let width = 55.0;
        let fit = GridFit {
            columns: 3,
            width,
            gap: sidebar::PINNED_TILE_GAP,
            height: sidebar::pinned_tile_height(),
        };
        let centre = pt(
            width * 1.5 + sidebar::PINNED_TILE_GAP,
            sidebar::pinned_tile_height() / 2.0,
        );
        let edge = pt(width + sidebar::PINNED_TILE_GAP + 4.0, 10.0);
        let held_edge = pt(width + sidebar::PINNED_TILE_GAP + width * 0.12, 10.0);
        for (at, dragged, ok, held, want) in [
            (centre, Some(0), true, false, (Some(0), TilePart::Centre)),
            (centre, Some(0), false, false, (Some(0), TilePart::After)),
            (centre, Some(1), true, false, (None, TilePart::Gap)),
            (edge, Some(0), true, false, (Some(0), TilePart::Before)),
            (held_edge, Some(0), true, false, (Some(0), TilePart::Before)),
            (held_edge, Some(0), true, true, (Some(0), TilePart::Centre)),
        ] {
            assert_eq!(tile_part(grid, 1, dragged, fit, at, ok, held), want);
        }
        let slot_grid = row_at(0., 88.);
        let slot_fit = GridFit {
            columns: 3,
            width: 62.,
            gap: sidebar::PINNED_TILE_GAP,
            height: sidebar::pinned_tile_height(),
        };
        assert_eq!(tile_slot(slot_grid, 6, slot_fit, pt(5., 5.)), 0);
        assert_eq!(tile_slot(slot_grid, 6, slot_fit, pt(140., 60.)), 5);
    }

    #[test]
    fn group_drop_messages_resolve_gaps_folded_heads_and_nested_parents() {
        let mut f = DropFixture::new(&["a", "g1", "g2", "b", "c"]);
        f.groups = group_map(&[("c", "other")]);
        assert_eq!(
            f.move_group("g", &["g1", "g2"], DropSpot::AfterRow(id("a"))),
            (Some(id("b")), None, false)
        );
        assert_eq!(
            f.move_group("g", &["g1", "g2"], DropSpot::BeforeRow(id("c"))),
            (Some(id("c")), Some("other".into()), false),
        );
        assert_eq!(
            f.move_group("g", &["g1", "g2"], DropSpot::RowsEnd),
            (None, None, false)
        );

        let key = drag_motion::group_row_key(&GroupId::new("top"));
        let mut f = DropFixture::new(&["a1", "a2", "b1", "b2", "u1"]);
        f.pins.insert(key.clone(), Some(TabPin::Row));
        f.folded
            .insert(key.clone(), folded_head(&["a1", "a2"], None, true));
        assert_eq!(
            f.move_group("bottom", &["b1", "b2"], DropSpot::BeforeRow(key.clone())),
            (Some(id("a1")), None, true)
        );
        assert_eq!(
            f.move_group("bottom", &["b1", "b2"], DropSpot::AfterRow(key)),
            (Some(id("u1")), None, true)
        );

        let pkey = drag_motion::group_row_key(&GroupId::new("outer"));
        let mut f = DropFixture::new(&["a1", "a2", "rest", "outside"]);
        f.pins.insert(pkey.clone(), Some(TabPin::Row));
        f.folded.insert(
            pkey.clone(),
            folded_head(&["a1", "a2", "rest"], None, false),
        );
        assert_eq!(
            f.move_group("inner", &["a1", "a2"], DropSpot::BeforeRow(pkey)),
            (Some(id("rest")), None, true)
        );
    }

    fn drop_tabs(msgs: &[Msg]) -> Vec<(Option<TabId>, Option<String>, Option<bool>)> {
        msgs.iter()
            .map(|m| match m {
                Msg::DropTab {
                    before, group, pin, ..
                } => (
                    before.clone(),
                    group.as_ref().map(|g| g.as_str().to_owned()),
                    *pin,
                ),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn folder_drop_messages_preserve_lanes_and_move_members_together() {
        let m = &["f1", "f2"];
        let members = ids(m);

        let mut f = DropFixture::new(&["f1", "f2", "r", "l"]);
        f.pins = pin_map(&[
            ("f1", Some(TabPin::TILE)),
            ("f2", Some(TabPin::TILE)),
            ("r", Some(TabPin::Row)),
            ("l", None),
        ]);
        let onto_row = f.drop_folder(m, m, DropSpot::BeforeRow(id("r")));
        assert!(
            matches!(&onto_row[0], Msg::Store(Action::PinTabs { tabs, pin: Some(TabPin::Row) }) if *tabs == members)
        );
        assert_eq!(
            drop_tabs(&onto_row[1..]),
            vec![(Some(id("r")), None, None); 2]
        );
        assert_eq!(
            drop_tabs(&f.drop_folder(m, m, DropSpot::BeforeRow(id("l")))),
            vec![(Some(id("l")), None, Some(false)); 2],
        );

        let g_key = drag_motion::group_row_key(&GroupId::new("g"));
        let n_key = drag_motion::group_row_key(&GroupId::new("inner"));
        let mut f = DropFixture::new(&["f1", "f2", "g1", "g2", "n1", "n2"]);
        f.pins = pin_map(&[
            ("f1", Some(TabPin::TILE)),
            ("f2", Some(TabPin::TILE)),
            ("g1", None),
            ("g2", None),
            ("n1", None),
            ("n2", None),
        ]);
        f.groups = group_map(&[("g1", "g"), ("g2", "g"), ("n1", "inner"), ("n2", "inner")]);
        f.folded = HashMap::from([
            (g_key.clone(), folded_head(&["g1", "g2"], None, true)),
            (
                n_key.clone(),
                folded_head(&["n1", "n2"], Some("outer"), true),
            ),
        ]);
        let outside = f.drop_folder(m, m, DropSpot::BeforeRow(g_key));
        assert_eq!(outside.len(), 3);
        assert_eq!(drop_tabs(&outside[..2]), vec![(None, None, Some(false)); 2]);
        assert!(
            matches!(&outside[2], Msg::Store(Action::MoveTabs { tabs, before: Some(b), .. }) if *tabs == members && *b == id("g1"))
        );
        assert_eq!(
            drop_tabs(&f.drop_folder(m, m, DropSpot::BeforeRow(n_key))),
            vec![(Some(id("n1")), Some("outer".into()), Some(false)); 2],
        );

        let f = DropFixture::new(&["a", "f1", "f2", "b", "r"]);
        assert_eq!(
            drop_tabs(&f.drop_folder(&["a", "f1", "f2", "b"], m, DropSpot::Tile(0))),
            vec![(Some(id("a")), None, Some(true)); 2],
        );
        assert_eq!(
            drop_tabs(&f.drop_folder(&["a", "f1", "f2", "b"], m, DropSpot::RowsEnd)),
            vec![(None, None, Some(false)); 2],
        );
    }

    #[test]
    fn edge_detection_handles_bands_overshoot_docking_wobble_and_scale() {
        const { assert!(EDGE_HOLD_MS <= 350 && EDGE_HOLD_MS > SPLIT_HOLD_MS) };
        let right = edge_fade(Edge::Right);
        assert_eq!(
            (right.first(), right.last(), edge_fade(Edge::Left)[1]),
            (Some(&(0.0, 0.0)), Some(&(1.0, 1.0)), (0.15, 0.75))
        );
        let (l, r) = (Some(Edge::Left), Some(Edge::Right));
        for (left, width, scale, x, armed, want) in [
            (0., 200., 1., 5., None, l),
            (0., 200., 1., 23., None, l),
            (0., 200., 1., 25., None, None),
            (0., 200., 1., 195., None, r),
            (0., 200., 1., 177., None, r),
            (0., 200., 1., 100., None, None),
            (0., 60., 1., 5., None, None),
            (300., 200., 1., 280., None, l),
            (300., 200., 1., 260., None, None),
            (300., 200., 1., 530., None, r),
            (300., 200., 1., 540., None, None),
            (300., 200., 1., 330., None, None),
            (300., 200., 1., 330., l, l),
            (300., 200., 1., 335., l, None),
            (300., 200., 1., 262., l, l),
            (300., 200., 1., 470., r, r),
            (300., 200., 1., 330., r, None),
            (0., 240., 1., -20., None, l),
            (0., 240., 1., -32., None, l),
            (0., 240., 1., -33., None, None),
            (0., 240., 1., -400., None, None),
            (0., 240., 1., -400., l, None),
            (8., 240., 1., -20., None, l),
            (8., 240., 1., -400., None, None),
            (760., 240., 1., 1020., None, r),
            (760., 240., 1., 1032., None, r),
            (760., 240., 1., 1033., None, None),
            (760., 240., 1., 1600., None, None),
            (760., 240., 1., 1600., r, None),
            (752., 240., 1., 1020., None, r),
            (752., 240., 1., 1600., None, None),
            (0., 300., 1.5, -47., None, l),
            (0., 300., 1.5, -49., None, None),
            (0., 300., 1.5, 30., None, l),
            (0., 300., 1.5, 37., None, None),
            (0., 300., 1.5, 265., None, r),
        ] {
            let zone = EdgeZone {
                left,
                width,
                window_width: 1000.,
                scale,
            };
            assert_eq!(
                edge_at(zone, x, armed),
                want,
                "left={left} x={x} armed={armed:?}"
            );
        }
    }

    #[test]
    fn dropping_a_group_in_another_profile_moves_the_group_to_the_aimed_slot_and_lane() {
        let (home, work) = (ProfileId::default_profile(), ProfileId::new("work"));
        let incognito = ProfileId::incognito(&ardia_state::WindowId::new("w1"), &work);
        let group = GroupId::new("g1");
        let order = ids(&["pinned", "w1", "w2"]);
        let pins = pin_map(&[("pinned", Some(TabPin::Row)), ("w1", None), ("w2", None)]);
        let members: HashSet<TabId> = ids(&["g-a", "g-b"]).into_iter().collect();
        let drop_on = |target: &ProfileId, spot: DropSpot| {
            let place = group_drop_place(
                &order,
                &pins,
                &HashMap::new(),
                &HashMap::new(),
                &group,
                &spot,
                &members,
            );
            cross_profile_group_drop(group.clone(), &home, target, place)
        };
        let placed = |spot: DropSpot| match drop_on(&work, spot).as_slice() {
            [
                Msg::Store(Action::MoveGroupToProfile {
                    group: g,
                    profile: p,
                    background: false,
                    place: Some(place),
                }),
            ] if *g == group && *p == work => (place.before.clone(), place.pinned),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            placed(DropSpot::BeforeRow(id("w1"))),
            (Some(id("w1")), false)
        );
        assert_eq!(
            placed(DropSpot::BeforeRow(id("w2"))),
            (Some(id("w2")), false)
        );
        assert_eq!(placed(DropSpot::PinnedEnd), (None, true));
        assert!(placed(DropSpot::AfterRow(id("pinned"))).1);
        assert_eq!(placed(DropSpot::RowsEnd), (None, false));
        assert!(drop_on(&incognito, DropSpot::RowsEnd).is_empty());
        assert!(drop_on(&work, DropSpot::Tile(0)).is_empty());
        assert!(drop_on(&home, DropSpot::RowsEnd).is_empty());
    }

    #[test]
    fn external_drags_pinning_ordering_and_dropped_urls() {
        let window = "external-test";
        let order = ids(&["a", "b", "c"]);
        with_window(window, |s| {
            s.phase = DragState::External {
                spot: DropSpot::AfterRow(id("b")),
                at: Instant::now(),
            };
        });
        assert!(live_spot(window).is_some());
        assert_eq!(external_index(window, &order), Some(2));
        assert!(live_spot(window).is_none());
        with_window(window, |s| {
            s.phase = DragState::External {
                spot: DropSpot::BeforeRow(id("a")),
                at: Instant::now() - Duration::from_millis(EXTERNAL_HOLD_MS + 50),
            };
        });
        assert_eq!(external_index(window, &order), None);

        let pins = pin_map(&[("row", Some(TabPin::Row)), ("plain", None)]);
        assert!(pins_on_drop(&DropSpot::Tile(0), &pins));
        assert!(pins_on_drop(&DropSpot::Folder(id("row"), 0), &pins));
        assert!(pins_on_drop(&DropSpot::BeforeRow(id("row")), &pins));
        assert!(!pins_on_drop(&DropSpot::AfterRow(id("plain")), &pins));
        assert!(!pins_on_drop(&DropSpot::RowsEnd, &pins));

        let rows = vec![(id("a"), 100.), (id("b"), 137.)];
        assert_eq!(incoming_before(&rows, 110., 34.), Incoming::Before(id("a")));
        assert_eq!(incoming_before(&rows, 130., 34.), Incoming::Before(id("b")));
        assert_eq!(incoming_before(&rows, 200., 34.), Incoming::End);
        assert_eq!(next_after(&order, &id("a"), &id("b")), Some(id("c")));
        assert_eq!(next_after(&order, &id("c"), &id("a")), None);

        let urls = dropped_item_urls(&gpui::ExternalItems {
            paths: Vec::new(),
            urls: vec![
                " https://example.com/a ".into(),
                "ftp://x.test/".into(),
                "https:///nohost".into(),
            ],
            text: Some("ardia.dev".into()),
        });
        assert_eq!(urls, vec!["https://example.com/a".to_owned()]);
        assert_eq!(
            dropped_item_urls(&gpui::ExternalItems {
                paths: Vec::new(),
                urls: vec!["https://example.com/a".into()],
                text: Some("https://example.com/a".into()),
            }),
            vec!["https://example.com/a".to_owned()],
            "a page link carries its URL as text too and opens once"
        );
        assert_eq!(
            dropped_item_urls(&gpui::ExternalItems {
                paths: Vec::new(),
                urls: vec![
                    "https://example.com/a".into(),
                    " https://example.com/a".into(),
                    "https://example.com/b".into(),
                ],
                text: None,
            }),
            vec![
                "https://example.com/a".to_owned(),
                "https://example.com/b".to_owned()
            ],
        );
        let text_only = dropped_item_urls(&gpui::ExternalItems {
            paths: Vec::new(),
            urls: Vec::new(),
            text: Some("ardia.dev".into()),
        });
        assert_eq!(text_only.len(), 1);
        assert!(text_only[0].contains("ardia.dev"));
        assert_eq!(
            distinct_urls(vec!["a".into(), "b".into(), "a".into()]),
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert_eq!(
            distinct_urls(vec!["same".into(); MAX_DROPPED_TABS + 5]).len(),
            1
        );
        let numbered = |n: usize| format!("https://x.test/{n}");
        let mixed: Vec<String> = [0, 0, 1, 0, 1]
            .into_iter()
            .chain(0..MAX_DROPPED_TABS + 10)
            .map(numbered)
            .collect();
        assert_eq!(
            distinct_urls(mixed),
            (0..MAX_DROPPED_TABS).map(numbered).collect::<Vec<_>>(),
            "the cap keeps the first MAX_DROPPED_TABS distinct URLs, counted after repeats go"
        );
        let window = ardia_state::WindowId::from("w");
        let Some(Msg::Stores(actions)) = urls_drop(
            &window,
            Some(0),
            vec!["https://x.test/".into(), "https://x.test/".into()],
            None,
            true,
        ) else {
            panic!("a drop with a URL opens a tab");
        };
        assert_eq!(actions.len(), 1, "one drop never opens the same URL twice");
        assert!(
            dropped_item_urls(&gpui::ExternalItems {
                paths: Vec::new(),
                urls: Vec::new(),
                text: Some("two words".into())
            })
            .is_empty()
        );
        assert_eq!(
            dropped_file_urls(&[
                std::path::PathBuf::from("/tmp/a b.html"),
                std::path::PathBuf::from("relative.txt")
            ]),
            vec!["file:///tmp/a%20b.html".to_owned()],
        );
    }

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(gpui::px(x), gpui::px(y))
    }

    pub(crate) fn test_row(tab: &str) -> ActiveDrag {
        let drops = top_apps_drops("test", Emit::inert());
        ActiveDrag::for_test(id(tab), DragKind::Row, &drops)
    }

    fn lifted_over_grid(window: &str, scroll: &gpui::ScrollHandle) {
        let mut drag = test_row("dragged");
        drag.grip.lift = LiftPhase::Lifted;
        drag.scroll = scroll.clone();
        drag.scroll_base = f32::from(scroll.offset().y);
        with_window(window, |s| s.phase.start(drag));
    }

    fn with_active<R>(window: &str, f: impl FnOnce(&mut ActiveDrag) -> R) -> R {
        with_drag(window, |drag| Some(f(drag))).expect("active drag")
    }

    #[gpui::test]
    fn drop_and_cancel_discard_the_whole_drag(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let window = "drag-lifecycle";
        let tab = id("dragged");
        let drops = top_apps_drops(window, Emit::inert());
        let press = at(24., 60.);
        let bounds = Some((10., 200.));
        with_window(window, |s| s.sidebar_px = bounds);
        let mut previous = None;
        for cancel_drag in [false, true] {
            assert!(with_window(window, |s| matches!(s.phase, DragState::Idle)));
            note_press(window, press);
            assert!(with_window(
                window,
                |s| matches!(s.phase, DragState::Armed(p) if p == press)
            ));
            assert!(drag_serial(window).is_none());
            let drag = ActiveDrag::for_test(tab.clone(), DragKind::Row, &drops);
            with_window(window, |s| s.phase.start(drag));
            let serial = drag_serial(window).expect("active drag");
            assert_ne!(Some(serial), previous);
            previous = Some(serial);
            with_active(window, |s| {
                assert_eq!(s.grip.lift, LiftPhase::Pressed(Some(press)));
                assert!(s.grip.pointer.is_none() && s.aim.spot.is_none());
                assert!(s.profiles.dot.is_none() && s.profiles.hop.is_none());
                assert!(s.tiles_now().is_none() && s.aim.folder == FolderHold::Idle);
                lift(window, s);
                s.grip.pointer = Some(at(24., 80.));
                s.aim.spot = Some(DropSpot::RowsEnd);
                s.aim.tiles = TileGeometry::PinSlot(Bounds::default());
                s.aim.folder = FolderHold::Waiting {
                    head: id("t0"),
                    since: Instant::now(),
                };
                s.profiles.dot = Some(ProfileDot {
                    profile: ProfileId::new("work"),
                    hold_since: Some(Instant::now()),
                });
                s.profiles.hop = Some(ProfileHop::Edge);
            });
            cx.update(|win, cx| {
                if cancel_drag {
                    assert!(cancel(window, win, cx));
                } else {
                    drops.drop(&tab_drag(&tab), win, cx);
                }
            });
            assert!(with_window(window, |s| matches!(s.phase, DragState::Idle)
                && s.sidebar_px == bounds));
            assert!(live_spot(window).is_none() && drag_serial(window).is_none());
            assert!(live_drag(window).is_none() && !needs_every_row(window));
        }
        crate::window::forget::forget_registered(window);
    }

    fn scroll_list_to(scroll: &gpui::ScrollHandle, y: f32) {
        scroll.set_offset(point(gpui::px(0.), gpui::px(y)));
    }

    fn grid_hits(
        window: &str,
        pointer: Point<Pixels>,
        cx: &mut gpui::VisualTestContext,
    ) -> (bool, bool) {
        let aimed = with_active(window, |s| {
            s.grip.pointer = Some(pointer);
            s.over_grid(pointer, s.aim.over_tiles)
        });
        cx.update(|win, cx| retarget(window, win, cx));
        (with_active(window, |s| s.aim.over_tiles), aimed)
    }

    fn fresh_grid_hits(
        window: &str,
        pointer: Point<Pixels>,
        cx: &mut gpui::VisualTestContext,
    ) -> (bool, bool) {
        with_active(window, |s| s.aim.over_tiles = false);
        grid_hits(window, pointer, cx)
    }

    #[gpui::test]
    fn scrolling_top_apps_hit_test_follows_the_list_through_autoscroll(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let window = "top-apps-scrolling";
        for pre_scrolled in [0.0, -50.0] {
            let scroll = gpui::ScrollHandle::new();
            scroll_list_to(&scroll, pre_scrolled);
            lifted_over_grid(window, &scroll);
            scroll_list_to(&scroll, pre_scrolled - 40.0);
            let captured_bottom = 100.0 + pre_scrolled - 40.0 + 80.0;
            let paint = with_active(window, |s| {
                s.painted_grid(Bounds::new(
                    at(0., captured_bottom - 80.),
                    size(gpui::px(200.), gpui::px(80.)),
                ))
            });

            scroll_list_to(&scroll, pre_scrolled - 100.0);
            with_active(window, |s| {
                s.place_grid(
                    paint,
                    &top_apps_grid(window, 200.0, GridPlace::Scrolling).0,
                    0.0,
                )
            });
            let bottom = 100.0 + pre_scrolled - 100.0 + 80.0;
            let between = (bottom + captured_bottom) / 2.0;
            assert_eq!(
                fresh_grid_hits(window, at(100., bottom - 20.), cx),
                (true, true),
                "pre-scrolled {pre_scrolled}: inside the scrolled grid"
            );
            assert_eq!(
                fresh_grid_hits(window, at(100., between), cx),
                (false, false),
                "pre-scrolled {pre_scrolled}: between the captured and scrolled bottoms"
            );

            scroll_list_to(&scroll, pre_scrolled - 10.0);
            let bottom = 100.0 + pre_scrolled - 10.0 + 80.0;
            let between = (bottom + captured_bottom) / 2.0;
            assert_eq!(
                fresh_grid_hits(window, at(100., between), cx),
                (true, true),
                "pre-scrolled {pre_scrolled}: between the captured and scrolled-back bottoms"
            );
            assert_eq!(
                fresh_grid_hits(window, at(100., bottom + 20.), cx),
                (false, false),
                "pre-scrolled {pre_scrolled}: below the scrolled-back grid"
            );

            let inside_hysteresis = at(100., bottom + PIN_ZONE_HYSTERESIS / 2.0);
            assert_eq!(
                fresh_grid_hits(window, at(100., bottom - 10.), cx),
                (true, true)
            );
            assert_eq!(
                grid_hits(window, inside_hysteresis, cx),
                (true, true),
                "pre-scrolled {pre_scrolled}: a held grid keeps its hysteresis edge"
            );
            assert_eq!(
                fresh_grid_hits(window, inside_hysteresis, cx),
                (false, false),
                "pre-scrolled {pre_scrolled}: a fresh approach does not get the hysteresis"
            );
        }
        crate::window::forget::forget_registered(window);
    }

    fn top_apps_tiles() -> Vec<TabId> {
        ids(&["t0", "t1", "t2", "t3"])
    }

    fn top_apps_grid(window: &str, inner: f32, place: GridPlace) -> (GridTarget, GridFit, f32) {
        let tiles = top_apps_tiles();
        let scale = DeviceScale {
            interface: 1.0,
            backing: 2.0,
        };
        let fit = fitted_grid(tiles.len() + 1, inner, false, scale);
        let rows = (tiles.len() + 1).div_ceil(fit.columns.max(1));
        let height = rows as f32 * (fit.height + fit.gap) - fit.gap;
        let grid = GridTarget {
            window: window.to_owned(),
            emit: Emit::inert(),
            sidebar: None,
            cells: tiles.len(),
            home: None,
            inner,
            balanced: false,
            scale,
            heads: Rc::new(tiles.iter().map(|t| (t.clone(), false)).collect()),
            folders: false,
            can_folder: Rc::new(HashSet::new()),
            current: true,
            place,
        };
        (grid, fit, height)
    }

    fn top_apps_drops(window: &str, emit: Emit) -> DropContext {
        let tiles = top_apps_tiles();
        let mut order = tiles.clone();
        order.extend(ids(&["r1", "dragged"]));
        let mut pins: HashMap<TabId, Option<TabPin>> = tiles
            .iter()
            .map(|t| (t.clone(), Some(TabPin::TILE)))
            .collect();
        pins.insert(id("r1"), None);
        pins.insert(id("dragged"), None);
        DropContext {
            window: window.to_owned(),
            emit,
            pins: Rc::new(pins),
            groups: Rc::new(HashMap::new()),
            tiles: Rc::new(tiles),
            order: Rc::new(order),
            profile: ProfileId::default_profile(),
            current: true,
            selection: Rc::new(Vec::new()),
            splits: Rc::new(HashMap::new()),
            tab_hold: TabHold::Split,
            folded: Rc::new(HashMap::new()),
        }
    }

    fn tab_drag(tab: &TabId) -> TabDrag {
        TabDrag {
            tab: tab.clone(),
            title: gpui::SharedString::new_static("dragged"),
            favicon: Favicon::Emoji(gpui::SharedString::new_static("D")),
            p: crate::look::Look::new(
                &ardia_state::BrowserState::default(),
                "",
                gpui::WindowAppearance::Light,
            )
            .p,
            whole: None,
            container: None,
        }
    }

    fn grid_paint(top: f32, inner: f32, height: f32, scroll: f32) -> GridPaint {
        GridPaint {
            bounds: Bounds::new(at(0., top), size(gpui::px(inner), gpui::px(height))),
            scroll,
        }
    }

    #[gpui::test]
    fn autoscroll_under_a_still_pointer_aims_and_drops_on_the_top_apps_tile(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let window = "top-apps-still-pointer";
        let dragged = id("dragged");
        let inner = 200.0;
        let (grid, fit, height) = top_apps_grid(window, inner, GridPlace::Scrolling);
        let grid_top_at = |offset: f32| 100.0 + offset;
        let pointer = at(fit.width * 0.25, grid_top_at(-60.0) + fit.height / 2.0);

        let scroll = gpui::ScrollHandle::new();
        scroll_list_to(&scroll, -260.0);
        lifted_over_grid(window, &scroll);
        cx.update(|win, cx| {
            grid.aim(
                grid_paint(grid_top_at(-260.0), inner, height, -260.0),
                pointer,
                dragged.clone(),
                win,
                cx,
            )
        });
        with_active(window, |s| {
            assert!(
                !s.aim.over_tiles,
                "the pointer starts below the scrolled-away grid"
            );
            s.aim.spot = Some(DropSpot::BeforeRow(id("r1")));
        });

        scroll_list_to(&scroll, -60.0);
        cx.update(|win, cx| after_autoscroll(window, win, cx));
        with_active(window, |s| {
            assert!(s.aim.over_tiles);
            assert_eq!(s.aim.spot, Some(DropSpot::Tile(0)));
        });

        let (emit, sent) = Emit::recording();
        let drops = top_apps_drops(window, emit);
        cx.update(|win, cx| drops.drop(&tab_drag(&dragged), win, cx));
        assert_eq!(
            *sent.borrow(),
            vec![Msg::DropTab {
                tab: dragged.clone(),
                before: Some(id("t0")),
                group: None,
                pin: Some(true),
            }]
        );
        assert!(live_drag(window).is_none());
        crate::window::forget::forget_registered(window);
    }

    #[gpui::test]
    fn a_resize_that_shrinks_top_apps_past_a_still_pointer_aims_the_row_below(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let window = "top-apps-resize";
        let dragged = id("dragged");
        let (narrow, fit, tall) = top_apps_grid(window, 200.0, GridPlace::Fixed);
        let (wide, _, short) = top_apps_grid(window, 400.0, GridPlace::Fixed);
        assert!(short < tall, "the wider grid needs fewer rows");
        let pointer = at(fit.width * 0.25, 40.0 + tall - fit.height / 2.0);
        assert!(
            f32::from(pointer.y)
                > 40.0 + short + crate::sidebar::TILES_TO_LIST + PIN_ZONE_HYSTERESIS
        );

        let scroll = gpui::ScrollHandle::new();
        lifted_over_grid(window, &scroll);
        with_active(window, |s| {
            s.aim.frames = Rc::new(vec![frame_at("r1", 40.0 + tall + 20.0, false, None)]);
        });
        cx.update(|win, cx| {
            narrow.aim(
                grid_paint(40.0, 200.0, tall, 0.0),
                pointer,
                dragged.clone(),
                win,
                cx,
            )
        });
        with_active(window, |s| {
            assert!(s.aim.over_tiles);
            assert!(matches!(s.aim.spot, Some(DropSpot::Tile(_))));
        });

        cx.update(|win, cx| {
            wide.aim(
                grid_paint(40.0, 400.0, short, 0.0),
                pointer,
                dragged.clone(),
                win,
                cx,
            )
        });
        with_active(window, |s| {
            assert!(!s.aim.over_tiles);
            assert!(
                matches!(
                    s.aim.spot,
                    Some(DropSpot::BeforeRow(_) | DropSpot::AfterRow(_) | DropSpot::RowsEnd)
                ),
                "the still pointer now aims the list, got {:?}",
                s.aim.spot
            );
        });
        crate::window::forget::forget_registered(window);
    }

    #[gpui::test]
    fn a_move_between_autoscroll_and_repaint_keeps_the_painted_offset(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let window = "top-apps-stale-hitbox";
        let dragged = id("dragged");
        let inner = 200.0;
        let (grid, fit, height) = top_apps_grid(window, inner, GridPlace::Scrolling);
        let painted = Bounds::new(at(0., 0.), size(gpui::px(inner), gpui::px(height)));

        let scroll = gpui::ScrollHandle::new();
        scroll_list_to(&scroll, -100.0);
        lifted_over_grid(window, &scroll);
        let paint = with_active(window, |s| s.note_grid_paint(painted));
        cx.update(|win, cx| grid.aim(paint, at(fit.width * 0.25, 300.), dragged.clone(), win, cx));

        scroll_list_to(&scroll, -40.0);
        cx.update(|win, cx| after_autoscroll(window, win, cx));
        let pointer = at(fit.width * 0.25, 60.0 + height - fit.height / 2.0);
        assert!(f32::from(pointer.y) > height + PIN_ZONE_HYSTERESIS);
        cx.update(|win, cx| grid.moved_at(painted, pointer, dragged.clone(), win, cx));
        with_active(window, |s| {
            assert_eq!(s.tiles_now().map(|b| f32::from(b.origin.y)), Some(60.0));
            assert!(
                s.aim.over_tiles,
                "the move lands on the grid where autoscroll put it"
            );
            assert!(matches!(s.aim.spot, Some(DropSpot::Tile(_))));
        });
        crate::window::forget::forget_registered(window);
    }

    #[gpui::test]
    fn a_deferred_grid_aim_reads_the_live_pointer_of_the_same_drag(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let window = "top-apps-deferred";
        let inner = 200.0;
        let (grid, fit, height) = top_apps_grid(window, inner, GridPlace::Fixed);
        let scroll = gpui::ScrollHandle::new();
        lifted_over_grid(window, &scroll);
        let below = at(fit.width * 0.25, 40.0 + height + 80.0);
        let inside = at(fit.width * 0.25, 40.0 + fit.height / 2.0);
        let (paint, serial) = with_active(window, |s| {
            s.grip.pointer = Some(below);
            (
                s.note_grid_paint(Bounds::new(
                    at(0., 40.),
                    size(gpui::px(inner), gpui::px(height)),
                )),
                s.serial,
            )
        });

        with_active(window, |s| s.grip.pointer = Some(inside));
        cx.update(|win, cx| grid.aim_after_paint(paint, serial, win, cx));
        with_active(window, |s| {
            assert_eq!(s.grip.pointer, Some(inside));
            assert!(s.aim.over_tiles);
            assert_eq!(s.aim.spot, Some(DropSpot::Tile(0)));
        });

        with_active(window, |s| {
            s.aim.tiles = TileGeometry::Unplaced;
            s.aim.over_tiles = false;
            s.aim.spot = None;
            s.serial = serial + 1;
        });
        cx.update(|win, cx| grid.aim_after_paint(paint, serial, win, cx));
        with_active(window, |s| {
            assert!(
                s.tiles_now().is_none(),
                "a newer drag ignores the old paint"
            );
            assert!(s.aim.spot.is_none());
        });
        crate::window::forget::forget_registered(window);
    }

    #[gpui::test]
    fn fixed_top_apps_hit_test_ignores_list_autoscroll(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let window = "top-apps-fixed";
        let grid = Bounds::new(at(0., 40.), size(gpui::px(200.), gpui::px(80.)));
        for (pre_scrolled, scrolled_to) in [(0.0, -60.0), (-200.0, -140.0)] {
            let scroll = gpui::ScrollHandle::new();
            scroll_list_to(&scroll, pre_scrolled);
            lifted_over_grid(window, &scroll);
            with_active(window, |s| {
                let paint = s.painted_grid(grid);
                s.place_grid(
                    paint,
                    &top_apps_grid(window, 200.0, GridPlace::Fixed).0,
                    0.0,
                )
            });
            scroll_list_to(&scroll, scrolled_to);
            assert_eq!(
                fresh_grid_hits(window, at(100., 100.), cx),
                (true, true),
                "list {pre_scrolled} -> {scrolled_to}: inside the fixed grid"
            );
            assert_eq!(
                fresh_grid_hits(window, at(100., 150.), cx),
                (false, false),
                "list {pre_scrolled} -> {scrolled_to}: below the fixed grid"
            );
        }
        crate::window::forget::forget_registered(window);
    }
}
