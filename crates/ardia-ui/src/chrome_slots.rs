use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use ardia_state::docks::{DockEdge, valid_panel_id};
use gpui::{
    AnyElement, AnyView, App, Bounds, Element, Global, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels, SharedString, Styled, Window,
    div,
};

macro_rules! slots {
    ($($variant:ident = $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum SlotId {
            $($variant),+
        }

        impl SlotId {
            pub const ALL: &'static [SlotId] = &[$(SlotId::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(SlotId::$variant => $name),+
                }
            }
        }
    };
}

slots! {
    WindowRoot = "window.root",
    SidebarRoot = "sidebar.root",
    SidebarHeader = "sidebar.header",
    SidebarPinned = "sidebar.pinned",
    SidebarTabs = "sidebar.tabs",
    SidebarTabRow = "sidebar.tabRow",
    SidebarGroupRow = "sidebar.groupRow",
    SidebarFooter = "sidebar.footer",
    TabStripRoot = "tabStrip.root",
    TabStripTab = "tabStrip.tab",
    TabStripLeading = "tabStrip.leading",
    TabStripTrailing = "tabStrip.trailing",
    ToolbarRoot = "toolbar.root",
    ToolbarLeading = "toolbar.leading",
    ToolbarOmnibox = "toolbar.omnibox",
    ToolbarTrailing = "toolbar.trailing",
    ToolbarExtensions = "toolbar.extensions",
    OmniboxPopup = "omnibox.popup",
    OmniboxResultRow = "omnibox.resultRow",
    OmniboxInput = "omnibox.input",
    ContentRoot = "content.root",
    ContentTopBar = "content.topBar",
    ContentBottomBar = "content.bottomBar",
    ContentStatusBar = "content.statusBar",
    ContentSplitDivider = "content.splitDivider",
    ContentOverlay = "content.overlay",
    DockLeft = "dock.left",
    DockRight = "dock.right",
    DockTop = "dock.top",
    DockBottom = "dock.bottom",
    NewTabRoot = "newTab.root",
    MenusTab = "menus.tab",
    MenusGroup = "menus.group",
    MenusPage = "menus.page",
    MenusToolbar = "menus.toolbar",
    PageRoot = "page.root",
    BookmarksRoot = "bookmarks.root",
    DownloadsRoot = "downloads.root",
    HistoryRoot = "history.root",
    SettingsRoot = "settings.root",
    SettingsSection = "settings.section",
    OnboardingRoot = "onboarding.root",
    TabSwitcherRoot = "tabSwitcher.root",
    TabHoverCard = "tab.hoverCard",
    BookmarksBar = "bookmarks.bar",
    DownloadsPopover = "downloads.popover",
    ProfileSwitcher = "profile.switcher",
    ToastRoot = "toast.root",
    FindBar = "find.bar",
    PeekRoot = "peek.root",
    MenusApp = "menus.app",
    SidebarLayout = "sidebar.layout",
    ComponentButton = "component.button",
}

#[path = "chrome_slot_inspection.rs"]
pub mod inspection;

#[path = "chrome_slot_layout.rs"]
mod layout;

const SLOT_COUNT: usize = SlotId::ALL.len();

