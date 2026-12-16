use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use ardia_app::little_handoff::{CLOSE_RETURN_SECONDS, Closed, Returns};
use ardia_app::meadow::COVER_LEVEL;
use ardia_app::shell::{FLOATING_WINDOW_LEVEL, ShownWindow, floats_over_the_app};
use ardia_app::window_frames::{aux_frame_key, aux_keeps_saved_size, records_last_frame};
use ardia_app::window_roles::{STANDARD_SUBROLE, WindowRole, browser_role, utility_role};
use ardia_state::WindowId;
use ardia_state::windows::WindowKind;
use ardia_ui::host::UtilityWindowKind;
use proptest::prelude::*;

const NORMAL_WINDOW_LEVEL: isize = 0;
const PROMOTED_UTILITY_LEVEL: isize = FLOATING_WINDOW_LEVEL + 1;
const INTRO_COVER_LEVEL: isize = COVER_LEVEL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverlayKind {
    ContextMenu,
    NativeMenu,
    Popover,
    ClosePrompt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowFocusOwner {
    Page(u32),
    ChromeWindowRoot,
    Overlay(OverlayKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusedWindow {
    Browser(u32),
    Utility(UtilityWindowKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Visibility {
    Visible,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opacity {
    Opaque,
    Transparent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Occlusion {
    Clear,
    Covered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    BelowGpui,
    AboveGpui,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitRouting {
    NativeView,
    DeferToGpui,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeViewState {
    visibility: Visibility,
    opacity: Opacity,
    occlusion: Occlusion,
    placement: Placement,
    hit_routing: HitRouting,
}

impl Default for NativeViewState {
    fn default() -> Self {
        Self {
            visibility: Visibility::Visible,
            opacity: Opacity::Opaque,
            occlusion: Occlusion::Clear,
            placement: Placement::BelowGpui,
            hit_routing: HitRouting::DeferToGpui,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BrowserWindow {
    id: u32,
    kind: WindowKind,
    role: Option<WindowRole>,
    visible: bool,
    floating: bool,
    level: isize,
    tabs: Vec<u32>,
    active_tab: u32,
    viewport_attached: bool,
    overlay_open: Option<OverlayKind>,
    native_view: NativeViewState,
    focus_owner: WindowFocusOwner,
    deferred_page_focus: Option<u32>,
}

impl BrowserWindow {
    fn new(id: u32, kind: WindowKind, initial_tab: u32, second_tab: u32) -> Self {
        let floating = kind == WindowKind::LittleArdia;
        let level = if floating {
            FLOATING_WINDOW_LEVEL
        } else {
            NORMAL_WINDOW_LEVEL
        };
        Self {
            id,
            kind,
            role: browser_role(kind),
            visible: true,
            floating,
            level,
            tabs: vec![initial_tab, second_tab],
            active_tab: initial_tab,
            viewport_attached: true,
            overlay_open: None,
            native_view: NativeViewState::default(),
            focus_owner: WindowFocusOwner::Page(initial_tab),
            deferred_page_focus: None,
        }
    }

    fn shown_snapshot(&self, ours: bool) -> ShownWindow {
        ShownWindow {
            visible: self.visible,
            miniaturized: !self.visible,
            on_active_space: true,
            panel: false,
            ours,
            child: false,
            level: self.level,
        }
    }

    fn show_little_ardia(&mut self) {
        self.visible = true;
        self.floating = true;
        self.level = FLOATING_WINDOW_LEVEL;
        self.native_view.visibility = if self.viewport_attached {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UtilityWindow {
    kind: UtilityWindowKind,
    role: WindowRole,
    level: isize,
    reuse_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    OpenMain,
    OpenLittleArdia,
    CloseLittleArdia,
    HideLittleArdia,
    RestoreLittleArdia,
    OpenSettings,
    OpenUtility(u8),
    CloseUtility(u8),
    OpenIntro,
    CloseIntro,
    OpenMenuOrPopover {
        window_idx: u8,
        overlay: OverlayKind,
    },
    CloseMenuOrPopover {
        window_idx: u8,
    },
    PromoteNativeView {
        window_idx: u8,
        opaque: bool,
        covered: bool,
    },
    DemoteNativeView {
        window_idx: u8,
    },
    ActivateApp,
    DeactivateApp,
    BeginLayoutPass,
    EndLayoutPass,
    SwitchTab {
        window_idx: u8,
        tab_idx: u8,
        background: bool,
    },
    CloseActiveTab {
        window_idx: u8,
    },
    DetachViewport {
        window_idx: u8,
    },
    CloseWindow {
        window_idx: u8,
    },
}

fn utility_kind_from_index(idx: u8) -> UtilityWindowKind {
    match idx % 3 {
        0 => UtilityWindowKind::Settings,
        1 => UtilityWindowKind::Import,
        _ => UtilityWindowKind::Onboarding,
    }
}

fn all_non_intro_utility_from_index(idx: u8) -> UtilityWindowKind {
    match idx % 4 {
        0 => UtilityWindowKind::Settings,
        1 => UtilityWindowKind::Import,
        2 => UtilityWindowKind::Onboarding,
        _ => UtilityWindowKind::PluginInspector,
    }
}

fn utility_slot_key(kind: UtilityWindowKind) -> u8 {
    match kind {
        UtilityWindowKind::Settings => 0,
        UtilityWindowKind::Import => 1,
        UtilityWindowKind::Onboarding => 2,
        UtilityWindowKind::Intro => 3,
        UtilityWindowKind::PluginInspector => 4,
    }
}

#[derive(Debug)]
struct WindowStackModel {
    next_window_id: u32,
    next_tab_id: u32,
    app_active: bool,
    layout_depth: u32,
    live_mutation_revision: u64,
    applied_during_layout: usize,
    pending_mutations: VecDeque<Op>,
    flushed_log: Vec<Op>,
    browser_windows: BTreeMap<u32, BrowserWindow>,
    utilities: BTreeMap<u8, UtilityWindow>,
    focused_window: Option<FocusedWindow>,
    little_returns: Returns<String>,
    clock_base: Instant,
    clock_step: u64,
}

impl WindowStackModel {
    fn new() -> Self {
        let mut model = Self {
            next_window_id: 1,
            next_tab_id: 1,
            app_active: true,
            layout_depth: 0,
            live_mutation_revision: 0,
            applied_during_layout: 0,
            pending_mutations: VecDeque::new(),
            flushed_log: Vec::new(),
            browser_windows: BTreeMap::new(),
            utilities: BTreeMap::new(),
            focused_window: None,
            little_returns: Returns::default(),
            clock_base: Instant::now(),
            clock_step: 0,
        };
        model.apply_live_mutation(Op::OpenMain);
        model
    }

    fn now(&mut self) -> Instant {
        self.clock_step += 1;
        self.clock_base + Duration::from_millis(self.clock_step)
    }

    fn alloc_tab(&mut self) -> u32 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn alloc_window(&mut self) -> u32 {
        let id = self.next_window_id;
        self.next_window_id += 1;
        id
    }

    fn has_visible_floating_little_ardia(&self) -> bool {
        self.browser_windows
            .values()
            .any(|w| w.kind == WindowKind::LittleArdia && w.visible && w.floating)
    }

    fn target_utility_level(&self, kind: UtilityWindowKind) -> isize {
        if kind == UtilityWindowKind::Intro {
            return INTRO_COVER_LEVEL;
        }
        if self.has_visible_floating_little_ardia() {
            PROMOTED_UTILITY_LEVEL
        } else {
            NORMAL_WINDOW_LEVEL
        }
    }

    fn sync_utility_levels(&mut self) {
        let has_floating_little = self.has_visible_floating_little_ardia();
        for util in self.utilities.values_mut() {
            util.level = if util.kind == UtilityWindowKind::Intro {
                INTRO_COVER_LEVEL
            } else if has_floating_little {
                PROMOTED_UTILITY_LEVEL
            } else {
                NORMAL_WINDOW_LEVEL
            };
        }
    }

    fn pick_browser_id(&self, idx: u8) -> Option<u32> {
        let ids: Vec<u32> = self.browser_windows.keys().copied().collect();
        (!ids.is_empty()).then(|| ids[usize::from(idx) % ids.len()])
    }

    fn first_live_visible_focus(&self) -> Option<FocusedWindow> {
        if let Some(intro) = self
            .utilities
            .get(&utility_slot_key(UtilityWindowKind::Intro))
        {
            return Some(FocusedWindow::Utility(intro.kind));
        }
        if let Some(util) = self.utilities.values().next() {
            return Some(FocusedWindow::Utility(util.kind));
        }
        if let Some(little) = self
            .browser_windows
            .values()
            .find(|w| w.kind == WindowKind::LittleArdia && w.visible)
        {
            return Some(FocusedWindow::Browser(little.id));
        }
        self.browser_windows
            .values()
            .find(|w| w.visible)
            .map(|w| FocusedWindow::Browser(w.id))
    }

    fn reconcile_global_focus(&mut self) {
        if !self.app_active {
            self.focused_window = None;
            return;
        }
        let still_valid = match self.focused_window {
            Some(FocusedWindow::Browser(id)) => self
                .browser_windows
                .get(&id)
                .is_some_and(|window| window.visible),
            Some(FocusedWindow::Utility(kind)) => {
                self.utilities.contains_key(&utility_slot_key(kind))
            }
            None => false,
        };
        if !still_valid {
            self.focused_window = self.first_live_visible_focus();
        }
    }

    fn is_mutation_op(op: Op) -> bool {
        !matches!(
            op,
            Op::BeginLayoutPass | Op::EndLayoutPass | Op::ActivateApp | Op::DeactivateApp
        )
    }

    fn step(&mut self, op: Op) {
        match op {
            Op::BeginLayoutPass => {
                self.layout_depth = self.layout_depth.saturating_add(1);
            }
            Op::EndLayoutPass => {
                if self.layout_depth > 0 {
                    self.layout_depth -= 1;
                    if self.layout_depth == 0 {
                        let queued: Vec<Op> = self.pending_mutations.drain(..).collect();
                        for deferred in queued {
                            self.flushed_log.push(deferred);
                            self.apply_live_mutation(deferred);
                        }
                    }
                }
            }
            Op::ActivateApp => {
                self.app_active = true;
                self.reconcile_global_focus();
            }
            Op::DeactivateApp => {
                self.app_active = false;
                self.focused_window = None;
                let _ = self.little_returns.left_ardia();
            }
            mutation => {
                if self.layout_depth > 0 {
                    self.pending_mutations.push_back(mutation);
                } else {
                    self.apply_live_mutation(mutation);
                }
            }
        }
    }

    fn apply_live_mutation(&mut self, op: Op) {
        if self.layout_depth > 0 {
            self.applied_during_layout += 1;
        }
        self.live_mutation_revision += 1;
        match op {
            Op::OpenMain => {
                let id = self.alloc_window();
                let t1 = self.alloc_tab();
                let t2 = self.alloc_tab();
                let window = BrowserWindow::new(id, WindowKind::Main, t1, t2);
                self.browser_windows.insert(id, window);
                if self.app_active
                    && !self
                        .utilities
                        .contains_key(&utility_slot_key(UtilityWindowKind::Intro))
                {
                    self.focused_window = Some(FocusedWindow::Browser(id));
                }
            }
            Op::OpenLittleArdia => {
                if let Some(existing) = self
                    .browser_windows
                    .values_mut()
                    .find(|w| w.kind == WindowKind::LittleArdia)
                {
                    existing.show_little_ardia();
                    let id = existing.id;
                    self.sync_utility_levels();
                    if self.app_active {
                        self.focused_window = Some(FocusedWindow::Browser(id));
                    }
                    return;
                }
                let id = self.alloc_window();
                let t1 = self.alloc_tab();
                let t2 = self.alloc_tab();
                let window = BrowserWindow::new(id, WindowKind::LittleArdia, t1, t2);
                self.browser_windows.insert(id, window);
                let wid = WindowId::new(format!("little-{id}"));
                self.little_returns
                    .opened(&wid, Some("com.apple.mail".to_owned()));
                self.sync_utility_levels();
                if self.app_active {
                    self.focused_window = Some(FocusedWindow::Browser(id));
                }
            }
            Op::HideLittleArdia => {
                for window in self.browser_windows.values_mut() {
                    if window.kind == WindowKind::LittleArdia {
                        window.visible = false;
                        window.native_view.visibility = Visibility::Hidden;
                        window.native_view.placement = Placement::BelowGpui;
                        window.native_view.hit_routing = HitRouting::DeferToGpui;
                        window.overlay_open = None;
                        window.deferred_page_focus = None;
                        if window.viewport_attached {
                            window.focus_owner = WindowFocusOwner::Page(window.active_tab);
                        } else {
                            window.focus_owner = WindowFocusOwner::ChromeWindowRoot;
                        }
                    }
                }
                self.sync_utility_levels();
                self.reconcile_global_focus();
            }
            Op::CloseLittleArdia => {
                let ids: Vec<u32> = self
                    .browser_windows
                    .iter()
                    .filter(|(_, w)| w.kind == WindowKind::LittleArdia)
                    .map(|(id, _)| *id)
                    .collect();
                let now = self.now();
                for id in ids {
                    let wid = WindowId::new(format!("little-{id}"));
                    let was_key = self.focused_window == Some(FocusedWindow::Browser(id));
                    self.little_returns.close_asked(&wid, was_key, now);
                    let _ = self.little_returns.closed(&wid, now);
                    self.browser_windows.remove(&id);
                }
                self.sync_utility_levels();
                self.reconcile_global_focus();
            }
            Op::RestoreLittleArdia => {
                if let Some(little) = self
                    .browser_windows
                    .values_mut()
                    .find(|w| w.kind == WindowKind::LittleArdia)
                {
                    little.show_little_ardia();
                    let id = little.id;
                    self.sync_utility_levels();
                    if self.app_active {
                        self.focused_window = Some(FocusedWindow::Browser(id));
                    }
                } else {
                    self.apply_live_mutation(Op::OpenLittleArdia);
                }
            }
            Op::OpenSettings => {
                self.open_or_reuse_utility(UtilityWindowKind::Settings);
            }
            Op::OpenUtility(idx) => {
                let kind = utility_kind_from_index(idx);
                self.open_or_reuse_utility(kind);
            }
            Op::CloseUtility(idx) => {
                let kind = all_non_intro_utility_from_index(idx);
                self.utilities.remove(&utility_slot_key(kind));
                self.reconcile_global_focus();
            }
            Op::OpenIntro => {
                self.open_or_reuse_utility(UtilityWindowKind::Intro);
            }
            Op::CloseIntro => {
                self.utilities
                    .remove(&utility_slot_key(UtilityWindowKind::Intro));
                self.reconcile_global_focus();
            }
            Op::OpenMenuOrPopover {
                window_idx,
                overlay,
            } => {
                if let Some(id) = self.pick_browser_id(window_idx)
                    && let Some(window) = self.browser_windows.get_mut(&id)
                    && window.visible
                {
                    window.overlay_open = Some(overlay);
                    window.native_view.occlusion = Occlusion::Covered;
                    window.native_view.placement = Placement::BelowGpui;
                    window.native_view.hit_routing = HitRouting::DeferToGpui;
                    window.focus_owner = WindowFocusOwner::Overlay(overlay);
                }
            }
            Op::CloseMenuOrPopover { window_idx } => {
                if let Some(id) = self.pick_browser_id(window_idx)
                    && let Some(window) = self.browser_windows.get_mut(&id)
                    && window.overlay_open.is_some()
                {
                    window.overlay_open = None;
                    window.native_view.occlusion = Occlusion::Clear;
                    let target = window
                        .deferred_page_focus
                        .take()
                        .filter(|tab| window.tabs.contains(tab) && *tab == window.active_tab)
                        .unwrap_or(window.active_tab);
                    if window.viewport_attached {
                        window.focus_owner = WindowFocusOwner::Page(target);
                    } else {
                        window.focus_owner = WindowFocusOwner::ChromeWindowRoot;
                    }
                }
            }
            Op::PromoteNativeView {
                window_idx,
                opaque,
                covered,
            } => {
                if let Some(id) = self.pick_browser_id(window_idx)
                    && let Some(window) = self.browser_windows.get_mut(&id)
                    && window.visible
                {
                    if !window.viewport_attached {
                        window.viewport_attached = true;
                        if window.overlay_open.is_none() {
                            window.focus_owner = WindowFocusOwner::Page(window.active_tab);
                        }
                    }
                    let obstructed = covered || window.overlay_open.is_some();
                    window.native_view.visibility = Visibility::Visible;
                    window.native_view.opacity = if opaque {
                        Opacity::Opaque
                    } else {
                        Opacity::Transparent
                    };
                    window.native_view.occlusion = if obstructed {
                        Occlusion::Covered
                    } else {
                        Occlusion::Clear
                    };
                    if opaque && !obstructed {
                        window.native_view.placement = Placement::AboveGpui;
                        window.native_view.hit_routing = HitRouting::NativeView;
                    } else {
                        window.native_view.placement = Placement::BelowGpui;
                        window.native_view.hit_routing = HitRouting::DeferToGpui;
                    }
                }
            }
            Op::DemoteNativeView { window_idx } => {
                if let Some(id) = self.pick_browser_id(window_idx)
                    && let Some(window) = self.browser_windows.get_mut(&id)
                {
                    window.native_view.placement = Placement::BelowGpui;
                    window.native_view.hit_routing = HitRouting::DeferToGpui;
                }
            }
            Op::SwitchTab {
                window_idx,
                tab_idx,
                background,
            } => {
                if let Some(id) = self.pick_browser_id(window_idx)
                    && let Some(window) = self.browser_windows.get_mut(&id)
                {
                    if window.tabs.len() < 3 && tab_idx % 3 == 2 {
                        let extra = self.alloc_tab();
                        if let Some(window) = self.browser_windows.get_mut(&id) {
                            window.tabs.push(extra);
                        }
                    }
                    if let Some(window) = self.browser_windows.get_mut(&id) {
                        let next_tab = window.tabs[usize::from(tab_idx) % window.tabs.len()];
                        window.active_tab = next_tab;
                        if window.overlay_open.is_some() {
                            window.deferred_page_focus = Some(next_tab);
                        } else if window.viewport_attached {
                            if !background
                                || matches!(window.focus_owner, WindowFocusOwner::Page(_))
                            {
                                window.focus_owner = WindowFocusOwner::Page(next_tab);
                            }
                        } else {
                            window.focus_owner = WindowFocusOwner::ChromeWindowRoot;
                        }
                    }
                }
            }
            Op::CloseActiveTab { window_idx } => {
                let mut should_remove_window = None;
                if let Some(id) = self.pick_browser_id(window_idx)
                    && let Some(window) = self.browser_windows.get_mut(&id)
                {
                    let closed = window.active_tab;
                    window.tabs.retain(|tab| *tab != closed);
                    if window.tabs.is_empty() {
                        should_remove_window = Some(id);
                    } else {
                        let replacement = window.tabs[0];
                        window.active_tab = replacement;
                        if window.overlay_open.is_some() {
                            if window.deferred_page_focus == Some(closed) {
                                window.deferred_page_focus = Some(replacement);
                            }
                        } else if window.viewport_attached {
                            window.focus_owner = WindowFocusOwner::Page(replacement);
                        } else {
                            window.focus_owner = WindowFocusOwner::ChromeWindowRoot;
                        }
                    }
                }
                if let Some(id) = should_remove_window {
                    self.browser_windows.remove(&id);
                    self.sync_utility_levels();
                    self.reconcile_global_focus();
                }
            }
            Op::DetachViewport { window_idx } => {
                if let Some(id) = self.pick_browser_id(window_idx)
                    && let Some(window) = self.browser_windows.get_mut(&id)
                {
                    window.viewport_attached = false;
                    window.native_view.visibility = Visibility::Hidden;
                    window.native_view.placement = Placement::BelowGpui;
                    window.native_view.hit_routing = HitRouting::DeferToGpui;
                    if matches!(window.focus_owner, WindowFocusOwner::Page(_)) {
                        window.focus_owner = WindowFocusOwner::ChromeWindowRoot;
                    }
                }
            }
            Op::CloseWindow { window_idx } => {
                if let Some(id) = self.pick_browser_id(window_idx) {
                    let is_little = self
                        .browser_windows
                        .get(&id)
                        .is_some_and(|w| w.kind == WindowKind::LittleArdia);
                    if is_little {
                        let wid = WindowId::new(format!("little-{id}"));
                        let now = self.now();
                        let was_key = self.focused_window == Some(FocusedWindow::Browser(id));
                        self.little_returns.close_asked(&wid, was_key, now);
                        let _ = self.little_returns.closed(&wid, now);
                    }
                    self.browser_windows.remove(&id);
                    self.sync_utility_levels();
                    self.reconcile_global_focus();
                }
            }
            Op::BeginLayoutPass | Op::EndLayoutPass | Op::ActivateApp | Op::DeactivateApp => {}
        }
    }

    fn open_or_reuse_utility(&mut self, kind: UtilityWindowKind) {
        let key = utility_slot_key(kind);
        let target_level = self.target_utility_level(kind);
        let role = utility_role(kind);
        if let Some(existing) = self.utilities.get_mut(&key) {
            existing.reuse_count += 1;
            existing.level = target_level;
            existing.role = role;
        } else {
            self.utilities.insert(
                key,
                UtilityWindow {
                    kind,
                    role,
                    level: target_level,
                    reuse_count: 0,
                },
            );
        }
        if self.app_active {
            self.focused_window = Some(FocusedWindow::Utility(kind));
        }
    }

    fn check_invariants(&self) -> Result<(), String> {
        if self.applied_during_layout > 0 {
            return Err(format!(
                "layout re-entrancy violation: {} mutation(s) applied mid-layout",
                self.applied_during_layout
            ));
        }
        if self.layout_depth == 0 && !self.pending_mutations.is_empty() {
            return Err(format!(
                "layout flush violation: {} deferred mutation(s) remained queued after EndLayoutPass",
                self.pending_mutations.len()
            ));
        }

        let has_floating_little = self.has_visible_floating_little_ardia();
        let max_little_level = self
            .browser_windows
            .values()
            .filter(|w| w.kind == WindowKind::LittleArdia && w.visible && w.floating)
            .map(|w| w.level)
            .max();

        for window in self.browser_windows.values() {
            if window.role != browser_role(window.kind) {
                return Err(format!(
                    "window {} role {:?} diverged from production browser_role {:?}",
                    window.id,
                    window.role,
                    browser_role(window.kind)
                ));
            }
            if window.kind == WindowKind::LittleArdia {
                if records_last_frame(window.kind) {
                    return Err("Little Ardia must not record last main frame".into());
                }
                if window.visible && window.floating {
                    if window.level != FLOATING_WINDOW_LEVEL {
                        return Err(format!(
                            "visible floating Little Ardia {} has level {}, expected {}",
                            window.id, window.level, FLOATING_WINDOW_LEVEL
                        ));
                    }
                    let hosted_snapshot = window.shown_snapshot(false);
                    if !floats_over_the_app(&hosted_snapshot) {
                        return Err(format!(
                            "visible floating Little Ardia {} did not satisfy floats_over_the_app",
                            window.id
                        ));
                    }
                }
            } else {
                if !records_last_frame(window.kind) {
                    return Err("Main browser window must record last frame".into());
                }
                if window.level != NORMAL_WINDOW_LEVEL {
                    return Err(format!(
                        "main window {} has non-normal level {}",
                        window.id, window.level
                    ));
                }
                if floats_over_the_app(&window.shown_snapshot(false)) {
                    return Err(format!(
                        "normal main window {} unexpectedly satisfies floats_over_the_app",
                        window.id
                    ));
                }
            }

            let nv = window.native_view;
            let expected_visibility = if window.visible && window.viewport_attached {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
            if nv.visibility != expected_visibility {
                return Err(format!(
                    "native view visibility mismatch on window {}: got {:?}, expected {:?} (window.visible={}, viewport_attached={})",
                    window.id,
                    nv.visibility,
                    expected_visibility,
                    window.visible,
                    window.viewport_attached
                ));
            }
            let unobstructed = nv.visibility == Visibility::Visible
                && nv.occlusion == Occlusion::Clear
                && window.overlay_open.is_none();
            if nv.placement == Placement::AboveGpui
                && nv.hit_routing == HitRouting::DeferToGpui
                && unobstructed
            {
                return Err(format!(
                    "hitTest Z-order cycle on window {}: promoted native view defers hits back to GPUIView while visible and unobstructed",
                    window.id
                ));
            }
            if nv.placement == Placement::AboveGpui
                && (nv.visibility != Visibility::Visible
                    || nv.opacity != Opacity::Opaque
                    || nv.occlusion != Occlusion::Clear
                    || window.overlay_open.is_some()
                    || !window.viewport_attached
                    || !window.visible)
            {
                return Err(format!(
                    "illegal native view promotion on window {}: nv={nv:?} overlay={:?} attached={} visible={}",
                    window.id, window.overlay_open, window.viewport_attached, window.visible
                ));
            }

            if window.tabs.is_empty() || !window.tabs.contains(&window.active_tab) {
                return Err(format!(
                    "window {} has invalid active tab {} outside {:?}",
                    window.id, window.active_tab, window.tabs
                ));
            }

            match window.overlay_open {
                Some(overlay) => {
                    if matches!(window.focus_owner, WindowFocusOwner::Page(_)) {
                        return Err(format!(
                            "focus precedence violation on window {}: page holds focus while overlay {:?} is open",
                            window.id, overlay
                        ));
                    }
                    if let WindowFocusOwner::Overlay(held) = window.focus_owner
                        && held != overlay
                    {
                        return Err(format!(
                            "window {} focus owner overlay {:?} does not match open overlay {:?}",
                            window.id, held, overlay
                        ));
                    }
                    if let Some(deferred) = window.deferred_page_focus
                        && !window.tabs.contains(&deferred)
                    {
                        return Err(format!(
                            "window {} deferred page focus points to dead tab {}",
                            window.id, deferred
                        ));
                    }
                }
                None => {
                    if matches!(window.focus_owner, WindowFocusOwner::Overlay(_)) {
                        return Err(format!(
                            "window {} retains overlay focus {:?} after overlay closed",
                            window.id, window.focus_owner
                        ));
                    }
                    if window.deferred_page_focus.is_some() {
                        return Err(format!(
                            "window {} kept stale deferred_page_focus {:?} after overlay closed",
                            window.id, window.deferred_page_focus
                        ));
                    }
                    if window.viewport_attached
                        && window.focus_owner == WindowFocusOwner::ChromeWindowRoot
                    {
                        return Err(format!(
                            "window {} focus owner ChromeWindowRoot diverged from expected Page({}) while viewport is attached and no overlay is open",
                            window.id, window.active_tab
                        ));
                    }
                }
            }

            if let WindowFocusOwner::Page(focused_tab) = window.focus_owner {
                if !window.viewport_attached {
                    return Err(format!(
                        "detached viewport focus leak on window {}: focus still on tab {}",
                        window.id, focused_tab
                    ));
                }
                if !window.tabs.contains(&focused_tab) || focused_tab != window.active_tab {
                    return Err(format!(
                        "orphaned tab focus on window {}: focused {} but active is {} in {:?}",
                        window.id, focused_tab, window.active_tab, window.tabs
                    ));
                }
            }
        }

        for util in self.utilities.values() {
            let expected_role = utility_role(util.kind);
            if util.role != expected_role {
                return Err(format!(
                    "utility {:?} role {:?} diverged from production utility_role {:?}",
                    util.kind, util.role, expected_role
                ));
            }
            if util.role.subrole() == STANDARD_SUBROLE || util.role.subrole().is_empty() {
                return Err(format!(
                    "utility {:?} received invalid subrole {}",
                    util.kind,
                    util.role.subrole()
                ));
            }
            if util.kind == UtilityWindowKind::Intro {
                if util.level != INTRO_COVER_LEVEL {
                    return Err(format!(
                        "Intro lost screen-cover level: got {}, expected {} (reused {})",
                        util.level, INTRO_COVER_LEVEL, util.reuse_count
                    ));
                }
                if aux_frame_key(util.kind).is_some() {
                    return Err("Intro must not persist a saved utility frame key".into());
                }
            } else if has_floating_little {
                let little_level = max_little_level.unwrap_or(FLOATING_WINDOW_LEVEL);
                if util.level <= little_level {
                    return Err(format!(
                        "utility {:?} level {} is not strictly above floating Little Ardia level {}",
                        util.kind, util.level, little_level
                    ));
                }
            } else if util.level != NORMAL_WINDOW_LEVEL {
                return Err(format!(
                    "utility {:?} failed to demote to normal level {} after Little Ardia hid/closed (got {})",
                    util.kind, NORMAL_WINDOW_LEVEL, util.level
                ));
            }
        }

        let any_visible_window =
            !self.utilities.is_empty() || self.browser_windows.values().any(|w| w.visible);
        match self.focused_window {
            None => {
                if self.app_active && any_visible_window {
                    return Err(
                        "orphaned global focus: app is active with visible windows but focused_window is None"
                            .into(),
                    );
                }
            }
            Some(FocusedWindow::Browser(id)) => {
                if !self.app_active {
                    return Err(format!(
                        "browser window {} remained focused while app is inactive",
                        id
                    ));
                }
                let Some(window) = self.browser_windows.get(&id) else {
                    return Err(format!(
                        "orphaned global focus: focused browser window {} no longer exists",
                        id
                    ));
                };
                if !window.visible {
                    return Err(format!(
                        "orphaned global focus: focused browser window {} is hidden",
                        id
                    ));
                }
            }
            Some(FocusedWindow::Utility(kind)) => {
                if !self.app_active {
                    return Err(format!(
                        "utility window {:?} remained focused while app is inactive",
                        kind
                    ));
                }
                if !self.utilities.contains_key(&utility_slot_key(kind)) {
                    return Err(format!(
                        "orphaned global focus: focused utility {:?} no longer exists",
                        kind
                    ));
                }
            }
        }

        Ok(())
    }
}

fn overlay_strategy() -> impl Strategy<Value = OverlayKind> {
    prop_oneof![
        Just(OverlayKind::ContextMenu),
        Just(OverlayKind::NativeMenu),
        Just(OverlayKind::Popover),
        Just(OverlayKind::ClosePrompt),
    ]
}

fn op_strategy() -> impl Strategy<Value = Op> {
    let idx = any::<u8>();
    prop_oneof![
        3 => Just(Op::OpenMain),
        4 => Just(Op::OpenLittleArdia),
        3 => Just(Op::CloseLittleArdia),
        2 => Just(Op::HideLittleArdia),
        3 => Just(Op::RestoreLittleArdia),
        4 => Just(Op::OpenSettings),
        3 => idx.prop_map(Op::OpenUtility),
        2 => idx.prop_map(Op::CloseUtility),
        3 => Just(Op::OpenIntro),
        2 => Just(Op::CloseIntro),
        4 => (idx, overlay_strategy()).prop_map(|(window_idx, overlay)| Op::OpenMenuOrPopover {
            window_idx,
            overlay,
        }),
        4 => idx.prop_map(|window_idx| Op::CloseMenuOrPopover { window_idx }),
        5 => (idx, any::<bool>(), any::<bool>()).prop_map(|(window_idx, opaque, covered)| {
            Op::PromoteNativeView {
                window_idx,
                opaque,
                covered,
            }
        }),
        3 => idx.prop_map(|window_idx| Op::DemoteNativeView { window_idx }),
        2 => Just(Op::ActivateApp),
        2 => Just(Op::DeactivateApp),
        3 => Just(Op::BeginLayoutPass),
        3 => Just(Op::EndLayoutPass),
        4 => (idx, any::<u8>(), any::<bool>()).prop_map(|(window_idx, tab_idx, background)| {
            Op::SwitchTab {
                window_idx,
                tab_idx,
                background,
            }
        }),
        3 => idx.prop_map(|window_idx| Op::CloseActiveTab { window_idx }),
        3 => idx.prop_map(|window_idx| Op::DetachViewport { window_idx }),
        2 => idx.prop_map(|window_idx| Op::CloseWindow { window_idx }),
    ]
}

fn proptest_cases(default_cases: u32) -> u32 {
    std::env::var("ARDIA_WINDOW_STACK_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default_cases)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: proptest_cases(400),
        max_shrink_iters: 4000,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn arbitrary_window_stack_sequences_preserve_all_invariants(
        ops in proptest::collection::vec(op_strategy(), 1..=40)
    ) {
        let mut model = WindowStackModel::new();
        prop_assert!(model.check_invariants().is_ok());

        for (step_idx, op) in ops.into_iter().enumerate() {
            let depth_before = model.layout_depth;
            let rev_before = model.live_mutation_revision;
            model.step(op);
            if depth_before > 0 && WindowStackModel::is_mutation_op(op) {
                prop_assert_eq!(
                    model.live_mutation_revision,
                    rev_before,
                    "step {} ({:?}) mutated live state while layout_depth={}",
                    step_idx,
                    op,
                    depth_before
                );
            }
            if let Err(reason) = model.check_invariants() {
                prop_assert!(
                    false,
                    "invariant failed at step {} ({:?}): {}",
                    step_idx,
                    op,
                    reason
                );
            }
        }

        while model.layout_depth > 0 {
            model.step(Op::EndLayoutPass);
            if let Err(reason) = model.check_invariants() {
                prop_assert!(
                    false,
                    "invariant failed while unwinding layout pass: {}",
                    reason
                );
            }
        }
        prop_assert!(model.pending_mutations.is_empty());
    }

    #[test]
    fn floating_little_ardia_and_utility_stacking_always_reconcile(
        ops in proptest::collection::vec(
            prop_oneof![
                Just(Op::OpenLittleArdia),
                Just(Op::HideLittleArdia),
                Just(Op::RestoreLittleArdia),
                Just(Op::CloseLittleArdia),
                Just(Op::OpenSettings),
                any::<u8>().prop_map(Op::OpenUtility),
                any::<u8>().prop_map(Op::CloseUtility),
                Just(Op::OpenIntro),
                Just(Op::CloseIntro),
                Just(Op::ActivateApp),
                Just(Op::DeactivateApp),
            ],
            1..=40,
        )
    ) {
        let mut model = WindowStackModel::new();
        for op in ops {
            model.step(op);
            if let Err(reason) = model.check_invariants() {
                prop_assert!(false, "{}", reason);
            }
        }
        if let Some(intro) = model
            .utilities
            .get(&utility_slot_key(UtilityWindowKind::Intro))
        {
            prop_assert_eq!(intro.level, INTRO_COVER_LEVEL);
        }
    }

    #[test]
    fn nested_layout_passes_flush_queued_mutations_strictly_in_fifo_order(
        nesting in 1u32..=4,
        queued_ops in proptest::collection::vec(
            prop_oneof![
                Just(Op::OpenLittleArdia),
                Just(Op::OpenSettings),
                Just(Op::OpenIntro),
                Just(Op::CloseIntro),
                Just(Op::CloseLittleArdia),
                (any::<u8>(), any::<bool>(), any::<bool>()).prop_map(
                    |(window_idx, opaque, covered)| Op::PromoteNativeView {
                        window_idx,
                        opaque,
                        covered,
                    }
                ),
                any::<u8>().prop_map(|window_idx| Op::DemoteNativeView { window_idx }),
                (any::<u8>(), overlay_strategy()).prop_map(|(window_idx, overlay)| {
                    Op::OpenMenuOrPopover {
                        window_idx,
                        overlay,
                    }
                }),
                any::<u8>().prop_map(|window_idx| Op::CloseMenuOrPopover { window_idx }),
            ],
            1..=20,
        )
    ) {
        let mut model = WindowStackModel::new();
        for _ in 0..nesting {
            model.step(Op::BeginLayoutPass);
        }
        let frozen_rev = model.live_mutation_revision;
        for &op in &queued_ops {
            model.step(op);
            prop_assert_eq!(model.live_mutation_revision, frozen_rev);
            prop_assert!(model.check_invariants().is_ok());
        }
        for remaining in (1..nesting).rev() {
            model.step(Op::EndLayoutPass);
            prop_assert_eq!(model.layout_depth, remaining);
            prop_assert_eq!(model.live_mutation_revision, frozen_rev);
            prop_assert_eq!(model.pending_mutations.len(), queued_ops.len());
            prop_assert!(model.check_invariants().is_ok());
        }
        model.step(Op::EndLayoutPass);
        prop_assert_eq!(model.layout_depth, 0);
        prop_assert!(model.pending_mutations.is_empty());
        prop_assert_eq!(&model.flushed_log, &queued_ops);
        prop_assert!(model.check_invariants().is_ok());

        let mut direct = WindowStackModel::new();
        for &op in &queued_ops {
            direct.step(op);
        }
        prop_assert_eq!(model.live_mutation_revision, direct.live_mutation_revision);
        prop_assert!(model.live_mutation_revision >= frozen_rev + queued_ops.len() as u64);
        prop_assert_eq!(model.next_window_id, direct.next_window_id);
        prop_assert_eq!(model.next_tab_id, direct.next_tab_id);
        prop_assert_eq!(model.browser_windows, direct.browser_windows);
        prop_assert_eq!(model.utilities, direct.utilities);
        prop_assert_eq!(model.focused_window, direct.focused_window);
    }
}

#[test]
fn production_window_roles_and_floating_helpers_match_stacking_contract() {
    assert_eq!(browser_role(WindowKind::Main), None);
    assert_eq!(browser_role(WindowKind::Incognito), None);
    assert_eq!(
        browser_role(WindowKind::LittleArdia),
        Some(WindowRole::Floating)
    );
    assert_ne!(WindowRole::Floating.subrole(), STANDARD_SUBROLE);
    assert!(!WindowRole::Floating.subrole().is_empty());

    for kind in [
        UtilityWindowKind::Settings,
        UtilityWindowKind::Import,
        UtilityWindowKind::Onboarding,
        UtilityWindowKind::Intro,
    ] {
        assert_eq!(utility_role(kind), WindowRole::Dialog);
        assert_eq!(utility_role(kind).subrole(), "AXDialog");
    }
    assert_eq!(
        utility_role(UtilityWindowKind::PluginInspector),
        WindowRole::Floating
    );

    assert!(records_last_frame(WindowKind::Main));
    assert!(!records_last_frame(WindowKind::LittleArdia));
    assert!(aux_keeps_saved_size(UtilityWindowKind::Settings));
    assert!(!aux_keeps_saved_size(UtilityWindowKind::Import));
    assert!(aux_frame_key(UtilityWindowKind::Settings).is_some());
    assert!(aux_frame_key(UtilityWindowKind::Intro).is_none());

    let floating_little = ShownWindow {
        visible: true,
        miniaturized: false,
        on_active_space: true,
        panel: false,
        ours: false,
        child: false,
        level: FLOATING_WINDOW_LEVEL,
    };
    assert!(floats_over_the_app(&floating_little));
    assert!(!floats_over_the_app(&ShownWindow {
        level: NORMAL_WINDOW_LEVEL,
        ..floating_little
    }));
    assert!(!floats_over_the_app(&ShownWindow {
        miniaturized: true,
        ..floating_little
    }));

    let mut returns = Returns::default();
    let wid = WindowId::new("little-1");
    let t0 = Instant::now();
    returns.opened(&wid, Some("com.apple.mail"));
    returns.close_asked(&wid, true, t0);
    assert_eq!(returns.closed(&wid, t0), Closed::ReturnTo("com.apple.mail"));
    assert_eq!(returns.closed(&wid, t0), Closed::Kept);

    returns.opened(&wid, Some("com.apple.mail"));
    returns.close_asked(&wid, true, t0);
    let late = t0 + Duration::from_secs_f64(CLOSE_RETURN_SECONDS + 0.5);
    assert_eq!(returns.closed(&wid, late), Closed::Kept);
}

#[test]
fn negative_sanity_catches_hittest_z_order_cycle_and_covered_promotion() {
    let mut model = WindowStackModel::new();
    model.step(Op::PromoteNativeView {
        window_idx: 0,
        opaque: true,
        covered: false,
    });
    assert!(model.check_invariants().is_ok());

    let window = model
        .browser_windows
        .values_mut()
        .next()
        .expect("main window");
    window.native_view.hit_routing = HitRouting::DeferToGpui;
    let err = model
        .check_invariants()
        .expect_err("must reject promoted view deferring hits back to GPUIView");
    assert!(err.contains("hitTest Z-order cycle"), "{err}");

    let mut covered_model = WindowStackModel::new();
    covered_model.step(Op::OpenMenuOrPopover {
        window_idx: 0,
        overlay: OverlayKind::Popover,
    });
    assert!(covered_model.check_invariants().is_ok());
    let window = covered_model
        .browser_windows
        .values_mut()
        .next()
        .expect("main window");
    window.native_view.placement = Placement::AboveGpui;
    window.native_view.hit_routing = HitRouting::NativeView;
    let err = covered_model
        .check_invariants()
        .expect_err("must reject native view promoted above open popover");
    assert!(err.contains("illegal native view promotion"), "{err}");
}

#[test]
fn negative_sanity_catches_missing_utility_promotion_demotion_and_intro_reuse() {
    let mut model = WindowStackModel::new();
    model.step(Op::OpenLittleArdia);
    model.step(Op::OpenSettings);
    assert!(model.check_invariants().is_ok());

    let settings = model
        .utilities
        .get_mut(&utility_slot_key(UtilityWindowKind::Settings))
        .expect("settings open");
    settings.level = NORMAL_WINDOW_LEVEL;
    let err = model
        .check_invariants()
        .expect_err("must reject Settings sitting below floating Little Ardia");
    assert!(
        err.contains("strictly above floating Little Ardia"),
        "{err}"
    );

    let mut demotion_model = WindowStackModel::new();
    demotion_model.step(Op::OpenLittleArdia);
    demotion_model.step(Op::OpenSettings);
    demotion_model.step(Op::CloseLittleArdia);
    assert!(demotion_model.check_invariants().is_ok());
    let settings = demotion_model
        .utilities
        .get_mut(&utility_slot_key(UtilityWindowKind::Settings))
        .expect("settings open");
    settings.level = PROMOTED_UTILITY_LEVEL;
    let err = demotion_model
        .check_invariants()
        .expect_err("must reject Settings stuck at promoted level after Little Ardia closes");
    assert!(err.contains("failed to demote"), "{err}");

    let mut intro_model = WindowStackModel::new();
    intro_model.step(Op::OpenIntro);
    intro_model.step(Op::OpenIntro);
    assert!(intro_model.check_invariants().is_ok());
    let intro = intro_model
        .utilities
        .get_mut(&utility_slot_key(UtilityWindowKind::Intro))
        .expect("intro open");
    intro.level = PROMOTED_UTILITY_LEVEL;
    let err = intro_model
        .check_invariants()
        .expect_err("must reject Intro losing screen-cover level");
    assert!(err.contains("screen-cover level"), "{err}");
}

#[test]
fn negative_sanity_catches_focus_precedence_and_layout_reentrancy_violations() {
    let mut focus_model = WindowStackModel::new();
    focus_model.step(Op::OpenMenuOrPopover {
        window_idx: 0,
        overlay: OverlayKind::NativeMenu,
    });
    assert!(focus_model.check_invariants().is_ok());
    let window = focus_model
        .browser_windows
        .values_mut()
        .next()
        .expect("main window");
    let active = window.active_tab;
    window.focus_owner = WindowFocusOwner::Page(active);
    let err = focus_model
        .check_invariants()
        .expect_err("must reject page stealing focus under an open menu");
    assert!(err.contains("focus precedence violation"), "{err}");

    let mut detach_model = WindowStackModel::new();
    detach_model.step(Op::DetachViewport { window_idx: 0 });
    assert!(detach_model.check_invariants().is_ok());
    let window = detach_model
        .browser_windows
        .values_mut()
        .next()
        .expect("main window");
    let active = window.active_tab;
    window.focus_owner = WindowFocusOwner::Page(active);
    let err = detach_model
        .check_invariants()
        .expect_err("must reject focus left on detached viewport");
    assert!(err.contains("detached viewport focus leak"), "{err}");

    let mut layout_model = WindowStackModel::new();
    layout_model.step(Op::BeginLayoutPass);
    layout_model.apply_live_mutation(Op::OpenSettings);
    let err = layout_model
        .check_invariants()
        .expect_err("must reject live mutation during active layout pass");
    assert!(err.contains("layout re-entrancy violation"), "{err}");

    let mut reopen_attached = WindowStackModel::new();
    reopen_attached.step(Op::OpenLittleArdia);
    reopen_attached.step(Op::HideLittleArdia);
    reopen_attached.step(Op::OpenLittleArdia);
    assert!(reopen_attached.check_invariants().is_ok());
    let little_attached = reopen_attached
        .browser_windows
        .values()
        .find(|w| w.kind == WindowKind::LittleArdia)
        .expect("little ardia");
    assert_eq!(little_attached.native_view.visibility, Visibility::Visible);

    reopen_attached.step(Op::HideLittleArdia);
    reopen_attached.step(Op::RestoreLittleArdia);
    assert!(reopen_attached.check_invariants().is_ok());
    let little_restored = reopen_attached
        .browser_windows
        .values_mut()
        .find(|w| w.kind == WindowKind::LittleArdia)
        .expect("little ardia");
    assert_eq!(little_restored.native_view.visibility, Visibility::Visible);
    little_restored.native_view.visibility = Visibility::Hidden;
    let err = reopen_attached
        .check_invariants()
        .expect_err("must reject hidden native view on visible attached window");
    assert!(err.contains("native view visibility mismatch"), "{err}");

    let mut reopen_detached = WindowStackModel::new();
    reopen_detached.step(Op::OpenLittleArdia);
    reopen_detached.step(Op::DetachViewport { window_idx: 1 });
    reopen_detached.step(Op::HideLittleArdia);
    reopen_detached.step(Op::OpenLittleArdia);
    assert!(reopen_detached.check_invariants().is_ok());
    let little_detached = reopen_detached
        .browser_windows
        .values()
        .find(|w| w.kind == WindowKind::LittleArdia)
        .expect("little ardia");
    assert_eq!(little_detached.native_view.visibility, Visibility::Hidden);
    reopen_detached.step(Op::HideLittleArdia);
    reopen_detached.step(Op::RestoreLittleArdia);
    assert!(reopen_detached.check_invariants().is_ok());
    let little_detached = reopen_detached
        .browser_windows
        .values()
        .find(|w| w.kind == WindowKind::LittleArdia)
        .expect("little ardia");
    assert_eq!(little_detached.native_view.visibility, Visibility::Hidden);

    let mut menu_focus = WindowStackModel::new();
    let initial_tab = menu_focus
        .browser_windows
        .values()
        .next()
        .expect("main window")
        .tabs[0];
    let second_tab = menu_focus
        .browser_windows
        .values()
        .next()
        .expect("main window")
        .tabs[1];
    menu_focus.step(Op::OpenMenuOrPopover {
        window_idx: 0,
        overlay: OverlayKind::NativeMenu,
    });
    menu_focus.step(Op::SwitchTab {
        window_idx: 0,
        tab_idx: 1,
        background: false,
    });
    let main = menu_focus
        .browser_windows
        .values()
        .next()
        .expect("main window");
    assert_eq!(
        main.focus_owner,
        WindowFocusOwner::Overlay(OverlayKind::NativeMenu)
    );
    assert_eq!(main.deferred_page_focus, Some(second_tab));
    assert!(menu_focus.check_invariants().is_ok());
    menu_focus.step(Op::CloseMenuOrPopover { window_idx: 0 });
    let main = menu_focus
        .browser_windows
        .values()
        .next()
        .expect("main window");
    assert_eq!(main.deferred_page_focus, None);
    assert_eq!(main.focus_owner, WindowFocusOwner::Page(second_tab));
    assert!(menu_focus.check_invariants().is_ok());

    let mut menu_detached = WindowStackModel::new();
    menu_detached.step(Op::OpenMenuOrPopover {
        window_idx: 0,
        overlay: OverlayKind::NativeMenu,
    });
    menu_detached.step(Op::SwitchTab {
        window_idx: 0,
        tab_idx: 1,
        background: false,
    });
    menu_detached.step(Op::DetachViewport { window_idx: 0 });
    menu_detached.step(Op::CloseMenuOrPopover { window_idx: 0 });
    let main = menu_detached
        .browser_windows
        .values()
        .next()
        .expect("main window");
    assert_eq!(main.deferred_page_focus, None);
    assert_eq!(main.focus_owner, WindowFocusOwner::ChromeWindowRoot);
    assert!(menu_detached.check_invariants().is_ok());

    let mut menu_no_switch = WindowStackModel::new();
    menu_no_switch.step(Op::OpenMenuOrPopover {
        window_idx: 0,
        overlay: OverlayKind::NativeMenu,
    });
    menu_no_switch.step(Op::CloseMenuOrPopover { window_idx: 0 });
    let main = menu_no_switch
        .browser_windows
        .values()
        .next()
        .expect("main window");
    assert_eq!(main.focus_owner, WindowFocusOwner::Page(initial_tab));
    assert!(menu_no_switch.check_invariants().is_ok());

    let main_mut = menu_no_switch
        .browser_windows
        .values_mut()
        .next()
        .expect("main window");
    main_mut.focus_owner = WindowFocusOwner::ChromeWindowRoot;
    let err = menu_no_switch.check_invariants().expect_err(
        "must reject ChromeWindowRoot focus when viewport is attached and no overlay is open",
    );
    assert!(err.contains("focus owner"), "{err}");

    let mut nested_settings = WindowStackModel::new();
    nested_settings.step(Op::BeginLayoutPass);
    nested_settings.step(Op::BeginLayoutPass);
    nested_settings.step(Op::OpenSettings);
    nested_settings.step(Op::EndLayoutPass);
    assert!(
        !nested_settings
            .utilities
            .contains_key(&utility_slot_key(UtilityWindowKind::Settings))
    );
    nested_settings.step(Op::EndLayoutPass);
    assert!(
        nested_settings
            .utilities
            .contains_key(&utility_slot_key(UtilityWindowKind::Settings))
    );
    assert_eq!(nested_settings.flushed_log, vec![Op::OpenSettings]);
    assert!(nested_settings.check_invariants().is_ok());
}
