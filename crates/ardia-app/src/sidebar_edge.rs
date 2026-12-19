use ardia_ui::sidebar::edge_peek::{ScreenEdge, SidebarEdgeWatch};

pub const REACH: f64 = 24.0;
pub const CROSSING_REACH: f64 = 96.0;
pub const RETURN_WITHIN: f64 = 0.7;

pub fn window_needs_global(
    active: bool,
    visible: bool,
    over: bool,
    hold: f32,
    beside_edge: bool,
) -> bool {
    visible && (active || over || hold > 0.0 || beside_edge)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl Frame {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.min_x && x < self.max_x && y >= self.min_y && y < self.max_y
    }

    pub fn holds(&self, other: Frame) -> bool {
        other.min_x >= self.min_x
            && other.min_y >= self.min_y
            && other.max_x <= self.max_x
            && other.max_y <= self.max_y
    }

    pub fn inset(&self, by: f64) -> Frame {
        Frame {
            min_x: self.min_x + by,
            min_y: self.min_y + by,
            max_x: self.max_x - by,
            max_y: self.max_y - by,
        }
    }

    fn encloses(&self, other: Frame) -> bool {
        self.min_x < other.min_x
            && self.min_y < other.min_y
            && self.max_x > other.max_x
            && self.max_y > other.max_y
    }
}

pub const SLACK_BUNDLE: &str = "com.tinyspeck.slackmacgap";
const MENU_BAR_LAYER: i64 = 24;
const NORMAL_LAYER: i64 = 0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenOverlay {
    pub bounds: Frame,
    pub layer: i64,
    pub from_slack: bool,
    pub capturable: bool,
}