impl SlotId {
    pub fn parse(name: &str) -> Option<SlotId> {
        SlotId::ALL
            .iter()
            .copied()
            .find(|slot| slot.as_str() == name)
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn dock(edge: DockEdge) -> SlotId {
        match edge {
            DockEdge::Left => SlotId::DockLeft,
            DockEdge::Right => SlotId::DockRight,
            DockEdge::Top => SlotId::DockTop,
            DockEdge::Bottom => SlotId::DockBottom,
        }
    }

    pub const fn dock_edge(self) -> Option<DockEdge> {
        match self {
            SlotId::DockLeft => Some(DockEdge::Left),
            SlotId::DockRight => Some(DockEdge::Right),
            SlotId::DockTop => Some(DockEdge::Top),
            SlotId::DockBottom => Some(DockEdge::Bottom),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Composition {
    Prepend,
    Append,
    Wrap,
    Replace,
}

impl Composition {
    pub fn parse(name: &str) -> Option<Composition> {
        match name {
            "prepend" => Some(Composition::Prepend),
            "append" => Some(Composition::Append),
            "wrap" => Some(Composition::Wrap),
            "replace" => Some(Composition::Replace),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SlotContext<'a> {
    pub slot: SlotId,
    pub window: &'a str,
    pub key: Option<&'a str>,
}

pub type SlotRender = Rc<dyn Fn(&SlotContext<'_>, Option<AnyElement>) -> AnyElement>;

#[derive(Clone)]
pub struct Contribution {
    pub owner: SharedString,
    pub slot: SlotId,
    pub mode: Composition,
    pub priority: i32,
    pub render: SlotRender,
    key: Option<SharedString>,
}

impl Contribution {
    pub fn new(
        owner: impl Into<SharedString>,
        slot: SlotId,
        mode: Composition,
        render: impl Fn(&SlotContext<'_>, Option<AnyElement>) -> AnyElement + 'static,
    ) -> Self {
        Contribution {
            owner: owner.into(),
            slot,
            mode,
            priority: 0,
            render: Rc::new(render),
            key: None,
        }
    }

    pub fn for_key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }

    fn matches(&self, key: Option<&str>) -> bool {
        self.key.as_deref().is_none_or(|target| Some(target) == key)
    }

    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }
}

#[derive(Clone)]
pub struct DockPanel {
    pub id: SharedString,
    pub title: SharedString,
    pub owner: SharedString,
    pub view: AnyView,
}

#[derive(Clone)]
struct Entry {
    id: u64,
    contribution: Contribution,
}

#[derive(Clone)]
struct PanelEntry {
    id: u64,
    panel: DockPanel,
}

#[derive(Clone)]
pub struct SlotTable {
    entries: [Vec<Entry>; SLOT_COUNT],
    revisions: [u64; SLOT_COUNT],
    muted: [bool; SLOT_COUNT],
    panels: [Vec<PanelEntry>; 4],
    private_owners: Vec<SharedString>,
    latched: bool,
    silenced: Vec<u64>,
    highlight: Option<u64>,
}

impl Default for SlotTable {
    fn default() -> Self {
        SlotTable {
            entries: std::array::from_fn(|_| Vec::new()),
            revisions: [0; SLOT_COUNT],
            muted: [false; SLOT_COUNT],
            panels: std::array::from_fn(|_| Vec::new()),
            private_owners: Vec::new(),
            latched: false,
            silenced: Vec::new(),
            highlight: None,
        }
    }
}

fn edge_index(edge: DockEdge) -> usize {
    match edge {
        DockEdge::Left => 0,
        DockEdge::Right => 1,
        DockEdge::Top => 2,
        DockEdge::Bottom => 3,
    }
}

fn ranks_before(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    b.contribution
        .priority
        .cmp(&a.contribution.priority)
        .then(a.id.cmp(&b.id))
}

impl SlotTable {
    fn active(&self, slot: SlotId) -> bool {
        !self.muted[slot.index()]
            && (self.has_live_entry(slot) || (slot.dock_edge().is_some() && self.any_panel()))
    }

    fn heard(&self, id: u64) -> bool {
        !self.silenced.contains(&id)
    }

    fn has_live_entry(&self, slot: SlotId) -> bool {
        self.entries[slot.index()]
            .iter()
            .any(|entry| self.heard(entry.id))
    }

    fn any_panel(&self) -> bool {
        self.panels
            .iter()
            .flatten()
            .any(|entry| self.heard(entry.id))
    }

    fn contributed(&self, slot: SlotId) -> bool {
        !self.muted[slot.index()] && self.has_live_entry(slot)
    }

    fn replacer(&self, slot: SlotId) -> Option<&Entry> {
        if self.muted[slot.index()] {
            return None;
        }
        self.entries[slot.index()]
            .iter()
            .find(|entry| entry.contribution.mode == Composition::Replace && self.heard(entry.id))
    }

    fn latch(&mut self) {
        self.latched = true;
        self.muted = [true; SLOT_COUNT];
        for revision in self.revisions.iter_mut() {
            *revision += 1;
        }
    }

    fn allows_private(&self, owner: &SharedString) -> bool {
        self.private_owners.contains(owner)
    }

    fn private_entries(&self, slot: SlotId) -> bool {
        slot != SlotId::WindowRoot
            && self.entries[slot.index()]
                .iter()
                .any(|entry| self.allows_private(&entry.contribution.owner))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContributionInfo {
    pub id: u64,
    pub owner: SharedString,
    pub slot: SlotId,
    pub mode: Composition,
    pub priority: i32,
    pub shadowed: bool,
    pub silenced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotConflict {
    pub slot: SlotId,
    pub winner: ContributionInfo,
    pub shadowed: Vec<ContributionInfo>,
}

#[derive(Default)]
struct Registry {
    table: Rc<SlotTable>,
    next_id: u64,
}

impl Global for Registry {}

#[derive(Default)]
pub struct SlotsChanged(pub u64);

impl Global for SlotsChanged {}

pub fn recoverable() -> bool {
    THREAD_TABLE.with_borrow(|table| {
        table
            .as_ref()
            .is_some_and(|table| SlotId::ALL.iter().any(|slot| table.active(*slot)))
    })
}

thread_local! {
    static THREAD_TABLE: RefCell<Option<Rc<SlotTable>>> = const { RefCell::new(None) };
    static PORTALS: RefCell<Vec<PortalFrame>> = const { RefCell::new(Vec::new()) };
    static PRIVATE_WINDOWS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static RECOVERABLE_WINDOWS: RefCell<Vec<gpui::WindowId>> = const { RefCell::new(Vec::new()) };
}

pub fn note_recoverable_window(window: gpui::WindowId, recoverable: bool) {
    RECOVERABLE_WINDOWS.with_borrow_mut(|windows| {
        let known = windows.iter().position(|known| *known == window);
        match (recoverable, known) {
            (true, None) => windows.push(window),
            (false, Some(at)) => {
                windows.swap_remove(at);
            }
            _ => {}
        }
    });
}

pub fn window_recoverable(window: gpui::WindowId) -> bool {
    RECOVERABLE_WINDOWS.with_borrow(|windows| windows.contains(&window))
}

pub fn note_private_window(window: &str, private: bool) {
    PRIVATE_WINDOWS.with_borrow_mut(|windows| {
        let known = windows.iter().position(|known| known == window);
        match (private, known) {
            (true, None) => windows.push(window.to_owned()),
            (false, Some(at)) => {
                windows.swap_remove(at);
            }
            _ => {}
        }
    });
}

pub fn private_window(window: &str) -> bool {
    PRIVATE_WINDOWS.with_borrow(|windows| windows.iter().any(|known| known == window))
}

#[must_use = "a slot handle removes its contribution only when disposed"]
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct SlotHandle {
    id: u64,
}

impl SlotHandle {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn dispose(self, cx: &mut App) -> bool {
        edit(cx, |table| {
            let mut removed = false;
            for (index, entries) in table.entries.iter_mut().enumerate() {
                let before = entries.len();
                entries.retain(|entry| entry.id != self.id);
                if entries.len() != before {
                    table.revisions[index] += 1;
                    removed = true;
                }
            }
            for edge in DockEdge::ALL {
                let panels = &mut table.panels[edge_index(edge)];
                let before = panels.len();
                panels.retain(|entry| entry.id != self.id);
                if panels.len() != before {
                    table.revisions[SlotId::dock(edge).index()] += 1;
                    removed = true;
                }
            }
            table.silenced.retain(|silenced| *silenced != self.id);
            if table.highlight == Some(self.id) {
                table.highlight = None;
            }
            removed
        })
    }
}

fn edit<R>(cx: &mut App, change: impl FnOnce(&mut SlotTable) -> R) -> R {
    let registry = cx.default_global::<Registry>();
    let result = change(Rc::make_mut(&mut registry.table));
    let table = Rc::clone(&registry.table);
    THREAD_TABLE.with_borrow_mut(|thread| *thread = Some(table));
    let revision = cx
        .try_global::<SlotsChanged>()
        .map_or(0, |changed| changed.0)
        + 1;
    cx.set_global(SlotsChanged(revision));
    cx.refresh_windows();
    result
}

fn next_id(cx: &mut App) -> u64 {
    let registry = cx.default_global::<Registry>();
    registry.next_id += 1;
    registry.next_id
}

pub const MAX_SLOT_CONTRIBUTIONS: usize = 1024;
pub const MAX_DOCK_PANEL_REGISTRATIONS: usize = 256;
pub const MAX_OWNER_BYTES: usize = 128;
pub const MAX_PANEL_TITLE_BYTES: usize = 256;

pub fn valid_owner(owner: &str) -> bool {
    !owner.is_empty() && owner.len() <= MAX_OWNER_BYTES && !owner.chars().any(char::is_control)
}

pub fn valid_panel_title(title: &str) -> bool {
    title.len() <= MAX_PANEL_TITLE_BYTES && !title.chars().any(char::is_control)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlotPolicy {
    pub window_root: bool,
    pub ui_overrides: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Owner,
    PanelId,
    PanelTitle,
    WindowRoot,
    Overrides,
    Full,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::Owner => "the owner must be 1 to 128 bytes with no control characters",
            Refusal::PanelId => {
                "a dock panel id must be 1 to 128 bytes with no spaces or control characters"
            }
            Refusal::PanelTitle => {
                "a dock panel title must be at most 256 bytes with no control characters"
            }
            Refusal::WindowRoot => "window.root needs the Window Root grant",
            Refusal::Overrides => "wrap and replace need the UI Overrides grant",
            Refusal::Full => {
                "chrome registrations are full or the panel id belongs to another owner"
            }
        })
    }
}

fn refused(why: Refusal) -> SlotHandle {
    log::warn!(target: "ardia_ui::chrome_slots", "refused a chrome registration: {why}");
    ardia_telemetry::counts::count("chrome_slots_refused");
    SlotHandle { id: 0 }
}

pub fn check_contribution(contribution: &Contribution, policy: SlotPolicy) -> Result<(), Refusal> {
    if !valid_owner(&contribution.owner) {
        return Err(Refusal::Owner);
    }
    if contribution.slot == SlotId::WindowRoot && !policy.window_root {
        return Err(Refusal::WindowRoot);
    }
    if matches!(contribution.mode, Composition::Wrap | Composition::Replace) && !policy.ui_overrides
    {
        return Err(Refusal::Overrides);
    }
    Ok(())
}

pub fn check_panel(panel: &DockPanel) -> Result<(), Refusal> {
    if !valid_owner(&panel.owner) {
        return Err(Refusal::Owner);
    }
    if !valid_panel_id(&panel.id) {
        return Err(Refusal::PanelId);
    }
    if !valid_panel_title(&panel.title) {
        return Err(Refusal::PanelTitle);
    }
    Ok(())
}

pub fn register_checked(
    contribution: Contribution,
    policy: SlotPolicy,
    cx: &mut App,
) -> Result<SlotHandle, Refusal> {
    check_contribution(&contribution, policy)?;
    let handle = register(contribution, cx);
    if handle.id == 0 {
        return Err(Refusal::Full);
    }
    Ok(handle)
}

pub fn register_dock_panel_checked(
    edge: DockEdge,
    panel: DockPanel,
    cx: &mut App,
) -> Result<SlotHandle, Refusal> {
    check_panel(&panel)?;
    let handle = register_dock_panel(edge, panel, cx);
    if handle.id == 0 {
        return Err(Refusal::Full);
    }
    Ok(handle)
}

pub fn allow_private_windows(owner: &str, allowed: bool, cx: &mut App) -> bool {
    if !valid_owner(owner) {
        return false;
    }
    let owner = SharedString::from(owner.to_owned());
    edit(cx, |table| {
        let known = table.private_owners.iter().position(|kept| *kept == owner);
        match (allowed, known) {
            (true, None) => table.private_owners.push(owner),
            (false, Some(at)) => {
                table.private_owners.swap_remove(at);
            }
            _ => return false,
        }
        for revision in table.revisions.iter_mut() {
            *revision += 1;
        }
        true
    })
}

pub fn owner_registrations(owner: &str, cx: &App) -> usize {
    cx.try_global::<Registry>().map_or(0, |registry| {
        let table = &registry.table;
        table
            .entries
            .iter()
            .flatten()
            .filter(|entry| entry.contribution.owner.as_ref() == owner)
            .count()
            + table
                .panels
                .iter()
                .flatten()
                .filter(|entry| entry.panel.owner.as_ref() == owner)
                .count()
    })
}

fn contribution_count(cx: &App) -> usize {
    cx.try_global::<Registry>().map_or(0, |registry| {
        registry.table.entries.iter().map(Vec::len).sum()
    })
}

fn dock_panel_count(cx: &App) -> usize {
    cx.try_global::<Registry>().map_or(0, |registry| {
        registry.table.panels.iter().map(Vec::len).sum()
    })
}

fn capped() -> SlotHandle {
    log::warn!(target: "ardia_ui::chrome_slots", "chrome slot registrations are full; ignoring a registration");
    ardia_telemetry::counts::count("chrome_slots_capped");
    SlotHandle { id: 0 }
}

pub fn register(contribution: Contribution, cx: &mut App) -> SlotHandle {
    if !valid_owner(&contribution.owner) {
        return refused(Refusal::Owner);
    }
    if contribution_count(cx) >= MAX_SLOT_CONTRIBUTIONS {
        return capped();
    }
    let id = next_id(cx);
    edit(cx, |table| {
        let index = contribution.slot.index();
        let entries = &mut table.entries[index];
        entries.push(Entry { id, contribution });
        entries.sort_by(ranks_before);
        table.revisions[index] += 1;
    });
    SlotHandle { id }
}

pub fn register_dock_panel(edge: DockEdge, panel: DockPanel, cx: &mut App) -> SlotHandle {
    if let Err(why) = check_panel(&panel) {
        return refused(why);
    }
    let (foreign, replaces) = cx
        .try_global::<Registry>()
        .map_or((false, false), |registry| {
            registry
                .table
                .panels
                .iter()
                .flatten()
                .filter(|entry| entry.panel.id == panel.id)
                .fold((false, false), |(foreign, replaces), entry| {
                    let own = entry.panel.owner == panel.owner;
                    (foreign || !own, replaces || own)
                })
        });
    if foreign {
        return capped();
    }
    if !replaces && dock_panel_count(cx) >= MAX_DOCK_PANEL_REGISTRATIONS {
        return capped();
    }
    let id = next_id(cx);
    edit(cx, |table| {
        for known in DockEdge::ALL {
            let panels = &mut table.panels[edge_index(known)];
            let before = panels.len();
            panels
                .retain(|entry| !(entry.panel.id == panel.id && entry.panel.owner == panel.owner));
            if panels.len() != before {
                table.revisions[SlotId::dock(known).index()] += 1;
            }
        }
        table.panels[edge_index(edge)].push(PanelEntry { id, panel });
        table.revisions[SlotId::dock(edge).index()] += 1;
    });
    SlotHandle { id }
}

pub fn set_muted(slot: SlotId, muted: bool, cx: &mut App) -> bool {
    edit(cx, |table| {
        let index = slot.index();
        let changed = table.muted[index] != muted;
        table.muted[index] = muted;
        if changed {
            table.revisions[index] += 1;
        }
        changed
    })
}

pub fn recover(cx: &mut App) -> bool {
    let busy = cx
        .try_global::<Registry>()
        .is_some_and(|registry| SlotId::ALL.iter().any(|slot| registry.table.active(*slot)));
    if !busy && !crate::plugins::hooks::active(cx) {
        return false;
    }
    latch(cx);
    ardia_telemetry::counts::count("chrome_slots_recovered");
    tell_safe_mode(true, cx);
    true
}

pub type SafeModeObserver = Rc<dyn Fn(bool, &mut App)>;

#[derive(Default)]
struct SafeModeHook {
    observer: Option<SafeModeObserver>,
}

impl Global for SafeModeHook {}

pub fn observe_safe_mode(observer: SafeModeObserver, cx: &mut App) {
    cx.default_global::<SafeModeHook>().observer = Some(observer);
}

fn tell_safe_mode(on: bool, cx: &mut App) {
    let observer = cx
        .try_global::<SafeModeHook>()
        .and_then(|hook| hook.observer.clone());
    if let Some(observer) = observer {
        observer(on, cx);
    }
}

fn latch(cx: &mut App) {
    inspection::reset(cx);
    edit(cx, SlotTable::latch);
    crate::keybindings::plugins::cancel_pending(None, cx);
}

fn unlatch(cx: &mut App) -> bool {
    let muted = cx.try_global::<Registry>().is_some_and(|registry| {
        registry.table.latched || registry.table.muted.iter().any(|muted| *muted)
    });
    if !muted {
        return false;
    }
    edit(cx, |table| {
        table.latched = false;
        table.muted = [false; SLOT_COUNT];
        for revision in table.revisions.iter_mut() {
            *revision += 1;
        }
    });
    true
}

pub fn enter_safe_mode(cx: &mut App) -> bool {
    if is_latched(cx) {
        return false;
    }
    latch(cx);
    ardia_telemetry::counts::count("chrome_slots_safe_mode_latched");
    tell_safe_mode(true, cx);
    true
}

pub fn exit_safe_mode(cx: &mut App) -> bool {
    if !unlatch(cx) {
        return false;
    }
    tell_safe_mode(false, cx);
    true
}

pub fn acknowledge_safe_mode(on: bool, cx: &mut App) -> bool {
    if !on {
        return unlatch(cx);
    }
    if is_latched(cx) {
        return false;
    }
    latch(cx);
    true
}

pub fn is_latched(cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|registry| registry.table.latched)
}

pub fn latched() -> bool {
    with_table(|table| table.latched).unwrap_or(false)
}

fn owning_slot(table: &SlotTable, id: u64) -> Option<SlotId> {
    SlotId::ALL
        .iter()
        .copied()
        .find(|slot| {
            table.entries[slot.index()]
                .iter()
                .any(|entry| entry.id == id)
        })
        .or_else(|| {
            DockEdge::ALL
                .into_iter()
                .find(|edge| {
                    table.panels[edge_index(*edge)]
                        .iter()
                        .any(|entry| entry.id == id)
                })
                .map(SlotId::dock)
        })
}

pub fn set_contribution_muted(id: u64, muted: bool, cx: &mut App) -> bool {
    let known = cx
        .try_global::<Registry>()
        .and_then(|registry| owning_slot(&registry.table, id));
    let Some(slot) = known else {
        return false;
    };
    edit(cx, |table| {
        let at = table.silenced.iter().position(|silenced| *silenced == id);
        match (muted, at) {
            (true, None) => table.silenced.push(id),
            (false, Some(at)) => {
                table.silenced.swap_remove(at);
            }
            _ => return false,
        }
        table.revisions[slot.index()] += 1;
        true
    })
}

pub fn contribution_muted(id: u64, cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|registry| registry.table.silenced.contains(&id))
}

pub fn set_highlight(id: Option<u64>, cx: &mut App) -> bool {
    let current = cx
        .try_global::<Registry>()
        .and_then(|registry| registry.table.highlight);
    if current == id {
        return false;
    }
    edit(cx, |table| {
        let slots: Vec<SlotId> = [current, id]
            .into_iter()
            .flatten()
            .filter_map(|id| owning_slot(table, id))
            .collect();
        table.highlight = id;
        for slot in slots {
            table.revisions[slot.index()] += 1;
        }
    });
    true
}

pub fn highlighted() -> Option<u64> {
    with_table(|table| table.highlight).flatten()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelInfo {
    pub id: u64,
    pub panel: SharedString,
    pub title: SharedString,
    pub owner: SharedString,
    pub edge: DockEdge,
    pub silenced: bool,
}

pub fn dock_panels(cx: &App) -> Vec<PanelInfo> {
    let Some(registry) = cx.try_global::<Registry>() else {
        return Vec::new();
    };
    let table = &registry.table;
    DockEdge::ALL
        .into_iter()
        .flat_map(|edge| {
            table.panels[edge_index(edge)]
                .iter()
                .map(move |entry| PanelInfo {
                    id: entry.id,
                    panel: entry.panel.id.clone(),
                    title: entry.panel.title.clone(),
                    owner: entry.panel.owner.clone(),
                    edge,
                    silenced: table.silenced.contains(&entry.id),
                })
        })
        .collect()
}

pub fn is_muted(slot: SlotId, cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|registry| registry.table.muted[slot.index()])
}

fn info(entry: &Entry, shadowed: bool, silenced: bool) -> ContributionInfo {
    ContributionInfo {
        id: entry.id,
        owner: entry.contribution.owner.clone(),
        slot: entry.contribution.slot,
        mode: entry.contribution.mode,
        priority: entry.contribution.priority,
        shadowed,
        silenced,
    }
}

#[path = "chrome_slot_conflicts.rs"]
mod resolution;
pub use resolution::{conflicts, contributions, inline_count};

pub fn sync_thread(cx: &App) {
    let current = cx
        .try_global::<Registry>()
        .map(|registry| Rc::clone(&registry.table));
    THREAD_TABLE.with_borrow_mut(|thread| {
        let same = match (&*thread, &current) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            *thread = current;
        }
    });
}

fn with_table<R>(read: impl FnOnce(&SlotTable) -> R) -> Option<R> {
    THREAD_TABLE.with_borrow(|thread| thread.as_deref().map(read))
}

pub fn any() -> bool {
    inspection::is_open()
        || with_table(|table| {
            table.entries.iter().any(|entries| !entries.is_empty())
                || table.panels.iter().any(|panels| !panels.is_empty())
        })
        .unwrap_or(false)
}

pub fn active(slot: SlotId) -> bool {
    with_table(|table| table.active(slot)).unwrap_or(false)
}

pub fn contributed(slot: SlotId) -> bool {
    with_table(|table| table.contributed(slot)).unwrap_or(false)
}

pub fn contributed_in(slot: SlotId, private: bool) -> bool {
    with_table(|table| table.contributed(slot) && (!private || table.private_entries(slot)))
        .unwrap_or(false)
}

pub fn shown_in(slot: SlotId, window: &str) -> bool {
    visible(slot, window, |_| true)
}

pub fn shown_for(slot: SlotId, window: &str, key: Option<&str>) -> bool {
    visible(slot, window, |entry| entry.contribution.matches(key))
}

fn visible(slot: SlotId, window: &str, matches: impl Fn(&Entry) -> bool) -> bool {
    let private = private_window(window);
    with_table(|table| {
        table.active(slot)
            && table.entries[slot.index()].iter().any(|entry| {
                table.heard(entry.id)
                    && matches(entry)
                    && (!private || table.allows_private(&entry.contribution.owner))
            })
    })
    .unwrap_or(false)
}

pub fn private_allowed(owner: &str) -> bool {
    with_table(|table| {
        table
            .private_owners
            .iter()
            .any(|kept| kept.as_ref() == owner)
    })
    .unwrap_or(false)
}

pub fn replaced(slot: SlotId) -> bool {
    with_table(|table| table.replacer(slot).is_some()).unwrap_or(false)
}

pub fn muted(slot: SlotId) -> bool {
    with_table(|table| table.muted[slot.index()]).unwrap_or(false)
}

pub fn revision(slot: SlotId) -> u64 {
    with_table(|table| table.revisions[slot.index()]).unwrap_or(0)
}

pub fn has_dock_panels() -> bool {
    with_table(SlotTable::any_panel).unwrap_or(false)
}

pub fn shown_dock_panels(docks: &ardia_state::docks::Docks) -> Vec<(DockEdge, DockPanel)> {
    shown_dock_panels_in(docks, false)
}

pub fn shown_dock_panels_in(
    docks: &ardia_state::docks::Docks,
    private: bool,
) -> Vec<(DockEdge, DockPanel)> {
    shown_dock_handles_in(docks, private)
        .into_iter()
        .map(|(edge, _, panel)| (edge, panel))
        .collect()
}

pub fn shown_dock_handles_in(
    docks: &ardia_state::docks::Docks,
    private: bool,
) -> Vec<(DockEdge, u64, DockPanel)> {
    with_table(|table| {
        DockEdge::ALL
            .into_iter()
            .flat_map(|home| {
                table.panels[edge_index(home)]
                    .iter()
                    .map(move |entry| (home, entry))
            })
            .filter(|(_, entry)| table.heard(entry.id))
            .filter(|(_, entry)| !private || table.allows_private(&entry.panel.owner))
            .filter(|(_, entry)| !docks.is_removed(&entry.panel.id))
            .map(|(home, entry)| (docks.edge_of(&entry.panel.id).unwrap_or(home), entry))
            .filter(|(edge, _)| !table.muted[SlotId::dock(*edge).index()])
            .map(|(edge, entry)| (edge, entry.id, entry.panel.clone()))
            .collect()
    })
    .unwrap_or_default()
}

pub fn highlight_outline() -> gpui::Hsla {
    crate::primitives::theme_bridge::hsla(ardia_theme::tokens::DARK.form_accent)
}

pub(crate) fn outlined(id: u64, fills: bool, element: AnyElement) -> AnyElement {
    let selector = format!("slot-highlight:{id}");
    let frame = div().relative();
    let frame = if fills { frame.size_full() } else { frame };
    frame
        .child(element)
        .child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .absolute()
                .inset_0()
                .border_2()
                .border_color(highlight_outline()),
        )
        .into_any_element()
}

fn guarded(owner: &SharedString, render: impl FnOnce() -> AnyElement) -> AnyElement {
    match catch_unwind(AssertUnwindSafe(render)) {
        Ok(element) => element,
        Err(_) => {
            log::error!(target: "ardia_ui::chrome_slots", "a {owner} slot contribution panicked while rendering");
            ardia_telemetry::counts::count("chrome_slot_contribution_panics");
            div().into_any_element()
        }
    }
}

pub fn compose(
    slot: SlotId,
    window: &str,
    key: Option<&str>,
    default: impl FnOnce() -> AnyElement,
) -> AnyElement {
    compose_covered(slot, window, key, default, None)
}

pub type Cover<'a> = &'a dyn Fn(AnyElement) -> AnyElement;

pub fn compose_covered(
    slot: SlotId,
    window: &str,
    key: Option<&str>,
    default: impl FnOnce() -> AnyElement,
    cover: Option<Cover<'_>>,
) -> AnyElement {
    inspection::track(
        slot,
        window,
        key,
        compose_inner(slot, window, key, default, cover),
    )
}

fn compose_inner(
    slot: SlotId,
    window: &str,
    key: Option<&str>,
    default: impl FnOnce() -> AnyElement,
    cover: Option<Cover<'_>>,
) -> AnyElement {
    let table = THREAD_TABLE.with_borrow(|thread| {
        thread
            .as_ref()
            .filter(|table| table.active(slot))
            .map(Rc::clone)
    });
    let Some(table) = table else {
        return default();
    };
    let private = private_window(window);
    if private && !table.private_entries(slot) {
        return default();
    }
    let context = SlotContext { slot, window, key };
    let entries: Vec<&Entry> = table.entries[slot.index()]
        .iter()
        .filter(|entry| table.heard(entry.id) && entry.contribution.matches(key))
        .filter(|entry| !private || table.allows_private(&entry.contribution.owner))
        .collect();
    let lit = table.highlight;
    let covered = |element: AnyElement| match cover {
        Some(cover) => cover(element),
        None => element,
    };
    let rendered = |entry: &Entry, fills: bool, render: &dyn Fn() -> AnyElement| {
        let element = guarded(&entry.contribution.owner, render);
        if lit == Some(entry.id) {
            outlined(entry.id, fills, element)
        } else {
            element
        }
    };
    let replacer = entries
        .iter()
        .copied()
        .find(|entry| entry.contribution.mode == Composition::Replace);
    let mut base = match replacer {
        Some(entry) => {
            let inner = RefCell::new(Some(default()));
            covered(rendered(entry, true, &|| {
                (entry.contribution.render)(&context, inner.borrow_mut().take())
            }))
        }
        None => default(),
    };
    for entry in entries
        .iter()
        .rev()
        .copied()
        .filter(|entry| entry.contribution.mode == Composition::Wrap)
    {
        let inner = RefCell::new(Some(base));
        base = covered(rendered(entry, true, &|| {
            (entry.contribution.render)(&context, inner.borrow_mut().take())
        }));
    }
    let mut before = entries
        .iter()
        .copied()
        .filter(|entry| entry.contribution.mode == Composition::Prepend)
        .peekable();
    let mut after = entries
        .iter()
        .copied()
        .filter(|entry| entry.contribution.mode == Composition::Append)
        .peekable();
    if before.peek().is_none() && after.peek().is_none() {
        return base;
    }
    let render = |entry: &Entry| {
        covered(rendered(entry, slot.layered(), &|| {
            (entry.contribution.render)(&context, None)
        }))
    };
    if slot.layered() {
        let layer =
            |element: AnyElement| div().absolute().inset_0().child(element).into_any_element();
        return div()
            .relative()
            .size_full()
            .children(before.map(render).map(layer))
            .child(layer(base))
            .children(after.map(render).map(layer))
            .into_any_element();
    }
    layout::inline(slot, before.map(render), base, after.map(render))
}

#[derive(Default)]
struct PortalFrame {
    inner: Option<AnyElement>,
    named: Vec<(SharedString, AnyElement)>,
}

pub struct Portal {
    frame: Option<PortalFrame>,
    child: AnyElement,
    failed: Option<Rc<Cell<bool>>>,
    broken: bool,
}

struct PortalScope {
    depth: usize,
    open: bool,
}

impl PortalScope {
    fn open(frame: PortalFrame) -> PortalScope {
        let depth = PORTALS.with_borrow_mut(|portals| {
            let depth = portals.len();
            portals.push(frame);
            depth
        });
        PortalScope { depth, open: true }
    }

    fn close(mut self) -> Option<PortalFrame> {
        self.open = false;
        let mut left = PORTALS.with_borrow_mut(|portals| {
            let depth = self.depth.min(portals.len());
            portals.split_off(depth)
        });
        (!left.is_empty()).then(|| left.swap_remove(0))
    }
}

impl Drop for PortalScope {
    fn drop(&mut self) {
        if self.open {
            let left = PORTALS.with_borrow_mut(|portals| {
                let depth = self.depth.min(portals.len());
                portals.split_off(depth)
            });
            drop(left);
        }
    }
}

pub fn portal_depth() -> usize {
    PORTALS.with_borrow(Vec::len)
}

impl Portal {
    pub fn new(child: impl IntoElement) -> Self {
        Portal {
            frame: Some(PortalFrame::default()),
            child: child.into_any_element(),
            failed: Some(Rc::new(Cell::new(false))),
            broken: false,
        }
    }

    pub fn inner(mut self, inner: Option<AnyElement>) -> Self {
        if let Some(frame) = self.frame.as_mut() {
            frame.inner = inner;
        }
        self
    }

    pub fn named(mut self, name: impl Into<SharedString>, element: impl IntoElement) -> Self {
        if let Some(frame) = self.frame.as_mut() {
            frame.named.push((name.into(), element.into_any_element()));
        }
        self
    }

    fn failing(mut self, failed: Rc<Cell<bool>>) -> Self {
        self.failed = Some(failed);
        self
    }

    fn note_panic(&self, phase: &str) {
        log::error!(target: "ardia_ui::chrome_slots", "a slot view panicked during {phase}");
        ardia_telemetry::counts::count("chrome_slot_panics");
        if let Some(failed) = self.failed.as_ref() {
            failed.set(true);
        }
    }
}

impl Element for Portal {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::CaughtPrepaintToken>;

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let scope = PortalScope::open(self.frame.take().unwrap_or_default());
        let child = &mut self.child;
        let laid = window.catch_panic(cx, |window, cx| child.request_layout(window, cx));
        let left = scope.close();
        if let Some(layout) = laid {
            return (layout, ());
        }
        self.note_panic("layout");
        self.child = left
            .and_then(|frame| frame.inner)
            .unwrap_or_else(|| div().into_any_element());
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let child = &mut self.child;
        let guard = Some(
            self.failed
                .clone()
                .unwrap_or_else(|| Rc::new(Cell::new(false))),
        );
        match window.catch_prepaint_guarded(guard, cx, |window, cx| child.prepaint(window, cx)) {
            Some((_, token)) => token,
            None => {
                self.broken = true;
                self.note_panic("prepaint");
                None
            }
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.broken {
            return;
        }
        let child = &mut self.child;
        let token = prepaint.take();
        if window
            .catch_paint(token, cx, |window, cx| child.paint(window, cx))
            .is_none()
        {
            self.broken = true;
            self.note_panic("paint");
        }
    }
}

fn take_from_portal(name: Option<&str>) -> Option<AnyElement> {
    PORTALS.with_borrow_mut(|portals| match name {
        None => portals.last_mut().and_then(|frame| frame.inner.take()),
        Some(name) => portals.iter_mut().rev().find_map(|frame| {
            let at = frame
                .named
                .iter()
                .position(|(slot, _)| slot.as_ref() == name)?;
            Some(frame.named.swap_remove(at).1)
        }),
    })
}

pub struct NativeSlot {
    name: Option<SharedString>,
    child: Option<AnyElement>,
    style: Option<gpui::StyleRefinement>,
}

pub fn native_slot(name: Option<SharedString>) -> NativeSlot {
    NativeSlot {
        name,
        child: None,
        style: None,
    }
}

impl NativeSlot {
    pub fn styled(mut self, style: gpui::StyleRefinement) -> Self {
        self.style = Some(style);
        self
    }
}

impl Element for NativeSlot {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let found = take_from_portal(self.name.as_deref());
        if found.is_none() {
            ardia_telemetry::counts::count("chrome_native_slots_left_empty");
        }
        let mut container = div().relative().flex().flex_col();
        if let Some(style) = self.style.take() {
            *container.style() = style;
        } else {
            container = container.size_full();
        }
        let mut element = container.children(found).into_any_element();
        let layout = element.request_layout(window, cx);
        self.child = Some(element);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(child) = self.child.as_mut() {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            child.paint(window, cx);
        }
    }
}

struct Tracked {
    child: AnyElement,
    mounted: Rc<Cell<bool>>,
}

pub fn tracked(child: AnyElement, mounted: Rc<Cell<bool>>) -> AnyElement {
    Tracked { child, mounted }.into_any_element()
}

impl Element for Tracked {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.mounted.set(true);
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

pub fn view_contribution(
    owner: impl Into<SharedString>,
    slot: SlotId,
    mode: Composition,
    view: AnyView,
) -> Contribution {
    let failed = Rc::new(Cell::new(false));
    Contribution::new(owner, slot, mode, move |_, inner| {
        if failed.get() {
            return inner.unwrap_or_else(|| div().into_any_element());
        }
        Portal::new(view.clone())
            .inner(inner)
            .failing(Rc::clone(&failed))
            .into_any_element()
    })
}

#[path = "chrome_slots_window_views.rs"]
mod window_views;

pub use window_views::{MAX_WINDOW_VIEWS, MakeWindowView, window_view_contribution};

pub fn forget_window_views(window: &str) -> usize {
    window_views::forget_window(window)
}

pub fn kept_window_views(window: &str) -> Vec<(&'static str, usize)> {
    window_views::kept_for(window)
}

#[cfg(test)]
#[path = "chrome_slots_latch_tests.rs"]
mod latch_tests;

#[cfg(test)]
#[path = "chrome_slots_safe_mode_tests.rs"]
mod safe_mode_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, InteractiveElement, TestAppContext};

    fn label(text: &'static str) -> impl Fn(&SlotContext<'_>, Option<AnyElement>) -> AnyElement {
        move |_, inner| {
            div()
                .debug_selector(move || text.to_owned())
                .children(inner)
                .into_any_element()
        }
    }

    #[test]
    fn every_slot_name_round_trips_and_is_unique() {
        let mut names: Vec<&str> = SlotId::ALL.iter().map(|slot| slot.as_str()).collect();
        for slot in SlotId::ALL {
            assert_eq!(SlotId::parse(slot.as_str()), Some(*slot));
            assert_eq!(SlotId::ALL[slot.index()], *slot);
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), SlotId::ALL.len());
        assert_eq!(SlotId::parse("sidebar.nope"), None);
    }