impl ScreenOverlay {
    pub fn passes_over(
        &self,
        x: f64,
        y: f64,
        displays: &[Frame],
        windows: &[Frame],
        margin: f64,
    ) -> bool {
        if !self.from_slack || !self.bounds.contains(x, y) {
            return false;
        }
        let rings = |frame: &Frame| frame.contains(x, y) && self.bounds.holds(frame.inset(margin));
        if self.layer > MENU_BAR_LAYER {
            return displays.iter().any(rings) || windows.iter().any(rings);
        }
        if self.layer <= NORMAL_LAYER && self.capturable {
            return false;
        }
        windows.iter().any(|frame| {
            rings(frame) && self.bounds.encloses(*frame) && frame.inset(-margin).holds(self.bounds)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeHit {
    Miss,
    Over,
    ThroughOverlay,
}

impl EdgeHit {
    pub fn over(self) -> bool {
        self != EdgeHit::Miss
    }

    fn of(through_overlay: bool) -> EdgeHit {
        if through_overlay {
            EdgeHit::ThroughOverlay
        } else {
            EdgeHit::Over
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenEdgeCrossing {
    was_inside: bool,
    left_at: Option<f64>,
}

impl ScreenEdgeCrossing {
    pub fn awaiting_return(&self, time: f64) -> bool {
        self.left_at.is_some_and(|at| time - at <= RETURN_WITHIN)
    }

    pub fn track(&mut self, past: f64, time: f64) -> Option<ScreenEdge> {
        let inside = past <= 0.0;
        let was_inside = std::mem::replace(&mut self.was_inside, inside);
        if !inside {
            if past > CROSSING_REACH {
                self.left_at = None;
            }
            if !was_inside {
                return None;
            }
            if past <= CROSSING_REACH {
                self.left_at = Some(time);
            }
            return Some(ScreenEdge::Crossed);
        }
        let since = self.left_at.take()?;
        (time - since <= RETURN_WITHIN && past >= -CROSSING_REACH).then_some(ScreenEdge::Returned)
    }
}

pub fn in_rows(y: f64, frame: Frame) -> bool {
    y >= frame.min_y && y < frame.max_y
}

pub fn in_column(x: f64, frame: Frame, hold: f64, trailing: bool) -> bool {
    if trailing {
        x >= frame.max_x - hold
    } else {
        x < frame.min_x + hold
    }
}

pub fn in_band(x: f64, frame: Frame, hold: f64, trailing: bool) -> bool {
    if trailing {
        x < frame.max_x && x >= frame.max_x - hold
    } else {
        x >= frame.min_x && x < frame.min_x + hold
    }
}

pub fn beyond_edge(x: f64, frame: Frame, screen: Frame, trailing: bool) -> bool {
    if trailing {
        x >= frame.max_x && x < screen.max_x.min(frame.max_x + REACH)
    } else {
        x < frame.min_x && x >= screen.min_x.max(frame.min_x - REACH)
    }
}

pub fn beside_screen_edge(frame: Frame, screen: Frame, trailing: bool) -> bool {
    let gap = if trailing {
        screen.max_x - frame.max_x
    } else {
        frame.min_x - screen.min_x
    };
    gap <= REACH
}

pub fn sidebar_side_at_screen_edge(frame: Frame, screen: Frame, trailing: bool) -> bool {
    let inside = if trailing {
        frame.max_x <= screen.max_x
    } else {
        frame.min_x >= screen.min_x
    };
    inside && beside_screen_edge(frame, screen, trailing)
}

pub fn screen_edge_x(screen: Frame, trailing: bool) -> f64 {
    if trailing {
        screen.max_x - 1.0
    } else {
        screen.min_x
    }
}

pub fn past_screen_edge(x: f64, screen: Frame, trailing: bool) -> f64 {
    let edge = screen_edge_x(screen, trailing);
    if trailing {
        x.floor() - edge
    } else {
        edge - x.floor()
    }
}

pub fn inside_edge(frame: Frame, trailing: bool, y: f64) -> (f64, f64) {
    (
        if trailing {
            frame.max_x - 1.0
        } else {
            frame.min_x + 1.0
        },
        y,
    )
}

pub fn root_point(x: f64, y: f64, frame: Frame) -> [f32; 2] {
    [(x - frame.min_x) as f32, (frame.max_y - y) as f32]
}

pub trait Probe {
    fn ours_at(&self, x: f64, y: f64) -> bool;
    fn passed_overlay(&self) -> bool;
    fn another_of_ours_at(&self, x: f64, y: f64) -> bool;
    fn app_active(&self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub frame: Frame,
    pub screen: Frame,
    pub hold: f64,
    pub strip: f64,
    pub trailing: bool,
}

pub fn is_over(x: f64, y: f64, at: Placement, holding: bool, probe: Option<&dyn Probe>) -> bool {
    edge_hit(x, y, at, holding, probe).over()
}

pub fn edge_hit(
    x: f64,
    y: f64,
    at: Placement,
    holding: bool,
    probe: Option<&dyn Probe>,
) -> EdgeHit {
    let Placement {
        frame,
        screen,
        hold,
        strip,
        trailing,
    } = at;
    let slack = if holding { REACH } else { 0.0 };
    if y < frame.min_y - slack || y >= frame.max_y + slack {
        return EdgeHit::Miss;
    }
    let inside_y = y.max(frame.min_y).min(frame.max_y - 1.0);
    let in_hold = in_band(x, frame, hold, trailing);
    let in_strip = !in_hold && probe.is_some() && in_band(x, frame, strip, trailing);
    if in_hold || in_strip {
        let Some(probe) = probe else {
            return EdgeHit::Over;
        };
        if !probe.ours_at(x, inside_y) {
            return EdgeHit::Miss;
        }
        let through = probe.passed_overlay();
        if in_strip && !through {
            return EdgeHit::Miss;
        }
        if inside_y != y && probe.another_of_ours_at(x, y) {
            return EdgeHit::Miss;
        }
        return EdgeHit::of(through);
    }
    if !beyond_edge(x, frame, screen, trailing) {
        return EdgeHit::Miss;
    }
    let Some(probe) = probe else {
        return EdgeHit::Over;
    };
    let (edge_x, edge_y) = inside_edge(frame, trailing, inside_y);
    if !probe.ours_at(edge_x, edge_y) {
        return EdgeHit::Miss;
    }
    let through = probe.passed_overlay();
    if probe.another_of_ours_at(x, y)
        || !(probe.app_active() || beside_screen_edge(frame, screen, trailing))
    {
        return EdgeHit::Miss;
    }
    EdgeHit::of(through)
}

pub fn watch_hold(watch: &SidebarEdgeWatch) -> f64 {
    f64::from(watch.hold.max(0.0))
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::ptr::NonNull;

    use ardia_state::WindowId;
    use ardia_ui::sidebar::edge_peek::{
        MenuOwner, ScreenEdge, SidebarEdgeEvent, SidebarEdgeSink, SidebarEdgeWatch,
    };
    use block2::RcBlock;
    use objc2::rc::{Retained, Weak};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect};

    use super::*;

    const FULL_SCREEN_MASK: u64 = crate::host_window::backend::FULL_SCREEN_MASK as u64;
    const DOCK_WINDOW_LEVEL_KEY: i32 = 10;
    const POP_UP_MENU_WINDOW_LEVEL_KEY: i32 = 11;
    const POP_UP_MENU_WINDOW_LEVEL: isize = 101;
    const FOREIGN_FRESH_FOR: f64 = 1.0;
    const FOREIGN_KEPT: usize = 32;

    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, window: u32) -> *const AnyObject;
        fn CGWindowLevelForKey(key: i32) -> i32;
        fn CFRelease(object: *const std::ffi::c_void);
    }

    struct Watched {
        window: Weak<AnyObject>,
        watch: SidebarEdgeWatch,
        sink: SidebarEdgeSink,
    }

    impl Watched {
        fn new(window: &AnyObject, watch: SidebarEdgeWatch, sink: SidebarEdgeSink) -> Self {
            Self {
                window: Weak::new(window),
                watch,
                sink,
            }
        }
    }

    #[derive(Default)]
    struct Watcher {
        watched: HashMap<WindowId, Watched>,
        over: HashSet<WindowId>,
        pressed_inside: HashSet<WindowId>,
        unreported: HashSet<WindowId>,
        crossings: HashMap<WindowId, ScreenEdgeCrossing>,
        returned_to: Option<WindowId>,
        button_held: bool,
        was_pressed: bool,
        background: bool,
        background_point: Option<(f64, f64)>,
        local: Option<Retained<AnyObject>>,
        global: Option<Retained<AnyObject>>,
        dock_pid: Option<i32>,
        last_hit: (isize, bool),
        last_menu_probe: (isize, bool),
        held_by_menu: HashSet<WindowId>,
        overlaid: HashSet<WindowId>,
        returned_through_overlay: bool,
    }

    thread_local! {
        static WATCHER: RefCell<Watcher> = RefCell::new(Watcher::default());
        static PASSED_OVERLAY: Cell<bool> = const { Cell::new(false) };
        static FOREIGN: RefCell<HashMap<isize, (Option<ScreenOverlay>, f64)>> =
            RefCell::new(HashMap::new());
    }

    fn app() -> *mut AnyObject {
        unsafe { msg_send![class!(NSApplication), sharedApplication] }
    }

    fn app_active() -> bool {
        let app = app();
        !app.is_null() && unsafe { msg_send![app, isActive] }
    }

    fn window_with_number(number: isize) -> Option<Retained<AnyObject>> {
        let app = app();
        if app.is_null() || number <= 0 {
            return None;
        }
        unsafe { msg_send![app, windowWithWindowNumber: number] }
    }

    fn frame_of(rect: NSRect) -> Frame {
        Frame {
            min_x: rect.origin.x,
            min_y: rect.origin.y,
            max_x: rect.origin.x + rect.size.width,
            max_y: rect.origin.y + rect.size.height,
        }
    }

    fn window_frame(window: &AnyObject) -> Frame {
        frame_of(unsafe { msg_send![window, frame] })
    }

    fn screen_frame(window: &AnyObject) -> Option<Frame> {
        let screen: Option<Retained<AnyObject>> = unsafe { msg_send![window, screen] };
        screen.map(|screen| frame_of(unsafe { msg_send![&*screen, frame] }))
    }

    fn shown(window: &AnyObject) -> bool {
        let visible: bool = unsafe { msg_send![window, isVisible] };
        let mini: bool = unsafe { msg_send![window, isMiniaturized] };
        visible && !mini
    }

    fn full_screen(window: &AnyObject) -> bool {
        let mask: u64 = unsafe { msg_send![window, styleMask] };
        mask & FULL_SCREEN_MASK != 0
    }

    fn same_or_child(hit: Option<&Retained<AnyObject>>, window: &AnyObject) -> bool {
        let Some(hit) = hit else {
            return false;
        };
        if std::ptr::eq(&**hit, window) {
            return true;
        }
        let parent: Option<Retained<AnyObject>> = unsafe { msg_send![&**hit, parentWindow] };
        parent.is_some_and(|parent| std::ptr::eq(&*parent, window))
    }

    fn window_number_at(x: f64, y: f64, below: isize) -> isize {
        PASSED_OVERLAY.set(false);
        let point = NSPoint::new(x, y);
        let mut number: isize = unsafe {
            msg_send![class!(NSWindow), windowNumberAtPoint: point, belowWindowWithWindowNumber: below]
        };
        while passes_through(number, x, y) {
            let under: isize = unsafe {
                msg_send![class!(NSWindow), windowNumberAtPoint: point, belowWindowWithWindowNumber: number]
            };
            if under == number {
                break;
            }
            number = under;
        }
        number
    }

    fn passes_through(number: isize, x: f64, y: f64) -> bool {
        if let Some(ours) = window_with_number(number) {
            return unsafe { msg_send![&*ours, ignoresMouseEvents] };
        }
        if number <= 0 {
            return false;
        }
        let Some(overlay) = foreign_window(number) else {
            return false;
        };
        if !overlay.passes_over(x, y, &display_frames(), &top_window_frames(), REACH) {
            return false;
        }
        PASSED_OVERLAY.set(true);
        true
    }

    fn display_frames() -> Vec<Frame> {
        let screens: Retained<AnyObject> = unsafe { msg_send![class!(NSScreen), screens] };
        let count: usize = unsafe { msg_send![&*screens, count] };
        (0..count)
            .filter_map(|at| {
                let screen: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*screens, objectAtIndex: at] };
                screen.map(|screen| frame_of(unsafe { msg_send![&*screen, frame] }))
            })
            .collect()
    }

    fn top_window_frames() -> Vec<Frame> {
        let app = app();
        if app.is_null() {
            return Vec::new();
        }
        let windows: Retained<AnyObject> = unsafe { msg_send![app, windows] };
        let count: usize = unsafe { msg_send![&*windows, count] };
        (0..count)
            .filter_map(|at| {
                let window: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*windows, objectAtIndex: at] };
                let window = window?;
                let visible: bool = unsafe { msg_send![&*window, isVisible] };
                let parent: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*window, parentWindow] };
                (visible && parent.is_none()).then(|| window_frame(&window))
            })
            .collect()
    }

    fn foreign_window(number: isize) -> Option<ScreenOverlay> {
        let time = uptime();
        if let Some((overlay, at)) = FOREIGN.with(|cache| cache.borrow().get(&number).copied())
            && time - at < FOREIGN_FRESH_FOR
        {
            return overlay;
        }
        let overlay = read_foreign_window(number);
        FOREIGN.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() > FOREIGN_KEPT {
                cache.clear();
            }
            cache.insert(number, (overlay, time));
        });
        overlay
    }

    fn forget_foreign_windows() {
        FOREIGN.with(|cache| cache.borrow_mut().clear());
    }

    fn read_foreign_window(number: isize) -> Option<ScreenOverlay> {
        let primary = display_frames().first().copied()?;
        let info = unsafe { CGWindowListCopyWindowInfo(1 << 3, number as u32) };
        if info.is_null() {
            return None;
        }
        let overlay = unsafe {
            let count: usize = msg_send![info, count];
            let entry: Option<Retained<AnyObject>> = if count > 0 {
                msg_send![info, objectAtIndex: 0usize]
            } else {
                None
            };
            entry.and_then(|entry| {
                let layer = number_for(&entry, "kCGWindowLayer")?;
                let key = objc2_foundation::NSString::from_str("kCGWindowBounds");
                let bounds: Option<Retained<AnyObject>> = msg_send![&*entry, objectForKey: &*key];
                let bounds = bounds?;
                let (left, top) = (double_for(&bounds, "X")?, double_for(&bounds, "Y")?);
                let (width, height) = (
                    double_for(&bounds, "Width")?,
                    double_for(&bounds, "Height")?,
                );
                let owner =
                    number_for(&entry, "kCGWindowOwnerPID").and_then(|pid| bundle_of(pid as i32));
                let capturable =
                    number_for(&entry, "kCGWindowSharingState").is_none_or(|state| state != 0);
                let max_y = primary.max_y - top;
                Some(ScreenOverlay {
                    bounds: Frame {
                        min_x: left,
                        min_y: max_y - height,
                        max_x: left + width,
                        max_y,
                    },
                    layer,
                    from_slack: owner.as_deref() == Some(SLACK_BUNDLE),
                    capturable,
                })
            })
        };
        unsafe { CFRelease(info.cast()) };
        overlay
    }

    fn bundle_of(pid: i32) -> Option<String> {
        let app: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid]
        };
        let app = app?;
        let bundle: Option<Retained<objc2_foundation::NSString>> =
            unsafe { msg_send![&*app, bundleIdentifier] };
        bundle.map(|bundle| bundle.to_string())
    }

    fn on_menu_layer(number: isize) -> bool {
        let info = unsafe { CGWindowListCopyWindowInfo(1 << 3, number as u32) };
        if info.is_null() {
            return false;
        }
        let found = unsafe {
            let count: usize = msg_send![info, count];
            let entry: Option<Retained<AnyObject>> = if count > 0 {
                msg_send![info, objectAtIndex: 0usize]
            } else {
                None
            };
            entry.is_some_and(|entry| {
                number_for(&entry, "kCGWindowLayer").is_some_and(|layer| {
                    layer == i64::from(CGWindowLevelForKey(POP_UP_MENU_WINDOW_LEVEL_KEY))
                })
            })
        };
        unsafe { CFRelease(info.cast()) };
        found
    }

    struct LiveProbe<'a> {
        window: &'a AnyObject,
    }

    impl Probe for LiveProbe<'_> {
        fn ours_at(&self, x: f64, y: f64) -> bool {
            same_or_child(
                window_with_number(window_number_at(x, y, 0)).as_ref(),
                self.window,
            )
        }

        fn passed_overlay(&self) -> bool {
            PASSED_OVERLAY.get()
        }

        fn another_of_ours_at(&self, x: f64, y: f64) -> bool {
            let under = window_number_at(x, y, 0);
            window_with_number(under).is_some_and(|hit| !std::ptr::eq(&*hit, self.window))
        }

        fn app_active(&self) -> bool {
            app_active()
        }
    }

    impl Watcher {
        fn menu_owner(&mut self, number: isize) -> Option<MenuOwner> {
            if number <= 0 {
                return None;
            }
            if let Some(ours) = window_with_number(number) {
                let level: isize = unsafe { msg_send![&*ours, level] };
                return (level == POP_UP_MENU_WINDOW_LEVEL).then_some(MenuOwner::App);
            }
            if number != self.last_menu_probe.0 {
                self.last_menu_probe = (number, on_menu_layer(number));
            }
            self.last_menu_probe.1.then_some(MenuOwner::System)
        }

        fn is_dock(&mut self, number: isize) -> bool {
            if number <= 0 || window_with_number(number).is_some() {
                return false;
            }
            if number != self.last_hit.0 {
                self.last_hit = (number, self.dock_window(number));
            }
            self.last_hit.1
        }

        fn dock_window(&mut self, number: isize) -> bool {
            let pid = match self.dock_pid {
                Some(pid) => pid,
                None => {
                    let Some(pid) = dock_pid() else {
                        return false;
                    };
                    self.dock_pid = Some(pid);
                    pid
                }
            };
            let info = unsafe { CGWindowListCopyWindowInfo(1 << 3, number as u32) };
            if info.is_null() {
                return false;
            }
            let found = unsafe {
                let count: usize = msg_send![info, count];
                let entry: Option<Retained<AnyObject>> = if count > 0 {
                    msg_send![info, objectAtIndex: 0usize]
                } else {
                    None
                };
                entry.is_some_and(|entry| {
                    let owner = number_for(&entry, "kCGWindowOwnerPID");
                    let layer = number_for(&entry, "kCGWindowLayer");
                    owner == Some(i64::from(pid))
                        && layer.is_some_and(|layer| {
                            layer >= i64::from(CGWindowLevelForKey(DOCK_WINDOW_LEVEL_KEY))
                        })
                })
            };
            unsafe { CFRelease(info.cast()) };
            if !found {
                self.dock_pid = None;
            }
            found
        }

        fn top_beneath_dock(&mut self, x: f64, y: f64, window: &AnyObject, trailing: bool) -> bool {
            let (edge_x, _) = inside_edge(window_frame(window), trailing, y);
            let probe_x = if trailing {
                x.min(edge_x)
            } else {
                x.max(edge_x)
            };
            let mut number = window_number_at(probe_x, y, 0);
            while self.is_dock(number) {
                let below = window_number_at(probe_x, y, number);
                if below == number {
                    break;
                }
                number = below;
            }
            same_or_child(window_with_number(number).as_ref(), window)
        }

        fn near_screen_edge(&self, x: f64, y: f64, id: &WindowId, live: bool) -> bool {
            let Some(watched) = self.watched.get(id) else {
                return false;
            };
            let Some(window) = watched.window.load() else {
                return false;
            };
            let Some(screen) = screen_frame(&window) else {
                return false;
            };
            let reach = watch_hold(&watched.watch).max(CROSSING_REACH);
            let frame = window_frame(&window);
            let trailing = watched.watch.trailing;
            let inside = if trailing {
                x >= frame.max_x - reach && x < frame.max_x
            } else {
                x >= frame.min_x && x < frame.min_x + reach
            };
            if !inside
                || !in_rows(y, frame)
                || !sidebar_side_at_screen_edge(frame, screen, trailing)
            {
                return false;
            }
            !live
                || same_or_child(
                    window_with_number(window_number_at(x, y, 0)).as_ref(),
                    &window,
                )
        }

        fn pressed(&self, live: bool) -> bool {
            let buttons: usize = if live {
                unsafe { msg_send![class!(NSEvent), pressedMouseButtons] }
            } else {
                0
            };
            self.button_held || buttons != 0
        }

        fn cross_screen_edge(
            &mut self,
            x: f64,
            y: f64,
            live: bool,
        ) -> HashMap<WindowId, ScreenEdge> {
            let tracking = !self.pressed(live) && (!live || (app_active() && !self.background));
            if let Some(id) = self.returned_to.clone()
                && (!tracking || !self.near_screen_edge(x, y, &id, live))
            {
                self.returned_to = None;
            }
            if self.returned_to.is_none() {
                self.returned_through_overlay = false;
            }
            let time = uptime();
            let watched: Vec<WindowId> = self.watched.keys().cloned().collect();
            self.crossings
                .retain(|id, crossing| watched.contains(id) || crossing.awaiting_return(time));
            let mut notes = HashMap::new();
            for id in watched {
                let Some(entry) = self.watched.get(&id) else {
                    continue;
                };
                let trailing = entry.watch.trailing;
                let window = entry.window.load();
                let placed = window.as_ref().and_then(|window| {
                    let screen = screen_frame(window)?;
                    let frame = window_frame(window);
                    (tracking
                        && shown(window)
                        && !full_screen(window)
                        && in_rows(y, frame)
                        && sidebar_side_at_screen_edge(frame, screen, trailing))
                    .then_some((frame, screen))
                });
                let (Some(window), Some((frame, screen))) = (window, placed) else {
                    self.crossings.remove(&id);
                    continue;
                };
                let past = past_screen_edge(x, screen, trailing);
                let Some(step) = self
                    .crossings
                    .entry(id.clone())
                    .or_default()
                    .track(past, time)
                else {
                    continue;
                };
                match step {
                    ScreenEdge::Crossed => {
                        if live {
                            let (edge_x, edge_y) = inside_edge(frame, trailing, y);
                            let hit = window_with_number(window_number_at(edge_x, edge_y, 0));
                            if !same_or_child(hit.as_ref(), &window) {
                                self.crossings.remove(&id);
                                continue;
                            }
                        }
                        if self.returned_to.as_ref() == Some(&id) {
                            self.returned_to = None;
                        }
                        notes.insert(id, ScreenEdge::Crossed);
                    }
                    ScreenEdge::Returned => {
                        PASSED_OVERLAY.set(false);
                        if !self.near_screen_edge(x, y, &id, live) {
                            continue;
                        }
                        self.returned_to = Some(id.clone());
                        self.returned_through_overlay = PASSED_OVERLAY.get();
                        notes.insert(id, ScreenEdge::Returned);
                    }
                }
            }
            notes
        }

        fn check(
            &mut self,
            x: f64,
            y: f64,
            live: bool,
        ) -> Vec<(SidebarEdgeSink, SidebarEdgeEvent)> {
            self.overlaid.clear();
            let screen_edge = self.cross_screen_edge(x, y, live);
            let active = live && app_active();
            let pressed = self.pressed(live);
            if pressed && !self.was_pressed {
                let held: Vec<WindowId> = self
                    .over
                    .iter()
                    .filter(|id| self.watched.get(*id).is_some_and(|w| w.watch.while_pressed))
                    .cloned()
                    .collect();
                self.pressed_inside.extend(held);
            }
            self.was_pressed = pressed;
            let mut out = Vec::new();
            let ids: Vec<WindowId> = self.watched.keys().cloned().collect();
            let mut on_dock: Option<bool> = None;
            for id in ids {
                let Some(entry) = self.watched.get(&id) else {
                    continue;
                };
                let Some(window) = entry.window.load() else {
                    self.watched.remove(&id);
                    self.over.remove(&id);
                    self.held_by_menu.remove(&id);
                    self.unreported.remove(&id);
                    self.crossings.remove(&id);
                    continue;
                };
                let (watch, sink) = (entry.watch, entry.sink.clone());
                if !pressed {
                    self.pressed_inside.remove(&id);
                }
                let frame = window_frame(&window);
                let Some(screen) = screen_frame(&window).filter(|_| shown(&window)) else {
                    let was_over = self.over.remove(&id);
                    self.held_by_menu.remove(&id);
                    self.pressed_inside.remove(&id);
                    self.crossings.remove(&id);
                    self.overlaid.remove(&id);
                    if self.returned_to.as_ref() == Some(&id) {
                        self.returned_to = None;
                        self.returned_through_overlay = false;
                    }
                    if was_over {
                        out.push((
                            sink,
                            SidebarEdgeEvent {
                                over: false,
                                point: root_point(x, y, frame),
                                screen_edge: None,
                                overlay: false,
                                held_by_menu: None,
                            },
                        ));
                    }
                    continue;
                };
                let at = Placement {
                    frame,
                    screen,
                    hold: watch_hold(&watch),
                    strip: f64::from(
                        ardia_theme::layout::PEEK_EDGE_STRIP * ardia_ui::scale::current(),
                    ),
                    trailing: watch.trailing,
                };
                let probe = LiveProbe { window: &window };
                let probe: Option<&dyn Probe> = if live { Some(&probe) } else { None };
                let holding = self.over.contains(&id);
                let menu = if live && holding && shown(&window) {
                    self.menu_owner(window_number_at(x, y, 0))
                } else {
                    None
                };
                let menu_started = menu.is_some() && self.held_by_menu.insert(id.clone());
                if menu.is_none() {
                    self.held_by_menu.remove(&id);
                }
                let through_hit = Cell::new(false);
                let over_edge = || {
                    let hit = edge_hit(x, y, at, holding, probe);
                    through_hit.set(hit == EdgeHit::ThroughOverlay);
                    hit.over()
                };
                let in_col = in_column(x, frame, at.hold, at.trailing) && screen.contains(x, y);
                let mut dock = |watcher: &mut Watcher| {
                    *on_dock
                        .get_or_insert_with(|| active && watcher.is_dock(window_number_at(x, y, 0)))
                };
                let now = menu.is_some()
                    || (pressed && self.pressed_inside.contains(&id))
                    || ((watch.while_pressed || !pressed)
                        && (over_edge()
                            || (in_col && holding && dock(self))
                            || (in_col
                                && is_over(x, y, at, false, None)
                                && dock(self)
                                && self.top_beneath_dock(x, y, &window, at.trailing))
                            || self.returned_to.as_ref() == Some(&id)));
                if through_hit.get() {
                    self.overlaid.insert(id.clone());
                }
                let through_overlay = now
                    && (self.overlaid.contains(&id)
                        || (self.returned_to.as_ref() == Some(&id)
                            && self.returned_through_overlay));
                let fresh = self.unreported.remove(&id);
                let note = screen_edge.get(&id).copied();
                if !fresh && now == holding && note.is_none() && !menu_started {
                    continue;
                }
                if now {
                    self.over.insert(id.clone());
                } else {
                    self.over.remove(&id);
                }
                out.push((
                    sink,
                    SidebarEdgeEvent {
                        over: now,
                        point: root_point(x, y, frame),
                        screen_edge: note,
                        overlay: through_overlay,
                        held_by_menu: menu.filter(|_| menu_started),
                    },
                ));
            }
            self.update_global();
            out
        }

        fn point(&self) -> Option<((f64, f64), bool)> {
            if self.background {
                return self.background_point.map(|point| (point, false));
            }
            let point: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
            Some(((point.x, point.y), true))
        }

        fn needs_global(&self) -> bool {
            if self.background || self.watched.is_empty() {
                return false;
            }
            let active = app_active();
            self.watched.iter().any(|(id, entry)| {
                entry.window.load().is_some_and(|window| {
                    let visible = shown(&window);
                    let beside_edge = visible
                        && screen_frame(&window).is_some_and(|screen| {
                            beside_screen_edge(window_frame(&window), screen, entry.watch.trailing)
                        });
                    window_needs_global(
                        active,
                        visible,
                        self.over.contains(id),
                        entry.watch.hold,
                        beside_edge,
                    )
                })
            })
        }

        fn update_global(&mut self) {
            let needed = self.needs_global();
            if needed == self.global.is_some() {
                return;
            }
            if let Some(monitor) = self.global.take() {
                unsafe {
                    let _: () = msg_send![class!(NSEvent), removeMonitor: &*monitor];
                }
                return;
            }
            let handler = RcBlock::new(|event: NonNull<AnyObject>| {
                let event = unsafe { event.as_ref() };
                note_buttons(event);
                check_pointer();
            });
            let mask = pointer_mask();
            self.global = unsafe {
                msg_send![class!(NSEvent), addGlobalMonitorForEventsMatchingMask: mask, handler: &*handler]
            };
        }

        fn start(&mut self) {
            if self.local.is_none() {
                let handler = RcBlock::new(|event: NonNull<AnyObject>| -> *mut AnyObject {
                    let shown = unsafe { event.as_ref() };
                    note_buttons(shown);
                    note_background_point(shown);
                    check_pointer();
                    event.as_ptr()
                });
                let mask = pointer_mask() | (1 << 1) | (1 << 3) | (1 << 25);
                self.local = unsafe {
                    msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
                };
            }
            self.update_global();
        }

        fn stop(&mut self) {
            self.returned_to = None;
            self.returned_through_overlay = false;
            forget_foreign_windows();
            for monitor in [self.local.take(), self.global.take()]
                .into_iter()
                .flatten()
            {
                unsafe {
                    let _: () = msg_send![class!(NSEvent), removeMonitor: &*monitor];
                }
            }
        }
    }

    fn number_for(entry: &AnyObject, key: &str) -> Option<i64> {
        let key = objc2_foundation::NSString::from_str(key);
        let value: Option<Retained<AnyObject>> = unsafe { msg_send![entry, objectForKey: &*key] };
        value.map(|value| unsafe { msg_send![&*value, longLongValue] })
    }

    fn double_for(entry: &AnyObject, key: &str) -> Option<f64> {
        let key = objc2_foundation::NSString::from_str(key);
        let value: Option<Retained<AnyObject>> = unsafe { msg_send![entry, objectForKey: &*key] };
        value.map(|value| unsafe { msg_send![&*value, doubleValue] })
    }

    fn dock_pid() -> Option<i32> {
        let bundle = objc2_foundation::NSString::from_str("com.apple.dock");
        let apps: Retained<AnyObject> = unsafe {
            msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*bundle]
        };
        let first: Option<Retained<AnyObject>> = unsafe { msg_send![&*apps, firstObject] };
        first.map(|app| unsafe { msg_send![&*app, processIdentifier] })
    }

    fn uptime() -> f64 {
        let info: Retained<AnyObject> = unsafe { msg_send![class!(NSProcessInfo), processInfo] };
        unsafe { msg_send![&*info, systemUptime] }
    }

    fn pointer_mask() -> u64 {
        (1 << 5) | (1 << 6) | (1 << 7) | (1 << 27) | (1 << 2) | (1 << 4) | (1 << 26)
    }

    fn note_buttons(event: &AnyObject) {
        let kind: usize = unsafe { msg_send![event, type] };
        WATCHER.with(|cell| {
            let mut watcher = cell.borrow_mut();
            match kind {
                1 | 3 | 25 => {
                    watcher.button_held = true;
                    let held: Vec<WindowId> = watcher
                        .over
                        .iter()
                        .filter(|id| {
                            watcher
                                .watched
                                .get(*id)
                                .is_some_and(|w| w.watch.while_pressed)
                        })
                        .cloned()
                        .collect();
                    watcher.pressed_inside.extend(held);
                }
                6 | 7 | 27 => watcher.button_held = true,
                2 | 4 | 26 | 5 => {
                    watcher.button_held = false;
                    watcher.pressed_inside.clear();
                }
                _ => {}
            }
        });
    }

    fn note_background_point(event: &AnyObject) {
        WATCHER.with(|cell| {
            let mut watcher = cell.borrow_mut();
            if !watcher.background {
                return;
            }
            let window: Option<Retained<AnyObject>> = unsafe { msg_send![event, window] };
            let Some(window) = window else {
                return;
            };
            let local: NSPoint = unsafe { msg_send![event, locationInWindow] };
            let screen: NSPoint = unsafe { msg_send![&*window, convertPointToScreen: local] };
            watcher.background_point = Some((screen.x, screen.y));
        });
    }

    fn check_pointer() {
        let sends = WATCHER.with(|cell| {
            let mut watcher = cell.borrow_mut();
            let Some(((x, y), live)) = watcher.point() else {
                return Vec::new();
            };
            let sends = watcher.check(x, y, live);
            if watcher.watched.is_empty() {
                watcher.stop();
            }
            sends
        });
        for (sink, event) in sends {
            sink(event);
        }
    }

    pub fn watch(
        window: &gpui::Window,
        window_id: WindowId,
        watch: Option<(SidebarEdgeWatch, SidebarEdgeSink)>,
        background: bool,
    ) {
        let native = crate::host_window::backend::ns_window_of(window);
        WATCHER.with(|cell| {
            let mut watcher = cell.borrow_mut();
            watcher.background = background;
            match (watch, native) {
                (Some((watch, sink)), Some(native)) => {
                    watcher
                        .watched
                        .insert(window_id.clone(), Watched::new(&native, watch, sink));
                    watcher.unreported.insert(window_id);
                }
                _ => {
                    watcher.watched.remove(&window_id);
                    watcher.over.remove(&window_id);
                    watcher.held_by_menu.remove(&window_id);
                    watcher.unreported.remove(&window_id);
                    let time = uptime();
                    if !watcher
                        .crossings
                        .get(&window_id)
                        .is_some_and(|crossing| crossing.awaiting_return(time))
                    {
                        watcher.crossings.remove(&window_id);
                    }
                }
            }
            if watcher.watched.is_empty() {
                watcher.stop();
            } else {
                watcher.start();
            }
        });
        check_pointer();
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_watch_registered_before_order_front_follows_the_window_until_release() {
            use objc2::runtime::NSObject;
            use objc2::{AnyThread, DefinedClass, define_class};
            use objc2_foundation::NSSize;
            use std::sync::Arc;

            define_class!(
                #[unsafe(super(NSObject))]
                #[ivars = Cell<isize>]
                struct SidebarWindowProbe;

                impl SidebarWindowProbe {
                    #[unsafe(method(windowNumber))]
                    fn number(&self) -> isize {
                        self.ivars().get()
                    }

                    #[unsafe(method(isVisible))]
                    fn visible(&self) -> bool {
                        self.ivars().get() > 0
                    }

                    #[unsafe(method(isMiniaturized))]
                    fn miniaturized(&self) -> bool {
                        false
                    }

                    #[unsafe(method(styleMask))]
                    fn style(&self) -> u64 {
                        0
                    }

                    #[unsafe(method(screen))]
                    fn screen(&self) -> *const Self {
                        self
                    }

                    #[unsafe(method(frame))]
                    fn frame(&self) -> NSRect {
                        NSRect::new(NSPoint::new(100., 100.), NSSize::new(800., 600.))
                    }
                }
            );

            for initial in [-1, 0] {
                let alloc = SidebarWindowProbe::alloc().set_ivars(Cell::new(initial));
                let window: Retained<SidebarWindowProbe> = unsafe { msg_send![super(alloc), init] };
                let id = WindowId::new("second");
                let mut watcher = Watcher {
                    background: true,
                    ..Watcher::default()
                };
                let watch = SidebarEdgeWatch {
                    hold: 3.,
                    trailing: false,
                    while_pressed: false,
                };
                watcher
                    .watched
                    .insert(id.clone(), Watched::new(&window, watch, Arc::new(|_| {})));
                assert!(watcher.check(101., 400., false).is_empty());
                window.ivars().set(42);
                let events = watcher.check(101., 400., false);
                assert_eq!(events.len(), 1);
                assert!(events[0].1.over);
                assert_eq!(events[0].1.point, [1., 300.]);
                assert!(!watcher.check(500., 400., false)[0].1.over);
                drop(window);
                watcher.check(101., 400., false);
                assert!(!watcher.watched.contains_key(&id));
            }
        }
    }
}

cfg_select! {
    target_os = "macos" => {
        pub use mac::watch;
    }
    _ => {
        pub fn watch(
            _window: &gpui::Window,
            _window_id: ardia_state::WindowId,
            _watch: Option<(
                SidebarEdgeWatch,
                ardia_ui::sidebar::edge_peek::SidebarEdgeSink,
            )>,
            _background: bool,
        ) {
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Frame = Frame {
        min_x: 0.0,
        min_y: 0.0,
        max_x: 1512.0,
        max_y: 982.0,
    };

    fn placed(min_x: f64, hold: f64) -> Placement {
        Placement {
            frame: Frame {
                min_x,
                min_y: 100.0,
                max_x: min_x + 1000.0,
                max_y: 800.0,
            },
            screen: SCREEN,
            hold,
            strip: 3.0,
            trailing: false,
        }
    }

    #[derive(Clone, Copy)]
    struct Fake {
        ours: bool,
        other: bool,
        active: bool,
        overlay: bool,
    }

    impl Probe for Fake {
        fn ours_at(&self, _: f64, _: f64) -> bool {
            self.ours
        }
        fn passed_overlay(&self) -> bool {
            self.overlay
        }
        fn another_of_ours_at(&self, _: f64, _: f64) -> bool {
            self.other
        }
        fn app_active(&self) -> bool {
            self.active
        }
    }

    #[test]
    fn the_watch_reaches_twenty_four_points_beyond_the_window_edge() {
        let at = placed(200.0, 3.0);
        assert!(is_over(200.0, 300.0, at, false, None));
        assert!(is_over(202.9, 300.0, at, false, None));
        assert!(!is_over(203.0, 300.0, at, false, None));
        assert!(is_over(176.0, 300.0, at, false, None));
        assert!(!is_over(175.9, 300.0, at, false, None));
        let at_screen = placed(0.0, 3.0);
        assert!(!is_over(-1.0, 300.0, at_screen, false, None));
    }

    #[test]
    fn holding_adds_twenty_four_points_of_vertical_slack() {
        let at = placed(200.0, 239.0);
        assert!(!is_over(300.0, 99.0, at, false, None));
        assert!(is_over(300.0, 77.0, at, true, None));
        assert!(!is_over(300.0, 75.9, at, true, None));
        assert!(is_over(300.0, 823.0, at, true, None));
        assert!(!is_over(300.0, 824.0, at, true, None));
        assert!(!is_over(439.0, 300.0, at, true, None));
    }

    #[test]
    fn beyond_the_edge_needs_the_app_active_or_the_window_at_the_screen_edge() {
        let inactive = Fake {
            ours: true,
            other: false,
            active: false,
            overlay: false,
        };
        assert!(!is_over(
            180.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&inactive)
        ));
        assert!(is_over(
            5.0,
            300.0,
            placed(10.0, 3.0),
            false,
            Some(&inactive)
        ));
        let active = Fake {
            active: true,
            ..inactive
        };
        assert!(is_over(
            180.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&active)
        ));
        let covered = Fake {
            ours: false,
            ..active
        };
        assert!(!is_over(
            201.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&covered)
        ));
        let over_other = Fake {
            other: true,
            ..active
        };
        assert!(!is_over(
            180.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&over_other)
        ));
    }

    const DISPLAY: Frame = Frame {
        min_x: 0.0,
        min_y: 0.0,
        max_x: 1920.0,
        max_y: 1080.0,
    };
    const ARDIA: Frame = Frame {
        min_x: 0.0,
        min_y: 120.0,
        max_x: 1000.0,
        max_y: 820.0,
    };

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame {
            min_x: x,
            min_y: y,
            max_x: x + width,
            max_y: y + height,
        }
    }

    fn over(bounds: Frame, layer: i64, from_slack: bool, capturable: bool) -> bool {
        ScreenOverlay {
            bounds,
            layer,
            from_slack,
            capturable,
        }
        .passes_over(1.0, 400.0, &[DISPLAY], &[ARDIA], REACH)
    }

    #[test]
    fn a_screen_share_border_around_the_display_is_passed_through() {
        assert!(over(DISPLAY, 1000, true, false));
    }

    #[test]
    fn slacks_border_around_a_shared_ardia_window_is_passed_through() {
        assert!(over(ARDIA.inset(-4.0), 0, true, false));
    }

    #[test]
    fn an_ordinary_window_over_the_edge_still_blocks() {
        assert!(!over(rect(0.0, 0.0, 200.0, 1080.0), 1000, true, false));
        assert!(!over(DISPLAY, 0, true, false));
        assert!(!over(rect(0.0, 0.0, 1200.0, 1080.0), 0, true, false));
    }

    #[test]
    fn another_apps_panel_over_the_edge_still_blocks() {
        assert!(!over(DISPLAY, 1000, false, false));
        assert!(!over(ARDIA, 1000, false, false));
        assert!(!over(ARDIA.inset(-4.0), 0, false, false));
    }

    #[test]
    fn an_overlay_that_misses_the_pointer_is_not_passed_through() {
        assert!(!over(rect(1920.0, 0.0, 1920.0, 1080.0), 1000, true, false));
        assert!(!over(DISPLAY.inset(8.0), 1000, true, false));
    }

    #[test]
    fn a_slack_window_the_same_size_as_ardia_still_blocks() {
        assert!(!over(ARDIA, 0, true, false));
        assert!(!over(ARDIA, 0, true, true));
        assert!(!over(ARDIA, 3, true, false));
    }

    #[test]
    fn an_ordinary_slack_window_hugging_ardia_that_the_share_would_capture_still_blocks() {
        assert!(!over(ARDIA.inset(-4.0), 0, true, true));
        assert!(!over(ARDIA.inset(-20.0), 0, true, true));
    }

    #[test]
    fn a_border_left_out_of_the_share_or_floating_above_windows_is_passed_through() {
        assert!(over(ARDIA.inset(-4.0), 0, true, false));
        assert!(over(ARDIA.inset(-4.0), 3, true, true));
    }

    #[test]
    fn a_border_open_on_one_side_of_ardia_still_blocks() {
        let open = rect(
            ARDIA.min_x,
            ARDIA.min_y - 4.0,
            ARDIA.max_x - ARDIA.min_x + 4.0,
            ARDIA.max_y - ARDIA.min_y + 8.0,
        );
        assert!(!over(open, 0, true, false));
    }

    #[test]
    fn the_reveal_strip_counts_only_through_a_share_border() {
        let at = placed(200.0, 0.0);
        let plain = Fake {
            ours: true,
            other: false,
            active: true,
            overlay: false,
        };
        assert_eq!(
            edge_hit(201.0, 300.0, at, false, Some(&plain)),
            EdgeHit::Miss
        );
        assert_eq!(edge_hit(201.0, 300.0, at, false, None), EdgeHit::Miss);
        let shared = Fake {
            overlay: true,
            ..plain
        };
        assert_eq!(
            edge_hit(201.0, 300.0, at, false, Some(&shared)),
            EdgeHit::ThroughOverlay
        );
        assert_eq!(
            edge_hit(203.0, 300.0, at, false, Some(&shared)),
            EdgeHit::Miss
        );
        let held = placed(200.0, 3.0);
        assert_eq!(
            edge_hit(201.0, 300.0, held, false, Some(&plain)),
            EdgeHit::Over
        );
        assert_eq!(
            edge_hit(180.0, 300.0, held, false, Some(&shared)),
            EdgeHit::ThroughOverlay
        );
    }

    #[test]
    fn crossing_the_screen_edge_is_noted_once_and_a_quick_return_comes_back() {
        let mut crossing = ScreenEdgeCrossing::default();
        assert_eq!(crossing.track(-10.0, 0.0), None);
        assert_eq!(crossing.track(1.0, 0.1), Some(ScreenEdge::Crossed));
        assert_eq!(crossing.track(5.0, 0.2), None);
        assert!(crossing.awaiting_return(0.7));
        assert_eq!(crossing.track(-2.0, 0.5), Some(ScreenEdge::Returned));
        assert_eq!(crossing.track(1.0, 1.0), Some(ScreenEdge::Crossed));
        assert_eq!(crossing.track(-2.0, 1.8), None);
        let mut far = ScreenEdgeCrossing::default();
        far.track(-1.0, 0.0);
        assert_eq!(far.track(200.0, 0.1), Some(ScreenEdge::Crossed));
        assert_eq!(far.track(-1.0, 0.2), None);
    }

    #[test]
    fn the_screen_edge_counts_only_for_a_window_against_it() {
        let frame = placed(10.0, 3.0).frame;
        assert!(sidebar_side_at_screen_edge(frame, SCREEN, false));
        assert!(!sidebar_side_at_screen_edge(
            placed(30.0, 3.0).frame,
            SCREEN,
            false
        ));
        assert!(!sidebar_side_at_screen_edge(
            placed(-5.0, 3.0).frame,
            SCREEN,
            false
        ));
        assert_eq!(past_screen_edge(-0.5, SCREEN, false), 1.0);
        assert_eq!(past_screen_edge(0.4, SCREEN, false), 0.0);
        assert_eq!(past_screen_edge(1512.2, SCREEN, true), 1.0);
    }

    #[test]
    fn points_go_to_the_ui_from_the_window_top_left() {
        let frame = placed(200.0, 3.0).frame;
        assert_eq!(root_point(190.0, 700.0, frame), [-10.0, 100.0]);
    }

    #[test]
    fn hidden_windows_never_need_a_global_pointer_monitor() {
        assert!(!window_needs_global(true, false, true, 240.0, true));
        assert!(!window_needs_global(false, true, false, 0.0, false));
        assert!(window_needs_global(true, true, false, 0.0, false));
        assert!(window_needs_global(false, true, true, 0.0, false));
        assert!(window_needs_global(false, true, false, 240.0, false));
        assert!(window_needs_global(false, true, false, 0.0, true));
    }
}