    #[gpui::test]
    fn an_untouched_slot_returns_the_default_without_reading_contributions(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            sync_thread(cx);
            assert!(!active(SlotId::SidebarTabRow));
            assert_eq!(revision(SlotId::SidebarTabRow), 0);
            let mut built = false;
            let _ = compose(SlotId::SidebarTabRow, "w", None, || {
                built = true;
                div().into_any_element()
            });
            assert!(built);
        });
    }

    #[gpui::test]
    fn replace_conflicts_pick_the_highest_priority_then_the_earliest(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let first = register(
                Contribution::new("a", SlotId::ToolbarRoot, Composition::Replace, label("a")),
                cx,
            );
            let second = register(
                Contribution::new("b", SlotId::ToolbarRoot, Composition::Replace, label("b")),
                cx,
            );
            let third = register(
                Contribution::new("c", SlotId::ToolbarRoot, Composition::Replace, label("c"))
                    .priority(5),
                cx,
            );
            let found = conflicts(cx);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].winner.owner.as_ref(), "c");
            let shadowed: Vec<&str> = found[0].shadowed.iter().map(|c| c.owner.as_ref()).collect();
            assert_eq!(shadowed, vec!["a", "b"]);
            assert!(third.dispose(cx));
            assert_eq!(conflicts(cx)[0].winner.owner.as_ref(), "a");
            assert!(first.dispose(cx));
            assert!(conflicts(cx).is_empty());
            assert!(replaced(SlotId::ToolbarRoot));
            assert!(set_muted(SlotId::ToolbarRoot, true, cx));
            assert!(!replaced(SlotId::ToolbarRoot));
            assert!(contributions(SlotId::ToolbarRoot, cx)[0].shadowed);
            assert!(set_muted(SlotId::ToolbarRoot, false, cx));
            assert!(second.dispose(cx));
            assert!(!active(SlotId::ToolbarRoot));
            assert!(revision(SlotId::ToolbarRoot) > 0);
        });
    }

    #[gpui::test]
    fn safe_mode_mutes_dock_panels_with_no_other_slot_override(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let view = cx.new(|_| Blank).into();
            let handle = register_dock_panel(
                DockEdge::Left,
                DockPanel {
                    id: "files".into(),
                    title: "Files".into(),
                    owner: "p".into(),
                    view,
                },
                cx,
            );
            assert!(
                SlotId::ALL
                    .iter()
                    .all(|slot| contributions(*slot, cx).is_empty())
            );
            let docks = ardia_state::docks::Docks::default();
            assert!(has_dock_panels() && active(SlotId::DockLeft) && recoverable());
            assert!(recover(cx));
            assert!(is_muted(SlotId::DockLeft, cx));
            assert!(shown_dock_panels(&docks).is_empty());
            assert!(!recoverable());
            assert!(set_muted(SlotId::DockLeft, false, cx));
            assert_eq!(shown_dock_panels(&docks).len(), 1);
            assert!(recoverable());
            assert!(handle.dispose(cx));
            assert!(!active(SlotId::DockLeft));
        });
    }

    fn panel(id: &'static str, cx: &mut App) -> DockPanel {
        DockPanel {
            id: id.into(),
            title: id.into(),
            owner: "p".into(),
            view: cx.new(|_| Blank).into(),
        }
    }

    #[gpui::test]
    fn a_panel_id_is_registered_on_one_edge_only(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let first = register_dock_panel(DockEdge::Left, panel("files", cx), cx);
            let second = register_dock_panel(DockEdge::Bottom, panel("files", cx), cx);
            let docks = ardia_state::docks::Docks::default();
            let shown = shown_dock_panels(&docks);
            assert_eq!(shown.len(), 1, "one saved placement resolves to one panel");
            assert_eq!(shown[0].0, DockEdge::Bottom);
            assert!(!first.dispose(cx), "the newer registration replaced it");
            assert!(second.dispose(cx));
            assert!(!has_dock_panels());
        });
    }

    #[gpui::test]
    fn dock_mutes_follow_where_a_panel_was_moved_not_where_it_registered(cx: &mut TestAppContext) {
        use ardia_state::docks::{DockOp, Docks};
        cx.update(|cx| {
            let handle = register_dock_panel(DockEdge::Right, panel("chat", cx), cx);
            let mut docks = Docks::default();
            docks.apply(DockOp::MovePanel {
                panel: "chat".into(),
                edge: DockEdge::Bottom,
                index: 0,
            });
            assert!(set_muted(SlotId::DockRight, true, cx));
            assert_eq!(
                shown_dock_panels(&docks)
                    .iter()
                    .map(|(edge, panel)| (*edge, panel.id.to_string()))
                    .collect::<Vec<_>>(),
                vec![(DockEdge::Bottom, "chat".to_owned())],
                "muting the home edge leaves a panel moved elsewhere alone"
            );
            assert!(set_muted(SlotId::DockRight, false, cx));
            assert!(recover(cx));
            for edge in DockEdge::ALL {
                assert!(is_muted(SlotId::dock(edge), cx), "{edge:?} is muted");
            }
            assert!(shown_dock_panels(&docks).is_empty());
            assert!(set_muted(SlotId::DockBottom, false, cx));
            assert_eq!(
                shown_dock_panels(&docks).len(),
                1,
                "unmuting the edge it moved to brings it back"
            );
            assert!(shown_dock_panels(&Docks::default()).is_empty());
            for edge in DockEdge::ALL {
                set_muted(SlotId::dock(edge), false, cx);
            }
            assert!(handle.dispose(cx));
        });
    }

    #[gpui::test]
    fn safe_mode_mutes_every_dock_edge_when_only_one_dock_slot_has_a_contribution(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let handle = register(
                Contribution::new("p", SlotId::DockLeft, Composition::Append, label("left")),
                cx,
            );
            assert!(recover(cx));
            for edge in DockEdge::ALL {
                assert!(is_muted(SlotId::dock(edge), cx), "{edge:?} is muted");
            }
            let late = register_dock_panel(DockEdge::Right, panel("late", cx), cx);
            assert!(!active(SlotId::DockRight));
            assert!(shown_dock_panels(&ardia_state::docks::Docks::default()).is_empty());
            assert!(late.dispose(cx));
            assert!(handle.dispose(cx));
        });
    }

    #[gpui::test]
    fn registrations_stop_at_the_cap_and_return_an_inert_handle(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut handles: Vec<SlotHandle> = (0..MAX_SLOT_CONTRIBUTIONS)
                .map(|_| {
                    register(
                        Contribution::new(
                            "loop",
                            SlotId::SidebarFooter,
                            Composition::Append,
                            label("x"),
                        ),
                        cx,
                    )
                })
                .collect();
            assert!(handles.iter().all(|handle| handle.id() != 0));
            let over = register(
                Contribution::new(
                    "loop",
                    SlotId::SidebarHeader,
                    Composition::Append,
                    label("x"),
                ),
                cx,
            );
            assert_eq!(over.id(), 0);
            assert!(!active(SlotId::SidebarHeader));
            assert!(!over.dispose(cx));
            assert_eq!(contribution_count(cx), MAX_SLOT_CONTRIBUTIONS);

            let mut panels: Vec<SlotHandle> = (0..MAX_DOCK_PANEL_REGISTRATIONS)
                .map(|index| {
                    let mut entry = panel("p", cx);
                    entry.id = format!("panel-{index}").into();
                    register_dock_panel(DockEdge::Left, entry, cx)
                })
                .collect();
            assert!(panels.iter().all(|handle| handle.id() != 0));
            let extra = register_dock_panel(DockEdge::Left, panel("extra", cx), cx);
            assert_eq!(extra.id(), 0);
            let mut again = panel("p", cx);
            again.id = "panel-0".into();
            let replaced = register_dock_panel(DockEdge::Right, again, cx);
            assert_ne!(
                replaced.id(),
                0,
                "re-registering a known id is not a new panel"
            );
            let mut foreign = panel("panel-0", cx);
            foreign.owner = "other-owner".into();
            let refused = register_dock_panel(DockEdge::Left, foreign, cx);
            assert_eq!(
                refused.id(),
                0,
                "another owner must not replace an existing dock panel by reusing its id"
            );
            assert_eq!(dock_panel_count(cx), MAX_DOCK_PANEL_REGISTRATIONS);

            panels.push(replaced);
            for handle in panels.drain(..).chain(handles.drain(..)) {
                handle.dispose(cx);
            }
            assert_eq!(contribution_count(cx), 0);
            assert_eq!(dock_panel_count(cx), 0);
        });
    }

    #[gpui::test]
    fn plugin_registrations_need_their_grants(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let root =
                || Contribution::new("p", SlotId::WindowRoot, Composition::Replace, label("root"));
            assert_eq!(
                register_checked(root(), SlotPolicy::default(), cx).unwrap_err(),
                Refusal::WindowRoot
            );
            assert_eq!(
                register_checked(
                    root(),
                    SlotPolicy {
                        window_root: true,
                        ..SlotPolicy::default()
                    },
                    cx
                )
                .unwrap_err(),
                Refusal::Overrides,
                "replacing the root also needs UI overrides"
            );
            let overlay =
                Contribution::new("p", SlotId::WindowRoot, Composition::Append, label("hud"));
            assert_eq!(
                register_checked(overlay, SlotPolicy::default(), cx).unwrap_err(),
                Refusal::WindowRoot,
                "even an overlay on window.root needs the grant"
            );
            let wrap = Contribution::new("p", SlotId::ToolbarRoot, Composition::Wrap, label("w"));
            assert_eq!(
                register_checked(wrap, SlotPolicy::default(), cx).unwrap_err(),
                Refusal::Overrides
            );
            let granted = register_checked(
                root(),
                SlotPolicy {
                    window_root: true,
                    ui_overrides: true,
                },
                cx,
            )
            .expect("both grants let it replace the root");
            assert!(replaced(SlotId::WindowRoot));
            let append =
                Contribution::new("p", SlotId::SidebarFooter, Composition::Append, label("a"));
            let plain = register_checked(append, SlotPolicy::default(), cx).unwrap();
            assert_eq!(owner_registrations("p", cx), 2);
            assert!(granted.dispose(cx));
            assert!(plain.dispose(cx));
            assert_eq!(owner_registrations("p", cx), 0);
        });
    }

    #[gpui::test]
    fn owners_panel_ids_and_titles_are_validated_at_registration(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let long = "o".repeat(MAX_OWNER_BYTES + 1);
            let too_long =
                Contribution::new(long, SlotId::SidebarFooter, Composition::Append, label("x"));
            assert_eq!(register(too_long, cx).id(), 0);
            let empty =
                Contribution::new("", SlotId::SidebarFooter, Composition::Append, label("x"));
            assert_eq!(
                register_checked(empty, SlotPolicy::default(), cx).unwrap_err(),
                Refusal::Owner
            );
            let mut spaced = panel("has space", cx);
            assert_eq!(
                register_dock_panel(DockEdge::Left, spaced.clone(), cx).id(),
                0
            );
            spaced.id = "x".repeat(200).into();
            assert_eq!(
                register_dock_panel_checked(DockEdge::Left, spaced, cx).unwrap_err(),
                Refusal::PanelId
            );
            let mut titled = panel("ok", cx);
            titled.title = "t".repeat(MAX_PANEL_TITLE_BYTES + 1).into();
            assert_eq!(
                register_dock_panel_checked(DockEdge::Left, titled.clone(), cx).unwrap_err(),
                Refusal::PanelTitle
            );
            titled.title = "Bad\ntitle".into();
            assert_eq!(
                register_dock_panel_checked(DockEdge::Left, titled.clone(), cx).unwrap_err(),
                Refusal::PanelTitle
            );
            titled.title = "Fine".into();
            titled.owner = "o".repeat(MAX_OWNER_BYTES + 1).into();
            assert_eq!(
                register_dock_panel_checked(DockEdge::Left, titled, cx).unwrap_err(),
                Refusal::Owner
            );
            assert!(!has_dock_panels());
        });
    }

    #[gpui::test]
    fn private_windows_show_only_owners_the_user_allowed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let rendered = Rc::new(Cell::new(0));
            let counter = Rc::clone(&rendered);
            let handle = register(
                Contribution::new(
                    "p",
                    SlotId::SidebarFooter,
                    Composition::Append,
                    move |_, _| {
                        counter.set(counter.get() + 1);
                        div().into_any_element()
                    },
                ),
                cx,
            );
            let shown = |window: &str| {
                let before = rendered.get();
                let _ = compose(SlotId::SidebarFooter, window, None, || {
                    div().into_any_element()
                });
                rendered.get() > before
            };
            note_private_window("private-w", true);
            assert!(shown("normal-w"));
            assert!(
                !shown("private-w"),
                "private windows hide plugin chrome by default"
            );
            assert!(allow_private_windows("p", true, cx));
            assert!(
                shown("private-w"),
                "the user turned Private Windows on for this plugin"
            );
            assert!(allow_private_windows("p", false, cx));
            assert!(!shown("private-w"));
            note_private_window("private-w", false);
            assert!(handle.dispose(cx));
        });
    }

    #[gpui::test]
    fn private_windows_dock_only_panels_whose_owner_has_the_grant(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let granted = register_dock_panel(
                DockEdge::Right,
                DockPanel {
                    id: "granted.chat".into(),
                    title: "Chat".into(),
                    owner: "plugin:granted".into(),
                    view: cx.new(|_| Blank).into(),
                },
                cx,
            );
            let withheld = register_dock_panel(
                DockEdge::Left,
                DockPanel {
                    id: "withheld.files".into(),
                    title: "Files".into(),
                    owner: "plugin:withheld".into(),
                    view: cx.new(|_| Blank).into(),
                },
                cx,
            );
            let docks = ardia_state::docks::Docks::default();
            let ids = |private: bool| -> Vec<String> {
                shown_dock_panels_in(&docks, private)
                    .into_iter()
                    .map(|(_, panel)| panel.id.to_string())
                    .collect()
            };
            assert_eq!(ids(false).len(), 2, "normal windows show every panel");
            assert!(
                ids(true).is_empty(),
                "no grant, no panel in a private window"
            );
            assert!(!private_allowed("plugin:granted"));
            assert!(allow_private_windows("plugin:granted", true, cx));
            assert!(private_allowed("plugin:granted"));
            assert!(!private_allowed("plugin:withheld"));
            assert_eq!(ids(true), vec!["granted.chat".to_owned()]);
            assert_eq!(ids(false).len(), 2);
            assert!(allow_private_windows("plugin:granted", false, cx));
            assert!(ids(true).is_empty());
            assert!(granted.dispose(cx));
            assert!(withheld.dispose(cx));
        });
    }

    struct Blank;

    impl gpui::Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn a_panicking_contribution_renders_empty_instead_of_unwinding(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let handle = register(
                Contribution::new("bad", SlotId::SidebarFooter, Composition::Append, |_, _| {
                    panic!("plugin bug")
                }),
                cx,
            );
            let _ = compose(SlotId::SidebarFooter, "w", None, || {
                div().into_any_element()
            });
            assert!(handle.dispose(cx));
        });
    }
}
